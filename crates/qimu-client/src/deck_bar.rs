//! The bottom fixed bar (prototype #deckBar): the bar frame
//! (page-number chip, selection count, clipboard chip), its
//! resident action group, and the handlers those buttons and
//! their keyboard mirrors run — view switching, save / publish
//! / submit, back, delete, undo / redo.
//!
//! Split out of shell.rs (2026-11-30, pure move — no behaviour change).

use super::*;

use super::local_dispatch::UnitPagesSpec;

/// Which content face's page selection the bottom bar's
/// export buttons act on (#30 / #31 / #105, user ruling
/// 2026-12-02) — see App::unit_export_context.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum UnitExportCtx {
    /// An open #105 light in Unit context.
    Light,
    /// The #31 unit detail frame.
    Unit,
    /// The #30 pages wall, with a card selection standing.
    Wall,
}

/// One target of a wall export (user ruling 2026-12-02:
/// the bottom bar's 导出 PPTX / 导出 PDF act on the wall
/// selection — one selected card exports its one file, a
/// multi-selection exports one file per card in wall
/// display order).
#[derive(Clone)]
pub(super) enum WallExportItem {
    /// A showroom deck resolved from a #10 wall card: the
    /// item the existing deck export chains key on (its id
    /// and title are all they read).
    Deck(Value),
    /// An index picked on the #20 overview: exported whole
    /// through the index assembly chain (main branch, notes
    /// included — the bar's standing export discipline).
    Index { id: String, name: String },
}

impl WallExportItem {
    /// The card's display name: the batch summary's label
    /// for this file and the source of its file stem.
    fn label(&self) -> String {
        match self {
            WallExportItem::Deck(item) => s(item, "title"),
            WallExportItem::Index { name, .. } => name.clone(),
        }
    }
}

/// A running wall batch export: the files still to write,
/// each with its collision-free destination inside the one
/// directory the user picked when the batch was set up.
/// Drained one item per frame by the deck bar (see
/// export_batch_step), so the bar shows progress and the
/// two export buttons stay greyed until it finishes.
pub(super) struct ExportBatch {
    /// "pptx" | "pdf" — every file in a batch shares a kind.
    kind: &'static str,
    dir: std::path::PathBuf,
    queue: std::collections::VecDeque<(WallExportItem, std::path::PathBuf)>,
    total: usize,
    done: usize,
    failed: Vec<(String, String)>,
}

/// A batch export's file stem from a deck title / index
/// name: path-hostile characters become spaces. The
/// single-export dialog path keeps the raw name (the OS
/// dialog arbitrates it there); a batch lands unattended,
/// so its names must be safe by construction.
fn sanitize_export_stem(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            c if (c as u32) < 0x20 => ' ',
            c => c,
        })
        .collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() {
        "未命名".to_string()
    } else {
        cleaned
    }
}

impl App {
    /// Bottom-bar action group (prototype #deckBar .deckbar-acts):
    /// resident icon buttons, separator-grouped, present on every
    /// page; a button whose target does not exist in the current
    /// context is greyed and inert — the same availability model
    /// as the toolbar's two resident groups. The full-set ruling
    /// (2026-11-24: the bottom-bar buttons are the user's picked
    /// set, none may be dropped) keeps every prototype slot:
    /// slots whose feature is not built yet render as
    /// placeholder entries (see deckbar_placeholder) and
    /// light up one by one as their features land. Called inside
    /// the footer's right-to-left
    /// layout, so buttons are added right-to-left: sdClose first,
    /// sdShare last.
    /// Switch the open deck chain to one of its view pages
    /// (user ruling 2026-11-30: the views are pages — #211
    /// thumbnails / #216 normal / #212 notes — and switching
    /// views is changing pages). Returns true when a deck
    /// view page was on top and the switch is underway; false
    /// when no deck chain is open (the wall), leaving the
    /// caller to the unified view opener.
    ///
    /// Thumbnails no longer routes through here (view slots
    /// phase 1), Notes no longer routes through here
    /// either (phase 2), and Normal no longer routes
    /// through here either (phase 4): all three views are
    /// slots opened via open_view, and their chain-internal
    /// moves live in their slot entries, scoped to their
    /// home pages. This switch therefore serves nothing any
    /// more - every request reports "no chain" and falls
    /// through to the unified opener. (The parking field
    /// deck_page_pending lost its last writer with the
    /// frame crossings; its consumer in showroom_body is
    /// inert and retires with the field.)
    fn deck_chain_switch(&mut self, _page: DeckView) -> bool {
        false
    }

    /// The bar's view target resolution (views unification,
    /// user rulings 2026-11-25 / 2026-11-30: any page's
    /// selection feeds all five views — a deck or an index
    /// plays its whole page sequence, a content block its
    /// version's pages in order, a single page just itself,
    /// and a multi-selection on a wall or in an index detail
    /// plays as a temporary page sequence in display order).
    /// Two scopes: the standing resolution (page_scoped =
    /// false) prefers the open deck — the snapshot's deck,
    /// wherever the user currently stands — and feeds the
    /// bar's deck actions and, until their kinds migrate,
    /// the other view buttons. The page-scoped resolution
    /// (page_scoped = true) lets the open deck count only
    /// on the showroom page itself: off it, a deck chain
    /// left open on the showroom stack must not hijack the
    /// current page's own selection (the cross-page swallow
    /// the view-slots definition retires). The thumbnails
    /// button resolves page-scoped since phase 1; the other
    /// buttons adopt the scoped resolution as their kinds
    /// migrate into their slots.
    fn bar_view_target(
        &self,
        item: &Option<Value>,
        pages: &Option<Vec<ShowroomPage>>,
        from: usize,
        page_scoped: bool,
    ) -> Option<BarViewTarget> {
        if item.is_some() && (!page_scoped || self.page == Page::Showroom) {
            Some(BarViewTarget::Showroom {
                item: item.clone().unwrap(),
                pages: pages.clone().unwrap(),
                from,
            })
        } else if self.page == Page::Showroom {
            let anchor_target = self
                .showroom
                .selected_card
                .as_deref()
                .and_then(|id| self.find_showroom_item(id))
                .map(|item| BarViewTarget::Showroom {
                    pages: showroom_pages(&item),
                    item,
                    from: 0,
                });
            if !self.showroom.multi.is_empty() {
                // Multi-select play (user ruling
                // 2026-11-30): the picked decks play as one
                // temporary page sequence in click order.
                // Decks that no longer resolve drop out; if
                // none do, the target falls back to the
                // anchor card's deck.
                let mut pages: Vec<ShowroomPage> = Vec::new();
                let mut decks = 0usize;
                let mut only_title = String::new();
                for id in &self.showroom.multi {
                    if let Some(item) = self.sr_resolve_item(id) {
                        let deck_pages = showroom_pages(&item);
                        if !deck_pages.is_empty() {
                            decks += 1;
                            only_title = s(&item, "title");
                            pages.extend(deck_pages);
                        }
                    }
                }
                if pages.is_empty() {
                    anchor_target
                } else {
                    Some(BarViewTarget::Pages {
                        title: if decks == 1 {
                            only_title
                        } else {
                            format!("所选 {decks} 份演示")
                        },
                        pages,
                    })
                }
            } else if anchor_target.is_some() {
                anchor_target
            } else {
                // A share-record selection (inbox /
                // groups): the record is not a deck item
                // (its id is the share's, not the deck's),
                // so it plays through the page-sequence
                // target built from the record's own
                // resolved pages.
                self.showroom
                    .selected_card
                    .as_deref()
                    .and_then(|id| self.sr_resolve_item(id))
                    .and_then(|item| {
                        let pages = showroom_pages(&item);
                        (!pages.is_empty()).then(|| BarViewTarget::Pages {
                            title: s(&item, "title"),
                            pages,
                        })
                    })
            }
        } else if self.page == Page::Index {
            match self.index.stack.top() {
                IndexFrame::Overview(ov) => ov.selected.as_deref().and_then(|id| {
                    self.indexes
                        .iter()
                        .find(|index| s(index, "id") == id)
                        .map(|index| BarViewTarget::Index {
                            index_id: s(index, "id"),
                            branch: "main".into(),
                            name: s(index, "name"),
                            from: 0,
                        })
                }),
                IndexFrame::Detail(d) => {
                    let targets = d.entry_targets();
                    if targets.len() == 1 {
                        d.detail
                            .get("resolved_entries")
                            .and_then(Value::as_array)
                            .and_then(|entries| entries.get(targets[0]))
                            .and_then(|entry| {
                                let version = entry.get("resolved")?;
                                (i(version, "page_count") >= 1).then(|| BarViewTarget::Unit {
                                    unit_id: s(entry, "unit_id"),
                                    title: entry
                                        .get("unit_name")
                                        .and_then(Value::as_str)
                                        .filter(|name| !name.is_empty())
                                        .map(str::to_string)
                                        .unwrap_or_else(|| s(version, "name")),
                                    version: version.clone(),
                                    from: 0,
                                    single_page: false,
                                })
                            })
                    } else if targets.is_empty() {
                        let pages: i64 = d
                            .detail
                            .get("resolved_entries")
                            .and_then(Value::as_array)
                            .map(|entries| {
                                entries
                                    .iter()
                                    .map(|e| {
                                        let total = e
                                            .get("resolved")
                                            .map(|r| i(r, "page_count"))
                                            .unwrap_or(0);
                                        match e
                                            .get("entry")
                                            .and_then(|en| en.get("excerpt_slots"))
                                            .and_then(Value::as_array)
                                        {
                                            Some(slots) if !slots.is_empty() => {
                                                (slots.len() as i64).min(total)
                                            }
                                            _ => total,
                                        }
                                    })
                                    .sum()
                            })
                            .unwrap_or(0);
                        (pages >= 1).then(|| BarViewTarget::Index {
                            index_id: d.index_id.clone(),
                            branch: if d.branch.is_empty() {
                                "main".to_string()
                            } else {
                                d.branch.clone()
                            },
                            name: s(&d.detail["index"], "name"),
                            from: 0,
                        })
                    } else {
                        // Multi-select play (user ruling
                        // 2026-11-30): the picked entries play
                        // as one temporary page sequence in
                        // detail order — detail_entry_pages
                        // flattens them with excerpts applied,
                        // the #7c share resolution's own list.
                        let pages = detail_entry_pages(&d.detail, &targets);
                        if pages.is_empty() {
                            None
                        } else {
                            Some(BarViewTarget::Pages {
                                title: s(&d.detail["index"], "name"),
                                pages,
                            })
                        }
                    }
                }
                _ => None,
            }
        } else if self.page == Page::Content {
            match self.content.stack.top() {
                ContentFrame::Wall(w) => {
                    if w.multi.len() > 1 {
                        // Multi-select play (user ruling
                        // 2026-11-30): the picked blocks play
                        // as one temporary index — their latest
                        // versions' pages concatenated in WALL
                        // order (card_rects is rebuilt in display
                        // order every render; blocks the
                        // virtualized wall never built keep their
                        // selection order at the tail — the #6
                        // share resolution's own sequencing).
                        let mut ordered: Vec<String> = Vec::new();
                        for (uid, _, _) in &w.card_rects {
                            if w.multi.contains(uid) && !ordered.contains(uid) {
                                ordered.push(uid.clone());
                            }
                        }
                        for uid in &w.multi {
                            if !ordered.contains(uid) {
                                ordered.push(uid.clone());
                            }
                        }
                        let mut pages: Vec<ShowroomPage> = Vec::new();
                        let mut blocks = 0usize;
                        let mut only_title = String::new();
                        for uid in &ordered {
                            if let Some(version) = self.unit_latest_version(uid) {
                                let vp = version_pages(&version);
                                if !vp.is_empty() {
                                    blocks += 1;
                                    only_title = self.unit_name(uid);
                                    pages.extend(vp);
                                }
                            }
                        }
                        if pages.is_empty() {
                            None
                        } else {
                            Some(BarViewTarget::Pages {
                                title: if blocks == 1 {
                                    only_title
                                } else {
                                    format!("所选 {blocks} 个内容块")
                                },
                                pages,
                            })
                        }
                    } else {
                        let selected = if w.multi.len() == 1 {
                            w.multi.first().cloned()
                        } else {
                            w.selected.clone()
                        };
                        selected.and_then(|uid| {
                            let version = self.unit_latest_version(&uid)?;
                            (i(&version, "page_count") >= 1).then(|| BarViewTarget::Unit {
                                unit_id: uid.clone(),
                                title: self.unit_name(&uid),
                                version,
                                from: 0,
                                // A wall card is a content
                                // block: it plays its version's
                                // pages in order (a one-page
                                // block plays its one page) —
                                // never just the first page
                                // (user ruling 2026-11-30).
                                single_page: false,
                            })
                        })
                    }
                }
                ContentFrame::Unit(st) => {
                    super::content_detail::resolve_unit_bar_version(st).and_then(|(t, non_latest)| {
                        let page_count = i(&t.version, "page_count");
                        if page_count < 1 {
                            return None;
                        }
                        let unit = st.detail.get("unit");
                        let name = unit.map(|u| s(u, "name")).unwrap_or_default();
                        let title = if non_latest {
                            let ver_tag = if s(&t.version, "status") == "working"
                                || s(&t.version, "semver").is_empty()
                            {
                                "草稿".to_string()
                            } else {
                                format!("v{}", s(&t.version, "semver"))
                            };
                            format!("{name} · {ver_tag}")
                        } else {
                            name
                        };
                        // A picked page plays alone (user
                        // ruling 2026-11-30: in #101 a clicked
                        // page of a version opens by itself —
                        // the Normal view holds just that page);
                        // with no page picked the whole version
                        // plays in order. The pick indexes the
                        // SHOWN version and a version-card pick
                        // clears it, so it never disagrees with
                        // the bar version resolved above (the
                        // resolve_unit_share invariant); an
                        // out-of-range pick falls back to the
                        // whole version instead of a wrong page.
                        let single = st
                            .selected_page
                            .filter(|slot| *slot < page_count as usize);
                        Some(BarViewTarget::Unit {
                            unit_id: st.unit_id.clone(),
                            title,
                            version: t.version,
                            from: single.unwrap_or(0),
                            single_page: single.is_some(),
                        })
                    })
                }
            }
        } else {
            None
        }
    }


    /// The one group-A view （缩略 100 / 备注 101 / 普通
    /// 104) the user is actually looking at on the current
    /// page, if any — the three view buttons' selected
    /// states all read this single arbitration (user
    /// ruling 2026-12-01 14:12: the three are mutually
    /// exclusive, at most one is lit, and the lit one
    /// follows the view the click switched to). The order
    /// mirrors the render arbitration (shell.rs
    /// workspace_ui): a slot view homed on this page
    /// covers the page body — thumbnails first, then
    /// notes, then normal — and only when no slot covers
    /// the page does the host page's own face count: the
    /// content detail's native deck view, or the deck
    /// page itself on the showroom page (the deck page IS
    /// the thumbnails view, ruling 2026-12-01). The show
    /// group (102 / 103) is separate and never reads or
    /// feeds this value.
    fn lit_view(&self) -> Option<ViewKind> {
        if self.seq_thumbs_here() {
            return Some(ViewKind::Thumbnails);
        }
        if self.notes_here() {
            return Some(ViewKind::Notes);
        }
        if self.normal_here() {
            return Some(ViewKind::Normal);
        }
        match self.top_unit_deck_view() {
            UnitDeckView::Thumbnails => return Some(ViewKind::Thumbnails),
            UnitDeckView::Notes => return Some(ViewKind::Notes),
            UnitDeckView::Detail => {}
        }
        if self.page == Page::Showroom
            && matches!(self.showroom.stack.top(), SrFrame::Deck(_))
        {
            return Some(ViewKind::Thumbnails);
        }
        None
    }

    /// The surface a paste-button press lands on, spelled
    /// for the paste log (pastefix2b): the frame the bar is
    /// serving when the press is handled, so a logged click
    /// can be read against the landing clip_paste chose.
    fn paste_click_frame(&self) -> String {
        match self.page {
            Page::Content => match self.content.stack.top() {
                ContentFrame::Wall(_) => format!(
                    "Content/Wall folder={:?}",
                    self.content.folder_filter
                ),
                ContentFrame::Unit(_) => "Content/Unit".to_string(),
                _ => "Content/Other".to_string(),
            },
            Page::Index => match self.index.stack.top() {
                IndexFrame::Overview(_) => "Index/Overview".to_string(),
                IndexFrame::Detail(_) => "Index/Detail".to_string(),
                _ => "Index/Other".to_string(),
            },
            Page::Showroom => format!("Showroom zone={}", self.showroom.zone),
            other => format!("Other {}", other.label()),
        }
    }

    /// Display-ordered deck items for the showroom walls'
    /// effective selection (user rulings 2026-12-02: #10
    /// first, the sibling zones the same day): the wall's
    /// own display order first (sr_wall_order — zone-aware
    /// for all / plaza / inbox / groups; the library zone
    /// keeps per-group orders at its click sites by design
    /// and has no single wall order, so its selection runs
    /// in selection order), selected ids the wall no
    /// longer renders keep their selection order at the tail
    /// (the sequencing bar_view_target's wall arms use).
    fn wall_export_decks(&self) -> Vec<Value> {
        let targets = self.showroom.targets();
        if targets.is_empty() {
            return Vec::new();
        }
        let mut ordered: Vec<String> = Vec::new();
        for id in self.sr_wall_order() {
            if targets.contains(&id) && !ordered.contains(&id) {
                ordered.push(id);
            }
        }
        for id in &targets {
            if !ordered.contains(id) {
                ordered.push(id.clone());
            }
        }
        ordered
            .iter()
            .filter_map(|id| self.wall_export_deck_item(id))
            .collect()
    }

    /// Resolve one showroom wall selection id to the deck item
    /// the export chains consume: a real deck item when one
    /// carries the id; otherwise the merged wall's winning
    /// record is a share (inbox / groups), whose
    /// corresponding deck is its item_id — the export then
    /// addresses that deck (the local assembly misses, the
    /// server path serves it, or the file fails honestly in
    /// the batch summary).
    fn wall_export_deck_item(&self, sel_id: &str) -> Option<Value> {
        if let Some(item) = self.find_showroom_item(sel_id) {
            return Some(item);
        }
        let rec = self.sr_resolve_item(sel_id)?;
        let item_id = s(&rec, "item_id");
        if item_id.is_empty() {
            return None;
        }
        let mut item = rec;
        item["id"] = json!(item_id);
        Some(item)
    }

    /// Display-ordered index objects for the index
    /// overview's effective selection (user rulings
    /// 2026-12-02: #20 first, the #21 relationships face
    /// the same day): the overview's render order first
    /// (index_overview_display_order — the folder
    /// sections' order on #20, the filtered list order
    /// on #21), unrendered selected ids in selection
    /// order at the tail.
    fn wall_export_indexes(&self) -> Vec<Value> {
        let targets = match self.index.stack.top() {
            IndexFrame::Overview(ov) => ov.targets(),
            _ => return Vec::new(),
        };
        if targets.is_empty() {
            return Vec::new();
        }
        let mut ordered: Vec<String> = Vec::new();
        for id in self.index_overview_display_order() {
            if targets.contains(&id) && !ordered.contains(&id) {
                ordered.push(id);
            }
        }
        for id in &targets {
            if !ordered.contains(id) {
                ordered.push(id.clone());
            }
        }
        ordered
            .iter()
            .filter_map(|id| self.indexes.iter().find(|x| s(x, "id") == *id).cloned())
            .collect()
    }

    /// The PPTX bytes of one showroom deck, without the
    /// save dialog: export_showroom_pptx's production half
    /// (local assembly first, the server export as its
    /// fallback), for the wall batch exporter. The
    /// dialog-bearing original is unchanged.
    fn deck_pptx_bytes(&mut self, item: &Value) -> Result<Vec<u8>, String> {
        if let Some(local) = &self.local {
            match local.assemble_showroom_deck(&s(item, "id"), true) {
                Some(Ok((bytes, _))) => return Ok(bytes),
                Some(Err(e)) => {
                    eprintln!("[qimu] 本地组装稿件失败，回退服务端导出：{e}");
                }
                None => {}
            }
        }
        let v = self.call(
            "POST",
            &format!("/v1/showroom/{}/export", s(item, "id")),
            Some(json!({ "kind": "personal" })),
        )?;
        let data = v
            .get("data_base64")
            .and_then(|x| x.as_str())
            .ok_or_else(|| tr("服务端未返回导出数据").to_string())?;
        b64d(data)
    }

    /// The PDF bytes (slides form) of one showroom deck,
    /// without the save dialog: try_pdf_local's production
    /// half when the deck is local, the server's export-pdf
    /// otherwise — export_showroom_pdf's own two roads. A
    /// local TextLoss is an honest per-item failure here: a
    /// batch never raises the raster-fallback prompt
    /// mid-run.
    fn deck_pdf_bytes(&mut self, item: &Value) -> Result<Vec<u8>, String> {
        if let Some(local) = &self.local {
            match local.assemble_showroom_deck(&s(item, "id"), false) {
                Some(Ok((deck, _))) => {
                    return match local_render::export_pdf(&deck, "slides", None, true) {
                        Ok(bytes) => Ok(bytes),
                        Err(local_render::PdfFail::TextLoss { count, sample }) => {
                            Err(craft_i18n::fmt(
                                tr("{count} 个字没有覆盖字体（首个：{sample}）"),
                                &[
                                    ("count", &count.to_string()),
                                    ("sample", &sample),
                                ],
                            ))
                        }
                        Err(local_render::PdfFail::Other(e)) => Err(e),
                    };
                }
                Some(Err(e)) => {
                    eprintln!("[qimu] 本地组装稿件失败，回退服务端导出：{e}");
                }
                None => {}
            }
        }
        let v = self.call(
            "POST",
            &format!("/v1/showroom/{}/export-pdf", s(item, "id")),
            Some(json!({ "kind": "personal", "form": "slides" })),
        )?;
        let data = v
            .get("data_base64")
            .and_then(|x| x.as_str())
            .ok_or_else(|| tr("服务端未返回导出数据").to_string())?;
        b64d(data)
    }

    /// The assembled PPTX bytes of one index through the
    /// existing index export chain (export_index_file's
    /// call: the local dispatch assembles in-process for a
    /// local index), with the exported page count.
    fn index_pptx_bytes(
        &mut self,
        id: &str,
        branch: &str,
        include_notes: bool,
    ) -> Result<(Vec<u8>, i64), String> {
        let v = self.call_work(
            "POST",
            &format!("/v1/indexes/{id}/export"),
            Some(json!({
                "branch": branch,
                "kind": "personal",
                "include_notes": include_notes,
            })),
        )?;
        let data = v
            .get("data_base64")
            .and_then(|x| x.as_str())
            .ok_or_else(|| tr("服务端未返回导出数据").to_string())?;
        let bytes = b64d(data)?;
        Ok((
            bytes,
            v.get("page_count").and_then(|x| x.as_i64()).unwrap_or(0),
        ))
    }

    /// The PDF bytes of one index: its assembled deck fed
    /// to the in-process DeckCraft PDF renderer (the
    /// showroom local path's renderer — no index export-pdf
    /// route exists).
    fn index_pdf_bytes(
        &mut self,
        id: &str,
        branch: &str,
        include_notes: bool,
    ) -> Result<Vec<u8>, String> {
        let (deck, _) = self.index_pptx_bytes(id, branch, include_notes)?;
        match local_render::export_pdf(&deck, "slides", None, true) {
            Ok(bytes) => Ok(bytes),
            Err(local_render::PdfFail::TextLoss { count, sample }) => Err(craft_i18n::fmt(
                tr("{count} 个字没有覆盖字体（首个：{sample}）"),
                &[("count", &count.to_string()), ("sample", &sample)],
            )),
            Err(local_render::PdfFail::Other(e)) => Err(e),
        }
    }

    /// The content faces' export context (#30 / #31 / #105,
    /// user ruling 2026-12-02): which face's page selection
    /// the bar's export buttons would act on, in the same
    /// priority the view buttons follow — an open #105 light
    /// (Unit context) first, then the #31 unit frame, then
    /// the #30 wall's card selection. Cheap per frame: the
    /// full resolution (which may fetch a unit detail for the
    /// #105 whole-line case) runs only inside the click
    /// branches, in resolve_unit_export.
    fn unit_export_context(&self) -> Option<UnitExportCtx> {
        if let Some(Overlay::Light(l)) = self.overlays.last() {
            if matches!(l.ctx, LightCtx::Unit) && !l.unit_id.is_empty() {
                return Some(UnitExportCtx::Light);
            }
        }
        if self.page == Page::Content {
            match self.content.stack.top() {
                ContentFrame::Unit(st) => {
                    let has_pages = super::content_detail::unit_wall_shown_version(
                        st,
                        &self.lang_priority_codes(),
                    )
                    .map(|v| {
                            !super::content_detail::unit_page_targets(
                                st,
                                i(&v, "page_count").max(0) as usize,
                            )
                            .is_empty()
                        })
                        .unwrap_or(false);
                    if has_pages || super::content_detail::resolve_unit_bar_version(st).is_some() {
                        return Some(UnitExportCtx::Unit);
                    }
                }
                ContentFrame::Wall(w) => {
                    if !w.multi.is_empty() || w.selected.is_some() {
                        return Some(UnitExportCtx::Wall);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Resolve the export spec list + file stem for the
    /// context unit_export_context named. The three faces'
    /// selection reads:
    /// - #105 (a Unit light): the host unit frame's standing
    ///   page targets when the light stands over its own
    ///   frame on the frame's shown version; else the light's
    ///   single page when it is a single-page light; else the
    ///   whole language line the language priority order
    ///   reaches first among the block's renditions (its
    ///   shown version, all pages — user ruling 2026-12-02
    ///   22:40).
    /// - #31: the page wall's effective targets
    ///   (unit_page_targets) of the shown version; with no
    ///   page picked, the bar version whole
    ///   (resolve_unit_bar_version — a picked version card
    ///   exports its version, the standing resolution).
    /// - #30: the effectively selected cards (a
    ///   multi-selection in wall display order, else the
    ///   anchor card), each contributing its shown version
    ///   whole — the first rendition's latest, the wall
    ///   card's own payload resolution (unit_latest_version's
    ///   read), concatenated in that order into one file.
    fn resolve_unit_export(&mut self) -> Option<(Vec<UnitPagesSpec>, String)> {
        match self.unit_export_context()? {
            UnitExportCtx::Light => self.resolve_light_export(),
            UnitExportCtx::Unit => self.resolve_unit31_export(),
            UnitExportCtx::Wall => self.resolve_wall30_export(),
        }
    }

    fn resolve_light_export(&mut self) -> Option<(Vec<UnitPagesSpec>, String)> {
        let (unit_id, single, stage_version_id) = match self.overlays.last() {
            Some(Overlay::Light(l)) => (
                l.unit_id.clone(),
                if l.pages.len() == 1 {
                    l.pages
                        .first()
                        .map(|p| (s(&p.version, "id"), s(&p.version, "rendition_id"), p.slot))
                } else {
                    None
                },
                s(&l.version, "id"),
            ),
            _ => return None,
        };
        // The host frame's standing page selection, when the
        // light stands over its own block's #31 frame and the
        // frame's shown version is the version on stage.
        if self.page == Page::Content {
            if let ContentFrame::Unit(st) = self.content.stack.top() {
                if st.unit_id == unit_id {
                    if let Some(shown) = super::content_detail::unit_wall_shown_version(
                        st,
                        &self.lang_priority_codes(),
                    ) {
                        if s(&shown, "id") == stage_version_id {
                            let targets = super::content_detail::unit_page_targets(
                                st,
                                i(&shown, "page_count").max(0) as usize,
                            );
                            if !targets.is_empty() {
                                let name = st
                                    .detail
                                    .get("unit")
                                    .map(|u| s(u, "name"))
                                    .unwrap_or_default();
                                return Some((
                                    vec![UnitPagesSpec {
                                        unit_id: unit_id.clone(),
                                        rendition_id: s(&shown, "rendition_id"),
                                        version_id: s(&shown, "id"),
                                        slots: Some(targets),
                                    }],
                                    name,
                                ));
                            }
                        }
                    }
                }
            }
        }
        // A single-page light is a page the user picked to
        // look at: that page alone.
        if let Some((version_id, rendition_id, slot)) = single {
            let name = self
                .unit_detail_for_export(&unit_id)
                .and_then(|d| d.get("unit").map(|u| s(u, "name")))
                .unwrap_or_default();
            return Some((
                vec![UnitPagesSpec {
                    unit_id,
                    rendition_id,
                    version_id,
                    slots: Some(vec![slot]),
                }],
                name,
            ));
        }
        // No page picked: the whole language line the
        // priority order reaches first — the line's shown
        // version (row_shown_version: the working head, else
        // the in-use version, else the latest), all pages.
        let detail = self.unit_detail_for_export(&unit_id)?;
        let rows = super::content_detail::rendition_rows(&detail);
        let row = self.priority_line_row(&rows)?;
        let version =
            super::content_detail::row_shown_version(row, &self.lang_priority_codes())?;
        let name = detail.get("unit").map(|u| s(u, "name")).unwrap_or_default();
        Some((
            vec![UnitPagesSpec {
                unit_id,
                rendition_id: row.rendition_id.clone(),
                version_id: s(&version, "id"),
                slots: None,
            }],
            name,
        ))
    }

    /// The unit detail payload for an export resolution: the
    /// open #31 frame's own payload when it is this unit's
    /// frame (no round-trip), else a direct read —
    /// light_bind_data's channel.
    fn unit_detail_for_export(&mut self, unit_id: &str) -> Option<Value> {
        if self.page == Page::Content {
            if let ContentFrame::Unit(st) = self.content.stack.top() {
                if st.unit_id == unit_id {
                    return Some(st.detail.clone());
                }
            }
        }
        self.call_work("GET", &format!("/v1/units/{unit_id}"), None)
            .ok()
    }

    /// The rendition row the language priority order reaches
    /// first: the earliest code of the ordered
    /// content-language list (lang_priority_codes — the
    /// unified read port of the language priority discipline)
    /// that a row carries; no row on the list falls back to
    /// the lead row, resolve_unit_bar_version's own fallback.
    fn priority_line_row<'a>(
        &self,
        rows: &'a [super::content_detail::RendRow],
    ) -> Option<&'a super::content_detail::RendRow> {
        for code in self.lang_priority_codes() {
            if let Some(row) = rows
                .iter()
                .find(|r| super::content_detail::lang_code_of(&r.lang) == code)
            {
                return Some(row);
            }
        }
        rows.first()
    }

    fn resolve_unit31_export(&mut self) -> Option<(Vec<UnitPagesSpec>, String)> {
        let st = match self.content.stack.top() {
            ContentFrame::Unit(st) => st,
            _ => return None,
        };
        let name = st
            .detail
            .get("unit")
            .map(|u| s(u, "name"))
            .unwrap_or_default();
        if let Some(shown) =
            super::content_detail::unit_wall_shown_version(st, &self.lang_priority_codes())
        {
            let targets = super::content_detail::unit_page_targets(
                st,
                i(&shown, "page_count").max(0) as usize,
            );
            if !targets.is_empty() {
                return Some((
                    vec![UnitPagesSpec {
                        unit_id: st.unit_id.clone(),
                        rendition_id: s(&shown, "rendition_id"),
                        version_id: s(&shown, "id"),
                        slots: Some(targets),
                    }],
                    name,
                ));
            }
        }
        let (t, _non_latest) = super::content_detail::resolve_unit_bar_version(st)?;
        Some((
            vec![UnitPagesSpec {
                unit_id: st.unit_id.clone(),
                rendition_id: t.rendition_id.clone(),
                version_id: s(&t.version, "id"),
                slots: None,
            }],
            name,
        ))
    }

    fn resolve_wall30_export(&mut self) -> Option<(Vec<UnitPagesSpec>, String)> {
        let w = match self.content.stack.top() {
            ContentFrame::Wall(w) => w,
            _ => return None,
        };
        // The effective selection in wall display order —
        // bar_view_target's wall sequencing: rendered cards
        // in display order first, unrendered selected ids in
        // selection order at the tail; a lone anchor card is
        // the selection when no multi-selection stands.
        let mut ordered: Vec<String> = Vec::new();
        if w.multi.len() > 1 {
            for (uid, _, _) in &w.card_rects {
                if w.multi.contains(uid) && !ordered.contains(uid) {
                    ordered.push(uid.clone());
                }
            }
            for uid in &w.multi {
                if !ordered.contains(uid) {
                    ordered.push(uid.clone());
                }
            }
        } else if w.multi.len() == 1 {
            ordered.push(w.multi[0].clone());
        } else if let Some(uid) = &w.selected {
            ordered.push(uid.clone());
        }
        let mut specs = Vec::new();
        let mut names = Vec::new();
        for uid in &ordered {
            // The wall card's shown version: the wall-display
            // rendition's latest (language priority — the
            // rendition the card itself shows), with its
            // rendition beside it.
            let Some(item) = self
                .units
                .iter()
                .find(|x| x.get("unit").map(|u| s(u, "id")).as_deref() == Some(uid.as_str()))
            else {
                continue;
            };
            let Some(rends) = item.get("renditions").and_then(|r| r.as_array()) else {
                continue;
            };
            let Some(rend) =
                super::content::wall_display_rendition(&self.lang_priority_codes(), rends)
            else {
                continue;
            };
            let latest = rend.get("latest").cloned().unwrap_or(Value::Null);
            if !latest.is_object() || s(&latest, "id").is_empty() {
                continue;
            }
            let rendition_id = rend
                .get("rendition")
                .map(|r| s(r, "id"))
                .unwrap_or_default();
            names.push(item.get("unit").map(|u| s(u, "name")).unwrap_or_default());
            specs.push(UnitPagesSpec {
                unit_id: uid.clone(),
                rendition_id,
                version_id: s(&latest, "id"),
                slots: None,
            });
        }
        if specs.is_empty() {
            return None;
        }
        let stem = if specs.len() == 1 {
            names.into_iter().next().unwrap_or_default()
        } else {
            craft_i18n::fmt(tr("所选 {n} 个内容块"), &[("n", &specs.len().to_string())])
        };
        Some((specs, stem))
    }

    /// The PPTX bytes of a resolved page selection, with the
    /// exported page count: the local library assembles
    /// in-process first (assemble_unit_pages_deck — the index
    /// export's own funnel), the export-pages route is the
    /// fallback for a selection whose block is not in this
    /// library.
    fn unit_pages_pptx_bytes(&mut self, specs: &[UnitPagesSpec]) -> Result<(Vec<u8>, i64), String> {
        if let Some(local) = &self.local {
            match local.assemble_unit_pages_deck(specs) {
                Some(Ok(pair)) => return Ok(pair),
                Some(Err(e)) => {
                    eprintln!("[qimu] 本地组装选页稿件失败，回退导出通道：{e}");
                }
                None => {}
            }
        }
        let targets: Vec<Value> = specs
            .iter()
            .map(|sp| {
                json!({
                    "unit_id": sp.unit_id,
                    "rendition_id": sp.rendition_id,
                    "version_id": sp.version_id,
                    "slots": sp.slots,
                })
            })
            .collect();
        let v = self.call_work(
            "POST",
            "/v1/units/export-pages",
            Some(json!({
                "targets": targets,
                "kind": "personal",
                "include_notes": true,
            })),
        )?;
        let data = v
            .get("data_base64")
            .and_then(|x| x.as_str())
            .ok_or_else(|| tr("服务端未返回导出数据").to_string())?;
        let bytes = b64d(data)?;
        Ok((
            bytes,
            v.get("page_count").and_then(|x| x.as_i64()).unwrap_or(0),
        ))
    }

    /// 导出 PPTX for a resolved page selection (#30 / #31 /
    /// #105): export_showroom_pptx's write-point discipline
    /// (bytes first, the exportable gate on the exact bytes,
    /// then the save dialog) with the index bar flow's
    /// page-count message.
    fn export_unit_pages_pptx(&mut self, specs: &[UnitPagesSpec], stem: &str) {
        let (bytes, pages) = match self.unit_pages_pptx_bytes(specs) {
            Ok(pair) => pair,
            Err(e) => {
                self.msg = format!("导出失败：{e}");
                return;
            }
        };
        if let Err(e) = qimu_core::pptx::check_exportable(&bytes) {
            self.msg = format!("导出失败：{e}");
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{stem}.pptx"))
            .save_file()
        {
            self.msg = match std::fs::write(path, bytes) {
                Ok(()) => craft_i18n::fmt(
                    tr("已导出 {pages} 页（个人版）"),
                    &[("pages", &pages.to_string())],
                ),
                Err(e) => format!("导出失败：{e}"),
            };
        }
    }

    /// 导出 PDF for a resolved page selection: its assembled
    /// deck fed to the in-process renderer, the index bar PDF
    /// flow's shape — a TextLoss raises the same
    /// raster-fallback prompt (the deck bytes ride the
    /// ConfirmAction unchanged).
    fn export_unit_pages_pdf(&mut self, specs: &[UnitPagesSpec], stem: &str) {
        let (deck, _) = match self.unit_pages_pptx_bytes(specs) {
            Ok(pair) => pair,
            Err(e) => {
                self.msg = format!("导出 PDF 失败：{e}");
                return;
            }
        };
        match local_render::export_pdf(&deck, "slides", None, true) {
            Ok(bytes) => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(format!("{stem}.pdf"))
                    .save_file()
                {
                    self.msg = match std::fs::write(path, bytes) {
                        Ok(()) => tr("已保存").to_string(),
                        Err(e) => format!("保存 PDF 失败：{e}"),
                    };
                }
            }
            Err(local_render::PdfFail::TextLoss { count, sample }) => {
                self.overlays.push(Overlay::Confirm(ConfirmState {
                    title: tr("导出 PDF").into(),
                    body: craft_i18n::fmt(
                        tr("这份稿件有 {count} 个字没有覆盖字体（首个：{sample}），带文本层导出会让这些文字在 PDF 里丢失。改用纯图片导出可以继续：版面不变，但文字不可搜索、复制。"),
                        &[("count", &count.to_string()), ("sample", &sample)],
                    ),
                    confirm_label: tr("纯图片导出").into(),
                    danger: false,
                    action: ConfirmAction::PdfRasterFallback {
                        deck,
                        form: "slides".to_string(),
                        page: None,
                        stem: stem.to_string(),
                    },
                }));
            }
            Err(local_render::PdfFail::Other(e)) => {
                self.msg = format!("导出 PDF 失败：{e}");
            }
        }
    }

    /// 导出 PPTX for one index picked on the #20 overview
    /// (user ruling 2026-12-02): export_index_file's flow
    /// (save dialog, the index assembly chain, its message)
    /// addressed at an overview card — main branch, notes
    /// included, personal kind, the bar's standing export
    /// discipline. The detail page keeps export_index_file
    /// itself, untouched.
    fn export_index_bar_pptx(&mut self, id: &str, name: &str) {
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{name}.pptx"))
            .save_file()
        else {
            return;
        };
        self.msg = match self.index_pptx_bytes(id, "main", true) {
            Ok((bytes, pages)) => match std::fs::write(&path, bytes) {
                Ok(()) => craft_i18n::fmt(
                    tr("已导出 {pages} 页（个人版）"),
                    &[("pages", &pages.to_string())],
                ),
                Err(e) => format!("导出失败：{e}"),
            },
            Err(e) => format!("导出失败：{e}"),
        };
    }

    /// 导出 PDF for one index (a #20 overview card, or the
    /// open index on #20.1.1): assemble through the index
    /// chain, render in-process. A TextLoss raises the same
    /// raster-fallback prompt the deck PDF path raises —
    /// PdfRasterFallback carries raw deck bytes, so the
    /// index rides it unchanged.
    fn export_index_bar_pdf(&mut self, id: &str, branch: &str, include_notes: bool, name: &str) {
        let (deck, _) = match self.index_pptx_bytes(id, branch, include_notes) {
            Ok(pair) => pair,
            Err(e) => {
                self.msg = format!("导出 PDF 失败：{e}");
                return;
            }
        };
        match local_render::export_pdf(&deck, "slides", None, true) {
            Ok(bytes) => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(format!("{name}.pdf"))
                    .save_file()
                {
                    self.msg = match std::fs::write(path, bytes) {
                        Ok(()) => tr("已保存").to_string(),
                        Err(e) => format!("保存 PDF 失败：{e}"),
                    };
                }
            }
            Err(local_render::PdfFail::TextLoss { count, sample }) => {
                self.overlays.push(Overlay::Confirm(ConfirmState {
                    title: "导出 PDF".into(),
                    body: craft_i18n::fmt(
                        tr("这份索引有 {count} 个字没有覆盖字体（首个：{sample}），带文本层导出会让这些文字在 PDF 里丢失。改用纯图片导出可以继续：版面不变，但文字不可搜索、复制。"),
                        &[("count", &count.to_string()), ("sample", &sample)],
                    ),
                    confirm_label: "纯图片导出".into(),
                    danger: false,
                    action: ConfirmAction::PdfRasterFallback {
                        deck,
                        form: "slides".to_string(),
                        page: None,
                        stem: name.to_string(),
                    },
                }));
            }
            Err(local_render::PdfFail::Other(e)) => {
                self.msg = format!("导出 PDF 失败：{e}");
            }
        }
    }

    /// The wall-selection export behind the bar's two
    /// export buttons (user ruling 2026-12-02): one target
    /// runs the standing single-export flow (its own save
    /// dialog); several first pick ONE directory, then
    /// every target lands there under its own name —
    /// same-named files (already on disk, or earlier in
    /// this batch) take the dedupe suffix （2）, （3）, …
    /// the library's own reimport naming.
    fn wall_export(&mut self, items: Vec<WallExportItem>, kind: &'static str) {
        if self.export_batch.is_some() {
            return;
        }
        if items.len() == 1 {
            match (items.into_iter().next().unwrap(), kind) {
                (WallExportItem::Deck(item), "pptx") => self.export_showroom_pptx(&item),
                (WallExportItem::Deck(item), _) => {
                    self.export_showroom_pdf(&item, "slides", None)
                }
                (WallExportItem::Index { id, name }, "pptx") => {
                    self.export_index_bar_pptx(&id, &name)
                }
                (WallExportItem::Index { id, name }, _) => {
                    self.export_index_bar_pdf(&id, "main", true, &name)
                }
            }
            return;
        }
        let Some(dir) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        let ext = if kind == "pptx" { "pptx" } else { "pdf" };
        let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut queue: std::collections::VecDeque<(WallExportItem, std::path::PathBuf)> =
            std::collections::VecDeque::new();
        for item in items {
            let stem = sanitize_export_stem(&item.label());
            let mut file_name = format!("{stem}.{ext}");
            let mut n = 2;
            while used.contains(&file_name) || dir.join(&file_name).exists() {
                file_name = format!("{stem}（{n}）.{ext}");
                n += 1;
            }
            used.insert(file_name.clone());
            queue.push_back((item, dir.join(file_name)));
        }
        let total = queue.len();
        self.export_batch = Some(ExportBatch {
            kind,
            dir,
            queue,
            total,
            done: 0,
            failed: Vec::new(),
        });
    }

    /// One step of a running wall batch export: produce
    /// and write the next queued file, then report progress
    /// in the bar's message; the last step lands the
    /// summary (the success count, and every failure with
    /// its reason — one file's failure never stops the
    /// rest, user ruling 2026-12-02). Runs at the head of
    /// deckbar_actions, one item per frame.
    fn export_batch_step(&mut self) {
        let (kind, next) = match &mut self.export_batch {
            Some(batch) => (batch.kind, batch.queue.pop_front()),
            None => return,
        };
        let Some((item, dest)) = next else {
            return;
        };
        let label = item.label();
        let produced = match (&item, kind) {
            (WallExportItem::Deck(deck), "pptx") => self.deck_pptx_bytes(deck),
            (WallExportItem::Deck(deck), _) => self.deck_pdf_bytes(deck),
            (WallExportItem::Index { id, .. }, "pptx") => self
                .index_pptx_bytes(id, "main", true)
                .map(|(bytes, _)| bytes),
            (WallExportItem::Index { id, .. }, _) => self.index_pdf_bytes(id, "main", true),
        };
        let result = produced.and_then(|bytes| {
            std::fs::write(&dest, bytes).map_err(|e| format!("保存失败：{e}"))
        });
        let (done, total, finished) = {
            let batch = self.export_batch.as_mut().unwrap();
            batch.done += 1;
            if let Err(e) = result {
                batch.failed.push((label, e));
            }
            (batch.done, batch.total, batch.queue.is_empty())
        };
        if finished {
            let batch = self.export_batch.take().unwrap();
            let ok = batch.done - batch.failed.len();
            self.msg = if batch.failed.is_empty() {
                craft_i18n::fmt(
                    tr("已导出 {n} 份到「{dir}」"),
                    &[
                        ("n", &batch.total.to_string()),
                        ("dir", &batch.dir.display().to_string()),
                    ],
                )
            } else {
                let mut list = batch
                    .failed
                    .iter()
                    .take(3)
                    .map(|(label, reason)| format!("{label}：{reason}"))
                    .collect::<Vec<_>>()
                    .join("；");
                if batch.failed.len() > 3 {
                    list = format!("{list}；…");
                }
                craft_i18n::fmt(
                    tr("导出完成：成功 {ok} 份，失败 {fail} 份（{list}）"),
                    &[
                        ("ok", &ok.to_string()),
                        ("fail", &batch.failed.len().to_string()),
                        ("list", &list),
                    ],
                )
            };
        } else {
            self.msg = craft_i18n::fmt(
                tr("正在导出 {done}/{total}"),
                &[("done", &done.to_string()), ("total", &total.to_string())],
            );
        }
    }

    fn deckbar_actions(&mut self, ui: &mut egui::Ui) {
        // A running wall batch export advances one file per
        // frame before anything renders (see
        // export_batch_step).
        self.export_batch_step();
        ui.spacing_mut().item_spacing.x = 6.0;
        // Snapshot of the open deck, cloned out of the frame: the
        // handlers below need &mut self. The deck frame is
        // the thumbnails page (user ruling 2026-11-30: the
        // views are pages). The single-page preview is an
        // overlay (the #406 light), not a frame: the
        // snapshot reads the deck frame beneath it, whose
        // selected page the light keeps live. The 普通视图
        // (#216) and 讲稿 (#212) are slots over the deck
        // frame now (phases 4 and 2): the snapshot still
        // reads the deck frame, but the view buttons' lit
        // states no longer derive from it — they read the
        // one arbitration in lit_view above.
        let (item, pages, from, cached) = match self.showroom.stack.top() {
            SrFrame::Deck(st) => {
                let cache_key = format!("sr_{}", s(&st.item, "id"));
                let cached = self
                    .cache_entries
                    .iter()
                    .any(|e| s(e, "key") == cache_key);
                (
                    Some(st.item.clone()),
                    Some(st.pages.clone()),
                    st.selected_page.unwrap_or(0),
                    cached,
                )
            }
            _ => (None, None, 0, false),
        };
        let deck_open = item.is_some();
        // The same slot read for the pages and the position:
        // the deck frame's pages / selected page only fold
        // back when the view closes, so while the view is
        // up the bar reads the slot's live working pages and
        // reading position (the retired Normal frame arm's
        // snapshot, verbatim) when the slot's deck is the
        // snapshot's deck.
        let slot_matches = match (&self.view_slots.normal, &item) {
            (Some(st), Some(it)) => s(&st.item, "id") == s(it, "id"),
            _ => false,
        };
        let pages = if self.normal_here() && slot_matches {
            self.view_slots.normal.as_ref().map(|st| st.pages.clone())
        } else {
            pages
        };
        let from = if self.normal_here() && slot_matches {
            self.view_slots
                .normal
                .as_ref()
                .map(|st| st.selected_page)
                .unwrap_or(from)
        } else {
            from
        };
        // View target: the open deck first, then the card
        // selected on the current page (bar_view_target
        // carries the full resolution). Resolved twice: the
        // standing deck-first scope for the deck actions and
        // the not-yet-migrated view buttons, and the
        // page-scoped scope for the migrated slot buttons
        // (thumbnails in phase 1, notes in phase 2).
        let view_target = self.bar_view_target(&item, &pages, from, false);
        let page_view_target = self.bar_view_target(&item, &pages, from, true);
        let views_open = view_target.is_some();
        let unit_deck_view = self.top_unit_deck_view();
        // The native unit deck views live in the #101
        // detail body: their bar route applies only while
        // that body is the current frame. A wall selection
        // also resolves to a Unit view target, but it has no
        // detail body to switch — it keeps the unified
        // opener below.
        let unit_frame_top = self.page == Page::Content
            && matches!(self.content.stack.top(), ContentFrame::Unit(_));
        // The group-A lit view (缩略 / 备注 / 普通), from
        // the one arbitration: at most one of the three
        // buttons below is lit, and it is the view on
        // screen (ruling 2026-12-01 14:12).
        let lit = self.lit_view();
        // A show actually in progress, for the show
        // buttons' selected (triggered) states — split by
        // mode (ruling 2026-12-01 14:12: Play 102 and
        // Presenter 103 are their own group, lit on top of
        // whichever group-A view is lit, at most one of
        // them): the hosted DeckCraft show lives in the
        // show slot (view slots phase 3; while it runs it
        // owns the whole window, so the bar is not even
        // drawn then) and carries its start mode
        // (HostedShow::presenter); the built-in presenter
        // is an Overlay::Present on the overlay stack and
        // carries its speaker flag. External jumps
        // (DeckCraft app, PowerPoint) keep no live
        // in-client state, so they never light either
        // button. The #212 notes view is a slot
        // (view_slots.notes), not a show — deliberately not
        // counted here.
        let show_presenter = if let Some(show) = &self.view_slots.show {
            Some(show.presenter())
        } else {
            self.overlays.iter().find_map(|o| match o {
                Overlay::Present(p) => Some(p.speaker),
                _ => None,
            })
        };
        let presenting_play = show_presenter == Some(false);
        let presenting_presenter = show_presenter == Some(true);
        // Editor snapshot for sdBlockSave / sdBlockPublish: the
        // two buttons exist only while the page editor is the
        // topmost overlay (prototype: hidden outside the editing
        // state), lit by the editor's own dirty flag — they do
        // not follow the group's grey state.
        let (editing, edit_dirty) = match self.overlays.last() {
            Some(Overlay::PageEdit(pe)) => (true, pe.dirty()),
            _ => (false, false),
        };
        // PPT clipboard snapshot: the content wall's selection
        // drives copy / cut / combine / ungroup and the
        // clear-selection slot, the clipboard's own content
        // drives the two pastes. (The wall once had its own
        // selection strip; the 2026-11-25 consolidation ruling
        // removed it — this group is the one entry point.) The
        // wall target set: the ctrl-click multi set when
        // non-empty, else the anchor selection as a one-block
        // set. Copy targets, in order: the wall selection, the
        // open deck, a plaza-selected deck
        // (prototype: 演示厅复制选中整套稿的全部页).
        let (wall_targets, wall_multi): (Vec<String>, Vec<String>) = if self.page == Page::Content {
            match self.content.stack.top() {
                ContentFrame::Wall(w) => {
                    let targets = if !w.multi.is_empty() {
                        w.multi.clone()
                    } else if let Some(sel) = &w.selected {
                        vec![sel.clone()]
                    } else {
                        Vec::new()
                    };
                    (targets, w.multi.clone())
                }
                ContentFrame::Unit(st) => {
                    let targets = if st.unit_id.is_empty() {
                        Vec::new()
                    } else {
                        vec![st.unit_id.clone()]
                    };
                    (targets, Vec::new())
                }
            }
        } else {
            (Vec::new(), Vec::new())
        };
        // Index-detail entry selection (user ruling
        // 2026-11-27): while the index detail is the open
        // frame, its entry wall's effective selection is a
        // deck-bar target set of its own — the count, clear,
        // delete, cut and copy slots act on it.
        let entry_targets: Vec<usize> = if self.page == Page::Index {
            self.idx_entry_targets()
        } else {
            Vec::new()
        };
        // #31 page selection (the detail's two page faces —
        // the page wall and the version wall's working
        // card): while a unit detail is the open frame, its
        // page multi-selection is a deck-bar target set of
        // its own. Copy takes the SHOWN version's pages (the
        // page wall's working ?? latest); DELETE still
        // requires that version to be a draft / working one
        // (unit_page_cut_ok below), while CUT registration
        // accepts any shown version since the internalclip
        // fix (2026-12-02): the record names the version
        // as-is and every landing resolves the move's
        // source endpoint to the working draft first, so a
        // published version's pages move for real without
        // the sealed snapshot ever being rewritten.
        let (unit_page_targets, unit_page_shown, unit_page_editable) =
            self.unit_page_bar_ctx();
        let unit_page_cut_ok = !unit_page_targets.is_empty() && unit_page_editable;
        let unit_page_cut_reg_ok = !unit_page_targets.is_empty();
        // The two walls that gained the shared selection
        // model (user ruling 2026-11-30): the index
        // overview's and the showroom wall's multi sets —
        // the count and 清空选择 slots below read them.
        let ov_multi: Vec<String> = if self.page == Page::Index {
            match self.index.stack.top() {
                IndexFrame::Overview(ov) => ov.multi.clone(),
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let sr_multi: Vec<String> = if self.page == Page::Showroom {
            self.showroom.multi.clone()
        } else {
            Vec::new()
        };
        // The two pastes light when a paste gesture could
        // land (clipboard arbitration, user ruling
        // 2026-12-02 14:42 — superseding the dual-channel
        // separation's internal-only light): a standing
        // in-app fragment, OR host slides standing on the
        // system clipboard per the throttled user32
        // format/owner probe (clip_probe_external — the
        // same evidence paste_route routes on, cached for
        // a second, and consulted only while no fragment
        // stands). No COM probe feeds this judgment: the
        // retired rule COM-attached to the host every few
        // seconds just to light two buttons, stalling the
        // bar's render whenever the host was busy, and it
        // stays retired — the probe is user32 reads only.
        let has_clip = self.ppt_clip.is_some() || self.clip_probe_external();
        let can_combine = wall_multi.len() >= 2;
        // 解除组合 target: exactly one effective wall target
        // (the multi set, or the anchor selection as a one-block
        // set — the same target set copy/cut act on) whose
        // current version runs to more than one page. A
        // multi-selection of two or more, a single-page block,
        // or a block with no readable version all grey it.
        let ungroup_target: Option<String> = if matches!(self.content.stack.top(), ContentFrame::Wall(_))
            && wall_targets.len() == 1
        {
            let uid = wall_targets[0].clone();
            match self.unit_latest_page_count(&uid) {
                Some(n) if n > 1 => Some(uid),
                _ => None,
            }
        } else {
            None
        };
        let plaza_item: Option<Value> =
            if self.page == Page::Showroom
                && (self.showroom.zone == "plaza" || self.showroom.zone == "all")
            {
                self.showroom.selected_card.as_ref().and_then(|id| {
                    self.showroom_live
                        .iter()
                        .find(|it| s(it, "id") == *id)
                        .cloned()
                })
            } else {
                None
            };
        // sdInfo target (T5): the same finished-deck targets
        // the group acts on — the open deck first (with its
        // loaded page count), else the plaza-selected deck
        // (not loaded: no page count). No target, no light:
        // the button greys with the group, exactly as the
        // prototype's syncBarState rules sdInfo (lit only when
        // a viewable object exists).
        let info_target: Option<(Value, Option<usize>)> = match (&item, &pages) {
            (Some(it), Some(pgs)) => Some((
                it.clone(),
                if pgs.is_empty() { None } else { Some(pgs.len()) },
            )),
            _ => plaza_item.clone().map(|it| (it, None)),
        };
        let copy_deck: Option<Value> = item.clone().or(plaza_item);
        // sdShare target (user ruling 2026-11-30): a page
        // with a current whole object shares the whole when
        // nothing is selected and only the selection when
        // something is — the open deck (a picked page
        // shares that page alone), the open index (picked
        // entries share their pages alone), the open
        // content block (a picked page shares that page
        // alone). The walls have no whole: the showroom
        // wall shares the selected card's deck, the index
        // overview the selected index, the content wall
        // the selected blocks' pages in wall order — and
        // without a selection they grey out (share_label
        // below states why on hover). Pages with no
        // shareable object at all (主页 / 回收站 / 设置 /
        // 消息) stay grey.
        let share_target: Option<super::prototype_dialogs::ShareSubject> =
            if let Some(st) = self.view_slots.notes.as_ref().filter(|st| {
                st.home == self.page && st.host == NotesHost::Deck
            }) {
                // The notes view over a deck (the retired
                // Present frame's branch, slot era): the deck
                // is the current whole object and the view
                // carries no page selection — the whole deck
                // shares.
                Some(super::prototype_dialogs::ShareSubject::Item(st.item.clone()))
            } else if deck_open {
            let it = item.clone().unwrap();
            if self.normal_here()
                && self
                    .view_slots
                    .normal
                    .as_ref()
                    .is_some_and(|st| s(&st.item, "id") == s(&it, "id"))
            {
                // #216 is a slot now (phase 4): the picked
                // page is the slot's live reading position
                // over this deck (the retired Normal frame
                // arm's subject, verbatim).
                let st = self.view_slots.normal.as_ref().unwrap();
                match st.pages.get(st.selected_page) {
                    Some(pg) => Some(super::prototype_dialogs::ShareSubject::Pages {
                        title: format!("{} · 第 {} 页", s(&it, "title"), st.selected_page + 1),
                        meta: "演示稿所选页面 · 1 页".to_string(),
                        pages: vec![pg.clone()],
                        unit_id: None,
                    }),
                    None => Some(super::prototype_dialogs::ShareSubject::Item(it)),
                }
            } else {
                match self.showroom.stack.top() {
                    SrFrame::Deck(st) => match st.selected_page.and_then(|p| {
                        deck_display_pages(st).get(p).cloned().map(|pg| (p, pg))
                    }) {
                        Some((p, pg)) => Some(super::prototype_dialogs::ShareSubject::Pages {
                            title: format!("{} · 第 {} 页", s(&it, "title"), p + 1),
                            meta: "演示稿所选页面 · 1 页".to_string(),
                            pages: vec![pg],
                            unit_id: None,
                        }),
                        None => Some(super::prototype_dialogs::ShareSubject::Item(it)),
                    },
                    _ => Some(super::prototype_dialogs::ShareSubject::Item(it)),
                }
            }
        } else if self.page == Page::Showroom {
            self.showroom
                .selected_card
                .as_deref()
                .and_then(|id| self.find_showroom_item(id))
                .map(super::prototype_dialogs::ShareSubject::Item)
        } else if self.page == Page::Index {
            match self.index.stack.top() {
                IndexFrame::Overview(ov) => ov.selected.as_deref().and_then(|id| {
                    self.indexes
                        .iter()
                        .find(|index| s(index, "id") == id)
                        .map(|index| super::prototype_dialogs::ShareSubject::Index {
                            title: s(index, "name"),
                            meta: "整个索引".to_string(),
                            index_id: id.to_string(),
                            branch: "main".to_string(),
                        })
                }),
                IndexFrame::Detail(d) => {
                    let targets = d.entry_targets();
                    if targets.is_empty() {
                        Some(super::prototype_dialogs::ShareSubject::Index {
                            title: s(&d.detail["index"], "name"),
                            meta: "整个索引".to_string(),
                            index_id: d.index_id.clone(),
                            branch: if d.branch.is_empty() {
                                "main".to_string()
                            } else {
                                d.branch.clone()
                            },
                        })
                    } else {
                        let pages = detail_entry_pages(&d.detail, &targets);
                        if pages.is_empty() {
                            None
                        } else {
                            Some(super::prototype_dialogs::ShareSubject::Pages {
                                title: s(&d.detail["index"], "name"),
                                meta: format!(
                                    "所选 {} 个条目 · {} 页",
                                    targets.len(),
                                    pages.len()
                                ),
                                pages,
                                unit_id: None,
                            })
                        }
                    }
                }
                _ => None,
            }
        } else if self.page == Page::Content {
            match self.content.stack.top() {
                ContentFrame::Wall(w) => {
                    // The effective selection (the multi
                    // set, else the anchor as a one-block
                    // set — the copy/cut target rule),
                    // sequenced in WALL order: card_rects is
                    // rebuilt in display order every render;
                    // selected blocks the virtualized wall
                    // never built keep their selection order
                    // at the tail.
                    let wanted: Vec<String> = if !w.multi.is_empty() {
                        w.multi.clone()
                    } else if let Some(sel) = &w.selected {
                        vec![sel.clone()]
                    } else {
                        Vec::new()
                    };
                    let mut ordered: Vec<String> = Vec::new();
                    for (uid, _, _) in &w.card_rects {
                        if wanted.contains(uid) && !ordered.contains(uid) {
                            ordered.push(uid.clone());
                        }
                    }
                    for uid in &wanted {
                        if !ordered.contains(uid) {
                            ordered.push(uid.clone());
                        }
                    }
                    let mut pages: Vec<ShowroomPage> = Vec::new();
                    let mut blocks = 0usize;
                    for uid in &ordered {
                        if let Some(version) = self.unit_latest_version(uid) {
                            let vp = version_pages(&version);
                            if !vp.is_empty() {
                                blocks += 1;
                                pages.extend(vp);
                            }
                        }
                    }
                    if pages.is_empty() {
                        None
                    } else {
                        Some(super::prototype_dialogs::ShareSubject::Pages {
                            title: if ordered.len() == 1 {
                                self.unit_name(&ordered[0])
                            } else {
                                format!("所选 {blocks} 个内容块")
                            },
                            meta: format!("{} 页", pages.len()),
                            pages,
                            // A selection of exactly one block
                            // is that unit: the share dialog's
                            // server forms can share it by
                            // reference. A multi-block sequence
                            // has no single referent and rides
                            // the link form only.
                            unit_id: if ordered.len() == 1 {
                                Some(ordered[0].clone())
                            } else {
                                None
                            },
                        })
                    }
                }
                ContentFrame::Unit(st) => super::content_detail::resolve_unit_share(
                    st,
                    &self.lang_priority_codes(),
                )
                .map(
                    |(version, only_page, non_latest)| {
                        let name = st
                            .detail
                            .get("unit")
                            .map(|u| s(u, "name"))
                            .unwrap_or_default();
                        let unit_id = st
                            .detail
                            .get("unit")
                            .map(|u| s(u, "id"))
                            .unwrap_or_default();
                        let (title, meta) = match only_page {
                            Some(slot) => (
                                format!("{name} · 第 {} 页", slot + 1),
                                "所选页面 · 1 页".to_string(),
                            ),
                            None => {
                                let title = if non_latest {
                                    let ver_tag = if s(&version, "status") == "working"
                                        || s(&version, "semver").is_empty()
                                    {
                                        "草稿".to_string()
                                    } else {
                                        format!("v{}", s(&version, "semver"))
                                    };
                                    format!("{name} · {ver_tag}")
                                } else {
                                    name
                                };
                                (
                                    title,
                                    format!(
                                        "{} 页 · 当前版本",
                                        i(&version, "page_count").max(0)
                                    ),
                                )
                            }
                        };
                        super::prototype_dialogs::ShareSubject::Version {
                            title,
                            meta,
                            unit_id,
                            version,
                            only_page,
                        }
                    },
                ),
            }
        } else if self.page == Page::Products {
            match self.products.stack.top() {
                ProductsFrame::Detail(st) => {
                    let p = &st.detail["product"];
                    Some(super::prototype_dialogs::ShareSubject::Product {
                        title: s(p, "name"),
                        meta: "整个产品".to_string(),
                        product_id: s(p, "id"),
                    })
                }
                ProductsFrame::Wall => self
                    .products
                    .selected
                    .as_deref()
                    .and_then(|id| self.products.items.iter().find(|p| s(p, "id") == id))
                    .map(|p| super::prototype_dialogs::ShareSubject::Product {
                        title: s(p, "name"),
                        meta: "整个产品".to_string(),
                        product_id: s(p, "id"),
                    }),
            }
        } else {
            None
        };
        let share_label: &str = if share_target.is_some() {
            "分享给…"
        } else if self.page == Page::Showroom {
            "分享给…（先选中一份演示）"
        } else if self.page == Page::Index
            && matches!(self.index.stack.top(), IndexFrame::Overview(_))
        {
            "分享给…（先选中一个索引）"
        } else if self.page == Page::Index
            && matches!(self.index.stack.top(), IndexFrame::Detail(_))
        {
            "分享给…（所选条目尚无可分享的页面）"
        } else if self.page == Page::Content
            && matches!(self.content.stack.top(), ContentFrame::Wall(_))
        {
            "分享给…（先选中要分享的内容块）"
        } else if self.page == Page::Content {
            "分享给…（内容块尚无可分享的版本）"
        } else if self.page == Page::Products {
            "分享给…（先选中一个产品）"
        } else {
            "分享给…（当前页面没有可分享的内容）"
        };

        // External-open group （用 PowerPoint / WPS /
        // DeckCraft 打开, user ruling 2026-11-30): its own
        // separator group at the bar's left end (rendered
        // after sdShare below). The target is the
        // share_target above, cloned — the same
        // whole-or-selection resolution the share button
        // acts on, so the three doors never disagree about
        // what would open. A button lights only when BOTH
        // conditions hold: the application was detected at
        // startup (the ext_apps cache) and a target exists.
        // The hover label states the failing condition —
        // 未检测到 names the missing application, otherwise
        // the no-target reason, phrased for opening (the
        // share label's per-page reasons, reworded).
        let ext_target = share_target.clone();
        let ext_no_target: &str = if self.page == Page::Showroom {
            "先选中一份演示"
        } else if self.page == Page::Index
            && matches!(self.index.stack.top(), IndexFrame::Overview(_))
        {
            "先选中一个索引"
        } else if self.page == Page::Index
            && matches!(self.index.stack.top(), IndexFrame::Detail(_))
        {
            "所选条目尚无可打开的页面"
        } else if self.page == Page::Content
            && matches!(self.content.stack.top(), ContentFrame::Wall(_))
        {
            "先选中要打开的内容块"
        } else if self.page == Page::Content {
            "内容块尚无可打开的版本"
        } else if self.page == Page::Products {
            "先选中一个产品"
        } else {
            "当前页面没有可打开的内容"
        };
        let ext_open_state = |present: bool, name: &str| -> (String, bool) {
            if !present {
                (format!("用 {name} 打开（未检测到 {name}）"), false)
            } else if ext_target.is_none() {
                (format!("用 {name} 打开（{ext_no_target}）"), false)
            } else {
                (format!("用 {name} 打开"), true)
            }
        };
        let (ppt_label, ppt_enabled) =
            ext_open_state(self.ext_apps.powerpoint.is_some(), "PowerPoint");
        let (wps_label, wps_enabled) = ext_open_state(self.ext_apps.wps.is_some(), "WPS");
        let (dc_label, dc_enabled) =
            ext_open_state(self.ext_apps.deckcraft.is_some(), "DeckCraft");
        // sdClose — the global back button. It keeps its own
        // availability and never follows the group's grey state.
        // Its glyph is the redrawn back arrow in the theme
        // accent (user ruling 2026-11-26, this button only —
        // tool_accent); availability, label and action are the
        // plain tool button's.
        let back_label = self.deckbar_back_label();
        if ChromeIcons
            .tool_accent(
                ui,
                ChromeIcon::Back,
                back_label.unwrap_or("返回上一层"),
                back_label.is_some(),
                false,
                true,
            )
            .clicked()
        {
            self.deckbar_back();
        }
        if self.page == Page::Content && self.content_light_open() {
            if ChromeIcons
                .tool(ui, ChromeIcon::Doc, "编辑这一页", true, false, true)
                .clicked()
            {
                self.open_light_editor();
            }
        }
        tool_vsep(ui);
        // sdPresent — the show slot's entry (view slots
        // phase 3): Play and Presenter share the one show
        // slot, opened via open_show_view on the page-scoped
        // target — a deck chain left open on the showroom
        // stack no longer hijacks the show onto that deck
        // (the deck-first target and the unified-opener
        // route both retired for these two buttons). The
        // doors under the entry are fenced for show modes:
        // in-process hosted only, no 「放映打开方式」 read,
        // no external jump. Their selected (accent-filled)
        // states follow the three-state rule's triggered
        // state, split by mode (presenting_play /
        // presenting_presenter above): each is lit only
        // while a show is actually in progress in its own
        // mode — Play used to be hard-wired true as an
        // "accent main button", which read as triggered on
        // every page, and Presenter's was a constant false,
        // so a presenter show lit Play instead of it
        // (ruling 2026-12-01 14:12).
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Play,
                "开始演示",
                page_view_target.is_some(),
                presenting_play,
                true,
            )
            .clicked()
        {
            if let Some(target) = &page_view_target {
                self.open_show_view(ui, target, DcMode::Play);
            }
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Presenter,
                "演示者视图",
                page_view_target.is_some(),
                presenting_presenter,
                true,
            )
            .clicked()
        {
            if let Some(target) = &page_view_target {
                self.open_show_view(ui, target, DcMode::Presenter);
            }
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Notes,
                "备注视图",
                page_view_target.is_some(),
                lit == Some(ViewKind::Notes),
                true,
            )
            .clicked()
        {
            if unit_frame_top {
                // A content block's notes view is native to
                // the #101 detail body (the hosted show
                // refuses editor views and the embedded
                // editor has no notes entry — see
                // content_detail::open_unit_deck_view). It
                // stays a page-local form (user ruling
                // 2026-12-01 00:30): unified with #212 in
                // implementation and shape, never a slot
                // occupant.
                // From the #105 light over this frame the
                // switch must land visibly: the light closes
                // first (an open note editor on it commits
                // on the way out), or the face flips under
                // the light and the click reads as dead.
                self.close_light();
                self.open_unit_deck_view(UnitDeckView::Notes);
            } else if let Some(target) = &page_view_target {
                // The notes view is a view slot now (view
                // slots phase 2): the unified opener, fed
                // with the page-scoped target — a deck chain
                // left open on the showroom stack no longer
                // swallows this click or hijacks it onto the
                // deck (the deck_chain_switch route and the
                // deck-first target both retired for this
                // button), the index side gets its native
                // entry at last, and no context routes the
                // button through the hosted / external chain
                // (the five views never jump out, user
                // ruling 2026-12-01).
                // A light open over the host page closes as
                // part of the switch: the slot installs
                // either way, but left open the light is
                // what the notes body renders instead of
                // the rows, and the switch never shows.
                self.close_light();
                self.open_view(ui, ViewKind::Notes, target);
            }
        }
        // sdThumbs selected: read from the one arbitration
        // (lit_view) like the other two group-A buttons —
        // the snapshot comparison this replaces defaulted
        // to Thumbnails on every non-Deck frame and lit
        // the button almost everywhere, and each button
        // computing its own predicate let two light at
        // once. The #406 light is an overlay over that
        // page, not a page of its own: with the light open
        // the deck beneath still shows thumbnails, and
        // clicking the button closes the light back to it
        // (deck_chain_switch's close-first).
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Thumbs,
                "缩略视图",
                page_view_target.is_some(),
                lit == Some(ViewKind::Thumbnails),
                true,
            )
            .clicked()
        {
            if unit_frame_top {
                // A content block's thumbnails view is
                // native to the #101 detail body (same
                // disposition as the notes view above).
                // From the #105 light over this frame, the
                // light closes first (same disposition as
                // the notes view above).
                self.close_light();
                self.open_unit_deck_view(UnitDeckView::Thumbnails);
            } else if let Some(target) = &page_view_target {
                // The thumbnails view is a view slot now
                // (view slots phase 1): the unified opener,
                // fed with the page-scoped target — a deck
                // chain left open on the showroom stack no
                // longer swallows this click or hijacks it
                // onto the deck (the deck_chain_switch route
                // and the deck-first target both retired for
                // this button).
                // A light open over the host page closes as
                // part of the switch — the close-first the
                // selected-state comment above this button
                // describes: left open, the thumbnails body
                // renders the light instead of the wall and
                // the deck arm below returns onto a screen
                // that never changed.
                self.close_light();
                self.open_view(ui, ViewKind::Thumbnails, target);
            }
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Reading,
                "普通视图",
                page_view_target.is_some() || self.normal_here(),
                lit == Some(ViewKind::Normal),
                true,
            )
            .clicked()
        {
            if let Some(target) = &page_view_target {
                // The normal view and the content block's
                // view are view slots now (phase 4): the
                // unified opener, fed with the page-scoped
                // target — a deck chain left open on the
                // showroom stack no longer swallows this
                // click or hijacks it onto the deck (the
                // deck_chain_switch route and the deck-first
                // target both retired for this button), and
                // no route here is hosted or jumps externally
                // (ruling 2026-12-01 00:43).
                // A light open over the host page closes as
                // part of the switch: the normal body renders
                // an open light instead of the view, and the
                // opener's same-deck early return never
                // reached the one close (close_deck_light)
                // the rebuild path had. The unit arm below
                // reopens the light as its own landing —
                // from inside #105 that click restates the
                // landing, at the page the light's paging
                // wrote back to the host frame.
                self.close_light();
                match target {
                    BarViewTarget::Unit { .. } => {
                        // The content block's landing: the
                        // 31.1 unit view is abolished (ruling
                        // 2026-12-01 13:36) — the dispatch
                        // below lands on the 大图预览 105 over
                        // the target's version at its page
                        // (open_unit_view's reroute). The
                        // folds stay as they were for the view:
                        // any native deck view returns to the
                        // detail face first (the notes view
                        // commits on the way out), and a
                        // sequence thumbnails view over the
                        // wall folds away on the same switch.
                        self.view_slots.thumbnails = None;
                        self.close_top_unit_deck_view();
                        self.open_view(ui, ViewKind::UnitView, target);
                    }
                    _ => self.open_view(ui, ViewKind::Normal, target),
                }
            }
        }
        tool_vsep(ui);
        // 导出 PDF / 导出 PPTX (user ruling 2026-12-02):
        // three contexts, in priority order — the page's own
        // context outranks the standing deck snapshot, so a
        // deck chain left open on the showroom stack cannot
        // hijack another page's export (the page-scoped
        // discipline the view buttons already follow).
        //   1. #20.1.1 (the index detail's entry wall): the
        //      open index, whole — PPTX through the detail's
        //      own export_index_file, PDF through the index
        //      chain plus the in-process renderer.
        //   2. The showroom walls (#10–#14, every zone) /
        //      the index overview (#20 and the #21
        //      relationships face): the wall's selection —
        //      one card exports its one file, several
        //      export one file each in wall display order
        //      (wall_export).
        //   3. Everywhere else: the open deck, as before.
        // A running batch greys both buttons and names
        // itself on the working kind's button.
        let detail_index: Option<(Value, String, String, bool, String)> =
            if self.page == Page::Index {
                match self.index.stack.top() {
                    IndexFrame::Detail(d)
                        if d.view == IndexDetailView::Wall
                            && d.snapshot.is_none()
                            && d.compare.is_none() =>
                    {
                        let index = d.detail.get("index").cloned().unwrap_or_default();
                        let mut name = s(&index, "name");
                        if name.is_empty() {
                            name = self
                                .indexes
                                .iter()
                                .find(|x| s(x, "id") == d.index_id)
                                .map(|x| s(x, "name"))
                                .unwrap_or_default();
                        }
                        Some((
                            index,
                            d.index_id.clone(),
                            d.branch.clone(),
                            d.include_notes,
                            name,
                        ))
                    }
                    _ => None,
                }
            } else {
                None
            };
        // Selection export (#30 / #31 / #105, user ruling
        // 2026-12-02): the content faces' own context,
        // resolved BEFORE the three standing contexts below —
        // an open #105 light, a #31 frame or a #30 selection
        // is the page the user is on, and its pages must
        // never be exported as the standing deck snapshot's
        // (the page-scoped discipline the view buttons
        // follow). Only the cheap context is named here; the
        // full resolution runs inside the click branches.
        let unit_ctx = self.unit_export_context();
        // On the index overview the export set is NOT
        // computed per frame (drag-lag fix): the full
        // wall_export_indexes walk — targets resolved
        // against the display order — runs only inside
        // the click branches below, when an export was
        // actually asked for. Availability reads the
        // overview's targets directly: non-empty targets
        // light the buttons. (Corner: targets whose ids
        // have all gone stale light the buttons and the
        // click then exports nothing, where the per-frame
        // computation used to keep them dark — the click
        // guards on the computed set being non-empty.)
        let index_wall = detail_index.is_none()
            && self.page == Page::Index
            && matches!(self.index.stack.top(), IndexFrame::Overview(_));
        let index_wall_has_targets = index_wall
            && match self.index.stack.top() {
                IndexFrame::Overview(ov) => !ov.targets().is_empty(),
                _ => false,
            };
        let wall_items: Vec<WallExportItem> = if detail_index.is_some() {
            Vec::new()
        } else if self.page == Page::Showroom
            && matches!(self.showroom.stack.top(), SrFrame::Wall)
        {
            self.wall_export_decks()
                .into_iter()
                .map(WallExportItem::Deck)
                .collect()
        } else {
            Vec::new()
        };
        let export_enabled = self.export_batch.is_none()
            && (deck_open
                || !wall_items.is_empty()
                || detail_index.is_some()
                || index_wall_has_targets
                || unit_ctx.is_some());
        let pdf_label = if matches!(&self.export_batch, Some(b) if b.kind == "pdf") {
            "导出中…"
        } else {
            "导出 PDF"
        };
        let pptx_label = if matches!(&self.export_batch, Some(b) if b.kind == "pptx") {
            "导出中…"
        } else {
            "导出 PPTX"
        };
        if ChromeIcons
            .tool(ui, ChromeIcon::Pdf, pdf_label, export_enabled, false, true)
            .clicked()
        {
            if unit_ctx.is_some() {
                if let Some((specs, stem)) = self.resolve_unit_export() {
                    self.export_unit_pages_pdf(&specs, &stem);
                }
            } else if let Some((_, id, branch, include_notes, name)) = &detail_index {
                let (id, branch, name) = (id.clone(), branch.clone(), name.clone());
                self.export_index_bar_pdf(&id, &branch, *include_notes, &name);
            } else if index_wall {
                let items: Vec<WallExportItem> = self
                    .wall_export_indexes()
                    .into_iter()
                    .map(|index| WallExportItem::Index {
                        id: s(&index, "id"),
                        name: s(&index, "name"),
                    })
                    .collect();
                if !items.is_empty() {
                    self.wall_export(items, "pdf");
                }
            } else if !wall_items.is_empty() {
                self.wall_export(wall_items.clone(), "pdf");
            } else {
                let item = item.clone().unwrap();
                self.export_showroom_pdf(&item, "slides", None);
            }
        }
        if ChromeIcons
            .tool(ui, ChromeIcon::Export, pptx_label, export_enabled, false, true)
            .clicked()
        {
            if unit_ctx.is_some() {
                if let Some((specs, stem)) = self.resolve_unit_export() {
                    self.export_unit_pages_pptx(&specs, &stem);
                }
            } else if let Some((index, _, _, _, _)) = &detail_index {
                let index = index.clone();
                self.export_index_file(&index, "personal");
            } else if index_wall {
                let items: Vec<WallExportItem> = self
                    .wall_export_indexes()
                    .into_iter()
                    .map(|index| WallExportItem::Index {
                        id: s(&index, "id"),
                        name: s(&index, "name"),
                    })
                    .collect();
                if !items.is_empty() {
                    self.wall_export(items, "pptx");
                }
            } else if !wall_items.is_empty() {
                self.wall_export(wall_items, "pptx");
            } else {
                let item = item.clone().unwrap();
                self.export_showroom_pptx(&item);
            }
        }
        tool_vsep(ui);
        if editing {
            // sdBlockPublish — the editor's save plus the
            // publish half (deckbar_publish_block): when the
            // saved block feeds exactly one local index whose
            // published entries resolve it to the version the
            // save just produced, that index is submitted
            // through the P3 chain. Lit by the same dirty flag
            // as sdBlockSave (the editor snapshot above): the
            // button is the save+publish combo, and
            // re-publishing an already-saved version stays with
            // the index detail's push dialog.
            if ChromeIcons
                .tool(
                    ui,
                    ChromeIcon::BlockPublish,
                    "保存并申请公开",
                    edit_dirty,
                    false,
                    true,
                )
                .clicked()
            {
                self.deckbar_publish_block();
            }
            // sdBlockSave — 覆盖保存 (106 full editor): the
            // overwrite landing (App::land_overwrite) driven
            // from the bar; the guest editor's own Save arrives
            // through the host-save queue into the same landing.
            if ChromeIcons
                .tool(
                    ui,
                    ChromeIcon::BlockSave,
                    "覆盖保存",
                    edit_dirty,
                    false,
                    true,
                )
                .clicked()
            {
                self.deckbar_save_block();
            }
            // 另存为新版本… — opens the editor's save-as strip
            // (the §8 bump segment + note, drawn by page_edit_ui);
            // the strip's 发布新版本 runs App::land_save_as.
            if ChromeIcons
                .tool(
                    ui,
                    ChromeIcon::Publish,
                    "另存为新版本…",
                    edit_dirty,
                    false,
                    true,
                )
                .clicked()
            {
                if let Some(Overlay::PageEdit(pe)) = self.overlays.last_mut() {
                    if pe.readonly {
                        self.msg = tr("只读打开：修改不会保存").into();
                    } else {
                        pe.save_as_open = !pe.save_as_open;
                    }
                }
            }
        }
        // The selection / PPT-clipboard group (2026-11-25
        // consolidation ruling): the content wall's own
        // selection strip is gone — this group is the only
        // entry for clear-selection, delete, the two
        // combines, ungroup, cut / copy and the two pastes,
        // all calling the same clip_* methods the strip
        // called. (The selection count itself moved to the
        // bar's left end, beside the page-number chip —
        // user ruling 2026-11-30; see page_footer.)
        // Availability follows the prototype's syncBarState
        // table, adapted to the
        // client's clipboard: the pastes light while the
        // in-app clipboard holds pages (see has_clip above),
        // copy lights on any copy
        // target (it does not follow a group grey-out), cut
        // is wall-only (a showroom deck is not your source),
        // the combines need a wall multi-selection of two or
        // more, ungroup needs exactly one multi-page target.
        // Cut and the combines clear the multi set afterwards.
        // The bar lays out right-to-left, so the slots are
        // added in reverse of their reading order — read
        // visually (left to right) the group is: 清空选择 ·
        // 删除 · 组合为内容块 · 组合为索引 · 解除组合 ·
        // 剪切 · 复制 · 整组成块 · 逐页成块.
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::PasteSplit,
                "逐页成块：剪贴板每页各成一个内容块",
                has_clip,
                false,
                true,
            )
            .clicked()
        {
            // Paste log (pastefix2b): the click itself, with
            // the surface and the light-up source. This is
            // the line whose ABSENCE in a reproduction
            // proves the press never reached this handler —
            // an overlay ate it, or the press turned into a
            // drag before release — read against clip_paste's
            // own entry line, which follows immediately.
            paste_log(
                "button",
                &format!(
                    "PasteSplit clicked page={} frame={} has_clip={has_clip} src={}",
                    self.page.label(),
                    self.paste_click_frame(),
                    if self.ppt_clip.is_some() { "in-app" } else { "host" },
                ),
            );
            self.clip_paste(true);
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::PasteGroup,
                "整组成块：剪贴板各页合为一个多页组块",
                has_clip,
                false,
                true,
            )
            .clicked()
        {
            // Paste log (pastefix2b): same seat as the
            // PasteSplit click line above.
            paste_log(
                "button",
                &format!(
                    "PasteGroup clicked page={} frame={} has_clip={has_clip} src={}",
                    self.page.label(),
                    self.paste_click_frame(),
                    if self.ppt_clip.is_some() { "in-app" } else { "host" },
                ),
            );
            self.clip_paste(false);
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::CopyPpt,
                "复制到 PPT 剪贴板",
                !wall_targets.is_empty()
                    || copy_deck.is_some()
                    || !entry_targets.is_empty()
                    || !unit_page_targets.is_empty(),
                false,
                true,
            )
            .clicked()
        {
            if !entry_targets.is_empty() {
                self.clip_copy_entries(&entry_targets, false);
            } else if !unit_page_targets.is_empty() {
                // #31 page copy: the shown version's picked
                // pages land on the clipboard. Any version
                // serves — copying OUT of a published
                // snapshot is a read; draft governance is
                // untouched.
                if let Some(shown) = &unit_page_shown {
                    let vid = s(shown, "id");
                    let (uid, source) = match self.content.stack.top() {
                        ContentFrame::Unit(st) => {
                            (st.unit_id.clone(), self.unit_name(&st.unit_id))
                        }
                        _ => (String::new(), String::new()),
                    };
                    self.clip_copy_pages(&uid, &vid, &unit_page_targets, &source);
                }
            } else if !wall_targets.is_empty() {
                self.clip_copy_units(&wall_targets, false);
            } else if let Some(deck) = &copy_deck {
                self.clip_copy_deck(deck);
            }
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Cut,
                "剪切到 PPT 剪贴板",
                !wall_targets.is_empty() || !entry_targets.is_empty() || unit_page_cut_reg_ok,
                false,
                true,
            )
            .clicked()
        {
            if !unit_page_targets.is_empty() {
                // #31 page cut: REGISTERS the deferred cut
                // and stores the fragment; the pages stay
                // where they are (ghost-washed on both page
                // faces) and the selection stands — the move
                // itself lands when a paste consumes the
                // record (phase 3). Any shown version may be
                // the source since the internalclip fix
                // (2026-12-02): for a published version the
                // record names it as-is, and every landing
                // resolves the move's source endpoint to its
                // working draft first (move_editable_endpoint
                // seeds it) — the sealed snapshot itself is
                // never rewritten; its pages leave through
                // the draft.
                let (uid, vid) = match self.content.stack.top() {
                    ContentFrame::Unit(st) => (
                        st.unit_id.clone(),
                        unit_page_shown
                            .as_ref()
                            .map(|v| s(v, "id"))
                            .unwrap_or_default(),
                    ),
                    _ => (String::new(), String::new()),
                };
                self.clip_register_pending_cut(&uid, &vid, &unit_page_targets);
            } else if !entry_targets.is_empty() {
                // Entry cut: the fragment lands in the
                // clipboard first, then the entries leave the
                // source index (clip_copy_entries commits the
                // removal). Selection clears on full success,
                // the same audit-N3 rule as the wall cut below.
                if self.clip_copy_entries(&entry_targets, true) {
                    if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
                        d.entry_anchor = None;
                        d.entry_sel.clear();
                    }
                }
            } else if self.clip_copy_units(&wall_targets, true) {
                // Same #406 class as the delete arms: cutting
                // the open block out from under its light flags
                // the frame closed — take the light down first
                // so the flag is consumed next frame.
                if matches!(self.content.stack.top(), ContentFrame::Unit(_)) {
                    self.overlays
                        .retain(|o| !matches!(o, Overlay::Light(_)));
                }
                match self.content.stack.top_mut() {
                    ContentFrame::Wall(w) => {
                        w.multi.clear();
                    }
                    ContentFrame::Unit(st) => {
                        st.closed = true;
                    }
                }
            }
        }
        // 解除组合 — the inverse of 组合为内容块, sitting
        // right beside the two combine slots: the one
        // selected multi-page block is split back into
        // single-page blocks in its own folder and the
        // original goes to the recycle bin (App::clip_ungroup_unit).
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Split,
                "解除组合：将多页内容块拆为单页块",
                ungroup_target.is_some(),
                false,
                true,
            )
            .clicked()
        {
            if let Some(uid) = ungroup_target.clone() {
                if self.clip_ungroup_unit(&uid) {
                    if let ContentFrame::Wall(w) = self.content.stack.top_mut() {
                        w.multi.clear();
                        if w.selected.as_deref() == Some(uid.as_str()) {
                            w.selected = None;
                        }
                    }
                }
            }
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::NewIndex,
                "组合为索引：将选中的多个内容块组合为一个新索引",
                can_combine,
                false,
                true,
            )
            .clicked()
        {
            if self.clip_combine_index(&wall_multi) {
                if let ContentFrame::Wall(w) = self.content.stack.top_mut() {
                    w.multi.clear();
                }
            }
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Combine,
                "组合为内容块：将选中的多个内容块组合为一个新内容块",
                can_combine,
                false,
                true,
            )
            .clicked()
        {
            if self.clip_combine_units(&wall_multi) {
                if let ContentFrame::Wall(w) = self.content.stack.top_mut() {
                    w.multi.clear();
                }
            }
        }
        // sdDel — wired on every page (user ruling 2026-11-25):
        // whatever object the current context has selected is
        // the target — a showroom entry (open deck or plaza
        // card), an index (open detail or overview selection),
        // wall blocks (单页 and 内容块 alike), or, in the open
        // block's detail, the clicked history version when one
        // is selected and the block itself otherwise. It greys
        // only where nothing is selected — the one objectively
        // unexecutable state. One routing exception (user
        // ruling 2026-11-27): in the showroom 「我的」 zone a
        // selected library bookmark makes this same button
        // un-bookmark instead of trash — the tip below names
        // that, so the shared icon never reads as deleting
        // someone else's deck.
        let del_targets = self.deckbar_delete_targets();
        // An open index detail with entries selected deletes
        // the ENTRIES (they leave the index through a commit;
        // the blocks stay in the library) — it takes precedence
        // over the frame's index-level target. An open block
        // detail with pages selected deletes the PAGES the
        // same way (they leave the shown working version; the
        // block stays in the library), ahead of the frame's
        // block-level target (user ruling 2026-12-01).
        let (del_tip, del_enabled) = if !entry_targets.is_empty() {
            (
                format!("删除选中的 {} 个条目", entry_targets.len()),
                true,
            )
        } else if !unit_page_targets.is_empty() {
            (
                format!("删除选中的 {} 页", unit_page_targets.len()),
                true,
            )
        } else {
            (
                match del_targets.len() {
                    0 => "删除".to_string(),
                    // A library target un-bookmarks, it does
                    // not delete the deck: the tip says so
                    // verbatim.
                    1 if del_targets[0].kind == "library" => {
                        format!("移出我的库「{}」", del_targets[0].label)
                    }
                    1 => format!("删除「{}」", del_targets[0].label),
                    n => format!("删除选中的 {n} 项"),
                },
                !del_targets.is_empty(),
            )
        };
        if ChromeIcons
            .tool(ui, ChromeIcon::Trash, &del_tip, del_enabled, false, true)
            .clicked()
        {
            if !entry_targets.is_empty() {
                self.idx_remove_selected_entries();
            } else if !unit_page_targets.is_empty() {
                // #31 page delete: only a draft / working shown
                // version gives its pages up here — published
                // history is a snapshot, and its pages leave
                // only through a draft, so with a published
                // selection the button explains instead of
                // falling through to the whole-block delete
                // (the cut slot's discipline, and the very
                // mis-touch the 2026-12-01 ruling removes). On
                // success the selection clears: the slots
                // behind the delete now address other pages.
                if unit_page_cut_ok {
                    let (uid, vid) = match self.content.stack.top() {
                        ContentFrame::Unit(st) => (
                            st.unit_id.clone(),
                            unit_page_shown
                                .as_ref()
                                .map(|v| s(v, "id"))
                                .unwrap_or_default(),
                        ),
                        _ => (String::new(), String::new()),
                    };
                    if self.clip_delete_working_pages(&uid, &vid, &unit_page_targets) {
                        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                            st.page_anchor = None;
                            st.page_sel.clear();
                        }
                    }
                } else {
                    self.say("已发布版本的页面不能删除（请在草稿中操作）");
                }
            } else {
                self.deckbar_delete_selection(del_targets);
            }
        }
        // 清空选择 — directly in front of 删除 (added after it
        // in this right-to-left layout): drops the wall's
        // multi-selection only; no data is touched. Grey
        // while nothing is multi-selected. (The overview
        // and showroom arms drop the anchor with the set —
        // on those walls the anchor alone drives delete /
        // views, so leaving it would keep a selection the
        // user just cleared.)
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Refresh,
                "清空选择",
                !wall_multi.is_empty()
                    || !entry_targets.is_empty()
                    || !ov_multi.is_empty()
                    || !sr_multi.is_empty()
                    || !unit_page_targets.is_empty(),
                false,
                true,
            )
            .clicked()
        {
            if let ContentFrame::Wall(w) = self.content.stack.top_mut() {
                w.multi.clear();
            }
            if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                st.page_anchor = None;
                st.page_sel.clear();
            }
            if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
                d.entry_anchor = None;
                d.entry_sel.clear();
            }
            if let IndexFrame::Overview(ov) = self.index.stack.top_mut() {
                ov.selected = None;
                ov.multi.clear();
            }
            if matches!(self.showroom.stack.top(), SrFrame::Wall) {
                self.showroom.selected_card = None;
                self.showroom.multi.clear();
            }
        }
        // 已选计数 — the selection count no longer renders
        // in this group: it sits at the bar's left end,
        // immediately right of the page-number chip (user
        // ruling 2026-11-30; see page_footer, which reads
        // the same wall_multi / entry_targets sets).
        tool_vsep(ui);
        // sdInfo — the deck's metadata panel (T5 ruling
        // 2026-11-24: defined, not deleted). Its slot sits in
        // the first group beside sdCache: the prototype's
        // syncBarState pairs sdInfo with the sdPull slot, and
        // share / cache / info are the group's three
        // about-this-deck actions. Availability = a finished
        // deck target exists (open or plaza-selected); the
        // panel itself is App::open_deck_info.
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Info,
                "演示稿信息",
                info_target.is_some(),
                false,
                true,
            )
            .clicked()
        {
            let (it, pgs) = info_target.clone().unwrap();
            self.open_deck_info(&it, pgs);
        }
        // sdCache — the prototype's sdPull slot (T6 ruling
        // 2026-11-24: the slot is 缓存, not a save-to-library
        // action — the prototype itself was wrong). Accent-filled
        // while the open deck sits in the local cache (the same
        // cache-entry probe the deck header uses); clicking
        // (re)caches through the deck header's own cache handler.
        if ChromeIcons
            .tool(ui, ChromeIcon::Cache, "缓存到本地", deck_open, cached, true)
            .clicked()
        {
            let item = item.clone().unwrap();
            self.cache_showroom_deck(&item);
        }
        // sdShare (user ruling 2026-11-30): the target is
        // the share_target resolved above — the page's
        // whole object or its selection. The dialog's
        // forms are the historical pair (2026-11-24): a
        // showroom item shares by reference on the server
        // forms and assembles for the link form; every
        // other subject rides the link form's locally
        // assembled file. (sdExport / sdExportPdf keep
        // their own deck-open availability above — they do
        // not follow this resolution.)
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Share,
                share_label,
                share_target.is_some(),
                false,
                true,
            )
            .clicked()
        {
            if let Some(subject) = share_target {
                use super::prototype_dialogs::ShareSubject;
                match subject {
                    ShareSubject::Item(deck_item) => self.open_share_dialog(&deck_item),
                    subject => {
                        // Non-item subjects carry their own
                        // title/meta in the variant; item_id is
                        // the server referent the server forms
                        // share by reference: an index subject
                        // its index id, a unit subject (a #101
                        // version, or a one-block wall
                        // selection) its unit id. A bare page
                        // sequence has none and rides the link
                        // form only.
                        let (item_id, title, meta) = match &subject {
                            ShareSubject::Pages {
                                title,
                                meta,
                                unit_id,
                                ..
                            } => (
                                unit_id.clone().unwrap_or_default(),
                                title.clone(),
                                meta.clone(),
                            ),
                            ShareSubject::Index {
                                title,
                                meta,
                                index_id,
                                ..
                            } => (index_id.clone(), title.clone(), meta.clone()),
                            ShareSubject::Version {
                                title,
                                meta,
                                unit_id,
                                ..
                            } => (unit_id.clone(), title.clone(), meta.clone()),
                            ShareSubject::Product {
                                title,
                                meta,
                                product_id,
                            } => (product_id.clone(), title.clone(), meta.clone()),
                            ShareSubject::Item(_) => unreachable!(),
                        };
                        self.open_share_dialog_subject(subject, item_id, title, meta);
                    }
                }
            }
        }

        tool_vsep(ui);
        // External-open group (user ruling 2026-11-30) —
        // added last in this right-to-left layout, so it
        // reads as the bar's leftmost group, in reading
        // order PowerPoint · WPS · DeckCraft (added in
        // reverse below, like every group here). One-shot
        // actions: no selected state; availability and the
        // hover reasons were resolved with the share target
        // above (ppt_label / wps_label / dc_label).
        if ChromeIcons
            .tool(ui, ChromeIcon::ExtDeckCraft, &dc_label, dc_enabled, false, true)
            .clicked()
        {
            if let Some(subject) = &ext_target {
                self.ext_open_in_deckcraft(subject);
            }
        }
        if ChromeIcons
            .tool(ui, ChromeIcon::ExtWps, &wps_label, wps_enabled, false, true)
            .clicked()
        {
            if let Some(subject) = &ext_target {
                self.ext_open_in_wps(subject);
            }
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::ExtPowerPoint,
                &ppt_label,
                ppt_enabled,
                false,
                true,
            )
            .clicked()
        {
            if let Some(subject) = &ext_target {
                self.ext_open_in_powerpoint(subject);
            }
        }
    }

    /// Placeholder slot — a bottom-bar slot whose feature is
    /// not built yet. The full-set ruling (2026-11-24) keeps
    /// every slot of the user's picked set: a placeholder renders
    /// in the group's disabled form (muted glyph, no fill) with a
    /// tooltip that states the slot's purpose, and lights up by
    /// replacing its deckbar_placeholder call with the real
    /// handler when the feature lands. It is painted by hand
    /// rather than through the disabled tool button because a
    /// disabled scope swallows hover — the tooltip must still
    /// work. Registry: currently empty — sdPasteSplit,
    /// sdPasteGroup, sdCopyPpt, sdCutPpt and sdCombine lit up
    /// with the clipboard package, and sdBlockPublish, the
    /// last entry, lit up with the P3 submission chain
    /// (deckbar_publish_block). The helper stays for any
    /// future slot.
    fn deckbar_placeholder(&mut self, ui: &mut egui::Ui, icon: ChromeIcon, label: &str) {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
        let glyph = palette_color(TEXT_WEAK).gamma_multiply(0.5);
        ChromeIcons.paint(ui, icon, rect.center(), 14.0, glyph);
        resp.on_hover_text(tr(label));
    }

    /// sdBlockSave: run the 106 editor's overwrite landing
    /// (App::land_overwrite) from the bottom bar — the same
    /// landing the guest's own Save reaches through the
    /// host-save queue, so the governance exists exactly once.
    /// The overlay is taken out of the stack for the call (the
    /// landing needs &mut App while the state borrows it) and
    /// always put back: the full editor stays open across saves,
    /// and a failed landing keeps it dirty via save_failed.
    fn deckbar_save_block(&mut self) {
        let Some(pos) = self
            .overlays
            .iter()
            .rposition(|o| matches!(o, Overlay::PageEdit(_)))
        else {
            return;
        };
        if !matches!(self.overlays.last(), Some(Overlay::PageEdit(_))) {
            return; // a confirm dialog sits over the editor
        }
        let mut overlay = self.overlays.remove(pos);
        let Overlay::PageEdit(pe) = &mut overlay else {
            self.overlays.insert(pos, overlay);
            return;
        };
        if pe.readonly {
            // Read-only session (phase 2): the save cluster
            // is dark (dirty() is always false there) — a
            // click answers with why, not silence.
            self.msg = tr("只读打开：修改不会保存").into();
            self.overlays.insert(pos, overlay);
            return;
        }
        if pe.dirty() {
            match pe.core.export_bytes() {
                Ok(bytes) => {
                    pe.save_failed = self.land_overwrite(pe, bytes).is_none();
                }
                Err(e) => {
                    self.msg = format!("覆盖保存失败：{e}");
                    pe.save_failed = true;
                }
            }
        }
        self.overlays.insert(pos, overlay);
    }

    /// sdBlockPublish: the editor's save-as landing
    /// (App::land_save_as — a publish always lands a new
    /// version) followed by the publish half P3 §8 step 3
    /// specified — in the local
    /// library, find the indexes whose main-head entries carry
    /// this block; exactly one, and its published entries
    /// resolving this block to the version the save just
    /// produced, submits that index through the same
    /// App::push_index_to_showroom the index detail's push
    /// dialog ends in. Zero or several candidate indexes, an
    /// unpublished index, a published set that does not carry
    /// the block, or one still locked to an older version all
    /// stop after the save with a message that says so — the
    /// button never claims a publish that did not happen.
    fn deckbar_publish_block(&mut self) {
        let Some(pos) = self
            .overlays
            .iter()
            .rposition(|o| matches!(o, Overlay::PageEdit(_)))
        else {
            return;
        };
        if !matches!(self.overlays.last(), Some(Overlay::PageEdit(_))) {
            return; // a confirm dialog sits over the editor
        }
        let mut overlay = self.overlays.remove(pos);
        let Overlay::PageEdit(pe) = &mut overlay else {
            self.overlays.insert(pos, overlay);
            return;
        };
        if pe.readonly {
            // Read-only session (phase 2): same answer as
            // the overwrite button — nothing here can land.
            self.msg = tr("只读打开：修改不会保存").into();
            self.overlays.insert(pos, overlay);
            return;
        }
        if !pe.dirty() {
            self.overlays.insert(pos, overlay);
            return;
        }
        let bytes = match pe.core.export_bytes() {
            Ok(bytes) => bytes,
            Err(e) => {
                self.msg = format!("保存失败：{e}");
                pe.save_failed = true;
                self.overlays.insert(pos, overlay);
                return;
            }
        };
        let Some(new_version_id) = self.land_save_as(pe, bytes) else {
            // Save failed; its message stands and the editor
            // stays open, exactly as sdBlockSave leaves it.
            pe.save_failed = true;
            self.overlays.insert(pos, overlay);
            return;
        };
        pe.save_failed = false;
        // Save landed — the publish half runs against the
        // message the save left; the editor stays open on its
        // re-based session (the full editor's posture).
        let saved_msg = self.msg.clone();
        self.publish_saved_block(pe, &new_version_id, &saved_msg);
        self.overlays.insert(pos, overlay);
    }

    /// 提交到演示 (user ruling 2026-11-27): the shared LOCAL
    /// submit action — the top index toolbar's Push button runs
    /// it for its target set.
    /// Each target is pinned into this library's own showroom
    /// list （本地演示） through LocalStore; no network, no
    /// login. Failures name their index and do not stop the
    /// rest; the summary reports the split. An empty target
    /// set prompts — the buttons stay clickable throughout
    /// (button-state standard).
    pub(super) fn submit_indexes_to_local_showroom(
        &mut self,
        targets: &[(String, String)],
    ) {
        if targets.is_empty() {
            self.msg = "请先选择要提交的索引".into();
            return;
        }
        let mut ok = 0usize;
        let mut failed: Vec<String> = Vec::new();
        {
            let Some(local) = &self.local else {
                self.msg = "本地库未打开，无法提交到演示".into();
                return;
            };
            for (id, name) in targets {
                match local.submit_index_to_local_showroom(id) {
                    Ok(_) => ok += 1,
                    Err(e) => failed.push(format!("「{name}」{e}")),
                }
            }
        }
        if ok > 0 {
            self.refresh_local();
        }
        if failed.is_empty() {
            if targets.len() == 1 {
                self.msg = format!("已提交到演示：{}（本地演示）", targets[0].1);
            } else {
                self.msg = format!("已提交 {ok} 个索引到演示（本地演示）");
            }
        } else if ok == 0 {
            self.msg = format!("提交到演示失败：{}", failed.join("；"));
        } else {
            self.msg = format!(
                "已提交 {ok}/{} 个索引到演示；失败：{}",
                targets.len(),
                failed.join("；")
            );
        }
    }

    /// 申请公开 (user ruling 2026-11-27): the organization
    /// chain's entry — reached from the index context and
    /// the local-demo card's right-click menu (the menu-row
    /// button was removed, user ruling 2026-11-30) — submit
    /// the current / selected index for admin review through
    /// the push dialog (the 申请公开 dialog) and
    /// push_index_to_showroom.
    /// This is the one publish action that needs the server;
    /// the dialog chain carries the existing gates (online,
    /// identity, pending package, governance), so this entry
    /// never greys — with no index in context it prompts.
    fn apply_public(&mut self) {
        let target: Option<(String, String)> = if self.page == Page::Index {
            match self.index.stack.top() {
                IndexFrame::Detail(d) => Some((
                    d.index_id.clone(),
                    self.indexes
                        .iter()
                        .find(|x| s(x, "id") == d.index_id)
                        .map(|x| s(x, "name"))
                        .unwrap_or_default(),
                )),
                IndexFrame::Overview(ov) => ov.selected.clone().map(|id| {
                    let name = self
                        .indexes
                        .iter()
                        .find(|x| s(x, "id") == id)
                        .map(|x| s(x, "name"))
                        .unwrap_or_default();
                    (id, name)
                }),
                _ => None,
            }
        } else {
            None
        };
        match target {
            Some((id, title)) => self.open_push_dialog(&id, &title),
            None => {
                self.msg = if self.page == Page::Index {
                    "请先选择要申请公开的索引".into()
                } else {
                    "申请公开：请先打开一个索引".into()
                };
            }
        }
    }

    /// The publish half of sdBlockPublish (see
    /// deckbar_publish_block): the candidate search runs in
    /// the local library, the submission's home turf — an
    /// organization-side block has no package to build here
    /// and keeps the index detail's road.
    fn publish_saved_block(&mut self, pe: &PageEditState, new_version_id: &str, saved_msg: &str) {
        if pe.unit_id.is_empty() {
            self.msg = format!("{saved_msg}；提交未成：缺少内容块上下文");
            return;
        }
        let Some(local) = &self.local else {
            self.msg = format!("{saved_msg}；提交未成：本地库未打开");
            return;
        };
        let hits = local.indexes_with_unit_on_main(&pe.unit_id);
        match hits.len() {
            0 => {
                self.msg = format!(
                    "{saved_msg}；提交未成：本地库中没有包含此内容块的索引（先加入索引，或到索引详情提交）"
                );
            }
            1 => {
                let (index_id, index_name) = hits.into_iter().next().unwrap();
                self.publish_saved_block_to_index(
                    pe,
                    new_version_id,
                    saved_msg,
                    &index_id,
                    &index_name,
                );
            }
            _ => {
                self.msg = format!(
                    "{saved_msg}；提交未成：此内容块属于多个索引，请到索引详情选择提交"
                );
            }
        }
    }

    /// sdBlockPublish, the one-candidate step: the candidate's
    /// published set (LocalStore::push_preview — the same
    /// resolution the push dialog shows) must carry this block
    /// and resolve it to the version the save produced; then
    /// the submission itself is push_index_to_showroom with
    /// the preview's tag and pins, and only that call's own
    /// success verdict turns the message into 已保存并提交.
    fn publish_saved_block_to_index(
        &mut self,
        pe: &PageEditState,
        new_version_id: &str,
        saved_msg: &str,
        index_id: &str,
        index_name: &str,
    ) {
        let Some(local) = &self.local else {
            self.msg = format!("{saved_msg}；提交未成：本地库未打开");
            return;
        };
        let preview = match local.push_preview(index_id, "main") {
            Some(Ok(preview)) => preview,
            Some(Err(e)) => {
                self.msg = format!("{saved_msg}；提交未成：{e}");
                return;
            }
            None => {
                self.msg = format!("{saved_msg}；提交未成：索引不在本地库中");
                return;
            }
        };
        let Some(tag_id) = preview["published_tag_id"].as_str().map(str::to_owned) else {
            self.msg = format!(
                "{saved_msg}；提交未成：索引「{index_name}」尚未发布版本（请先在索引详情发布）"
            );
            return;
        };
        let empty: Vec<Value> = Vec::new();
        let rows = preview["current_entries"].as_array().unwrap_or(&empty);
        let mut unit_rows = 0usize;
        let mut resolves_to_new = false;
        let mut locked = false;
        for row in rows {
            if s(&row["entry"], "unit_id") != pe.unit_id {
                continue;
            }
            unit_rows += 1;
            if s(&row["resolved"], "id") == new_version_id {
                resolves_to_new = true;
            }
            if row["entry"]["policy"].get("locked").is_some() {
                locked = true;
            }
        }
        if unit_rows == 0 {
            self.msg = format!(
                "{saved_msg}；提交未成：此内容块不在索引「{index_name}」的发布版中（请先在索引详情重新发布）"
            );
            return;
        }
        if !resolves_to_new {
            self.msg = if locked {
                format!(
                    "{saved_msg}；提交未成：索引「{index_name}」仍锁定旧版本（请先在索引详情更新条目）"
                )
            } else {
                format!(
                    "{saved_msg}；提交未成：索引「{index_name}」发布版解析到的不是刚保存的新版本"
                )
            };
            return;
        }
        let pins = match super::prototype_dialogs::preview_pins(rows) {
            Ok(pins) => pins,
            Err(e) => {
                self.msg = format!("{saved_msg}；提交未成：{e}");
                return;
            }
        };
        self.push_index_to_showroom(
            index_id,
            index_name,
            &tag_id,
            &pins,
            pe.note.trim(),
            None,
            qimu_core::store::SCOPE_ORG_PUBLIC,
        );
        if self.msg == "已提交，等待审核" {
            self.msg = format!("{saved_msg}，并已申请公开，等待审核");
        } else {
            let why = self.msg.clone();
            if why != saved_msg {
                self.msg = format!("{saved_msg}；提交未成：{why}");
            }
        }
    }

    fn content_light_open(&self) -> bool {
        self.page == Page::Content
            && self
                .overlays
                .iter()
                .any(|overlay| matches!(overlay, Overlay::Light(_)))
    }

    /// sdClose's label for the current state (prototype
    /// updateBarAvail): None at a first-level page — the home
    /// page and every module's root frame (user ruling
    /// 2026-12-01: the back chain stops at a first-level
    /// page) — where the button greys out entirely and
    /// Escape is a silent no-op.
    fn deckbar_back_label(&self) -> Option<&'static str> {
        // The native sequence thumbnails view (#211) folds
        // back one level, exactly where deckbar_back closes
        // it; a Light above it takes the whole-page wording,
        // as on the content page.
        if self.seq_thumbs_here() {
            return Some(
                if self
                    .overlays
                    .iter()
                    .any(|o| matches!(o, Overlay::Light(_)))
                {
                    "关闭当前整页视图"
                } else {
                    "返回上一层"
                },
            );
        }
        // The notes view (#212) folds back one level exactly
        // where deckbar_back closes it; a Light above it —
        // and the deck host, whose frame-era wording this
        // keeps — takes the whole-page wording, the other
        // hosts the level wording of the thumbnails view.
        if self.notes_here() {
            let light_above = self
                .overlays
                .iter()
                .any(|o| matches!(o, Overlay::Light(_)));
            let deck_host = self
                .view_slots
                .notes
                .as_ref()
                .is_some_and(|st| st.host == NotesHost::Deck);
            return Some(if light_above || deck_host {
                "关闭当前整页视图"
            } else {
                "返回上一层"
            });
        }
        // The normal view (#216) is a slot now (phase 4):
        // while it covers its home page, back closes the
        // view one level — to the deck detail on the
        // showroom page (the retired Normal frame arm's
        // wording), one level up elsewhere; a Light above
        // it takes the whole-page wording, as above.
        if self.normal_here() {
            return Some(
                if self
                    .overlays
                    .iter()
                    .any(|o| matches!(o, Overlay::Light(_)))
                {
                    "关闭当前整页视图"
                } else if self.page == Page::Showroom {
                    "返回稿件详情"
                } else {
                    "返回上一层"
                },
            );
        }
        match self.page {
            Page::Home => None,
            Page::Showroom => match self.showroom.stack.top() {
                // While the deck's #406 light is open, sdClose
                // closes the light, not the frame (deckbar_back
                // is Light-first on this page too) — the label
                // says so, exactly as the Index arm words it.
                SrFrame::Deck(_)
                    if self.overlays.iter().any(|o| {
                        matches!(o, Overlay::Light(l) if matches!(l.ctx, LightCtx::Deck { .. }))
                    }) =>
                {
                    Some("关闭当前整页视图")
                }
                SrFrame::Deck(_) => Some("关闭条目详情"),
                SrFrame::Wall => None,
            },
            Page::Content => match self.content.stack.top() {
                ContentFrame::Unit(_) => Some(if self.content_light_open() {
                    // Prototype updateBarAvail: while a full-page
                    // view (#406) tops the stack, sdClose reads
                    // 关闭当前整页视图 — the close still lands
                    // back on the detail frame (T4).
                    "关闭当前整页视图"
                } else if self.top_unit_deck_view() != UnitDeckView::Detail {
                    // A native deck view (缩略 / 备注) is open
                    // in the detail body: back folds it to the
                    // detail face (deckbar_back's order, after
                    // the light), worded like the embedded
                    // normal view's return.
                    "返回内容页"
                } else if self.content.stack.depth() > 2 {
                    "返回上一层"
                } else {
                    "退回内容长卷"
                }),
                ContentFrame::Wall(_) => None,
            },
            Page::Index => match self.index.stack.top() {
                IndexFrame::Overview(_) => None,
                // While a #406 light tops the detail, sdClose
                // closes the light, not the frame (deckbar_back
                // is Light-first here too) — the label says so,
                // exactly as the Content arm words it.
                IndexFrame::Detail(_)
                    if self
                        .overlays
                        .iter()
                        .any(|o| matches!(o, Overlay::Light(_))) =>
                {
                    Some("关闭当前整页视图")
                }
                _ => Some("返回上一层"),
            },
            Page::Trash => match self.trash.stack.top() {
                TrashFrame::Preview(_) => Some("返回上一层"),
                TrashFrame::List(_) => None,
            },
            Page::Settings => {
                if self.settings_sections().get(self.settings.section).copied() == Some("审批队列")
                    && matches!(
                        self.review.stack.top(),
                        ReviewFrame::Detail(_) | ReviewFrame::Submission(_)
                    )
                {
                    Some("返回上一层")
                } else {
                    None
                }
            }
            Page::Products => match self.products.stack.top() {
                ProductsFrame::Detail(_) => Some("返回上一层"),
                ProductsFrame::Wall => None,
            },
            // A top-level page with no drill stack of its
            // own, in the same family as the other first-
            // level pages: the chain stops here too.
            Page::Messages => None,
            // The media tool page is a drill-in from the
            // settings page (its only entry): back returns
            // there, worded by its destination like the
            // other drill returns.
            Page::Media => Some("返回设置"),
        }
    }

    /// sdClose's action: each page's own existing back path —
    /// never a second mechanism. Drill frames close through the
    /// same flags/pops their in-page back controls use; at a
    /// first-level page's root frame the action stops (user
    /// ruling 2026-12-01): no cross-module jump home and
    /// nothing pops — the chain ends there, exactly the
    /// label's None above.
    fn deckbar_back(&mut self) {
        match self.page {
            Page::Home => {}
            Page::Showroom => {
                if let Some(pos) = self
                    .overlays
                    .iter()
                    .rposition(|o| matches!(o, Overlay::Light(_)))
                {
                    // A Light above a wall-homed sequence
                    // thumbnails view (#211): first level,
                    // the Content/Index arms' order. The
                    // deck's #406 light lands here too: the
                    // light goes, the deck frame beneath
                    // stays — its selected page was kept
                    // live by the light's paging, so no
                    // close-time fold remains.
                    self.overlays.remove(pos);
                } else if self.close_seq_thumbs() {
                    // The sequence thumbnails view folds
                    // back to the wall it covered.
                } else if self.close_notes_view() {
                    // The notes view (#212) folds back to the
                    // deck page it covered: closing settles
                    // its open editor and folds the saved
                    // scripts (and any row reorder, as the
                    // working order) into the deck frame
                    // beneath — the retired Present frame
                    // pop's contract, kept by the slot.
                } else if self.normal_here() {
                    // Close the 普通视图 page (#216, the
                    // normal slot): its close-out folds the
                    // reading position, the rail / notes
                    // geometry, the saved notes and any rail
                    // reorder back into the deck frame beneath
                    // — and an editor still open on the page
                    // commits first inside it, so closing
                    // never eats an unsaved script.
                    self.close_normal_slot();
                } else if matches!(self.showroom.stack.top(), SrFrame::Deck(_)) {
                    // S6 (drill-align §5): an unsaved working
                    // reorder asks before the frame drops —
                    // the PageEdit dirty-guard's shape; the
                    // prompt's affirmative answer pops it.
                    let dirty_reorder = match self.showroom.stack.top() {
                        SrFrame::Deck(st) => deck_reorder_changed(st),
                        _ => false,
                    };
                    if dirty_reorder {
                        self.confirm_discard_deck_reorder();
                    } else {
                        self.back_from_showroom_detail();
                    }
                } else {
                    // The wall: a first-level page — the
                    // chain stops here.
                }
            }
            Page::Content => {
                if let Some(pos) = self
                    .overlays
                    .iter()
                    .rposition(|o| matches!(o, Overlay::Light(_)))
                {
                    self.overlays.remove(pos);
                } else if self.close_seq_thumbs() {
                    // A sequence thumbnails view (#211) over
                    // the wall folds back to the wall.
                } else if self.close_notes_view() {
                    // The notes view (#212) over the wall
                    // folds back to the wall it covered.
                } else if self.close_top_unit_deck_view() {
                    // A native deck view (缩略 / 备注) is open
                    // in the detail body: back folds it to the
                    // detail face, one level at a time — the
                    // frame stays (the notes view commits on
                    // the way out). Its place in this order is
                    // the embedded normal view's, after the
                    // light.
                } else if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                    // Pop only — the breadcrumb return in
                    // unit_detail does the same. Mutations made
                    // inside the detail mark their slices dirty
                    // (phase 1), so the wall is already current;
                    // the refresh_all that used to run here was
                    // the #101 return lag (2026-11-25). This is
                    // the §3.4 deckbar_back re-evaluation the
                    // phase-1 design scheduled, settled by the
                    // real-machine report: the full sweep goes,
                    // the dirty-set consumption stays.
                    st.closed = true;
                } else {
                    // The wall: a first-level page — the
                    // chain stops here.
                }
            }
            Page::Index => {
                // #406 first (user report 2026-11-30): a Light
                // pushed by a #7c thumbnail renders INSTEAD of
                // the detail body (ix_main_body returns early
                // while one is up), so a closed flag set on the
                // frame here would never be consumed — the back
                // key read as dead, and the stale flag fired
                // late once the light closed, dropping the
                // detail too. Same Light-first order as the
                // Content arm above: close the light, touch
                // nothing under it.
                if let Some(pos) = self
                    .overlays
                    .iter()
                    .rposition(|o| matches!(o, Overlay::Light(_)))
                {
                    self.overlays.remove(pos);
                } else if self.close_seq_thumbs() {
                    // The sequence thumbnails view (#211)
                    // folds back to the index face it covered
                    // (the overview, or the #7c detail) — one
                    // level, before the frame itself moves.
                } else if self.close_notes_view() {
                    // The notes view (#212) folds back the
                    // same way — one level, before the frame
                    // itself moves; its saved scripts fold
                    // into the open detail payload on the way
                    // out.
                } else if self.normal_here() {
                    // #216 opened on the index (phase 4):
                    // back closes the slot with its close-out,
                    // one level, before the frame itself moves.
                    self.close_normal_slot();
                } else {
                    // Tag first: acting on the frame must not
                    // happen while a stack borrow is alive.
                    let top = match self.index.stack.top() {
                        IndexFrame::Detail(_) => 1,
                        IndexFrame::Overview(_) => 0,
                    };
                    match top {
                        1 => {
                            if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                                st.closed = true;
                            }
                        }
                        // 0 = the overview: a first-level
                        // page — the chain stops here.
                        _ => {}
                    }
                }
            }
            Page::Trash => {
                if matches!(self.trash.stack.top(), TrashFrame::Preview(_)) {
                    self.trash.stack.pop();
                } else {
                    // The list: a first-level page — the
                    // chain stops here.
                }
            }
            Page::Settings => {
                if self.settings_sections().get(self.settings.section).copied() == Some("审批队列")
                    && matches!(
                        self.review.stack.top(),
                        ReviewFrame::Detail(_) | ReviewFrame::Submission(_)
                    )
                {
                    self.review.stack.pop();
                } else {
                    // The settings page itself: a first-level
                    // page — the chain stops here.
                }
            }
            Page::Products => {
                if matches!(self.products.stack.top(), ProductsFrame::Detail(_)) {
                    self.products.stack.pop();
                } else {
                    // The wall: a first-level page — the
                    // chain stops here.
                }
            }
            // A top-level page with no drill stack: the
            // chain stops here, as on the other first-level
            // pages.
            Page::Messages => {}
            // The media tool page's one back path: return
            // to the settings page it was entered from (the
            // settings state keeps its section, so the user
            // lands back on 高级功能与备份).
            Page::Media => {
                self.navigate_to(Page::Settings);
            }
        }
    }

    /// Keyboard Delete (user report 2026-11-25: with cards
    /// selected the key did nothing — it was never wired
    /// anywhere in the client). Runs the deckbar sdDel path
    /// verbatim — same `deckbar_delete_targets`, same
    /// `deckbar_delete_selection` — so the key inherits the
    /// button's whole semantics: the target kinds (a library
    /// bookmark un-bookmarks instead of trashing), trash
    /// categorisation, the pin-guarded version refusal, the
    /// spoken result line. Three gates, all must pass:
    /// - a plain Delete press, first press only (key repeats
    ///   are ignored: holding the key down must not chain from
    ///   a selected history version into its owning block),
    ///   and no Ctrl/Alt/Cmd chord;
    /// - no widget holds focus — the page editor undo/redo
    ///   idiom (`memory.focused()`): a focused TextEdit keeps
    ///   Delete for its own text, so renaming a folder or
    ///   typing in a search box can never delete a card;
    /// - no overlay or dialog is open
    ///   (`delete_key_dialog_open`): Delete must never reach
    ///   through a confirm, the login window or a share
    ///   dialog at the wall behind it.
    /// The slot's two selection precedences ride along: an
    /// index detail's entry selection and a block detail's
    /// page selection claim the key before the target list is
    /// even read, exactly as they claim the button.
    /// With no selection the targets list is empty and the
    /// key is a silent no-op — exactly the button's grey
    /// state. Backspace is deliberately not mapped: on
    /// Windows Delete is the delete key, and Backspace stays
    /// unclaimed.
    pub(super) fn deckbar_delete_key(&mut self, ctx: &egui::Context) {
        let pressed = ctx.input(|i| {
            i.events.iter().any(|e| match e {
                egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => {
                    *key == egui::Key::Delete
                        && *pressed
                        && !*repeat
                        && !modifiers.ctrl
                        && !modifiers.alt
                        && !modifiers.command
                }
                _ => false,
            })
        });
        if !pressed {
            return;
        }
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        if self.delete_key_dialog_open() {
            return;
        }
        // Index-detail entry selection takes the key first:
        // Delete removes the selected entries from the index
        // (the sdDel slot's precedence, same here).
        if self.page == Page::Index && !self.idx_entry_targets().is_empty() {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete));
            self.idx_remove_selected_entries();
            return;
        }
        // #31 page selection takes the key the same way: the
        // pages leave the shown working version — and with a
        // published selection the key explains, but never
        // falls through to the block-level targets behind it.
        let (page_targets, page_shown, page_editable) = self.unit_page_bar_ctx();
        if !page_targets.is_empty() {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete));
            if page_editable {
                let (uid, vid) = match self.content.stack.top() {
                    ContentFrame::Unit(st) => (
                        st.unit_id.clone(),
                        page_shown
                            .as_ref()
                            .map(|v| s(v, "id"))
                            .unwrap_or_default(),
                    ),
                    _ => (String::new(), String::new()),
                };
                if self.clip_delete_working_pages(&uid, &vid, &page_targets) {
                    if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                        st.page_anchor = None;
                        st.page_sel.clear();
                    }
                }
            } else {
                self.say("已发布版本的页面不能删除（请在草稿中操作）");
            }
            return;
        }
        let targets = self.deckbar_delete_targets();
        if targets.is_empty() {
            return;
        }
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete));
        self.deckbar_delete_selection(targets);
    }

    /// Keyboard Ctrl+Z → the session undo stack (user ruling
    /// 2026-11-25). Same three gates as the Delete key, for the
    /// same reasons:
    /// - a plain Ctrl+Z press, first press only (key repeats
    ///   are ignored: holding the chord down must not burn
    ///   through the whole stack in one press), no Shift (that
    ///   chord is redo's spelling — `redo_key` below claims it,
    ///   and this handler must never fire for it), no Alt;
    ///   `command` is deliberately NOT excluded, here and in
    ///   every chord handler below: on Windows egui sets
    ///   `command` whenever Ctrl is held (it is the primary
    ///   modifier), so excluding it made these chords
    ///   unsatisfiable on Windows and the handlers dead;
    /// - no widget holds focus — a focused TextEdit keeps
    ///   Ctrl+Z for its own text buffer, and the page editor's
    ///   own undo keeps working the same way (its overlay also
    ///   trips the dialog gate below);
    /// - no overlay or dialog is open (`delete_key_dialog_open`,
    ///   shared verbatim): undo must never reach through a
    ///   confirm or the login window at the wall behind it.
    /// An empty stack is a silent no-op. On a hit the key is
    /// consumed so nothing downstream re-reads the press.
    pub(super) fn undo_key(&mut self, ctx: &egui::Context) {
        let pressed = ctx.input(|i| {
            i.events.iter().any(|e| match e {
                egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => {
                    *key == egui::Key::Z
                        && *pressed
                        && !*repeat
                        && modifiers.ctrl
                        && !modifiers.shift
                        && !modifiers.alt
                }
                _ => false,
            })
        });
        if !pressed {
            return;
        }
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        if self.delete_key_dialog_open() {
            return;
        }
        if self.undo_stack.is_empty() {
            return;
        }
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::Z));
        self.do_undo();
    }

    /// Keyboard Ctrl+Y (and its alias Ctrl+Shift+Z) → the
    /// session redo stack (user ruling 2026-11-25). The gates
    /// are `undo_key`'s three, verbatim and for the same
    /// reasons: first press only with repeats ignored, no
    /// widget focus (a focused TextEdit keeps both chords for
    /// its own text buffer — egui's TextEdit handles Ctrl+Y /
    /// Ctrl+Shift+Z as text redo itself), and no overlay or
    /// dialog open. The chord set is disjoint from undo's:
    /// Ctrl+Y differs by key, Ctrl+Shift+Z by the Shift that
    /// `undo_key` excludes, so neither handler can fire for
    /// the other's press (regression-checked: plain Ctrl+Z
    /// still undoes, Ctrl+Shift+Z never undoes). An empty
    /// redo stack is a silent no-op; on a hit the press is
    /// consumed with the exact modifiers it arrived with.
    pub(super) fn redo_key(&mut self, ctx: &egui::Context) {
        let chord: Option<(egui::Modifiers, egui::Key)> = ctx.input(|i| {
            let mut hit = None;
            for e in &i.events {
                let egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } = e
                else {
                    continue;
                };
                if !*pressed || *repeat || modifiers.alt {
                    continue;
                }
                if *key == egui::Key::Y && modifiers.ctrl && !modifiers.shift {
                    hit = Some((egui::Modifiers::CTRL, egui::Key::Y));
                    break;
                }
                if *key == egui::Key::Z && modifiers.ctrl && modifiers.shift {
                    hit = Some((
                        egui::Modifiers {
                            ctrl: true,
                            shift: true,
                            ..Default::default()
                        },
                        egui::Key::Z,
                    ));
                    break;
                }
            }
            hit
        });
        let Some((mods, key)) = chord else {
            return;
        };
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        if self.delete_key_dialog_open() {
            return;
        }
        if self.redo_stack.is_empty() {
            return;
        }
        ctx.input_mut(|i| i.consume_key(mods, key));
        self.do_redo();
    }

    /// Keyboard Ctrl+V → the PPT paste dispatch (paste plan
    /// §2.4). Gates are `undo_key`'s three verbatim, plus the
    /// paste-specific ones the plan names:
    /// - a plain Ctrl+V press, first press only (repeats
    ///   ignored), no Shift/Alt (and no `command` exclusion —
    ///   see `undo_key`);
    /// - no widget holds focus — a focused TextEdit keeps
    ///   Ctrl+V for system text, and the page editor's / notes
    ///   editor's own text paste is never hijacked;
    /// - no overlay or dialog (`delete_key_dialog_open`), and
    ///   none of the import follow-up windows either (the
    ///   whole-deck duplicate prompt, the page-merge and
    ///   suspected-duplicate dialogs are modal in effect but
    ///   live outside that gate's list);
    /// - the embedded DeckCraft editor is not open — its focus
    ///   lives outside egui's widget tree, so the focus gate
    ///   cannot see it, and while it is up Ctrl+V is the
    ///   editor's own;
    /// - no insert pick is in flight (the pick owns its wall
    ///   until it lands or cancels).
    /// The hosted show never reaches here: the app update
    /// returns before the key handlers while a show is live.
    /// On a hit the press is consumed and the dispatch decides
    /// the landing — silently where the current page has none.
    pub(super) fn paste_key(&mut self, ctx: &egui::Context) {
        let pressed = ctx.input(|i| {
            i.events.iter().any(|e| match e {
                egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => {
                    *key == egui::Key::V
                        && *pressed
                        && !*repeat
                        && modifiers.ctrl
                        && !modifiers.shift
                        && !modifiers.alt
                }
                _ => false,
            })
        });
        if !pressed {
            return;
        }
        // Paste log P4 (paste hardening 2026-12-02): every
        // guard's verdict on a real press, so a "Ctrl+V did
        // nothing" report can be read off the log — above all
        // the focused verdict, the one silent swallow on this
        // route.
        if ctx.memory(|m| m.focused().is_some()) {
            paste_log("paste_key", "pressed; guard focused=true -> swallowed");
            return;
        }
        if self.delete_key_dialog_open() {
            paste_log("paste_key", "pressed; guard delete-dialog open -> swallowed");
            return;
        }
        if self.import_dup_prompt.is_some()
            || self.page_merge.is_some()
            || self.suspected_prompt.is_some()
        {
            paste_log("paste_key", "pressed; guard follow-up prompt open -> swallowed");
            return;
        }
        if self.pick.is_some() {
            paste_log("paste_key", "pressed; guard pick in flight -> swallowed");
            return;
        }
        paste_log("paste_key", "pressed; all guards clear -> paste_dispatch");
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::V));
        self.paste_dispatch();
    }

    /// Keyboard Ctrl+X → register a deferred cut over
    /// the #31 page selection (phase 2): the fragment is
    /// stored and the PendingCut record stands; the
    /// source pages do not move until a paste consumes
    /// the record (phase 3). Any shown version may be the
    /// source (internalclip fix 2026-12-02 — the record
    /// names a published version as-is and the landings
    /// resolve its endpoint to the working draft). With
    /// no page selection the chord falls through to the
    /// #30 wall's block selection (the same fix): the
    /// keyboard twin of the bar's wall cut button, same
    /// clip_copy_units immediate-trash semantics and the
    /// same post-success multi clear. With neither, the
    /// chord does nothing and is not consumed. The gates
    /// are paste_key's: first press only with repeats
    /// ignored, no widget focus (a focused TextEdit keeps
    /// Ctrl+X for its own text), no modal dialog,
    /// follow-up prompt or pick in flight. On a hit the
    /// press is consumed.
    pub(super) fn cut_key(&mut self, ctx: &egui::Context) {
        let pressed = ctx.input(|i| {
            i.events.iter().any(|e| match e {
                egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => {
                    *key == egui::Key::X
                        && *pressed
                        && !*repeat
                        && modifiers.ctrl
                        && !modifiers.shift
                        && !modifiers.alt
                }
                _ => false,
            })
        });
        if !pressed {
            return;
        }
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        if self.delete_key_dialog_open() {
            return;
        }
        if self.import_dup_prompt.is_some()
            || self.page_merge.is_some()
            || self.suspected_prompt.is_some()
        {
            return;
        }
        if self.pick.is_some() {
            return;
        }
        let (targets, shown, _) = self.unit_page_bar_ctx();
        if targets.is_empty() {
            // #30 wall block selection (internalclip fix
            // 2026-12-02): the bar button's wall arm, keyed —
            // same store-then-trash call, and on success the
            // same multi clear the button performs on the
            // Wall frame (the anchor selection is the
            // button's to leave standing too).
            let wall = self.wall_bar_targets();
            if wall.is_empty() {
                return;
            }
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::X));
            if self.clip_copy_units(&wall, true) {
                if let ContentFrame::Wall(w) = self.content.stack.top_mut() {
                    w.multi.clear();
                }
            }
            return;
        }
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::X));
        let prep = match self.content.stack.top() {
            ContentFrame::Unit(st) => Some((
                st.unit_id.clone(),
                shown.as_ref().map(|v| s(v, "id")).unwrap_or_default(),
            )),
            _ => None,
        };
        if let Some((uid, vid)) = prep {
            if !uid.is_empty() && !vid.is_empty() {
                self.clip_register_pending_cut(&uid, &vid, &targets);
            }
        }
    }

    /// Keyboard Ctrl+C → copy the #31 page selection to
    /// the PPT clipboard (phase 2): the keyboard twin of
    /// the bar's copy button for page selections — any
    /// version serves, copying out of a published
    /// snapshot is a read. The store inside retires any
    /// standing pending cut (clip_store's rule: a fresh
    /// copy replaces the clipboard, so the cut record
    /// describing the old fragment retires with it).
    /// Gates and consumption are cut_key's. With no page
    /// selection the chord falls through to the #30
    /// wall's block selection (internalclip fix
    /// 2026-12-02), the bar button's wall copy keyed —
    /// no selection state changes on a copy.
    pub(super) fn copy_key(&mut self, ctx: &egui::Context) {
        let pressed = ctx.input(|i| {
            i.events.iter().any(|e| match e {
                egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => {
                    *key == egui::Key::C
                        && *pressed
                        && !*repeat
                        && modifiers.ctrl
                        && !modifiers.shift
                        && !modifiers.alt
                }
                _ => false,
            })
        });
        if !pressed {
            return;
        }
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        if self.delete_key_dialog_open() {
            return;
        }
        if self.import_dup_prompt.is_some()
            || self.page_merge.is_some()
            || self.suspected_prompt.is_some()
        {
            return;
        }
        if self.pick.is_some() {
            return;
        }
        let (targets, shown, _) = self.unit_page_bar_ctx();
        if targets.is_empty() {
            // #30 wall block selection (internalclip fix
            // 2026-12-02): the bar button's wall copy arm,
            // keyed — same clip_copy_units call.
            let wall = self.wall_bar_targets();
            if wall.is_empty() {
                return;
            }
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::C));
            self.clip_copy_units(&wall, false);
            return;
        }
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::C));
        let prep = match (self.content.stack.top(), &shown) {
            (ContentFrame::Unit(st), Some(shown)) => Some((
                st.unit_id.clone(),
                s(shown, "id"),
                self.unit_name(&st.unit_id),
            )),
            _ => None,
        };
        if let Some((uid, vid, source)) = prep {
            self.clip_copy_pages(&uid, &vid, &targets, &source);
        }
    }

    /// Whether an in-progress pointer/keyboard interaction owns
    /// Escape this frame: a press or armed drag on a wall or in a
    /// detail wall, or a page-binding pick in flight. Each of
    /// these has its own Esc consumer in the render pass (the
    /// drag-arming code clears its press/drag state, the detail
    /// clears its pick) — the app-level back key must stand down
    /// while any of them is live, or one Esc would both cancel
    /// the interaction AND pop the frame behind it.
    fn esc_interaction_active(&self) -> bool {
        // The version-dive's Esc belongs to the pick bar's
        // confirm bar in #31 (it cancels the dive and
        // returns to the wall pick), never to the app's
        // back chain.
        if self.pick_version_target().is_some() {
            return true;
        }
        if self.card_press.is_some() || self.folder_press.is_some() {
            return true;
        }
        // The #105 bind session (user ruling 2026-12-03):
        // Esc is the session's own — it steps back a dive
        // level or cancels back to the light — consumed by
        // the hosting face in its own render pass (the wall
        // and the unit detail), so the app-level back key
        // stands down while the session is live.
        if matches!(self.pick, Some(PickState::Bind { .. })) {
            return true;
        }
        // The #20 → #30 create pick (user ruling 2026-12-02):
        // Esc cancels the pick and returns to #20 — the pick
        // bar consumes the key in its own render pass, so the
        // app-level back key stands down while it is live,
        // the Bind discipline above.
        if matches!(self.pick, Some(PickState::CreateIndex { .. })) {
            return true;
        }
        // The #105 bind drawer (phase 2): while it matches the
        // open light's page, Esc belongs to it — an armed or
        // pending drag cancels, a bare drawer closes — and
        // must not fall through to closing the light itself
        // (the drawer face settles the key in its own pass).
        if let Some(drawer) = &self.bind_drawer {
            if self.overlays.iter().any(|o| match o {
                Overlay::Light(l) => drawer.matches(l),
                _ => false,
            }) {
                return true;
            }
        }
        if let ContentFrame::Unit(st) = self.content.stack.top() {
            if st.page_press.is_some()
                || st.page_drag.is_some()
                || st.wp_press.is_some()
                || st.wp_drag.is_some()
                || st.hist_add_press.is_some()
                || st.hist_add_drag.is_some()
                || st.vh_press.is_some()
                || st.vh_drag.is_some()
                || st.bind_pick.is_some()
                || st.renum_edit.is_some()
                || st.meta_edit.is_some()
                || st.pinned_seam.is_some()
                || st.vh_pinned_seam.is_some()
            {
                return true;
            }
        }
        // A pinned paste seam on the content wall retires with
        // this same press in the render pass (paste plan §2.2).
        if let ContentFrame::Wall(st) = self.content.stack.top() {
            if st.pinned_seam.is_some() {
                return true;
            }
        }
        // A pinned insertion seam on the index detail's entry
        // wall retires with this same press in the render pass
        // (B line — the content wall's rule above, carried to
        // the entry wall's pin).
        if let IndexFrame::Detail(st) = self.index.stack.top() {
            if st.pinned_seam.is_some() {
                return true;
            }
        }
        if let SrFrame::Deck(st) = self.showroom.stack.top() {
            if st.page_press.is_some() || st.page_drag.is_some() {
                return true;
            }
        }
        false
    }

    /// Keyboard Escape → the deckbar sdClose path (user ruling
    /// 2026-11-26: Esc and the bottom bar's back button are one
    /// action). On a hit it runs `deckbar_back()` verbatim — the
    /// button's own per-page back path — so the key inherits the
    /// button's whole semantics, and its availability is the
    /// button's: `deckbar_back_label()` returning None (a
    /// first-level page root) makes the key a silent no-op,
    /// exactly the button's grey state. The return standard's
    /// other half — Esc closes an open overlay first — is NOT
    /// duplicated here: the
    /// overlay stack already owns Esc in that scene
    /// (`overlay_stack_ui`, with the page editor's unsaved
    /// guard and the presenter's end_present), so the dialog
    /// gate below stands this handler down whenever any overlay
    /// or modal window is up, and the two paths can never fire
    /// on the same press. Gates, all must pass:
    /// - a plain Escape press, first press only, no modifiers
    ///   (repeats ignored: holding Esc must not walk the whole
    ///   drill stack in one hold);
    /// - no widget holds focus — the established idiom of the
    ///   Delete/undo keys: a focused TextEdit keeps Escape for
    ///   its own cancel (folder rename, the detail's meta and
    ///   renumber edits all cancel in place), and egui's blur
    ///   on Escape must not be misread as anything else;
    /// - no overlay or dialog is open (`delete_key_dialog_open`,
    ///   shared verbatim: the overlay stack, the login window —
    ///   whose own Esc closes it — the delete confirm, the
    ///   share dialogs, the toolbar menus);
    /// - no drag/press/pick interaction is live
    ///   (`esc_interaction_active`): those cancel themselves
    ///   with this same press in the render pass.
    /// On a hit the press is consumed, so no later reader in
    /// the frame can re-interpret it.
    pub(super) fn deckbar_back_key(&mut self, ctx: &egui::Context) {
        let pressed = ctx.input(|i| {
            i.events.iter().any(|e| match e {
                egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => {
                    *key == egui::Key::Escape
                        && *pressed
                        && !*repeat
                        && !modifiers.ctrl
                        && !modifiers.alt
                        && !modifiers.command
                        && !modifiers.shift
                }
                _ => false,
            })
        });
        if !pressed {
            return;
        }
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        if self.delete_key_dialog_open() {
            return;
        }
        if self.esc_interaction_active() {
            return;
        }
        if self.deckbar_back_label().is_none() {
            return;
        }
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        self.deckbar_back();
    }

    /// Any overlay or standalone dialog that must shield the
    /// wall from the keyboard Delete shortcut. The overlay
    /// stack covers Confirm / Light / PickTemplate / PageEdit /
    /// DeckInfo / Present / AllVersions; the rest are the
    /// App-level windows and modals drawn beside it, plus the
    /// index detail's pending more-action modal and the
    /// toolbar popup menus. The search-results window is
    /// deliberately NOT a shield: it is a persistent companion
    /// the wall stays fully interactive under, so selecting a
    /// card and pressing Delete keeps working while it floats.
    pub(super) fn delete_key_dialog_open(&self) -> bool {
        if !self.overlays.is_empty()
            || self.login_open
            || self.about_open
            || self.folder_sync_open
            || self.msg_clear_open
            || self.media.dialog_open()
            || self.must_change_pw
            || self.folder_delete_confirm.is_some()
            || self.share_dialog.is_some()
            || self.pull_dialog.is_some()
            || self.push_dialog.is_some()
            || self.workspace_controls.menu_open()
        {
            return true;
        }
        match self.index.stack.top() {
            IndexFrame::Detail(st) => st.more_action.is_some() || st.merge_dialog.is_some(),
            _ => false,
        }
    }

    /// The #30 wall's effective block targets, resolved
    /// exactly as deck_bar_actions resolves them for the
    /// bar's copy / cut slots: the multi set when it is
    /// non-empty, else the anchor selection as a one-block
    /// set; empty on any other frame or page. The keyboard
    /// twins of the wall copy / cut buttons (cut_key /
    /// copy_key) read this so a chord acts on the same
    /// selection the buttons would.
    fn wall_bar_targets(&self) -> Vec<String> {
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
    fn unit_page_bar_ctx(&self) -> (Vec<usize>, Option<Value>, bool) {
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
    ///   card — 单页 and 内容块 are both "unit" targets.
    ///   Unsplit lazy wrappers never appear (their cards take
    ///   no selection; filtered again here so a stale selection
    ///   can never name one).
    /// - Index: the open detail's index, else the overview's
    ///   selected card.
    /// - Showroom: the open deck's entry, else the plaza wall's
    ///   selected card.
    /// Everywhere else (home, trash, settings, messages):
    /// nothing — the button greys.
    fn deckbar_delete_targets(&self) -> Vec<DelTarget> {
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
                        super::content_detail::selected_version_delete_target(st)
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
                    let all_entries = if zone == "all" {
                        self.all_zone_entries()
                    } else {
                        Vec::new()
                    };
                    for id in self.showroom.targets() {
                        match zone.as_str() {
                            "inbox" | "groups" => {}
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
                            "all" => {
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
    fn deckbar_delete_selection(&mut self, targets: Vec<DelTarget>) {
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
                            st.bind_pick = None;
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

    pub(super) fn page_footer(&mut self, ui: &mut egui::Ui) {
        // Bar height = the tool row's 36 (user ruling
        // 2026-11-30: the two fixed bars read uneven while the
        // deck bar stood taller). The separator below is drawn
        // at this bar's own top edge (r.min.y + 0.5), so it
        // follows the bar to its new height unchanged.
        egui::Panel::bottom("deck_bar")
            .exact_size(36.0)
            .frame(egui::Frame::NONE.fill(palette_color(PANEL_BG)))
            .show_separator_line(false)
            .show(ui, |ui| {
                let r = ui.max_rect();
                ui.painter().hline(
                    r.x_range(),
                    r.min.y + 0.5,
                    egui::Stroke::new(1.0, palette_color(SEPARATOR)),
                );
                ui.horizontal_centered(|ui| {
                    ui.add_space(22.0);
                    // Page-number chip (prototype #pageIdChip):
                    // the deck bar's first element, at its left
                    // end, ahead of the clipboard chip and the
                    // action group. Its number and name come
                    // from page_identity(), the single resolver.
                    // (User ruling 2026-11-27, final seat: the
                    // bottom bar's left. A content-column header
                    // strip tried earlier the same day was
                    // superseded; the strip is gone.)
                    // Prototype #pageIdChip form: a quiet badge
                    // reading "#N"; pages the user has not
                    // numbered (client-only pages, provisional
                    // default) read their page name instead.
                    let identity = self.page_identity();
                    let text = match &identity.no {
                        Some(no) => format!("#{no}"),
                        None => identity.name.clone(),
                    };
                    let font = egui::FontId::proportional(11.5);
                    let galley = ui.painter().layout_no_wrap(
                        text.clone(),
                        font.clone(),
                        palette_color(TEXT_WEAK),
                    );
                    let (badge, resp) = ui.allocate_exact_size(
                        egui::vec2(galley.size().x + 16.0, 26.0),
                        egui::Sense::hover(),
                    );
                    ui.painter().rect(
                        badge,
                        6.0,
                        palette_color(HOVER_BG),
                        egui::Stroke::new(1.0, palette_color(FIELD_BORDER)),
                        egui::StrokeKind::Inside,
                    );
                    ui.painter().text(
                        badge.center(),
                        egui::Align2::CENTER_CENTER,
                        text,
                        font,
                        palette_color(TEXT_WEAK),
                    );
                    match &identity.no {
                        Some(no) => {
                            resp.on_hover_text(format!("当前页面编号 {no} · {}", identity.name))
                        }
                        None => resp.on_hover_text(format!("当前页 · {}", identity.name)),
                    };
                    // 已选计数 (user ruling 2026-11-30): the
                    // selection count moved out of the deck-bar
                    // action group to the bar's left end,
                    // immediately right of the page-number chip
                    // (the chip stays the bar's first element;
                    // the clipboard chip below follows the
                    // count). Same sets, text and rule as the
                    // group's label had: the content wall's
                    // multi set reads 已选 N 个内容块, the index
                    // detail's effective entry set reads
                    // 已选 N 个条目, and the label renders only
                    // while a selection exists — no selection,
                    // no count (there is no 已选 0 state). The
                    // overview and showroom multi sets (same-day
                    // selection-model extension) read
                    // 已选 N 个索引 / 已选 N 份演示 here too, so
                    // every wall's count sits at this one spot.
                    let sel_count = if self.page == Page::Content {
                        match self.content.stack.top() {
                            ContentFrame::Wall(w) if !w.multi.is_empty() => {
                                Some(format!("已选 {} 个内容块", w.multi.len()))
                            }
                            ContentFrame::Unit(st) => {
                                // #31 page faces: the page
                                // multi-selection counts here
                                // too, resolved against the
                                // shown version.
                                let shown = crate::content_detail::unit_wall_shown_version(
                                    st,
                                    &self.lang_priority_codes(),
                                );
                                let pc = shown
                                    .as_ref()
                                    .map(|v| i(v, "page_count").max(0) as usize)
                                    .unwrap_or(0);
                                let targets =
                                    crate::content_detail::unit_page_targets(st, pc);
                                if targets.is_empty() {
                                    None
                                } else {
                                    Some(format!("已选 {} 页", targets.len()))
                                }
                            }
                            _ => None,
                        }
                    } else if self.page == Page::Index {
                        let targets = self.idx_entry_targets();
                        if !targets.is_empty() {
                            Some(format!("已选 {} 个条目", targets.len()))
                        } else if let IndexFrame::Overview(ov) = self.index.stack.top() {
                            // Overview multi set (selection
                            // model everywhere, 2026-11-30): the
                            // same count the deck-bar group label
                            // carried for this wall.
                            if ov.multi.is_empty() {
                                None
                            } else {
                                Some(format!("已选 {} 个索引", ov.multi.len()))
                            }
                        } else {
                            None
                        }
                    } else if self.page == Page::Showroom {
                        // Showroom wall multi set (same
                        // 2026-11-30 model extension).
                        if matches!(self.showroom.stack.top(), SrFrame::Wall)
                            && !self.showroom.multi.is_empty()
                        {
                            Some(format!("已选 {} 份演示", self.showroom.multi.len()))
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some(text) = sel_count {
                        ui.add_space(8.0);
                        ui.label(egui::RichText::new(text).color(palette_color(TEXT_WEAK)));
                    }
                    // PPT clipboard chip (prototype #deckBar's
                    // left-side tray chip): shown only while the
                    // clipboard holds pages; the text is the
                    // clipboard package's clip_badge().
                    if let Some(clip) = self.clip_badge() {
                        ui.add_space(8.0);
                        let font = egui::FontId::proportional(11.5);
                        let galley = ui.painter().layout_no_wrap(
                            clip.clone(),
                            font.clone(),
                            palette_color(TEXT_WEAK),
                        );
                        let (chip, _) = ui.allocate_exact_size(
                            egui::vec2(galley.size().x + 16.0, 26.0),
                            egui::Sense::hover(),
                        );
                        ui.painter().rect(
                            chip,
                            6.0,
                            palette_color(HOVER_BG),
                            egui::Stroke::new(1.0, palette_color(FIELD_BORDER)),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter().text(
                            chip.center(),
                            egui::Align2::CENTER_CENTER,
                            clip,
                            font,
                            palette_color(TEXT_WEAK),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(22.0);
                        self.deckbar_actions(ui);
                    });
                });
            });
    }
}
