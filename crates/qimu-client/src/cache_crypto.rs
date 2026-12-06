//! 离线缓存静态加密：per-machine key 与 AES-256-GCM 加解密。
//!
//! 原住旧剪贴板域的 store.rs（片段存档与缓存加密曾同居一文件）；
//! 六阶段 R4 删域时，片段存档随域退役，本组函数是离线缓存的
//! 共享基础设施（showroom_cache / thumbs / org_copy 在用），
//! 按 R0 的中性安家先例迁到 crate 根，与剪贴板无涉。

use super::*;

/// At-rest encryption for the offline cache (§3.17: 静态加密必需）:
/// AES-256-GCM with a per-machine key kept inside the cache directory
/// (cache.key), so the key travels with the cache when the user moves it.
pub(crate) fn read_key_file(path: &std::path::Path) -> Option<[u8; 32]> {
    let hex = std::fs::read_to_string(path).ok()?;
    let hex = hex.trim();
    if hex.len() != 64 {
        return None;
    }
    let mut key = [0u8; 32];
    for i in 0..32 {
        key[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(key)
}

pub(crate) fn key_hex(key: &[u8; 32]) -> String {
    key.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn cache_key() -> Option<[u8; 32]> {
    use aes_gcm::aead::rand_core::RngCore;
    use aes_gcm::aead::OsRng;
    let dir = cache_dir();
    let path = dir.join("cache.key");
    if let Some(key) = read_key_file(&path) {
        return Some(key);
    }
    // Audit2 E-M3: a key file that EXISTS but does not parse is not
    // the same as no key file. Everything already cached was
    // encrypted under it; silently minting a fresh key (the old
    // behavior) orphaned the whole cache behind a misleading
    // "decryption failed". Preserve the corrupt file under a
    // timestamped name and log it, so the loss is diagnosable and
    // the file itself survives for any recovery attempt.
    if path.exists() {
        let stamp = qimu_core::auth::now_ms();
        let preserved = dir.join(format!("cache.key.corrupt-{stamp}"));
        if std::fs::rename(&path, &preserved).is_ok() {
            startup_log(&format!(
                "cache.key was unreadable; preserved as {} — previously cached content cannot be decrypted",
                preserved.display()
            ));
        }
    }
    // Pre-move key location (~/.qimu/cache.key): reuse it so snapshots
    // encrypted before the move still open; copy it into the cache dir.
    let legacy = qimu_home().join("cache.key");
    if legacy != path {
        if let Some(key) = read_key_file(&legacy) {
            let _ = std::fs::create_dir_all(&dir);
            let _ = craft_atomic::atomic_write(&path, key_hex(&key).as_bytes());
            return Some(key);
        }
    }
    let mut key = [0u8; 32];
    OsRng.fill_bytes(&mut key);
    let _ = std::fs::create_dir_all(&dir);
    if craft_atomic::atomic_write(&path, key_hex(&key).as_bytes()).is_ok() {
        Some(key)
    } else {
        None
    }
}

pub(crate) fn encrypt_bytes(key: &[u8; 32], plain: &[u8]) -> Option<Vec<u8>> {
    use aes_gcm::aead::rand_core::RngCore;
    use aes_gcm::aead::{Aead, OsRng};
    use aes_gcm::{Aes256Gcm, Key, KeyInit, Nonce};
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    let ct = cipher.encrypt(Nonce::from_slice(&nonce), plain).ok()?;
    let mut out = nonce.to_vec();
    out.extend_from_slice(&ct);
    Some(out)
}

pub(crate) fn decrypt_bytes(key: &[u8; 32], data: &[u8]) -> Option<Vec<u8>> {
    use aes_gcm::aead::Aead;
    use aes_gcm::{Aes256Gcm, Key, KeyInit, Nonce};
    if data.len() < 12 {
        return None;
    }
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    cipher
        .decrypt(Nonce::from_slice(&data[..12]), &data[12..])
        .ok()
}
