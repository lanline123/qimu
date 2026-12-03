//! 演示厅离线缓存域：缓存写入与捆绑包、对账回填、缓存封面（impl App 自 showroom.rs 拆出）。
use super::*;

impl App {

    /// Write an adopted snapshot into the local offline cache (§3.17).
    /// Administrator policy wins: caching can be disabled server-side and
    /// is capacity-capped; snapshots are stored AES-256-GCM encrypted.
    pub(super) fn cache_deck(&mut self, key: &str, title: &str, bytes: &[u8], page_count: i64) {
        if self.cache_policy.get("allowed").and_then(|v| v.as_bool()) == Some(false) {
            self.msg = "管理员已关闭离线缓存".into();
            return;
        }
        let max_mb = self
            .cache_policy
            .get("max_mb")
            .and_then(|v| v.as_i64())
            .unwrap_or(500);
        let used: i64 = self
            .cache_entries
            .iter()
            .filter(|e| s(e, "key") != key)
            .map(|e| i(e, "bytes"))
            .sum();
        if used + bytes.len() as i64 > max_mb * 1024 * 1024 {
            self.msg = format!("超过管理员设定的缓存容量上限（{max_mb} MB）");
            return;
        }
        let Some(ck) = cache_key() else {
            self.msg = "无法创建本地缓存密钥".into();
            return;
        };
        let Some(enc) = encrypt_bytes(&ck, bytes) else {
            self.msg = "缓存加密失败".into();
            return;
        };
        let dir = cache_dir();
        let _ = std::fs::create_dir_all(&dir);
        let safe: String = key
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let file = format!("{safe}.pptx.enc");
        match craft_atomic::atomic_write(&dir.join(&file), &enc) {
            Ok(_) => {
                self.cache_entries.retain(|e| s(e, "key") != key);
                self.cache_entries.push(json!({
                    "key": key,
                    "title": title,
                    "page_count": page_count,
                    "file": file,
                    "bytes": bytes.len() as i64,
                    "enc": true,
                    "cached_ms": qimu_core::auth::now_ms(),
                }));
                if save_cache_index(&self.cache_entries) {
                    self.msg = format!("已缓存到本地（加密）：{title}");
                } else {
                    // Audit2 E-M4: the index did not persist — the
                    // entry would vanish on restart, so do not
                    // claim the cache; drop the in-memory entry
                    // again (the encrypted file stays behind as an
                    // unindexed orphan, like a failed first cache).
                    self.cache_entries.retain(|e| s(e, "key") != key);
                    self.msg = "缓存失败：缓存索引保存失败".into();
                }
            }
            Err(e) => self.msg = format!("缓存失败：{e}"),
        }
    }

    /// The full offline cache bundle for one showroom deck (T1
    /// ruling: 缓存 = 索引 + 模块（页面）): the assembled deck
    /// file, the source index's detail JSON, and every resolved
    /// block's fragment — each AES-256-GCM encrypted exactly like
    /// the deck-only snapshot, and all of it counted against the
    /// same administrator capacity policy. The entry records every
    /// file it owns, so removal and the cache manager's totals
    /// stay truthful. It also records the pin fingerprint of the
    /// formal version it captured (`pin_fp`): a later re-pin or
    /// takedown marks the entry stale (see
    /// `reconcile_cache_staleness`) instead of letting the bundle
    /// pose as the current formal version forever.
    pub(super) fn cache_deck_bundle(
        &mut self,
        key: &str,
        title: &str,
        deck: &[u8],
        page_count: i64,
        source_index_id: &str,
        index_json: &[u8],
        blocks: &[(String, String, Vec<u8>, i64)],
        pin_fp: &str,
    ) {
        if self.cache_policy.get("allowed").and_then(|v| v.as_bool()) == Some(false) {
            self.msg = "管理员已关闭离线缓存".into();
            return;
        }
        let total: i64 = deck.len() as i64
            + index_json.len() as i64
            + blocks.iter().map(|b| b.2.len() as i64).sum::<i64>();
        let max_mb = self
            .cache_policy
            .get("max_mb")
            .and_then(|v| v.as_i64())
            .unwrap_or(500);
        let used: i64 = self
            .cache_entries
            .iter()
            .filter(|e| s(e, "key") != key)
            .map(|e| i(e, "bytes"))
            .sum();
        if used + total > max_mb * 1024 * 1024 {
            self.msg = format!("超过管理员设定的缓存容量上限（{max_mb} MB）");
            return;
        }
        let Some(ck) = cache_key() else {
            self.msg = "无法创建本地缓存密钥".into();
            return;
        };
        let dir = cache_dir();
        let _ = std::fs::create_dir_all(&dir);
        let safe = |name: &str| -> String {
            name.chars()
                .map(|c| {
                    if c.is_alphanumeric() || c == '-' || c == '_' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect()
        };
        let safe_key = safe(key);
        // Two-phase publish (N5): every file is first written
        // (encrypted) under a `.part` name; only when ALL writes
        // succeed are the parts renamed over the live names and
        // the cache entry swapped (below). A mid-bundle failure
        // — disk full, IO error — therefore leaves the previous
        // bundle, files and entry alike, exactly as it was,
        // instead of the old shape: new deck/index files under
        // an old entry whose block list still names the previous
        // versions, silently read as one consistent bundle.
        let nonce = format!("{}-{}", qimu_core::auth::now_ms(), std::process::id());
        let write_part = |name: &str, plain: &[u8]| -> Result<std::path::PathBuf, String> {
            let enc = encrypt_bytes(&ck, plain).ok_or_else(|| "缓存加密失败".to_string())?;
            let part = dir.join(format!("{name}.part-{nonce}"));
            craft_atomic::atomic_write(&part, &enc).map_err(|e| e.to_string())?;
            Ok(part)
        };
        let deck_file = format!("{safe_key}.pptx.enc");
        let index_file = format!("{safe_key}.index.enc");
        let mut block_entries: Vec<Value> = Vec::new();
        let mut staged: Vec<(std::path::PathBuf, std::path::PathBuf)> = Vec::new();
        let mut result: Result<(), String> = Ok(());
        match write_part(&deck_file, deck) {
            Ok(p) => staged.push((p, dir.join(&deck_file))),
            Err(e) => result = Err(e),
        }
        if result.is_ok() {
            match write_part(&index_file, index_json) {
                Ok(p) => staged.push((p, dir.join(&index_file))),
                Err(e) => result = Err(e),
            }
        }
        if result.is_ok() {
            for (vid, unit_id, frag, pages) in blocks {
                let file = format!("{safe_key}--{}.frag.enc", safe(vid));
                match write_part(&file, frag) {
                    Ok(p) => {
                        staged.push((p, dir.join(&file)));
                        block_entries.push(json!({
                            "version_id": vid,
                            "unit_id": unit_id,
                            "file": file,
                            "bytes": frag.len() as i64,
                            "page_count": pages,
                        }));
                    }
                    Err(e) => {
                        result = Err(e);
                        break;
                    }
                }
            }
        }
        if result.is_ok() {
            // Publish: rename every staged part over its live
            // name. Same-directory renames replace atomically;
            // a failure here is the one residual window (some
            // files new, entry not yet swapped) — it needs a
            // failing rename after every write succeeded.
            for (part, fin) in &staged {
                if let Err(e) = std::fs::rename(part, fin) {
                    result = Err(e.to_string());
                    break;
                }
            }
        }
        if result.is_err() {
            for (part, _) in &staged {
                let _ = std::fs::remove_file(part);
            }
        }
        match result {
            Ok(_) => {
                self.cache_entries.retain(|e| s(e, "key") != key);
                self.cache_entries.push(json!({
                    "key": key,
                    "title": title,
                    "page_count": page_count,
                    "file": deck_file,
                    "bytes": total,
                    "enc": true,
                    "cached_ms": qimu_core::auth::now_ms(),
                    "source_index_id": source_index_id,
                    "index_file": index_file,
                    "blocks": block_entries,
                    "pin_fp": pin_fp,
                }));
                // Audit2 E-M4: an index that failed to save must
                // not report success — roll the in-memory entry
                // back out so the cache does not claim a bundle
                // the next launch will never find.
                if save_cache_index(&self.cache_entries) {
                    self.msg = format!(
                        "已缓存到本地（加密）：{title}（含索引与 {} 个模块）",
                        blocks.len()
                    );
                } else {
                    self.cache_entries.retain(|e| s(e, "key") != key);
                    self.msg = "缓存失败：缓存索引保存失败".into();
                }
            }
            Err(e) => self.msg = format!("缓存失败：{e}"),
        }
    }

    /// True when the item's offline cache is the complete bundle
    /// (T1 cache payload: index + blocks): the entry carries its
    /// source index file, the same marker `cached_index_detail`
    /// keys on, and its `blocks` array rides along in the same
    /// entry. A deck-only entry (an older snapshot, an assembly
    /// export) does not count — offline it cannot open its
    /// detail or drill into blocks. A stale entry (the item was
    /// re-pinned or taken down after the bundle was captured —
    /// see `reconcile_cache_staleness`) does not count either:
    /// offline it must not present itself as the item's current
    /// formal version. The entry's `bytes` is the whole bundle's
    /// total, so capacity and the cache manager already account
    /// for the bundle as one unit.
    pub(super) fn sr_bundle_cached(&self, item_id: &str) -> bool {
        let key = format!("sr_{item_id}");
        let dir = cache_dir();
        self.cache_entries.iter().any(|e| {
            s(e, "key") == key
                && !s(e, "index_file").is_empty()
                && e.get("stale").and_then(|v| v.as_bool()) != Some(true)
                // Audit2 E-M7: the entry record alone is not proof
                // enough — verify the files it names are really on
                // disk, so a bundle whose files were lost or moved
                // reads as "not cached" (and can simply be
                // re-cached) instead of failing only when opened
                // offline.
                && dir.join(s(e, "file")).is_file()
                && dir.join(s(e, "index_file")).is_file()
        })
    }

    /// Cache-versus-formal-version reconciliation (pin audit
    /// N3), run whenever a fresh live showroom list lands. Each
    /// showroom bundle recorded the pin fingerprint of the
    /// formal version it captured; the entry goes stale when the
    /// item's current fingerprint differs (a re-push or a
    /// re-landing re-pinned it) or when the item no longer
    /// appears in the live list at all (rejected, recalled or
    /// deleted — takedown reaches the offline face here, at the
    /// next successful refresh; a client that never reconnects
    /// never learns, which is the protocol's limit). A matching
    /// fingerprint clears the mark again. Entries recorded
    /// before fingerprints existed carry none and are left alone
    /// — unverifiable, declared as such.
    pub(super) fn reconcile_cache_staleness(&mut self) {
        let mut changed = false;
        for e in self.cache_entries.iter_mut() {
            let key = s(e, "key");
            let Some(item_id) = key.strip_prefix("sr_") else {
                continue;
            };
            let recorded = s(e, "pin_fp");
            if recorded.is_empty() {
                continue;
            }
            let stale = match self
                .showroom_live
                .iter()
                .find(|it| s(it, "id") == item_id)
            {
                Some(it) => {
                    let now = item_pin_fingerprint(it);
                    !now.is_empty() && now != recorded
                }
                None => true,
            };
            let was = e.get("stale").and_then(|v| v.as_bool()).unwrap_or(false);
            if stale != was {
                e["stale"] = json!(stale);
                changed = true;
            }
        }
        if changed {
            save_cache_index(&self.cache_entries);
        }
    }

    /// Plaza wall backfill (2026-11-25): the wall list comes
    /// from the live showroom list only, so a cold start with
    /// no reachable server rendered an empty wall even when
    /// the machine holds complete offline cache bundles. When
    /// no live list has been fetched this session (the list is
    /// still empty), seed it from the cache index's showroom
    /// bundles (`sr_*` entries): the wall gets a floor of what
    /// this machine actually holds, and each card keeps the
    /// existing offline semantics — a complete bundle opens
    /// offline through the cached detail cascade in
    /// `open_showroom_deck`, an incomplete or stale one reads
    /// through `sr_bundle_cached` and the persisted stale flag
    /// exactly as a card in an in-session list does. A
    /// successful live fetch replaces the list wholesale (the
    /// refresh paths own that assignment), so backfilled rows
    /// never mix into or duplicate live rows; card selection
    /// is keyed by item id, so it survives the swap.
    pub(super) fn backfill_showroom_from_cache(&mut self) {
        if !self.showroom_live.is_empty() {
            return;
        }
        // The on-disk index is the floor's source: reload it
        // so a backfill after a failed refresh also sees
        // bundles cached earlier in this session. Every cache
        // mutation persists the index, so this never rolls
        // the in-memory state back.
        self.cache_entries = load_cache_index();
        let mut seen = std::collections::HashSet::new();
        let mut items = Vec::new();
        for e in &self.cache_entries {
            let key = s(e, "key");
            let Some(item_id) = key.strip_prefix("sr_") else {
                continue;
            };
            if item_id.is_empty() || !seen.insert(item_id.to_string()) {
                continue;
            }
            items.push(json!({
                "id": item_id,
                "title": s(e, "title"),
                "source_index_id": s(e, "source_index_id"),
                "created_ms": i(e, "cached_ms"),
            }));
        }
        if items.is_empty() {
            return;
        }
        // Locally shadowed server items (org-copy line)
        // stay off the wall even in the offline backfill.
        items.retain(|it| !self.org_shadowed.contains(&s(it, "id")));
        self.showroom_live = items;
        // Seed covers from the bundles' cached index details —
        // the same first-resolved-version extraction the live
        // cover pass performs — so a complete bundle's card
        // shows its cover offline instead of a blank.
        for item in self.showroom_live.clone() {
            let src = s(&item, "source_index_id");
            if src.is_empty() || self.index_covers.contains_key(&src) {
                continue;
            }
            if let Some(d) = self.cached_index_detail(&s(&item, "id")) {
                if let Some(vid) = d
                    .get("resolved_entries")
                    .and_then(|r| r.as_array())
                    .and_then(|a| a.first())
                    .and_then(|e| e.get("resolved"))
                    .and_then(|r| r.get("id"))
                    .and_then(|x| x.as_str())
                {
                    self.index_covers.insert(src, vid.to_string());
                }
            }
        }
    }

    /// The cached index detail for a showroom item, when its
    /// offline bundle carries one (T1 cache payload): this is
    /// what lets a cached deck's detail — its page list and
    /// speaker scripts — resolve with no server at all.
    pub(super) fn cached_index_detail(&self, item_id: &str) -> Option<Value> {
        let key = format!("sr_{item_id}");
        let e = self.cache_entries.iter().find(|e| s(e, "key") == key)?;
        let file = s(e, "index_file");
        if file.is_empty() {
            return None;
        }
        let ck = cache_key()?;
        let data = std::fs::read(cache_dir().join(file)).ok()?;
        let plain = decrypt_bytes(&ck, &data)?;
        serde_json::from_slice(&plain).ok()
    }

    /// A block version's fragment inside an offline cache bundle:
    /// (encrypted fragment path, thumbnail directory), resolved by
    /// the background thumbnail thread when neither the local
    /// library nor the server can serve the version.
    pub(super) fn cache_bundle_block(
        &self,
        version_id: &str,
    ) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
        for e in &self.cache_entries {
            if let Some(blocks) = e.get("blocks").and_then(|b| b.as_array()) {
                for b in blocks {
                    if s(b, "version_id") == version_id {
                        let file = s(b, "file");
                        if file.is_empty() {
                            continue;
                        }
                        let dir = cache_dir();
                        return Some((dir.join(file), dir.join("thumbs").join(version_id)));
                    }
                }
            }
        }
        None
    }

    pub(super) fn remove_cache(&mut self, key: &str) {
        if let Some(e) = self
            .cache_entries
            .iter()
            .find(|e| s(e, "key") == key)
            .cloned()
        {
            let _ = std::fs::remove_file(cache_dir().join(s(&e, "file")));
            // Bundle pieces (T1 cache payload) go with the deck.
            let index_file = s(&e, "index_file");
            if !index_file.is_empty() {
                let _ = std::fs::remove_file(cache_dir().join(index_file));
            }
            if let Some(blocks) = e.get("blocks").and_then(|b| b.as_array()) {
                for b in blocks {
                    let f = s(b, "file");
                    if !f.is_empty() {
                        let _ = std::fs::remove_file(cache_dir().join(f));
                    }
                    // Audit2 E-L7: the bundle's rendered thumbnails
                    // for this block version go with it — they were
                    // never counted in the entry's bytes and used to
                    // outlive every removal, unaccounted forever.
                    let vid = s(b, "version_id");
                    if !vid.is_empty() {
                        let _ = std::fs::remove_dir_all(
                            cache_dir().join("thumbs").join(vid),
                        );
                    }
                }
            }
            // Audit2 E-M6: this entry's decrypted scratch copy in
            // open/ (named by key since the M11 fix) goes too.
            let open_dir = cache_dir().join("open");
            if let Ok(rd) = std::fs::read_dir(&open_dir) {
                let prefix = format!("{}-", key);
                for ent in rd.flatten() {
                    let name = ent.file_name().to_string_lossy().into_owned();
                    if name.starts_with(&prefix) && name.ends_with(".pptx") {
                        let _ = std::fs::remove_file(ent.path());
                    }
                }
            }
        }
        self.cache_entries.retain(|e| s(e, "key") != key);
        save_cache_index(&self.cache_entries);
        self.msg = "已移除缓存".into();
    }

    pub(super) fn open_cache(&mut self, key: &str) {
        let Some(e) = self
            .cache_entries
            .iter()
            .find(|e| s(e, "key") == key)
            .cloned()
        else {
            return;
        };
        let stored = cache_dir().join(s(&e, "file"));
        // encrypted entries are decrypted to a scratch copy for opening
        let path = if e.get("enc").and_then(|v| v.as_bool()) == Some(true) {
            let Some(ck) = cache_key() else {
                self.msg = "缺少本地缓存密钥，无法打开".into();
                return;
            };
            let data = match std::fs::read(&stored)
                .ok()
                .and_then(|d| decrypt_bytes(&ck, &d))
            {
                Some(d) => d,
                None => {
                    self.msg = "缓存解密失败".into();
                    return;
                }
            };
            let open_dir = cache_dir().join("open");
            let _ = std::fs::create_dir_all(&open_dir);
            // Audit2 E-M11: the title is peer-controlled text and
            // used to be the file name verbatim — a title with `/`
            // or `../` wrote the decrypted copy outside open/, and
            // same-title decks overwrote each other. The name is
            // the entry key plus a sanitized title suffix (both
            // reduced to filesystem-safe characters).
            let sanitize = |t: &str| -> String {
                t.chars()
                    .map(|c| {
                        if c.is_alphanumeric() || c == '-' || c == '_' {
                            c
                        } else {
                            '_'
                        }
                    })
                    .collect()
            };
            let p = open_dir.join(format!(
                "{}-{}.pptx",
                sanitize(key),
                sanitize(&s(&e, "title"))
            ));
            if std::fs::write(&p, data).is_err() {
                self.msg = "写出临时副本失败".into();
                return;
            }
            // Audit2 E-M6: these plaintext copies are scratch, not
            // an archive — sweep the directory's other decks (the
            // same discipline export_for_present applies to
            // present/) instead of accumulating decrypted copies
            // forever. A copy still open in another app simply
            // fails to delete on Windows and is retried next time.
            if let Ok(rd) = std::fs::read_dir(&open_dir) {
                for ent in rd.flatten() {
                    let other = ent.path();
                    if other != p
                        && other.extension().map(|x| x == "pptx").unwrap_or(false)
                    {
                        let _ = std::fs::remove_file(other);
                    }
                }
            }
            p
        } else {
            stored
        };
        // Local decks present in-process first (T2 hosted
        // show), then via the external DeckCraft jump; the system
        // app stays as the final fallback.
        if self.present_local_via_deckcraft(&path, &s(&e, "title")) {
            return;
        }
        let r = if cfg!(target_os = "windows") {
            std::process::Command::new("cmd")
                .args(["/C", "start", ""])
                .arg(&path)
                .spawn()
        } else if cfg!(target_os = "macos") {
            std::process::Command::new("open").arg(&path).spawn()
        } else {
            std::process::Command::new("xdg-open").arg(&path).spawn()
        };
        self.msg = match r {
            Ok(_) => format!("已打开本地副本：{}", path.display()),
            Err(e) => format!("打开失败：{e}（文件在 {}）", path.display()),
        };
    }

    /// The index half of a showroom cache bundle: the source
    /// index's detail JSON (its resolved rows replaced by the
    /// item's pinned resolution) plus each distinct pinned block
    /// version's fragment bytes (version id, unit id, bytes, page
    /// count). None when any fetch fails — the caller then caches
    /// the assembled deck only, rather than failing the cache.
    pub(super) fn fetch_cache_bundle(
        &mut self,
        source_index_id: &str,
        item: &Value,
    ) -> Option<(Vec<u8>, Vec<(String, String, Vec<u8>, i64)>)> {
        let mut detail = self
            .call("GET", &format!("/v1/indexes/{source_index_id}"), None)
            .ok()?;
        // The bundle's blocks are the item's pinned resolution
        // (the showroom list payload carries it as the item's
        // resolved_entries), not the source index head's: the
        // cached drill-down holds the formal version. The stored
        // detail is stamped with the same rows, so offline page
        // resolution reads the pinned set too.
        //
        // Single source (N4): the rows ALWAYS come from the
        // item's own pinned resolution. When the caller's payload
        // carries no resolved rows, they are fetched from the
        // item's own face — the showroom list stamps every item
        // with its pinned rows — never from the source index
        // detail, whose rows follow the index head and can name
        // different versions than the pinned deck being cached
        // (the old fallback mixed the two into one bundle). If
        // the item's rows cannot be had either, the bundle is
        // not built (the caller caches the deck alone).
        let pinned_rows = item
            .get("resolved_entries")
            .and_then(|r| r.as_array())
            .filter(|rows| !rows.is_empty())
            .cloned()
            .or_else(|| {
                let list = self.call("GET", "/v1/showroom", None).ok()?;
                let items = list.get("items")?.as_array()?;
                let mine = items.iter().find(|it| s(it, "id") == s(item, "id"))?;
                mine.get("resolved_entries")
                    .and_then(|r| r.as_array())
                    .filter(|rows| !rows.is_empty())
                    .cloned()
            });
        let rows = pinned_rows.clone()?;
        if let Some(rows) = &pinned_rows {
            detail["resolved_entries"] = Value::Array(rows.clone());
        }
        let mut seen: Vec<String> = Vec::new();
        let mut blocks = Vec::new();
        for entry in rows.iter() {
            let version = &entry["resolved"];
            let vid = s(version, "id");
            if vid.is_empty() || seen.contains(&vid) {
                continue;
            }
            seen.push(vid.clone());
            let frag = self
                .call("GET", &format!("/v1/versions/{vid}/fragment"), None)
                .ok()?;
            let bytes = b64d(&s(&frag, "data_base64")).ok()?;
            blocks.push((
                vid,
                s(&entry["entry"], "unit_id"),
                bytes,
                i(version, "page_count"),
            ));
        }
        if blocks.is_empty() {
            return None;
        }
        let detail_bytes = serde_json::to_vec(&detail).ok()?;
        Some((detail_bytes, blocks))
    }

    pub(super) fn cache_showroom_deck(&mut self, item: &Value) {
        if !self.require_org_online("缓存到本地") {
            return;
        }
        let source = s(item, "source_index_id");
        if source.is_empty() {
            self.msg = "该条目暂不支持缓存到本地".into();
            return;
        }
        // Async P3: the export leg and the bundle pull run as
        // one TM pipeline flight (the export is never gated;
        // the bundle's GET legs honor the submit-time gate
        // snapshot — while gated, the sync seat's call_k gate
        // would refuse each of them and the bundle would come
        // back None). The landing caches through the same
        // cache_deck_bundle / cache_deck seats.
        let gated = self.org_cooldown_active();
        match self.remote_submit_chain(
            RemoteKind::CachePull,
            &format!("cache:{}", s(item, "id")),
            CallReq::CachePull {
                item: item.clone(),
                source,
                gated,
            },
        ) {
            SubmitResult::Flight(_) => {}
            SubmitResult::Refused(f) | SubmitResult::Gated(f) => {
                self.msg = format!("缓存失败：{}", f.into_string());
            }
        }
    }

    /// The cache pull's landing (async P3): the sync seats,
    /// verbatim — an export failure is 缓存失败：{e} (the
    /// CallFail's UI string), corrupt bytes are
    /// 缓存失败：导出数据损坏， a landed bundle caches as a
    /// bundle, anything else caches the deck alone.
    pub(super) fn on_cache_pull_landed(&mut self, ev: RemoteEvent) {
        let report = match ev.outcome {
            Ok(r) => r,
            Err(f) => {
                self.msg = format!("缓存失败：{}", f.into_string());
                return;
            }
        };
        if report.get("corrupt").and_then(|v| v.as_bool()) == Some(true) {
            self.msg = "缓存失败：导出数据损坏".into();
            return;
        }
        let item_id = s(&report, "item_id");
        let title = s(&report, "title");
        let source = s(&report, "source");
        let bytes = b64d(&s(&report, "deck_b64")).unwrap_or_default();
        let page_count = i(&report, "page_count");
        match report.get("bundle") {
            Some(b) if !b.is_null() => {
                let detail_bytes =
                    b64d(&s(b, "detail_b64")).unwrap_or_default();
                let blocks: Vec<(String, String, Vec<u8>, i64)> = b
                    .get("blocks")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .map(|bk| {
                                (
                                    s(bk, "vid"),
                                    s(bk, "unit_id"),
                                    b64d(&s(bk, "bytes_b64"))
                                        .unwrap_or_default(),
                                    i(bk, "page_count"),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.cache_deck_bundle(
                    &format!("sr_{item_id}"),
                    &title,
                    &bytes,
                    page_count,
                    &source,
                    &detail_bytes,
                    &blocks,
                    &s(&report, "pin"),
                );
            }
            _ => {
                self.cache_deck(
                    &format!("sr_{item_id}"),
                    &title,
                    &bytes,
                    page_count,
                );
            }
        }
    }

    /// Cover for one offline-cache row, by the row's own keys:
    /// a bundle row leads with its first block's version (the
    /// thumb machinery renders cached fragments in-process);
    /// then the source index's cover; a plain showroom snapshot
    /// falls back to the live item's cover; a plain assembly
    /// snapshot falls back to the assembly's own cover (the
    /// `cover` field of the assemblies list).
    pub(super) fn cache_cover(&self, e: &Value) -> String {
        if let Some(vid) = e
            .get("blocks")
            .and_then(|b| b.as_array())
            .and_then(|a| a.first())
            .map(|b| s(b, "version_id"))
            .filter(|v| !v.is_empty())
        {
            return vid;
        }
        let cover = self
            .index_covers
            .get(&s(e, "source_index_id"))
            .cloned()
            .unwrap_or_default();
        if !cover.is_empty() {
            return cover;
        }
        let key = s(e, "key");
        if let Some(item_id) = key.strip_prefix("sr_") {
            let cover = self.showroom_cover(item_id);
            if !cover.is_empty() {
                return cover;
            }
        }
        if let Some(a) = self.my_assemblies.iter().find(|a| s(a, "id") == key) {
            return s(a, "cover");
        }
        String::new()
    }
}

/// The cache pull's worker body (async P3): the sync
/// `cache_showroom_deck` + `fetch_cache_bundle` legs executed
/// off the UI thread. The export POST is a bare Rest call
/// (never gated — the sync seat calls it through `call`, whose
/// gate the entrance's own org-online check precedes); the
/// bundle's GET legs run only when the submit-time gate
/// snapshot was open, and any bundle failure yields no bundle
/// (the sync `.ok()?` discipline) rather than failing the
/// pull. An export failure is the flight's error, verbatim.
pub(super) async fn exec_cache_pull(
    client: crate::remote::RemoteClient,
    snap: crate::remote::RouteSnap,
    item: Value,
    source: String,
    gated: bool,
) -> (bool, Result<Value, CallFail>) {
    let item_id = s(&item, "id");
    let data = match client
        .call(
            &snap.server,
            snap.token.as_deref(),
            "POST",
            &format!("/v1/showroom/{item_id}/export"),
            Some(json!({ "kind": "personal" })),
        )
        .await
    {
        Ok(d) => d,
        Err(f) => return (true, Err(f)),
    };
    let bytes = match b64d(&s(&data, "data_base64")) {
        Ok(b) => b,
        Err(_) => {
            return (
                true,
                Ok(json!({ "corrupt": true, "item_id": item_id })),
            );
        }
    };
    // The bundle (fetch_cache_bundle's legs, verbatim order):
    // skipped wholesale while gated.
    let mut bundle: Option<Value> = None;
    if !gated {
        'bundle: {
            let Ok(mut detail) = client
                .call(
                    &snap.server,
                    snap.token.as_deref(),
                    "GET",
                    &format!("/v1/indexes/{source}"),
                    None,
                )
                .await
            else {
                break 'bundle;
            };
            let pinned_rows = item
                .get("resolved_entries")
                .and_then(|r| r.as_array())
                .filter(|rows| !rows.is_empty())
                .cloned()
                .or_else(|| {
                    // The sync fallback: the item's own rows
                    // from the showroom list face.
                    None
                });
            let pinned_rows = match pinned_rows {
                Some(r) => Some(r),
                None => {
                    let list = client
                        .call(
                            &snap.server,
                            snap.token.as_deref(),
                            "GET",
                            "/v1/showroom",
                            None,
                        )
                        .await
                        .ok();
                    list.and_then(|list| {
                        let items = list.get("items")?.as_array()?;
                        let mine =
                            items.iter().find(|it| s(it, "id") == item_id)?;
                        mine.get("resolved_entries")
                            .and_then(|r| r.as_array())
                            .filter(|rows| !rows.is_empty())
                            .cloned()
                    })
                }
            };
            let Some(rows) = pinned_rows else { break 'bundle };
            detail["resolved_entries"] = Value::Array(rows.clone());
            let mut seen: Vec<String> = Vec::new();
            let mut blocks: Vec<Value> = Vec::new();
            let mut failed = false;
            for entry in rows.iter() {
                let version = &entry["resolved"];
                let vid = s(version, "id");
                if vid.is_empty() || seen.contains(&vid) {
                    continue;
                }
                seen.push(vid.clone());
                let frag = client
                    .call(
                        &snap.server,
                        snap.token.as_deref(),
                        "GET",
                        &format!("/v1/versions/{vid}/fragment"),
                        None,
                    )
                    .await
                    .ok();
                let Some(frag) = frag else {
                    failed = true;
                    break;
                };
                let Ok(fbytes) = b64d(&s(&frag, "data_base64")) else {
                    failed = true;
                    break;
                };
                blocks.push(json!({
                    "vid": vid,
                    "unit_id": s(&entry["entry"], "unit_id"),
                    "bytes_b64": b64e(&fbytes),
                    "page_count": i(version, "page_count"),
                }));
            }
            if failed || blocks.is_empty() {
                break 'bundle;
            }
            let Ok(detail_bytes) = serde_json::to_vec(&detail) else {
                break 'bundle;
            };
            bundle = Some(json!({
                "detail_b64": b64e(&detail_bytes),
                "blocks": blocks,
            }));
        }
    }
    (
        true,
        Ok(json!({
            "item_id": item_id,
            "title": s(&item, "title"),
            "source": source,
            "page_count": i(&data, "page_count"),
            "deck_b64": b64e(&bytes),
            "pin": item_pin_fingerprint(&item),
            "bundle": bundle,
        })),
    )
}
