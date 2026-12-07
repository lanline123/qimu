//! 服务器（组织）演示稿的本地副本域：物化前置、删除遮蔽、版本映射
//! （impl App 自 org_copy.rs）。
//!
//! The local-first copy rule (user ruling 2026-12-02): Qimu is
//! a local application whose functions do not depend on a
//! server. Content that came from the local library is edited
//! in place; content that came from a server is NEVER written
//! back to the server original — the first modification
//! materializes a local copy (the deck's content registered
//! into this library through the canonical import channel,
//! then a local showroom item anchored on the import's
//! canonical index, living
//! in 演示厅「我的」·本地演示）, and that modification and
//! every later one land on the copy. A modification must
//! never fail because a server is unreachable; it may only
//! fail when the deck's content is not on this machine at
//! all, and then with a human reason.
//!
//! The modification entrances share the one front door
//! (`ensure_org_materialized`): the deck rename (cards.rs),
//! the speaker-script saves (content_light.rs / present.rs /
//! showroom.rs) and the reorder save-as (showroom.rs). The
//! #31 detail acts and the version-keyed saves reach the
//! same door through the resolution helpers below
//! (`org_resolve_version_map` / `org_ensure_version_copy`):
//! a server-owned block opened in #31 is materialized
//! through the deck that holds it, and the write is
//! re-keyed onto the copy's ids before it runs.
//! Organization actions — submit, apply-for-public, review,
//! save-to-my-library — keep their server channel and never
//! pass through here.
//!
//! DELETION is the standing exception (user ruling
//! 2026-12-02 15:36): deleting a server deck does NOT
//! materialize a copy to delete. It is a purely local
//! removal (`org_remove_local`): the deck is shadowed
//! (org_shadowed) and its cache bundle dropped — the server
//! original is untouched, nothing is sent anywhere, and the
//! removal cannot fail for want of a server. Its inverse is
//! lifting the shadow (the trash funnel's undo); the deck
//! itself returns through the server-directory sync.

use super::*;

impl App {
    /// The local copy a server deck was materialized into,
    /// when an earlier modification already built one.
    pub(super) fn org_copy_of(&self, item_id: &str) -> Option<String> {
        self.org_copies
            .get(item_id)
            .and_then(|rec| rec.get("copy_id"))
            .and_then(|v| v.as_str())
            .filter(|id| !id.is_empty())
            .map(|id| id.to_string())
    }

    /// The local version standing in for a server version
    /// (the materialization map), when the version's deck
    /// has been copied. Modification channels keyed on a
    /// version id — the speaker-scripts save above all —
    /// resolve through here so they land on the copy.
    pub(super) fn org_local_version(&self, server_version_id: &str) -> Option<String> {
        for rec in self.org_copies.values() {
            if let Some(v) = rec
                .get("versions")
                .and_then(|m| m.get(server_version_id))
                .and_then(|v| v.as_str())
                .filter(|id| !id.is_empty())
            {
                return Some(v.to_string());
            }
        }
        None
    }

    /// The showroom item whose pinned resolution holds this
    /// unit (any of its entries) or any of these versions —
    /// the deck a server-owned block in #31 must be
    /// materialized through. The live lists carry the items
    /// as this client knows them; their `resolved_entries`
    /// name the entry's unit and the resolved version, the
    /// same rows `org_materialize` plans the copy from.
    pub(super) fn org_item_holding(
        &self,
        unit_id: &str,
        version_ids: &[&str],
    ) -> Option<String> {
        for item in self
            .showroom_live
            .iter()
            .chain(self.showroom_pending.iter())
        {
            let item_id = s(item, "id");
            if item_id.is_empty() {
                continue;
            }
            let Some(rows) = item
                .get("resolved_entries")
                .and_then(|r| r.as_array())
            else {
                continue;
            };
            for row in rows {
                if !unit_id.is_empty()
                    && s(&row["entry"], "unit_id") == unit_id
                {
                    return Some(item_id);
                }
                let vid = s(&row["resolved"], "id");
                if !vid.is_empty() && version_ids.contains(&vid.as_str()) {
                    return Some(item_id);
                }
            }
        }
        None
    }

    /// Resolve server version ids to the ids the pending
    /// write must land on (the #31 funnels' id remap):
    /// a version this library already holds maps to itself;
    /// a server-owned version maps to its materialized
    /// copy's version, building the copy first through the
    /// front door when the owning deck can be found. Every
    /// requested version must resolve — one that cannot (no
    /// owning deck on this machine, or the deck's pinned
    /// copy does not contain it) fails with the honest
    /// reason, and the caller writes nothing anywhere: the
    /// server original is never the fallback (user ruling
    /// 2026-12-02). With no local library open the map is
    /// the identity — the call_work throat guard owns that
    /// refusal.
    pub(super) fn org_resolve_version_map(
        &mut self,
        unit_id: &str,
        version_ids: &[String],
    ) -> Result<std::collections::HashMap<String, String>, String> {
        let mut map: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        let Some(local) = self.local.clone() else {
            for vid in version_ids {
                map.insert(vid.clone(), vid.clone());
            }
            return Ok(map);
        };
        let mut missing: Vec<String> = Vec::new();
        for vid in version_ids {
            if local.has_local_version(vid) {
                map.insert(vid.clone(), vid.clone());
            } else if let Some(lvid) = self.org_local_version(vid) {
                map.insert(vid.clone(), lvid);
            } else {
                missing.push(vid.clone());
            }
        }
        if !missing.is_empty() {
            let refs: Vec<&str> =
                version_ids.iter().map(String::as_str).collect();
            match self.org_item_holding(unit_id, &refs) {
                Some(item_id) => {
                    self.ensure_org_materialized(&item_id)?;
                    for vid in &missing {
                        match self.org_local_version(vid) {
                            Some(lvid) => {
                                map.insert(vid.clone(), lvid);
                            }
                            None => {
                                return Err(tr("这份内容来自服务器，它的演示副本里没有这个版本，无法在本机修改").to_string());
                            }
                        }
                    }
                }
                None => {
                    return Err(tr("这份内容来自服务器，本机还没有它的副本，也找不到它所属的演示，无法建立本地副本").to_string());
                }
            }
        }
        Ok(map)
    }

    /// Lenient sibling of `org_resolve_version_map` for
    /// unit-keyed writes (the #31 header edit, use-sel's
    /// clear form): resolve whichever candidates can be
    /// resolved — one success establishes the copy (and,
    /// through it, the local unit) — and fail only when
    /// none can, with the last honest reason.
    pub(super) fn org_resolve_version_map_lenient(
        &mut self,
        unit_id: &str,
        version_ids: &[String],
    ) -> Result<std::collections::HashMap<String, String>, String> {
        let mut merged: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        let mut last_err: Option<String> = None;
        for cand in version_ids {
            match self
                .org_resolve_version_map(unit_id, std::slice::from_ref(cand))
            {
                Ok(m) => merged.extend(m),
                Err(e) => last_err = Some(e),
            }
        }
        if merged.is_empty() {
            if let Some(e) = last_err {
                return Err(e);
            }
        }
        Ok(merged)
    }

    /// Resolve the unit a unit-keyed write must land on:
    /// the unit itself when this library holds it (or no
    /// library is open — the call_work throat guard owns
    /// that case); otherwise its materialized copy's unit,
    /// established through any of the candidate versions
    /// the caller's open detail carries. Err is the honest
    /// reason when no copy can be established.
    pub(super) fn org_resolve_unit(
        &mut self,
        unit_id: &str,
        candidate_version_ids: &[String],
    ) -> Result<String, String> {
        let Some(local) = self.local.clone() else {
            return Ok(unit_id.to_string());
        };
        if local.has_local_unit(unit_id) {
            return Ok(unit_id.to_string());
        }
        let map =
            self.org_resolve_version_map_lenient(unit_id, candidate_version_ids)?;
        map.values()
            .next()
            .and_then(|vid| local.local_unit_of_version(vid))
            .ok_or_else(|| {
                tr("这份内容来自服务器，本机还没有它的副本，也找不到它所属的演示，无法建立本地副本").to_string()
            })
    }

    /// Ensure one server version has a materialized copy
    /// (the version-keyed funnels that resolve through
    /// `org_local_version` alone — the speaker-scripts save
    /// above all): build the copy through the front door
    /// when the owning deck can be found; a version that
    /// cannot be copied is an honest error, never a reason
    /// to write the server original.
    pub(super) fn org_ensure_version_copy(
        &mut self,
        version_id: &str,
    ) -> Result<(), String> {
        if self.org_local_version(version_id).is_some() {
            return Ok(());
        }
        match self.org_item_holding("", &[version_id]) {
            Some(item_id) => {
                self.ensure_org_materialized(&item_id)?;
                if self.org_local_version(version_id).is_some() {
                    Ok(())
                } else {
                    Err(tr("这份内容来自服务器，它的演示副本里没有这个版本，无法在本机修改").to_string())
                }
            }
            None => Err(
                tr("这份内容来自服务器，本机还没有它的副本，也找不到它所属的演示，无法建立本地副本").to_string(),
            ),
        }
    }

    /// Drop the locally shadowed server items from a freshly
    /// read live list (the refresh paths' assignment filter):
    /// a deck the user deleted through the local-copy path
    /// must not resurface when the server list is re-fetched.
    pub(super) fn org_unshadowed(&self, items: Vec<Value>) -> Vec<Value> {
        if self.org_shadowed.is_empty() {
            return items;
        }
        items
            .into_iter()
            .filter(|it| !self.org_shadowed.contains(&s(it, "id")))
            .collect()
    }

    /// Shadow a server item locally after its copy was
    /// deleted: the wall lists drop it at once here, and the
    /// refresh paths' `org_unshadowed` filter keeps later
    /// fetches from bringing it back. The server original is
    /// untouched; restoring the copy from the trash does NOT
    /// lift the shadow (the copy returns as an independent
    /// local deck — see the trash page's wording).
    pub(super) fn org_shadow_add(&mut self, item_id: &str) {
        if self.org_shadowed.insert(item_id.to_string()) {
            self.persist_org_shadowed();
        }
        self.showroom_live.retain(|it| s(it, "id") != item_id);
        self.showroom_pending.retain(|it| s(it, "id") != item_id);
    }

    /// Lift a server item's local shadow (the local
    /// removal's undo): the item rejoins the live lists at
    /// the next refresh — nothing is fetched or restored
    /// here, and an item whose cache bundle went with the
    /// removal re-downloads when it is next opened online.
    pub(super) fn org_shadow_remove(&mut self, item_id: &str) {
        if self.org_shadowed.remove(item_id) {
            self.persist_org_shadowed();
        }
    }

    fn persist_org_shadowed(&self) {
        let arr: Vec<Value> = self
            .org_shadowed
            .iter()
            .map(|id| Value::String(id.clone()))
            .collect();
        save_client_settings(json!({ "org_shadowed_items": arr }));
    }

    /// The one locality criterion for showroom decks: a deck
    /// is LOCAL when this library's showroom table holds its
    /// row. The in-memory list is the fast path; behind a
    /// stale list the store itself is asked, so the verdict
    /// is the same fact the local dispatcher's ownership arms
    /// read (Store::get_showroom) — the funnel and the
    /// dispatcher can never disagree about which side owns a
    /// deck, and a deck the list merely forgot is never
    /// mistaken for a server deck. Every locality judgment in
    /// the client (the trash funnel's gates, the rename gate,
    /// this module's front door) goes through here.
    pub(super) fn showroom_is_local(&self, item_id: &str) -> bool {
        if self.local_showroom.iter().any(|x| s(x, "id") == item_id) {
            return true;
        }
        match &self.local {
            Some(local) => local.has_local_showroom(item_id),
            None => false,
        }
    }

    /// Remove a server deck from this machine (user ruling
    /// 2026-12-02 15:36, the deletion exception to the copy
    /// rule): shadow it so no refresh resurrects it, and drop
    /// its offline cache bundle. The server original is
    /// untouched and nothing is sent anywhere — the removal
    /// works offline and cannot fail. The callers (the trash
    /// funnel) record the undo (lifting the shadow) and word
    /// the result; this is only the state change.
    pub(super) fn org_remove_local(&mut self, item_id: &str) {
        self.org_shadow_add(item_id);
        let key = format!("sr_{item_id}");
        if self.cache_entries.iter().any(|e| s(e, "key") == key) {
            self.remove_cache(&key);
        }
    }

    /// Land an organization presentation into this library
    /// (line VZ, VG item 12): the member-side channel VP
    /// built, driven end to end — the fetch bundle rides one
    /// TM production flight (produce.rs's CanonLand job: the
    /// fetch GET, the wire decode, core's single-transaction
    /// landing, the local item minted over the landed
    /// index); the finish speaks and refreshes. The source
    /// is never written back: the landed copy is local stock
    /// from birth, edited and re-published from here. The
    /// detail face's 落地到本地库 seat calls this.
    pub(super) fn land_presentation(&mut self, item: &Value) {
        let item_id = s(item, "id");
        let title = s(item, "title");
        let title = if title.is_empty() {
            "演示稿".to_string()
        } else {
            title
        };
        match self.submit_produce(
            RemoteKind::ProduceCanonLand,
            &format!("canon-land:{item_id}"),
            ProduceJob::CanonLand {
                item_id: item_id.clone(),
                title: title.clone(),
            },
            ProduceCtx::CanonLand {
                title,
                copy: false,
            },
        ) {
            Ok(()) => {}
            Err(f) => self.msg = format!("落地失败：{}", f.into_string()),
        }
    }

    /// Copy a presentation into a NEW local presentation
    /// (line VZ, VG item 11): the entry sequence is copied
    /// BY REFERENCE on the canonical presentation object —
    /// no module, version or page entity is duplicated. A
    /// deck this library holds copies in-process through
    /// core (`LocalStore::copy_canonical_presentation`); an
    /// organization deck's copy IS its landing (the landing
    /// mints fresh local stock presenting the same sequence,
    /// which is an independent local presentation by
    /// construction), flown as the same CanonLand production
    /// with the copy's name. The detail face's 复制为新演示
    /// seat calls this.
    pub(super) fn copy_presentation(&mut self, item: &Value) {
        let item_id = s(item, "id");
        let title = s(item, "title");
        let title = if title.is_empty() {
            "演示稿".to_string()
        } else {
            title
        };
        if self.showroom_is_local(&item_id) {
            let Some(local) = self.local.clone() else {
                self.msg = "复制失败：本地库未打开".into();
                return;
            };
            match local.copy_canonical_presentation(&item_id) {
                Ok(copy) => {
                    self.refresh_local();
                    self.msg = format!(
                        "已复制为新演示「{}」，在演示厅「我的」· 本地演示",
                        s(&copy, "title")
                    );
                }
                Err(e) => self.msg = format!("复制失败：{e}"),
            }
            return;
        }
        let copy_title = format!("{title} 副本");
        match self.submit_produce(
            RemoteKind::ProduceCanonLand,
            &format!("canon-land:{item_id}"),
            ProduceJob::CanonLand {
                item_id: item_id.clone(),
                title: copy_title.clone(),
            },
            ProduceCtx::CanonLand {
                title: copy_title,
                copy: true,
            },
        ) {
            Ok(()) => {}
            Err(f) => self.msg = format!("复制失败：{}", f.into_string()),
        }
    }

    /// The one front door for modifying a showroom deck
    /// (user ruling 2026-12-02): returns the id the pending
    /// modification must land on — the item itself when this
    /// library already holds it, otherwise its materialized
    /// local copy (built now on first use). An error is the
    /// honest, human reason the copy cannot be built (the
    /// content is not on this machine); callers surface it
    /// through their own failure wording and change nothing.
    pub(super) fn ensure_org_materialized(
        &mut self,
        item_id: &str,
    ) -> Result<String, String> {
        if item_id.is_empty() {
            return Err(tr("演示条目无效，无法建立本地副本").to_string());
        }
        if let Some(copy_id) = self.org_copy_of(item_id) {
            return Ok(copy_id);
        }
        if self.local.is_none() {
            return Err(
                tr("本地库未打开，无法为组织演示建立本地副本").to_string(),
            );
        }
        // A row this library holds (the one locality
        // criterion, store-backed) is a local deck: the
        // modification lands on it directly.
        if self.showroom_is_local(item_id) {
            return Ok(item_id.to_string());
        }
        self.org_materialize(item_id)
    }

    /// Build the local copy of a server deck: register its
    /// content into this library through the canonical
    /// import channel (the offline cache bundle's assembled
    /// deck bytes — the very bytes the user is looking at —
    /// with the block plan taken from the bundle's pinned
    /// index detail; the server's own export as the online
    /// fallback), then anchor the copy item on the import's
    /// auto-index (line SR3-a). Records the item and
    /// version maps before returning the copy's id.
    fn org_materialize(&mut self, item_id: &str) -> Result<String, String> {
        let Some(local) = self.local.clone() else {
            return Err(
                tr("本地库未打开，无法为组织演示建立本地副本").to_string(),
            );
        };
        // The item row as this client knows it (the live
        // lists carry the title / intro / source index).
        let item = self
            .showroom_live
            .iter()
            .chain(self.showroom_pending.iter())
            .find(|x| s(x, "id") == item_id)
            .cloned();
        let title = item
            .as_ref()
            .map(|it| s(it, "title"))
            .filter(|t| !t.is_empty())
            .or_else(|| {
                self.cache_entries
                    .iter()
                    .find(|e| s(e, "key") == format!("sr_{item_id}"))
                    .map(|e| s(e, "title"))
                    .filter(|t| !t.is_empty())
            })
            .unwrap_or_else(|| tr("演示稿").to_string());
        let intro = item
            .as_ref()
            .map(|it| s(it, "intro"))
            .unwrap_or_default();
        let (deck_bytes, detail) = match self.org_bundle_materials(item_id) {
            Some(m) => m,
            None => self.org_fetch_materials(item_id, item.as_ref())?,
        };
        // The block plan, from the detail's pinned rows in
        // order: each entry contributes its chosen pages
        // (excerpt positions applied) as one consecutive run
        // of the assembled deck — the same flattening
        // `showroom_pages` performs for the deck face.
        let rows = detail
            .get("resolved_entries")
            .and_then(|r| r.as_array())
            .cloned()
            .unwrap_or_default();
        let mut specs: Vec<Value> = Vec::new();
        let mut server_vids: Vec<String> = Vec::new();
        let mut offset = 0usize;
        for row in &rows {
            let version = &row["resolved"];
            let vid = s(version, "id");
            if vid.is_empty() {
                continue;
            }
            let count = match row["entry"]["excerpt_slots"].as_array() {
                Some(slots) => excerpt_positions_json(version, slots).len(),
                None => i(version, "page_count").max(0) as usize,
            };
            if count == 0 {
                continue;
            }
            let pages: Vec<usize> = (offset..offset + count).collect();
            offset += count;
            specs.push(json!({ "name": title, "pages": pages }));
            server_vids.push(vid);
        }
        if specs.is_empty() {
            return Err(tr("这份演示没有可复制的页面").to_string());
        }
        // Register the deck in this library. The canonical
        // import is the materialization channel (line SR3-a):
        // open parses the deck without writing, commit lands
        // the planned blocks — one created module with one
        // fresh draft per spec, in spec order, pages shared
        // by fingerprint — and builds the auto-index over
        // them, which becomes the copy's index.
        let opened = self.call_work(
            "POST",
            "/v1/module-imports/open",
            Some(json!({
                "filename": format!("{title}.pptx"),
                "data_base64": b64e(&deck_bytes),
            })),
        )?;
        let opened_total = opened
            .get("opened")
            .and_then(|o| o.get("pages"))
            .and_then(|p| p.as_array())
            .map(|p| p.len())
            .unwrap_or(0);
        if opened_total != offset {
            // The materials disagree with the pinned rows
            // (a bundle captured from another formal version):
            // copying from them would build the wrong deck.
            return Err(
                tr("这份演示的本地缓存与正式版不一致，联网打开一次后即可离线修改")
                    .to_string(),
            );
        }
        let outcome = self.call_work(
            "POST",
            "/v1/module-imports/commit",
            Some(json!({
                "filename": format!("{title}.pptx"),
                "data_base64": b64e(&deck_bytes),
                "opened": opened.get("opened").cloned().unwrap_or(Value::Null),
                "plan": mat_plan_json(&specs),
            })),
        )?;
        let units = mat_commit_units(&outcome);
        if units.len() != server_vids.len() {
            return Err(tr("本地副本建立失败：模块数量不一致").to_string());
        }
        let mut versions = serde_json::Map::new();
        for (unit, svid) in units.iter().zip(server_vids.iter()) {
            let lvid = s(unit, "version_id");
            let n = i(unit, "pages").max(0) as usize;
            if lvid.is_empty() || n == 0 {
                return Err(
                    tr("本地副本建立失败：模块版本缺失").to_string()
                );
            }
            versions.insert(svid.clone(), Value::String(lvid.clone()));
        }
        // The copy item is born canonical (line SR3-a): a
        // local showroom item anchored on the import's
        // auto-index with its pin board frozen — no legacy
        // index or showroom copy is built for it. (The local
        // wall's presentation of canon-anchored items is line
        // SR1-b's surface.)
        let index_id = s(&outcome, "index_id");
        if index_id.is_empty() {
            return Err(tr("本地副本建立失败：副本索引缺失").to_string());
        }
        let copy = local.save_canonical_showroom_copy(&title, &intro, &index_id)?;
        let copy_id = s(&copy, "id");
        if copy_id.is_empty() {
            return Err(tr("本地副本建立失败：副本条目缺失").to_string());
        }
        self.org_copies.insert(
            item_id.to_string(),
            json!({
                "copy_id": copy_id,
                "versions": Value::Object(versions),
            }),
        );
        save_client_settings(json!({ "org_copies": self.org_copies.clone() }));
        // The copy's faces （本地演示 rows, the new index)
        // are fed by refresh_local.
        self.refresh_local();
        Ok(copy_id)
    }

    /// The offline cache bundle's materials for a server
    /// deck: its assembled deck bytes and its pinned index
    /// detail — the same bundle the deck face opens offline.
    /// None when no complete bundle is on this machine.
    fn org_bundle_materials(&self, item_id: &str) -> Option<(Vec<u8>, Value)> {
        let key = format!("sr_{item_id}");
        let e = self.cache_entries.iter().find(|e| s(e, "key") == key)?;
        if s(e, "index_file").is_empty() {
            return None;
        }
        let ck = cache_key()?;
        let deck = std::fs::read(cache_dir().join(s(e, "file")))
            .ok()
            .and_then(|data| decrypt_bytes(&ck, &data))?;
        let detail = self.cached_index_detail(item_id)?;
        Some((deck, detail))
    }

    /// The online fallback for a deck with no local bundle:
    /// the item's own export bytes plus its source index
    /// detail, with the detail's rows restamped from the
    /// item's pinned resolution (the cache-bundle
    /// discipline — the rows are the item's, never the
    /// index head's drift). Only reachable while the server
    /// answers; offline it fails with the human reason. A
    /// transport failure anywhere in the fetch is answered
    /// with that same reason (fix B): the reachability
    /// pre-check above is a session-state verdict that can
    /// be stale-optimistic before the session's first failed
    /// call, so the fetch itself — not the pre-check — is
    /// the authority on whether the server answered. Only a
    /// business error (the server DID answer, with a verdict)
    /// keeps its own wording.
    /// P4 sync whitelist: this is the retained synchronous
    /// materialization seat (async P3) — the plan-None path
    /// and the semantic reference for the TM pipeline
    /// (exec_mat_pipeline mirrors these legs). Do not add
    /// callers; new materialization rides the TM drive.
    fn org_fetch_materials(
        &mut self,
        item_id: &str,
        item: Option<&Value>,
    ) -> Result<(Vec<u8>, Value), String> {
        if !self.org_online() {
            return Err(
                tr("这份演示的内容不在本机，联网打开一次后即可离线修改")
                    .to_string(),
            );
        }
        let item = item
            .cloned()
            .unwrap_or_else(|| json!({ "id": item_id }));
        let source = s(&item, "source_index_id");
        if source.is_empty() {
            return Err(tr("这份演示缺少来源索引，无法建立本地副本").to_string());
        }
        let data = self
            .call_k(
                "POST",
                &format!("/v1/showroom/{item_id}/export"),
                Some(json!({ "kind": "personal" })),
            )
            .map_err(org_fetch_fail)?;
        let bytes = b64d(&s(&data, "data_base64"))
            .map_err(|_| tr("演示导出数据损坏，无法建立本地副本").to_string())?;
        let mut detail = self
            .call_k("GET", &format!("/v1/indexes/{source}"), None)
            .map_err(org_fetch_fail)?;
        if let Some(rows) = item
            .get("resolved_entries")
            .and_then(|r| r.as_array())
            .filter(|r| !r.is_empty())
        {
            detail["resolved_entries"] = Value::Array(rows.clone());
        }
        Ok((bytes, detail))
    }
}

/// Map a materialization-fetch failure to the error the
/// modification entrances surface (fix B): a transport
/// failure means the server never answered, so the deck's
/// content is — for this machine, right now — not available,
/// and the honest reason is the offline one; the raw
/// transport text goes to the perf log only, never to the
/// screen. A business error is the server's own verdict and
/// keeps its wording verbatim.
fn org_fetch_fail(f: CallFail) -> String {
    match f {
        CallFail::Transport(raw) => {
            crate::perf_log(&format!(
                "org fetch transport failure, answered as content-not-on-machine: {raw}"
            ));
            tr("这份演示的内容不在本机，联网打开一次后即可离线修改").to_string()
        }
        CallFail::Http(s) => s,
    }
}

// ----------------------------------------------------------------
// Async P3: the materialization pipeline.
//
// The synchronous front door (`ensure_org_materialized` and the
// resolve family) stays as the semantic reference; the converted
// entrances drive the same flow in stages:
//
//   org_mat_gate      — the fast paths, answered at once
//                       (Ready: the copy already stands / the
//                       deck is local; Failed: the honest reason,
//                       synchronously — empty id, no library);
//   org_mat_submit    — Needed decks become ONE TM pipeline
//                       flight per item (attach-or-submit: every
//                       entrance waiting on the same deck rides
//                       the same flight as a continuation);
//   exec_mat_pipeline — the worker body: fetch legs (Rest) when
//                       no offline bundle exists, then the two
//                       Work legs (import open/group) against
//                       the local library, in the sync order;
//   on_mat_landed     — the finish (per-unit checks, the copy
//                       item build, the org_copies record —
//                       verbatim the sync tail) and then every
//                       continuation runs.
//
// Failure staging keeps the sync seats apart: a fetch-leg
// failure is reported as the CallFail it was, so the fill-in
// maps it through `org_fetch_fail` exactly like the sync seat
// (transport → the offline reason, business → verbatim); a
// work-leg failure carries its `call_work` error string
// (`CallFail::into_string` of the worker outcome — the
// established equivalence); a fixed verdict (bad plan, count
// mismatch, corrupt bytes) carries its verbatim reason.
// ----------------------------------------------------------------

/// One deck's block plan, computed from a pinned index detail
/// (the sync plan block of `org_materialize`, factored out so
/// the submit seat — bundle mode — and the worker — fetch
/// mode — compute it identically).
pub(super) struct MatPlan {
    pub(super) deck_bytes: Vec<u8>,
    pub(super) specs: Vec<Value>,
    pub(super) server_vids: Vec<String>,
    pub(super) total: usize,
}

/// The pipeline job the worker executes.
pub(super) struct MatJob {
    pub(super) item_id: String,
    pub(super) title: String,
    /// The item row snapshot (fetch mode restamps the detail's
    /// rows from its pinned resolution).
    pub(super) item: Value,
    pub(super) mode: MatJobMode,
}

pub(super) enum MatJobMode {
    /// No offline bundle: fetch the export + the source index
    /// detail on the worker, then plan.
    Fetch,
    /// The offline bundle's materials, planned at submit.
    Planned(MatPlan),
}

/// What one pipeline flight carries home: the deck identity
/// plus every entrance continuation waiting on it.
pub(super) struct MatCtx {
    pub(super) item_id: String,
    pub(super) title: String,
    pub(super) intro: String,
    pub(super) conts: Vec<MatCont>,
}

/// One entrance waiting on a materialization. Each variant's
/// completion re-runs its entrance's own tail verbatim (see
/// `run_mat_cont`).
pub(super) enum MatCont {
    /// cards.rs deck rename: on success the rename itself runs
    /// against the copy (its own standing channel).
    DeckRename {
        item_id: String,
        name: String,
        lang: Option<String>,
    },
    /// A resolve drive (localize / header save / notes
    /// version stage) that parked on this deck.
    Resolve(Box<ResolveJob>),
    /// A speaker-scripts save whose deck stage parked here.
    Notes(Box<NotesCont>),
}

/// A resolve drive in stages (async P3): the strict map, the
/// lenient accumulation, the unit resolution and the single
/// version copy share one driver (`drive_resolve`); whenever a
/// stage needs a deck materialized it parks as a `MatCont`
/// continuation and resumes on the landing.
pub(super) struct ResolveJob {
    pub(super) unit_id: String,
    pub(super) mode: ResolveMode,
    /// Candidates not yet driven (lenient / unit modes consume
    /// them one at a time; strict / version-copy drive the
    /// whole list at once).
    pub(super) pending: Vec<String>,
    /// Accumulated map (lenient / unit modes).
    pub(super) map: std::collections::HashMap<String, String>,
    pub(super) last_err: Option<String>,
    pub(super) then: ResolveThen,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ResolveMode {
    Strict,
    Lenient,
    Unit,
    VersionCopy,
}

/// What a finished resolve drive feeds. The completion runs
/// the waiting entrance's tail with the drive's verdict,
/// surfaced through that entrance's own failure wording.
pub(super) enum ResolveThen {
    /// Stand-in used only as a `mem::replace` placeholder
    /// while a job is parked inside a materialization
    /// submission (line R3): the real continuation moves
    /// into the parked job and is restored before any
    /// completion can run, so this variant never completes.
    Parked,
    /// The notes driver's version stage: Ok proceeds to the
    /// merged save's body; Err surfaces as the save's failure.
    Notes(Box<NotesCont>),
}

/// One speaker-scripts save in stages (async P3): the deck
/// stage (deck-hosted saves materialize the deck first), the
/// version stage (the version's own copy), then the merged
/// save's body — the exact order `save_light_note` /
/// `put_scripts_merged` ran synchronously.
pub(super) struct NotesCont {
    pub(super) vid: String,
    pub(super) base: Vec<String>,
    pub(super) edited: Vec<String>,
    /// The deck to materialize first (deck-hosted saves).
    pub(super) deck_item: Option<String>,
    pub(super) deck_done: bool,
    pub(super) version_done: bool,
    pub(super) surface: NotesSurface,
}

/// Where a finished scripts save applies its outcome. The
/// apply functions live beside their surfaces and replay the
/// sync Ok/Err arms verbatim against the re-found state.
pub(super) enum NotesSurface {
    /// content_light `save_light_note` (the Light overlay is
    /// re-found by version id; the save itself lands in the
    /// library even if the overlay closed meanwhile).
    Light,
    /// content_light `commit_top_unit_notes` (the stack's top
    /// Unit frame).
    UnitTop { unit_id: String },
    /// content_light `commit_unit_notes` (the Unit frame is
    /// re-found in the stack by unit id).
    UnitHand { unit_id: String },
    /// present/notes.rs deck-notes save (the presenter view
    /// slot, re-found by item id).
    Present {
        item_id: String,
        slot: usize,
        idx: usize,
        text: String,
    },
    /// showroom.rs `commit_normal_note` (the normal-view slot,
    /// re-found by item id).
    DeckNormal {
        item_id: String,
        slot: usize,
        idx: usize,
        text: String,
    },
}

/// The gate verdict for one deck (the sync front door's fast
/// paths, answered without any flight).
pub(super) enum MatGate {
    /// The copy already stands (or the deck is this library's
    /// own): carries the id the sync door returns.
    Ready(String),
    /// The honest reason, synchronously (empty id / no local
    /// library) — the entrance surfaces it unchanged.
    Failed(String),
    /// A pipeline flight is required for this deck.
    Needed(String),
}

/// The resolve drive's per-step verdict: finished with this
/// result, or parked on this deck's materialization.
pub(super) enum ResolveDrive {
    Done(Result<std::collections::HashMap<String, String>, String>),
    NeedsMat(String),
}

/// The single-version drive's verdict (org_ensure_version_copy
/// minus the build).
pub(super) enum CopyDrive {
    Done(Result<(), String>),
    NeedsMat(String),
}

impl App {
    /// Relay-model role split (user ruling 2026-12-04;
    /// retired by line VZ / VG item 13 on 2026-12-06 and
    /// restored by line ZG, user ruling 2026-12-07): an
    /// admin account manages org-layer content IN PLACE —
    /// the materialization machinery in this file exists
    /// only for the member cross-layer channel (收进我的库
    /// and the modify-a-copy rule). Every admin branch keys
    /// on this one predicate: the version-copy drive, the
    /// unit resolve fast path and the notes drive's deck
    /// gate in this file, and the deck rename in cards.rs.
    /// The predicate keys the CLIENT branch only; scope is
    /// the server's word — the rename route admits a super
    /// anywhere and a dept_admin only over rows whose
    /// submitter sits inside their department subtree
    /// (core's `can_manage_showroom_in_place`), and the
    /// version/unit write routes answer to the group
    /// capability gate (a super holds every capability; a
    /// dept_admin the ones their department is granted).
    /// An out-of-scope in-place write is refused by the
    /// server and surfaces as the save's own failure.
    /// Member paths keep their exact standing behavior.
    pub(super) fn org_admin_in_place(&self) -> bool {
        self.user.is_some()
            && matches!(self.role().as_str(), "super" | "dept_admin")
    }

    /// The sync front door's fast paths as a gate (see the
    /// section head). Mirrors `ensure_org_materialized`
    /// statement for statement up to the build itself.
    pub(super) fn org_mat_gate(&self, item_id: &str) -> MatGate {
        if item_id.is_empty() {
            return MatGate::Failed(
                tr("演示条目无效，无法建立本地副本").to_string(),
            );
        }
        if let Some(copy_id) = self.org_copy_of(item_id) {
            return MatGate::Ready(copy_id);
        }
        if self.local.is_none() {
            return MatGate::Failed(
                tr("本地库未打开，无法为组织演示建立本地副本").to_string(),
            );
        }
        if self.showroom_is_local(item_id) {
            return MatGate::Ready(item_id.to_string());
        }
        MatGate::Needed(item_id.to_string())
    }

    /// The block plan from a pinned index detail (the sync
    /// plan block of `org_materialize`, verbatim): each row
    /// contributes its chosen pages as one consecutive run.
    pub(super) fn org_mat_plan(
        &self,
        deck_bytes: Vec<u8>,
        detail: &Value,
        title: &str,
    ) -> Result<MatPlan, String> {
        let rows = detail
            .get("resolved_entries")
            .and_then(|r| r.as_array())
            .cloned()
            .unwrap_or_default();
        let mut specs: Vec<Value> = Vec::new();
        let mut server_vids: Vec<String> = Vec::new();
        let mut offset = 0usize;
        for row in &rows {
            let version = &row["resolved"];
            let vid = s(version, "id");
            if vid.is_empty() {
                continue;
            }
            let count = match row["entry"]["excerpt_slots"].as_array() {
                Some(slots) => excerpt_positions_json(version, slots).len(),
                None => i(version, "page_count").max(0) as usize,
            };
            if count == 0 {
                continue;
            }
            let pages: Vec<usize> = (offset..offset + count).collect();
            offset += count;
            specs.push(json!({ "name": title, "pages": pages }));
            server_vids.push(vid);
        }
        if specs.is_empty() {
            return Err(tr("这份演示没有可复制的页面").to_string());
        }
        Ok(MatPlan {
            deck_bytes,
            specs,
            server_vids,
            total: offset,
        })
    }

    /// Submit (or attach to) the materialization pipeline for
    /// one deck. Synchronous failures keep the sync seats: a
    /// bundle whose plan does not compute, and the offline
    /// verdict for a deck with no bundle (the sync
    /// `org_fetch_materials` pre-check), both answer at once
    /// with the verbatim reason. On failure the continuation
    /// is handed back — a driver that parked mid-drive needs
    /// its payload to finish with the error.
    pub(super) fn org_mat_submit(
        &mut self,
        item_id: &str,
        cont: MatCont,
    ) -> Result<(), (MatCont, String)> {
        if let Some(tok) = self.mat_in_flight.get(item_id).copied() {
            if let Some(ctx) = self.mat_ctx.get_mut(&tok) {
                ctx.conts.push(cont);
                return Ok(());
            }
        }
        // The item snapshot (the sync org_materialize head,
        // verbatim): title from the live lists, then the cache
        // entry, then the generic name; the intro rides along
        // for the finish's copy build.
        let item = self
            .showroom_live
            .iter()
            .chain(self.showroom_pending.iter())
            .find(|x| s(x, "id") == item_id)
            .cloned();
        let title = item
            .as_ref()
            .map(|it| s(it, "title"))
            .filter(|t| !t.is_empty())
            .or_else(|| {
                self.cache_entries
                    .iter()
                    .find(|e| s(e, "key") == format!("sr_{item_id}"))
                    .map(|e| s(e, "title"))
                    .filter(|t| !t.is_empty())
            })
            .unwrap_or_else(|| tr("演示稿").to_string());
        let intro = item
            .as_ref()
            .map(|it| s(it, "intro"))
            .unwrap_or_default();
        let mode = match self.org_bundle_materials(item_id) {
            Some((bytes, detail)) => {
                match self.org_mat_plan(bytes, &detail, &title) {
                    Ok(plan) => MatJobMode::Planned(plan),
                    Err(e) => return Err((cont, e)),
                }
            }
            None => {
                // The sync fetch's pre-check, at the same flow
                // point: offline, a bundle-less deck fails at
                // once with the human reason.
                if !self.org_online() {
                    return Err((
                        cont,
                        tr("这份演示的内容不在本机，联网打开一次后即可离线修改")
                            .to_string(),
                    ));
                }
                let item_row =
                    item.clone().unwrap_or_else(|| json!({ "id": item_id }));
                if s(&item_row, "source_index_id").is_empty() {
                    return Err((
                        cont,
                        tr("这份演示缺少来源索引，无法建立本地副本").to_string(),
                    ));
                }
                MatJobMode::Fetch
            }
        };
        let job = MatJob {
            item_id: item_id.to_string(),
            title: title.clone(),
            item: item.unwrap_or_else(|| json!({ "id": item_id })),
            mode,
        };
        match self.remote_submit_chain(
            RemoteKind::MatPipeline,
            &format!("mat:{item_id}"),
            CallReq::MatPipeline(Box::new(job)),
        ) {
            SubmitResult::Flight(tok) => {
                self.mat_ctx.insert(
                    tok,
                    MatCtx {
                        item_id: item_id.to_string(),
                        title,
                        intro,
                        conts: vec![cont],
                    },
                );
                self.mat_in_flight.insert(item_id.to_string(), tok);
                Ok(())
            }
            SubmitResult::Refused(f) | SubmitResult::Gated(f) => {
                Err((cont, f.into_string()))
            }
        }
    }

    /// The pipeline landing (TM fill-in): decode the staged
    /// failure back into the sync seat's error, run the sync
    /// finish (unit checks → the copy build → the record),
    /// then run every continuation with the verdict.
    pub(super) fn on_mat_landed(
        &mut self,
        outcome: Result<Value, CallFail>,
        ctx: Option<MatCtx>,
    ) {
        let Some(ctx) = ctx else { return };
        self.mat_in_flight.remove(&ctx.item_id);
        let result: Result<String, String> = match outcome {
            Err(f) => Err(mat_failure_text(f)),
            Ok(report) => self.org_mat_finish(&ctx, &report),
        };
        for cont in ctx.conts {
            self.run_mat_cont(cont, result.clone());
        }
    }

    /// The sync finish of `org_materialize` (its tail,
    /// verbatim): validate the registered units against the
    /// plan, anchor the copy item on the import's auto-index,
    /// record the maps, refresh the local faces. Ok carries
    /// the copy id the sync door returns.
    fn org_mat_finish(
        &mut self,
        ctx: &MatCtx,
        report: &Value,
    ) -> Result<String, String> {
        let Some(local) = self.local.clone() else {
            return Err(
                tr("本地库未打开，无法为组织演示建立本地副本").to_string(),
            );
        };
        let units = report
            .get("units")
            .and_then(|u| u.as_array())
            .cloned()
            .unwrap_or_default();
        let server_vids: Vec<String> = report
            .get("server_vids")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|x| x.as_str().unwrap_or("").to_string())
                    .collect()
            })
            .unwrap_or_default();
        if units.len() != server_vids.len() {
            return Err(tr("本地副本建立失败：模块数量不一致").to_string());
        }
        let mut versions = serde_json::Map::new();
        for (unit, svid) in units.iter().zip(server_vids.iter()) {
            let lvid = s(unit, "version_id");
            let n = i(unit, "pages").max(0) as usize;
            if lvid.is_empty() || n == 0 {
                return Err(tr("本地副本建立失败：模块版本缺失").to_string());
            }
            versions.insert(svid.clone(), Value::String(lvid.clone()));
        }
        // The copy item is born canonical (line SR3-a): a
        // local showroom item anchored on the import's
        // auto-index with its pin board frozen — no legacy
        // index or showroom copy is built for it.
        let index_id = s(report, "index_id");
        if index_id.is_empty() {
            return Err(tr("本地副本建立失败：副本索引缺失").to_string());
        }
        let copy =
            local.save_canonical_showroom_copy(&ctx.title, &ctx.intro, &index_id)?;
        let copy_id = s(&copy, "id");
        if copy_id.is_empty() {
            return Err(tr("本地副本建立失败：副本条目缺失").to_string());
        }
        self.org_copies.insert(
            ctx.item_id.clone(),
            json!({
                "copy_id": copy_id,
                "versions": Value::Object(versions),
            }),
        );
        save_client_settings(json!({ "org_copies": self.org_copies.clone() }));
        self.refresh_local();
        Ok(copy_id)
    }

    /// Run one materialization continuation with the flight's
    /// verdict (Ok = the copy id the sync door returns).
    fn run_mat_cont(&mut self, cont: MatCont, result: Result<String, String>) {
        match cont {
            MatCont::DeckRename { item_id, name, lang } => {
                self.finish_deck_rename(&item_id, &name, lang, result);
            }
            MatCont::Resolve(job) => {
                self.drive_resolve(*job, Some(result.map(|_| ())));
            }
            MatCont::Notes(cont) => {
                let cont = *cont;
                match result {
                    Err(e) => self.notes_apply(cont, Err(e)),
                    Ok(_) => match self.drive_notes(cont, Some(Ok(()))) {
                        NotesDrive::Settled(cont, r) => {
                            self.notes_apply(cont, r)
                        }
                        NotesDrive::Parked => {}
                    },
                }
            }
        }
    }

    /// The strict resolve drive: `org_resolve_version_map`
    /// with the build replaced by a park verdict. The sync
    /// function above stays for the seats that still run it
    /// (its own build path is unreachable from the converted
    /// entrances — they all drive through here).
    pub(super) fn org_resolve_drive(
        &mut self,
        unit_id: &str,
        version_ids: &[String],
    ) -> ResolveDrive {
        let mut map: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        let Some(local) = self.local.clone() else {
            for vid in version_ids {
                map.insert(vid.clone(), vid.clone());
            }
            return ResolveDrive::Done(Ok(map));
        };
        let mut missing: Vec<String> = Vec::new();
        for vid in version_ids {
            if local.has_local_version(vid) {
                map.insert(vid.clone(), vid.clone());
            } else if let Some(lvid) = self.org_local_version(vid) {
                map.insert(vid.clone(), lvid);
            } else {
                missing.push(vid.clone());
            }
        }
        if missing.is_empty() {
            return ResolveDrive::Done(Ok(map));
        }
        let refs: Vec<&str> = version_ids.iter().map(String::as_str).collect();
        match self.org_item_holding(unit_id, &refs) {
            Some(item_id) => match self.org_mat_gate(&item_id) {
                MatGate::Ready(_) => {
                    for vid in &missing {
                        match self.org_local_version(vid) {
                            Some(lvid) => {
                                map.insert(vid.clone(), lvid);
                            }
                            None => {
                                return ResolveDrive::Done(Err(tr("这份内容来自服务器，它的演示副本里没有这个版本，无法在本机修改").to_string()));
                            }
                        }
                    }
                    ResolveDrive::Done(Ok(map))
                }
                MatGate::Failed(e) => ResolveDrive::Done(Err(e)),
                MatGate::Needed(item) => ResolveDrive::NeedsMat(item),
            },
            None => ResolveDrive::Done(Err(
                tr("这份内容来自服务器，本机还没有它的副本，也找不到它所属的演示，无法建立本地副本")
                    .to_string(),
            )),
        }
    }

    /// The single-version drive: `org_ensure_version_copy`
    /// with the build replaced by a park verdict.
    pub(super) fn org_version_copy_drive(&mut self, version_id: &str) -> CopyDrive {
        if self.org_local_version(version_id).is_some() {
            return CopyDrive::Done(Ok(()));
        }
        // Admin in place (relay model): no copy is minted —
        // the caller proceeds against the server version
        // itself (its writes ride the REST fallthrough).
        if self.org_admin_in_place() {
            return CopyDrive::Done(Ok(()));
        }
        match self.org_item_holding("", &[version_id]) {
            Some(item_id) => match self.org_mat_gate(&item_id) {
                MatGate::Ready(_) => {
                    if self.org_local_version(version_id).is_some() {
                        CopyDrive::Done(Ok(()))
                    } else {
                        CopyDrive::Done(Err(tr("这份内容来自服务器，它的演示副本里没有这个版本，无法在本机修改").to_string()))
                    }
                }
                MatGate::Failed(e) => CopyDrive::Done(Err(e)),
                MatGate::Needed(item) => CopyDrive::NeedsMat(item),
            },
            None => CopyDrive::Done(Err(
                tr("这份内容来自服务器，本机还没有它的副本，也找不到它所属的演示，无法建立本地副本")
                    .to_string(),
            )),
        }
    }

    /// Drive a resolve job one stage further. `landed` is the
    /// materialization verdict when resuming from a park
    /// (None for a fresh drive). Strict and version-copy
    /// drives settle whole; lenient and unit drives consume
    /// one candidate per stage, exactly like the sync loops.
    pub(super) fn drive_resolve(
        &mut self,
        mut job: ResolveJob,
        landed: Option<Result<(), String>>,
    ) {
        if let Some(Err(e)) = &landed {
            match job.mode {
                // A lenient candidate whose deck failed to
                // materialize fails like the sync candidate
                // (its ensure error becomes the candidate's
                // error): drop the parked candidate — it is
                // still first in `pending` — and drive on.
                ResolveMode::Lenient | ResolveMode::Unit => {
                    job.last_err = Some(e.clone());
                    if !job.pending.is_empty() {
                        job.pending.remove(0);
                    }
                }
                _ => {
                    let then = job.then;
                    self.resolve_complete(then, Err(e.clone()));
                    return;
                }
            }
        }
        // The unit mode's fast paths (the sync
        // org_resolve_unit head): no library, or the library
        // already holds the unit — the unit itself.
        if job.mode == ResolveMode::Unit {
            let fast = match self.local.as_ref() {
                None => true,
                // Admin in place (relay model): the unit
                // header edit lands on the server unit
                // itself — the completion's PATCH falls
                // through to REST.
                Some(local) => {
                    local.has_local_unit(&job.unit_id)
                        || self.org_admin_in_place()
                }
            };
            if fast {
                let uid = job.unit_id.clone();
                let then = job.then;
                self.resolve_complete(then, Ok(ResolveOut::Unit(uid)));
                return;
            }
        }
        match job.mode {
            ResolveMode::Strict => match self.org_resolve_drive(&job.unit_id, &job.pending) {
                ResolveDrive::Done(r) => {
                    let then = job.then;
                    self.resolve_complete(then, r.map(ResolveOut::Map));
                }
                ResolveDrive::NeedsMat(item) => {
                    let then =
                        std::mem::replace(&mut job.then, ResolveThen::Parked);
                    let parked = ResolveJob { then, ..job };
                    match self.org_mat_submit(
                        &item,
                        MatCont::Resolve(Box::new(parked)),
                    ) {
                        Ok(()) => {}
                        Err((cont, e)) => {
                            if let MatCont::Resolve(j) = cont {
                                self.resolve_complete(j.then, Err(e));
                            }
                        }
                    }
                }
            },
            ResolveMode::VersionCopy => {
                let vid = job.pending.first().cloned().unwrap_or_default();
                match self.org_version_copy_drive(&vid) {
                    CopyDrive::Done(r) => {
                        let then = job.then;
                        self.resolve_complete(then, r.map(|_| ResolveOut::Copy));
                    }
                    CopyDrive::NeedsMat(item) => {
                        let then = std::mem::replace(
                            &mut job.then,
                            ResolveThen::Parked,
                        );
                        let parked = ResolveJob { then, ..job };
                        match self.org_mat_submit(
                            &item,
                            MatCont::Resolve(Box::new(parked)),
                        ) {
                            Ok(()) => {}
                            Err((cont, e)) => {
                                if let MatCont::Resolve(j) = cont {
                                    self.resolve_complete(j.then, Err(e));
                                }
                            }
                        }
                    }
                }
            }
            ResolveMode::Lenient | ResolveMode::Unit => {
                // One candidate per stage, the sync lenient
                // loop's shape; a park keeps the remaining
                // candidates (current first) for the resume.
                while let Some(cand) = job.pending.first().cloned() {
                    match self.org_resolve_drive(
                        &job.unit_id,
                        std::slice::from_ref(&cand),
                    ) {
                        ResolveDrive::Done(Ok(m)) => {
                            job.map.extend(m);
                            job.pending.remove(0);
                        }
                        ResolveDrive::Done(Err(e)) => {
                            job.last_err = Some(e);
                            job.pending.remove(0);
                        }
                        ResolveDrive::NeedsMat(item) => {
                            let then = std::mem::replace(
                                &mut job.then,
                                ResolveThen::Parked,
                            );
                            let parked = ResolveJob {
                                unit_id: job.unit_id.clone(),
                                mode: job.mode,
                                pending: job.pending.clone(),
                                map: std::mem::take(&mut job.map),
                                last_err: job.last_err.clone(),
                                then,
                            };
                            match self.org_mat_submit(
                                &item,
                                MatCont::Resolve(Box::new(parked)),
                            ) {
                                Ok(()) => return,
                                Err((cont, e)) => {
                                    // The candidate fails with
                                    // the submission's reason
                                    // and the drive moves on
                                    // (the sync candidate's
                                    // posture); the parked
                                    // job hands `then` back.
                                    if let MatCont::Resolve(j) = cont {
                                        job.then = j.then;
                                    }
                                    job.last_err = Some(e);
                                    job.pending.remove(0);
                                }
                            }
                        }
                    }
                }
                let then = job.then;
                match job.mode {
                    ResolveMode::Lenient => {
                        if job.map.is_empty() {
                            if let Some(e) = job.last_err {
                                self.resolve_complete(then, Err(e));
                                return;
                            }
                        }
                        self.resolve_complete(then, Ok(ResolveOut::Map(job.map)));
                    }
                    _ => {
                        // Unit: the sync org_resolve_unit tail
                        // — the copy's unit through any
                        // resolved version.
                        let resolved = job
                            .map
                            .values()
                            .next()
                            .and_then(|vid| {
                                self.local
                                    .as_ref()
                                    .and_then(|l| l.local_unit_of_version(vid))
                            })
                            .ok_or_else(|| {
                                tr("这份内容来自服务器，本机还没有它的副本，也找不到它所属的演示，无法建立本地副本")
                                    .to_string()
                            });
                        self.resolve_complete(
                            then,
                            resolved.map(ResolveOut::Unit),
                        );
                    }
                }
            }
        }
    }
    /// A resolve drive's completion: run the waiting
    /// entrance's tail with the verdict. Each arm surfaces
    /// failure through its own entrance's wording, verbatim.
    fn resolve_complete(
        &mut self,
        then: ResolveThen,
        out: Result<ResolveOut, String>,
    ) {
        match then {
            ResolveThen::Parked => {}
            ResolveThen::Notes(cont) => match out {
                Ok(_) => {
                    let mut cont = *cont;
                    cont.version_done = true;
                    match self.drive_notes(cont, None) {
                        NotesDrive::Settled(cont, r) => {
                            self.notes_apply(cont, r)
                        }
                        NotesDrive::Parked => {}
                    }
                }
                Err(e) => self.notes_apply(*cont, Err(e)),
            },
        }
    }

    /// Drive a scripts save one stage further (see the
    /// NotesCont doc for the stage order). Settles inline
    /// whenever no stage needs a build — the in-hand call
    /// sites apply the result against their borrowed state
    /// verbatim — and parks as a materialization continuation
    /// otherwise (the landing re-drives, and `notes_apply`
    /// re-finds the surface state).
    pub(super) fn drive_notes(
        &mut self,
        mut cont: NotesCont,
        landed: Option<Result<(), String>>,
    ) -> NotesDrive {
        if let Some(Err(e)) = landed {
            return NotesDrive::Settled(cont, Err(e));
        }
        // Stage 1: the deck (deck-hosted saves only).
        if !cont.deck_done {
            if let Some(item) = cont.deck_item.clone() {
                match self.org_mat_gate(&item) {
                    MatGate::Ready(_) => cont.deck_done = true,
                    MatGate::Failed(e) => {
                        return NotesDrive::Settled(cont, Err(e))
                    }
                    MatGate::Needed(it) => {
                        // Admin in place (relay model): the
                        // deck gate is not a copy errand — the
                        // save proceeds against the server
                        // deck's versions (stage 2's drive
                        // answers the same way, and stage 3's
                        // wire id stays the server version).
                        // Setting deck_done lets the stage-1
                        // block close and stage 2 run.
                        if self.org_admin_in_place() {
                            cont.deck_done = true;
                        } else {
                            match self.org_mat_submit(
                                &it,
                                MatCont::Notes(Box::new(cont)),
                            ) {
                                Ok(()) => return NotesDrive::Parked,
                                Err((back, e)) => {
                                    if let MatCont::Notes(c) = back {
                                        return NotesDrive::Settled(
                                            *c,
                                            Err(e),
                                        );
                                    }
                                    return NotesDrive::Parked;
                                }
                            }
                        }
                    }
                }
            } else {
                cont.deck_done = true;
            }
        }
        // Stage 2: the version's own copy (the
        // put_scripts_merged gate, verbatim condition).
        if !cont.version_done {
            let needs = match self.local.as_ref() {
                Some(local) => {
                    self.org_local_version(&cont.vid).is_none()
                        && !local.has_local_version(&cont.vid)
                }
                None => false,
            };
            if needs {
                match self.org_version_copy_drive(&cont.vid) {
                    CopyDrive::Done(Ok(())) => cont.version_done = true,
                    CopyDrive::Done(Err(e)) => {
                        return NotesDrive::Settled(cont, Err(e))
                    }
                    CopyDrive::NeedsMat(item) => {
                        let job = ResolveJob {
                            unit_id: String::new(),
                            mode: ResolveMode::VersionCopy,
                            pending: vec![cont.vid.clone()],
                            map: std::collections::HashMap::new(),
                            last_err: None,
                            then: ResolveThen::Notes(Box::new(cont)),
                        };
                        match self.org_mat_submit(
                            &item,
                            MatCont::Resolve(Box::new(job)),
                        ) {
                            Ok(()) => return NotesDrive::Parked,
                            Err((back, e)) => {
                                if let MatCont::Resolve(j) = back {
                                    if let ResolveThen::Notes(c) = j.then {
                                        return NotesDrive::Settled(
                                            *c,
                                            Err(e),
                                        );
                                    }
                                }
                                return NotesDrive::Parked;
                            }
                        }
                    }
                }
            } else {
                cont.version_done = true;
            }
        }
        // Stage 3: the merged save's body (its standing
        // channel — after the copy stands its legs are the
        // local library's own).
        let r = self.put_scripts_merged(&cont.vid, &cont.base, &cont.edited);
        NotesDrive::Settled(cont, r)
    }

    /// The inline seat of `drive_notes` for the in-hand call
    /// sites: Some(result) when the save settled without a
    /// build, None when it parked (the landing applies it).
    pub(super) fn drive_notes_inline(
        &mut self,
        cont: NotesCont,
    ) -> Option<Result<Vec<String>, String>> {
        match self.drive_notes(cont, None) {
            NotesDrive::Settled(_, r) => Some(r),
            NotesDrive::Parked => None,
        }
    }
    /// Apply a parked scripts save's outcome to its surface
    /// (the landing path of `drive_notes`): each surface's
    /// apply function replays its sync arms verbatim.
    pub(super) fn notes_apply(
        &mut self,
        cont: NotesCont,
        result: Result<Vec<String>, String>,
    ) {
        match cont.surface {
            NotesSurface::Light => self.apply_light_note_save(&cont.vid, result),
            NotesSurface::UnitTop { unit_id } => {
                self.apply_unit_notes_save(&unit_id, &cont.vid, result, false)
            }
            NotesSurface::UnitHand { unit_id } => {
                self.apply_unit_notes_save(&unit_id, &cont.vid, result, true)
            }
            NotesSurface::Present {
                item_id,
                slot,
                idx,
                text,
            } => self.apply_present_note_save(
                &item_id, &cont.vid, slot, idx, &text, &cont.edited, result,
            ),
            NotesSurface::DeckNormal {
                item_id,
                slot,
                idx,
                text,
            } => self.apply_deck_note_save(
                &item_id, &cont.vid, slot, idx, &text, &cont.edited, result,
            ),
        }
    }
}

/// A resolve drive's successful payload, by mode.
pub(super) enum ResolveOut {
    Map(std::collections::HashMap<String, String>),
    Unit(String),
    Copy,
}

/// Decode a pipeline failure back into the sync seat's error
/// text (see the section head for the staging contract).
fn mat_failure_text(f: CallFail) -> String {
    match f {
        CallFail::Http(s) => {
            let Ok(env) = serde_json::from_str::<Value>(&s) else {
                return s;
            };
            match env.get("stage").and_then(|v| v.as_str()) {
                Some("fetch") => {
                    let kind = env
                        .get("kind")
                        .and_then(|v| v.as_str())
                        .unwrap_or("http");
                    let text = env
                        .get("text")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let fail = if kind == "transport" {
                        CallFail::Transport(text)
                    } else {
                        CallFail::Http(text)
                    };
                    org_fetch_fail(fail)
                }
                _ => env
                    .get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            }
        }
        other => other.into_string(),
    }
}

/// Render one staged pipeline failure as the worker's report
/// error (an envelope inside CallFail::Http — see
/// `mat_failure_text` for the decoding side).
/// The materialization plan in the canonical import's plan
/// shape (line SR3-a): the specs the plan block computes
/// ({name, pages}) with the plan's two legacy fields spelled
/// out as nulls — `form` is ignored by the canonical commit,
/// and a null `lang` keeps each page's opened landing
/// language.
fn mat_plan_json(specs: &[Value]) -> Value {
    Value::Array(
        specs
            .iter()
            .map(|sp| {
                json!({
                    "name": sp.get("name").cloned().unwrap_or(Value::Null),
                    "pages": sp.get("pages").cloned().unwrap_or_else(|| json!([])),
                    "form": Value::Null,
                    "lang": Value::Null,
                })
            })
            .collect(),
    )
}

/// The canonical commit's per-block outcome in the shape the
/// materialization finishes consume ({version_id, pages} per
/// block, in block order): the block's fresh draft id and its
/// landed page count.
fn mat_commit_units(outcome: &Value) -> Vec<Value> {
    outcome
        .get("modules")
        .and_then(|m| m.as_array())
        .map(|mods| {
            mods.iter()
                .map(|m| {
                    json!({
                        "version_id": s(&m["version"], "id"),
                        "pages": i(m, "page_count"),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn mat_stage_err(stage: &str, kind: &str, text: String) -> CallFail {
    CallFail::Http(
        json!({ "stage": stage, "kind": kind, "text": text }).to_string(),
    )
}

/// The materialization pipeline's worker body (TM): the sync
/// `org_materialize` flow executed off the UI thread — fetch
/// legs (Rest, fetch mode only), the plan, then the two Work
/// legs against the local library, in the sync order, with
/// every failure staged (see the section head).
pub(super) async fn exec_mat_pipeline(
    client: RemoteClient,
    snap: RouteSnap,
    job: MatJob,
) -> (bool, Result<Value, CallFail>) {
    let mut knocked = false;
    let plan = match job.mode {
        MatJobMode::Planned(plan) => plan,
        MatJobMode::Fetch => {
            let item_id = job.item_id.clone();
            let source = s(&job.item, "source_index_id");
            // The sync fetch's legs, in its order (the online
            // pre-check and the source check ran at submit).
            let (k, data) = match client
                .call(
                    &snap.server,
                    snap.token.as_deref(),
                    "POST",
                    &format!("/v1/showroom/{item_id}/export"),
                    Some(json!({ "kind": "personal" })),
                )
                .await
            {
                Ok(v) => (true, v),
                Err(f) => {
                    let (kind, text) = match &f {
                        CallFail::Http(t) => ("http", t.clone()),
                        CallFail::Transport(t) => ("transport", t.clone()),
                    };
                    return (true, Err(mat_stage_err("fetch", kind, text)));
                }
            };
            knocked |= k;
            let bytes = match b64d(&s(&data, "data_base64")) {
                Ok(b) => b,
                Err(_) => {
                    return (
                        knocked,
                        Err(mat_stage_err(
                            "fixed",
                            "fixed",
                            tr("演示导出数据损坏，无法建立本地副本").to_string(),
                        )),
                    );
                }
            };
            let (k, mut detail) = match client
                .call(
                    &snap.server,
                    snap.token.as_deref(),
                    "GET",
                    &format!("/v1/indexes/{source}"),
                    None,
                )
                .await
            {
                Ok(v) => (true, v),
                Err(f) => {
                    let (kind, text) = match &f {
                        CallFail::Http(t) => ("http", t.clone()),
                        CallFail::Transport(t) => ("transport", t.clone()),
                    };
                    return (true, Err(mat_stage_err("fetch", kind, text)));
                }
            };
            knocked |= k;
            if let Some(rows) = job
                .item
                .get("resolved_entries")
                .and_then(|r| r.as_array())
                .filter(|r| !r.is_empty())
            {
                detail["resolved_entries"] = Value::Array(rows.clone());
            }
            // The plan, computed exactly as the submit seat
            // computes it for a bundle (the shared plan block
            // inlined here — the worker has no App).
            let rows = detail
                .get("resolved_entries")
                .and_then(|r| r.as_array())
                .cloned()
                .unwrap_or_default();
            let mut specs: Vec<Value> = Vec::new();
            let mut server_vids: Vec<String> = Vec::new();
            let mut offset = 0usize;
            for row in &rows {
                let version = &row["resolved"];
                let vid = s(version, "id");
                if vid.is_empty() {
                    continue;
                }
                let count = match row["entry"]["excerpt_slots"].as_array() {
                    Some(slots) => {
                        excerpt_positions_json(version, slots).len()
                    }
                    None => i(version, "page_count").max(0) as usize,
                };
                if count == 0 {
                    continue;
                }
                let pages: Vec<usize> = (offset..offset + count).collect();
                offset += count;
                specs.push(json!({ "name": job.title, "pages": pages }));
                server_vids.push(vid);
            }
            if specs.is_empty() {
                return (
                    knocked,
                    Err(mat_stage_err(
                        "fixed",
                        "fixed",
                        tr("这份演示没有可复制的页面").to_string(),
                    )),
                );
            }
            MatPlan {
                deck_bytes: bytes,
                specs,
                server_vids,
                total: offset,
            }
        }
    };
    // The two Work legs (the sync seats, verbatim bodies):
    // the canonical import's open + planned commit (line
    // SR3-a) — open parses without writing, commit lands one
    // module + fresh draft per plan block with fingerprint
    // page sharing and builds the auto-index the copy anchors
    // on.
    let open_body = json!({
        "filename": format!("{}.pptx", job.title),
        "data_base64": b64e(&plan.deck_bytes),
    });
    let (k, opened) = exec_work_once(
        &client,
        &snap,
        "POST",
        "/v1/module-imports/open",
        Some(&open_body),
    )
    .await;
    knocked |= k;
    let opened = match opened {
        Ok(v) => v,
        Err(f) => {
            return (
                knocked,
                Err(mat_stage_err("work", "work", f.into_string())),
            );
        }
    };
    let opened_total = opened
        .get("opened")
        .and_then(|o| o.get("pages"))
        .and_then(|p| p.as_array())
        .map(|p| p.len())
        .unwrap_or(0);
    if opened_total != plan.total {
        return (
            knocked,
            Err(mat_stage_err(
                "fixed",
                "fixed",
                tr("这份演示的本地缓存与正式版不一致，联网打开一次后即可离线修改")
                    .to_string(),
            )),
        );
    }
    let group_body = json!({
        "filename": format!("{}.pptx", job.title),
        "data_base64": b64e(&plan.deck_bytes),
        "opened": opened.get("opened").cloned().unwrap_or(Value::Null),
        "plan": mat_plan_json(&plan.specs),
    });
    let (k, outcome) = exec_work_once(
        &client,
        &snap,
        "POST",
        "/v1/module-imports/commit",
        Some(&group_body),
    )
    .await;
    knocked |= k;
    let outcome = match outcome {
        Ok(v) => v,
        Err(f) => {
            return (
                knocked,
                Err(mat_stage_err("work", "work", f.into_string())),
            );
        }
    };
    let units = mat_commit_units(&outcome);
    if units.len() != plan.server_vids.len() {
        return (
            knocked,
            Err(mat_stage_err(
                "fixed",
                "fixed",
                tr("本地副本建立失败：模块数量不一致").to_string(),
            )),
        );
    }
    let index_id = s(&outcome, "index_id");
    (
        knocked,
        Ok(json!({
            "units": units,
            "server_vids": plan.server_vids,
            "index_id": index_id,
        })),
    )
}

/// A scripts save's drive verdict: settled with the (possibly
/// stage-advanced) continuation and the save's result, or
/// parked on a materialization flight.
pub(super) enum NotesDrive {
    Settled(NotesCont, Result<Vec<String>, String>),
    Parked,
}
