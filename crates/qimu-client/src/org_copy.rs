//! 服务器（组织）演示稿的本地副本域：物化前置、删除遮蔽、版本映射
//! （impl App 自 org_copy.rs）。
//!
//! The local-first copy rule (user ruling 2026-12-02): Qimu is
//! a local application whose functions do not depend on a
//! server. Content that came from the local library is edited
//! in place; content that came from a server is NEVER written
//! back to the server original — the first modification
//! materializes a local copy (the deck's content registered
//! into this library through the import channel, then a local
//! showroom item built over the registered versions, living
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
    /// content into this library through the import channel
    /// (the offline cache bundle's assembled deck bytes —
    /// the very bytes the user is looking at — with the
    /// block plan taken from the bundle's pinned index
    /// detail; the server's own export as the online
    /// fallback), then build the copy item over the
    /// registered versions through the reorder-copy
    /// generator at identity order. Records the item and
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
        // Register the deck in this library. The staged
        // import is the materialization channel: open lands
        // the pages as entities, group folds them into the
        // planned blocks — one created unit per spec, in
        // spec order.
        let opened = self.call_work(
            "POST",
            "/v1/import/open",
            Some(json!({
                "filename": format!("{title}.pptx"),
                "data_base64": b64e(&deck_bytes),
                "blocks": specs.clone(),
            })),
        )?;
        let opened_total = opened
            .get("slide_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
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
            "/v1/import/group",
            Some(json!({ "opened": opened, "blocks": specs })),
        )?;
        let units = outcome
            .get("units")
            .and_then(|u| u.as_array())
            .cloned()
            .unwrap_or_default();
        if units.len() != server_vids.len() {
            return Err(tr("本地副本建立失败：内容块数量不一致").to_string());
        }
        let mut pages: Vec<(String, usize)> = Vec::new();
        let mut versions = serde_json::Map::new();
        for (unit, svid) in units.iter().zip(server_vids.iter()) {
            let lvid = s(unit, "version_id");
            let n = i(unit, "pages").max(0) as usize;
            if lvid.is_empty() || n == 0 {
                return Err(
                    tr("本地副本建立失败：内容块版本缺失").to_string()
                );
            }
            versions.insert(svid.clone(), Value::String(lvid.clone()));
            for slot in 0..n {
                pages.push((lvid.clone(), slot));
            }
        }
        let copy = local.save_reordered_showroom_copy(&title, &intro, &pages)?;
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
    /// item's pinned resolution (the fetch_cache_bundle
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
