//! Cloud blob backend tests against a local stub S3
//! server. The stub independently recomputes every
//! request's SigV4 signature (same algorithm, separate
//! code, RFC-anchored HMAC primitives) and rejects bad
//! ones, so a green round trip means the client signs
//! correctly — not merely that it talks HTTP.
//!
//! The stub speaks path-style addressing (a bucket in
//! the path), which is what the KODO preset uses; the
//! virtual-hosted URL shapes are pinned by unit tests in
//! blob_s3.rs (they cannot be dialled against 127.0.0.1).

use hmac::{Hmac, Mac};
use qimu_core::blob::BlobStore;
use qimu_core::blob_s3::{BucketConfig, CachedBlobStore, PoolBlobStore, S3BlobStore, StorageVendor};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const AK: &str = "AKIDTEST";
const SK: &str = "testsecret";

type HmacSha256 = Hmac<Sha256>;

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).unwrap();
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn hash_of(i: u32) -> String {
    sha256_hex(format!("obj-{i}").as_bytes())
}

// ----------------------------------------------------------------
// The stub

#[derive(Default)]
struct Stub {
    objects: Mutex<HashMap<(String, String), Vec<u8>>>,
    gets: AtomicUsize,
    fail_put_buckets: Mutex<HashSet<String>>,
}

struct Running {
    addr: String,
    stub: Arc<Stub>,
}

fn start_stub() -> Running {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let stub = Arc::new(Stub::default());
    let shared = stub.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            if let Ok(stream) = stream {
                let s = shared.clone();
                std::thread::spawn(move || handle(stream, s));
            }
        }
    });
    Running { addr, stub }
}

struct Request {
    method: String,
    path: String,
    query: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let header_end = loop {
        if let Some(pos) = find(&buf, b"\r\n\r\n") {
            break pos + 4;
        }
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.lines();
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let content_length: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = buf.split_off(header_end);
    while body.len() < content_length {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_length);
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target, String::new()),
    };
    Some(Request {
        method,
        path,
        query,
        headers,
        body,
    })
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|w| w == needle)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h = (bytes[i + 1] as char).to_digit(16);
            let l = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (h, l) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn query_params(query: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        out.insert(percent_decode(k), percent_decode(v));
    }
    out
}

/// Recompute the request's SigV4 signature from what
/// arrived on the wire; `true` iff it matches.
fn signature_valid(req: &Request) -> bool {
    let Some(auth) = req.headers.get("authorization") else {
        return false;
    };
    let Some(rest) = auth.strip_prefix("AWS4-HMAC-SHA256 ") else {
        return false;
    };
    let mut credential = "";
    let mut signed_headers = "";
    let mut signature = "";
    for part in rest.split(", ") {
        if let Some(v) = part.strip_prefix("Credential=") {
            credential = v;
        } else if let Some(v) = part.strip_prefix("SignedHeaders=") {
            signed_headers = v;
        } else if let Some(v) = part.strip_prefix("Signature=") {
            signature = v;
        }
    }
    let scope: Vec<&str> = credential.split('/').collect();
    if scope.len() != 5 || scope[0] != AK {
        return false;
    }
    let (date_stamp, region) = (scope[1], scope[2]);
    // Canonical query: pairs sorted by name then value.
    let mut pairs: Vec<(&str, &str)> = Vec::new();
    if !req.query.is_empty() {
        for pair in req.query.split('&') {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            pairs.push((k, v));
        }
    }
    pairs.sort();
    let canonical_query = pairs
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");
    let mut canonical_headers = String::new();
    for name in signed_headers.split(';') {
        let Some(value) = req.headers.get(name) else {
            return false;
        };
        canonical_headers.push_str(&format!("{name}:{}\n", value.trim()));
    }
    let payload_hash = sha256_hex(&req.body);
    // The client also sends the payload hash as a signed
    // header; the two must agree.
    if req.headers.get("x-amz-content-sha256") != Some(&payload_hash) {
        return false;
    }
    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        req.method, req.path, canonical_query, canonical_headers, signed_headers, payload_hash
    );
    let Some(amz_date) = req.headers.get("x-amz-date") else {
        return false;
    };
    if !amz_date.starts_with(date_stamp) {
        return false;
    }
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{date_stamp}/{region}/s3/aws4_request\n{}",
        sha256_hex(canonical_request.as_bytes())
    );
    let k_date = hmac(format!("AWS4{SK}").as_bytes(), date_stamp.as_bytes());
    let k_region = hmac(&k_date, region.as_bytes());
    let k_service = hmac(&k_region, b"s3");
    let k_signing = hmac(&k_service, b"aws4_request");
    let expected = hmac(&k_signing, string_to_sign.as_bytes());
    let expected_hex: String = expected.iter().map(|b| format!("{b:02x}")).collect();
    expected_hex == signature
}

fn respond(stream: &mut TcpStream, status: u16, body: &[u8], head_only: bool) {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "Status",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    if !head_only {
        let _ = stream.write_all(body);
    }
    let _ = stream.flush();
}

fn error_xml(code: &str, message: &str) -> Vec<u8> {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Error><Code>{code}</Code><Message>{message}</Message></Error>"
    )
    .into_bytes()
}

fn handle(mut stream: TcpStream, stub: Arc<Stub>) {
    let Some(req) = read_request(&mut stream) else {
        return;
    };
    if !signature_valid(&req) {
        respond(&mut stream, 403, &error_xml("SignatureDoesNotMatch", "bad signature"), false);
        return;
    }
    // Path style: /{bucket}/{key...}; a bare /{bucket}
    // is the bucket operation (list).
    let trimmed = req.path.trim_start_matches('/');
    let (bucket, key) = match trimmed.split_once('/') {
        Some((b, k)) => (b.to_string(), percent_decode(k)),
        None => (trimmed.to_string(), String::new()),
    };
    let head_only = req.method == "HEAD";
    match req.method.as_str() {
        "PUT" => {
            if stub.fail_put_buckets.lock().unwrap().contains(&bucket) {
                respond(&mut stream, 500, &error_xml("InternalError", "injected"), false);
                return;
            }
            stub
                .objects
                .lock()
                .unwrap()
                .insert((bucket, key), req.body.clone());
            respond(&mut stream, 200, &[], false);
        }
        "GET" if key.is_empty() => {
            let params = query_params(&req.query);
            let prefix = params.get("prefix").cloned().unwrap_or_default();
            let objects = stub.objects.lock().unwrap();
            let mut keys: Vec<&String> = objects
                .keys()
                .filter(|(b, k)| b == &bucket && k.starts_with(&prefix))
                .map(|(_, k)| k)
                .collect();
            keys.sort();
            let mut xml = String::from(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">",
            );
            xml.push_str(&format!("<Name>{bucket}</Name><IsTruncated>false</IsTruncated>"));
            for k in keys {
                xml.push_str(&format!("<Contents><Key>{k}</Key></Contents>"));
            }
            xml.push_str("</ListBucketResult>");
            respond(&mut stream, 200, xml.as_bytes(), false);
        }
        "GET" => {
            stub.gets.fetch_add(1, Ordering::SeqCst);
            let found = stub.objects.lock().unwrap().get(&(bucket, key)).cloned();
            match found {
                Some(bytes) => respond(&mut stream, 200, &bytes, false),
                None => respond(&mut stream, 404, &error_xml("NoSuchKey", "no such key"), false),
            }
        }
        "HEAD" => {
            let found = stub.objects.lock().unwrap().get(&(bucket, key)).cloned();
            match found {
                Some(bytes) => respond(&mut stream, 200, &bytes, true),
                None => respond(&mut stream, 404, &[], true),
            }
        }
        "DELETE" => {
            stub.objects.lock().unwrap().remove(&(bucket, key));
            respond(&mut stream, 204, &[], false);
        }
        _ => respond(&mut stream, 400, &error_xml("BadRequest", "unsupported"), false),
    }
}

fn stub_config(addr: &str, bucket: &str) -> BucketConfig {
    let mut cfg = BucketConfig::new(StorageVendor::Kodo, bucket, "cn-east-1", AK, SK);
    cfg.endpoint = Some(addr.to_string());
    cfg
}

fn bucket_object_count(stub: &Stub, bucket: &str) -> usize {
    stub.objects
        .lock()
        .unwrap()
        .keys()
        .filter(|(b, _)| b == bucket)
        .count()
}

// ----------------------------------------------------------------
// Tests

#[test]
fn round_trip_against_verifying_stub() {
    let run = start_stub();
    let store = S3BlobStore::new(&stub_config(&run.addr, "solo")).unwrap();
    let h = hash_of(1);
    assert!(!store.exists(&h).unwrap());
    store.put(&h, b"hello cloud").unwrap();
    assert!(store.exists(&h).unwrap());
    assert_eq!(store.get(&h).unwrap(), b"hello cloud".to_vec());
    assert_eq!(store.list().unwrap(), vec![h.clone()]);
    store.delete(&h).unwrap();
    assert!(!store.exists(&h).unwrap());
    assert!(store.get(&h).is_err());
}

#[test]
fn wrong_secret_is_rejected_by_signature() {
    let run = start_stub();
    let mut cfg = stub_config(&run.addr, "solo");
    cfg.secret_key = "wrongsecret".to_string();
    let store = S3BlobStore::new(&cfg).unwrap();
    let err = store.put(&hash_of(2), b"x").unwrap_err();
    assert!(
        err.contains("SignatureDoesNotMatch"),
        "vendor error code should surface, got: {err}"
    );
}

#[test]
fn probe_round_trip() {
    let run = start_stub();
    let store = S3BlobStore::new(&stub_config(&run.addr, "solo")).unwrap();
    store.probe().unwrap();
    // The probe object cleans up after itself.
    assert_eq!(bucket_object_count(&run.stub, "solo"), 0);
    let mut bad = stub_config(&run.addr, "solo");
    bad.access_key = "NOPE".to_string();
    let bad_store = S3BlobStore::new(&bad).unwrap();
    assert!(bad_store.probe().is_err());
}

#[test]
fn presign_url_shape() {
    let run = start_stub();
    let store = S3BlobStore::new(&stub_config(&run.addr, "solo")).unwrap();
    let h = hash_of(9);
    let url = store.presign_get(&h, 600).expect("s3 stores sign");
    assert!(url.contains("X-Amz-Algorithm=AWS4-HMAC-SHA256"), "{url}");
    assert!(url.contains("X-Amz-Expires=600"), "{url}");
    assert!(url.contains("X-Amz-Signature="), "{url}");
    // Path style: endpoint / bucket / prefixed key.
    assert!(url.contains(&format!("/solo/qimu/{}/{h}.bin", &h[..2])), "{url}");
}

#[test]
fn pool_balanced_across_two_buckets() {
    let run = start_stub();
    let pool = PoolBlobStore::from_buckets(
        vec![stub_config(&run.addr, "ba"), stub_config(&run.addr, "bb")],
        vec![],
        None,
    )
    .unwrap();
    for i in 0..60 {
        pool.put(&hash_of(i), b"payload").unwrap();
    }
    let (na, nb) = (
        bucket_object_count(&run.stub, "ba"),
        bucket_object_count(&run.stub, "bb"),
    );
    assert_eq!(na + nb, 60);
    assert!(na > 0 && nb > 0, "writes should spread, got {na}/{nb}");
    // Every object reads back through the pool, and the
    // union listing is complete and duplicate-free.
    for i in 0..60 {
        assert_eq!(pool.get(&hash_of(i)).unwrap(), b"payload".to_vec());
    }
    let listed = pool.list().unwrap();
    assert_eq!(listed.len(), 60);
    // Probe sees both members healthy.
    let probes = pool.probe_all();
    assert_eq!(probes.len(), 2);
    assert!(probes.iter().all(|(_, r)| r.is_ok()));
}

#[test]
fn pool_primary_takes_all_and_read_falls_back() {
    let run = start_stub();
    // An object that only exists in bucket ba.
    let solo_ba = S3BlobStore::new(&stub_config(&run.addr, "ba")).unwrap();
    let stray = hash_of(777);
    solo_ba.put(&stray, b"stray").unwrap();

    let pool = PoolBlobStore::from_buckets(
        vec![stub_config(&run.addr, "ba"), stub_config(&run.addr, "bb")],
        vec![],
        Some(1),
    )
    .unwrap();
    for i in 0..10 {
        pool.put(&hash_of(i), b"main").unwrap();
    }
    // Primary is bb (index 1): all new writes landed
    // there; ba holds only the stray.
    assert_eq!(bucket_object_count(&run.stub, "bb"), 10);
    assert_eq!(bucket_object_count(&run.stub, "ba"), 1);
    // The stray is not at home (home = primary bb) but
    // the read fallback finds it in ba.
    assert_eq!(pool.get(&stray).unwrap(), b"stray".to_vec());
}

#[test]
fn pool_spills_when_home_bucket_fails() {
    let run = start_stub();
    run.stub
        .fail_put_buckets
        .lock()
        .unwrap()
        .insert("ba".to_string());
    let pool = PoolBlobStore::from_buckets(
        vec![stub_config(&run.addr, "ba"), stub_config(&run.addr, "bb")],
        vec![],
        Some(0),
    )
    .unwrap();
    let h = hash_of(42);
    pool.put(&h, b"spilled").unwrap();
    assert_eq!(bucket_object_count(&run.stub, "ba"), 0);
    assert_eq!(bucket_object_count(&run.stub, "bb"), 1);
    assert_eq!(pool.get(&h).unwrap(), b"spilled".to_vec());
}

#[test]
fn cache_hit_skips_the_second_cloud_get() {
    let run = start_stub();
    let inner: Arc<dyn BlobStore> =
        Arc::new(S3BlobStore::new(&stub_config(&run.addr, "solo")).unwrap());
    let dir = std::env::temp_dir().join(format!("qimu-cache-it-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cache = CachedBlobStore::new(inner, dir.clone(), 1 << 20);
    let h = hash_of(5);
    cache.put(&h, b"cached bytes").unwrap();
    // Count cloud GETs across two reads of an object
    // that exists only in the cloud: the first read
    // fetches and backfills, the second must be served
    // from the cache.
    let h2 = hash_of(6);
    let solo = S3BlobStore::new(&stub_config(&run.addr, "solo")).unwrap();
    solo.put(&h2, b"cloud only").unwrap();
    let before = run.stub.gets.load(Ordering::SeqCst);
    assert_eq!(cache.get(&h2).unwrap(), b"cloud only".to_vec());
    assert_eq!(cache.get(&h2).unwrap(), b"cloud only".to_vec());
    let after = run.stub.gets.load(Ordering::SeqCst);
    assert_eq!(after - before, 1, "second read must be a cache hit");
    let _ = std::fs::remove_dir_all(&dir);
}
