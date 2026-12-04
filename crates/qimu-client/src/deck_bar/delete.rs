//! 删除结算：底栏删除目标的计算与执行。

use crate::*;
use super::*;

impl App {
    /// The #30 wall's effective block targets, resolved
    /// exactly as deck_bar_actions resolves them for the
    /// bar's copy / cut slots: the multi set when it is
    /// non-empty, else the anchor selection as a one-block
    /// set; empty on any other frame or page. The keyboard
    /// twins of the wall copy / cut buttons (cut_key /
    /// copy_key) read this so a chord acts on the same
    /// selection the buttons would.
    pub(crate) fn wall_bar_targets(&self) -> Vec<String> {
        if self.page != Page::Content {
            return Vec::new();
        }
        match self.content.stack.top() {
            ContentFrame::Wall(w) => {
                if !w.multi.is_empty() {
                    w.multi.iter().cloned().collect()
                } else if let Some(sel) = &w.selected {
                    vec![sel.clone()]
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }

    /// The #31 page faces' deck-bar page context (the page
    /// wall and the version wall's working card): the shown
    /// version's effective page targets, the shown version
    /// itself, and whether that version may give pages up to
    /// an in-place edit (draft / working — a published
    /// version's pages leave only through a draft). Empty
    /// outside an open unit detail. Shared by the bottom bar's
    /// copy / cut / delete slots and the Delete key, so every
    /// consumer resolves the same selection the same way.
    pub(crate) fn unit_page_bar_ctx(&self) -> (Vec<usize>, Option<Value>, bool) {
        if self.page != Page::Content {
            return (Vec::new(), None, false);
        }
        match self.content.stack.top() {
            ContentFrame::Unit(st) => {
                let shown = crate::content_detail::unit_wall_shown_version(
                    st,
                    &self.lang_priority_codes(),
                );
                let pc = shown
                    .as_ref()
                    .map(|v| i(v, "page_count").max(0) as usize)
                    .unwrap_or(0);
                let targets = crate::content_detail::unit_page_targets(st, pc);
                let editable = shown
                    .as_ref()
                    .map(|v| {
                        let status = s(v, "status");
                        status == "draft" || status == "working"
                    })
                    .unwrap_or(false);
                (targets, shown, editable)
            }
            _ => (Vec::new(), None, false),
        }
    }

    /// sdDel's targets for the current context (user ruling
    /// 2026-11-25: clickable whenever anything is selected, on
    /// any page). Resolution per page:
    /// - Content, block detail open: the clicked history
    ///   version when one is selected (deleting it deletes THAT
    ///   version), else the open block itself. (A page
    ///   selection never reaches this list: both callers route
    ///   it to the page delete first, user ruling 2026-12-01.)
    /// - Content, wall: the multi-selection, else the anchor
    ///   card — 单页 and 模块 are both "unit" targets.
    ///   Unsplit lazy wrappers never appear (their cards take
    ///   no selection; filtered again here so a stale selection
    ///   can never name one).
    /// - Index: the open detail's index, else the overview's
    ///   selected card.
    /// - Showroom: the open deck's entry, else the plaza wall's
    ///   selected card.
    /// Everywhere else (home, trash, settings, messages):
    /// nothing — the button greys.
    pub(crate) fn deckbar_delete_targets(&self) -> Vec<DelTarget> {
        match self.page {
            Page::Content => match self.content.stack.top() {
                ContentFrame::Unit(st) => {
                    let unit = st.detail.get("unit").cloned().unwrap_or(json!({}));
                    let uid = s(&unit, "id");
                    if uid.is_empty() {
                        return Vec::new();
                    }
                    let name = s(&unit, "name");
                    if let Some((vid, ver_label)) =
                        crate::content_detail::selected_version_delete_target(st)
                    {
                        return vec![DelTarget {
                            kind: "version",
                            id: vid,
                            label: format!("{name} · {ver_label}"),
                        }];
                    }
                    vec![DelTarget {
                        kind: "unit",
                        id: uid,
                        label: name,
                    }]
                }
                ContentFrame::Wall(w) => {
                    let ids: Vec<String> = if !w.multi.is_empty() {
                        w.multi.clone()
                    } else if let Some(sel) = &w.selected {
                        vec![sel.clone()]
                    } else {
                        Vec::new()
                    };
                    ids.into_iter()
                        .filter(|id| !self.lazy_unit_page.contains_key(id))
                        .map(|id| {
                            let label = self
                                .units
                                .iter()
                                .find_map(|it| {
                                    let u = it.get("unit")?;
                                    (s(u, "id") == id).then(|| s(u, "name"))
                                })
                                .unwrap_or_default();
                            DelTarget {
                                kind: "unit",
                                id,
                                label,
                            }
                        })
                        .collect()
                }
            },
            Page::Index => match self.index.stack.top() {
                IndexFrame::Detail(d) => {
                    let label = self
                        .indexes
                        .iter()
                        .find(|x| s(x, "id") == d.index_id)
                        .map(|x| s(x, "name"))
                        .unwrap_or_default();
                    vec![DelTarget {
                        kind: "index",
                        id: d.index_id.clone(),
                        label,
                    }]
                }
                IndexFrame::Overview(ov) => ov
                    .targets()
                    .into_iter()
                    .map(|id| {
                        let label = self
                            .indexes
                            .iter()
                            .find(|x| s(x, "id") == id)
                            .map(|x| s(x, "name"))
                            .unwrap_or_default();
                        DelTarget {
                            kind: "index",
                            id,
                            label,
                        }
                    })
                    .collect(),
                _ => Vec::new(),
            },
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
                                    _ => {}
                                }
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
    /// 「移除」 button used to make. Library successes also
    /// stay out of the undo recording below: a bookmark
    /// removal has no local trash row to snapshot and no
    /// wired inverse (re-adding is the pull dialog's job) —
    /// the same class as the organization showroom rows that
    /// drop out inside record_trash_undo.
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
        let (failures, removed_org) = self.trash_add_many(&targets);
        let failed: std::collections::HashSet<&str> =
            failures.iter().map(|(t, _)| t.id.as_str()).collect();
        let succeeded: Vec<&DelTarget> = targets
            .iter()
            .filter(|t| !failed.contains(t.id.as_str()))
            .collect();
        // Undo (Ctrl+Z): the batch records as ONE entry,
        // however it mixed. A purely local batch keeps the
        // long-standing recording (the locally-held trash rows
        // among the successes). A batch that removed server
        // decks locally records a RemovedDecks entry instead:
        // the local successes' trash rows plus the removed
        // decks' ids, whose inverse lifts their shadows.
        if !succeeded.is_empty() {
            let undo_label = if succeeded.len() == 1 {
                format!("删除「{}」", succeeded[0].label)
            } else {
                format!("删除 {} 项", succeeded.len())
            };
            if removed_org.is_empty() {
                let pairs: Vec<(&str, &str)> = succeeded
                    .iter()
                    .map(|t| (t.kind, t.id.as_str()))
                    .collect();
                self.record_trash_undo(undo_label, &pairs);
            } else if self.undo_suspend == 0 {
                let rows: Vec<TrashRec> = match &self.local {
                    Some(local) => succeeded
                        .iter()
                        .filter(|t| !removed_org.contains(&t.id))
                        .filter_map(|t| local.undo_trash_find(t.kind, &t.id))
                        .collect(),
                    None => Vec::new(),
                };
                self.push_undo(
                    undo_label,
                    UndoAction::RemovedDecks {
                        rows,
                        org_ids: removed_org.clone(),
                    },
                );
            }
        }
        let mut version_gone = false;
        for t in &succeeded {
            match t.kind {
                "version" => {
                    version_gone = true;
                    if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                        if st.selected_version.as_deref() == Some(t.id.as_str())
                            || st.selected_working_card
                        {
                            st.selected_version = None;
                            st.selected_working_card = false;
                            st.selected_page = None;
                            st.bind_panel = None;
                        }
                    }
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
                    if matches!(self.index.stack.top(), IndexFrame::Detail(st) if st.index_id == t.id)
                    {
                        self.overlays
                            .retain(|o| !matches!(o, Overlay::Light(_)));
                    }
                    if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                        if st.index_id == t.id {
                            st.closed = true;
                        }
                    }
                    if let IndexFrame::Overview(ov) = self.index.stack.root_mut() {
                        ov.multi.retain(|id| id != &t.id);
                        if ov.selected.as_deref() == Some(t.id.as_str()) {
                            ov.selected = None;
                        }
                    }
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
        let trash_succeeded = succeeded.len() - org_succeeded.len();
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
}
