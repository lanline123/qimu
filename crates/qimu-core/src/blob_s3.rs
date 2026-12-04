//! Cloud blob backends (server object storage B line;
//! design `~/workspace/qimu-objstorage/DESIGN.md` §3/§5,
//! user rulings 2026-12-04).
//!
//! One hand-written synchronous SigV4 S3 client (ureq 2,
//! no async SDK) serves all four vendors — Aliyun OSS,
//! Tencent COS, Qiniu KODO, AWS S3 — with the per-vendor
//! differences (endpoint derivation, addressing style,
//! region handling) collapsed into a preset table on
//! [`StorageVendor`]. On top of the single-bucket store
//! sit two composable layers:
//!
//! - [`PoolBlobStore`]: several buckets form a pool whose
//!   membership can change at any time. Write routing has
//!   two states (user ruling 2026-12-04 08:55): with a
//!   designated primary bucket every new write goes
//!   there; with no primary, writes shard across the pool
//!   by content hash (hashes are uniform, so the split is
//!   even in count and bytes, and reads recompute the
//!   same home — no location index is kept). A read that
//!   misses at home falls back across the rest of the
//!   pool and then the retired buckets (read-only), which
//!   is also what finds objects spilled by a failed write:
//!   a write that fails at home overflows to the next
//!   bucket in the pool. Buckets removed from the pool
//!   stay readable through that fallback while their
//!   objects are lazily re-homed.
//! - [`CachedBlobStore`]: a local disk read cache in
//!   front of any backend (design §2.4). A hit answers
//!   locally — content addressing makes the name the
//!   identity, the same trust model as the local store —
//!   a miss fetches through and backfills. The cap is
//!   configurable; 0 disables the cache.
//!
//! Errors follow the core convention (plain strings, the
//! local backend's shape): a cloud outage is a clear
//! error, never a silent fall back to a local write —
//! an object must never land somewhere the read chain
//! does not expect (design §5.1).

use crate::blob::BlobStore;
use crate::store::SResult;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

type HmacSha256 = Hmac<Sha256>;

const DEFAULT_PREFIX: &str = "qimu/";

// ----------------------------------------------------------------
// Vendor presets (design §3.2/§3.3)

/// One of the four supported object-storage vendors.
/// The S3-compatible surface of each is driven from the
/// preset table here; an admin-supplied endpoint always
/// wins over the derived one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StorageVendor {
    Oss,
    Cos,
    Kodo,
    S3,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Addressing {
    Virtual,
    Path,
}

impl StorageVendor {
    pub fn parse(s: &str) -> Option<StorageVendor> {
        match s {
            "oss" => Some(StorageVendor::Oss),
            "cos" => Some(StorageVendor::Cos),
            "kodo" => Some(StorageVendor::Kodo),
            "s3" => Some(StorageVendor::S3),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            StorageVendor::Oss => "oss",
            StorageVendor::Cos => "cos",
            StorageVendor::Kodo => "kodo",
            StorageVendor::S3 => "s3",
        }
    }

    /// Addressing style per vendor preset (design §3.2):
    /// OSS speaks virtual-hosted only on its S3 surface,
    /// KODO is safest path-style, COS and AWS take
    /// virtual-hosted.
    fn addressing(&self) -> Addressing {
        match self {
            StorageVendor::Kodo => Addressing::Path,
            _ => Addressing::Virtual,
        }
    }

    /// The S3-compatible endpoint for a region when the
    /// admin did not supply one (design §3.3). Note OSS
    /// uses its `s3.oss-` compatibility hostnames, not
    /// the native `oss-` ones, and KODO uses its
    /// `s3-{region}` hosts.
    fn endpoint_for(&self, region: &str) -> String {
        match self {
            StorageVendor::Oss => format!("https://s3.oss-{region}.aliyuncs.com"),
            StorageVendor::Cos => format!("https://cos.{region}.myqcloud.com"),
            StorageVendor::Kodo => format!("https://s3-{region}.qiniucs.com"),
            StorageVendor::S3 => format!("https://s3.{region}.amazonaws.com"),
        }
    }
}

/// Configuration of one bucket. `prefix` is the object
/// key prefix (default `qimu/`); every member of a pool
/// is expected to carry the same prefix — keys must mean
/// the same thing in every bucket for the read fallback
/// to find objects.
#[derive(Clone, Debug)]
pub struct BucketConfig {
    pub vendor: StorageVendor,
    pub bucket: String,
    /// Signing region string, used verbatim (design
    /// §3.3): `cn-hangzhou` for OSS, `ap-guangzhou` for
    /// COS, `cn-east-1` for KODO, the AWS region for S3.
    pub region: String,
    /// Admin-supplied endpoint; `None` derives it from
    /// the vendor preset and the region.
    pub endpoint: Option<String>,
    pub access_key: String,
    pub secret_key: String,
    pub prefix: String,
    /// Force path-style addressing over the vendor
    /// preset (an escape hatch for custom endpoints and
    /// test stubs).
    pub force_path_style: bool,
}

impl BucketConfig {
    pub fn new(
        vendor: StorageVendor,
        bucket: &str,
        region: &str,
        access_key: &str,
        secret_key: &str,
    ) -> BucketConfig {
        BucketConfig {
            vendor,
            bucket: bucket.to_string(),
            region: region.to_string(),
            endpoint: None,
            access_key: access_key.to_string(),
            secret_key: secret_key.to_string(),
            prefix: DEFAULT_PREFIX.to_string(),
            force_path_style: false,
        }
    }

    /// Key prefix with its shape normalized: no leading
    /// slash, exactly one trailing slash, empty stays
    /// empty.
    fn normalized_prefix(&self) -> String {
        let p = self.prefix.trim().trim_start_matches('/');
        if p.is_empty() {
            String::new()
        } else if p.ends_with('/') {
            p.to_string()
        } else {
            format!("{p}/")
        }
    }

    fn validate(&self) -> SResult<()> {
        if self.bucket.trim().is_empty() {
            return Err("storage bucket is empty".to_string());
        }
        if self.region.trim().is_empty() {
            return Err("storage region is empty".to_string());
        }
        if self.access_key.is_empty() || self.secret_key.is_empty() {
            return Err("storage access key / secret key is empty".to_string());
        }
        Ok(())
    }
}

// ----------------------------------------------------------------
// Small pure helpers: hashing, HMAC, time, encoding

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex(&h.finalize())
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

/// The SigV4 signing key chain:
/// HMAC("AWS4"+secret, date) -> region -> "s3" ->
/// "aws4_request".
fn signing_key(secret: &str, date_stamp: &str, region: &str) -> Vec<u8> {
    let k_date = hmac_sha256(format!("AWS4{secret}").as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    hmac_sha256(&k_service, b"aws4_request")
}

/// `(amz_date, date_stamp)` for a moment: SigV4 wants
/// `YYYYMMDDTHHMMSSZ` and `YYYYMMDD` in UTC. Core has no
/// date library, so the civil calendar is computed from
/// the epoch day count directly (Howard Hinnant's
/// algorithm).
fn amz_dates(t: SystemTime) -> (String, String) {
    let secs = t
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let tod = secs % 86_400;
    // Civil from days (Hinnant): shift the epoch to
    // 0000-03-01 so leap days fall at era ends.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    let amz = format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        tod / 3600,
        (tod % 3600) / 60,
        tod % 60
    );
    let stamp = format!("{year:04}{month:02}{day:02}");
    (amz, stamp)
}

/// Percent-encode one path segment's worth of bytes:
/// unreserved characters and `/` pass through (keys are
/// paths, slashes are separators), everything else is
/// `%XX` — the canonical-URI shape S3 expects.
fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Percent-encode a query value: nothing passes through
/// but the unreserved set.
fn encode_query_value(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for b in v.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Minimal XML entity unescape for ListObjectsV2 key
/// text (the five predefined entities only).
fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Pull `<Code>` / `<Message>` out of an S3 error body
/// for the operator-facing error string; the vendor's
/// own code is kept verbatim so a settings-page test can
/// show e.g. SignatureDoesNotMatch / NoSuchBucket.
fn s3_error_text(status: u16, body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    let tag = |name: &str| -> Option<String> {
        let open = format!("<{name}>");
        let close = format!("</{name}>");
        let start = text.find(&open)? + open.len();
        let end = text[start..].find(&close)? + start;
        Some(text[start..end].to_string())
    };
    match (tag("Code"), tag("Message")) {
        (Some(code), Some(msg)) => format!("HTTP {status} {code}: {msg}"),
        (Some(code), None) => format!("HTTP {status} {code}"),
        _ => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                format!("HTTP {status}")
            } else {
                format!("HTTP {status}: {}", &trimmed[..trimmed.len().min(200)])
            }
        }
    }
}

// ----------------------------------------------------------------
// The SigV4 S3 client (raw key operations)

/// A minimal synchronous S3 client over ureq 2: the five
/// operations the blob layer needs, signed with SigV4.
/// Works on raw keys; [`S3BlobStore`] maps blob hashes
/// onto keys.
struct S3Client {
    agent: ureq::Agent,
    vendor: StorageVendor,
    bucket: String,
    region: String,
    /// `scheme://host[:port]` plus any base path the
    /// endpoint carried, no trailing slash.
    endpoint: String,
    /// Just the `host[:port]` part (virtual addressing
    /// prefixes the bucket onto it).
    endpoint_host: String,
    addressing: Addressing,
    access_key: String,
    secret_key: String,
}

impl S3Client {
    fn new(cfg: &BucketConfig) -> SResult<S3Client> {
        cfg.validate()?;
        let raw_endpoint = cfg
            .endpoint
            .clone()
            .filter(|e| !e.trim().is_empty())
            .unwrap_or_else(|| cfg.vendor.endpoint_for(&cfg.region));
        let with_scheme = if raw_endpoint.contains("://") {
            raw_endpoint.trim().to_string()
        } else {
            format!("https://{}", raw_endpoint.trim())
        };
        let endpoint = with_scheme.trim_end_matches('/').to_string();
        let after_scheme = endpoint.split("://").nth(1).unwrap_or(&endpoint);
        let endpoint_host = after_scheme
            .split('/')
            .next()
            .unwrap_or(after_scheme)
            .to_string();
        let addressing = if cfg.force_path_style {
            Addressing::Path
        } else {
            cfg.vendor.addressing()
        };
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(120))
            .timeout_write(Duration::from_secs(120))
            .build();
        Ok(S3Client {
            agent,
            vendor: cfg.vendor,
            bucket: cfg.bucket.clone(),
            region: cfg.region.clone(),
            endpoint,
            endpoint_host,
            addressing,
            access_key: cfg.access_key.clone(),
            secret_key: cfg.secret_key.clone(),
        })
    }

    fn describe(&self) -> String {
        format!(
            "s3:{}/{}/{}",
            self.vendor.as_str(),
            self.region,
            self.bucket
        )
    }

    /// `(url, host header, canonical uri)` for one key
    /// under this client's addressing style.
    fn target(&self, key: &str) -> (String, String, String) {
        let encoded = encode_path(key);
        match self.addressing {
            Addressing::Virtual => {
                let host = format!("{}.{}", self.bucket, self.endpoint_host);
                let scheme = self.endpoint.split("://").next().unwrap_or("https");
                let base_path = self
                    .endpoint
                    .split("://")
                    .nth(1)
                    .and_then(|rest| rest.split_once('/').map(|(_, p)| p.to_string()))
                    .unwrap_or_default();
                let uri = if base_path.is_empty() {
                    format!("/{encoded}")
                } else {
                    format!("/{base_path}/{encoded}")
                };
                (format!("{scheme}://{host}{uri}"), host, uri)
            }
            Addressing::Path => {
                let mut uri = self.endpoint_path_prefix();
                uri.push('/');
                uri.push_str(&self.bucket);
                uri.push('/');
                uri.push_str(&encoded);
                (format!("{}{}", self.endpoint_origin(), uri), self.endpoint_host.clone(), uri)
            }
        }
    }

    fn endpoint_origin(&self) -> String {
        let scheme = self.endpoint.split("://").next().unwrap_or("https");
        format!("{scheme}://{}", self.endpoint_host)
    }

    fn endpoint_path_prefix(&self) -> String {
        self.endpoint
            .split("://")
            .nth(1)
            .and_then(|rest| rest.split_once('/').map(|(_, p)| format!("/{p}")))
            .unwrap_or_default()
    }

    /// The SigV4 Authorization header for one request.
    /// Signed headers are exactly host,
    /// x-amz-content-sha256 and x-amz-date — the set the
    /// caller sets on the wire.
    fn authorization(
        &self,
        method: &str,
        canonical_uri: &str,
        canonical_query: &str,
        host: &str,
        payload_hash: &str,
        now: SystemTime,
    ) -> (String, String) {
        let (amz_date, date_stamp) = amz_dates(now);
        let canonical_headers = format!(
            "host:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n"
        );
        let canonical_request = format!(
            "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\nhost;x-amz-content-sha256;x-amz-date\n{payload_hash}"
        );
        let scope = format!("{date_stamp}/{}/s3/aws4_request", self.region);
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
            sha256_hex(canonical_request.as_bytes())
        );
        let key = signing_key(&self.secret_key, &date_stamp, &self.region);
        let signature = hex(&hmac_sha256(&key, string_to_sign.as_bytes()));
        let authorization = format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature={signature}",
            self.access_key
        );
        (authorization, amz_date)
    }

    /// One signed request. `query` must already be in
    /// canonical (sorted, encoded) form. Returns the
    /// status and body; a transport failure is flagged
    /// so callers can apply the one-retry rule.
    fn exec(
        &self,
        method: &str,
        key: &str,
        query: &str,
        body: Option<&[u8]>,
    ) -> Result<(u16, Vec<u8>), (String, bool)> {
        let (url, host, canonical_uri) = self.target(key);
        let full_url = if query.is_empty() {
            url
        } else {
            format!("{url}?{query}")
        };
        let payload_hash = sha256_hex(body.unwrap_or(&[]));
        let (authorization, amz_date) =
            self.authorization(method, &canonical_uri, query, &host, &payload_hash, SystemTime::now());
        let req = self
            .agent
            .request(method, &full_url)
            .set("x-amz-date", &amz_date)
            .set("x-amz-content-sha256", &payload_hash)
            .set("Authorization", &authorization);
        let result = match body {
            Some(bytes) => req.send_bytes(bytes),
            None => req.call(),
        };
        match result {
            Ok(resp) => {
                let status = resp.status();
                let bytes = if method == "HEAD" {
                    Vec::new()
                } else {
                    let mut buf = Vec::new();
                    use std::io::Read;
                    let _ = resp.into_reader().read_to_end(&mut buf);
                    buf
                };
                Ok((status, bytes))
            }
            Err(ureq::Error::Status(status, resp)) => {
                let bytes = if method == "HEAD" {
                    Vec::new()
                } else {
                    resp.into_string().unwrap_or_default().into_bytes()
                };
                Ok((status, bytes))
            }
            Err(ureq::Error::Transport(t)) => Err((format!("{t}"), true)),
        }
    }

    /// exec with the design §5.1 retry rule: one retry on
    /// a transport failure (every operation here is
    /// idempotent); an HTTP status is a definitive answer
    /// and is never retried.
    fn exec_retry(
        &self,
        method: &str,
        key: &str,
        query: &str,
        body: Option<&[u8]>,
    ) -> SResult<(u16, Vec<u8>)> {
        match self.exec(method, key, query, body) {
            Ok(done) => Ok(done),
            Err((first, retryable)) => {
                if !retryable {
                    return Err(first);
                }
                match self.exec(method, key, query, body) {
                    Ok(done) => Ok(done),
                    Err((second, _)) => Err(second),
                }
            }
        }
    }

    fn expect_2xx(&self, op: &str, key: &str, status: u16, body: &[u8]) -> SResult<()> {
        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(format!(
                "s3 {} {} on {}: {}",
                op,
                key,
                self.describe(),
                s3_error_text(status, body)
            ))
        }
    }

    fn put_key(&self, key: &str, bytes: &[u8]) -> SResult<()> {
        let (status, body) = self.exec_retry("PUT", key, "", Some(bytes))?;
        self.expect_2xx("put", key, status, &body)
    }

    fn get_key(&self, key: &str) -> SResult<Vec<u8>> {
        let (status, body) = self.exec_retry("GET", key, "", None)?;
        self.expect_2xx("get", key, status, &body)?;
        Ok(body)
    }

    fn head_key(&self, key: &str) -> SResult<bool> {
        let (status, body) = self.exec_retry("HEAD", key, "", None)?;
        match status {
            200 => Ok(true),
            404 => Ok(false),
            _ => {
                self.expect_2xx("head", key, status, &body)?;
                Ok(false)
            }
        }
    }

    fn delete_key(&self, key: &str) -> SResult<()> {
        let (status, body) = self.exec_retry("DELETE", key, "", None)?;
        // S3 delete is idempotent (204 even for a missing
        // key); any 2xx is success.
        self.expect_2xx("delete", key, status, &body)
    }

    /// All keys under `prefix`, following ListObjectsV2
    /// pagination to the end.
    fn list_keys(&self, prefix: &str) -> SResult<Vec<String>> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            // Canonical query: parameters sorted by name
            // (continuation-token < list-type < prefix).
            let mut query = String::new();
            if let Some(t) = &token {
                query.push_str(&format!("continuation-token={}&", encode_query_value(t)));
            }
            query.push_str(&format!(
                "list-type=2&prefix={}",
                encode_query_value(prefix)
            ));
            // ListObjects is a bucket operation: the key
            // is empty, the path is the bucket root.
            let (status, body) = self.exec_retry("GET", "", &query, None)?;
            self.expect_2xx("list", prefix, status, &body)?;
            let text = String::from_utf8_lossy(&body);
            for chunk in text.split("<Key>").skip(1) {
                if let Some(end) = chunk.find("</Key>") {
                    out.push(xml_unescape(&chunk[..end]));
                }
            }
            let truncated = text.contains("<IsTruncated>true</IsTruncated>");
            if !truncated {
                break;
            }
            token = text
                .split("<NextContinuationToken>")
                .nth(1)
                .and_then(|rest| rest.split("</NextContinuationToken>").next())
                .map(|s| xml_unescape(s));
            if token.is_none() {
                break;
            }
        }
        Ok(out)
    }

    /// A signed GET URL for one key (query-string SigV4),
    /// valid for `expires_secs`.
    fn presign_get_key(&self, key: &str, expires_secs: u64) -> String {
        let (url, host, canonical_uri) = self.target(key);
        let (amz_date, date_stamp) = amz_dates(SystemTime::now());
        let scope = format!("{date_stamp}/{}/s3/aws4_request", self.region);
        let credential = encode_query_value(&format!("{}/{}", self.access_key, scope));
        let query = format!(
            "X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential={credential}&X-Amz-Date={amz_date}&X-Amz-Expires={expires_secs}&X-Amz-SignedHeaders=host"
        );
        let canonical_request = format!(
            "GET\n{canonical_uri}\n{query}\nhost:{host}\n\nhost\nUNSIGNED-PAYLOAD"
        );
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
            sha256_hex(canonical_request.as_bytes())
        );
        let key_bytes = signing_key(&self.secret_key, &date_stamp, &self.region);
        let signature = hex(&hmac_sha256(&key_bytes, string_to_sign.as_bytes()));
        format!("{url}?{query}&X-Amz-Signature={signature}")
    }
}

// ----------------------------------------------------------------
// One bucket as a BlobStore

/// A single cloud bucket behind the blob trait. Keys
/// mirror the local layout under the configured prefix:
/// `<prefix><first-2-hex>/<hash>.bin`.
pub struct S3BlobStore {
    client: S3Client,
    prefix: String,
}

impl S3BlobStore {
    pub fn new(cfg: &BucketConfig) -> SResult<S3BlobStore> {
        Ok(S3BlobStore {
            client: S3Client::new(cfg)?,
            prefix: cfg.normalized_prefix(),
        })
    }

    fn key(&self, hash: &str) -> String {
        let sub = if hash.len() >= 2 { &hash[..2] } else { "00" };
        format!("{}{}/{}.bin", self.prefix, sub, hash)
    }

    /// The connectivity probe the settings surface runs
    /// before a configuration may go live (design §4):
    /// PUT a small probe object, HEAD it, GET it back
    /// and compare, DELETE it. The first failing step
    /// names itself in the error.
    pub fn probe(&self) -> SResult<()> {
        let token: u64 = rand::random();
        let key = format!("{}probe/{token:016x}", self.prefix);
        let payload = b"qimu storage probe";
        self.client
            .put_key(&key, payload)
            .map_err(|e| format!("probe put: {e}"))?;
        let cleanup = |s: &S3BlobStore| {
            let _ = s.client.delete_key(&key);
        };
        if !self.client.head_key(&key).map_err(|e| format!("probe head: {e}"))? {
            cleanup(self);
            return Err("probe head: object not visible after put".to_string());
        }
        let back = self.client.get_key(&key).map_err(|e| format!("probe get: {e}"))?;
        if back != payload {
            cleanup(self);
            return Err("probe get: payload mismatch".to_string());
        }
        self.client
            .delete_key(&key)
            .map_err(|e| format!("probe delete: {e}"))?;
        Ok(())
    }
}

impl BlobStore for S3BlobStore {
    fn put(&self, hash: &str, bytes: &[u8]) -> SResult<()> {
        self.client.put_key(&self.key(hash), bytes)
    }

    fn get(&self, hash: &str) -> SResult<Vec<u8>> {
        self.client.get_key(&self.key(hash))
    }

    fn exists(&self, hash: &str) -> SResult<bool> {
        self.client.head_key(&self.key(hash))
    }

    fn delete(&self, hash: &str) -> SResult<()> {
        self.client.delete_key(&self.key(hash))
    }

    fn list(&self) -> SResult<Vec<String>> {
        let keys = self.client.list_keys(&self.prefix)?;
        let mut out = Vec::new();
        for key in keys {
            // Undo the key shape: strip the prefix, then
            // `<2hex>/<hash>.bin`; anything else under the
            // prefix (probe objects included) is not a
            // content object.
            let Some(rest) = key.strip_prefix(&self.prefix) else {
                continue;
            };
            let Some((_, file)) = rest.split_once('/') else {
                continue;
            };
            let Some(stem) = file.strip_suffix(".bin") else {
                continue;
            };
            if is_blob_hash(stem) {
                out.push(stem.to_string());
            }
        }
        Ok(out)
    }

    fn describe(&self) -> String {
        self.client.describe()
    }

    fn presign_get(&self, hash: &str, expires_secs: u64) -> Option<String> {
        Some(self.client.presign_get_key(&self.key(hash), expires_secs))
    }
}

/// The blob hash shape rule, shared with the local
/// backend's listing (64 lowercase hex chars).
fn is_blob_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// ----------------------------------------------------------------
// The bucket pool (user rulings 2026-12-04 08:53-08:55)

/// Several buckets as one backend. See the module doc
/// for the routing rules; in short: primary set -> all
/// writes land there, no primary -> writes shard by
/// content hash, reads try home first then fall back
/// across the pool and the retired buckets, a failed
/// write spills to the next bucket.
pub struct PoolBlobStore {
    members: Vec<Arc<dyn BlobStore>>,
    retired: Vec<Arc<dyn BlobStore>>,
    primary: Option<usize>,
    /// Concrete handles kept when the pool was built
    /// from S3 stores, for `probe_all`. Empty for a pool
    /// built from generic backends.
    s3_members: Vec<Arc<S3BlobStore>>,
}

impl PoolBlobStore {
    pub fn new(
        members: Vec<Arc<dyn BlobStore>>,
        retired: Vec<Arc<dyn BlobStore>>,
        primary: Option<usize>,
    ) -> SResult<PoolBlobStore> {
        if members.is_empty() {
            return Err("storage pool needs at least one bucket".to_string());
        }
        if let Some(p) = primary {
            if p >= members.len() {
                return Err("storage pool primary index out of range".to_string());
            }
        }
        Ok(PoolBlobStore {
            members,
            retired,
            primary,
            s3_members: Vec::new(),
        })
    }

    /// Build a pool from concrete bucket configurations
    /// (the server assembly's path): every member is an
    /// S3 store, probeable via `probe_all`.
    pub fn from_buckets(
        members: Vec<BucketConfig>,
        retired: Vec<BucketConfig>,
        primary: Option<usize>,
    ) -> SResult<PoolBlobStore> {
        let mut s3_members = Vec::new();
        let mut dyn_members: Vec<Arc<dyn BlobStore>> = Vec::new();
        for cfg in &members {
            let store = Arc::new(S3BlobStore::new(cfg)?);
            s3_members.push(store.clone());
            dyn_members.push(store);
        }
        let mut dyn_retired: Vec<Arc<dyn BlobStore>> = Vec::new();
        for cfg in &retired {
            dyn_retired.push(Arc::new(S3BlobStore::new(cfg)?));
        }
        let mut pool = PoolBlobStore::new(dyn_members, dyn_retired, primary)?;
        pool.s3_members = s3_members;
        Ok(pool)
    }

    /// Probe every pool member (the retired buckets are
    /// read-only and not probed). One `(describe, result)`
    /// per member, in pool order.
    pub fn probe_all(&self) -> Vec<(String, SResult<()>)> {
        self.s3_members
            .iter()
            .map(|s| (s.describe(), s.probe()))
            .collect()
    }

    /// The member a hash routes to under the current
    /// write state: the primary if one is set, else the
    /// hash shard.
    fn home(&self, hash: &str) -> usize {
        if let Some(p) = self.primary {
            return p;
        }
        let n = self.members.len() as u64;
        if n <= 1 {
            return 0;
        }
        // First 8 bytes of the hash as a big-endian
        // number; hashes are uniform, so shards are even.
        let mut v: u64 = 0;
        for b in hash.bytes().take(16) {
            let digit = (b as char).to_digit(16).unwrap_or(0) as u64;
            v = (v << 4) | digit;
        }
        (v % n) as usize
    }

    /// Read order for one hash: home, the rest of the
    /// pool in configuration order, then the retired
    /// buckets. Indexes are into `members` first, then
    /// `retired` offset by `members.len()`.
    fn read_chain(&self, hash: &str) -> Vec<usize> {
        let total = self.members.len() + self.retired.len();
        let mut order = Vec::with_capacity(total);
        let home = self.home(hash);
        order.push(home);
        for i in 0..self.members.len() {
            if i != home {
                order.push(i);
            }
        }
        for j in 0..self.retired.len() {
            order.push(self.members.len() + j);
        }
        order
    }

    fn at(&self, idx: usize) -> &Arc<dyn BlobStore> {
        if idx < self.members.len() {
            &self.members[idx]
        } else {
            &self.retired[idx - self.members.len()]
        }
    }

    /// Write order: home first (the spill target order
    /// after a failure), then the rest of the pool.
    /// Retired buckets never receive writes.
    fn write_chain(&self, hash: &str) -> Vec<usize> {
        let mut order = vec![self.home(hash)];
        for i in 0..self.members.len() {
            if i != order[0] {
                order.push(i);
            }
        }
        order
    }
}

impl BlobStore for PoolBlobStore {
    fn put(&self, hash: &str, bytes: &[u8]) -> SResult<()> {
        let mut first_err: Option<String> = None;
        for idx in self.write_chain(hash) {
            match self.at(idx).put(hash, bytes) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }
        Err(first_err.unwrap_or_else(|| "storage pool write failed".to_string()))
    }

    fn get(&self, hash: &str) -> SResult<Vec<u8>> {
        let mut home_err: Option<String> = None;
        for (pos, idx) in self.read_chain(hash).into_iter().enumerate() {
            match self.at(idx).get(hash) {
                Ok(bytes) => return Ok(bytes),
                Err(e) => {
                    if pos == 0 {
                        home_err = Some(e);
                    }
                }
            }
        }
        Err(home_err.unwrap_or_else(|| format!("file {hash}: not in any pool bucket")))
    }

    fn exists(&self, hash: &str) -> SResult<bool> {
        let mut first_err: Option<String> = None;
        for idx in self.read_chain(hash) {
            match self.at(idx).exists(hash) {
                Ok(true) => return Ok(true),
                Ok(false) => {}
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(false),
        }
    }

    fn delete(&self, hash: &str) -> SResult<()> {
        // Everywhere it may live: pool and retired alike.
        let mut first_err: Option<String> = None;
        for idx in 0..(self.members.len() + self.retired.len()) {
            if let Err(e) = self.at(idx).delete(hash) {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn list(&self) -> SResult<Vec<String>> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut out = Vec::new();
        for idx in 0..(self.members.len() + self.retired.len()) {
            for hash in self.at(idx).list()? {
                if seen.insert(hash.clone()) {
                    out.push(hash);
                }
            }
        }
        Ok(out)
    }

    fn describe(&self) -> String {
        let members: Vec<String> = self.members.iter().map(|m| m.describe()).collect();
        let primary = match self.primary {
            Some(p) => format!(", primary={p}"),
            None => ", balanced".to_string(),
        };
        if self.retired.is_empty() {
            format!("pool[{}]{primary}", members.join(", "))
        } else {
            let retired: Vec<String> = self.retired.iter().map(|m| m.describe()).collect();
            format!(
                "pool[{}]{primary} + retired[{}]",
                members.join(", "),
                retired.join(", ")
            )
        }
    }

    fn presign_get(&self, hash: &str, expires_secs: u64) -> Option<String> {
        for idx in self.read_chain(hash) {
            if let Some(url) = self.at(idx).presign_get(hash, expires_secs) {
                return Some(url);
            }
        }
        None
    }
}

// ----------------------------------------------------------------
// Local read cache in front of a cloud backend (design §2.4)

/// A disk cache wrapping any backend: same content
/// layout as the local store, under its own directory
/// (`files-cache/` at the server assembly). Reads check
/// the cache first; a miss fetches through and
/// backfills; writes go through and backfill. Eviction
/// is least-recently-used by file mtime, run after a
/// backfill pushes the total over the cap. A cap of 0
/// disables the cache (pure pass-through).
pub struct CachedBlobStore {
    inner: Arc<dyn BlobStore>,
    dir: PathBuf,
    max_bytes: u64,
}

impl CachedBlobStore {
    pub fn new(inner: Arc<dyn BlobStore>, dir: PathBuf, max_bytes: u64) -> CachedBlobStore {
        CachedBlobStore {
            inner,
            dir,
            max_bytes,
        }
    }

    fn enabled(&self) -> bool {
        self.max_bytes > 0
    }

    fn path(&self, hash: &str) -> PathBuf {
        let sub = if hash.len() >= 2 { &hash[..2] } else { "00" };
        self.dir.join(sub).join(format!("{hash}.bin"))
    }

    fn cache_read(&self, hash: &str) -> Option<Vec<u8>> {
        let path = self.path(hash);
        let bytes = std::fs::read(&path).ok()?;
        // A cache hit is a use: refresh the mtime the
        // LRU eviction reads.
        if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&path) {
            let _ = f.set_modified(SystemTime::now());
        }
        Some(bytes)
    }

    fn cache_write(&self, hash: &str, bytes: &[u8]) {
        let path = self.path(hash);
        if path.exists() {
            return;
        }
        if let Some(parent) = path.parent() {
            if std::fs::create_dir_all(parent).is_err() {
                return;
            }
        }
        if craft_atomic::atomic_write(&path, bytes).is_ok() {
            self.evict();
        }
    }

    /// Drop least-recently-used entries until the cache
    /// is back under its cap. Best-effort throughout: a
    /// cache that cannot be swept simply stays over.
    fn evict(&self) {
        let mut entries: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
        let mut total: u64 = 0;
        if let Ok(subs) = std::fs::read_dir(&self.dir) {
            for sub in subs.flatten() {
                if !sub.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    continue;
                }
                let Ok(files) = std::fs::read_dir(sub.path()) else {
                    continue;
                };
                for entry in files.flatten() {
                    let Ok(meta) = entry.metadata() else { continue };
                    if !meta.is_file() {
                        continue;
                    }
                    let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                    total += meta.len();
                    entries.push((mtime, meta.len(), entry.path()));
                }
            }
        }
        if total <= self.max_bytes {
            return;
        }
        entries.sort_by_key(|(mtime, _, _)| *mtime);
        for (_, len, path) in entries {
            if total <= self.max_bytes {
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(len);
            }
        }
    }
}

impl BlobStore for CachedBlobStore {
    fn put(&self, hash: &str, bytes: &[u8]) -> SResult<()> {
        self.inner.put(hash, bytes)?;
        if self.enabled() {
            self.cache_write(hash, bytes);
        }
        Ok(())
    }

    fn get(&self, hash: &str) -> SResult<Vec<u8>> {
        if self.enabled() {
            if let Some(bytes) = self.cache_read(hash) {
                return Ok(bytes);
            }
        }
        let bytes = self.inner.get(hash)?;
        if self.enabled() {
            self.cache_write(hash, &bytes);
        }
        Ok(bytes)
    }

    fn exists(&self, hash: &str) -> SResult<bool> {
        if self.enabled() && self.path(hash).exists() {
            return Ok(true);
        }
        self.inner.exists(hash)
    }

    fn delete(&self, hash: &str) -> SResult<()> {
        self.inner.delete(hash)?;
        if self.enabled() {
            let _ = std::fs::remove_file(self.path(hash));
        }
        Ok(())
    }

    fn list(&self) -> SResult<Vec<String>> {
        // The cache is not authoritative; enumeration is
        // the inner backend's business (GC correctness).
        self.inner.list()
    }

    fn describe(&self) -> String {
        if self.enabled() {
            format!("cached({})", self.inner.describe())
        } else {
            self.inner.describe()
        }
    }

    fn presign_get(&self, hash: &str, expires_secs: u64) -> Option<String> {
        // A signed URL points at the cloud by definition;
        // the cache has no say in it.
        self.inner.presign_get(hash, expires_secs)
    }
}

// ----------------------------------------------------------------
// Unit tests for the pure pieces (the network round trip
// against a verifying stub lives in tests/blob_s3.rs)

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[test]
    fn hmac_matches_rfc4231_case1() {
        // RFC 4231 test case 1: key = 20 x 0x0b,
        // data = "Hi There".
        let out = hmac_sha256(&[0x0b; 20], b"Hi There");
        assert_eq!(
            hex(&out),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }

    #[test]
    fn dates_format_utc() {
        let (amz, stamp) = amz_dates(SystemTime::UNIX_EPOCH);
        assert_eq!(amz, "19700101T000000Z");
        assert_eq!(stamp, "19700101");
        // 1700000000 = 2023-11-14T22:13:20Z.
        let (amz, stamp) = amz_dates(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000));
        assert_eq!(amz, "20231114T221320Z");
        assert_eq!(stamp, "20231114");
        // Leap day: 1709164800 = 2024-02-29T00:00:00Z.
        let (amz, _) = amz_dates(SystemTime::UNIX_EPOCH + Duration::from_secs(1_709_164_800));
        assert_eq!(amz, "20240229T000000Z");
    }

    #[test]
    fn preset_endpoints_per_vendor() {
        assert_eq!(
            StorageVendor::Oss.endpoint_for("cn-hangzhou"),
            "https://s3.oss-cn-hangzhou.aliyuncs.com"
        );
        assert_eq!(
            StorageVendor::Cos.endpoint_for("ap-guangzhou"),
            "https://cos.ap-guangzhou.myqcloud.com"
        );
        assert_eq!(
            StorageVendor::Kodo.endpoint_for("cn-east-1"),
            "https://s3-cn-east-1.qiniucs.com"
        );
        assert_eq!(
            StorageVendor::S3.endpoint_for("us-east-1"),
            "https://s3.us-east-1.amazonaws.com"
        );
        assert_eq!(StorageVendor::Oss.addressing(), Addressing::Virtual);
        assert_eq!(StorageVendor::Cos.addressing(), Addressing::Virtual);
        assert_eq!(StorageVendor::Kodo.addressing(), Addressing::Path);
        assert_eq!(StorageVendor::S3.addressing(), Addressing::Virtual);
    }

    fn client(vendor: StorageVendor, endpoint: &str) -> S3Client {
        let mut cfg = BucketConfig::new(vendor, "mybucket", "cn-east-1", "AKID", "secret");
        cfg.endpoint = Some(endpoint.to_string());
        S3Client::new(&cfg).unwrap()
    }

    #[test]
    fn target_virtual_and_path_styles() {
        let c = client(StorageVendor::S3, "http://127.0.0.1:9999");
        let (url, host, uri) = c.target("qimu/ab/abc.bin");
        assert_eq!(host, "mybucket.127.0.0.1:9999");
        assert_eq!(uri, "/qimu/ab/abc.bin");
        assert_eq!(url, "http://mybucket.127.0.0.1:9999/qimu/ab/abc.bin");

        let c = client(StorageVendor::Kodo, "http://127.0.0.1:9999");
        let (url, host, uri) = c.target("qimu/ab/abc.bin");
        assert_eq!(host, "127.0.0.1:9999");
        assert_eq!(uri, "/mybucket/qimu/ab/abc.bin");
        assert_eq!(url, "http://127.0.0.1:9999/mybucket/qimu/ab/abc.bin");
    }

    #[test]
    fn authorization_uses_the_canonical_shape() {
        let c = client(StorageVendor::S3, "https://s3.us-east-1.amazonaws.com");
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let payload_hash = sha256_hex(b"");
        let (auth, amz_date) = c.authorization(
            "GET",
            "/qimu/ab/abc.bin",
            "",
            "mybucket.s3.us-east-1.amazonaws.com",
            &payload_hash,
            now,
        );
        assert_eq!(amz_date, "20231114T221320Z");
        // The canonical request, written out literally —
        // this is the string whose hash gets signed.
        let canonical = format!(
            "GET\n/qimu/ab/abc.bin\n\nhost:mybucket.s3.us-east-1.amazonaws.com\nx-amz-content-sha256:{payload_hash}\nx-amz-date:20231114T221320Z\n\nhost;x-amz-content-sha256;x-amz-date\n{payload_hash}"
        );
        let scope = "20231114/cn-east-1/s3/aws4_request";
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n20231114T221320Z\n{scope}\n{}",
            sha256_hex(canonical.as_bytes())
        );
        let key = signing_key("secret", "20231114", "cn-east-1");
        let signature = hex(&hmac_sha256(&key, string_to_sign.as_bytes()));
        let expected = format!(
            "AWS4-HMAC-SHA256 Credential=AKID/{scope}, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature={signature}"
        );
        assert_eq!(auth, expected);
    }

    #[test]
    fn prefix_normalization() {
        let mut cfg = BucketConfig::new(StorageVendor::S3, "b", "r", "a", "s");
        assert_eq!(cfg.normalized_prefix(), "qimu/");
        cfg.prefix = "/data".to_string();
        assert_eq!(cfg.normalized_prefix(), "data/");
        cfg.prefix = "data/".to_string();
        assert_eq!(cfg.normalized_prefix(), "data/");
        cfg.prefix = String::new();
        assert_eq!(cfg.normalized_prefix(), "");
        cfg.prefix = "/".to_string();
        assert_eq!(cfg.normalized_prefix(), "");
    }

    // --- Pool routing over in-memory members ----------

    #[derive(Default)]
    struct MemStore {
        objects: Mutex<HashMap<String, Vec<u8>>>,
        fail_put: bool,
        name: String,
    }

    impl BlobStore for MemStore {
        fn put(&self, hash: &str, bytes: &[u8]) -> SResult<()> {
            if self.fail_put {
                return Err(format!("{} is down", self.name));
            }
            self.objects
                .lock()
                .unwrap()
                .insert(hash.to_string(), bytes.to_vec());
            Ok(())
        }
        fn get(&self, hash: &str) -> SResult<Vec<u8>> {
            self.objects
                .lock()
                .unwrap()
                .get(hash)
                .cloned()
                .ok_or_else(|| format!("file {hash}: missing"))
        }
        fn exists(&self, hash: &str) -> SResult<bool> {
            Ok(self.objects.lock().unwrap().contains_key(hash))
        }
        fn delete(&self, hash: &str) -> SResult<()> {
            self.objects.lock().unwrap().remove(hash);
            Ok(())
        }
        fn list(&self) -> SResult<Vec<String>> {
            Ok(self.objects.lock().unwrap().keys().cloned().collect())
        }
        fn describe(&self) -> String {
            self.name.clone()
        }
    }

    fn mem(name: &str) -> Arc<dyn BlobStore> {
        Arc::new(MemStore {
            name: name.to_string(),
            ..Default::default()
        })
    }

    fn hash_of(i: u32) -> String {
        sha256_hex(format!("obj-{i}").as_bytes())
    }

    #[test]
    fn pool_primary_takes_all_writes() {
        let a = mem("a");
        let b = mem("b");
        let pool = PoolBlobStore::new(vec![a.clone(), b.clone()], vec![], Some(1)).unwrap();
        for i in 0..20 {
            pool.put(&hash_of(i), b"x").unwrap();
        }
        assert_eq!(a.list().unwrap().len(), 0);
        assert_eq!(b.list().unwrap().len(), 20);
    }

    #[test]
    fn pool_balanced_shards_by_hash() {
        let a = mem("a");
        let b = mem("b");
        let pool = PoolBlobStore::new(vec![a.clone(), b.clone()], vec![], None).unwrap();
        for i in 0..200 {
            let h = hash_of(i);
            pool.put(&h, b"x").unwrap();
            // Home is deterministic: the object is
            // readable and lives in exactly one member.
            assert_eq!(pool.get(&h).unwrap(), b"x".to_vec());
        }
        let (na, nb) = (a.list().unwrap().len(), b.list().unwrap().len());
        assert_eq!(na + nb, 200);
        assert!(na > 50 && nb > 50, "expected an even-ish split, got {na}/{nb}");
    }

    #[test]
    fn pool_read_falls_back_to_retired() {
        let a = mem("a");
        let old = mem("old");
        let h = hash_of(7);
        old.put(&h, b"legacy").unwrap();
        let pool = PoolBlobStore::new(vec![a], vec![old], None).unwrap();
        assert_eq!(pool.get(&h).unwrap(), b"legacy".to_vec());
        assert!(pool.exists(&h).unwrap());
        assert_eq!(pool.list().unwrap(), vec![h.clone()]);
        // Delete reaches the retired bucket too.
        pool.delete(&h).unwrap();
        assert!(!pool.exists(&h).unwrap());
    }

    #[test]
    fn pool_write_spills_when_home_is_down() {
        let down: Arc<dyn BlobStore> = Arc::new(MemStore {
            fail_put: true,
            name: "down".to_string(),
            ..Default::default()
        });
        let up = mem("up");
        let pool = PoolBlobStore::new(vec![down, up.clone()], vec![], Some(0)).unwrap();
        let h = hash_of(3);
        pool.put(&h, b"spilled").unwrap();
        assert_eq!(up.list().unwrap(), vec![h.clone()]);
        // The read fallback finds the spilled copy.
        assert_eq!(pool.get(&h).unwrap(), b"spilled".to_vec());
    }

    // --- Cache layer -----------------------------------

    #[test]
    fn cache_caps_and_evicts_oldest() {
        let inner = mem("inner");
        let dir = std::env::temp_dir().join(format!("qimu-cache-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = CachedBlobStore::new(inner.clone(), dir.clone(), 250);
        let payload = vec![7u8; 100];
        let mut hashes = Vec::new();
        for i in 0..3 {
            let h = hash_of(100 + i as u32);
            cache.put(&h, &payload).unwrap();
            // Age the entry so eviction order is
            // deterministic regardless of clock grain.
            let path = cache.path(&h);
            let f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1000 + i as u64))
                .unwrap();
            hashes.push(h);
        }
        // The third backfill pushed the total to 300 >
        // 250, so the oldest entry was evicted.
        assert!(!cache.path(&hashes[0]).exists());
        assert!(cache.path(&hashes[2]).exists());
        // Reads still answer (through the inner store).
        assert_eq!(cache.get(&hashes[0]).unwrap(), payload);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_zero_cap_is_pass_through() {
        let inner = mem("inner");
        let dir = std::env::temp_dir().join(format!("qimu-cache-off-{}", std::process::id()));
        let cache = CachedBlobStore::new(inner, dir.clone(), 0);
        let h = hash_of(55);
        cache.put(&h, b"data").unwrap();
        assert!(!cache.path(&h).exists());
        assert_eq!(cache.get(&h).unwrap(), b"data".to_vec());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
