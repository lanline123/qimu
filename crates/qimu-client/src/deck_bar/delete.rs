//! 删除结算：底栏删除目标的计算与执行。

use crate::*;
use super::*;

impl App {
    /// sdDel's targets for the current context (user ruling
    /// 2026-11-25: clickable whenever anything is selected, on
    /// any page). Resolution per page:
    /// - Content, block detail open: the clicked history
    ///   version when one is selected (deleting it deletes THAT
    ///   version), else the open block itself. (A page
    ///   selection never reaches this list: both callers route
    ///   it to the page delete first, user ruling 2026-12-01.)
    /// - Content, wall: the canonical wall's own selection
    ///   (ContentState) names whole-module targets, kind
    ///   "module" — execution arms the face's standard
    ///   confirm, and the confirmed answer moves each
    ///   module into the module bin whole (line XT-6, gap
    ///   G5). The legacy resolution below it (the
    ///   multi-selection, else the anchor card — 单页 and
    ///   模块 are both "unit" targets) stands for the
    ///   frames that still write the legacy wall fields.
    ///   Unsplit lazy wrappers never appear (their cards take
    ///   no selection; filtered again here so a stale selection
    ///   can never name one).
    /// - Content, canonical detail (line WC): the ACTIVE
    ///   version — its landing is the canonical bin (the
    ///   in-face version delete's route), never the legacy
    ///   trash batch.
    /// - Index: the open index, else the wall's selected
    ///   card — the landing is the face's own delete
    ///   confirm, armed at execution (line WC).
    /// - Products, detail open: the open product — execution
    ///   arms the face's own two-step delete confirm (line
    ///   WC). Products, wall: the wall selection — kind
    ///   "product_wall", execution arms the wall's own
    ///   standard confirm; the bar never deletes a product
    ///   directly (line XT-6, gap G10).
    /// - Trash: the batch selection — kind "trash_purge",
    ///   execution arms the bin face's own purge confirm;
    ///   the bar never purges directly (line XT-6, gap G10).
    /// - Showroom: the open deck's entry, else the plaza wall's
    ///   selected card.
    /// Everywhere else (home, trash, settings, messages):
    /// nothing — the button greys.
    pub(crate) fn deckbar_delete_targets(&self) -> Vec<DelTarget> {
        // A Light tops the stack: the delete resolution
        // is the light's own (the #105 rail references,
        // read by deckbar_page_ref_delete_count) — never
        // the face beneath through it.
        if matches!(self.overlays.last(), Some(Overlay::Light(_))) {
            return Vec::new();
        }
        match self.page {
            Page::Content => match self.content.stack.top() {
                ContentFrame::Unit(st) => {
                    // Canonical frame (line WC): the target is
                    // the ACTIVE version, kind "module_version"
                    // — execution moves it to the canonical
                    // bin through the in-face delete's route.
                    // The legacy resolution below must never
                    // see a canonical frame: its unit id is a
                    // module id the legacy trash route does
                    // not know. (A page-ref selection never
                    // reaches this list: both callers route it
                    // to the page-ref delete first.)
                    if let Some(cu) = &st.canonical {
                        if !cu.found {
                            return Vec::new();
                        }
                        return match cu.selected() {
                            Some(version) => vec![DelTarget {
                                kind: "module_version",
                                id: version.id.clone(),
                                label: format!(
                                    "{} · {}",
                                    s(&cu.module, "name"),
                                    version.label()
                                ),
                            }],
                            None => Vec::new(),
                        };
                    }
                    Vec::new()
                }
                ContentFrame::Wall(_w) => {
                    // Canonical wall first (line XT-6, gap G5):
                    // the #30 wall's live selection is the
                    // ContentState pair, and it names MODULE
                    // targets — the legacy WallState fields
                    // below are never written by the canonical
                    // wall, which is why this seat had no
                    // landing. During a build-an-index session
                    // the wall is a picking face and the bar
                    // stands down (the session's own bar
                    // governs).
                    if self.build_index.is_none() {
                        let canon_ids: Vec<String> =
                            if !self.content.module_multi.is_empty() {
                                self.content.module_multi.clone()
                            } else if let Some(sel) = &self.content.module_selected_id {
                                vec![sel.clone()]
                            } else {
                                Vec::new()
                            };
                        if !canon_ids.is_empty() {
                            let modules = self
                                .call_work("GET", "/v1/modules", None)
                                .ok()
                                .and_then(|v| {
                                    v.get("modules").and_then(Value::as_array).cloned()
                                })
                                .unwrap_or_default();
                            return canon_ids
                                .into_iter()
                                .map(|id| {
                                    let label = modules
                                        .iter()
                                        .find(|m| s(m, "id") == id)
                                        .map(|m| s(m, "name"))
                                        .filter(|n| !n.is_empty())
                                        .unwrap_or_else(|| id.clone());
                                    DelTarget { kind: "module", id, label }
                                })
                                .collect();
                        }
                    }
                    Vec::new()
                }
            },
            Page::Index => {
                // The canonical face's index (line WC): the
                // open index, else the wall's selected card.
                // Kind "module_index" routes at execution to
                // the face's own delete landing (the standard
                // confirm armed on the manage state), never
                // to the trash batch. The label comes from
                // the same list read the share seat spends on
                // this face.
                let id = self
                    .index
                    .canonical_selected_id
                    .clone()
                    .or_else(|| self.index.canonical_wall_selected_id.clone());
                let Some(id) = id else {
                    return Vec::new();
                };
                let indexes = self
                    .call_work("GET", "/v1/module-indexes", None)
                    .ok()
                    .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
                    .unwrap_or_default();
                match indexes.iter().find(|ix| s(ix, "id") == id) {
                    Some(record) => vec![DelTarget {
                        kind: "module_index",
                        id,
                        label: s(record, "name"),
                    }],
                    None => Vec::new(),
                }
            }
            Page::Showroom => match self.showroom.stack.top() {
                SrFrame::Deck(st) => {
                    // 整份语言切换 (lang-switch line C): the
                    // switched view is read-only — the deck's
                    // delete target retires while it lasts
                    // (the bar button and the Delete key read
                    // these same targets).
                    if st.view_lang.is_some() {
                        return Vec::new();
                    }
                    // A picked page deletes the PAGE (it
                    // leaves the working order; 另存为我的
                    // 演示 materializes it), never the
                    // whole deck under it — the #31 page
                    // selection's precedence, one face over.
                    if let Some(at) = st.selected_page {
                        if at < deck_display_pages(st).len() {
                            return vec![DelTarget {
                                kind: "deck_page",
                                id: at.to_string(),
                                label: format!("第 {} 页", at + 1),
                            }];
                        }
                    }
                    let id = s(&st.item, "id");
                    if id.is_empty() {
                        Vec::new()
                    } else {
                        vec![DelTarget {
                            kind: "showroom",
                            id,
                            label: s(&st.item, "title"),
                        }]
                    }
                }
                SrFrame::Wall => {
                    // The effective set (the shared selection
                    // model): every picked card resolves its
                    // own target by provenance. The 「我的」
                    // zone split (user ruling 2026-11-27)
                    // holds per card — a library bookmark is
                    // a LIBRARY target, not a showroom one:
                    // the bottom-bar delete un-bookmarks it
                    // (deckbar_delete_selection POSTs
                    // /v1/library/{lid}/delete), it does NOT
                    // trash the deck itself; the target id is
                    // the item id (the selection value), the
                    // library row id is resolved from
                    // library_refs at execution time. My own
                    // decks and public decks trash as
                    // showroom targets. Received / group
                    // shares carry NO target — the deck is
                    // someone else's and there is no
                    // wall-level remove for a share.
                    let mut out = Vec::new();
                    let zone = self.showroom.zone.clone();
                    // The merged walls' entries carry each
                    // card's provenance in `_zone`: the org
                    // wall reads its visible set, the
                    // restored 全部 wall its four-source
                    // merge — the resolution below is the
                    // one arm for both.
                    let all_entries = if zone == "org" {
                        self.all_zone_entries()
                    } else if zone == "all" {
                        self.uni_entries()
                    } else {
                        Vec::new()
                    };
                    for id in self.showroom.targets() {
                        match zone.as_str() {
                            "inbox" => {}
                            "library" => {
                                if let Some(e) = self
                                    .library_refs
                                    .iter()
                                    .find(|e| s(e, "item_id") == id)
                                {
                                    out.push(DelTarget {
                                        kind: "library",
                                        id: id.clone(),
                                        label: s(e, "title"),
                                    });
                                } else if let Some(it) = self
                                    .local_showroom
                                    .iter()
                                    .find(|it| s(it, "id") == id)
                                {
                                    out.push(DelTarget {
                                        kind: "showroom",
                                        id: id.clone(),
                                        label: s(it, "title"),
                                    });
                                }
                            }
                            "org" | "all" => {
                                let src = all_entries
                                    .iter()
                                    .find(|e| Self::sr_entry_sel_id(e) == id)
                                    .map(|e| s(e, "_zone"))
                                    .unwrap_or_default();
                                match src.as_str() {
                                    "library" => {
                                        // The same split as the
                                        // 「我的」 zone arm above
                                        // (user ruling 2026-11-30):
                                        // a library bookmark
                                        // un-bookmarks — it never
                                        // trashes the deck itself;
                                        // only a local deck that is
                                        // not bookmarked trashes as
                                        // a showroom target.
                                        if let Some(e) = self
                                            .library_refs
                                            .iter()
                                            .find(|e| s(e, "item_id") == id)
                                        {
                                            out.push(DelTarget {
                                                kind: "library",
                                                id: id.clone(),
                                                label: s(e, "title"),
                                            });
                                        } else if let Some(it) = self
                                            .local_showroom
                                            .iter()
                                            .find(|it| s(it, "id") == id)
                                        {
                                            out.push(DelTarget {
                                                kind: "showroom",
                                                id: id.clone(),
                                                label: s(it, "title"),
                                            });
                                        }
                                    }
                                    "plaza" => {
                                        let label = self
                                            .showroom_live
                                            .iter()
                                            .find(|it| s(it, "id") == id)
                                            .map(|it| s(it, "title"))
                                            .unwrap_or_default();
                                        out.push(DelTarget {
                                            kind: "showroom",
                                            id: id.clone(),
                                            label,
                                        });
                                    }
                                    // A group-published deck
                                    // deletes like any server
                                    // deck (local removal; the
                                    // group original stays) —
                                    // it used to resolve to no
                                    // target at all on the
                                    // merged walls.
                                    "groups" => {
                                        let label = all_entries
                                            .iter()
                                            .find(|e| {
                                                Self::sr_entry_sel_id(e) == id
                                            })
                                            .map(|e| s(e, "title"))
                                            .unwrap_or_default();
                                        out.push(DelTarget {
                                            kind: "showroom",
                                            id: id.clone(),
                                            label,
                                        });
                                    }
                                    _ => {}
                                }
                            }
                            "groups" => {
                                // The group zone's cards are
                                // group-published decks: the
                                // server-deck delete (local
                                // removal), titled from the
                                // group spaces that feed the
                                // wall — the live list never
                                // held them, so the label (and
                                // the shadow filter) missed.
                                let label = self
                                    .group_spaces
                                    .iter()
                                    .filter_map(|space| {
                                        space["items"].as_array()
                                    })
                                    .flatten()
                                    .find(|it| s(it, "item_id") == id)
                                    .map(|it| s(it, "title"))
                                    .unwrap_or_default();
                                out.push(DelTarget {
                                    kind: "showroom",
                                    id: id.clone(),
                                    label,
                                });
                            }
                            _ => {
                                let label = self
                                    .showroom_live
                                    .iter()
                                    .find(|it| s(it, "id") == id)
                                    .map(|it| s(it, "title"))
                                    .unwrap_or_default();
                                let label = if label.is_empty() {
                                    // Locally submitted rows
                                    // never enter showroom_live
                                    // — the 本地演示 cards feed
                                    // the selection too, and
                                    // their titles live in
                                    // local_showroom.
                                    self.local_showroom
                                        .iter()
                                        .find(|it| s(it, "id") == id)
                                        .map(|it| s(it, "title"))
                                        .unwrap_or_default()
                                } else {
                                    label
                                };
                                out.push(DelTarget {
                                    kind: "showroom",
                                    id: id.clone(),
                                    label,
                                });
                            }
                        }
                    }
                    out
                }
            },
            Page::Products => match self.products.stack.top() {
                // The open product (line WC): kind "product"
                // arms the detail face's own two-step delete
                // confirm at execution — the bar spends the
                // in-face landing, it does not delete
                // directly. The wall selection (line XT-6,
                // gap G10) names kind "product_wall" and arms
                // the wall's own standard confirm the same
                // way; the bar deletes nothing itself.
                ProductsFrame::Detail(st) => {
                    // A picked material card deletes the
                    // MATERIAL (the face's own two-step
                    // confirm, armed at execution), never
                    // the whole product under it.
                    if st.detail_edit && st.view_lang.is_none() {
                        if let Some(mid) = &st.mat_selected {
                            let material = st.detail["materials"]
                                .as_array()
                                .and_then(|arr| {
                                    arr.iter().find(|m| s(m, "id") == *mid)
                                });
                            if let Some(m) = material {
                                if self.pd_detail_editable(st) {
                                    let label = {
                                        let t = s(m, "title");
                                        if !t.is_empty() {
                                            t
                                        } else {
                                            let p = s(m, "path");
                                            if !p.is_empty() {
                                                p
                                            } else {
                                                s(m, "url")
                                            }
                                        }
                                    };
                                    return vec![DelTarget {
                                        kind: "product_material",
                                        id: mid.clone(),
                                        label,
                                    }];
                                }
                            }
                        }
                    }
                    if st.product_id.is_empty() {
                        Vec::new()
                    } else {
                        let name = st
                            .detail
                            .get("product")
                            .map(|p| s(p, "name"))
                            .unwrap_or_default();
                        vec![DelTarget {
                            kind: "product",
                            id: st.product_id.clone(),
                            label: name,
                        }]
                    }
                }
                ProductsFrame::Wall => {
                    let ids: Vec<String> = if !self.products.multi.is_empty() {
                        self.products.multi.clone()
                    } else if let Some(sel) = &self.products.selected {
                        vec![sel.clone()]
                    } else {
                        Vec::new()
                    };
                    ids.into_iter()
                        .map(|id| {
                            let label = self
                                .products
                                .items
                                .iter()
                                .find(|p| s(p, "id") == id)
                                .map(|p| s(p, "name"))
                                .filter(|n| !n.is_empty())
                                .unwrap_or_else(|| id.clone());
                            DelTarget { kind: "product_wall", id, label }
                        })
                        .collect()
                }
                _ => Vec::new(),
            },
            Page::Trash => {
                // The bin face's batch selection (line XT-6,
                // gap G10): kind "trash_purge" — execution
                // arms the face's own purge confirm; the bar
                // never purges directly.
                self.trash
                    .rows
                    .iter()
                    .filter(|r| self.trash.selected.contains(&r.version_id))
                    .map(|r| DelTarget {
                        kind: "trash_purge",
                        id: r.version_id.clone(),
                        label: format!(
                            "{} · {}",
                            r.module_name,
                            r.version_label()
                        ),
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// sdDel: run the batch (App::trash_add_many), then apply
    /// the context cleanup for what actually went away — open
    /// frames whose object was deleted close, selections shed
    /// the dead ids, an open detail whose history version was
    /// deleted reloads without it — refresh once, scoped to the
    /// deleted kinds, and report: one line for the successes,
    /// every failure named with its reason (a pin-guarded
    /// version refuses, the rest still delete).
    ///
    /// Library targets (kind "library", user ruling
    /// 2026-11-27) split off BEFORE the trash batch:
    /// un-bookmarking is a server bookmark delete, not a trash
    /// move — it never reaches trash_add_many (no /v1/trash
    /// row, nothing lands in the recycle bin, the deck itself
    /// is untouched and stays on the plaza wall). Each one
    /// resolves its library row id from library_refs by item
    /// id and replays the exact call the card's removed
    /// 「移除」 button used to make. A bookmark removal has
    /// no local trash row to snapshot (re-adding is the pull
    /// dialog's job).
    pub(crate) fn deckbar_delete_selection(&mut self, targets: Vec<DelTarget>) {
        if targets.is_empty() {
            return;
        }
        let (library_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "library");
        let mut library_succeeded: Vec<DelTarget> = Vec::new();
        let mut library_failures: Vec<(DelTarget, String)> = Vec::new();
        for t in &library_targets {
            let lid = self
                .library_refs
                .iter()
                .find(|e| s(e, "item_id") == t.id)
                .map(|e| s(e, "id"))
                .unwrap_or_default();
            if lid.is_empty() {
                library_failures.push((t.clone(), "条目已不在我的库中".to_string()));
                continue;
            }
            // P4 sync-registered: this library-delete batch
            // composes its verdict with the local trash flow
            // below in one synchronous pass; registered in
            // the P4 report.
            match self.call(
                "POST",
                &format!("/v1/library/{lid}/delete"),
                Some(json!({})),
            ) {
                Ok(_) => {
                    if self.showroom.selected_card.as_deref() == Some(t.id.as_str()) {
                        self.showroom.selected_card = None;
                    }
                    self.showroom.multi.retain(|id| id != &t.id);
                    library_succeeded.push(t.clone());
                }
                Err(e) => library_failures.push((t.clone(), e)),
            }
        }
        if !library_succeeded.is_empty() {
            self.reread_library();
        }
        // Canonical index targets (line WC) split off here:
        // the bar arms the index face's own delete confirm
        // (the manage state the face's panel renders as the
        // standard modal) and nothing is deleted yet — the
        // dialog speaks, so this family contributes only an
        // arming failure line.
        let (index_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "module_index");
        let mut index_failures: Vec<(DelTarget, String)> = Vec::new();
        for t in &index_targets {
            if !self.canonical_arm_delete_index(&t.id) {
                index_failures.push((t.clone(), "索引已不存在".to_string()));
            }
        }
        // Canonical version targets (line WC): the in-face
        // version delete's route, verbatim — the version
        // moves to the canonical bin and the bin's memo
        // drops so the trash page re-reads. The frame whose
        // version went away reloads its snapshot.
        let (version_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "module_version");
        let mut version_succeeded: Vec<DelTarget> = Vec::new();
        let mut version_failures: Vec<(DelTarget, String)> = Vec::new();
        for t in &version_targets {
            match self.call_work(
                "DELETE",
                &format!("/v1/module-versions/{}", t.id),
                None,
            ) {
                Ok(_) => {
                    self.trash.loaded = false;
                    version_succeeded.push(t.clone());
                }
                Err(e) => version_failures.push((t.clone(), e.to_string())),
            }
        }
        if !version_succeeded.is_empty() {
            // Line YS: the batch joins the application
            // history as one record — its undo restores every
            // version the batch binned.
            self.hist_record_local(
                crate::page_history::RefOpRecord::VersionsTrashed {
                    version_ids: version_succeeded
                        .iter()
                        .map(|t| t.id.clone())
                        .collect(),
                },
            );
            if let ContentFrame::Unit(st) = self.content.stack.top() {
                let uid = st.unit_id.clone();
                let hit = st.canonical.as_ref().is_some_and(|cu| {
                    cu.versions
                        .iter()
                        .any(|v| version_succeeded.iter().any(|t| t.id == v.id))
                });
                if hit {
                    self.reload_canonical_frame(&uid);
                }
            }
        }
        // Product targets (line WC): arm the detail face's
        // delete confirm — the face renders the standard
        // confirm modal over its danger zone (converge
        // batch 3), and its confirm runs the delete.
        // Nothing is deleted from the bar itself.
        let (product_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "product");
        for t in &product_targets {
            if let ProductsFrame::Detail(st) = self.products.stack.top_mut() {
                if st.product_id == t.id {
                    st.confirm_delete_product = true;
                }
            }
        }
        // Whole-module targets (line XT-6, gap G5): the
        // execution only ARMS the content face's standard
        // confirm — the confirmed answer runs the module-bin
        // route from the face (module_delete_confirm_ui in
        // content/wall.rs), so this family never reaches the
        // trash batch either.
        let (module_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "module");
        if !module_targets.is_empty() {
            self.arm_module_delete_confirm(&module_targets);
        }
        // Bin-page targets (line XT-6, gap G10): arm the bin
        // face's own purge confirm over the selected rows —
        // the bar never purges directly.
        let (purge_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "trash_purge");
        if !purge_targets.is_empty() {
            let rows: Vec<CanonTrashRow> = self
                .trash
                .rows
                .iter()
                .filter(|r| purge_targets.iter().any(|t| t.id == r.version_id))
                .cloned()
                .collect();
            if !rows.is_empty() {
                self.trash.confirm = Some(CanonTrashConfirm { purge: true, rows });
            }
        }
        // Product-wall targets (line XT-6, gap G10): arm the
        // wall's own standard confirm — the bar never deletes
        // a product directly.
        let (product_wall_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "product_wall");
        if !product_wall_targets.is_empty() {
            self.products.wall_delete_confirm = Some(
                product_wall_targets.into_iter().map(|t| (t.id, t.label)).collect(),
            );
        }
        // Deck-page targets: the page leaves the open
        // deck's working order (deck_remove_page) — no
        // trash row, the pinned deck untouched; 另存为我
        // 的演示 materializes the shortened sequence.
        let (deck_page_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets.into_iter().partition(|t| t.kind == "deck_page");
        for t in &deck_page_targets {
            let at: usize = t.id.parse().unwrap_or(usize::MAX);
            let removed = match self.showroom.stack.top_mut() {
                SrFrame::Deck(st) => deck_remove_page(st, at),
                _ => false,
            };
            if removed {
                self.say(format!(
                    "已从演示中移除{}，另存为我的演示后保存（恢复排序可还原）",
                    t.label
                ));
            }
        }
        // Product-material targets: arm the material
        // card's own two-step delete confirm — the bar
        // deletes nothing itself, as with the product.
        let (material_targets, targets): (Vec<DelTarget>, Vec<DelTarget>) =
            targets
                .into_iter()
                .partition(|t| t.kind == "product_material");
        for t in &material_targets {
            if let ProductsFrame::Detail(st) = self.products.stack.top_mut() {
                if st.mat_selected.as_deref() == Some(t.id.as_str()) {
                    st.confirm_delete_material = Some(t.id.clone());
                }
            }
        }
        let (failures, removed_org, published_down) =
            self.trash_add_many(&targets);
        let failed: std::collections::HashSet<&str> =
            failures.iter().map(|(t, _)| t.id.as_str()).collect();
        let succeeded: Vec<&DelTarget> = targets
            .iter()
            .filter(|t| !failed.contains(t.id.as_str()))
            .collect();
        let mut version_gone = false;
        for t in &succeeded {
            match t.kind {
                "version" => {
                    version_gone = true;
                }
                "unit" => {
                    // Same #406 class as the "index" arm below:
                    // deleting the open block while its light is
                    // up — take the light down with the frame so
                    // the closed flag is consumed next frame, not
                    // after the light eventually closes.
                    if matches!(self.content.stack.top(), ContentFrame::Unit(st) if st.unit_id == t.id)
                    {
                        self.overlays
                            .retain(|o| !matches!(o, Overlay::Light(_)));
                    }
                    if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                        if st.unit_id == t.id {
                            st.closed = true;
                        }
                    }
                    if let ContentFrame::Wall(w) = self.content.stack.root_mut() {
                        w.multi.retain(|id| id != &t.id);
                        if w.selected.as_deref() == Some(t.id.as_str()) {
                            w.selected = None;
                        }
                    }
                }
                "index" => {
                    // Deleting the open detail's own index while
                    // its #406 light is up: the light renders
                    // INSTEAD of the detail body, so a closed
                    // flag set under it would stall unfired and
                    // land late (the deckbar_back defect class).
                    // The index is going away — take its light
                    // down with it so closed is consumed on the
                    // next frame.
                }
                "showroom" => {
                    // The notes view is a slot now, not a
                    // sheet on the stack: a deck-hosted opening
                    // of the deck being trashed settles (its
                    // open editor commits) and drops here, so
                    // no view of the trashed deck survives the
                    // cleanup below.
                    if self.view_slots.notes.as_ref().is_some_and(|st| {
                        st.host == NotesHost::Deck && s(&st.item, "id") == t.id
                    }) {
                        self.drop_notes_slot();
                    }
                    // The 普通视图 is a slot too (phase 4):
                    // if the slot's deck is the deleted one,
                    // the slot drops with it in the cleanup
                    // below (no close-out - its host is gone
                    // by this very delete). The deck frame
                    // itself, when it is the deleted one,
                    // collapses the stack to the wall - it
                    // must not resurface rendering a trashed
                    // entry.
                    // (NavStack exposes no below-top access;
                    // pop_to is the close. The match reads the
                    // item id out first, same borrow dance as
                    // deckbar_back.)
                    let sheet_is_target = match self.showroom.stack.top() {
                        SrFrame::Deck(pv) => s(&pv.item, "id") == t.id,
                        _ => false,
                    };
                    if sheet_is_target {
                        self.showroom.stack.pop_to(0);
                    }
                    if self
                        .view_slots
                        .normal
                        .as_ref()
                        .is_some_and(|nv| s(&nv.item, "id") == t.id)
                    {
                        self.view_slots.normal = None;
                    }
                    // The deck's #406 light is an overlay, not
                    // a sheet: if it belongs to the deleted
                    // deck, it goes with it — it must not
                    // resurface floating over the wall.
                    self.overlays.retain(|o| match o {
                        Overlay::Light(l) => match &l.ctx {
                            LightCtx::Deck { item } => s(item, "id") != t.id,
                            _ => true,
                        },
                        _ => true,
                    });
                    if let SrFrame::Deck(st) = self.showroom.stack.top_mut() {
                        if s(&st.item, "id") == t.id {
                            st.closed = true;
                        }
                    }
                    if self.showroom.selected_card.as_deref() == Some(t.id.as_str()) {
                        self.showroom.selected_card = None;
                    }
                    self.showroom.multi.retain(|id| id != &t.id);
                }
                _ => {}
            }
        }
        if !succeeded.is_empty() {
            let kinds: Vec<&str> = succeeded.iter().map(|t| t.kind).collect();
            self.refresh_after_trash_delete(&kinds);
            if version_gone {
                if let ContentFrame::Unit(st) = self.content.stack.top() {
                    let uid = st.unit_id.clone();
                    self.reload_unit_detail(&uid);
                }
            }
        }
        // Result lines: the trash family's wording is the
        // long-standing one below, kept verbatim for the
        // targets that actually went to the recycle bin; the
        // library family and the locally removed server decks
        // each get their own line (nothing went to the
        // recycle bin for them, so they must not claim so).
        // Batches from deckbar_delete_targets are homogeneous
        // in practice — the lines simply join if one ever
        // mixes.
        let removed_org_set: std::collections::HashSet<&str> =
            removed_org.iter().map(|id| id.as_str()).collect();
        let org_succeeded: Vec<&DelTarget> = succeeded
            .iter()
            .filter(|t| removed_org_set.contains(t.id.as_str()))
            .copied()
            .collect();
        // One's own published decks taken down on the server
        // (line VZ, VG item 14) word separately from both
        // families above: they DID go to a recycle bin — the
        // server's — and they are gone for everyone, not
        // just removed from this machine.
        let published_down_set: std::collections::HashSet<&str> =
            published_down.iter().map(|id| id.as_str()).collect();
        let down_succeeded: Vec<&DelTarget> = succeeded
            .iter()
            .filter(|t| published_down_set.contains(t.id.as_str()))
            .copied()
            .collect();
        let trash_succeeded =
            succeeded.len() - org_succeeded.len() - down_succeeded.len();
        let mut lines: Vec<String> = Vec::new();
        if trash_succeeded == 1 && failures.is_empty() {
            lines.push("已移入回收站，可随时恢复".to_string());
        } else if trash_succeeded > 0 && failures.is_empty() {
            lines.push(format!("已移入回收站 {trash_succeeded} 项，可随时恢复"));
        } else if trash_succeeded > 0 {
            lines.push(format!("已移入回收站 {trash_succeeded} 项"));
        }
        match org_succeeded.len() {
            0 => {}
            1 => lines.push(format!("已从本地移除「{}」", org_succeeded[0].label)),
            n => lines.push(format!("已从本地移除 {n} 项")),
        }
        match down_succeeded.len() {
            0 => {}
            1 => lines.push(format!(
                "已下架「{}」并移入服务器回收站",
                down_succeeded[0].label
            )),
            n => lines.push(format!("已下架 {n} 项并移入服务器回收站")),
        }
        if !failures.is_empty() {
            let list = failures
                .iter()
                .map(|(t, e)| format!("「{}」：{e}", t.label))
                .collect::<Vec<_>>()
                .join("；");
            if succeeded.is_empty() {
                lines.push(format!("删除失败：{list}"));
            } else {
                lines.push(format!("未能删除：{list}"));
            }
        }
        // The canonical version family (line WC): its bin
        // is the canonical recycle bin the trash page
        // lists, so the wording names the version and the
        // bin plainly; its failures name their reasons.
        match version_succeeded.len() {
            0 => {}
            1 => lines.push(format!(
                "「{}」已移入回收站",
                version_succeeded[0].label
            )),
            n => lines.push(format!("已移入回收站 {n} 个版本")),
        }
        if !version_failures.is_empty() {
            let list = version_failures
                .iter()
                .map(|(t, e)| format!("「{}」：{e}", t.label))
                .collect::<Vec<_>>()
                .join("；");
            lines.push(format!("未能删除：{list}"));
        }
        if !index_failures.is_empty() {
            let list = index_failures
                .iter()
                .map(|(t, e)| format!("「{}」：{e}", t.label))
                .collect::<Vec<_>>()
                .join("；");
            lines.push(format!("删除失败：{list}"));
        }
        match (library_succeeded.len(), library_failures.len()) {
            (0, 0) => {}
            (1, 0) => lines.push(format!("已移出我的库「{}」", library_succeeded[0].label)),
            (n, 0) => lines.push(format!("已移出我的库 {n} 项")),
            (0, _) => {
                let list = library_failures
                    .iter()
                    .map(|(t, e)| format!("「{}」：{e}", t.label))
                    .collect::<Vec<_>>()
                    .join("；");
                lines.push(format!("移出我的库失败：{list}"));
            }
            (n, _) => {
                let list = library_failures
                    .iter()
                    .map(|(t, e)| format!("「{}」：{e}", t.label))
                    .collect::<Vec<_>>()
                    .join("；");
                lines.push(format!("已移出我的库 {n} 项；未能移出：{list}"));
            }
        }
        if !lines.is_empty() {
            self.say(lines.join("；"));
        }
    }

    /// Arm the content face's whole-module delete confirm
    /// (line XT-6, gap G5): each target's active version
    /// count is read now, so the standard confirm the face
    /// renders can name the module and its version count
    /// (the XT plan's wording contract). A module whose
    /// detail read fails keeps a zero count — the confirm
    /// still names it and speaks of its versions as a whole.
    fn arm_module_delete_confirm(&mut self, targets: &[DelTarget]) {
        let armed: Vec<(String, String, usize)> = targets
            .iter()
            .map(|t| {
                let count = self
                    .call_work("GET", &format!("/v1/modules/{}", t.id), None)
                    .ok()
                    .and_then(|v| {
                        v.get("versions")
                            .and_then(Value::as_array)
                            .map(|a| a.len())
                    })
                    .unwrap_or(0);
                (t.id.clone(), t.label.clone(), count)
            })
            .collect();
        self.content.module_delete_confirm = Some(armed);
    }
}
