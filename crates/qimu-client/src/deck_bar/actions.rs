//! 底栏常驻动作组（`deckbar_actions`）、占位钮与保存块。

use crate::*;
use super::*;

/// The canonical #30 wall's share subject (line XT-4,
/// gap G6): the wall's seated modules (the
/// canonical_wall_seat_targets read — each selected
/// module at the version its card face presents). One
/// seated module shares its version whole; several share
/// concatenated in selection order, the wall's one-file
/// caliber. No seats, no subject: a wall shares only
/// what it has selected (user ruling 2026-11-30).
fn canonical_wall_share_subject(
    seats: &[(String, String, String)],
) -> Option<crate::share_dialogs::ShareSubject> {
    use crate::share_dialogs::ShareSubject;
    match seats {
        [] => None,
        [(_, version_id, name)] => Some(ShareSubject::ModuleVersion {
            title: name.clone(),
            meta: "整个模块".to_string(),
            version_id: version_id.clone(),
        }),
        _ => Some(ShareSubject::ModuleVersions {
            title: format!("所选 {} 个模块", seats.len()),
            meta: "各自的当前版本".to_string(),
            version_ids: seats.iter().map(|(_, vid, _)| vid.clone()).collect(),
        }),
    }
}

/// The canonical #31 frame's share subject (line XT-4,
/// gap G6): the ACTIVE version whole when no page
/// references are picked; the picked references' pages
/// when some are — slots in the presented group's page
/// order (the canonical_delete_ctx resolution), the
/// share caliber "a selection shares only the selection,
/// in page order" (user ruling 2026-11-30). Picked
/// references the shown group no longer carries void to
/// the whole version, the way the draw voids the stale
/// selection itself. A version presenting no pages has
/// no subject.
fn canonical_unit_share_subject(
    cu: &crate::content_detail::CanonicalUnit,
) -> Option<crate::share_dialogs::ShareSubject> {
    use crate::share_dialogs::ShareSubject;
    let version = cu.selected()?;
    let name = s(&cu.module, "name");
    let title = format!("{name} · {}", version.label());
    let slots: Vec<usize> = cu
        .pages
        .iter()
        .enumerate()
        .filter(|(_, p)| cu.selected_refs.iter().any(|rid| rid == &p.reference_id))
        .map(|(slot, _)| slot)
        .collect();
    if slots.is_empty() {
        if cu.pages.is_empty() {
            return None;
        }
        let total: usize = version.page_counts.iter().map(|(_, n)| n).sum();
        let pages = if total > 0 { total } else { cu.pages.len() };
        Some(ShareSubject::ModuleVersion {
            title,
            meta: format!("{pages} 页 · 当前版本"),
            version_id: version.id.clone(),
        })
    } else {
        Some(ShareSubject::ModulePages {
            title,
            meta: format!("所选页面 · {} 页", slots.len()),
            version_id: version.id.clone(),
            slots,
        })
    }
}

/// One standing seat of the bottom bar's copy / cut pair
/// (line XT-3, gap G14): which face's clipboard operation
/// the pair mirrors in the current context. A Versions
/// seat carries the §4.5 (module, version) payload the
/// click writes into the one app clipboard, with its
/// source list — the construction the #30 wall seat, the
/// #31 face's marked-version clipboard acts and the
/// Canon light's version seat all share. An Entry seat
/// carries no payload: the click spends the canonical
/// #20.1.1 face's own service copy / cut, which reads
/// the face's active entry card itself.
enum BarClipSeat {
    Versions(
        Vec<crate::page_ref_state::ClipVersion>,
        crate::page_ref_state::ListId,
    ),
    Entry,
}

impl App {
    pub(crate) fn deckbar_actions(&mut self, ui: &mut egui::Ui) {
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
        // The canonical twin of the seat above (line VB):
        // the top Unit frame carries a canonical snapshot.
        // The five view buttons check it first — their
        // native #101 landings read the legacy detail,
        // which a canonical frame's payload never fills.
        let canon_unit_top = unit_frame_top
            && matches!(
                self.content.stack.top(),
                ContentFrame::Unit(st) if st.canonical.is_some()
            );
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
        // The content wall's multi-selection set — the
        // count, clear-selection and delete slots below read
        // it. (The bar's legacy clipboard slots that acted on
        // the wall's full target set — copy / cut / combine /
        // ungroup — retired with the legacy clipboard domain,
        // phase 6 line R4, ruling D3; the canonical wall's own
        // operations are in-face.)
        let wall_multi: Vec<String> = if self.page == Page::Content {
            match self.content.stack.top() {
                ContentFrame::Wall(w) => w.multi.clone(),
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        };
        // The #30 wall's own selection (line UF, gap G-U8):
        // while the content wall stands, the wall's anchor +
        // multi set (ContentState — the seats the wall itself
        // writes) feed the three clipboard-group slots whose
        // canonical equivalents exist: copy / cut of the ONE
        // selected module's in-use version (the §4.5
        // (module, version) payload, resolved by the same
        // seat read the toolbar seats use, line UB) and
        // combine-into-index (which seeds the build-an-index
        // session's picks in place on this wall — line XN-1,
        // ruling 2026-12-07 03:32). The version read
        // runs only in exactly that posture.
        let wall_sel: Vec<String> = if self.page == Page::Content
            && matches!(self.content.stack.top(), ContentFrame::Wall(_))
        {
            if !self.content.module_multi.is_empty() {
                self.content.module_multi.clone()
            } else if let Some(id) = &self.content.module_selected_id {
                vec![id.clone()]
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        let wall_one_version: Option<(String, String)> = if wall_sel.len() == 1 {
            self.canonical_module_seat_target(&wall_sel[0])
                .map(|(version_id, _name)| (wall_sel[0].clone(), version_id))
        } else {
            None
        };
        // The #30 wall's canonical view / export seats
        // (line WC): every selected module whose card-face
        // resolution presents a version with pages (the
        // wall seat read — one list read for the whole
        // selection) seats the five views and the export
        // pair on the canonical channels in the click
        // branches below. bar_view_target's wall arm reads
        // the legacy wall state, which the canonical wall
        // never writes — without these seats the group
        // stood dark on this face.
        let wall_seats: Vec<(String, String, String)> = if !wall_sel.is_empty() {
            self.canonical_wall_seat_targets(&wall_sel)
        } else {
            Vec::new()
        };
        let wall_seat_single: Option<(String, String)> =
            if wall_seats.len() == 1 {
                Some((wall_seats[0].0.clone(), wall_seats[0].1.clone()))
            } else {
                None
            };
        // The index face's canonical seats (line WC): the
        // open index, else the wall's selected card. The
        // five views and the export pair act on the index's
        // whole presented page sequence (the
        // views-unification construction). The light probe
        // is the head read's resolved half naming a
        // version; the click constructions re-verify
        // against the real page reads.
        let index_seat: Option<String> = if self.page == Page::Index {
            self.index
                .canonical_selected_id
                .clone()
                .or_else(|| self.index.canonical_wall_selected_id.clone())
        } else {
            None
        };
        let index_seat_live = index_seat
            .as_deref()
            .is_some_and(|id| self.canonical_index_has_pages(id));
        // The canonical light's seats (line WC): a Canon
        // light on top (the #105 canonical channel, line
        // VM) exports its whole version and edits through
        // the canonical fullscreen editor — the legacy
        // unit channels beside them read the Unit context
        // only, so both stood dead over this light. The
        // pair is (version id, module name) off the
        // light's synthesized version row.
        let canon_light: Option<(String, String)> = match self.overlays.last() {
            Some(Overlay::Light(l)) if matches!(l.ctx, LightCtx::Canon) => {
                let vid = s(&l.version, "id");
                if vid.is_empty() {
                    None
                } else {
                    Some((vid, s(&l.version, "module_name")))
                }
            }
            _ => None,
        };
        // The canonical #31 frame's export seat (line WC):
        // the ACTIVE version whole, while no page refs are
        // picked — picked refs export as the picked page
        // sequence through the subset seat below (line
        // XT-3, gap G8).
        let canon_unit_export: Option<(String, String)> = if canon_unit_top {
            match self.content.stack.top() {
                ContentFrame::Unit(st) => st.canonical.as_ref().and_then(|cu| {
                    if cu.found && cu.selected_refs.is_empty() {
                        cu.selected()
                            .map(|v| (v.id.clone(), s(&cu.module, "name")))
                    } else {
                        None
                    }
                }),
                _ => None,
            }
        } else {
            None
        };
        // The canonical #31 frame's picked-refs export
        // seat (line XT-3, gap G8): with page references
        // picked on the frame, the export pair acts on the
        // picked pages alone — the ACTIVE version's deck
        // subset at the picked references' slots in the
        // shown group (slot order, the group's own order —
        // not click order). The seat carries (version id,
        // file stem, slots); the byte assembly is
        // canon_version_subset_bytes in export.rs, pure
        // client-side over the whole-version material deck.
        let canon_unit_export_refs: Option<(String, String, Vec<usize>)> =
            if canon_unit_top {
                match self.content.stack.top() {
                    ContentFrame::Unit(st) => {
                        st.canonical.as_ref().and_then(|cu| {
                            if !cu.found || cu.selected_refs.is_empty() {
                                return None;
                            }
                            let version = cu.selected()?;
                            let mut slots: Vec<usize> = cu
                                .selected_refs
                                .iter()
                                .filter_map(|rid| {
                                    cu.pages
                                        .iter()
                                        .position(|p| &p.reference_id == rid)
                                })
                                .collect();
                            slots.sort_unstable();
                            slots.dedup();
                            if slots.is_empty() {
                                None
                            } else {
                                Some((
                                    version.id.clone(),
                                    s(&cu.module, "name"),
                                    slots,
                                ))
                            }
                        })
                    }
                    _ => None,
                }
            } else {
                None
            };
        // The clipboard group's block-building seats
        // (line XT-5, gaps G1–G4): 逐页成块 / 整组成块
        // stand on the canonical #31 frame and spend the
        // ACTIVE version's shown group's references whole
        // — the face's pages read IS the presentation-
        // language group (spec §2.2: the shown group is
        // what the global content-language preference
        // resolves to for the selected version) — through
        // the from-refs route (line XT-2), filed at the
        // module's own seat. 组合为模块 / 解除组合 stand
        // on the #30 wall's selection and spend the
        // combine route / the from-refs per-page mode plus
        // the module trash (lines XT-2 / XT-1). While the
        // build-an-index session stands, the session's own
        // top bar rules the wall and the drill face (plan
        // §0), so every seat below resolves empty then.
        let session_open = self.build_index.is_some();
        let unit_group_blocks: Option<(Vec<String>, String, String)> =
            if canon_unit_top && !session_open {
                match self.content.stack.top() {
                    ContentFrame::Unit(st) => st
                        .canonical
                        .as_ref()
                        .filter(|cu| cu.found && !cu.pages.is_empty())
                        .map(|cu| {
                            (
                                cu.pages
                                    .iter()
                                    .map(|p| p.reference_id.clone())
                                    .collect::<Vec<_>>(),
                                s(&cu.module, "group_id"),
                                s(&cu.module, "folder_id"),
                            )
                        }),
                    _ => None,
                }
            } else {
                None
            };
        // Why the block pair stands dark on the #31 frame
        // itself (a frame that never loaded canonically
        // keeps the plain placeholder instead): the session
        // owns the face, or the shown group holds no pages.
        let unit_blocks_dark: Option<&str> =
            if canon_unit_top && unit_group_blocks.is_none() {
                match self.content.stack.top() {
                    ContentFrame::Unit(st) => match &st.canonical {
                        Some(cu) if cu.found => {
                            if session_open {
                                Some(tr("新建索引会话进行中"))
                            } else {
                                Some(tr("当前版本没有页面"))
                            }
                        }
                        _ => None,
                    },
                    _ => None,
                }
            } else {
                None
            };
        let wall_here = self.page == Page::Content
            && matches!(self.content.stack.top(), ContentFrame::Wall(_));
        // Ungroup (gap G4): exactly one selected module
        // whose seat version's presented group holds more
        // than one page — a one-page module has nothing to
        // split (the original contract greys it, too).
        let ungroup_seat: Option<(String, String, String, usize)> =
            if wall_here && !session_open && wall_sel.len() == 1 {
                self.canonical_module_seat_presentation(&wall_sel[0])
                    .filter(|(_, _, pages)| *pages > 1)
                    .map(|(version_id, name, pages)| {
                        (wall_sel[0].clone(), version_id, name, pages)
                    })
            } else {
                None
            };
        // The clipboard group's canonical seats (line
        // XT-3, gap G14): the copy / cut pair mirrors the
        // in-face clipboard operation of the face in
        // front, resolved in topmost-context order. A
        // Canon light seats its own version (the light
        // presents one version whole; its module id rides
        // the light state). Under no light: the canonical
        // #31 frame seats its marked versions (the face's
        // 复制版本 / 剪切版本 payload, in mark order);
        // the canonical #20.1.1 face seats its active
        // entry (spent through the face's service copy /
        // cut at click time); the #30 wall seats its
        // selected modules — one through the single seat
        // read, several through the wall seat list (the
        // versions presenting pages, in selection order).
        // A non-Canon light seats nothing: the pair stands
        // placeholder while it is up, as the legacy faces
        // have no canonical payload.
        let light_on_top =
            matches!(self.overlays.last(), Some(Overlay::Light(_)));
        let clip_seat: Option<BarClipSeat> =
            match self.overlays.last() {
                Some(Overlay::Light(l))
                    if matches!(l.ctx, LightCtx::Canon) =>
                {
                    let version_id = s(&l.version, "id");
                    let module_id = l.unit_id.clone();
                    if version_id.is_empty() || module_id.is_empty() {
                        None
                    } else {
                        Some(BarClipSeat::Versions(
                            vec![crate::page_ref_state::ClipVersion {
                                module_id: module_id.clone(),
                                version_id,
                            }],
                            crate::page_ref_state::ListId::new(
                                crate::page_ref_state::WorkspaceKind::UnitDetail,
                                format!("module:{module_id}"),
                            ),
                        ))
                    }
                }
                _ => None,
            };
        let clip_seat = if light_on_top {
            clip_seat
        } else {
            clip_seat
                .or_else(|| {
                    if !canon_unit_top {
                        return None;
                    }
                    match self.content.stack.top() {
                        ContentFrame::Unit(st) => st
                            .canonical
                            .as_ref()
                            .filter(|cu| {
                                cu.found
                                    && !cu.clip_version_selection.is_empty()
                            })
                            .map(|cu| {
                                BarClipSeat::Versions(
                                    cu.clip_version_selection
                                        .iter()
                                        .map(|vid| {
                                            crate::page_ref_state::ClipVersion {
                                                module_id: st.unit_id.clone(),
                                                version_id: vid.clone(),
                                            }
                                        })
                                        .collect(),
                                    crate::page_ref_state::ListId::new(
                                        crate::page_ref_state::WorkspaceKind::UnitDetail,
                                        format!("module:{}", st.unit_id),
                                    ),
                                )
                            }),
                        _ => None,
                    }
                })
                .or_else(|| {
                    if self.page == Page::Index
                        && self.canonical_entry_clip_ready()
                    {
                        Some(BarClipSeat::Entry)
                    } else {
                        None
                    }
                })
                .or_else(|| {
                    if let Some((module_id, version_id)) =
                        &wall_one_version
                    {
                        Some(BarClipSeat::Versions(
                            vec![crate::page_ref_state::ClipVersion {
                                module_id: module_id.clone(),
                                version_id: version_id.clone(),
                            }],
                            crate::page_ref_state::ListId::new(
                                crate::page_ref_state::WorkspaceKind::ContentWall,
                                format!("module:{module_id}"),
                            ),
                        ))
                    } else if wall_seats.len() > 1 {
                        Some(BarClipSeat::Versions(
                            wall_seats
                                .iter()
                                .map(|(module_id, version_id, _)| {
                                    crate::page_ref_state::ClipVersion {
                                        module_id: module_id.clone(),
                                        version_id: version_id.clone(),
                                    }
                                })
                                .collect(),
                            crate::page_ref_state::ListId::new(
                                crate::page_ref_state::WorkspaceKind::ContentWall,
                                "wall:selection".to_string(),
                            ),
                        ))
                    } else {
                        None
                    }
                })
        };
        // Index-detail entry selection (user ruling
        // 2026-11-27): while the index detail is the open
        // frame, its entry wall's effective selection is a
        // deck-bar target set of its own — the count, clear,
        // delete, cut and copy slots act on it.
        // In a switched language view (langswitch line B)
        // the entry wall is read-only: the set reads empty
        // while switched, so the count / clear / copy /
        // cut / delete slots that key off it all grey out
        // together — the selection itself is also retired
        // by the switch, this is the belt to that brace.
        // Line I-2: the entry target set belonged to the
        // legacy index detail; the canonical face's entry
        // operations are in-face, so this set stands empty.
        let entry_targets: Vec<usize> = Vec::new();
        // (The #31 page target set that fed the bar's copy /
        // cut / page-delete slots retired with the legacy
        // clipboard domain, line R4 — see the wall set note
        // above; the canonical face's page operations are
        // in-face.)
        // The two walls that gained the shared selection
        // model (user ruling 2026-11-30): the index
        // overview's and the showroom wall's multi sets —
        // the count and 清空选择 slots below read them.
        // Line I-2: the index overview's multi set died
        // with the legacy wall; the canonical face's
        // selection is its own and does not feed this slot.
        let ov_multi: Vec<String> = Vec::new();
        let sr_multi: Vec<String> = if self.page == Page::Showroom {
            self.showroom.multi.clone()
        } else {
            Vec::new()
        };
        // (The paste-light probe, the combine gate and the
        // ungroup target that fed the bar's clipboard slots
        // retired with those slots, line R4.)
        let plaza_item: Option<Value> =
            if self.page == Page::Showroom
                && (self.showroom.zone == "org" || self.showroom.zone == "all")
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
        // The module info seat (line XT-7, gap G11): on the
        // content faces the bar's current object can be a
        // canonical module — the #31 frame's module, or the
        // #30 wall's single selected card — and the info
        // button opens the module panel for it (the deck
        // panel's sibling in showroom.rs). While the
        // build-an-index session stands, its top bar rules
        // the wall, so the wall seat resolves empty then.
        let module_info_id: Option<String> = if canon_unit_top {
            match self.content.stack.top() {
                ContentFrame::Unit(st) => st
                    .canonical
                    .as_ref()
                    .map(|cu| s(&cu.module, "id"))
                    .filter(|id| !id.is_empty()),
                _ => None,
            }
        } else if wall_here && !session_open && wall_sel.len() == 1 {
            Some(wall_sel[0].clone())
        } else {
            None
        };
        // The canonical cache seat (line XT-7, gap G11): a
        // canon-anchored item this library does not hold is
        // cached by LANDING it — line VZ's CanonLand
        // channel, the same flight the #211 detail
        // toolbar's 落地 button starts (the two seats share
        // the one operation; no second landing exists). A
        // held canon item and every legacy deck keep the
        // standing offline cache in the click branch below.
        // Organization reachability gates the seat: offline,
        // the item cannot land, so the button greys rather
        // than queueing a flight that cannot start.
        let canon_cache_item: Option<Value> = info_target
            .as_ref()
            .map(|(it, _)| it.clone())
            .filter(|it| {
                showroom_is_canon(it)
                    && !self.showroom_is_local(&s(it, "id"))
                    && self.org_online()
            });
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
        let share_target: Option<crate::share_dialogs::ShareSubject> =
            if let Some(st) = self.view_slots.notes.as_ref().filter(|st| {
                st.home == self.page && st.host == NotesHost::Deck
            }) {
                // The notes view over a deck (the retired
                // Present frame's branch, slot era): the deck
                // is the current whole object and the view
                // carries no page selection — the whole deck
                // shares.
                Some(crate::share_dialogs::ShareSubject::Item(st.item.clone()))
            } else if let Some((version_id, module_name)) = &canon_light {
                // The Canon light (line XT-4, gap G6): the
                // #105 canonical channel's version, whole —
                // the light's current page is a reading
                // position, not a selection (the notes
                // arm's whole-deck precedent), so the
                // version it presents shares whole.
                Some(crate::share_dialogs::ShareSubject::ModuleVersion {
                    title: module_name.clone(),
                    meta: "整个模块".to_string(),
                    version_id: version_id.clone(),
                })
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
                    Some(pg) => Some(crate::share_dialogs::ShareSubject::Pages {
                        title: format!("{} · 第 {} 页", s(&it, "title"), st.selected_page + 1),
                        meta: "演示稿所选页面 · 1 页".to_string(),
                        pages: vec![pg.clone()],
                        unit_id: None,
                    }),
                    None => Some(crate::share_dialogs::ShareSubject::Item(it)),
                }
            } else {
                match self.showroom.stack.top() {
                    SrFrame::Deck(st) => match st.selected_page.and_then(|p| {
                        deck_display_pages(st).get(p).cloned().map(|pg| (p, pg))
                    }) {
                        Some((p, pg)) => Some(crate::share_dialogs::ShareSubject::Pages {
                            title: format!("{} · 第 {} 页", s(&it, "title"), p + 1),
                            meta: "演示稿所选页面 · 1 页".to_string(),
                            pages: vec![pg],
                            unit_id: None,
                        }),
                        None => Some(crate::share_dialogs::ShareSubject::Item(it)),
                    },
                    _ => Some(crate::share_dialogs::ShareSubject::Item(it)),
                }
            }
        } else if self.page == Page::Showroom {
            self.showroom
                .selected_card
                .as_deref()
                .and_then(|id| self.find_showroom_item(id))
                .map(crate::share_dialogs::ShareSubject::Item)
        } else if self.page == Page::Index {
            // The canonical face (line SR3-d): the selected
            // canonical index is the page's whole object —
            // the subject names the module index and the
            // server forms share it under the canonical
            // value domain (item_kind "module_index"). The
            // selection is the open index while one stands,
            // else the wall's selected card (the card
            // gesture split, user ruling 2026-12-06 21:42).
            self.index
                .canonical_selected_id
                .as_deref()
                .or(self.index.canonical_wall_selected_id.as_deref())
                .and_then(|id| {
                let indexes = self
                    .call_work("GET", "/v1/module-indexes", None)
                    .ok()
                    .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
                    .unwrap_or_default();
                indexes
                    .iter()
                    .find(|ix| s(ix, "id") == id)
                    .map(|ix| crate::share_dialogs::ShareSubject::ModuleIndex {
                        title: s(ix, "name"),
                        meta: "整个索引".to_string(),
                        index_id: id.to_string(),
                    })
            })
        } else if self.page == Page::Content {
            match self.content.stack.top() {
                ContentFrame::Wall(w) => {
                    // The canonical wall's subject (line
                    // XT-4, gap G6): the wall's own
                    // selection (ContentState) resolved by
                    // the seat read above. The legacy read
                    // below never fires on this wall — the
                    // canonical wall writes no WallState
                    // selection, which is why this seat stood
                    // dark after the wall went canonical; it
                    // stands for the frame's remaining
                    // legacy consumers.
                    let canon_subject = canonical_wall_share_subject(&wall_seats);
                    if canon_subject.is_some() {
                        canon_subject
                    } else {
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
                        Some(crate::share_dialogs::ShareSubject::Pages {
                            title: if ordered.len() == 1 {
                                self.unit_name(&ordered[0])
                            } else {
                                format!("所选 {blocks} 个模块")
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
                }
                ContentFrame::Unit(st) => {
                    // The canonical frame's subject (line
                    // XT-4, gap G6): the ACTIVE version
                    // whole, or its picked references' pages
                    // (canonical_unit_share_subject). The
                    // legacy resolver below reads the frame
                    // detail's renditions, which a canonical
                    // payload never carries, so it could
                    // only ever answer None on this frame.
                    let canon_subject = st
                        .canonical
                        .as_ref()
                        .filter(|cu| cu.found)
                        .and_then(canonical_unit_share_subject);
                    if canon_subject.is_some() {
                        canon_subject
                    } else {
                        crate::content_detail::resolve_unit_share(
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
                        crate::share_dialogs::ShareSubject::Version {
                            title,
                            meta,
                            unit_id,
                            version,
                            only_page,
                        }
                    },
                        )
                    }
                },
            }
        } else if self.page == Page::Products {
            match self.products.stack.top() {
                ProductsFrame::Detail(st) => {
                    let p = &st.detail["product"];
                    Some(crate::share_dialogs::ShareSubject::Product {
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
                    .map(|p| crate::share_dialogs::ShareSubject::Product {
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
        } else if self.page == Page::Index {
            "分享给…（先选中一个索引）"
        } else if self.page == Page::Content
            && matches!(self.content.stack.top(), ContentFrame::Wall(_))
            && wall_sel.is_empty()
        {
            "分享给…（先选中要分享的模块）"
        } else if self.page == Page::Content {
            "分享给…（模块尚无可分享的版本）"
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
        } else if self.page == Page::Index {
            "先选中一个索引"
        } else if self.page == Page::Content
            && matches!(self.content.stack.top(), ContentFrame::Wall(_))
        {
            "先选中要打开的模块"
        } else if self.page == Page::Content {
            "模块尚无可打开的版本"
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
        if canon_light.is_some() {
            // 编辑这一页 over a canonical light (line WC):
            // the canonical fullscreen editor is the door.
            // (The legacy Unit door retired with the old
            // editor chain, line XJ.)
            if ChromeIcons
                .tool(ui, ChromeIcon::Doc, "编辑这一页", true, false, true)
                .clicked()
            {
                self.open_canon_light_editor();
            }
        }
        tool_vsep(ui);
        // The five views' canonical seats (line WC): the
        // #30 wall and the index face light the group on
        // their own targets beside the page-scoped target.
        // Play / Presenter / Notes act on ONE version's
        // channel — a single seated wall module, or the
        // index's assembled deck — while 缩略 / 普通 take
        // concatenated page targets and so also seat a
        // multi-module wall selection. Line XT-3 (gap G9):
        // Play / Presenter / Notes take the multi-module
        // wall selection too — Play / Presenter over the
        // seated versions concatenated into one deck,
        // Notes over the seats' note parts concatenated —
        // so their predicates read the whole seat list,
        // not just the single seat.
        // The recycle bin's read-only preview seat (line
        // XT-7, gap G12): exactly one selected trashed
        // version seats the five views and the export pair
        // on that version. Its data reads whole through
        // the canonical version channels — a trashed
        // version's reads answer like a live one's; only
        // its writes are gone — and every landing is a
        // preview: the notes slot is built with an empty
        // canonical save base, so its rows render read-only
        // and a note edit saves nothing, and the Canon
        // light refuses trashed versions outright, so no
        // editor door opens over bin content. The bin's
        // share stays dark by standing ruling (a trashed
        // object is not shared) — untouched here.
        let trash_seat: Option<(String, String)> =
            if self.page == Page::Trash && self.trash.selected.len() == 1 {
                let version_id =
                    self.trash.selected.iter().next().unwrap().clone();
                self.trash
                    .rows
                    .iter()
                    .find(|r| r.version_id == version_id)
                    .map(|r| {
                        (
                            version_id.clone(),
                            format!("{} · {}", r.module_name, r.version_label()),
                        )
                    })
            } else {
                None
            };
        let play_seat = page_view_target.is_some()
            || !wall_seats.is_empty()
            || index_seat_live
            || trash_seat.is_some();
        let thumb_seat = page_view_target.is_some()
            || !wall_seats.is_empty()
            || index_seat_live
            || trash_seat.is_some();
        let notes_seat = page_view_target.is_some()
            || !wall_seats.is_empty()
            || index_seat_live
            || trash_seat.is_some();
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
                play_seat,
                presenting_play,
                true,
            )
            .clicked()
        {
            if canon_unit_top {
                // Canonical module (line VB): the show
                // assembles from the local material channel
                // over the ACTIVE version — the Pages
                // target's own opener resolves legacy page
                // payloads, which canonical pages are not.
                self.open_canonical_show_for_top_frame(DcMode::Play);
            } else if let Some((module_id, version_id)) = &wall_seat_single {
                // #30 wall, one module (line WC): the show
                // over the seat version's snapshot — the
                // version the wall card presents.
                if let Some(cu) =
                    self.canonical_snapshot_for_seat(module_id, version_id)
                {
                    self.open_canonical_show_for_snapshot(&cu, DcMode::Play);
                }
            } else if wall_seats.len() > 1 {
                // #30 wall, several modules (line XT-3,
                // gap G9): the seated versions concatenated
                // into one deck, played as one sequence —
                // the index show's landing shape over the
                // wall's own seat list.
                self.open_canonical_wall_show(&wall_seats, DcMode::Play);
            } else if let Some(index_id) = &index_seat {
                // The index face (line WC): the index plays
                // as the deck its entries resolve to.
                self.open_canonical_index_show(index_id, DcMode::Play);
            } else if let Some((version_id, title)) = &trash_seat {
                // The bin's preview (line XT-7, gap G12):
                // the show over the trashed version's own
                // material channel — the version-show
                // construction the #31 doors use.
                self.open_canonical_version_show(title, version_id, DcMode::Play);
            } else if let Some(target) = &page_view_target {
                self.open_show_view(ui, target, DcMode::Play);
            }
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Presenter,
                "演示者视图",
                play_seat,
                presenting_presenter,
                true,
            )
            .clicked()
        {
            if canon_unit_top {
                // Canonical module (line VB): same channel
                // as Play above, presenter mode.
                self.open_canonical_show_for_top_frame(DcMode::Presenter);
            } else if let Some((module_id, version_id)) = &wall_seat_single {
                // #30 wall, one module (line WC): same
                // channel as Play above, presenter mode.
                if let Some(cu) =
                    self.canonical_snapshot_for_seat(module_id, version_id)
                {
                    self.open_canonical_show_for_snapshot(&cu, DcMode::Presenter);
                }
            } else if wall_seats.len() > 1 {
                // #30 wall, several modules (line XT-3,
                // gap G9): same channel as Play above,
                // presenter mode.
                self.open_canonical_wall_show(&wall_seats, DcMode::Presenter);
            } else if let Some(index_id) = &index_seat {
                // The index face (line WC): same channel as
                // Play above, presenter mode.
                self.open_canonical_index_show(index_id, DcMode::Presenter);
            } else if let Some((version_id, title)) = &trash_seat {
                // The bin's preview (line XT-7, gap G12):
                // same channel as Play above, presenter mode.
                self.open_canonical_version_show(title, version_id, DcMode::Presenter);
            } else if let Some(target) = &page_view_target {
                self.open_show_view(ui, target, DcMode::Presenter);
            }
        }
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Notes,
                "备注视图",
                notes_seat,
                lit == Some(ViewKind::Notes),
                true,
            )
            .clicked()
        {
            if canon_unit_top {
                // Canonical module (line VB): the notes
                // slot over the ACTIVE version's canonical
                // pages — the native #101 landing below
                // reads the legacy detail this frame's
                // payload never fills. The light closes
                // first, the same disposition as the seats
                // below.
                self.close_light();
                self.open_canonical_notes_for_top_frame();
            } else if let Some((module_id, version_id)) = &wall_seat_single {
                // #30 wall, one module (line WC): the notes
                // slot over the seat version's snapshot —
                // the same construction as the #31 seat.
                self.close_light();
                if let Some(cu) =
                    self.canonical_snapshot_for_seat(module_id, version_id)
                {
                    self.open_canonical_notes_for_snapshot(&cu);
                }
            } else if wall_seats.len() > 1 {
                // #30 wall, several modules (line XT-3,
                // gap G9): the notes slot over the seats'
                // concatenated parts — each seat snapshot
                // contributes its shown group's pages,
                // titles and note references (keyed by
                // (version, slot), collision-free across
                // seats), the index notes construction's
                // cross-entry shape over the wall's seats.
                self.close_light();
                self.open_canonical_wall_notes(&wall_seats);
            } else if let Some(index_id) = &index_seat {
                // The index face (line WC): the notes slot
                // over the index's whole presented sequence,
                // its note references keyed per entry
                // version.
                self.close_light();
                if let Some((name, pages, titles, canon_notes)) =
                    self.canonical_index_view_parts(index_id)
                {
                    let st = self.build_canonical_pages_notes(
                        &name,
                        &pages,
                        titles,
                        canon_notes,
                    );
                    self.install_notes_slot(st);
                }
            } else if let Some((version_id, title)) = &trash_seat {
                // The bin's preview (line XT-7, gap G12):
                // the notes slot over the trashed version's
                // pages with an empty canonical save base —
                // read-only rows, nothing to write back.
                self.close_light();
                self.open_trash_notes(version_id, title);
            } else if unit_frame_top {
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
                thumb_seat,
                lit == Some(ViewKind::Thumbnails),
                true,
            )
            .clicked()
        {
            if canon_unit_top {
                // Canonical module (line VB): the unified
                // thumbnails slot over the page-scoped Pages
                // target (the ACTIVE version's shown-language
                // pages) — the native #101 landing below
                // reads the legacy detail. The light closes
                // first, the same disposition as the seats
                // below.
                self.close_light();
                if let Some(target) = &page_view_target {
                    self.open_view(ui, ViewKind::Thumbnails, target);
                }
            } else if !wall_seats.is_empty() {
                // #30 wall (line WC): the thumbnails slot
                // over the seated modules' concatenated
                // page target — one module or several, the
                // wall caliber.
                self.close_light();
                if let Some(target) = self.wall_view_target(&wall_seats) {
                    self.open_view(ui, ViewKind::Thumbnails, &target);
                }
            } else if let Some(index_id) = &index_seat {
                // The index face (line WC): the thumbnails
                // slot over the index's whole presented
                // sequence.
                self.close_light();
                if let Some(target) = self.index_view_target(index_id) {
                    self.open_view(ui, ViewKind::Thumbnails, &target);
                }
            } else if let Some((version_id, title)) = &trash_seat {
                // The bin's preview (line XT-7, gap G12):
                // the thumbnails slot over the trashed
                // version's page sequence.
                self.close_light();
                if let Some(target) = self.trash_view_target(version_id, title) {
                    self.open_view(ui, ViewKind::Thumbnails, &target);
                }
            } else if unit_frame_top {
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
                page_view_target.is_some()
                    || self.normal_here()
                    || !wall_seats.is_empty()
                    || index_seat_live
                    || trash_seat.is_some(),
                lit == Some(ViewKind::Normal),
                true,
            )
            .clicked()
        {
            if let Some((version_id, title)) = &trash_seat {
                // The bin's preview (line XT-7, gap G12):
                // the normal slot over the trashed version's
                // page sequence.
                self.close_light();
                if let Some(target) = self.trash_view_target(version_id, title) {
                    self.open_view(ui, ViewKind::Normal, &target);
                }
            } else if !wall_seats.is_empty() || index_seat.is_some() {
                // The canonical seats (line WC): the normal
                // slot over the concatenated page target —
                // the #30 wall's seated modules, or the
                // index's whole presented sequence. A seat
                // whose pages no longer resolve falls
                // through to the standing target below.
                let seat_target = if !wall_seats.is_empty() {
                    self.wall_view_target(&wall_seats)
                } else {
                    self.index_view_target(index_seat.as_deref().unwrap_or_default())
                };
                if let Some(target) = seat_target {
                    self.close_light();
                    self.open_view(ui, ViewKind::Normal, &target);
                } else if let Some(target) = &page_view_target {
                    self.close_light();
                    self.open_view(ui, ViewKind::Normal, target);
                }
            } else if let Some(target) = &page_view_target {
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
        // Line I-2: the detail-index export context was the
        // legacy detail's; the canonical face exports in-face.
        let detail_index: Option<(Value, String, String, bool, String)> = None;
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
        let index_wall = false;
        let index_wall_has_targets = false;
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
        // Single-object exports gate the pair exactly
        // like a running batch (interact audit D1): while
        // one flies, both buttons grey out and the flying
        // kind reads 导出中… — a second click can no
        // longer queue a second full production (and a
        // second save dialog) behind the first.
        let (single_pdf, single_pptx) = self.single_export_in_flight();
        // The canonical seats (line WC) gate on the same
        // flight discipline as every other export context.
        let canon_export_live = self.export_batch.is_none()
            && !single_pdf
            && !single_pptx
            && (canon_light.is_some()
                || canon_unit_export.is_some()
                || canon_unit_export_refs.is_some()
                || !wall_seats.is_empty()
                || index_seat_live
                || trash_seat.is_some());
        let export_enabled = self.export_batch.is_none()
            && !single_pdf
            && !single_pptx
            && (deck_open
                || !wall_items.is_empty()
                || detail_index.is_some()
                || index_wall_has_targets
                || unit_ctx.is_some())
            || canon_export_live;
        let pdf_label = if single_pdf
            || matches!(&self.export_batch, Some(b) if b.kind == "pdf")
        {
            "导出中…"
        } else {
            "导出 PDF"
        };
        let pptx_label = if single_pptx
            || matches!(&self.export_batch, Some(b) if b.kind == "pptx")
        {
            "导出中…"
        } else {
            "导出 PPTX"
        };
        if ChromeIcons
            .tool(ui, ChromeIcon::Pdf, pdf_label, export_enabled, false, true)
            .clicked()
        {
            if self.export_canon_seat(
                "pdf",
                &canon_light,
                &canon_unit_export,
                &canon_unit_export_refs,
                &wall_seats,
                &index_seat,
                &trash_seat,
            ) {
                // A canonical posture claimed the export
                // (line WC): the Canon light's version, the
                // canonical #31 frame's active version, the
                // #30 wall's seated modules, or the index
                // face's seated index.
            } else if unit_ctx.is_some() {
                if let Some((specs, stem)) = self.resolve_unit_export() {
                    self.export_unit_pages_pdf(&specs, &stem);
                }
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
                if let Some(pages) = self.deck_switched_export_pages() {
                    // Switched language view (langswitch
                    // follow-up, user ruling 2026-12-03):
                    // the deck's displayed (switched) pages,
                    // through the explicit entry-set channel;
                    // notes stay out, the standing slides-form
                    // caliber (try_pdf_local assembles the
                    // by-id deck the same way).
                    let stem = s(&item, "title");
                    self.export_entry_set_pdf(&pages, &stem, false);
                } else {
                    self.export_showroom_pdf(&item, "slides", None);
                }
            }
        }
        if ChromeIcons
            .tool(ui, ChromeIcon::Export, pptx_label, export_enabled, false, true)
            .clicked()
        {
            if self.export_canon_seat(
                "pptx",
                &canon_light,
                &canon_unit_export,
                &canon_unit_export_refs,
                &wall_seats,
                &index_seat,
                &trash_seat,
            ) {
                // A canonical posture claimed the export
                // (line WC) — see the PDF seat above.
            } else if unit_ctx.is_some() {
                if let Some((specs, stem)) = self.resolve_unit_export() {
                    self.export_unit_pages_pptx(&specs, &stem);
                }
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
                if let Some(pages) = self.deck_switched_export_pages() {
                    // Switched language view (langswitch
                    // follow-up, user ruling 2026-12-03):
                    // the deck's displayed (switched) pages,
                    // through the explicit entry-set channel;
                    // notes ride along, the standing deck
                    // PPTX caliber (export_showroom_pptx
                    // assembles the by-id deck with notes).
                    let stem = s(&item, "title");
                    self.export_entry_set_pptx(&pages, &stem, true);
                } else {
                    self.export_showroom_pptx(&item);
                }
            }
        }
        tool_vsep(ui);
        if editing {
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
        // consolidation ruling) once held the bar's entries
        // for the two pastes, copy, cut, the two combines
        // and ungroup — all of them clip_* methods of the
        // legacy clipboard domain. Their handlers retired
        // with that domain (phase 6 line R4, ruling D3):
        // the surfaces they acted on are canonical now, and
        // the canonical faces run their copy / cut / paste
        // through the unified clipboard in-face. The seven
        // slots themselves stay (user ruling 2026-12-06,
        // line R4-FIX — the full-set ruling: a picked slot
        // may stand placeholder but is never deleted), so
        // they render as placeholders in their old seats
        // below and light up when a canonical equivalent
        // lands. Copy / cut lit on the content wall (line
        // UF, gap G-U8; coverage completed by line XT-3,
        // gap G14) and combine-into-index beside them
        // (rerouted by line XN-1); the last four — the two
        // block-builders, combine-into-module and ungroup —
        // lit with line XT-5 (gaps G1–G4), each on its own
        // face; off their faces the slots still stand
        // placeholder. What remains live of the group is
        // 清空选择 and 删除 below.
        // The bar lays out right-to-left, so the slots are
        // added in reverse of their reading order — read
        // visually (left to right) the group is: 清空选择 ·
        // 删除 · 组合为模块 · 组合为索引 · 解除组合 ·
        // 剪切 · 复制 · 整组成块 · 逐页成块.
        // 逐页成块 / 整组成块 (line XT-5, gaps G1 / G2):
        // on the canonical #31 frame the pair spends the
        // shown (presentation-language) group's references
        // through the from-refs route — per-page: one new
        // module per page; as-group: one new module holding
        // the whole group. The source version is untouched
        // (the products reference the same page entities)
        // and the products file at the module's own seat.
        // On the frame with nothing to build from, the pair
        // greys with the reason on hover; off the frame the
        // slots stand placeholder, as they have since
        // R4-FIX.
        if let Some((refs, group_id, folder_id)) = &unit_group_blocks {
            let count = refs.len();
            if ChromeIcons
                .tool(
                    ui,
                    ChromeIcon::PasteSplit,
                    &craft_i18n::fmt(
                        tr("逐页成块：将当前版本的 {count} 页各成一个模块"),
                        &[("count", &count.to_string())],
                    ),
                    true,
                    false,
                    true,
                )
                .clicked()
            {
                self.deckbar_blocks_from_refs(
                    "per_page",
                    refs.clone(),
                    group_id.clone(),
                    folder_id.clone(),
                );
            }
            if ChromeIcons
                .tool(
                    ui,
                    ChromeIcon::PasteGroup,
                    &craft_i18n::fmt(
                        tr("整组成块：将当前版本的 {count} 页合为一个模块"),
                        &[("count", &count.to_string())],
                    ),
                    true,
                    false,
                    true,
                )
                .clicked()
            {
                self.deckbar_blocks_from_refs(
                    "group",
                    refs.clone(),
                    group_id.clone(),
                    folder_id.clone(),
                );
            }
        } else if let Some(reason) = unit_blocks_dark {
            let _ = ChromeIcons.tool(
                ui,
                ChromeIcon::PasteSplit,
                &craft_i18n::fmt(tr("逐页成块：{reason}"), &[("reason", reason)]),
                false,
                false,
                true,
            );
            let _ = ChromeIcons.tool(
                ui,
                ChromeIcon::PasteGroup,
                &craft_i18n::fmt(tr("整组成块：{reason}"), &[("reason", reason)]),
                false,
                false,
                true,
            );
        } else {
            self.deckbar_placeholder(
                ui,
                ChromeIcon::PasteSplit,
                "逐页成块：将当前版本的每页各成一个模块",
            );
            self.deckbar_placeholder(
                ui,
                ChromeIcon::PasteGroup,
                "整组成块：将当前版本的各页合为一个模块",
            );
        }
        // Copy / cut (line UF, gap G-U8; coverage
        // completed by line XT-3, gap G14): the pair
        // mirrors the in-face clipboard operation of the
        // face in front (the clip_seat resolved above) —
        // the #30 wall's selected modules (one, line UF;
        // several, line XT-3), the canonical #31 frame's
        // marked versions, the canonical #20.1.1 face's
        // active entry, a Canon light's version. The
        // payload is the §4.5 (module, version) form (or
        // the entry form on #20.1.1), written into the
        // same one app clipboard the faces spend; a #20
        // paste turns a versions payload into entries
        // pinned at those versions, and a cut degrades to
        // a copy there (the version never leaves its
        // module). Everywhere else the slots stand
        // placeholder, as they have since R4-FIX.
        if let Some(seat) = &clip_seat {
            if ChromeIcons
                .tool(ui, ChromeIcon::CopyPpt, "复制到 PPT 剪贴板", true, false, true)
                .clicked()
            {
                self.deckbar_clip_seat(false, seat);
            }
            if ChromeIcons
                .tool(ui, ChromeIcon::Cut, "剪切到 PPT 剪贴板", true, false, true)
                .clicked()
            {
                self.deckbar_clip_seat(true, seat);
            }
        } else {
            self.deckbar_placeholder(ui, ChromeIcon::CopyPpt, "复制到 PPT 剪贴板");
            self.deckbar_placeholder(ui, ChromeIcon::Cut, "剪切到 PPT 剪贴板");
        }
        // 解除组合 (line XT-5, gap G4): on the #30 wall
        // with exactly one module selected whose seat
        // version presents more than one page — the split
        // spends the presented group's references through
        // the from-refs per-page mode, then the original
        // module goes to the module trash (line XT-1) with
        // its other language groups aboard, whole-module
        // restorable. On the wall without a splittable
        // selection the slot greys with the reason on
        // hover; off the wall it stands placeholder.
        if let Some((module_id, _version_id, name, pages)) = &ungroup_seat {
            if ChromeIcons
                .tool(
                    ui,
                    ChromeIcon::Split,
                    &craft_i18n::fmt(
                        tr("解除组合：将「{name}」的 {pages} 页各成一个单页模块，原模块移入回收站"),
                        &[("name", name), ("pages", &pages.to_string())],
                    ),
                    true,
                    false,
                    true,
                )
                .clicked()
            {
                self.deckbar_ungroup_module(module_id.clone());
            }
        } else if wall_here {
            let tip = if session_open {
                "解除组合：新建索引会话进行中"
            } else if wall_sel.len() > 1 {
                "解除组合：请选择一个模块"
            } else if wall_sel.len() == 1 {
                "解除组合：单页模块不可拆分"
            } else {
                "解除组合：将多页模块拆为单页块"
            };
            let _ = ChromeIcons.tool(ui, ChromeIcon::Split, tip, false, false, true);
        } else {
            self.deckbar_placeholder(ui, ChromeIcon::Split, "解除组合：将多页模块拆为单页块");
        }
        // Combine-into-index (line UF, gap G-U8; rerouted by
        // line XN-1): lit on the content wall with modules
        // selected — it opens the build-an-index session in
        // place on this wall (user ruling 2026-12-07 03:32)
        // with the selected modules preset as follow-latest
        // picks; the session's top bar takes the name and
        // the order, a drill into #31 pins versions, and
        // its finish creates the index through the standing
        // write path. The seat's lighting gate (a selection
        // stands) is unchanged; only the landing moved off
        // the retired-at-XN-4 create dialog.
        if !wall_sel.is_empty() {
            if ChromeIcons
                .tool(
                    ui,
                    ChromeIcon::NewIndex,
                    "组合为索引：将选中的多个模块组合为一个新索引",
                    true,
                    false,
                    true,
                )
                .clicked()
            {
                let seat = self
                    .index
                    .canonical_folder
                    .clone()
                    .filter(|f| !f.is_empty());
                let preset: Vec<crate::index::CanonicalPick> = wall_sel
                    .iter()
                    .map(|id| crate::index::CanonicalPick {
                        module_id: id.clone(),
                        version_id: None,
                    })
                    .collect();
                let count = preset.len();
                self.build_index_open(seat, preset);
                self.msg = format!(
                    "已带 {count} 个模块进入新建索引：在顶部横条里调整顺序、填名后点完成即建"
                );
            }
        } else {
            self.deckbar_placeholder(
                ui,
                ChromeIcon::NewIndex,
                "组合为索引：将选中的多个模块组合为一个新索引",
            );
        }
        // 组合为模块 (line XT-5, gap G3): on the #30 wall
        // with at least two modules selected — the combine
        // route builds ONE new module from the selected
        // modules' seat versions and keeps every source
        // whole (the opposite of a merge; never routed
        // through one). On the wall with fewer picked the
        // slot greys with the reason on hover; off the wall
        // it stands placeholder.
        if wall_here && !session_open && wall_sel.len() >= 2 {
            let count = wall_sel.len();
            if ChromeIcons
                .tool(
                    ui,
                    ChromeIcon::Combine,
                    &craft_i18n::fmt(
                        tr("组合为模块：将选中的 {count} 个模块组合为一个新模块"),
                        &[("count", &count.to_string())],
                    ),
                    true,
                    false,
                    true,
                )
                .clicked()
            {
                self.deckbar_combine_modules(&wall_sel);
            }
        } else if wall_here {
            let tip = if session_open {
                "组合为模块：新建索引会话进行中"
            } else {
                "组合为模块：请选择至少两个模块"
            };
            let _ = ChromeIcons.tool(ui, ChromeIcon::Combine, tip, false, false, true);
        } else {
            self.deckbar_placeholder(
                ui,
                ChromeIcon::Combine,
                "组合为模块：将选中的多个模块组合为一个新模块",
            );
        }
        // sdDel — wired on every page (user ruling 2026-11-25):
        // whatever object the current context has selected is
        // the target — a showroom entry (open deck or plaza
        // card), an index (open detail or overview selection),
        // wall blocks (单页 and 模块 alike), or, in the open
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
        // The canonical #31 page-ref selection (line WC):
        // with refs picked on a canonical frame the button
        // deletes the REFERENCES — the Delete key's own
        // precedence, mirrored here so key and button never
        // disagree (before this line the button fell
        // through to the frame target and the refs stayed).
        let canon_refs_count = self
            .canonical_delete_ctx()
            .map(|(_, _, ids)| ids.len());
        let (del_tip, del_enabled) = if let Some(n) = canon_refs_count {
            (format!("删除选中的 {n} 条页面引用"), true)
        } else if !entry_targets.is_empty() {
            (
                format!("删除选中的 {} 个条目", entry_targets.len()),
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
            // The canonical page-ref selection claims the
            // click first (line WC) — the same helper the
            // Delete key spends; only a miss falls through
            // to the target batch.
            if !self.deckbar_delete_canonical_refs() {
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
                    || !wall_sel.is_empty()
                    || !entry_targets.is_empty()
                    || !ov_multi.is_empty()
                    || !sr_multi.is_empty()
                    || (self.page == Page::Index
                        && self.index.canonical_wall_selected_id.is_some())
                    || (self.page == Page::Trash && !self.trash.selected.is_empty()),
                false,
                true,
            )
            .clicked()
        {
            if let ContentFrame::Wall(w) = self.content.stack.top_mut() {
                w.multi.clear();
            }
            // The #30 canonical wall's selection (line
            // WC): it lives in ContentState, not the legacy
            // wall fields above — clearing drops the anchor
            // and the multi set the copy / cut / combine
            // seats read.
            if self.page == Page::Content
                && matches!(self.content.stack.top(), ContentFrame::Wall(_))
            {
                self.content.module_multi.clear();
                self.content.module_selected_id = None;
            }
            if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                st.page_anchor = None;
                st.page_sel.clear();
            }
            if matches!(self.showroom.stack.top(), SrFrame::Wall) {
                self.showroom.selected_card = None;
                self.showroom.multi.clear();
            }
            // The canonical index wall's anchor (line WC):
            // the wall selection is the face's own field —
            // clearing it leaves an open index standing
            // (closing is the back button's rung, not this
            // slot's).
            if self.page == Page::Index {
                self.index.canonical_wall_selected_id = None;
            }
            // The recycle bin's batch selection (line WC):
            // the bin's own batch bar spends the same set;
            // the bar's clear drops it whole.
            if self.page == Page::Trash {
                self.trash.selected.clear();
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
        let info_label = if info_target.is_none() && module_info_id.is_some() {
            "模块信息"
        } else {
            "演示稿信息"
        };
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Info,
                info_label,
                info_target.is_some() || module_info_id.is_some(),
                false,
                true,
            )
            .clicked()
        {
            // A finished deck outranks the module seat (the
            // deck is the whole object of its page); the
            // module seat stands on the content faces, where
            // no deck target exists (line XT-7, gap G11).
            if let Some((it, pgs)) = info_target.clone() {
                self.open_deck_info(&it, pgs);
            } else if let Some(module_id) = module_info_id.clone() {
                self.open_module_info(&module_id);
            }
        }
        // sdCache — the prototype's sdPull slot (T6 ruling
        // 2026-11-24: the slot is 缓存, not a save-to-library
        // action — the prototype itself was wrong). Accent-filled
        // while the open deck sits in the local cache (the same
        // cache-entry probe the deck header uses); clicking
        // (re)caches through the deck header's own cache handler.
        if ChromeIcons
            .tool(
                ui,
                ChromeIcon::Cache,
                "缓存到本地",
                deck_open || canon_cache_item.is_some(),
                cached,
                true,
            )
            .clicked()
        {
            if let Some(it) = canon_cache_item.clone() {
                // The CanonLand landing (line VZ, spent by
                // line XT-7 for gap G11): the presentation
                // lands into the local library — the
                // flight's own finish speaks, and the
                // library refresh follows it.
                self.land_presentation(&it);
            } else if let Some(deck_item) = item.clone() {
                self.cache_showroom_deck(&deck_item);
            }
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
                use crate::share_dialogs::ShareSubject;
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
                            ShareSubject::ModuleIndex {
                                title,
                                meta,
                                index_id,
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
                            // Canonical module subjects (line
                            // XT-4): no server form reads the
                            // id (they have no referent); a
                            // whole version / picked pages name
                            // their version for the dialog
                            // state, a multi-module sequence
                            // names none.
                            ShareSubject::ModuleVersion {
                                title,
                                meta,
                                version_id,
                            } => (version_id.clone(), title.clone(), meta.clone()),
                            ShareSubject::ModuleVersions {
                                title, meta, ..
                            } => (String::new(), title.clone(), meta.clone()),
                            ShareSubject::ModulePages {
                                title,
                                meta,
                                version_id,
                                ..
                            } => (version_id.clone(), title.clone(), meta.clone()),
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

    /// The #30 wall's combined view target (line WC):
    /// each seated module's snapshot pinned to its seat
    /// version, the shown groups concatenated in selection
    /// order — the wall caliber the legacy multi-selection
    /// views spent. One module keeps its own target title;
    /// several read 所选 N 个模块. Runs inside click
    /// branches only (a snapshot load per module is not a
    /// per-frame cost).
    fn wall_view_target(
        &mut self,
        seats: &[(String, String, String)],
    ) -> Option<BarViewTarget> {
        let mut pages: Vec<ShowroomPage> = Vec::new();
        let mut single_title = String::new();
        for (module_id, version_id, _) in seats {
            let Some(cu) = self.canonical_snapshot_for_seat(module_id, version_id)
            else {
                continue;
            };
            if let Some(BarViewTarget::Pages {
                title,
                pages: ps,
            }) = crate::content_detail::canonical_pages_bar_target(&cu)
            {
                if seats.len() == 1 {
                    single_title = title;
                }
                pages.extend(ps);
            }
        }
        if pages.is_empty() {
            return None;
        }
        let title = if seats.len() == 1 {
            single_title
        } else {
            format!("所选 {} 个模块", seats.len())
        };
        Some(BarViewTarget::Pages { title, pages })
    }

    /// The #30 wall's multi-module show (line XT-3, gap
    /// G9): the seated versions' material decks
    /// concatenated into one deck (the wall export's
    /// one-file assembly, canon_versions_deck_bytes) and
    /// fed to the hosted show — the index show's landing
    /// shape (open_deck_views over assembled bytes) over
    /// the wall's seat list. The page count is read back
    /// off the assembled deck, the same slide read the
    /// assembly itself performs per version.
    fn open_canonical_wall_show(
        &mut self,
        seats: &[(String, String, String)],
        mode: DcMode,
    ) {
        let ids: Vec<String> =
            seats.iter().map(|(_, vid, _)| vid.clone()).collect();
        match self.canon_versions_deck_bytes(&ids) {
            Ok(bytes) => {
                let count = qimu_core::pptx::Package::load(&bytes)
                    .ok()
                    .and_then(|p| qimu_core::pptx::slides(&p).ok())
                    .map(|v| v.len())
                    .unwrap_or(0);
                if count == 0 {
                    self.say(format!("{}：{}", tr("演示失败"), tr("没有可演示的页面")));
                    return;
                }
                let title = format!("所选 {} 个模块", seats.len());
                self.open_deck_views(&title, &bytes, count as i64, mode, 0);
            }
            Err(e) => {
                self.say(format!("{}：{e}", tr("演示失败")));
            }
        }
    }

    /// The #30 wall's multi-module notes (line XT-3, gap
    /// G9): each seat's snapshot contributes its shown
    /// group's note parts (canonical_notes_parts — the
    /// single seat's own construction), concatenated in
    /// seat order; the note references stay keyed by
    /// (version, slot), so seats never collide — the
    /// index notes seat's cross-entry concatenation over
    /// the wall's seats. A seat whose snapshot no longer
    /// resolves drops out; no parts at all, no slot.
    fn open_canonical_wall_notes(
        &mut self,
        seats: &[(String, String, String)],
    ) {
        let mut pages: Vec<ShowroomPage> = Vec::new();
        let mut titles: Vec<String> = Vec::new();
        let mut canon_notes: std::collections::HashMap<
            (String, usize),
            crate::CanonNoteRef,
        > = std::collections::HashMap::new();
        for (module_id, version_id, _) in seats {
            let Some(cu) =
                self.canonical_snapshot_for_seat(module_id, version_id)
            else {
                continue;
            };
            let Some((_, ps, ts, ns)) =
                crate::content_detail::canonical_notes_parts(&cu)
            else {
                continue;
            };
            pages.extend(ps);
            titles.extend(ts);
            canon_notes.extend(ns);
        }
        if pages.is_empty() {
            return;
        }
        let title = format!("所选 {} 个模块", seats.len());
        let st = self.build_canonical_pages_notes(
            &title,
            &pages,
            titles,
            canon_notes,
        );
        self.install_notes_slot(st);
    }

    /// The index face's view target (line WC): the
    /// index's whole presented page sequence as one Pages
    /// target, titled with the index's name.
    fn index_view_target(&mut self, index_id: &str) -> Option<BarViewTarget> {
        let (name, pages, _, _) = self.canonical_index_view_parts(index_id)?;
        Some(BarViewTarget::Pages {
            title: name,
            pages,
        })
    }

    /// One trashed version's presented pages (line XT-7,
    /// gap G12): the version pages read — it answers for
    /// trashed versions exactly like live ones (only the
    /// writes distinguish them), in the content-language
    /// preference, resolved along the base-language chain
    /// by the route.
    fn trash_version_pages(
        &mut self,
        version_id: &str,
    ) -> Vec<crate::content_detail::CanonicalPage> {
        let requested = self.pref_lang();
        let Ok(resp) = self.call_work(
            "GET",
            &format!("/v1/module-versions/{version_id}/pages?language={requested}"),
            None,
        ) else {
            return Vec::new();
        };
        let (_resolved, _fallback, pages) =
            crate::content_detail::canonical_pages_from(&resp);
        pages
    }

    /// The bin preview's page target (line XT-7, gap G12):
    /// the trashed version's presented group as one Pages
    /// target — the sequence slots carry the version id,
    /// so the views' own canonical channels render them.
    fn trash_view_target(
        &mut self,
        version_id: &str,
        title: &str,
    ) -> Option<BarViewTarget> {
        let pages = self.trash_version_pages(version_id);
        if pages.is_empty() {
            return None;
        }
        Some(BarViewTarget::Pages {
            title: title.to_string(),
            pages: pages
                .iter()
                .enumerate()
                .map(|(slot, p)| ShowroomPage {
                    version_id: version_id.to_string(),
                    slot,
                    note: p.notes_text.clone(),
                })
                .collect(),
        })
    }

    /// The bin preview's notes landing (line XT-7, gap
    /// G12): the notes slot over the trashed version's
    /// pages with an EMPTY canonical save base — the rows
    /// derive their editability from that base, so they
    /// render read-only and a note edit has nothing to
    /// write back through; the version's data stays
    /// complete and untouched in the bin.
    fn open_trash_notes(&mut self, version_id: &str, title: &str) {
        let pages = self.trash_version_pages(version_id);
        if pages.is_empty() {
            self.msg = tr("该版本没有页面").to_string();
            return;
        }
        let titles: Vec<String> = pages.iter().map(|p| p.title.clone()).collect();
        let seq: Vec<ShowroomPage> = pages
            .iter()
            .enumerate()
            .map(|(slot, p)| ShowroomPage {
                version_id: version_id.to_string(),
                slot,
                note: p.notes_text.clone(),
            })
            .collect();
        let st = self.build_canonical_pages_notes(
            title,
            &seq,
            titles,
            std::collections::HashMap::new(),
        );
        self.install_notes_slot(st);
    }

    /// The canonical export seats' claim (line WC): in
    /// page-scoped priority — the Canon light's version,
    /// the canonical #31 frame's active version (whole,
    /// or the picked page references' subset when refs
    /// are picked — line XT-3, gap G8), the #30 wall's
    /// seated modules (one version whole, several
    /// concatenated into one file, the wall caliber), the
    /// index face's seated index. Acquires the bytes
    /// through the canonical material channels and hands
    /// them to the kind's landing (PPTX: the save dialog
    /// write; PDF: the local render flight). Returns true
    /// when a canonical posture stood — success or honest
    /// failure alike — so the standing contexts below
    /// never also fire on the same click.
    fn export_canon_seat(
        &mut self,
        kind: &str,
        light: &Option<(String, String)>,
        unit: &Option<(String, String)>,
        unit_refs: &Option<(String, String, Vec<usize>)>,
        wall: &[(String, String, String)],
        index: &Option<String>,
        trash: &Option<(String, String)>,
    ) -> bool {
        let job: Option<Result<(Vec<u8>, String), String>> =
            if let Some((version_id, stem)) = light {
                Some(
                    self.canon_version_deck_bytes(version_id)
                        .map(|bytes| (bytes, stem.clone())),
                )
            } else if let Some((version_id, stem)) = unit {
                Some(
                    self.canon_version_deck_bytes(version_id)
                        .map(|bytes| (bytes, stem.clone())),
                )
            } else if let Some((version_id, stem, slots)) = unit_refs {
                // Picked page references on the canonical
                // #31 frame (line XT-3, gap G8): the
                // whole-version material deck subset at
                // the picked slots — the unit seat's page
                // sequence form.
                Some(
                    self.canon_version_subset_bytes(version_id, slots)
                        .map(|bytes| (bytes, stem.clone())),
                )
            } else if let Some((version_id, title)) = trash {
                // The bin's preview export (line XT-7, gap
                // G12): the trashed version's whole material
                // deck — the material read answers for
                // trashed versions like live ones, and the
                // export lands a file, never a write back.
                Some(
                    self.canon_version_deck_bytes(version_id)
                        .map(|bytes| (bytes, title.clone())),
                )
            } else if wall.len() == 1 {
                let (_, version_id, name) = &wall[0];
                Some(
                    self.canon_version_deck_bytes(version_id)
                        .map(|bytes| (bytes, name.clone())),
                )
            } else if wall.len() > 1 {
                let ids: Vec<String> =
                    wall.iter().map(|(_, vid, _)| vid.clone()).collect();
                Some(self.canon_versions_deck_bytes(&ids).map(|bytes| {
                    (bytes, format!("所选 {} 个模块", wall.len()))
                }))
            } else if let Some(index_id) = index {
                let indexes = self
                    .call_work("GET", "/v1/module-indexes", None)
                    .ok()
                    .and_then(|v| {
                        v.get("indexes").and_then(Value::as_array).cloned()
                    })
                    .unwrap_or_default();
                let name = indexes
                    .iter()
                    .find(|ix| s(ix, "id") == *index_id)
                    .map(|ix| s(ix, "name"))
                    .unwrap_or_default();
                let stem = if name.is_empty() {
                    tr("索引").to_string()
                } else {
                    name
                };
                Some(
                    self.share_module_index_bytes(index_id)
                        .map(|bytes| (bytes, stem)),
                )
            } else {
                None
            };
        let Some(job) = job else {
            return false;
        };
        match job {
            Ok((bytes, stem)) => {
                let byte_count = bytes.len() as i64;
                let landed = if kind == "pdf" {
                    self.export_canon_bytes_pdf(bytes, &stem)
                } else {
                    self.export_canon_bytes_pptx(&bytes, &stem)
                };
                // The canonical export ledger's write point
                // (line YQ): an export OF AN INDEX that
                // produced a file leaves its trace in the
                // index's ledger — PPTX after the write,
                // PDF at render-job acceptance (its landing
                // writes asynchronously). Other postures
                // (versions, walls) have no ledger.
                if landed {
                    if let Some(index_id) = index {
                        let ext = if kind == "pdf" { "pdf" } else { "pptx" };
                        let _ = self.call_work(
                            "POST",
                            &format!("/v1/module-indexes/{index_id}/exports"),
                            Some(json!({
                                "kind": ext,
                                "file_name": format!("{stem}.{ext}"),
                                "byte_count": byte_count,
                            })),
                        );
                    }
                }
            }
            Err(e) => {
                self.msg = format!("{}：{e}", tr("导出失败"));
            }
        }
        true
    }

    /// Spend one clipboard-group seat (line XT-3, gap
    /// G14): write the seat's payload into the one app
    /// clipboard, speaking the message its face speaks.
    /// A Versions seat writes the §4.5 (module, version)
    /// payload — the construction the #31 face's
    /// ClipCopyVersions / ClipCutVersions act arms spend,
    /// in their count wording (the #30 single seat's
    /// standing messages are its count-1 form verbatim);
    /// the act runner's trailing detail reload is not
    /// replicated — no library data changed, so there is
    /// nothing to reload. An Entry seat spends the
    /// canonical #20.1.1 face's service copy / cut
    /// verbatim, message included. A versions cut
    /// registers only: the versions never leave their
    /// module, and a paste into #20 executes it as a
    /// copy (§4.5).
    fn deckbar_clip_seat(&mut self, cut: bool, seat: &BarClipSeat) {
        match seat {
            BarClipSeat::Versions(versions, source) => {
                let count = versions.len();
                if cut {
                    self.page_ref
                        .clipboard
                        .set_cut_versions(versions.clone(), source.clone());
                    self.msg = format!(
                        "已剪切 {count} 个版本：粘贴到索引按复制生成条目，版本不离开模块（规范 §4.5）"
                    );
                } else {
                    self.page_ref
                        .clipboard
                        .set_copy_versions(versions.clone(), source.clone());
                    self.msg = format!(
                        "已复制 {count} 个版本：粘贴到索引将生成钉住该版本的条目"
                    );
                }
            }
            BarClipSeat::Entry => {
                if cut {
                    self.canonical_service_cut();
                } else {
                    self.canonical_service_copy();
                }
            }
        }
    }

    /// Spend the 逐页成块 / 整组成块 seat (line XT-5,
    /// gaps G1 / G2): the canonical #31 frame's shown-group
    /// references through the from-refs route (line XT-2)
    /// — per-page builds one module per page, as-group
    /// builds one module holding them all. The source
    /// version is untouched (the new modules reference the
    /// same page entities); the products file at the
    /// source module's own seat, named by the route's own
    /// defaults when the module record carries no filing.
    fn deckbar_blocks_from_refs(
        &mut self,
        mode: &str,
        reference_ids: Vec<String>,
        group_id: String,
        folder_id: String,
    ) {
        let per_page = mode == "per_page";
        let mut body = json!({
            "reference_ids": reference_ids,
            "mode": mode,
        });
        if !group_id.is_empty() {
            body["group_id"] = json!(group_id);
        }
        if !folder_id.is_empty() {
            body["folder_id"] = json!(folder_id);
        }
        match self.call_work("POST", "/v1/page-ref-ops/from-refs", Some(body)) {
            Ok(resp) => {
                let modules = resp
                    .get("modules")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if per_page {
                    self.msg = craft_i18n::fmt(
                        tr("已逐页成块：新建 {n} 个模块"),
                        &[("n", &modules.len().to_string())],
                    );
                } else {
                    let name = modules
                        .first()
                        .map(|m| s(&m["module"], "name"))
                        .unwrap_or_default();
                    self.msg = craft_i18n::fmt(
                        tr("已整组成块：新建模块「{name}」"),
                        &[("name", &name)],
                    );
                }
            }
            Err(e) => {
                self.msg = if per_page {
                    format!("{}：{e}", tr("逐页成块失败"))
                } else {
                    format!("{}：{e}", tr("整组成块失败"))
                };
            }
        }
    }

    /// Spend the 组合为模块 seat (line XT-5, gap G3): the
    /// combine route over the #30 wall's selection — one
    /// new module from the sources' seat versions, every
    /// source kept whole.
    fn deckbar_combine_modules(&mut self, module_ids: &[String]) {
        match self.call_work(
            "POST",
            "/v1/modules/combine",
            Some(json!({ "module_ids": module_ids })),
        ) {
            Ok(resp) => {
                let name = resp
                    .get("module")
                    .map(|m| s(m, "name"))
                    .unwrap_or_default();
                self.msg = craft_i18n::fmt(
                    tr("已组合为模块「{name}」"),
                    &[("name", &name)],
                );
            }
            Err(e) => {
                self.msg = format!("{}：{e}", tr("组合为模块失败"));
            }
        }
    }

    /// Spend the 解除组合 seat (line XT-5, gap G4): split
    /// the selected module's seat version's PRESENTED group
    /// into one module per page — the from-refs per-page
    /// mode over that group's references, read through the
    /// seat snapshot so the group spent is the group the
    /// wall presents — filed where the module itself is
    /// filed; then send the original module to the module
    /// trash (line XT-1), its other language groups riding
    /// along, whole-module restorable. A failure before
    /// the trash leaves the original standing; a trash
    /// failure after the split is reported as exactly that
    /// (the split products stand, the original stays too).
    fn deckbar_ungroup_module(&mut self, module_id: String) {
        let Some((_, version_id, _)) =
            self.canonical_module_seat_presentation(&module_id)
        else {
            self.msg = tr("解除组合失败：模块读取失败").to_string();
            return;
        };
        let Some(cu) = self.canonical_snapshot_for_seat(&module_id, &version_id)
        else {
            self.msg = tr("解除组合失败：模块读取失败").to_string();
            return;
        };
        let name = s(&cu.module, "name");
        let reference_ids: Vec<String> = cu
            .pages
            .iter()
            .map(|p| p.reference_id.clone())
            .collect();
        if reference_ids.len() <= 1 {
            self.msg = tr("解除组合失败：该模块呈现页数不足，不可拆分").to_string();
            return;
        }
        let mut body = json!({
            "reference_ids": reference_ids,
            "mode": "per_page",
        });
        let group_id = s(&cu.module, "group_id");
        if !group_id.is_empty() {
            body["group_id"] = json!(group_id);
        }
        let folder_id = s(&cu.module, "folder_id");
        if !folder_id.is_empty() {
            body["folder_id"] = json!(folder_id);
        }
        let created = match self.call_work(
            "POST",
            "/v1/page-ref-ops/from-refs",
            Some(body),
        ) {
            Ok(resp) => resp
                .get("modules")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(0),
            Err(e) => {
                self.msg = format!("{}：{e}", tr("解除组合失败"));
                return;
            }
        };
        match self.call_work(
            "DELETE",
            &format!("/v1/modules/{module_id}"),
            None,
        ) {
            Ok(_) => {
                self.content.module_multi.retain(|m| m != &module_id);
                if self.content.module_selected_id.as_deref()
                    == Some(module_id.as_str())
                {
                    self.content.module_selected_id = None;
                }
                // The bin page's freshness is the standing
                // loaded flag (the version trash's own
                // invalidation gesture).
                self.trash.loaded = false;
                self.msg = craft_i18n::fmt(
                    tr("已解除组合：「{name}」拆为 {created} 个单页模块，原模块已移入回收站"),
                    &[("name", &name), ("created", &created.to_string())],
                );
            }
            Err(e) => {
                self.msg = craft_i18n::fmt(
                    tr("已拆为 {created} 个单页模块，但原模块「{name}」移入回收站失败：{e}"),
                    &[
                        ("created", &created.to_string()),
                        ("name", &name),
                        ("e", &e.to_string()),
                    ],
                );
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
    /// work. Registry: the seven selection / PPT-clipboard
    /// seats (the two pastes, copy, cut, the two combines
    /// and ungroup) — lit up with the clipboard package,
    /// their handlers retired with the legacy clipboard
    /// domain (phase 6 line R4), and the slots restored as
    /// placeholders by line R4-FIX (user ruling 2026-12-06)
    /// until canonical equivalents land. All seven have
    /// since landed theirs (lines UF / XN-1 / XT-3 / XT-5)
    /// and now stand placeholder only off their own faces.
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
}
