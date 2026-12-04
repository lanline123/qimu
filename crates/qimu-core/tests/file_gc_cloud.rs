//! Orphan file sweep (F9) against a cloud backend:
//! end-to-end GC behavior when the store's blob backend
//! is a bucket pool over stub S3 servers (object-storage
//! E line, 2026-12-04). The pool is two member buckets
//! plus one retired bucket, all on one signature-
//! verifying stub (the stub machinery is the blob_s3.rs
//! one: it independently recomputes every request's
//! SigV4 and rejects bad ones).
//!
//! What is pinned here, beyond the local coverage in
//! file_gc.rs (whose reference-set and grace rules are
//! NOT re-decided — they are exercised unchanged):
//!
//! * pool enumeration really covers members + retired
//!   (B line's claim, pinned — not taken on faith), with
//!   dedup and the same key-shape discipline as the
//!   local walk (foreign prefixes, probe keys and
//!   malformed keys are not content objects);
//! * a referenced object whose only copy lives in the
//!   retired bucket is never deleted — and the report's
//!   scanned count proves the pass actually saw it;
//! * an unreferenced object is deleted after the grace
//!   window wherever it lives (retired included), with
//!   freed bytes accounted from the object itself;
//! * the candidate ledger rescues and clears under
//!   cloud enumeration exactly as under the local walk;
//! * if any bucket cannot be enumerated the sweep
//!   fails whole and deletes nothing — partial
//!   enumeration must never turn into wrongful
//!   deletion, and the ledger survives the failed pass;
//! * the throttled trigger's slot is per backend kind:
//!   Store::open's tail pass always runs against the
//!   local backend (the server swaps its pool in only
//!   afterwards), so a shared slot would starve the
//!   cloud sweep forever; a failed cloud sweep consumes
//!   its slot and stays best-effort (the store opens
//!   and works regardless).

use hmac::{Hmac, Mac};
use qimu_core::blob::BlobStore;
use qimu_core::blob_s3::{BucketConfig, PoolBlobStore, S3BlobStore, StorageVendor};
use qimu_core::store::Store;
use qimu_core::store_gc::FILE_GC_GRACE_MS;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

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

// ----------------------------------------------------------------
// The stub (from tests/blob_s3.rs: path-style, verifies
// every request's SigV4 independently)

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
    haystack.windows(needle.len()).position(|w| w == needle)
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
        respond(
            &mut stream,
            403,
            &error_xml("SignatureDoesNotMatch", "bad signature"),
            false,
        );
        return;
    }
    // Path style: /{bucket}/{key...}; a bare /{bucket}
    // is the bucket operation (list).
    let trimmed = req.path.trim_start_matches('/');
    let (bucket, key) = match trimmed.split_once('/') {
        Some((b, k)) => (b.to_string(), percent_decode(k)),
        None => (trimmed.to_string(), String::new()),
    };
    match req.method.as_str() {
        "PUT" => {
            if stub.fail_put_buckets.lock().unwrap().contains(&bucket) {
                respond(&mut stream, 500, &error_xml("InternalError", "injected"), false);
                return;
            }
            stub.objects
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

/// The standard pool for the GC tests: members ba + bb,
/// retired br, no primary (hash-balanced writes).
fn make_pool(run: &Running) -> PoolBlobStore {
    PoolBlobStore::from_buckets(
        vec![stub_config(&run.addr, "ba"), stub_config(&run.addr, "bb")],
        vec![stub_config(&run.addr, "br")],
        None,
    )
    .unwrap()
}

fn solo(run: &Running, bucket: &str) -> S3BlobStore {
    S3BlobStore::new(&stub_config(&run.addr, bucket)).unwrap()
}

// ----------------------------------------------------------------
// Store seeding (the file_gc.rs pattern)

/// A clock far from the real one, so the Store::open
/// hook's real-time pass can never interfere with the
/// explicit-clock passes; GC settings rows are reset
/// after seeding.
const T0: i64 = 4_000_000_000_000;

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("qimu-gccloud-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn raw(root: &Path) -> Connection {
    Connection::open(root.join("qimu.db")).unwrap()
}

fn reset_gc_state(root: &Path) {
    raw(root)
        .execute_batch(
            "DELETE FROM settings WHERE key IN \
             ('file_gc_last_sweep_ms', 'file_gc_last_sweep_cloud_ms', \
              'file_gc_candidates_v1');",
        )
        .unwrap();
}

fn seed_unit_with_version(root: &Path, frag_hash: &str) {
    raw(root)
        .execute_batch(&format!(
            "INSERT INTO units(id, name, group_id, maintainer, created_ms) VALUES('u1', 'U1', 'g1', 'tester', 1);
             INSERT INTO renditions(id, unit_id, form, lang) VALUES('r1', 'u1', 'std', 'zh');
             INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, lang)
               VALUES('v1', 'r1', '1.0.0', 1, 0, 0, 1, 'tester', '', 1, '{frag_hash}', 1, '[]', 'normal', 'zh');"
        ))
        .unwrap();
}

/// Open a store, swap its backend to the stub pool,
/// and start from a blank GC ledger.
fn cloud_store(run: &Running, tag: &str) -> (Store, PathBuf) {
    let root = temp_root(tag);
    let store = Store::open(&root).unwrap();
    store.replace_blob_backend(Arc::new(make_pool(run)));
    reset_gc_state(&root);
    (store, root)
}

fn real_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

// ----------------------------------------------------------------
// Tests

#[test]
fn pool_list_covers_members_and_retired_dedups_and_filters_shapes() {
    let run = start_stub();
    let (ba, bb, br) = (solo(&run, "ba"), solo(&run, "bb"), solo(&run, "br"));
    let h1 = sha256_hex(b"list-one");
    let h2 = sha256_hex(b"list-two");
    let h3 = sha256_hex(b"list-three");
    ba.put(&h1, b"list-one").unwrap();
    bb.put(&h2, b"list-two").unwrap();
    br.put(&h3, b"list-three").unwrap();
    // The same object also survives in the retired
    // bucket: the union lists it once.
    br.put(&h1, b"list-one").unwrap();
    // An object under a foreign prefix in a pool bucket
    // is not this store's business.
    let mut other_cfg = stub_config(&run.addr, "ba");
    other_cfg.prefix = "other/".to_string();
    let other = S3BlobStore::new(&other_cfg).unwrap();
    let h4 = sha256_hex(b"list-four");
    other.put(&h4, b"list-four").unwrap();
    // Malformed keys under our own prefix, planted raw:
    // probe leftovers, a non-hash name, a hash file with
    // no shard directory, and a nested extra segment.
    let h5 = sha256_hex(b"list-five");
    let h6 = sha256_hex(b"list-six");
    {
        let mut objects = run.stub.objects.lock().unwrap();
        objects.insert(
            ("ba".to_string(), "qimu/probe/0123456789abcdef".to_string()),
            b"x".to_vec(),
        );
        objects.insert(
            ("ba".to_string(), "qimu/zz/not-a-hash.bin".to_string()),
            b"x".to_vec(),
        );
        objects.insert(("ba".to_string(), format!("qimu/{h5}.bin")), b"x".to_vec());
        objects.insert(
            ("bb".to_string(), format!("qimu/ab/{h6}.bin/extra")),
            b"x".to_vec(),
        );
    }
    let pool = make_pool(&run);
    let mut listed = pool.list().unwrap();
    listed.sort();
    let mut want = vec![h1, h2, h3];
    want.sort();
    assert_eq!(listed, want);
}

#[test]
fn referenced_object_living_only_in_retired_bucket_is_kept() {
    let run = start_stub();
    let (store, root) = cloud_store(&run, "retired-ref");
    let bytes = b"retired-only-fragment";
    let href = sha256_hex(bytes);
    // The object's only copy sits in the retired bucket
    // (written before the bucket left the pool).
    solo(&run, "br").put(&href, bytes).unwrap();
    seed_unit_with_version(&root, &href);
    let r1 = store.sweep_orphan_files_at(T0).unwrap();
    // Non-vacuous: the pass enumerated exactly that one
    // object and counted the one reference.
    assert_eq!(r1.scanned, 1);
    assert_eq!(r1.referenced, 1);
    assert_eq!(r1.deleted, 0);
    let r2 = store
        .sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS + 1)
        .unwrap();
    assert_eq!(r2.deleted, 0);
    assert_eq!(solo(&run, "br").get(&href).unwrap(), bytes.to_vec());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn orphan_in_retired_bucket_deleted_after_grace_freed_accounted() {
    let run = start_stub();
    let (store, root) = cloud_store(&run, "retired-orphan");
    let bytes = b"retired-orphan-bytes";
    let h = sha256_hex(bytes);
    solo(&run, "br").put(&h, bytes).unwrap();
    let r1 = store.sweep_orphan_files_at(T0).unwrap();
    assert_eq!(r1.scanned, 1);
    assert_eq!(r1.new_candidates, 1);
    assert_eq!(r1.deleted, 0);
    // Inside the window: survives even in a retired
    // bucket.
    let r2 = store
        .sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS - 1)
        .unwrap();
    assert_eq!(r2.deleted, 0);
    assert!(solo(&run, "br").exists(&h).unwrap());
    // Window elapsed and still unreferenced: the pool
    // delete reaches into the retired bucket, and the
    // freed size is the object's own length.
    let r3 = store.sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS).unwrap();
    assert_eq!(r3.deleted, 1);
    assert_eq!(r3.freed_bytes, bytes.len() as u64);
    assert_eq!(r3.candidates, 0);
    assert!(!solo(&run, "br").exists(&h).unwrap());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn member_orphan_deleted_member_referenced_kept() {
    let run = start_stub();
    let (store, root) = cloud_store(&run, "member-mix");
    let ref_bytes = b"member-referenced-fragment";
    let href = sha256_hex(ref_bytes);
    solo(&run, "ba").put(&href, ref_bytes).unwrap();
    seed_unit_with_version(&root, &href);
    let orp_bytes = b"member-orphan-bytes";
    let horp = sha256_hex(orp_bytes);
    solo(&run, "bb").put(&horp, orp_bytes).unwrap();
    let r1 = store.sweep_orphan_files_at(T0).unwrap();
    assert_eq!(r1.scanned, 2);
    assert_eq!(r1.new_candidates, 1);
    let r2 = store.sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS).unwrap();
    assert_eq!(r2.deleted, 1);
    assert_eq!(r2.freed_bytes, orp_bytes.len() as u64);
    assert!(!solo(&run, "bb").exists(&horp).unwrap());
    assert_eq!(solo(&run, "ba").get(&href).unwrap(), ref_bytes.to_vec());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn cloud_candidate_rescued_by_late_reference() {
    let run = start_stub();
    let (store, root) = cloud_store(&run, "rescue");
    // Written through the store (hence through the
    // pool), not yet registered anywhere.
    let h = store.file_put(b"cloud-late-registered").unwrap();
    let r1 = store.sweep_orphan_files_at(T0).unwrap();
    assert_eq!(r1.new_candidates, 1);
    // The reference lands; the next pass rescues the
    // object no matter how much time has passed.
    seed_unit_with_version(&root, &h);
    let r2 = store
        .sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS + 1)
        .unwrap();
    assert_eq!(r2.deleted, 0);
    assert_eq!(r2.candidates, 0);
    let pool = make_pool(&run);
    assert_eq!(pool.get(&h).unwrap(), b"cloud-late-registered".to_vec());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn cloud_candidate_cleared_when_object_vanishes_out_of_band() {
    let run = start_stub();
    let (store, root) = cloud_store(&run, "vanish");
    let h = store.file_put(b"cloud-vanishing-orphan").unwrap();
    let r1 = store.sweep_orphan_files_at(T0).unwrap();
    assert_eq!(r1.new_candidates, 1);
    // Removed by other means (an operator, another
    // tool): the candidacy simply ends, uncounted.
    let holder = if solo(&run, "ba").exists(&h).unwrap() {
        solo(&run, "ba")
    } else {
        solo(&run, "bb")
    };
    holder.delete(&h).unwrap();
    let r2 = store
        .sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS + 1)
        .unwrap();
    assert_eq!(r2.deleted, 0);
    assert_eq!(r2.candidates, 0);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn enumeration_failure_deletes_nothing_and_ledger_survives() {
    let run = start_stub();
    let (store, root) = cloud_store(&run, "fail-safe");
    let bytes = b"fail-safe-orphan";
    let h = sha256_hex(bytes);
    solo(&run, "ba").put(&h, bytes).unwrap();
    let r1 = store.sweep_orphan_files_at(T0).unwrap();
    assert_eq!(r1.new_candidates, 1);
    // One bucket's credentials go bad: its listing (and
    // therefore the pool's) now fails. The sweep must
    // fail whole — a partial enumeration followed by
    // deletions is exactly how referenced objects die.
    let mut bad_cfg = stub_config(&run.addr, "ba");
    bad_cfg.secret_key = "wrongsecret".to_string();
    let bad_pool = PoolBlobStore::from_buckets(vec![bad_cfg], vec![], None).unwrap();
    store.replace_blob_backend(Arc::new(bad_pool));
    let err = store.sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS + 1);
    assert!(err.is_err(), "a bucket that cannot be listed fails the sweep");
    assert_eq!(solo(&run, "ba").get(&h).unwrap(), bytes.to_vec());
    // The failed pass did not touch the ledger either:
    // with a healthy backend again, the candidacy from
    // T0 is still on record and the object is reclaimed
    // on the strength of the original first sighting.
    store.replace_blob_backend(Arc::new(make_pool(&run)));
    let r3 = store
        .sweep_orphan_files_at(T0 + FILE_GC_GRACE_MS + 2)
        .unwrap();
    assert_eq!(r3.deleted, 1);
    assert_eq!(r3.freed_bytes, bytes.len() as u64);
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn maybe_sweep_throttle_slot_is_per_backend() {
    let run = start_stub();
    let root = temp_root("perslot");
    // Store::open's tail pass runs here, against the
    // local backend, and consumes the local throttle
    // slot at the real clock. Deliberately NO reset of
    // the sweep keys below — the pin depends on it.
    let store = Store::open(&root).unwrap();
    store.replace_blob_backend(Arc::new(make_pool(&run)));
    let h = store.file_put(b"cloud-throttle-orphan").unwrap();
    // The cloud backend has its own slot: the trigger
    // the server fires after assembly actually runs,
    // even though the local pass ran a moment ago.
    let ran = store.maybe_sweep_orphan_files().unwrap();
    assert!(
        ran,
        "the cloud sweep must not be starved by the open-time local pass"
    );
    // And it really enumerated the pool: a second call
    // inside the interval is throttled, and the orphan
    // the pass registered is reclaimed once the grace
    // window from its first sighting has elapsed.
    assert!(!store.maybe_sweep_orphan_files().unwrap());
    let r = store
        .sweep_orphan_files_at(real_now_ms() + FILE_GC_GRACE_MS + 1)
        .unwrap();
    assert_eq!(r.deleted, 1);
    assert!(!make_pool(&run).exists(&h).unwrap());
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn maybe_sweep_failure_is_best_effort_and_consumes_its_slot() {
    let run = start_stub();
    let root = temp_root("failsoft");
    let store = Store::open(&root).unwrap();
    let mut bad_cfg = stub_config(&run.addr, "ba");
    bad_cfg.secret_key = "wrongsecret".to_string();
    let bad_pool = PoolBlobStore::from_buckets(vec![bad_cfg], vec![], None).unwrap();
    store.replace_blob_backend(Arc::new(bad_pool));
    // The enumeration fails: the error surfaces for the
    // caller to log (Store::open's tail and the server's
    // post-assembly trigger both do exactly that) —
    // nothing more. The store is unharmed.
    assert!(store.maybe_sweep_orphan_files().is_err());
    // The failed attempt claimed its slot first, so the
    // next trigger inside the interval is a throttled
    // no-op rather than a retry on every open.
    assert!(!store.maybe_sweep_orphan_files().unwrap());
    assert!(store.blob_backend_desc().contains("pool"));
    drop(store);
    // And the library still opens cleanly afterwards.
    let store = Store::open(&root).unwrap();
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
