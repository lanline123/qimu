//! 剪贴板片段存取与缓存加密：片段文件/元数据、cache key 与 AES-GCM 加解密、徽标与清空。

use super::*;

/// The in-app PPT clipboard (PPT 剪贴板): one fragment .pptx — the
/// same currency as a version fragment — plus a small JSON sidecar
/// (page count, source label, when it was taken). It lives in the
/// cache dir, so it survives restarts exactly like the offline
/// cache; PowerPoint / WPS interop is layered on top of it through the
/// bridge (see `App::clip_store`).
pub(crate) fn clip_fragment_path() -> std::path::PathBuf {
    cache_dir().join("ppt-clipboard.pptx")
}

pub(crate) fn clip_meta_path() -> std::path::PathBuf {
    cache_dir().join("ppt-clipboard.json")
}

/// Name for a block born from one clipboard page: the page's first
/// non-empty text run, trimmed — 未命名模块 when the page carries
/// no text at all.
pub(crate) fn clip_page_name(single: &qimu_core::pptx::Package, idx: usize) -> String {
    if let Ok(runs) = qimu_core::pptx::slide_text_runs(single, 0) {
        for run in runs {
            let t = run.trim();
            if !t.is_empty() {
                return t.chars().take(24).collect();
            }
        }
    }
    let _ = idx;
    "未命名模块".to_string()
}

pub(crate) fn load_clip_meta() -> Option<Value> {
    if !clip_fragment_path().exists() {
        return None;
    }
    let meta: Value = std::fs::read_to_string(clip_meta_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())?;
    if i(&meta, "pages") > 0 {
        Some(meta)
    } else {
        None
    }
}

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

impl App {
    /// The bottom bar's PPT clipboard chip text; None = chip hidden.
    pub(crate) fn clip_badge(&self) -> Option<String> {
        self.ppt_clip
            .as_ref()
            .map(|m| format!("PPT 剪贴板 · {} 页", i(m, "pages")))
    }

    /// Store fragment bytes as the clipboard content. When
    /// `offer_to_powerpoint` is set, also publish them to the system
    /// clipboard through the bridge and report the outcome honestly.
    /// Since the internalclip fix (2026-12-02) NO user copy / cut
    /// entry passes true any more: an in-app copy is an in-app
    /// act — it must not drive the host over COM, overwrite the
    /// user's system clipboard, or stall on a busy host. The
    /// offer branch stays as the machinery an explicit
    /// publish-to-host entry would use; the capture re-store in
    /// clip_take_external passes false like every other caller.
    /// `source_type` is the sidecar's provenance vocabulary
    /// ("in_app" for the app's own copy / cut entries, "host"
    /// for the external channel's capture re-store).
    /// Store the in-app clipboard fragment + its sidecar.
    /// Returns true only when BOTH files actually landed —
    /// audit2 E-H1: cut operations used to proceed (trashing /
    /// re-versioning the source) without checking this, judging
    /// success by the stale `ppt_clip` of a previous copy; a failed
    /// store then destroyed the source while the clipboard held
    /// old content. Both writes are atomic (E-L1: the fragment
    /// used to be overwritten in place, the sidecar's result
    /// swallowed).
    pub(crate) fn clip_store(
        &mut self,
        bytes: &[u8],
        source: &str,
        offer_to_powerpoint: bool,
        source_type: &str,
    ) -> bool {
        let pkg = match qimu_core::pptx::Package::load(bytes) {
            Ok(p) => p,
            Err(e) => {
                paste_log("clip_store", &format!("fail: not a valid fragment ({e})"));
                self.say(format!("复制失败：不是有效的 PPTX 片段（{e}）"));
                return false;
            }
        };
        let pages = qimu_core::pptx::slides(&pkg).map(|v| v.len()).unwrap_or(0);
        if pages == 0 {
            paste_log("clip_store", "fail: fragment has no pages");
            self.say("复制失败：片段里没有页面");
            return false;
        }
        if craft_atomic::atomic_write(&clip_fragment_path(), bytes).is_err() {
            paste_log("clip_store", "fail: fragment write failed");
            self.say("复制失败：本地剪贴板写入失败");
            return false;
        }
        let meta = json!({
            "pages": pages,
            "source": source,
            "source_type": source_type,
            "created_ms": qimu_core::auth::now_ms(),
        });
        if craft_atomic::atomic_write(
            &clip_meta_path(),
            serde_json::to_string(&meta).unwrap_or_default().as_bytes(),
        )
        .is_err()
        {
            // Fragment and meta must stay a pair (audit L1):
            // drop the fragment just written and clear the badge
            // state rather than leave a clipboard whose badge
            // (meta) and content (fragment) disagree.
            let _ = std::fs::remove_file(clip_fragment_path());
            self.ppt_clip = None;
            paste_log("clip_store", "fail: meta write failed");
            self.say("复制失败：本地剪贴板元信息写入失败");
            return false;
        }
        self.ppt_clip = Some(meta);
        // Clipboard arbitration (user ruling 2026-12-02
        // 14:42): pair the standing fragment with the
        // system clipboard generation of THIS moment, so a
        // later paste gesture can tell "nothing has been
        // copied anywhere since this store" from "a newer
        // copy exists". A user32 counter read — no COM, no
        // host contact — and a dispatch tripwire only:
        // clip_take never reads this field, so an external
        // copy can shadow the fragment for one gesture but
        // can never void it. Every store records (the
        // in-app copy / cut entries AND the external
        // channel's capture re-store: once captured pages
        // stand in the store, an unchanged generation
        // serves them internally, exactly the
        // capture-once-paste-many shape).
        self.clip_arb_seq =
            qimu_bridge::platform_bridge().clipboard_sequence_number();
        // Deferred cut (phase 2): a fresh store retires
        // any standing pending cut — the record described
        // the PREVIOUS clipboard's provenance, and this
        // store just replaced it. Registration stores
        // first and assigns its record afterwards, so a
        // cut never retires itself.
        self.pending_cut = None;
        // Copy provenance (user ruling 2026-12-02 23:28):
        // the same retirement — this store replaced the
        // fragment the standing record described. A
        // registering copy assigns its own record only
        // after this store landed, so a copy never retires
        // itself.
        self.clip_copy_source = None;
        // Paste log P7: the store's verdict, success side.
        paste_log("clip_store", &format!("ok: {pages} pages stored"));
        if !offer_to_powerpoint {
            self.say(format!("已复制 {pages} 页到 PPT 剪贴板"));
            return true;
        }
        match qimu_bridge::platform_bridge().publish_slides_to_clipboard(&clip_fragment_path()) {
            Ok(Some(host)) => self.say(craft_i18n::fmt(
                tr("已复制 {pages} 页到 PPT 剪贴板（可直接粘贴到 {host}）"),
                &[
                    ("pages", &pages.to_string()),
                    ("host", qimu_bridge::host_display_name(&host)),
                ],
            )),
            Ok(None) => self.say(craft_i18n::fmt(
                tr("已复制 {pages} 页到 PPT 剪贴板（PowerPoint 与 WPS 均未运行，未同步到系统剪贴板）"),
                &[("pages", &pages.to_string())],
            )),
            Err(e) => self.say(craft_i18n::fmt(
                tr("已复制 {pages} 页到 PPT 剪贴板（同步到 PowerPoint / WPS 失败：{e}）"),
                &[("pages", &pages.to_string()), ("e", &e)],
            )),
        }
        true
    }

    pub(crate) fn clip_clear(&mut self) {
        let _ = std::fs::remove_file(clip_fragment_path());
        let _ = std::fs::remove_file(clip_meta_path());
        self.ppt_clip = None;
        // The arbitration's store-time record dies with
        // the fragment it was paired with.
        self.clip_arb_seq = None;
        self.msg = "已清空 PPT 剪贴板".into();
    }
}

impl App {
    /// The internal channel's take (dual-channel separation,
    /// technical review adopted 2026-12-02). It lives here,
    /// with the fragment store it serves (line G7): the
    /// external capture machinery proper is homed in
    /// crate::host_capture, while this take is legacy-domain
    /// business — the in-app fragment is the ONLY source it
    /// knows — no system-clipboard sequence probe, no format
    /// probe, no bridge capture, no host attach. Zero bridge calls on
    /// this path: an in-app paste lands, or honestly reports
    /// the empty in-app clipboard, no matter what PowerPoint
    /// / WPS — or any other application — has done to the
    /// system clipboard since the copy. WHICH channel serves
    /// a gesture is decided one layer up, by the unified
    /// arbitration (paste_route below — user ruling
    /// 2026-12-02 14:42): this take is what the internal
    /// route runs, and it stays exactly this pure; the
    /// sequence counter and the format probe live in the
    /// arbitration, never in here.
    pub(crate) fn clip_take(&mut self) -> ClipTake {
        paste_log(
            "clip_take",
            &format!("entry (internal) ppt_clip={}", self.ppt_clip.is_some()),
        );
        if self.ppt_clip.is_some() {
            return self
                .clip_take_in_app()
                .unwrap_or(ClipTake::Empty(ClipMiss::InAppEmpty));
        }
        ClipTake::Empty(ClipMiss::InAppEmpty)
    }

    /// Read the persisted in-app clipboard as a fallback only.
    /// None means there is no in-app clipboard; Some(Failed)
    /// means its badge exists but its fragment file is unreadable.
    fn clip_take_in_app(&mut self) -> Option<ClipTake> {
        if self.ppt_clip.is_none() {
            return None;
        }
        match std::fs::read(clip_fragment_path()) {
            Ok(bytes) => {
                paste_log(
                    "clip_take",
                    &format!("in-app fallback hit, {} bytes", bytes.len()),
                );
                Some(ClipTake::Bytes(bytes))
            }
            Err(e) => {
                paste_log("clip_take", &format!("in-app fallback read err: {e}"));
                self.say(format!("PPT 剪贴板内容读取失败（{e}），请重新复制"));
                Some(ClipTake::Failed)
            }
        }
    }
}
