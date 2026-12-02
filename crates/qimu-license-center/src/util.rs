//! Small shared helpers: clock, hashing, tokens, IP handling.
//! Everything here is pure and dependency-light on purpose — the
//! center's rules (contract CONTRACT.md) must stay auditable.

use rand::RngCore;
use sha2::{Digest, Sha256};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DAY_MS: i64 = 86_400_000;
pub const D30_MS: i64 = 30 * DAY_MS;
pub const D90_MS: i64 = 90 * DAY_MS;
pub const D180_MS: i64 = 180 * DAY_MS;
pub const D7_MS: i64 = 7 * DAY_MS;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(64);
    for b in digest.iter() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// 32 random bytes as 64 hex chars — the shape of report tokens and
/// admin session tokens (contract §1.3 / §8.3).
pub fn random_token_hex() -> String {
    let mut buf = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    let mut out = String::with_capacity(64);
    for b in buf.iter() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Human-facing random password for first-boot admin bootstrap
/// (contract §8.5): 20 chars from an unambiguous alphabet.
pub fn random_password() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZabcdefghjkmnpqrstuvwxyz23456789";
    let mut buf = [0u8; 20];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    buf.iter()
        .map(|b| ALPHABET[(*b as usize) % ALPHABET.len()] as char)
        .collect()
}

/// installId format gate (contract §1.1): length 8–64, charset
/// [A-Za-z0-9_-]. Anything else is discarded with a 400.
pub fn valid_install_id(s: &str) -> bool {
    (8..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Private / reserved address test (contract §7.3): these have no
/// public attribution and fall back to the owning server's org.
pub fn is_private_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 0x40 // 100.64/10 CGNAT
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || (v6.segments()[0] & 0xfe00) == 0xfc00 // fc00::/7 unique local
                || (v6.segments()[0] & 0xffc0) == 0xfe80 // fe80::/10 link local
                || is_v4_mapped_private(v6)
        }
    }
}

fn is_v4_mapped_private(v6: &Ipv6Addr) -> bool {
    if let Some(v4) = v6.to_ipv4_mapped() {
        return is_private_ip(&IpAddr::V4(v4));
    }
    false
}

pub fn ipv4_to_u32(v4: &Ipv4Addr) -> u32 {
    u32::from_be_bytes(v4.octets())
}

/// "Center local date" for daily aggregates (contract §5.4). The
/// center has no timezone database; the day boundary is UTC shifted
/// by QIMU_LC_TZ_OFFSET_MINUTES (default 0 = UTC; set 480 for
/// Asia/Shanghai deployments). The boundary only decides which
/// daily bucket an event lands in — all activity windows are
/// computed on raw millisecond timestamps, never on dates.
pub fn local_date_string(ms: i64, tz_offset_minutes: i64) -> String {
    let shifted = ms + tz_offset_minutes * 60_000;
    let days = shifted.div_euclid(DAY_MS);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Days-from-civil inverse (Howard Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Parse the date string back to the ms timestamp of its local
/// midnight (same shifted frame as local_date_string).
pub fn date_start_ms(date: &str, tz_offset_minutes: i64) -> Option<i64> {
    let mut parts = date.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    let days = days_from_civil(y, m, d);
    Some(days * DAY_MS - tz_offset_minutes * 60_000)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The `n` dates ending at `end_date` inclusive, ascending.
pub fn date_series(end_date: &str, n: usize, tz_offset_minutes: i64) -> Vec<String> {
    let mut out = Vec::with_capacity(n);
    if let Some(end_start) = date_start_ms(end_date, tz_offset_minutes) {
        for i in (0..n as i64).rev() {
            out.push(local_date_string(end_start - i * DAY_MS, tz_offset_minutes));
        }
    }
    out
}

/// First 8 chars for the short-id displays the contract asks for.
pub fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}
