//! Offline IP attribution (contract §7). Two file formats, both
//! loaded from the data directory's `geo/` folder, never bundled:
//!   - ip2region-style `.xdb`  → region + ISP for Chinese IPs
//!   - GeoLite2-ASN-style `.mmdb` → ASN + registered organisation
//! Missing files or missing segments degrade to credibility
//! `unknown` — attribution is decoration on statistics, never a
//! dependency. The parsers are written defensively: every offset
//! is bounds-checked, any inconsistency yields "no result".

use crate::util::{ipv4_to_u32, is_private_ip};
use std::net::IpAddr;
use std::path::{Path, PathBuf};

#[derive(Clone, Default)]
pub struct GeoInfo {
    pub org: String,
    pub asn: String,
    pub isp: String,
    pub region: String,
    pub credibility: String, // org / isp / private / unknown
}

#[derive(Clone, Default)]
pub struct GeoFileInfo {
    pub present: bool,
    pub name: String,
    pub size: u64,
    pub mtime_ms: i64,
    pub version: String,
}

/// Operator keyword table (contract §7.2 — maintained here). An
/// ASN org matching any of these is an operator allocation, so the
/// org must NOT be presented as a company name.
const ISP_KEYWORDS: &[&str] = &[
    "电信",
    "联通",
    "移动",
    "广电",
    "长城宽带",
    "鹏博士",
    "铁通",
    "china telecom",
    "china unicom",
    "china mobile",
    "chinanet",
    "telecom",
    "unicom",
    "t-mobile",
];

fn looks_like_operator(org: &str) -> bool {
    let lower = org.to_lowercase();
    ISP_KEYWORDS.iter().any(|k| lower.contains(k))
}

pub struct GeoDb {
    dir: PathBuf,
    xdb: Option<Xdb>,
    mmdb: Option<Mmdb>,
    xdb_stamp: (u64, i64), // (size, mtime_ms) of the loaded file
    mmdb_stamp: (u64, i64),
    pub xdb_info: GeoFileInfo,
    pub mmdb_info: GeoFileInfo,
}

fn file_stamp(path: &Path) -> Option<(u64, i64)> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    Some((meta.len(), mtime_ms))
}

impl GeoDb {
    pub fn load(dir: PathBuf) -> GeoDb {
        let mut db = GeoDb {
            dir,
            xdb: None,
            mmdb: None,
            xdb_stamp: (0, 0),
            mmdb_stamp: (0, 0),
            xdb_info: GeoFileInfo {
                name: "ip2region.xdb".to_string(),
                ..Default::default()
            },
            mmdb_info: GeoFileInfo {
                name: "geo_asn.mmdb".to_string(),
                ..Default::default()
            },
        };
        db.reload();
        db
    }

    /// Reload either file when its (size, mtime) changed on disk
    /// (contract §7.5: swapping the library file takes effect
    /// without a rebuild; we check before each ingest resolve).
    /// Stamps record the last *attempted* load, so a corrupt file
    /// is not re-read on every event.
    pub fn maybe_reload(&mut self) {
        let xs = file_stamp(&self.dir.join("ip2region.xdb")).unwrap_or((0, 0));
        let ms = file_stamp(&self.dir.join("geo_asn.mmdb")).unwrap_or((0, 0));
        if xs != self.xdb_stamp || ms != self.mmdb_stamp {
            self.reload();
        }
    }

    fn reload(&mut self) {
        let xdb_path = self.dir.join("ip2region.xdb");
        self.xdb = None;
        self.xdb_info.present = false;
        if let Some(stamp) = file_stamp(&xdb_path) {
            self.xdb_stamp = stamp;
            self.xdb_info.size = stamp.0;
            self.xdb_info.mtime_ms = stamp.1;
            if let Ok(bytes) = std::fs::read(&xdb_path) {
                if let Some(xdb) = Xdb::parse(bytes) {
                    self.xdb_info.present = true;
                    self.xdb_info.version = xdb.version_label();
                    self.xdb = Some(xdb);
                }
            }
        } else {
            self.xdb_stamp = (0, 0);
        }
        let mmdb_path = self.dir.join("geo_asn.mmdb");
        self.mmdb = None;
        self.mmdb_info.present = false;
        if let Some(stamp) = file_stamp(&mmdb_path) {
            self.mmdb_stamp = stamp;
            self.mmdb_info.size = stamp.0;
            self.mmdb_info.mtime_ms = stamp.1;
            if let Ok(bytes) = std::fs::read(&mmdb_path) {
                if let Some(mmdb) = Mmdb::parse(bytes) {
                    self.mmdb_info.present = true;
                    self.mmdb_info.version = mmdb.version_label();
                    self.mmdb = Some(mmdb);
                }
            }
        } else {
            self.mmdb_stamp = (0, 0);
        }
    }

    pub fn resolve(&self, ip: &IpAddr) -> GeoInfo {
        if is_private_ip(ip) {
            return GeoInfo {
                credibility: "private".to_string(),
                ..Default::default()
            };
        }
        let mut region = String::new();
        let mut xdb_isp = String::new();
        if let (IpAddr::V4(v4), Some(xdb)) = (ip, &self.xdb) {
            if let Some(raw) = xdb.lookup(ipv4_to_u32(v4)) {
                let fields: Vec<&str> = raw.split('|').collect();
                let get = |i: usize| -> &str { fields.get(i).copied().unwrap_or("0") };
                let mut parts: Vec<&str> = Vec::new();
                for f in [get(0), get(2), get(3)] {
                    if !f.is_empty() && f != "0" && !parts.contains(&f) {
                        parts.push(f);
                    }
                }
                region = parts.join(" ");
                let isp = get(4);
                if !isp.is_empty() && isp != "0" {
                    xdb_isp = isp.to_string();
                }
            }
        }
        let mut asn = String::new();
        let mut asn_org = String::new();
        if let Some(mmdb) = &self.mmdb {
            if let Some((num, org)) = mmdb.lookup_asn(ip) {
                asn = num;
                asn_org = org;
            }
        }
        let mut info = GeoInfo {
            region,
            ..Default::default()
        };
        if !asn_org.is_empty() && !looks_like_operator(&asn_org) {
            // Registered主体 is a company/organisation of its own.
            info.org = asn_org;
            info.asn = asn;
            info.isp = xdb_isp;
            info.credibility = "org".to_string();
        } else if !asn_org.is_empty() || !xdb_isp.is_empty() {
            // Operator allocation: the operator's name goes to the
            // isp column only — never presented as a company.
            info.isp = if !xdb_isp.is_empty() {
                xdb_isp
            } else {
                asn_org.clone()
            };
            info.asn = asn;
            info.credibility = "isp".to_string();
        } else {
            info.credibility = "unknown".to_string();
        }
        info
    }
}

// ---------------------------------------------------------------------------
// ip2region xdb (IPv4 segment index)
// ---------------------------------------------------------------------------

struct Xdb {
    data: Vec<u8>,
    start_index_ptr: u32,
    end_index_ptr: u32,
    created_at: u32,
    ip_version: u16,
}

fn u32le(data: &[u8], off: usize) -> Option<u32> {
    let b = data.get(off..off + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn u16le(data: &[u8], off: usize) -> Option<u16> {
    let b = data.get(off..off + 2)?;
    Some(u16::from_le_bytes([b[0], b[1]]))
}

impl Xdb {
    fn parse(data: Vec<u8>) -> Option<Xdb> {
        if data.len() < 256 + 4 {
            return None;
        }
        let start_index_ptr = u32le(&data, 8)?;
        let end_index_ptr = u32le(&data, 12)?;
        if start_index_ptr as usize >= data.len() || end_index_ptr as usize > data.len() {
            return None;
        }
        if end_index_ptr <= start_index_ptr {
            return None;
        }
        Some(Xdb {
            created_at: u32le(&data, 4).unwrap_or(0),
            ip_version: u16le(&data, 16).unwrap_or(1),
            start_index_ptr,
            end_index_ptr,
            data,
        })
    }

    fn version_label(&self) -> String {
        format!(
            "xdb ip_version={} created_at={}",
            self.ip_version, self.created_at
        )
    }

    fn lookup(&self, ip: u32) -> Option<String> {
        let b0 = (ip >> 24) as usize;
        let b1 = ((ip >> 16) & 0xff) as usize;
        let vec_off = 256 + (b0 * 256 + b1) * 4;
        let sptr = u32le(&self.data, vec_off)? as usize;
        let eptr = if b0 * 256 + b1 == 65535 {
            self.end_index_ptr as usize
        } else {
            u32le(&self.data, vec_off + 4)? as usize
        };
        if sptr < self.start_index_ptr as usize
            || eptr > self.end_index_ptr as usize
            || eptr <= sptr
        {
            return None;
        }
        let count = (eptr - sptr) / 14;
        let (mut lo, mut hi) = (0usize, count);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let off = sptr + mid * 14;
            let start = u32le(&self.data, off)?;
            let end = u32le(&self.data, off + 4)?;
            if ip < start {
                hi = mid;
            } else if ip > end {
                lo = mid + 1;
            } else {
                let data_len = u16le(&self.data, off + 8)? as usize;
                let data_ptr = u32le(&self.data, off + 10)? as usize;
                let bytes = self.data.get(data_ptr..data_ptr + data_len)?;
                return Some(String::from_utf8_lossy(bytes).into_owned());
            }
        }
        None
    }
}

// ---------------------------------------------------------------------------
// MaxMind DB (ASN flavour)
// ---------------------------------------------------------------------------

struct Mmdb {
    data: Vec<u8>,
    node_count: u32,
    record_size: u16, // bits per record: 24 / 28 / 32
    ip_version: u16,
    binary_format_major: u64,
    tree_size: usize, // node_count * record_size / 4
}

#[derive(Debug, Clone)]
enum MValue {
    Str(String),
    Uint(u128),
    Int(i64),
    Float(f64),
    Bool(bool),
    Map(Vec<(String, MValue)>),
    Array(Vec<MValue>),
    Bytes,
}

impl Mmdb {
    fn parse(data: Vec<u8>) -> Option<Mmdb> {
        const MARKER: &[u8] = b"\xab\xcd\xefMaxMind.com";
        let meta_off = find_last(&data, MARKER)? + MARKER.len();
        let (meta, _) = decode_value(&data, meta_off, 0)?;
        let MValue::Map(fields) = meta else {
            return None;
        };
        let get_u = |key: &str| -> Option<u64> {
            fields.iter().find(|(k, _)| k == key).and_then(|(_, v)| {
                if let MValue::Uint(n) = v {
                    Some(*n as u64)
                } else {
                    None
                }
            })
        };
        let node_count = get_u("node_count")? as u32;
        let record_size = get_u("record_size")? as u16;
        let ip_version = get_u("ip_version")? as u16;
        if ![24, 28, 32].contains(&record_size) || node_count == 0 {
            return None;
        }
        let tree_size = node_count as usize * record_size as usize / 4;
        if tree_size >= data.len() {
            return None;
        }
        Some(Mmdb {
            binary_format_major: get_u("binary_format_major_version").unwrap_or(0),
            node_count,
            record_size,
            ip_version,
            tree_size,
            data,
        })
    }

    fn version_label(&self) -> String {
        format!(
            "mmdb format={} ip_version={} nodes={}",
            self.binary_format_major, self.ip_version, self.node_count
        )
    }

    fn read_node(&self, node: u32, right: bool) -> Option<u32> {
        let bytes_per_node = self.record_size as usize / 4;
        let base = node as usize * bytes_per_node;
        let buf = self.data.get(base..base + bytes_per_node)?;
        match self.record_size {
            24 => {
                let off = if right { 3 } else { 0 };
                Some(((buf[off] as u32) << 16) | ((buf[off + 1] as u32) << 8) | buf[off + 2] as u32)
            }
            28 => {
                // 7 bytes are one continuous big-endian bit
                // stream: left record = first 28 bits (so the
                // middle byte's high nibble is the left record's
                // LOW 4 bits), right record = last 28 bits.
                if right {
                    Some(
                        (((buf[3] & 0x0f) as u32) << 24)
                            | ((buf[4] as u32) << 16)
                            | ((buf[5] as u32) << 8)
                            | buf[6] as u32,
                    )
                } else {
                    Some(
                        ((buf[0] as u32) << 20)
                            | ((buf[1] as u32) << 12)
                            | ((buf[2] as u32) << 4)
                            | ((buf[3] as u32) >> 4),
                    )
                }
            }
            32 => {
                let off = if right { 4 } else { 0 };
                Some(u32::from_be_bytes([
                    buf[off],
                    buf[off + 1],
                    buf[off + 2],
                    buf[off + 3],
                ]))
            }
            _ => None,
        }
    }

    fn lookup_asn(&self, ip: &IpAddr) -> Option<(String, String)> {
        // Build the 128-bit traversal key; IPv4 queries walk the
        // ::ffff:a.b.c.d mapped form in a v6 tree, or 32 bits in a
        // v4 tree.
        let (bits, nbits): ([u8; 16], usize) = match (ip, self.ip_version) {
            (IpAddr::V4(v4), 4) => {
                let mut b = [0u8; 16];
                b[..4].copy_from_slice(&v4.octets());
                (b, 32)
            }
            (IpAddr::V4(v4), _) => {
                let mut b = [0u8; 16];
                b[10] = 0xff;
                b[11] = 0xff;
                b[12..].copy_from_slice(&v4.octets());
                (b, 128)
            }
            (IpAddr::V6(v6), _) => (v6.octets(), 128),
        };
        let mut node: u32 = 0;
        for i in 0..nbits {
            if node >= self.node_count {
                break;
            }
            let bit = (bits[i / 8] >> (7 - (i % 8))) & 1;
            node = self.read_node(node, bit == 1)?;
        }
        if node <= self.node_count {
            return None;
        }
        let data_off = self.tree_size + (node - self.node_count) as usize;
        let data_base = self.tree_size + 16; // data section start (after the separator)
        let (value, _) = decode_value_inner(&self.data, data_off, 0, Some(data_base)).ok()?;
        let MValue::Map(fields) = value else {
            return None;
        };
        let mut asn = String::new();
        let mut org = String::new();
        for (k, v) in &fields {
            match (k.as_str(), v) {
                ("autonomous_system_number", MValue::Uint(n)) => asn = n.to_string(),
                ("autonomous_system_organization", MValue::Str(s)) => org = s.clone(),
                _ => {}
            }
        }
        if asn.is_empty() && org.is_empty() {
            None
        } else {
            Some((asn, org))
        }
    }
}

fn find_last(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    (0..=haystack.len() - needle.len())
        .rev()
        .find(|&i| &haystack[i..i + needle.len()] == needle)
}

/// Decode one mmdb value at `off` (used for the metadata block,
/// which lives outside the data section and gets no pointer base);
/// returns the value and the offset just past it. Data-section
/// values go through `decode_value_inner` with `data_base` set to
/// the data section's file offset, against which pointer-type
/// values resolve.
fn decode_value(data: &[u8], off: usize, depth: usize) -> Option<(MValue, usize)> {
    decode_value_inner(data, off, depth, None)
}

fn decode_value_inner(
    data: &[u8],
    off: usize,
    depth: usize,
    data_base: Option<usize>,
) -> Option<(MValue, usize)> {
    if depth > 64 {
        return None;
    }
    let ctrl = *data.get(off)?;
    let mut pos = off + 1;
    let mut ty = (ctrl >> 5) as u32;
    let size_bits = (ctrl & 0x1f) as usize;
    if ty == 0 {
        ty = *data.get(pos)? as u32 + 7;
        pos += 1;
    }
    // Pointer: size bits carry the pointer width class.
    if ty == 1 {
        let pclass = (size_bits >> 3) & 0x3;
        let base_bits = (size_bits & 0x7) as u32;
        let (value, next) = match pclass {
            0 => {
                let b0 = *data.get(pos)? as u32;
                ((base_bits << 8) | b0, pos + 1)
            }
            1 => {
                let b = data.get(pos..pos + 2)?;
                (
                    ((base_bits << 16) | ((b[0] as u32) << 8) | b[1] as u32) + 2048,
                    pos + 2,
                )
            }
            2 => {
                let b = data.get(pos..pos + 3)?;
                (
                    ((base_bits << 24)
                        | ((b[0] as u32) << 16)
                        | ((b[1] as u32) << 8)
                        | b[2] as u32)
                        + 526_336,
                    pos + 3,
                )
            }
            _ => {
                let b = data.get(pos..pos + 4)?;
                (u32::from_be_bytes([b[0], b[1], b[2], b[3]]), pos + 4)
            }
        };
        // Pointer values are offsets from the start of the data
        // section. When decoding metadata we don't know the data
        // section base — metadata never contains pointers to the
        // data section in practice; refuse rather than guess.
        let base = data_base?;
        let (value, _) = decode_value_inner(data, base + value as usize, depth + 1, data_base)?;
        return Some((value, next));
    }
    let (size, next) = read_size(data, pos, size_bits)?;
    pos = next;
    match ty {
        2 => {
            // utf8 string
            let bytes = data.get(pos..pos + size)?;
            Some((
                MValue::Str(String::from_utf8_lossy(bytes).into_owned()),
                pos + size,
            ))
        }
        3 => {
            // double
            let b = data.get(pos..pos + 8)?;
            Some((
                MValue::Float(f64::from_be_bytes([
                    b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
                ])),
                pos + 8,
            ))
        }
        15 => {
            // float
            let b = data.get(pos..pos + 4)?;
            Some((
                MValue::Float(f32::from_be_bytes([b[0], b[1], b[2], b[3]]) as f64),
                pos + 4,
            ))
        }
        4 => Some((MValue::Bytes, pos + size)), // bytes: skipped content
        5 | 6 | 9 | 10 => {
            // unsigned ints of up to 16 bytes
            if size > 16 {
                return None;
            }
            let b = data.get(pos..pos + size)?;
            let mut v: u128 = 0;
            for byte in b {
                v = (v << 8) | *byte as u128;
            }
            Some((MValue::Uint(v), pos + size))
        }
        8 => {
            // int32 (payload up to 4 bytes, sign-extended)
            if size > 4 {
                return None;
            }
            let b = data.get(pos..pos + size)?;
            let mut v: i64 = if !b.is_empty() && b[0] & 0x80 != 0 {
                -1
            } else {
                0
            };
            for byte in b {
                v = (v << 8) | *byte as i64;
            }
            Some((MValue::Int(v), pos + size))
        }
        14 => Some((MValue::Bool(size_bits != 0), pos)),
        7 => {
            // map: `size` key/value pairs
            let mut fields = Vec::with_capacity(size.min(1024));
            let mut p = pos;
            for _ in 0..size {
                let (k, np) = decode_value_inner(data, p, depth + 1, data_base)?;
                p = np;
                let (v, np) = decode_value_inner(data, p, depth + 1, data_base)?;
                p = np;
                if let MValue::Str(key) = k {
                    fields.push((key, v));
                }
            }
            Some((MValue::Map(fields), p))
        }
        11 => {
            let mut items = Vec::with_capacity(size.min(1024));
            let mut p = pos;
            for _ in 0..size {
                let (v, np) = decode_value_inner(data, p, depth + 1, data_base)?;
                p = np;
                items.push(v);
            }
            Some((MValue::Array(items), p))
        }
        _ => None,
    }
}

fn read_size(data: &[u8], pos: usize, size_bits: usize) -> Option<(usize, usize)> {
    match size_bits {
        0..=28 => Some((size_bits, pos)),
        29 => {
            let b = *data.get(pos)?;
            Some((29 + b as usize, pos + 1))
        }
        30 => {
            let b = data.get(pos..pos + 2)?;
            Some((285 + u16::from_be_bytes([b[0], b[1]]) as usize, pos + 2))
        }
        _ => {
            let b = data.get(pos..pos + 3)?;
            let v = ((b[0] as usize) << 16) | ((b[1] as usize) << 8) | b[2] as usize;
            Some((65_821 + v, pos + 3))
        }
    }
}
