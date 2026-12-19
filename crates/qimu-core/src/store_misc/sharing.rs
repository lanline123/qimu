//! Shares, coded/link shares, the personal library and the
//! item access checks (share / scope / guest reachability).

use crate::auth::{new_id, new_share_code, now_ms};
use crate::store::*;
use rusqlite::{params, OptionalExtension};
use std::collections::HashSet;

impl Store {
    pub fn create_share(
        &self,
        item_kind: &str,
        item_id: &str,
        title: &str,
        from_user: &str,
        target_kind: &str,
        target_id: &str,
        note: &str,
    ) -> SResult<String> {
        Ok(self
            .create_share_coded(
                item_kind,
                item_id,
                title,
                from_user,
                target_kind,
                target_id,
                note,
                0,
            )?
            .0)
    }

    /// Create a share carrying its org share code and expiry
    /// (share-code ruling 2026-11-30). Every server share gets
    /// a code: 8 characters from the unambiguous alphabet in
    /// `auth`, unique among live (unexpired) shares —
    /// generation retries on collision, and a code freed by
    /// expiry may be handed out again. `expires_ms` of 0
    /// means the share never expires. Returns (id, code).
    pub fn create_share_coded(
        &self,
        item_kind: &str,
        item_id: &str,
        title: &str,
        from_user: &str,
        target_kind: &str,
        target_id: &str,
        note: &str,
        expires_ms: i64,
    ) -> SResult<(String, String)> {
        let now = now_ms();
        let mut code = String::new();
        for _ in 0..32 {
            let candidate = new_share_code();
            let clash: i64 = self
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM shares WHERE code=?1 AND (expires_ms=0 OR expires_ms>?2)",
                    params![candidate, now],
                    |r| r.get(0),
                )
                .map_err(db_err)?;
            if clash == 0 {
                code = candidate;
                break;
            }
        }
        if code.is_empty() {
            return Err("分享码生成失败，请重试".into());
        }
        let id = new_id("shr2");
        self.conn
            .execute(
                "INSERT INTO shares(id, item_kind, item_id, title, from_user, target_kind, target_id, note, created_ms, code, expires_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                params![id, item_kind, item_id, title, from_user, target_kind, target_id, note, now, code, expires_ms],
            )
            .map_err(db_err)?;
        Ok((id, code))
    }

    // ---------------- share architecture (2026-12-15) ----------------
    //
    // One seat for the share model's moving parts: the
    // optional acquisition password (Argon2 hash only,
    // never listed), the server-held snapshot package of
    // a group share (the corresponding version's deck
    // bytes in the content-addressed file store, so group
    // members can open/save it while the sharer is
    // offline and after the source itself is gone; its
    // management — withdraw — sits with the sender, the
    // group owner, or the administrator standing at
    // or above the sender's level — their own level and
    // below is their scope (identity model 2026-12-20),
    // see `withdraw_share`), the source
    // fingerprint that detects a follow-latest change,
    // and the recipient set an update notification fans
    // out to. The server routes assemble/refresh through
    // these; no second copy of the rules lives there.

    /// Set (or clear, with an empty hash) a share's
    /// acquisition password. The password gates every
    /// acquisition channel (tail D, 2026-12-15): code,
    /// link, and identity-addressed inbox delivery
    /// alike — a recipient opens / accepts / claims the
    /// snapshot only after presenting it once, which
    /// records a per-user unlock (`share_unlocks`).
    pub fn set_share_password(&self, share_id: &str, password_hash: &str) -> SResult<()> {
        self.conn
            .execute(
                "UPDATE shares SET password_hash=?2 WHERE id=?1",
                params![share_id, password_hash],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Whether `password` opens this share: true when the
    /// share carries no password, or the presented one
    /// verifies against the stored hash.
    pub fn share_password_ok(&self, share_id: &str, password: &str) -> SResult<bool> {
        let hash: Option<String> = self
            .conn
            .query_row(
                "SELECT password_hash FROM shares WHERE id=?1",
                params![share_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        Ok(match hash {
            None => false,
            Some(h) if h.is_empty() => true,
            Some(h) => crate::auth::verify_password(password, &h),
        })
    }

    /// Record that `user_id` presented this share's
    /// password correctly (inbox gate, tail D): the
    /// unlock is per user, so a dept/group share stays
    /// locked for everyone who has not presented it.
    pub fn unlock_share(&self, share_id: &str, user_id: &str) -> SResult<()> {
        self.conn
            .execute(
                "INSERT OR IGNORE INTO share_unlocks(share_id, user_id, unlocked_ms) VALUES(?1,?2,?3)",
                params![share_id, user_id, now_ms()],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn share_unlocked_by(&self, share_id: &str, user_id: &str) -> SResult<bool> {
        let n: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM share_unlocks WHERE share_id=?1 AND user_id=?2",
                params![share_id, user_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        Ok(n > 0)
    }

    /// The one password gate every acquisition seat
    /// asks (tail D): open when the share carries no
    /// password, for its sender, for a super admin
    /// managing it, for a code claimer (the claim
    /// already presented the password), and for a
    /// recipient who unlocked it from the inbox.
    pub fn share_password_gate_ok(
        &self,
        share: &serde_json::Value,
        user: &UserRec,
    ) -> SResult<bool> {
        if share["has_password"] != true
            || share["from_user"] == user.id.as_str()
            || user.role == "super"
        {
            return Ok(true);
        }
        let share_id = share["id"].as_str().unwrap_or("");
        Ok(self.share_claimed_by(share_id, &user.id)?
            || self.share_unlocked_by(share_id, &user.id)?)
    }

    /// The snapshot seat of one share: (file hash, file
    /// name, fingerprint it was assembled from).
    pub fn share_snapshot(&self, share_id: &str) -> SResult<Option<(String, String, String)>> {
        self.conn
            .query_row(
                "SELECT snapshot_hash, snapshot_name, snapshot_fingerprint FROM shares WHERE id=?1",
                params![share_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(db_err)
    }

    /// Land a (re)assembled snapshot package on a share.
    /// Returns true when the package actually changed —
    /// the follow-latest signal: library entries saved
    /// from this share advance to the new snapshot hash
    /// (their own copies are never written back over;
    /// each side edits its own library) and the caller
    /// fans the update notification out. The first
    /// landing (creation) is not an update.
    pub fn set_share_snapshot(
        &self,
        share_id: &str,
        file_hash: &str,
        file_name: &str,
        fingerprint: &str,
    ) -> SResult<bool> {
        let old = self.share_snapshot(share_id)?;
        let Some((old_hash, _, _)) = old else {
            return Ok(false);
        };
        let now = now_ms();
        self.conn
            .execute(
                "UPDATE shares SET snapshot_hash=?2, snapshot_name=?3, snapshot_ms=?4, snapshot_fingerprint=?5, updated_ms=?4 WHERE id=?1",
                params![share_id, file_hash, file_name, now, fingerprint],
            )
            .map_err(db_err)?;
        let changed = !old_hash.is_empty() && old_hash != file_hash;
        if changed {
            self.conn
                .execute(
                    "UPDATE library_entries SET snapshot_hash=?2 WHERE share_id=?1",
                    params![share_id, file_hash],
                )
                .map_err(db_err)?;
        }
        Ok(changed)
    }

    /// The deck bytes a share's snapshot holds for
    /// (item_kind, item_id), assembled server-side from
    /// the same canonical export material every export
    /// seat consumes — one byte source. A showroom deck
    /// presents its anchored index's resolved entries, a
    /// canonical index its own, a product its canonical
    /// PPT materials concatenated in material order.
    /// This deck form is what the link-share package
    /// follows to the latest (its artifact is an
    /// importable deck file, the standing caliber);
    /// the share snapshot proper for a product is the
    /// full manifest below. None when the source
    /// presents no pages (gone, legacy, empty).
    pub fn share_deck_bytes(
        &self,
        item_kind: &str,
        item_id: &str,
    ) -> SResult<Option<Vec<u8>>> {
        if item_kind == "product" {
            return self.product_snapshot_deck_bytes(item_id);
        }
        self.share_snapshot_bytes(item_kind, item_id)
    }

    /// The snapshot package a share holds for
    /// (item_kind, item_id). Showroom and canonical
    /// index shares hold their deck bytes as before. A
    /// product share holds the product snapshot
    /// manifest (product snapshot line, 2026-12-15):
    /// every material kind travels — canonical PPT by
    /// reference plus its concatenated deck blob, file
    /// materials (video / PDF / Word / 3D) by blob,
    /// link URLs and intro bodies verbatim, the
    /// material tree beside them — so a recipient can
    /// see and save the whole product while the sharer
    /// is offline or the source is gone, including a
    /// product with no PPT material at all. None when
    /// the source presents nothing (gone, legacy,
    /// empty deck) — the share then stands on its
    /// reference alone.
    pub fn share_snapshot_bytes(
        &self,
        item_kind: &str,
        item_id: &str,
    ) -> SResult<Option<Vec<u8>>> {
        self.share_snapshot_bytes_inner(item_kind, item_id, false)
    }

    /// The organization-server seat of
    /// `share_snapshot_bytes`: a product manifest is
    /// assembled with legacy material paths confined to
    /// the store root, so a share can never carry bytes
    /// (or a path string) from outside it (Q1).
    pub fn share_snapshot_bytes_confined(
        &self,
        item_kind: &str,
        item_id: &str,
    ) -> SResult<Option<Vec<u8>>> {
        self.share_snapshot_bytes_inner(item_kind, item_id, true)
    }

    fn share_snapshot_bytes_inner(
        &self,
        item_kind: &str,
        item_id: &str,
        confine_legacy_paths: bool,
    ) -> SResult<Option<Vec<u8>>> {
        fn finish(
            materialized: (
                Vec<crate::pptx::Package>,
                Vec<crate::manifest::Binding>,
                Vec<Vec<String>>,
            ),
        ) -> SResult<Option<Vec<u8>>> {
            let (pkgs, _bindings, binding_scripts) = materialized;
            if pkgs.is_empty() {
                return Ok(None);
            }
            let mut assembled = crate::assemble::assemble(&pkgs)?;
            let mut cursor = 0usize;
            for scripts in &binding_scripts {
                for script in scripts {
                    if !script.is_empty() {
                        crate::pptx::set_notes_text(&mut assembled, cursor, script);
                    }
                    cursor += 1;
                }
            }
            Ok(Some(assembled.to_bytes()?))
        }
        match item_kind {
            "module_index" => {
                // Line B2c: the share snapshot resolves on
                // the Share face (not through the product
                // reference path), so it honours the publish
                // strategy as a share.
                let Some(head) = self.get_module_index_branch_head(item_id, "main")? else {
                    return Ok(None);
                };
                let entries = self.read_module_index_entries_resolved_for_surface(
                    item_id,
                    &head,
                    crate::module_model::StrategySurface::Share,
                    None,
                )?;
                if entries.is_empty()
                    && !self.index_is_frozen_with_manifest(item_id)?
                {
                    return Ok(None);
                }
                finish(self.strategy_export_material(item_id, &entries)?)
            }
            "showroom" => {
                let Some(item) = self.get_showroom(item_id)? else {
                    return Ok(None);
                };
                let Some(index_id) = &item.canon_index_id else {
                    return Ok(None);
                };
                let entries = self.read_showroom_canon_entries(
                    index_id,
                    item.canon_commit_id.as_deref(),
                    None,
                )?;
                if entries.is_empty()
                    && !self.index_is_frozen_with_manifest(index_id)?
                {
                    return Ok(None);
                }
                finish(self.strategy_export_material(index_id, &entries)?)
            }
            "product" => match if confine_legacy_paths {
                self.product_snapshot_manifest_confined(item_id)?
            } else {
                self.product_snapshot_manifest(item_id)?
            } {
                Some((manifest, _blobs)) => Ok(Some(
                    serde_json::to_vec(&manifest)
                        .map_err(|e| format!("产品快照组装失败：{e}"))?,
                )),
                None => Ok(None),
            },
            _ => Ok(None),
        }
    }

    /// One length-prefixed fact in a share fingerprint's
    /// fact string: free-text facts (a product intro, a
    /// material body) can themselves contain the separator
    /// characters, so a bare delimiter join could let two
    /// different sources spell the same fact string.
    fn push_share_content_fact(facts: &mut String, value: &str) {
        facts.push_str(&value.len().to_string());
        facts.push(':');
        facts.push_str(value);
        facts.push('|');
    }

    /// The presented-content facts of one resolved
    /// canonical entry, in presentation order: the version
    /// identity the entry actually lands on (the same
    /// consumption / recycle-bin resolution
    /// `canon_export_material` materializes), the language
    /// group it actually presents, and every presented
    /// page in reference order — page and reference
    /// identity, position, the canonical content record's
    /// blob hash (the very bytes the snapshot assembles),
    /// the entity row's content hash and exact content
    /// fingerprint beside it, and a hash of the speaker
    /// notes (讲稿) the snapshot writes back.
    ///
    /// Page identity alone is not content: a page entity
    /// keeps its id (and its version and language group
    /// theirs) across an in-place content edit — 100kW
    /// becoming 120kW moves only the content hashes — so
    /// a fingerprint over identities alone never sees the
    /// edit and the follow-latest refresh never fires.
    /// The notes ride separately because a notes edit
    /// whose package could not be rebuilt leaves the
    /// content hash standing while the recorded notes
    /// (which the snapshot applies) still move.
    fn push_share_presented_entry_facts(
        &self,
        facts: &mut String,
        entry: &crate::module_model::ModuleIndexEntry,
    ) {
        Self::push_share_content_fact(facts, "entry");
        let resolved = self
            .get_resolved_module_version(&entry.version_id)
            .ok()
            .flatten();
        let Some(version) = resolved else {
            Self::push_share_content_fact(facts, &entry.version_id);
            Self::push_share_content_fact(facts, &entry.language);
            Self::push_share_content_fact(facts, "unresolved");
            facts.push(';');
            return;
        };
        Self::push_share_content_fact(facts, &version.id);
        Self::push_share_content_fact(facts, &entry.language);
        match self.list_module_pages(&version.id, &entry.language) {
            Ok(pages) => {
                Self::push_share_content_fact(facts, &pages.len().to_string());
                for (index, page) in pages.iter().enumerate() {
                    Self::push_share_content_fact(facts, &index.to_string());
                    Self::push_share_content_fact(facts, &page.position.to_string());
                    Self::push_share_content_fact(facts, &page.id);
                    Self::push_share_content_fact(facts, &page.reference_id);
                    let canonical_hash =
                        crate::module_model::page_content_hash(&self.conn, &page.id)
                            .ok()
                            .flatten()
                            .unwrap_or_default();
                    Self::push_share_content_fact(facts, &canonical_hash);
                    Self::push_share_content_fact(facts, &page.content_hash);
                    Self::push_share_content_fact(facts, &page.fingerprint);
                    Self::push_share_content_fact(
                        facts,
                        &crate::store::sha256_hex(page.notes_text.as_bytes()),
                    );
                }
            }
            Err(_) => {
                Self::push_share_content_fact(facts, "pages-unreadable");
            }
        }
        facts.push(';');
    }

    /// The follow-latest change detector: a hash of the
    /// source facts a snapshot presents — for every
    /// presented canonical entry its resolved version,
    /// presented language and presented pages' content
    /// (see `push_share_presented_entry_facts`), and for
    /// a product every material kind beside its PPT
    /// entries — cheap next to re-assembling the deck,
    /// so a read seat can tell "the latest moved" before
    /// it pays for assembly. Each arm reads the source
    /// through the very chain its snapshot assembles
    /// from (`share_snapshot_bytes`): a showroom through
    /// its pin board / anchored commit entries, an index
    /// through its main-branch head, a product through
    /// its materials' canonical entries. Empty when the
    /// source no longer presents anything (the standing
    /// snapshot then simply stands).
    pub fn share_source_fingerprint(&self, item_kind: &str, item_id: &str) -> String {
        let mut facts = String::new();
        // Complete freeze (lines B2/B2b): a frozen face's
        // fingerprint is the captured manifest's facts —
        // source movement behind the freeze must not read
        // as a share update.
        let frozen_index = match item_kind {
            "module_index" => Some(item_id.to_string()),
            "showroom" => self
                .get_showroom(item_id)
                .ok()
                .flatten()
                .and_then(|item| item.canon_index_id),
            _ => None,
        };
        if let Some(index_id) = frozen_index {
            if self.index_is_frozen_with_manifest(&index_id).unwrap_or(false) {
                if let Ok(Some(presentation)) =
                    self.read_frozen_presentation(&index_id)
                {
                    for entry in &presentation.entries {
                        Self::push_share_content_fact(&mut facts, "frozen-entry");
                        Self::push_share_content_fact(&mut facts, &entry.module_id);
                        Self::push_share_content_fact(&mut facts, &entry.version_id);
                        Self::push_share_content_fact(&mut facts, &entry.language);
                        for page in &entry.pages {
                            Self::push_share_content_fact(&mut facts, &page.page_id);
                            Self::push_share_content_fact(
                                &mut facts,
                                &page.content_hash,
                            );
                            Self::push_share_content_fact(
                                &mut facts,
                                &page.fingerprint,
                            );
                            Self::push_share_content_fact(
                                &mut facts,
                                &crate::store::sha256_hex(
                                    page.notes_text.as_bytes(),
                                ),
                            );
                        }
                        facts.push(';');
                    }
                    return facts;
                }
            }
        }
        match item_kind {
            "showroom" => {
                if let Ok(Some(item)) = self.get_showroom(item_id) {
                    if let Some(index_id) = &item.canon_index_id {
                        if let Ok(entries) = self.read_showroom_canon_entries(
                            index_id,
                            item.canon_commit_id.as_deref(),
                            None,
                        ) {
                            for e in &entries {
                                self.push_share_presented_entry_facts(&mut facts, e);
                            }
                        }
                    }
                }
            }
            "module_index" => {
                if let Ok(Some(head)) = self.get_module_index_branch_head(item_id, "main") {
                    // Line B2c: 分享 honours the publish
                    // strategy — a reviewed/frozen share does
                    // not report unreviewed movement.
                    if let Ok(entries) = self.read_module_index_entries_resolved_for_surface(
                        item_id,
                        &head,
                        crate::module_model::StrategySurface::Share,
                        None,
                    ) {
                        for e in &entries {
                            self.push_share_presented_entry_facts(&mut facts, e);
                        }
                    }
                }
            }
            "product" => {
                // Every material kind stands in the
                // fingerprint (product snapshot line): a
                // swapped video blob, an edited intro, a
                // changed link or a re-filed material is a
                // follow-latest change exactly like a new
                // PPT version — and a PPT page edited in
                // place, identity unmoved, is one too.
                if let Ok(p) = self.get_product(item_id) {
                    Self::push_share_content_fact(&mut facts, &p.name);
                    Self::push_share_content_fact(&mut facts, &p.intro);
                    Self::push_share_content_fact(&mut facts, &p.cover_ref);
                    facts.push(';');
                }
                if let Ok(folders) = self.list_product_material_folders(item_id) {
                    for f in &folders {
                        Self::push_share_content_fact(&mut facts, &f.id);
                        Self::push_share_content_fact(&mut facts, &f.parent_id);
                        Self::push_share_content_fact(&mut facts, &f.name);
                        Self::push_share_content_fact(&mut facts, &f.sort.to_string());
                        facts.push(';');
                    }
                }
                if let Ok(materials) = self.list_product_materials(item_id) {
                    for m in &materials {
                        Self::push_share_content_fact(&mut facts, &m.id);
                        Self::push_share_content_fact(&mut facts, &m.kind);
                        Self::push_share_content_fact(&mut facts, &m.title);
                        Self::push_share_content_fact(&mut facts, &m.ref_kind);
                        Self::push_share_content_fact(&mut facts, &m.ref_id);
                        Self::push_share_content_fact(&mut facts, &m.path);
                        Self::push_share_content_fact(&mut facts, &m.url);
                        Self::push_share_content_fact(&mut facts, &m.body);
                        Self::push_share_content_fact(&mut facts, &m.folder_id);
                        Self::push_share_content_fact(&mut facts, &m.sort.to_string());
                        facts.push(';');
                        if m.kind == "ppt" {
                            if let Ok(Some(entries)) =
                                self.product_material_canon_entries(m, None)
                            {
                                for e in &entries {
                                    self.push_share_presented_entry_facts(&mut facts, e);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        if facts.is_empty() {
            String::new()
        } else {
            crate::store::sha256_hex(facts.as_bytes())
        }
    }

    /// Every user a share currently reaches — targeted
    /// user, department subtree members, group members,
    /// code claimers — minus the sender and minus anyone
    /// who deleted their record (a dismissed share
    /// delivers no updates). The update-notification
    /// fan-out set, and the snapshot claim's recipient
    /// test beside it.
    pub fn share_recipients(&self, share: &serde_json::Value) -> SResult<Vec<String>> {
        let share_id = share["id"].as_str().unwrap_or("");
        let from_user = share["from_user"].as_str().unwrap_or("");
        let mut out: Vec<String> = Vec::new();
        let mut push = |uid: &str, out: &mut Vec<String>| {
            if !uid.is_empty() && uid != from_user && !out.iter().any(|u| u == uid) {
                out.push(uid.to_string());
            }
        };
        match share["target_kind"].as_str() {
            Some("user") => push(share["target_id"].as_str().unwrap_or(""), &mut out),
            Some("group") => {
                for m in self.custom_group_members(share["target_id"].as_str().unwrap_or(""))? {
                    push(&m, &mut out);
                }
            }
            Some("dept") => {
                let target = share["target_id"].as_str().unwrap_or("");
                for u in self.list_users()? {
                    if u.disabled {
                        continue;
                    }
                    for d in self.user_dept_ids(&u.id)? {
                        if self.dept_within(&d, target)? {
                            push(&u.id, &mut out);
                            break;
                        }
                    }
                }
            }
            _ => {}
        }
        {
            let mut stmt = self
                .conn
                .prepare("SELECT user_id FROM share_claims WHERE share_id=?1")
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![share_id], |r| r.get::<_, String>(0))
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            for uid in rows {
                push(&uid, &mut out);
            }
        }
        // Library savers follow the share even when the
        // targeting no longer names them.
        {
            let mut stmt = self
                .conn
                .prepare("SELECT DISTINCT user_id FROM library_entries WHERE share_id=?1")
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![share_id], |r| r.get::<_, String>(0))
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            for uid in rows {
                push(&uid, &mut out);
            }
        }
        let mut kept = Vec::new();
        for uid in out {
            if !self.dismissed_share_ids(&uid)?.contains(share_id) {
                kept.push(uid);
            }
        }
        Ok(kept)
    }

    /// Push one follow-latest update to every current
    /// recipient (share architecture, 2026-12-15): a
    /// `share_update` notification through the standing
    /// message channel — the client's notification pull
    /// re-reads the inbox/library on it, so the update
    /// arrives without a manual refresh. Best-effort per
    /// recipient, like every notification fan-out.
    pub fn notify_share_update(&self, share: &serde_json::Value) {
        let title = share["title"].as_str().unwrap_or("");
        if let Ok(recipients) = self.share_recipients(share) {
            for uid in recipients {
                let _ = self.notify_user(
                    &uid,
                    "share_update",
                    &format!("分享已更新：{title}"),
                    "分享方更新了内容，已跟随最新同步到服务器快照；你库里的副本不受影响。",
                    "share",
                    share["id"].as_str().unwrap_or(""),
                );
            }
        }
    }

    /// Link-share options (share architecture,
    /// 2026-12-15): the acquisition password hash and
    /// the source identity the server package follows,
    /// with the fingerprint it was assembled from.
    pub fn set_link_share_options(
        &self,
        token_hash: &str,
        password_hash: &str,
        source_kind: &str,
        source_id: &str,
        source_fingerprint: &str,
    ) -> SResult<()> {
        self.conn
            .execute(
                "UPDATE link_shares SET password_hash=?2, source_kind=?3, source_id=?4, source_fingerprint=?5 WHERE token_hash=?1",
                params![token_hash, password_hash, source_kind, source_id, source_fingerprint],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Whether `password` opens this link share (no
    /// password set = open to every token holder).
    pub fn link_share_password_ok(&self, token_hash: &str, password: &str) -> SResult<bool> {
        let hash: Option<String> = self
            .conn
            .query_row(
                "SELECT password_hash FROM link_shares WHERE token_hash=?1",
                params![token_hash],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        Ok(match hash {
            None => false,
            Some(h) if h.is_empty() => true,
            Some(h) => crate::auth::verify_password(password, &h),
        })
    }

    /// Advance a link share's server package to the
    /// source's latest (follow-latest): returns true
    /// when the package changed, and the recorded
    /// claimers are notified — their saved copies stand
    /// untouched (each side edits its own library), the
    /// push tells them a newer package waits behind the
    /// same link.
    pub fn update_link_share_package(
        &self,
        token_hash: &str,
        file_hash: &str,
        size: i64,
        fingerprint: &str,
    ) -> SResult<bool> {
        let old: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT file_hash, title FROM link_shares WHERE token_hash=?1",
                params![token_hash],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(db_err)?;
        let Some((old_hash, title)) = old else {
            return Ok(false);
        };
        self.conn
            .execute(
                "UPDATE link_shares SET file_hash=?2, size=?3, source_fingerprint=?4, updated_ms=?5 WHERE token_hash=?1",
                params![token_hash, file_hash, size, fingerprint, now_ms()],
            )
            .map_err(db_err)?;
        let changed = old_hash != file_hash;
        if changed {
            let mut stmt = self
                .conn
                .prepare("SELECT user_id FROM link_share_claims WHERE token_hash=?1")
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![token_hash], |r| r.get::<_, String>(0))
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            for uid in rows {
                let _ = self.notify_user(
                    &uid,
                    "share_update",
                    &format!("分享已更新：{title}"),
                    "分享方更新了内容，新版已自动同步到你的库；你原来那份副本不受影响，不会被覆盖。",
                    "link_share",
                    token_hash,
                );
            }
        }
        Ok(changed)
    }

    /// Record a link-share claimer and the package hash
    /// just delivered to them (tail D): the claim is
    /// what lets a later follow-latest update reach
    /// this user by identity alone — no link re-paste,
    /// no password re-ask (both were presented at the
    /// first claim).
    ///
    /// The exactly-once cursor is PER DEVICE (old-tail
    /// T6): the same account on two machines must land
    /// the new package on both, so the delivery record
    /// keys on (token_hash, user_id, device_id) — the
    /// device being the business deviceId the session
    /// logged in from (user ruling 2026-12-20; the
    /// statistics installId no longer keys business
    /// state). The account-level claim row stays as
    /// the authorization registry (who may claim by
    /// identity at all) and keeps its `delivered_hash`
    /// as the last package delivered to any device,
    /// for downgrade compatibility; it no longer gates
    /// delivery. A session carrying no device id
    /// (older client, CLI) lands in the empty-device
    /// bucket, which keeps the legacy one-cursor
    /// behaviour among such sessions only.
    pub fn claim_link_share_record(
        &self,
        token_hash: &str,
        user_id: &str,
        device_id: &str,
        delivered_hash: &str,
    ) -> SResult<()> {
        let now = now_ms();
        self.conn
            .execute(
                "INSERT INTO link_share_claims(token_hash, user_id, claimed_ms, delivered_hash) VALUES(?1,?2,?3,?4) ON CONFLICT(token_hash, user_id) DO UPDATE SET delivered_hash=excluded.delivered_hash",
                params![token_hash, user_id, now, delivered_hash],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "INSERT INTO link_share_deliveries(token_hash, user_id, device_id, delivered_hash, delivered_ms) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(token_hash, user_id, device_id) DO UPDATE SET delivered_hash=excluded.delivered_hash, delivered_ms=excluded.delivered_ms",
                params![token_hash, user_id, device_id, delivered_hash, now],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// The package hash last delivered to THIS DEVICE
    /// of this claimer (old-tail T6), or None when the
    /// account never claimed the link (the auto-update
    /// door then refuses: identity alone grants nothing
    /// without the first claim). A claimed account on a
    /// device with no delivery row yet — a second
    /// machine, or one that was offline when the update
    /// landed elsewhere — reads as an empty cursor:
    /// the standing package is new to that device and
    /// claimable exactly once there, whenever it comes
    /// online. One device claiming never advances
    /// another device's cursor.
    pub fn link_claim_delivered(
        &self,
        token_hash: &str,
        user_id: &str,
        device_id: &str,
    ) -> SResult<Option<String>> {
        let claimed: Option<String> = self
            .conn
            .query_row(
                "SELECT delivered_hash FROM link_share_claims WHERE token_hash=?1 AND user_id=?2",
                params![token_hash, user_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        if claimed.is_none() {
            return Ok(None);
        }
        let delivered: Option<String> = self
            .conn
            .query_row(
                "SELECT delivered_hash FROM link_share_deliveries WHERE token_hash=?1 AND user_id=?2 AND device_id=?3",
                params![token_hash, user_id, device_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        Ok(Some(delivered.unwrap_or_default()))
    }

    /// Legacy adoption (user ruling 2026-12-20): a
    /// delivery cursor recorded under the installId by
    /// a pre-deviceId client is claimed ONCE into the
    /// deviceId row — same delivered hash, legacy row
    /// removed — so upgrading never re-offers a package
    /// this machine already landed, and never strands
    /// the cursor under the statistics identity. When
    /// the device row already stands it wins and the
    /// legacy row is left for the old client that wrote
    /// it. Returns the device cursor exactly as
    /// `link_claim_delivered` would after adoption.
    pub fn adopt_legacy_link_delivery(
        &self,
        token_hash: &str,
        user_id: &str,
        device_id: &str,
        legacy_install_id: &str,
    ) -> SResult<Option<String>> {
        let standing = self.link_claim_delivered(token_hash, user_id, device_id)?;
        if standing.is_none()
            || device_id.is_empty()
            || legacy_install_id.is_empty()
            || legacy_install_id == device_id
            || standing.as_deref() != Some("")
        {
            return Ok(standing);
        }
        let legacy: Option<(String, i64)> = self
            .conn
            .query_row(
                "SELECT delivered_hash, delivered_ms FROM link_share_deliveries WHERE token_hash=?1 AND user_id=?2 AND device_id=?3",
                params![token_hash, user_id, legacy_install_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(db_err)?;
        let Some((hash, ms)) = legacy else {
            return Ok(standing);
        };
        self.conn
            .execute(
                "INSERT INTO link_share_deliveries(token_hash, user_id, device_id, delivered_hash, delivered_ms) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(token_hash, user_id, device_id) DO NOTHING",
                params![token_hash, user_id, device_id, hash, ms],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "DELETE FROM link_share_deliveries WHERE token_hash=?1 AND user_id=?2 AND device_id=?3",
                params![token_hash, user_id, legacy_install_id],
            )
            .map_err(db_err)?;
        Ok(Some(hash))
    }

    /// Every link share carrying a follow source, as
    /// (token_hash, row) — the server sweep's work list
    /// for follow-latest detection (tail D).
    pub fn list_link_shares(&self) -> SResult<Vec<(String, serde_json::Value)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT token_hash FROM link_shares WHERE source_kind<>'' AND source_id<>''")
            .map_err(db_err)?;
        let hashes = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        let mut out = Vec::new();
        for hash in hashes {
            if let Some(row) = self.get_link_share(&hash)? {
                out.push((hash, row));
            }
        }
        Ok(out)
    }

    /// Tie a library entry to the share it was saved
    /// from (follow-latest): the entry advances with the
    /// share's snapshot and its owner joins the update
    /// fan-out; editing either library never writes into
    /// the other.
    pub fn link_library_entry_to_share(
        &self,
        entry_id: &str,
        share_id: &str,
        snapshot_hash: &str,
    ) -> SResult<()> {
        self.conn
            .execute(
                "UPDATE library_entries SET share_id=?2, snapshot_hash=?3 WHERE id=?1",
                params![entry_id, share_id, snapshot_hash],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Record that `user_id` resolved this share by its code.
    /// A claim makes the share reach the claimer exactly as
    /// if it had been targeted at them — the code is the
    /// credential (share-code ruling 2026-11-30). A claim
    /// never extends the share's life: past expiry the share
    /// is closed to recipients and claimers alike.
    pub fn claim_share(&self, share_id: &str, user_id: &str) -> SResult<()> {
        self.conn
            .execute(
                "INSERT OR IGNORE INTO share_claims(share_id, user_id, claimed_ms) VALUES(?1,?2,?3)",
                params![share_id, user_id, now_ms()],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// The recipient deletes their share record (user
    /// ruling 2026-12-15): the dismissal is per-user —
    /// a dept/group share keeps reaching everyone else —
    /// and it stops updates for this user: the inbox
    /// drops the record and `share_reaches_user` no
    /// longer grants through it, claim included. Already
    /// saved/cached copies are untouched. Returns false
    /// when no such share exists.
    pub fn dismiss_share(&self, share_id: &str, user_id: &str) -> SResult<bool> {
        let exists: bool = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM shares WHERE id=?1",
                params![share_id],
                |r| r.get::<_, i64>(0),
            )
            .map_err(db_err)?
            > 0;
        if !exists {
            return Ok(false);
        }
        self.conn
            .execute(
                "INSERT OR IGNORE INTO share_dismissals(share_id, user_id, dismissed_ms) VALUES(?1,?2,?3)",
                params![share_id, user_id, now_ms()],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "DELETE FROM share_claims WHERE share_id=?1 AND user_id=?2",
                params![share_id, user_id],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "DELETE FROM share_unlocks WHERE share_id=?1 AND user_id=?2",
                params![share_id, user_id],
            )
            .map_err(db_err)?;
        Ok(true)
    }

    /// Share ids this user dismissed (deleted their
    /// record of): the inbox and access scans skip them.
    pub fn dismissed_share_ids(
        &self,
        user_id: &str,
    ) -> SResult<std::collections::HashSet<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT share_id FROM share_dismissals WHERE user_id=?1")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![user_id], |r| r.get::<_, String>(0))
            .map_err(db_err)?;
        let mut out = std::collections::HashSet::new();
        for row in rows {
            out.insert(row.map_err(db_err)?);
        }
        Ok(out)
    }

    /// Withdraw a share (user ruling 2026-12-15, share
    /// model — separate from organization publication):
    /// deleting a share one issued oneself withdraws it —
    /// recipients who never cached/saved it can no longer
    /// receive it, already-cached copies stand untouched,
    /// and updates stop (the row, its claims and its
    /// dismissals go, so inbox / resolve / access grant
    /// all close at once). The group owner, a super
    /// admin, or a dept_admin covering the sender (the sender sits
    /// at or below that administrator's level) may
    /// likewise withdraw a share issued into the group. A recipient's own delete is the
    /// per-user dismissal above, never this. Returns
    /// None when no such share exists, Some(false) when
    /// the actor holds no withdraw right.
    pub fn withdraw_share(
        &self,
        share_id: &str,
        actor: &UserRec,
    ) -> SResult<Option<bool>> {
        let row: Option<(String, String, String)> = self
            .conn
            .query_row(
                "SELECT from_user, target_kind, target_id FROM shares WHERE id=?1",
                params![share_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(db_err)?;
        let Some((from_user, target_kind, target_id)) = row else {
            return Ok(None);
        };
        let mut allowed = from_user == actor.id || actor.role == "super";
        if !allowed && target_kind == "group" {
            if let Some((_, owner)) = self.custom_group(&target_id)? {
                allowed = owner == actor.id;
            }
            // A group share's management sits with the
            // administrator of the sender's level (share
            // architecture, 2026-12-15; identity model
            // 2026-12-20): a dept_admin whose level the
            // sender sits at or below may withdraw it, as
            // for a publication; a peer-subtree or
            // below-level dept_admin may not.
            if !allowed {
                allowed =
                    self.dept_admin_covers_user(actor, &from_user, false)?;
            }
        }
        if !allowed {
            return Ok(Some(false));
        }
        self.conn
            .execute("DELETE FROM shares WHERE id=?1", params![share_id])
            .map_err(db_err)?;
        self.conn
            .execute(
                "DELETE FROM share_claims WHERE share_id=?1",
                params![share_id],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "DELETE FROM share_dismissals WHERE share_id=?1",
                params![share_id],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "DELETE FROM share_unlocks WHERE share_id=?1",
                params![share_id],
            )
            .map_err(db_err)?;
        Ok(Some(true))
    }

    /// Withdraw every share the actor issued of one item
    /// (the sender's seat on their own card): same
    /// landing as `withdraw_share`, counted. Only the
    /// sender's own shares go — a group owner's withdraw
    /// of someone else's group share is per-record.
    pub fn withdraw_my_shares_of(
        &self,
        item_kind: &str,
        item_id: &str,
        actor: &UserRec,
    ) -> SResult<usize> {
        let ids: Vec<String> = self
            .list_shares()?
            .into_iter()
            .filter(|s| {
                s["item_kind"] == item_kind
                    && s["item_id"] == item_id
                    && s["from_user"] == actor.id.as_str()
            })
            .filter_map(|s| s["id"].as_str().map(str::to_string))
            .collect();
        let mut n = 0;
        for id in &ids {
            if self.withdraw_share(id, actor)? == Some(true) {
                n += 1;
            }
        }
        Ok(n)
    }

    pub fn share_claimed_by(&self, share_id: &str, user_id: &str) -> SResult<bool> {
        let n: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM share_claims WHERE share_id=?1 AND user_id=?2",
                params![share_id, user_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        Ok(n > 0)
    }

    /// Create a true-link share row (true-link ruling
    /// 2026-11-30, DESIGN §2/§3): the package bytes already
    /// sit in the content-addressed file store under
    /// `file_hash`; this row is the token's metadata. Only
    /// the token's SHA-256 is stored (`token_hash`) — the
    /// token itself never touches the database.
    #[allow(clippy::too_many_arguments)]
    pub fn create_link_share(
        &self,
        token_hash: &str,
        title: &str,
        kind: &str,
        note: &str,
        from_user: &str,
        file_hash: &str,
        file_name: &str,
        size: i64,
        expires_ms: i64,
    ) -> SResult<()> {
        self.conn
            .execute(
                "INSERT INTO link_shares(token_hash, title, kind, note, from_user, file_hash, file_name, size, created_ms, expires_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                params![token_hash, title, kind, note, from_user, file_hash, file_name, size, now_ms(), expires_ms],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// One true-link share by token hash, metadata only —
    /// the resolve face. `from_name` is resolved the way
    /// list_shares resolves it.
    pub fn get_link_share(&self, token_hash: &str) -> SResult<Option<serde_json::Value>> {
        let row = self
            .conn
            .query_row(
                "SELECT title, kind, note, from_user, file_hash, file_name, size, created_ms, expires_ms, password_hash, source_kind, source_id, source_fingerprint, updated_ms FROM link_shares WHERE token_hash=?1",
                params![token_hash],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, i64>(7)?,
                        r.get::<_, i64>(8)?,
                        r.get::<_, String>(9)?,
                        r.get::<_, String>(10)?,
                        r.get::<_, String>(11)?,
                        r.get::<_, String>(12)?,
                        r.get::<_, i64>(13)?,
                    ))
                },
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other),
            })
            .map_err(db_err)?;
        let Some((
            title,
            kind,
            note,
            from_user,
            file_hash,
            file_name,
            size,
            created_ms,
            expires_ms,
            password_hash,
            source_kind,
            source_id,
            source_fingerprint,
            updated_ms,
        )) = row
        else {
            return Ok(None);
        };
        let from_name = self
            .list_users()?
            .iter()
            .find(|u| u.id == from_user)
            .map(|u| u.display_name.clone())
            .unwrap_or(from_user.clone());
        Ok(Some(serde_json::json!({
            "title": title,
            "kind": kind,
            "note": note,
            "from_user": from_user,
            "from_name": from_name,
            "file_hash": file_hash,
            "file_name": file_name,
            "size": size,
            "created_ms": created_ms,
            "expires_ms": expires_ms,
            "has_password": !password_hash.is_empty(),
            "source_kind": source_kind,
            "source_id": source_id,
            "source_fingerprint": source_fingerprint,
            "updated_ms": updated_ms,
        })))
    }

    /// Delete a true-link share row (expiry sweep). The
    /// package file stays in the content-addressed store:
    /// it is shared by hash and its reclamation is the
    /// file store's own concern (DESIGN §3).
    pub fn delete_link_share(&self, token_hash: &str) -> SResult<()> {
        self.conn
            .execute(
                "DELETE FROM link_shares WHERE token_hash=?1",
                params![token_hash],
            )
            .map_err(db_err)?;
        self.conn
            .execute(
                "DELETE FROM link_share_claims WHERE token_hash=?1",
                params![token_hash],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Delete every expired true-link share row; returns
    /// how many were swept. Called on link creation so the
    /// table self-cleans without a background job.
    pub fn sweep_expired_link_shares(&self) -> SResult<usize> {
        let n = self
            .conn
            .execute(
                "DELETE FROM link_shares WHERE expires_ms>0 AND expires_ms<=?1",
                params![now_ms()],
            )
            .map_err(db_err)?;
        Ok(n)
    }

    pub fn list_shares(&self) -> SResult<Vec<serde_json::Value>> {
        let users = self.list_users()?;
        let name_of = |uid: &str| {
            users
                .iter()
                .find(|u| u.id == uid)
                .map(|u| u.display_name.clone())
                .unwrap_or_else(|| uid.to_string())
        };
        let mut stmt = self
            .conn
            .prepare("SELECT id, item_kind, item_id, title, from_user, target_kind, target_id, note, created_ms, code, expires_ms, password_hash, snapshot_hash, snapshot_ms, updated_ms FROM shares ORDER BY created_ms DESC")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, String>(0)?,
                    "item_kind": r.get::<_, String>(1)?,
                    "item_id": r.get::<_, String>(2)?,
                    "title": r.get::<_, String>(3)?,
                    "from_user": r.get::<_, String>(4)?,
                    "from_name": name_of(&r.get::<_, String>(4)?),
                    "target_kind": r.get::<_, String>(5)?,
                    "target_id": r.get::<_, String>(6)?,
                    "note": r.get::<_, String>(7)?,
                    "created_ms": r.get::<_, i64>(8)?,
                    "code": r.get::<_, String>(9)?,
                    "expires_ms": r.get::<_, i64>(10)?,
                    "has_password": !r.get::<_, String>(11)?.is_empty(),
                    "has_snapshot": !r.get::<_, String>(12)?.is_empty(),
                    "snapshot_ms": r.get::<_, i64>(13)?,
                    "updated_ms": r.get::<_, i64>(14)?,
                }))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn get_showroom(&self, id: &str) -> SResult<Option<ShowroomRec>> {
        // Perf line P7: was list_showroom(None) — the whole
        // table plus the whole trash overlay — filtered in
        // memory for one row, on paths as hot as the client's
        // locality probe (has_local_showroom) and every
        // showroom assembly. Same semantics exactly: the row
        // by primary key (get_showroom_any), hidden when a
        // trash overlay row names it.
        let Some(item) = self.get_showroom_any(id)? else {
            return Ok(None);
        };
        let trashed: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM trash_items WHERE kind='showroom' AND object_id=?1)",
                params![id],
                |r| r.get::<_, i64>(0),
            )
            .map_err(db_err)?
            != 0;
        Ok(if trashed { None } else { Some(item) })
    }

    pub fn add_library_entry(
        &self,
        user_id: &str,
        item_kind: &str,
        item_id: &str,
        title: &str,
        folder: &str,
    ) -> SResult<String> {
        // Perf line P7: the already-saved check is one
        // indexed lookup (p7_library_entries_user), not a
        // whole list_library load scanned in memory.
        let existing: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM library_entries WHERE user_id=?1 AND item_kind=?2 AND item_id=?3 ORDER BY added_ms DESC LIMIT 1",
                params![user_id, item_kind, item_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        if let Some(existing_id) = existing {
            return Ok(existing_id);
        }
        let id = new_id("lib");
        self.conn
            .execute(
                "INSERT INTO library_entries(id, user_id, item_kind, item_id, title, folder, added_ms) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![id, user_id, item_kind, item_id, title, folder, now_ms()],
            )
            .map_err(db_err)?;
        Ok(id)
    }

    pub fn list_library(&self, user_id: &str) -> SResult<Vec<serde_json::Value>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, item_kind, item_id, title, folder, added_ms, share_id, snapshot_hash FROM library_entries WHERE user_id=?1 ORDER BY added_ms DESC")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![user_id], |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, String>(0)?,
                    "item_kind": r.get::<_, String>(1)?,
                    "item_id": r.get::<_, String>(2)?,
                    "title": r.get::<_, String>(3)?,
                    "folder": r.get::<_, String>(4)?,
                    "added_ms": r.get::<_, i64>(5)?,
                    "share_id": r.get::<_, String>(6)?,
                    "snapshot_hash": r.get::<_, String>(7)?,
                }))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn remove_library_entry(&self, id: &str, user_id: &str) -> SResult<()> {
        self.conn
            .execute(
                "DELETE FROM library_entries WHERE id=?1 AND user_id=?2",
                params![id, user_id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Can this user access a showroom item at item level: it is live and
    /// (its source group is visible, or it was shared to them / their
    /// department / one of their custom groups), or they submitted it and
    /// still have source access. A library reference never grants access.
    pub fn showroom_item_access(&self, user: &UserRec, item: &ShowroomRec) -> SResult<bool> {
        if user.role == "super" {
            return Ok(true);
        }
        // Canonical anchor (line SR1-a): the canonical
        // index's group is the item's source for visibility.
        // (The legacy source-index leg retired with the old
        // index model in retire batch 5.)
        let source_visible = match &item.canon_index_id {
            Some(id) => match self.get_module_index(id) {
                Ok(Some(index)) => self.can_see_group(user, &index.group_id)?,
                _ => false,
            },
            None => false,
        };
        if item.submitted_by == user.id {
            return Ok(item.canon_index_id.is_none() || source_visible);
        }
        if item.state != "live" {
            return Ok(false);
        }
        if source_visible {
            return Ok(true);
        }
        if self.scope_reaches_user(user, &item.scope, &item.submitted_by)? {
            return Ok(true);
        }
        self.share_reaches_user(user, "showroom", &item.id)
    }

    /// Does a publication scope (§7.8) reach this user?
    ///
    /// Department tiers anchor on the **submitter's** department — the
    /// same anchoring the index scope uses — so a submission from a
    /// leaf department never accidentally covers the company. A
    /// submitter with no department has no range to scope to; the
    /// submission is rejected at submit time rather than silently
    /// publishing to nobody.
    ///
    /// `private` never grants anything here: it means the pre-scope
    /// behavior, where the source group and explicit shares decide.
    pub fn scope_reaches_user(
        &self,
        user: &UserRec,
        scope: &str,
        owner_id: &str,
    ) -> SResult<bool> {
        if scope == SCOPE_ORG_PUBLIC {
            return Ok(true);
        }
        if scope == "private" {
            return Ok(false);
        }
        if let Some(gid) = scope.strip_prefix(SCOPE_GROUP_PREFIX) {
            return Ok(self
                .list_custom_groups_for(&user.id)?
                .iter()
                .any(|g| g["id"].as_str() == Some(gid)));
        }
        let owner_depts = self.user_dept_ids(owner_id)?;
        let my_depts = self.user_dept_ids(&user.id)?;
        if owner_depts.is_empty() || my_depts.is_empty() {
            return Ok(false);
        }
        for anchor in &owner_depts {
            match scope {
                "dept" => {
                    if my_depts.iter().any(|d| d == anchor) {
                        return Ok(true);
                    }
                }
                "dept_sub" => {
                    for d in &my_depts {
                        if self.dept_within(d, anchor)? {
                            return Ok(true);
                        }
                    }
                }
                "parent_org" => {
                    if let Some(parent) = self.dept_parent_of(anchor)? {
                        for d in &my_depts {
                            if self.dept_within(d, &parent)? {
                                return Ok(true);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(false)
    }

    /// The direct parent of a department row (None at the root). The
    /// `parent_org` tier means "one step up the submitter's chain,
    /// including that node's own subtree", so this is the only
    /// lookup that tier needs.
    pub fn dept_parent_of(&self, dept_id: &str) -> SResult<Option<String>> {
        self.conn
            .query_row(
                "SELECT parent_id FROM departments WHERE id=?1",
                params![dept_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()
            .map_err(db_err)
            .map(Option::flatten)
    }

    /// Does a live share of (item_kind, item_id) reach this
    /// user — targeted at them directly, at a department they
    /// belong to (sub-departments included), or at a custom
    /// group they are a member of? This is the share-as-grant
    /// scan the showroom access funnel has always run; the
    /// unit / index funnels run it under their own kinds
    /// (share extension, user ruling 2026-11-30). Only share
    /// records are scanned — a library reference never grants
    /// access.
    pub fn share_reaches_user(
        &self,
        user: &UserRec,
        item_kind: &str,
        item_id: &str,
    ) -> SResult<bool> {
        let my_depts = self.user_dept_ids(&user.id)?;
        let my_groups: Vec<String> = self
            .list_custom_groups_for(&user.id)?
            .iter()
            .filter_map(|g| g["id"].as_str().map(|s| s.to_string()))
            .collect();
        let claimed: HashSet<String> = {
            let mut stmt = self
                .conn
                .prepare("SELECT share_id FROM share_claims WHERE user_id=?1")
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![user.id], |r| r.get::<_, String>(0))
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            rows.into_iter().collect()
        };
        // A dismissed share record grants nothing and
        // delivers no updates (user ruling 2026-12-15).
        let dismissed = self.dismissed_share_ids(&user.id)?;
        for s in self.list_shares()? {
            if s["item_kind"] != item_kind || s["item_id"] != item_id {
                continue;
            }
            if dismissed.contains(s["id"].as_str().unwrap_or("")) {
                continue;
            }
            // An expired share is closed (share-code ruling
            // 2026-11-30): it grants access to no one, not
            // even to users who claimed it while it lived.
            if share_expired(&s) {
                continue;
            }
            if claimed.contains(s["id"].as_str().unwrap_or("")) {
                return Ok(true);
            }
            // Inbox password gate (tail D): a password
            // share grants no content access to an
            // identity recipient who has not unlocked
            // it — the card stands in the inbox, the
            // content behind it stays shut.
            if s["has_password"] == true
                && s["from_user"] != user.id.as_str()
                && !self.share_unlocked_by(s["id"].as_str().unwrap_or(""), &user.id)?
            {
                continue;
            }
            match s["target_kind"].as_str() {
                Some("user") if s["target_id"] == user.id => return Ok(true),
                Some("group")
                    if my_groups
                        .iter()
                        .any(|g| Some(g.as_str()) == s["target_id"].as_str()) =>
                {
                    return Ok(true)
                }
                Some("dept") => {
                    if let Some(t) = s["target_id"].as_str() {
                        for d in &my_depts {
                            if self.dept_within(d, t)? {
                                return Ok(true);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(false)
    }

    /// A canonical module index is reachable when its group
    /// is visible to the user, or when a live share of the
    /// index itself reaches them — the share is the access
    /// grant (line SR3-d; the legacy unit/index funnels
    /// retired in batch 5). This is the access funnel of the
    /// share value domain's `module_index` kind (creation,
    /// revalidation, export).
    pub fn module_index_access(
        &self,
        user: &UserRec,
        index: &crate::module_model::ModuleIndex,
    ) -> SResult<bool> {
        Ok(self.can_see_group(user, &index.group_id)?
            || self.share_reaches_user(user, "module_index", &index.id)?)
    }

    /// The canonical versions one canon-anchored showroom item
    /// presents, entry by entry through the standing
    /// presentation read (`read_showroom_canon_entries`: pin
    /// board first, anchored commit as fallback — the same
    /// chain the published face serves), each with the
    /// presented language and exactly that language group's
    /// page entity ids. Only active formal versions present:
    /// a resolution landing on a draft or a trashed version
    /// contributes nothing (the guest funnel's standing rule,
    /// carried to the canonical arm). A legacy-anchored item,
    /// or an anchor that no longer resolves, presents nothing
    /// here — fail-closed, never a partial widening. This is
    /// the one canonical source-fact read both the derived
    /// visibility funnel and the guest funnel consume, so the
    /// two can never disagree about what a published canonical
    /// presentation shows.
    pub(crate) fn canon_presented_versions(
        &self,
        item: &ShowroomRec,
    ) -> Vec<(crate::module_model::ModuleVersion, String, Vec<String>)> {
        let Some(canon_index_id) = &item.canon_index_id else {
            return Vec::new();
        };
        let Ok(entries) = self.read_showroom_canon_entries(
            canon_index_id,
            item.canon_commit_id.as_deref(),
            None,
        ) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in entries {
            let Ok(Some(version)) = self.get_module_version(&entry.version_id) else {
                continue;
            };
            if version.kind != crate::module_model::VersionKind::Formal
                || version.trashed_ms.is_some()
            {
                continue;
            }
            let pages = self
                .list_module_pages(&version.id, &entry.language)
                .map(|ps| ps.into_iter().map(|pg| pg.id).collect())
                .unwrap_or_default();
            out.push((version, entry.language, pages));
        }
        out
    }

    /// Guest (anonymous) visibility of a showroom item (org-model
    /// G2/G3): live, and carrying the org_public scope. That is the
    /// whole of the anonymous visible set this phase (DESIGN §2.3).
    pub fn guest_item_visible(&self, item: &ShowroomRec) -> bool {
        item.state == "live" && scope_allows_guest(&item.scope)
    }

    /// Whether a canonical module version is among the versions
    /// some live org_public canon-anchored showroom item
    /// presents (the guest funnel's canonical arm; the legacy
    /// arm retired with the old version routes, retire batch
    /// 4): a guest reaches a canonical version only through a
    /// published presentation's source chain, never by bare
    /// version id, and only the exact formal version the
    /// presentation resolves to.
    pub fn guest_canon_published_version(&self, version_id: &str) -> SResult<bool> {
        for item in self.list_showroom(Some("live"))? {
            if !scope_allows_guest(&item.scope) {
                continue;
            }
            if self
                .canon_presented_versions(&item)
                .iter()
                .any(|(v, _, _)| v.id == version_id)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Page-level guest reach on the canonical arm: the page
    /// entity must sit in the presented language group of a
    /// version a live org_public canon-anchored item presents.
    /// A sibling page of the same version in another language
    /// group, or in no presented group, stays unreachable —
    /// the presentation shows exactly these pages and the
    /// guest funnel grants exactly what it shows.
    pub fn guest_canon_published_page(&self, page_id: &str) -> SResult<bool> {
        for item in self.list_showroom(Some("live"))? {
            if !scope_allows_guest(&item.scope) {
                continue;
            }
            if self
                .canon_presented_versions(&item)
                .iter()
                .any(|(_, _, pages)| pages.iter().any(|p| p == page_id))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
