//! Password hashing (Argon2id) and session tokens.

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use rand::rngs::OsRng;
use rand::RngCore;

pub fn hash_password(password: &str) -> Result<String, String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| e.to_string())
}

pub fn verify_password(password: &str, stored_hash: &str) -> bool {
    match PasswordHash::new(stored_hash) {
        Ok(parsed) => Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok(),
        Err(_) => false,
    }
}

pub fn new_token() -> String {
    let mut buf = [0u8; 32];
    OsRng.fill_bytes(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// Alphabet for human-typed share codes (share-code ruling
/// 2026-11-30): 23 letters + 8 digits with the confusable
/// glyphs removed (0/O, 1/I/L) — 31 symbols, 8 characters,
/// ~8.5e11 combinations.
pub const SHARE_CODE_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

/// A fresh 8-character share code. Uniqueness among live
/// (unexpired) shares is the caller's job — the store
/// retries generation on collision.
pub fn new_share_code() -> String {
    let mut buf = [0u8; 8];
    OsRng.fill_bytes(&mut buf);
    buf.iter()
        .map(|b| SHARE_CODE_ALPHABET[(*b as usize) % SHARE_CODE_ALPHABET.len()] as char)
        .collect()
}

/// A fresh true-link token (true-link ruling 2026-11-30):
/// 16 random bytes as 32 lowercase hex characters — 128
/// bits of entropy, unguessable and unenumerable. The
/// shareable string is `qimu://s/<token>`; servers store
/// only the token's SHA-256 (see store::create_link_share),
/// so a database leak is not a link leak.
pub fn new_link_token() -> String {
    let mut buf = [0u8; 16];
    OsRng.fill_bytes(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn new_id(prefix: &str) -> String {
    let mut buf = [0u8; 8];
    OsRng.fill_bytes(&mut buf);
    let rand_part: String = buf.iter().map(|b| format!("{b:02x}")).collect();
    format!("{prefix}_{rand_part}")
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
