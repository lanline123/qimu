//! Split from the parent file (converge batch 5, pure move).

use super::*;

fn version_card_tags(version: &CanonicalVersion, requested: &str, in_use: bool) -> CardTags {
    // A version can carry both a language name and its code. Count each
    // returned record once, even when both spellings share a display chip.
    let mut groups = std::collections::BTreeMap::new();
    for group in &version.languages {
        let code = card_lang_code(&group.language);
        if !code.is_empty() {
            groups.insert(code, None);
        }
    }
    for (language, count) in &version.page_counts {
        if let Some(total) = groups.get_mut(&card_lang_code(language)) {
            *total.get_or_insert(0_i64) += *count as i64;
        }
    }
    let groups: Vec<_> = groups.into_iter().collect();
    let want = card_lang_code(requested);
    // Unknown counts during loading are not evidence of an empty translation.
    let empty = groups.is_empty() || groups.iter().all(|(_, n)| *n == Some(0));
    let missing = !empty && !want.is_empty() && !groups.is_empty()
        && !groups.iter().any(|(code,n)| code == &want && *n != Some(0));
    CardTags {
        version: if version.is_formal() { version.label() } else { String::new() },
        version_accent: in_use && version.is_formal(),
        draft: !version.is_formal(),
        lang_pages: groups,
        show_pages: false,
        missing,
        empty,
        ..Default::default()
    }
}

impl App {
    pub(crate) fn unit_canonical_body(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        wall_w: f32,
        acts: &mut Vec<CanonicalAct>,
        ref_acts: &mut Vec<CanonicalRefAct>,
    ) {
        let Some(cu) = st.canonical.as_mut() else {
            return;
        };
        if !cu.found {
            ui.add_space(16.0);
            ui.label(section_title_text(tr("这个模块不在新基座中")));
            ui.label(tr(
                "＃31 已切换到新基座：旧模型模块不再从这里打开。待模块墙切换完成后，这里只处理新基座模块。",
            ));
            if !cu.load_error.is_empty() {
                ui.label(cu.load_error.clone());
            }
            return;
        }

        // Esc cancels the pending clipboard (spec §4.2/
        // §4.5) at the one app-level seat (deck_bar/keys.rs
        // deckbar_back_key, cut-state line 2026-12-21).

        // The drag seats' housekeeping (line B): a press
        // that moves off or lifts before the 0.25s rest
        // cancels without becoming a drag; an armed seat
        // stands through the release frame for the
        // resolves below.
        for drag in [&mut cu.page_drag, &mut cu.version_drag] {
            if let Some(d) = drag {
                if matches!(d.seat.gate.update(ui.ctx()), LongPressStep::Cancel) {
                    *drag = None;
                }
            }
        }

        let mut dialog_clear = false;
        let perf_started = wall_perf_start();
        let mut rendered_cards = 0usize;
        let total_cards = cu.pages.len() + cu.versions.len();

        // ---- 页面缩略图: the active version's pages ----
        // The active version (the face's standing
        // selection caliber): the module's in-use version
        // by default — the greatest active formal number,
        // else the first version in wall order — and the
        // version the 版本管理 section's pick last named;
        // the snapshot reload that follows every act
        // re-reads its pages, so this section follows the
        // pick on its own. (The prototype's renderDetail
        // runs the same caliber: USE_SEL marks the
        // current version 使用中 until 选用 moves the
        // mark.) The pages shown are the version's group
        // for the global content-language preference,
        // resolved along the base chain (line L2): the
        // whole card follows the presentation language.
        let version = cu.selected().cloned();
        // The section title is the title kit's section
        // form alone (line WV, user ruling 2026-12-07
        // 01:14): group_header — the kit section title
        // with its anchored rule — and nothing else in
        // the section head: no version note riding the
        // title row, no fallback note under it, no input
        // rows. The fallback fact itself rides the page
        // cards' tag row as the 缺译 tag; the title-row
        // note's per-language counts live in the version
        // card's tag row (lines VF/VH), as before.
        group_header(ui, tr("页面缩略图"), None, 0, |_| {});
        if let Some(version) = &version {
            // The language-group input row that stood here
            // retired with the section's clean form (line
            // WV): 添加语言组 / 删除当前语言组 live in the
            // version cards' right-click menus now (the
            // add's text field rides the group-input
            // modal), and the no-groups note is gone with
            // the section's note rows — a version with no
            // groups shows the bare title until its card
            // menu adds one.
            if !version.languages.is_empty() {
                // The selection reconciles against the
                // shown group first (line W, spec §2.4):
                // a group switch or a vanished row voids
                // the stale half — selection never
                // outlives its list. The wiring toolbar's
                // button row that stood under this
                // reconcile retired with the section's
                // clean form (line WV): 复制所选 /
                // 剪切所选 / 粘贴 / 撤销 /
                // 重做 keep their standing keyboard
                // seats (Ctrl+C / Ctrl+X / Ctrl+V /
                // Ctrl+Z / Ctrl+Y on this face) and
                // 删除所选 its bottom-bar delete
                // seat; 合并所选两页 moved into the
                // page cards' right-click menu, and the
                // 已选 / 剪贴板 labels went with the
                // section's note rows.
                {
                    let group_id = cu.current_group_id().unwrap_or_default();
                    if cu.selection_group != group_id {
                        cu.selected_refs.clear();
                        cu.selection_group = group_id;
                    }
                    cu.selected_refs.retain(|rid| {
                        cu.pages.iter().any(|p| &p.reference_id == rid)
                    });
                }
            // Page cards (line VB; pure standard form by
            // line WV, user ruling 2026-12-07 01:12): the
            // shown group's pages as standard cards — the
            // component's own skeleton, its cover slot
            // painting the page's thumbnail through the
            // UA channel (the cover names the version and
            // the page's slot in its group; local_thumb
            // resolves a canonical version id through
            // module_page_thumb, in the presentation
            // language the group read resolved). The body
            // is the standard card's own two rows and
            // nothing else: the facts chip (the
            // shared-entity reference count — the page
            // selection wears no face mark since line YA)
            // over the tag
            // row (the shown language, 缺译 on fallback,
            // and the reference's landing provenance
            // riding the tag row's caller seat — the one
            // place language facts appear). One card per
            // reference: the same entity twice in the
            // group is two cards, each with its own
            // selection place and its own reorder seats —
            // identity stays the reference's (§2.2/§2.3).
            // The gestures read through the standard
            // card's one gesture reader: a click toggles
            // the reference's membership in the selection
            // and activates the card as the paste target
            // (§3.2 — the brick wall's standing seats,
            // unchanged; the selection itself records no
            // order since line YA, user ruling 2026-12-07
            // 09:57); a double click drills
            // into the page editor; a drag reorders the
            // reference — the drop lands through the
            // standing ReorderPages act, so the unified
            // service validates it and the history
            // records it (§9), exactly as the right-click
            // menu's 上移 / 下移 seats do.
            // The 标记语言 menu's candidates (line VB):
            // every language this module speaks — the union
            // over its versions' groups — plus the shown
            // language. A candidate the ACTIVE version has
            // no group for is created on the way in (the
            // menu marks it, the runner arms it); the shown
            // language itself is the cards' current seat and
            // stands disabled in the menu.
            // A wrongly tagged single-language module must be correctable
            // even if its intended language has no group yet.
            let mut mark_languages: Vec<String> = self.mark_lang_options().into_iter()
                .map(|(code, _)| code).filter(|code| !code.is_empty()).collect();
            for v in cu.versions.iter() {
                for g in v.languages.iter() {
                    if !mark_languages.contains(&g.language) {
                        mark_languages.push(g.language.clone());
                    }
                }
            }
            if !mark_languages.contains(&cu.pages_language) {
                mark_languages.push(cu.pages_language.clone());
            }
            mark_languages.sort();
            mark_languages.dedup();
            let active_languages: Vec<String> = version
                .languages
                .iter()
                .map(|g| g.language.clone())
                .collect();
            let refs: Vec<String> =
                cu.pages.iter().map(|p| p.reference_id.clone()).collect();
            // Toggle requests from the card closures land
            // after the loop (the loop borrows the rows,
            // so the selection cannot mutate inside it).
            let mut ref_toggles: Vec<String> = Vec::new();
            let mut page_open = None;
            // The page drag resolve's geometry (line WK):
            // every page card's rect with its slot, read by
            // the resolve after the grid.
            let mut page_rects: Vec<(usize, egui::Rect)> = Vec::new();
            // No snapshot clone (perf P2): the loop below
            // indexes cu.pages and extracts each card's
            // fields into locals before any mutation, so
            // the whole page list is not deep-cloned per
            // frame.
            // An empty group still seats seam 0 (user
            // ruling 2026-12-15): a strip where the first
            // card would stand, clicking it locates the
            // seam so a paste lands as the group's first
            // page — the #20.1.1 empty form.
            let empty_area = if cu.pages.is_empty() {
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(wall_w, 28.0),
                    egui::Sense::hover(),
                );
                Some(rect)
            } else {
                None
            };
            // The 标记语言 labels, built once for the
            // whole grid (perf P2): identical on every
            // card, they were rebuilt per card per frame.
            let lang_labels: Vec<String> = mark_languages
                .iter()
                .map(|lang| lang_display_name(lang))
                .collect();
            let version_id = version.id.clone();
            let (page_cols, page_cell_w) = card_grid(wall_w);
            // The placeholder order (drag-float batch, user
            // ruling 2026-12-21): while a page drag stands
            // armed, the dragged references leave the wall
            // and a placeholder slot stands at the seat the
            // pointer indicates; the other cards take their
            // shifted places in the display order. The
            // shift animation does not ride here — the card
            // body is one inline loop over the mutable
            // snapshot, and wrapping it in a translated
            // scope is a borrow refactor of the whole loop;
            // the placeholder and the float carry the
            // ruling's shape, the glide is the declared
            // remainder. A page drag over the version wall
            // below keeps its placeholder at the last seat
            // (the seat only follows the pointer over this
            // wall's geometry).
            let page_dragged: Vec<String> = cu
                .page_drag
                .as_ref()
                .filter(|d| d.seat.armed())
                .map(|d| d.seat.ids.clone())
                .unwrap_or_default();
            let page_rect_key = format!("canon31-page-rects:{version_id}");
            let page_active_key = format!("canon31-page-order:{version_id}");
            let page_slots: Vec<Option<usize>> = if page_dragged.is_empty() {
                (0..cu.pages.len()).map(Some).collect()
            } else {
                match dragfloat_begin(
                    ui,
                    &page_rect_key,
                    &page_active_key,
                    &refs,
                    &page_dragged,
                    false,
                ) {
                    Some(slots) => slots
                        .iter()
                        .map(|slot| {
                            slot.as_ref().map(|id| {
                                refs.iter()
                                    .position(|r| r == id)
                                    .unwrap_or(0)
                            })
                        })
                        .collect(),
                    None => (0..cu.pages.len()).map(Some).collect(),
                }
            };
            let prev_spacing = ui.spacing().item_spacing;
            ui.spacing_mut().item_spacing =
                egui::vec2(CARD_GRID_GAP, CARD_GRID_GAP);
            // Explicit rows by the grid's column count
            // (user report 2026-12-23 23:27: with many
            // pages the cards below 页面缩略图 did not
            // wrap). horizontal_wrapped decides wrapping
            // from the scroll content's available width,
            // which ratchets with the content itself; the
            // standing walls chunk by card_grid columns
            // instead, so the row break is the measured
            // wall width's, never the content's.
            for row in page_slots.chunks(page_cols.max(1)) {
            ui.horizontal(|ui| {
                for display_slot in row.iter().copied() {
                    let Some(slot) = display_slot else {
                        // The placeholder slot at the card's
                        // size; its rect rides page_rects
                        // under the first dragged slot, the
                        // seat computation's stable hover.
                        let rect = dragfloat_placeholder_slot(
                            ui,
                            egui::vec2(
                                page_cell_w,
                                card_height(page_cell_w),
                            ),
                        );
                        let at = page_dragged
                            .first()
                            .and_then(|id| {
                                refs.iter().position(|r| r == id)
                            })
                            .unwrap_or(0);
                        page_rects.push((at, rect));
                        continue;
                    };
                    // The card's fields, extracted before
                    // any cu mutation in this iteration
                    // (perf P2 index loop).
                    let (page_id, reference_id, title, shared_count, translation_stale, prov) = {
                        let page = &cu.pages[slot];
                        (
                            page.id.clone(),
                            page.reference_id.clone(),
                            if page.title.is_empty() {
                                tr("（无标题）").to_string()
                            } else {
                                page.title.clone()
                            },
                            page.reference_count,
                            page.translation_stale,
                            match page.provenance.as_str() {
                                "manual" => (
                                    tr("手动标记"),
                                    CHIP_GREEN_FG,
                                    CHIP_GREEN_BG,
                                ),
                                "explicit" => (
                                    tr("显式标记"),
                                    palette_color(ACCENT_DEEP),
                                    CHIP_BLUE_BG,
                                ),
                                _ => (
                                    tr("自动标记"),
                                    palette_color(CHIP_GRAY_FG),
                                    CHIP_GRAY_BG,
                                ),
                            },
                        )
                    };
                    rendered_cards += 1;
                    // Selection is membership only (line
                    // YA): the card wears the selected
                    // outline, and no order mark stands on
                    // its face — the ✓N chip retired with
                    // the mark-order mechanism (user ruling
                    // 2026-12-07 09:57).
                    let is_selected = cu
                        .selected_refs
                        .iter()
                        .any(|r| r == &reference_id);
                    // The card's tag row (line WV): the
                    // shown language is the group's one
                    // language fact, and a fallback landing
                    // wears 缺译 — the standard tags, in the
                    // standard order, on the version cards'
                    // caliber.
                    let page_tags = CardTags {
                        language: cu.pages_language.clone(),
                        missing: cu.pages_fallback,
                        ..Default::default()
                    };
                    let resp = self.std_card(
                        ui,
                        StdCard {
                            width: page_cell_w,
                            title: &title,
                            cover: &version_id,
                            cover_page: slot,
                            cover_lang: None,
                            cover_presentation: None,
                            selected: is_selected,
                            scope: None,
                            variant: CardVariant::Normal,
                            cut: self.page_ref.clipboard.is_cut(crate::page_ref_state::ClipPayloadKind::PageRefs, &reference_id),
                        },
                        |_app, ui| {
                            if shared_count > 1 {
                                ui.horizontal(|ui| {
                                    // The shared-entity fact
                                    // (the version cards'
                                    // chip form): how many
                                    // references across the
                                    // library point at this
                                    // page entity.
                                    chip(
                                        ui,
                                        &format!(
                                            "{} {} {}",
                                            tr("共享 · 被引用"),
                                            shared_count,
                                            tr("处")
                                        ),
                                        palette_color(CHIP_GRAY_FG),
                                        CHIP_GRAY_BG,
                                    );
                                });
                            }
                            card_tag_row(ui, &page_tags, |ui| {
                                // The reference's landing
                                // provenance (V2 §5, line
                                // P5-6): the data rode the
                                // pages read all along.
                                // 自动标记 = detection
                                // decided the landing,
                                // 显式标记 = an import named
                                // the language, 手动标记 =
                                // a user gesture placed it
                                // (the labels name the
                                // marking itself — user
                                // ruling 2026-12-07 09:58,
                                // line YA; the stored
                                // values 'auto' / 'explicit'
                                // / 'manual' and their
                                // meaning do not change).
                                // It rides the tag row's
                                // caller seat (line WV): the
                                // card's language facts live
                                // in the tag row only.
                                let (prov_label, prov_fg, prov_bg) = prov;
                                chip(ui, prov_label, prov_fg, prov_bg);
                                // The stale-translation
                                // reminder (line C): a
                                // source page this page
                                // translates from moved
                                // since the link was
                                // declared / last
                                // reviewed. It rides the
                                // same tag row as the
                                // language facts and
                                // coexists with the
                                // version's 机翻 / 需复核
                                // chip — each mark says
                                // its own thing. Orange,
                                // the state-tag pair
                                // 草稿 wears: an action
                                // reminder, not the
                                // 缺译 red.
                                if translation_stale {
                                    chip(
                                        ui,
                                        tr("待更新"),
                                        palette_color(CHIP_ORANGE_FG),
                                        CHIP_ORANGE_BG,
                                    );
                                }
                            });
                        },
                    );
                    // The gesture unit is the whole card
                    // (line XA): the signals read over the
                    // card frame's full rect, as the #30
                    // wall and the #20.1.1 entries read
                    // theirs — over the cover rect alone,
                    // clicks on the card body (title, tag
                    // row) sensed nothing, and a double
                    // click there never drilled.
                    let signals = std_card_signals(
                        ui,
                        resp.response.rect,
                        ui.id().with((
                            "canonical-page-card",
                            reference_id.as_str(),
                        )),
                        egui::Sense::click_and_drag(),
                    );
                    // Right-click selects first (line S6):
                    // an unselected page card becomes the
                    // selection before its menu renders.
                    if signals.response.secondary_clicked() {
                        if !is_selected {
                            cu.selected_refs = vec![reference_id.clone()];
                        }
                        if let Some(list) = cu.page_list_id() {
                            self.page_ref.target.activate_card(list, reference_id.clone());
                        }
                    }
                    let page_drag_armed = matches!(
                        &cu.page_drag,
                        Some(d) if d.seat.carries(&reference_id)
                    );
                    if page_drag_armed {
                        paint_armed_wash(ui, resp.response.rect);
                    } else if signals.open {
                        // Double click drills (site-wide
                        // card gesture): into the #105
                        // canonical light on this page.
                        // The page-entity editor is the
                        // right-click 编辑… item below,
                        // not this seat.
                        page_open = Some((reference_id.clone(), slot, signals.enter));
                    } else if signals.select {
                        ref_toggles.push(reference_id.clone());
                    }
                    page_rects.push((slot, resp.response.rect));
                    if cu.page_drag.is_none() {
                        // The drag's initiation (line B):
                        // a fresh press seats the shared
                        // long-press watch.
                        if let Some((origin, now)) = press_hit(ui, resp.response.rect) {
                            let drag_ids = cu.card_reference_ids(&reference_id);
                            cu.page_drag = Some(CanonCardDrag {
                                id: reference_id.clone(),
                                seat: CardDragSeat::new(
                                    drag_ids,
                                    title.clone(),
                                    origin,
                                    resp.response.rect,
                                    now,
                                ),
                            });
                        }
                    }
                    // (The drop resolves after the grid,
                    // line WK: a dragged reference released
                    // over a card takes that card's place in
                    // the order — the same full-order payload
                    // the ↑/↓ seats send.)
                    // Right-click: the page card's whole
                    // operation set (line WV, on the WI
                    // precedent — the card face carries no
                    // buttons). The 标记语言 submenu
                    // (line VB, user ruling 2026-12-06
                    // 23:08) moves the selected references into
                    // another language group of the active
                    // version: the landing goes through the
                    // unified service's move (the runner
                    // stamps the created reference
                    // 'manual'); a language the version has
                    // no group for is created on the way
                    // in, and an empty group is a landable
                    // target — the two seats the clipboard
                    // detour never had (DIAG-31-LANGMARK).
                    // The items below it are the seats the
                    // retired card-body button row and
                    // section rows held, with their gating:
                    // the reorder pair grey at the group's
                    // ends and fire the same full-order
                    // ReorderPages payload the drag drop
                    // lands; 合并所选两页 arms only on
                    // exactly two distinct selected
                    // entities; the two input operations
                    // open the group-input modal.
                    // 菜单节点懒构建（perf P2）：语言子菜单、
                    // distinct_sel 全扫与节点树只在右键帧/
                    // 菜单已打开时构建——distinct_sel 仍在
                    // 右键先选中之后读，口径不变。
                    if signals.response.secondary_clicked()
                        || signals.response.context_menu_opened()
                    {
                        let lang_nodes: Vec<CardMenuNode> = mark_languages
                            .iter()
                            .enumerate()
                            .map(|(n, lang)| {
                                CardMenuNode::choice(
                                    1000 + n,
                                    &lang_labels[n],
                                    lang == &cu.pages_language,
                                    !active_languages.contains(lang),
                                )
                            })
                            .collect();
                        // Manual page merge (line P5-7,
                        // design V2 §2): arms only when
                        // the selection names exactly two
                        // DISTINCT entities — the same
                        // entity referenced twice is one
                        // page, not a merge pair. The pick
                        // itself is answered in the
                        // standard modal below (the panel
                        // this gesture used to arm never
                        // rendered; menu + modal are its
                        // working form, line WV).
                        let distinct_sel: Vec<String> = {
                            let mut ids: Vec<String> = Vec::new();
                            for p in cu.selected_in_shown_order() {
                                if !ids.contains(&p.id) {
                                    ids.push(p.id.clone());
                                }
                            }
                            ids
                        };
                        // The batch size rides the submenu name:
                        // marking acts on the whole selection
                        // when this card is part of it.
                        let mark_count = cu.card_reference_ids(&reference_id).len();
                        let mark_label = if mark_count > 1 {
                            craft_i18n::fmt(tr("标记语言（{n} 页）"),
                                &[("n", &mark_count.to_string())])
                        } else {
                            tr("标记语言").to_string()
                        };
                        let mut page_nodes: Vec<CardMenuNode> = vec![
                            CardMenuNode::submenu(&mark_label, lang_nodes),
                            CardMenuNode::Separator,
                            CardMenuNode::item_enabled(100, tr("上移"), slot > 0),
                            CardMenuNode::item_enabled(
                                101,
                                tr("下移"),
                                slot + 1 < refs.len(),
                            ),
                            CardMenuNode::item(102, tr("编辑…")),
                            CardMenuNode::danger(103, tr("移除引用"), true),
                        ];
                        // 页面合并是本地库操作（身份模型
                        // 2026-12-20）：恒显，任何身份/角色
                        // 都不隐藏；判读单源 role_visibility。
                        if self.shows_advanced(AdvancedEntry::BranchMerge) {
                            page_nodes.push(CardMenuNode::Separator);
                            page_nodes.push(CardMenuNode::item_enabled(
                                104,
                                tr("合并所选两页"),
                                distinct_sel.len() == 2,
                            ));
                        }
                        page_nodes.extend([
                            CardMenuNode::Separator,
                            CardMenuNode::item(105, tr("新建页面…")),
                            CardMenuNode::item(106, tr("引用已有页面…")),
                            CardMenuNode::Separator,
                            CardMenuNode::item_enabled(
                                107,
                                tr("存为拼装…"),
                                !distinct_sel.is_empty(),
                            ),
                            CardMenuNode::Separator,
                            // Optional translation association
                            // (line C): the panel lists this
                            // page's links and the version's
                            // other-group candidates; the
                            // review seat arms only while the
                            // card wears 待更新.
                            CardMenuNode::item(108, tr("翻译关联…")),
                            CardMenuNode::item_enabled(
                                109,
                                tr("标记已复核"),
                                translation_stale,
                            ),
                            CardMenuNode::Separator,
                            // Line B1c: this page entity's
                            // revision ledger — list, view,
                            // restore, pending publish seat.
                            CardMenuNode::item(110, tr("修订历史…")),
                        ]);
                        // The six-ability segment (line S6,
                        // base 200): copy/cut/delete act on
                        // the effective selection through the
                        // standing ref acts; paste greys
                        // unless the clipboard holds pages.
                        page_nodes.extend(six_ability_nodes(
                            200,
                            SixAbility::new(
                                Some(cu.page_list_id().is_some()),
                                Some(cu.page_list_id().is_some()),
                                // Page-group face (batch-2
                                // line A): versions do not
                                // land on the page wall.
                                Some(self.clip_paste_compatible(
                                    crate::page_ref_state::PasteFace::UnitPageGroup,
                                )),
                                Some(true),
                            ),
                        ));
                        // S4's seam segment (batch-2 line A
                        // wiring), base 300.
                        page_nodes.extend(seam_menu_nodes(
                            300,
                            self.clip_paste_compatible(
                                crate::page_ref_state::PasteFace::UnitPageGroup,
                            ),
                        ));
                        match card_context_menu(&signals.response, 160.0, &page_nodes) {
                            Some(n) if n >= 1000 && n - 1000 < mark_languages.len() => {
                                let lang = &mark_languages[n - 1000];
                                ref_acts.push(
                                    CanonicalRefAct::MoveRefToLanguage {
                                        reference_ids: cu.card_reference_ids(&reference_id),
                                        language: lang.clone(),
                                        create_group: !active_languages
                                            .contains(lang),
                                    },
                                );
                            }
                            Some(100) if slot > 0 && slot < refs.len() => {
                                let mut ids = refs.clone();
                                ids.swap(slot, slot - 1);
                                acts.push(CanonicalAct::ReorderPages {
                                    version_id: version_id.clone(),
                                    language: cu.pages_language.clone(),
                                    ordered_reference_ids: ids,
                                });
                            }
                            Some(101) if slot + 1 < refs.len() => {
                                let mut ids = refs.clone();
                                ids.swap(slot, slot + 1);
                                acts.push(CanonicalAct::ReorderPages {
                                    version_id: version_id.clone(),
                                    language: cu.pages_language.clone(),
                                    ordered_reference_ids: ids,
                                });
                            }
                            Some(102) => {
                                acts.push(CanonicalAct::OpenPageEditor {
                                    page_id: page_id.clone(),
                                });
                            }
                            Some(103) => {
                                acts.push(CanonicalAct::RemoveReference(
                                    reference_id.clone(),
                                ));
                            }
                            Some(104) => {
                                cu.page_merge_pick = Some((
                                    distinct_sel[0].clone(),
                                    distinct_sel[1].clone(),
                                ));
                            }
                            Some(105) => {
                                cu.group_input =
                                    Some(CanonicalGroupInput::NewPage);
                            }
                            Some(106) => {
                                cu.group_input =
                                    Some(CanonicalGroupInput::ReferencePage);
                            }
                            Some(108) => {
                                acts.push(CanonicalAct::OpenTranslationLinks {
                                    page_id: page_id.clone(),
                                    page_title: title.clone(),
                                });
                            }
                            Some(109) => {
                                acts.push(CanonicalAct::ReviewPageTranslations {
                                    page_id: page_id.clone(),
                                });
                            }
                            Some(110) => {
                                acts.push(
                                    CanonicalAct::OpenPageRevisions {
                                        page_id: page_id.clone(),
                                        page_title: title.clone(),
                                    },
                                );
                            }
                            Some(n) if n == 200 + SIX_COPY || n == 200 + SIX_CUT => {
                                if let Some(source) = cu.page_list_id() {
                                    let items: Vec<ClipItem> = if is_selected {
                                        cu.selected_in_shown_order()
                                            .into_iter()
                                            .map(|p| ClipItem {
                                                reference_id: p.reference_id.clone(),
                                                page_id: p.id.clone(),
                                            })
                                            .collect()
                                    } else {
                                        vec![ClipItem {
                                            reference_id: reference_id.clone(),
                                            page_id: page_id.clone(),
                                        }]
                                    };
                                    if n == 200 + SIX_COPY {
                                        ref_acts.push(
                                            CanonicalRefAct::CopySelection { items, source },
                                        );
                                    } else {
                                        ref_acts.push(
                                            CanonicalRefAct::CutSelection { items, source },
                                        );
                                    }
                                }
                            }
                            Some(n) if n == 200 + SIX_PASTE => {
                                // Paste lands after this card:
                                // activate it as the target
                                // first (spec SS5), then the
                                // standing paste act.
                                if let Some(list) = cu.page_list_id() {
                                    self.page_ref
                                        .target
                                        .activate_card(list, reference_id.clone());
                                }
                                ref_acts.push(CanonicalRefAct::PasteRefs);
                            }
                            Some(n) if n == 200 + SIX_DELETE => {
                                let reference_ids = cu.card_reference_ids(&reference_id);
                                ref_acts.push(CanonicalRefAct::DeleteSelection {
                                    reference_ids,
                                });
                            }
                            Some(n @ (300 | 301)) => {
                                if let Some(list) = cu.page_list_id() {
                                    locate_seam_before(
                                        &mut self.page_ref.target,
                                        list,
                                        &refs,
                                        &reference_id,
                                    );
                                    cu.selected_refs.clear();
                                    ui.ctx().request_repaint();
                                    if seam_menu_pick(Some(n), 300)
                                        == Some(SeamMenuPick::Paste)
                                    {
                                        ref_acts
                                            .push(CanonicalRefAct::PasteRefs);
                                    }
                                }
                            }
                            Some(107) => {
                                // Save the selection as an
                                // assembly (line ZC): the name
                                // comes through the group-input
                                // modal, the payload is the
                                // selection in shown order at
                                // confirm time.
                                cu.group_input =
                                    Some(CanonicalGroupInput::NewAssembly);
                            }
                            _ => {}
                        }
                    }
                }
            });
            }
            ui.spacing_mut().item_spacing = prev_spacing;
            // Leave the layout rects for the next frame's
            // placeholder seat (drag-float batch).
            dragfloat_store_rects(
                ui,
                &page_rect_key,
                page_rects
                    .iter()
                    .filter_map(|(slot, rect)| {
                        refs.get(*slot).map(|id| (id.clone(), *rect))
                    })
                    .collect(),
            );
            // The page drag's resolve (line WK): the shared
            // drag machine's feedback layer and the drop,
            // resolved after the grid when every page rect is
            // known — the deck walls' deck_drag_target over
            // the collected slots, the shared seam lines at
            // the seat, and the shared title ghost on the
            // Foreground layer (it must survive the trip
            // down to the version wall, where a drop moves
            // the reference into that version — judged in the
            // version wall below). A release below the page
            // wall's band belongs to the version wall, never
            // to a page reorder: the seam resolves only
            // inside the band. The drag state itself clears
            // after the version wall, beside the version
            // drag's own clear.
            if let Some(drag) = cu.page_drag.as_ref().filter(|d| d.seat.armed()).cloned() {
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cu.page_drag = None;
                } else if let Some(pos) = ui.input(|i| {
                    i.pointer.interact_pos().or_else(|| i.pointer.hover_pos())
                }) {
                    let released =
                        ui.input(|i| i.pointer.any_released());
                    let in_band = page_rects
                        .last()
                        .map(|(_, r)| pos.y <= r.bottom() + CARD_GRID_GAP)
                        .unwrap_or(false);
                    if in_band {
                        // The placeholder seat is the drop
                        // (drag-float batch): the wall shows
                        // where the batch lands, the release
                        // lands that seat. No placeholder
                        // (the batch off this render) keeps
                        // the shared seam at the deck target.
                        let standing = dragfloat_active_before_for(
                            ui,
                            &page_active_key,
                            &drag.seat.ids,
                        );
                        let before_id = match &standing {
                            Some(before) => before.clone(),
                            None => {
                                let target =
                                    deck_drag_target(&page_rects, pos);
                                paint_grid_seam(
                                    ui.painter(),
                                    &page_rects,
                                    target,
                                    ui.clip_rect(),
                                    false,
                                );
                                refs[target.min(refs.len())..]
                                    .iter()
                                    .find(|r| {
                                        !drag.seat.ids.iter().any(|d| d == *r)
                                    })
                                    .cloned()
                            }
                        };
                        if released {
                            dragfloat_clear(ui, &page_active_key);
                            // Batch reseat (S5): the whole
                            // dragged set lands as one block
                            // at the seat.
                            if let Some(ids) = batch_reseat_order(
                                &refs,
                                &drag.seat.ids,
                                before_id.as_deref(),
                            ) {
                                acts.push(CanonicalAct::ReorderPages {
                                    version_id: version_id.clone(),
                                    language: cu.pages_language.clone(),
                                    ordered_reference_ids: ids,
                                });
                            }
                        }
                    }
                    // The float itself paints after the
                    // version wall below (drag-float batch):
                    // painted here, the version cards would
                    // cover it on the trip down to them.
                }
            }
            // The insertion-seam seat (user rulings
            // 2026-12-11 / 2026-12-12, the shared grid
            // seat in drag.rs): clicking the gap between
            // two page cards shows and locates the seam
            // there — it becomes the activation target,
            // its line stays lit, and a later paste lands
            // at that position (page_ref_paste's AtSeam
            // arm). Hovering a gap previews the seam
            // line; the located seam repaints from the
            // shared target every frame. The seat lives
            // only inside the page wall's band, and never
            // while a page drag is armed (the drag owns
            // the seam then).
            if !matches!(&cu.page_drag, Some(d) if d.seat.armed())
                && page_open.is_none()
                && ref_toggles.is_empty()
                && grid_seam_seat(
                    ui,
                    &page_rects,
                    &refs,
                    cu.page_list_id(),
                    empty_area,
                    &mut self.page_ref.target,
                )
            {
                cu.selected_refs.clear();
                ui.ctx().request_repaint();
            } else if !matches!(&cu.page_drag, Some(d) if d.seat.armed())
                && grid_blank_click(ui, &page_rects)
            {
                self.page_ref.target.clear();
                cu.selected_refs.clear();
                ui.ctx().request_repaint();
            } else if let Some((rid, slot, enter)) = page_open {
                // Opening syncs the selection to the opened
                // card: Enter reaches a focused card that
                // may stand unselected, and the target must
                // not point at an unlit card. Enter takes
                // the selection whole (one focused card);
                // a double click keeps the standing set and
                // only joins the card if it stood outside.
                if enter {
                    cu.selected_refs = vec![rid.clone()];
                } else if !cu.selected_refs.contains(&rid) {
                    cu.selected_refs.push(rid.clone());
                }
                if let Some(list) = cu.page_list_id() {
                    self.page_ref.target.activate_card(list, rid);
                }
                acts.push(CanonicalAct::OpenPageLight {
                    version_id: version_id.clone(),
                    slot,
                });
            }
            // Apply the card toggles (membership only,
            // line YA) and the target activation that
            // rides each click (§3.2).
            for rid in ref_toggles {
                cu.toggle_ref_selection(&rid);
                if cu.selected_refs.contains(&rid) {
                    if let Some(list) = cu.page_list_id() {
                        self.page_ref.target.activate_card(list, rid);
                    }
                } else if matches!(
                    self.page_ref.target.current(),
                    crate::page_ref_state::ActivationTarget::Card(card)
                        if card.reference_id == rid
                            && Some(&card.list) == cu.page_list_id().as_ref()
                ) {
                    // Toggled off: the card's outline and
                    // seam both go dark, so a target still
                    // naming it would be an invisible
                    // landing. Clear it; a target standing
                    // elsewhere (a located seam, another
                    // selected card) is not this click's
                    // to move.
                    self.page_ref.target.clear();
                }
                ui.ctx().request_repaint();
            }
            // (No empty-group note: the section's clean
            // form carries no note rows, line WV — an
            // empty group shows the bare title and grid
            // area, and its first page arrives through a
            // page card's neighbours or the version
            // card's menu seats.)
            }
        }
        use qimu_core::module_model::{NumberEdit, NumberOrder, plan_number_edit};
        use qimu_core::semver::Increment;
        const TIERS: [Increment; 3] = [Increment::Patch, Increment::Minor, Increment::Major];
        // ---- 版本管理: the module's versions ----
        ui.add_space(20.0);
        // The version order the move seats and the merge
        // dialog read, in wall order.
        let order: Vec<String> =
            cu.versions.iter().map(|v| v.id.clone()).collect();
        // The section title is the title kit's section
        // form (line WV): group_header — the kit section
        // title with its anchored rule, in its bare form.
        // All four module-level seats that rode the
        // header's extra slot have retired (user rulings
        // 2026-12-07 08:42 and 08:51, lines XR/XR-2):
        // the into-module 导入 PPT is carried by the OS
        // drop road (a deck dropped on this face lands in
        // the open module as its next formal version
        // through the standing funnel), and the
        // §4.5 clipboard pair （复制版本/剪切版本） by the
        // version cards' right-click menu below, acting
        // on the marked set — the header keeps no seats
        // of its own. (The version cards' own 复制 seat —
        // a new draft born as a copy of the clicked
        // version — was itself retired by the ruling of
        // 2026-12-07 08:54, line XV: 复制 on this face
        // is the §4.5 clipboard registration and
        // nothing else.)
        // One seat hangs here by a LATER ruling (2026-12-07
        // 12:37, line YC): the 保持最新 button, the
        // in-use pin's return-to-automatic — a mode switch
        // for the section as a whole, not a module-level
        // operation of the retired four's kind.
        // The module's in-use state (line YC): the pin,
        // when one stands on a listed formal version, else
        // the automatic mode. The header seat and every
        // version card below read this same state.
        let pinned_id = canonical_pinned_in_use(&cu.module)
            .filter(|p| cu.versions.iter().any(|v| v.id == *p && v.is_formal()))
            .map(str::to_string);
        let pin_stands = pinned_id.is_some();
        let version_ops_visible = self.shows_advanced(AdvancedEntry::ModuleVersion);
        let merge_visible = self.shows_advanced(AdvancedEntry::BranchMerge);
        let mut keep_latest_hit = false;
        group_header(ui, tr("版本管理"), None, 0, |ui| {
            // 保持最新是本地库操作：恒显（身份模型
            // 2026-12-20，本地自有库永不被角色隐藏）。
            if !version_ops_visible {
                return;
            }
            // While a pin stands the button is live and
            // clears it — the module's in-use version
            // derives again （保持最新）. In the automatic
            // state there is nothing to clear, so the
            // button stands greyed with the reason on
            // hover.
            if pin_stands {
                if ui.button(tr("保持最新")).clicked() {
                    keep_latest_hit = true;
                    acts.push(CanonicalAct::ClearInUsePin);
                }
            } else {
                ui.add_enabled(false, egui::Button::new(tr("保持最新")))
                    .on_disabled_hover_text(tr("当前已是保持最新"));
            }
        });
        if keep_latest_hit {
            // 保持最新 is the 使用 button's mirror: the
            // derived in-use version takes the card
            // target and the page multi-selection yields,
            // so neither a lit seam nor lit pages stand
            // beside the version it lands on.
            cu.selected_refs.clear();
            if let Some(vid) = canonical_in_use_version(&cu.versions, None) {
                self.page_ref.target.activate_card(
                    crate::page_ref_state::ListId::versions(&s(&cu.module, "id")),
                    vid,
                );
            }
        }
        let selected_id = cu.selected_version.clone().unwrap_or_default();
        // The module's in-use version, for the card marks:
        // the pinned version while a pin stands, otherwise
        // the same derivation the face's default selection
        // uses — the greatest active formal number, else
        // the first version in wall order.
        let in_use_id = canonical_in_use_version(&cu.versions, pinned_id.as_deref());
        // The language this face presents (line VF, the
        // version cards' 缺译 tag): the global
        // content-language preference — the face keeps no
        // language of its own (line L2); when no
        // preference is known, the face's own resolved
        // landing stands, the loader's last-resort
        // caliber.
        let presented_lang = {
            let pref = self.pref_lang();
            if !pref.is_empty() {
                pref
            } else {
                cu.pages_language.clone()
            }
        };
        // Version cards (line VB): the versions as
        // standard cards — the component's skeleton, the
        // cover the version's first page through the UA
        // channel. A click on the cover picks the version
        // (the thumbnails section above follows the pick
        // — the standing SelectVersion seat, in card
        // form); a double click activates it the same
        // way. Drafts wear the dashed amber border (the
        // Draft card variant stands the frame stroke
        // aside and the dashes are painted over the card
        // rect). Dragging a version card onto another
        // arms the merge confirmation for that pair (the
        // drop itself never merges). The card face is
        // the plain standard card — cover, title, the
        // facts chips and the tag row (line VF: the
        // language facts ride the tag row — draft,
        // per-language pairs, 缺译 — in the seat the
        // overview text line held). Per-version
        // management actions live in the card's
        // right-click menu below, on the same seats and
        // gating the card-body button row used to hold
        // (user ruling 2026-12-07 00:44) — the tag row
        // carries the one face element the later rulings
        // added (2026-12-07 10:01/10:02, line YA): the
        // version number as the row's leading status tag
        // and the 使用 / 在用 button at its right end,
        // both reading the one in-use state — pinned or
        // derived (line YC's dual mode).
        let confirm_key = egui::Id::new(("version-action", &st.unit_id));
        type PendingAction = (String,String,bool);
        if let Some((id, other, merge)) = ui.data_mut(|d| d.get_temp::<PendingAction>(confirm_key)) {
            let label = |key: &str| cu.versions.iter().find(|v| v.id == key).map(|v| v.label()).unwrap_or_else(|| key.to_owned());
            let message = if merge {
                format!("将 {} 并入 {}。同语言页面追加，其他语言组移入，来源版本不再独立保留。", label(&id), label(&other))
            } else { format!("从 {} 删除 {} 语言组及其所有页面引用？", label(&id), other) };
            let outcome = crate::modal_kit::confirm(ui.ctx(), confirm_key,
                crate::modal_kit::ConfirmSpec::danger("确认版本操作",&message, if merge { "合并版本" } else { "删除语言组" }));
            if !matches!(outcome, crate::modal_kit::ConfirmOutcome::Pending) {
                ui.data_mut(|d| d.remove::<PendingAction>(confirm_key));
                if matches!(outcome, crate::modal_kit::ConfirmOutcome::Confirmed) {
                    acts.push(if merge { CanonicalAct::Merge { subject_id: other, consumed_id: id } }
                        else { CanonicalAct::RemoveLanguage { version_id: id, language: other } });
                }
            }
        }
        let (version_cols, version_cell_w) = card_grid(wall_w);
        // The placeholder order (drag-float batch): while
        // a version drag stands armed on a seam seat, the
        // dragged card leaves the wall and a placeholder
        // stands where it will land. Over another card's
        // CENTRE the placeholder stands down and the wall
        // renders whole — the centre is the merge drop,
        // and shifting its card away under the pointer
        // would spend the merge semantics the ruling
        // keeps. The shift animation does not ride here
        // for the page wall's reason (one inline loop over
        // the mutable snapshot).
        let version_dragged: Vec<String> = cu
            .version_drag
            .as_ref()
            .filter(|d| d.seat.armed())
            .map(|d| vec![d.id.clone()])
            .unwrap_or_default();
        let version_rect_key =
            format!("canon31-version-rects:{}", s(&cu.module, "id"));
        let version_active_key =
            format!("canon31-version-order:{}", s(&cu.module, "id"));
        let version_centre_hover = if version_dragged.is_empty() {
            false
        } else {
            let prev_rects: Vec<(String, egui::Rect)> = order
                .iter()
                .filter_map(|id| {
                    cu.version_card_rects.get(id).map(|r| (id.clone(), *r))
                })
                .collect();
            ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))
                .is_some_and(|pos| {
                    centre_drop_target(&prev_rects, pos, &version_dragged)
                        != CardDropTarget::Seam
                })
        };
        let version_slots: Vec<Option<usize>> =
            if version_dragged.is_empty() || version_centre_hover {
                (0..cu.versions.len()).map(Some).collect()
            } else {
                match dragfloat_begin(
                    ui,
                    &version_rect_key,
                    &version_active_key,
                    &order,
                    &version_dragged,
                    false,
                ) {
                    Some(slots) => slots
                        .iter()
                        .map(|slot| {
                            slot.as_ref().map(|id| {
                                order
                                    .iter()
                                    .position(|r| r == id)
                                    .unwrap_or(0)
                            })
                        })
                        .collect(),
                    None => (0..cu.versions.len()).map(Some).collect(),
                }
            };
        // Keep the displayed version for page loading and menu actions.
        // Only a card target paints the active outline, even after a blank click.
        let version_list = crate::page_ref_state::ListId::versions(&s(&cu.module, "id"));
        let mut version_click = None;
        let mut version_placeholder_rect: Option<egui::Rect> = None;
        let prev_spacing = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing =
            egui::vec2(CARD_GRID_GAP, CARD_GRID_GAP);
        // Explicit rows, the page wall's caliber above:
        // 版本管理 cards wrap by card_grid columns, not
        // by horizontal_wrapped's content width.
        for row in version_slots.chunks(version_cols.max(1)) {
        ui.horizontal(|ui| {
            for display_idx in row.iter().copied() {
                let Some(idx) = display_idx else {
                    version_placeholder_rect = Some(
                        dragfloat_placeholder_slot(
                            ui,
                            egui::vec2(
                                version_cell_w,
                                card_height(version_cell_w),
                            ),
                        ),
                    );
                    continue;
                };
                rendered_cards += 1;
                // The card's fields, extracted before any
                // cu mutation in this iteration (perf P2
                // index loop).
                let (vid, is_draft, title, review_mark) = {
                    let v = &cu.versions[idx];
                    (
                        v.id.clone(),
                        !v.is_formal(),
                        v.display_name(),
                        v.review_mark.clone(),
                    )
                };
                let is_selected = vid == selected_id;
                let highlight_version = matches!(
                    self.page_ref.target.current(),
                    crate::page_ref_state::ActivationTarget::Card(card)
                        if card.list == version_list && card.reference_id == vid
                );
                let is_in_use = in_use_id.as_deref() == Some(vid.as_str());
                // The version's merged tags (line VF, on
                // the VC tag caliber): the draft state,
                // one language/count chip pair per
                // language group in stable language order
                // (the code alone until the count read
                // lands), and 缺译 when the version holds
                // no group in the language this face
                // presents. The tag row in the card body
                // carries them; the per-language overview
                // text line gives way to it.
                let version_tags = version_card_tags(&cu.versions[idx], &presented_lang, is_in_use);
                // This version's place in the §4.5
                // clipboard selection (mark order is
                // payload order, §7.1): the card face
                // shows it as a chip, the right-click
                // menu toggles it.
                let mark_pos = cu.clip_version_selection.iter().position(|x| x == &vid);
                // The gesture read comes BEFORE the card
                // (line YA — the XF card_rects discipline,
                // the site-wide stop-propagation form for
                // cards that carry a face button): the tag
                // row's use button must keep its own rect
                // in the hit test, and a signals read
                // allocated after the card would sense the
                // button's clicks as card clicks. The rect
                // is the previous frame's; a card in its
                // first frame has none and reads no
                // gestures that frame.
                let pre_signals = cu.version_card_rects.get(&vid).map(|rect| {
                    std_card_signals(
                        ui,
                        *rect,
                        ui.id().with(("canonical-version-card", vid.as_str())),
                        egui::Sense::click_and_drag(),
                    )
                });
                // The tag-row use button's clicks, reported
                // out of the card body closure; the acts are
                // pushed after the card. Two seats share the
                // button's place (line YC): pinning （使用 on
                // a formal version) and plain activation
                // （在用 on the in-use version).
                let mut pin_hit = false;
                let mut activate_hit = false;
                let resp = self.std_card(
                    ui,
                    StdCard {
                        width: version_cell_w,
                        title: &title,
                        cover: &vid,
                        cover_page: 0,
                        cover_lang: None,
                        cover_presentation: None,
                        selected: highlight_version,
                        scope: None,
                        variant: if is_draft {
                            CardVariant::Draft
                        } else {
                            CardVariant::Normal
                        },
                        cut: self
                            .page_ref
                            .clipboard
                            .is_cut(crate::page_ref_state::ClipPayloadKind::Versions, &vid),
                    },
                    |app, ui| {
                        card_tag_row(ui, &version_tags, |ui| {
                            // The review chip stands IN
                            // the tag row with the rest
                            // (user ruling 2026-12-12),
                            // never on a row of its own;
                            // read live from the local
                            // library, not the snapshot's
                            // `review_mark`, so the
                            // toolbar toggle shows or
                            // clears it in the same
                            // frame — the snapshot copy
                            // only refreshes on reload,
                            // which read as "needs a
                            // refresh" on the device.
                            let review_source = app
                                .review_mark_source(&vid)
                                .or_else(|| review_mark.clone());
                            if let Some(source) = &review_source {
                                App::paint_review_chip(ui, source);
                            }
                            // The §4.5 clipboard mark as
                            // a fact on the face (its
                            // toggle lives in the card's
                            // right-click menu): the
                            // number is the version's
                            // place in the payload's
                            // selection order (§7.1) —
                            // what you mark is what
                            // pastes, in this order. It
                            // rides the tag row beside
                            // the review chip.
                            if let Some(pos) = mark_pos {
                                chip(
                                    ui,
                                    &format!("✓{}", pos + 1),
                                    palette_color(CHIP_GRAY_FG),
                                    CHIP_GRAY_BG,
                                );
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if is_in_use {
                                        let btn = egui::Button::new(
                                            egui::RichText::new(tr("在用"))
                                                .color(egui::Color32::WHITE),
                                        )
                                        .fill(ACCENT);
                                        if ui.add(btn).clicked() {
                                            activate_hit = true;
                                        }
                                    } else if is_draft {
                                        ui.add_enabled(false, egui::Button::new(tr("使用")))
                                            .on_disabled_hover_text(tr("草稿不能设为在用"));
                                    } else if ui.button(tr("使用")).clicked() {
                                        pin_hit = true;
                                    }
                                },
                            );
                        });
                    },
                );
                // The rect this frame leaves behind for
                // the next frame's gesture read (line YA).
                cu.version_card_rects
                    .insert(vid.clone(), resp.response.rect);
                if pin_hit || activate_hit {
                    // 使用 / 在用 take the card target and
                    // clear the page multi-selection (the
                    // version card click's caliber): the
                    // button must not leave a lit seam or
                    // lit pages beside an unoutlined
                    // version.
                    cu.selected_refs.clear();
                    self.page_ref
                        .target
                        .activate_card(version_list.clone(), vid.clone());
                }
                if pin_hit {
                    acts.push(CanonicalAct::PinInUse(vid.clone()));
                }
                if activate_hit {
                    acts.push(CanonicalAct::SelectVersion(vid.clone()));
                }
                // The whole card is the gesture unit here
                // too (line XA, the page cards' note
                // above) — consumed from the pre-allocated
                // read above (line YA); a card in its
                // first frame has no read yet.
                if let Some(signals) = &pre_signals {
                    if matches!(&cu.version_drag, Some(d) if d.seat.carries(&vid)) {
                        paint_armed_wash(ui, resp.response.rect);
                        // The armed drag owns the gesture:
                        // no open, no select.
                    } else if signals.open || signals.select {
                        // Resolve edge clicks after the gap hit test.
                        version_click = Some((vid.clone(), signals.open));
                    }
                    if cu.version_drag.is_none() && (version_ops_visible || merge_visible) {
                        // The drag's initiation (line B):
                        // a fresh press seats the shared
                        // long-press watch.
                        if let Some((origin, now)) = press_hit(ui, resp.response.rect) {
                            cu.version_drag = Some(CanonCardDrag {
                                id: vid.clone(),
                                seat: CardDragSeat::new(
                                    vec![vid.clone()],
                                    title.clone(),
                                    origin,
                                    resp.response.rect,
                                    now,
                                ),
                            });
                        }
                    }
                }
                // The drop: a dragged version released over
                // this card's CENTRE arms the merge
                // confirmation (consumed = dragged,
                // subject = this card) — user ruling
                // 2026-12-20 overturning 2026-12-07. The
                // centre/seam split is the shared
                // centre_drop_target rule (tail line A):
                // the card's edge zone is the reorder seam
                // the resolve below the grid spends, so one
                // drag carries both landings and neither
                // can fire by accident. While the drag
                // hovers the centre, the shared dashed onto
                // frame marks it as the merge subject (line
                // WK — the feedback layer the drag used to
                // lack).
                if let Some(src) = cu.version_drag.as_ref().filter(|d| d.seat.armed()).cloned() {
                    if src.id != vid {
                        let centre = egui::Rect::from_center_size(
                            resp.response.rect.center(),
                            resp.response.rect.size() * 0.5,
                        );
                        let drop = ui.interact(
                            centre,
                            ui.id().with((
                                "canonical-version-drop",
                                vid.as_str(),
                            )),
                            egui::Sense::hover(),
                        );
                        if drop.hovered() {
                            paint_onto_frame(ui.painter(), resp.response.rect);
                            if ui.input(|i| i.pointer.any_released())
                            {
                                // The drop arms the merge
                                // confirmation (user ruling
                                // 2026-12-20): subject = the
                                // dropped-on card, consumed =
                                // the dragged version.
                                ui.data_mut(|d| d.insert_temp(confirm_key, (src.id.clone(), vid.clone(), true)));
                            }
                        }
                    }
                }
                // A page card dragged onto this version card
                // moves the reference into this version
                // (line WK, restoring the retired face's
                // page-onto-version drop): the landing is
                // the target version's presented-language
                // group, through the unified service's move
                // — the runner's MoveRefToVersion works it
                // out. The selected version itself is no
                // target: its group is the page wall above.
                // The hovered target wears the same dashed
                // onto frame while the page drag rides over
                // it.
                if let Some(pdrag) = cu.page_drag.as_ref().filter(|d| d.seat.armed()).cloned() {
                    if vid != selected_id {
                        let drop = ui.interact(
                            resp.response.rect,
                            ui.id().with((
                                "canonical-page-version-drop",
                                vid.as_str(),
                            )),
                            egui::Sense::hover(),
                        );
                        if drop.hovered() {
                            paint_onto_frame(ui.painter(), resp.response.rect);
                            if ui.input(|i| i.pointer.any_released())
                            {
                                ref_acts.push(CanonicalRefAct::MoveRefToVersion {
                                    reference_ids: pdrag.seat.ids.iter().cloned().collect(),
                                    target_version_id: vid.clone(),
                                });
                            }
                        }
                    }
                }
                // Right-click: every per-version operation
                // (user ruling 2026-12-07 00:44 — the card
                // face carries no buttons). The items are
                // the seats the card-body button row held,
                // with the same gating: the mark toggles
                // this version's place in the §4.5
                // clipboard selection, the copy/cut pair
                // beside it registers that marked set
                // (line XR-2), 转正 exists only on
                // drafts, the move seats grey at the
                // wall's ends, and each item fires the
                // same act or dialog its button fired.

                // 菜单节点懒构建（perf P2）：合并子菜单
                // O(V) 标签与节点树只在右键帧/菜单已打开
                // 时构建；右键先选中在门内同帧照常触发。
                let picked = if pre_signals.as_ref().is_some_and(|s| {
                    s.response.secondary_clicked()
                        || s.response.context_menu_opened()
                }) {
                    let tier_labels = [tr("小修改"), tr("大修改"), tr("新版本")];
                    let mut version_nodes: Vec<CardMenuNode> = Vec::new();
                    version_nodes.push(CardMenuNode::item(
                        0,
                        if mark_pos.is_some() {
                            tr("取消标记")
                        } else {
                            tr("标记")
                        },
                    ));
                    if version_ops_visible && is_draft {
                        // The three-tier increment pick
                        // rides the item as a submenu (line
                        // WV — the inline panel this
                        // replaces asked the same three
                        // tiers; the act fired is the
                        // panel's own Formalize).
                        version_nodes.push(CardMenuNode::submenu(
                            tr("转正"),
                            tier_labels
                                .iter()
                                .enumerate()
                                .map(|(n, label)| {
                                    CardMenuNode::item(100 + n, *label)
                                })
                                .collect(),
                        ));
                    }
                    if version_ops_visible && !is_draft {
                        // A formal move renumbers (move !=
                        // merge, handover §4.5): the
                        // increment pick rides the item as
                        // a submenu (line WV — the panel
                        // this replaces asked the same
                        // three tiers after the seat was
                        // chosen; the submenu asks them on
                        // the seat itself, and the act is
                        // the panel's own MoveVersion
                        // payload — swap is remove +
                        // insert for an adjacent target).
                        // The seats grey at the wall's
                        // ends, as the buttons did.
                        version_nodes.push(CardMenuNode::submenu_enabled(
                            tr("上移"),
                            idx > 0,
                            tier_labels
                                .iter()
                                .enumerate()
                                .map(|(n, label)| {
                                    CardMenuNode::item(200 + n, *label)
                                })
                                .collect(),
                        ));
                        version_nodes.push(CardMenuNode::submenu_enabled(
                            tr("下移"),
                            idx + 1 < order.len(),
                            tier_labels
                                .iter()
                                .enumerate()
                                .map(|(n, label)| {
                                    CardMenuNode::item(300 + n, *label)
                                })
                                .collect(),
                        ));
                    } else if version_ops_visible {
                        version_nodes.push(CardMenuNode::item_enabled(
                            210,
                            tr("上移"),
                            idx > 0,
                        ));
                        version_nodes.push(CardMenuNode::item_enabled(
                            310,
                            tr("下移"),
                            idx + 1 < order.len(),
                        ));
                    }
                    // The merge pick (line WV): the
                    // subjects ride the item as a submenu,
                    // and the pick arms the merge
                    // confirmation — the same review a
                    // version-card drop lands (user ruling
                    // 2026-12-20). Merging never asks an
                    // increment (§5.3).
                    let merge_rows: Vec<(usize, String)> = cu
                        .versions
                        .iter()
                        .enumerate()
                        .filter(|(_, other)| other.id != vid)
                        .map(|(n, other)| (n, other.label()))
                        .collect();
                    let merge_nodes: Vec<CardMenuNode> = merge_rows
                        .iter()
                        .map(|(n, label)| CardMenuNode::item(usize::MAX - n, label))
                        .collect();
                    if merge_visible {
                        version_nodes.push(CardMenuNode::submenu_enabled(
                            tr("合并到"),
                            order.len() > 1,
                            merge_nodes,
                        ));
                    }
                    // The card name's seat (user ruling
                    // 2026-12-11): rename rides the same
                    // group-input modal as the other text
                    // operations, seeded with the current name.
                    if version_ops_visible {
                        if !is_draft {
                            version_nodes.push(CardMenuNode::item(511, tr("修订版本号")));
                        }
                        version_nodes.push(CardMenuNode::item_enabled(
                            512,
                            tr("撤销上次版本号修订"),
                            cu.number_undo_available,
                        ));
                    }
                    version_nodes.push(CardMenuNode::item(507, tr("重命名")));
                    // Republish (ruling 2026-12-21, 我方
                    // 新增): a formal version's content
                    // lands again under a chosen new
                    // number. Drafts never carry the seat;
                    // trashed versions stand on no wall
                    // here, so they never reach it either.
                    if version_ops_visible && !is_draft {
                        version_nodes.push(CardMenuNode::item(
                            510,
                            tr("重新发布为新版本"),
                        ));
                    }
                    version_nodes.push(CardMenuNode::item(501, tr("全屏编辑")));
                    // The six-ability segment (line S6, base
                    // 600) replaces the hand-written copy/cut
                    // pair and delete row: copy/cut register
                    // the marked set (this card alone when it
                    // stands unmarked), paste greys — a
                    // version payload has no landing on this
                    // wall yet — delete trashes this version.
                    version_nodes.push(CardMenuNode::item(509, tr("创建独立草稿（页面不再同步）")));
                    version_nodes.extend(six_ability_nodes(
                        600,
                        SixAbility::new(
                            Some(true),
                            Some(true),
                            // Version-zone face (batch-2 line
                            // A): page refs do not land here.
                            Some(self.clip_paste_compatible(
                                crate::page_ref_state::PasteFace::UnitVersionZone,
                            )),
                            Some(true),
                        ),
                    ));
                    if version_ops_visible {
                        version_nodes.push(CardMenuNode::Separator);
                    }
                    // Language-group seats (line WV —
                    // the thumbnail section's retired
                    // input row): the add names its
                    // target version on this very card
                    // (its text field rides the
                    // group-input modal below); the
                    // remove names the face's shown
                    // group, so it stands only on the
                    // ACTIVE version's card, while a
                    // group is shown.
                    if version_ops_visible {
                        version_nodes.push(CardMenuNode::item(503, tr("添加语言组…")));
                    }
                    let drop_lang_label = format!(
                        "{}「{}」",
                        tr("删除语言组"),
                        cu.pages_language
                    );
                    if version_ops_visible && vid == selected_id && !cu.pages_language.is_empty() {
                        version_nodes.push(CardMenuNode::item(
                            504,
                            &drop_lang_label,
                        ));
                    }
                    // The menu hangs on the pre-allocated
                    // read's response (line YA); a card in its
                    // first frame offers no menu yet.
                    // Right-click selects first (line S6).
                    if pre_signals.as_ref().is_some_and(|s| s.response.secondary_clicked()) {
                        self.page_ref.target.activate_card(version_list.clone(), vid.clone());
                        cu.selected_refs.clear();
                        if !is_selected {
                            acts.push(CanonicalAct::SelectVersion(vid.clone()));
                        }
                    }
                    // S4's seam segment, base 700 clear of the
                    // six-ability segment's 600.
                    version_nodes.extend(seam_menu_nodes(
                        700,
                        self.clip_paste_compatible(
                            crate::page_ref_state::PasteFace::UnitVersionZone,
                        ),
                    ));
                    pre_signals.as_ref().and_then(|signals| {
                        card_context_menu(&signals.response, 160.0, &version_nodes)
                    })
                } else {
                    None
                };
                match picked {
                    Some(0) => {
                        if let Some(pos) = mark_pos {
                            cu.clip_version_selection.remove(pos);
                        } else {
                            cu.clip_version_selection.push(vid.clone());
                        }
                    }
                    Some(n) if n == 600 + SIX_COPY || n == 600 + SIX_CUT => {
                        let version_ids: Vec<String> = if mark_pos.is_some() {
                            cu.clip_version_selection.clone()
                        } else {
                            vec![vid.clone()]
                        };
                        if n == 600 + SIX_COPY {
                            acts.push(CanonicalAct::ClipCopyVersions { version_ids });
                        } else {
                            acts.push(CanonicalAct::ClipCutVersions { version_ids });
                        }
                    }
                    Some(n) if n == 600 + SIX_PASTE => {
                        // Paste after this card: activate
                        // it first (version-zone partition).
                        self.page_ref.target.activate_card(
                            crate::page_ref_state::ListId::versions(
                                &s(&cu.module, "id"),
                            ),
                            vid.clone(),
                        );
                        acts.push(CanonicalAct::ClipPaste);
                    }
                    Some(n) if n == 600 + SIX_DELETE => {
                        acts.push(CanonicalAct::TrashVersion(vid.clone()));
                    }
                    Some(511) => {
                        cu.number_prompt = Some((vid.clone(), NumberEdit::Rename {
                            number: cu.versions[idx].number.clone().unwrap_or_default(),
                        }));
                    }
                    Some(512) => cu.number_prompt = Some((vid.clone(), NumberEdit::Undo)),
                    Some(n) if (100..103).contains(&n) => {
                        cu.number_prompt = Some((vid.clone(), NumberEdit::Place {
                            slot: idx, increment: TIERS[n - 100], number: None,
                        }));
                    }
                    Some(n) if (200..203).contains(&n) && idx > 0 => {
                        cu.number_prompt = Some((vid.clone(), NumberEdit::Place {
                            slot: idx - 1, increment: TIERS[n - 200], number: None,
                        }));
                    }
                    Some(210) if idx > 0 && idx < order.len() => {
                        let mut ids = order.clone();
                        ids.swap(idx, idx - 1);
                        acts.push(CanonicalAct::MoveVersion {
                            version_id: vid.clone(),
                            ordered_ids: ids,
                            increment: None,
                        });
                    }
                    Some(n) if (300..303).contains(&n) && idx + 1 < order.len() => {
                        cu.number_prompt = Some((vid.clone(), NumberEdit::Place {
                            slot: idx + 1, increment: TIERS[n - 300], number: None,
                        }));
                    }
                    Some(310) if idx + 1 < order.len() => {
                        let mut ids = order.clone();
                        ids.swap(idx, idx + 1);
                        acts.push(CanonicalAct::MoveVersion {
                            version_id: vid.clone(),
                            ordered_ids: ids,
                            increment: None,
                        });
                    }
                    Some(n) if usize::MAX - n < cu.versions.len() => {
                        // The 合并到 pick arms the merge
                        // confirmation, like the drop (user
                        // ruling 2026-12-20): subject = the
                        // picked version, consumed = this card.
                        let other = &cu.versions[usize::MAX - n];
                        ui.data_mut(|d| d.insert_temp(confirm_key, (vid.clone(), other.id.clone(), true)));
                    }
                    Some(509) => acts.push(CanonicalAct::IndependentDraft(vid.clone())),
                    Some(507) => {
                        cu.version_name = cu.versions[idx].name.clone();
                        cu.group_input = Some(
                            CanonicalGroupInput::RenameVersion {
                                version_id: vid.clone(),
                            },
                        );
                    }
                    Some(510) => {
                        cu.republish_prompt = Some(RepublishPrompt {
                            version_id: vid.clone(),
                            source_number: cu.versions[idx]
                                .number
                                .clone()
                                .unwrap_or_default(),
                            number_input:
                                canonical_republish_default_number(&cu.versions),
                        });
                    }
                    Some(501) => {
                        // #106 on this version (line
                        // VN): the editor opens on the
                        // version's presented language
                        // group; drafts save back in
                        // place, formal versions save as
                        // new drafts — the editor session
                        // owns the governance from here.
                        acts.push(CanonicalAct::OpenFullEditor {
                            version_id: vid.clone(),
                        });
                    }
                    Some(503) => {
                        cu.group_input = Some(
                            CanonicalGroupInput::AddLanguage {
                                version_id: vid.clone(),
                            },
                        );
                    }
                    Some(n @ (700 | 701)) => {
                        locate_seam_before(
                            &mut self.page_ref.target,
                            crate::page_ref_state::ListId::versions(
                                &s(&cu.module, "id"),
                            ),
                            &order,
                            &vid,
                        );
                        // 粘贴到此卡前真粘贴（第二批线 A）：
                        // 走既有 ClipPaste act，落位读刚定位
                        // 的版本区缝。
                        cu.selected_refs.clear();
                        ui.ctx().request_repaint();
                        if seam_menu_pick(Some(n), 700)
                            == Some(SeamMenuPick::Paste)
                        {
                            acts.push(CanonicalAct::ClipPaste);
                        }
                    }
                    Some(504) => {
                        ui.data_mut(|d| d.insert_temp(confirm_key, (vid.clone(), cu.pages_language.clone(), false)));
                    }
                    _ => {}
                }
            }
        });
        }
        // Leave the layout rects for the next frame's
        // placeholder seat (drag-float batch): display
        // order, the placeholder under the dragged id.
        {
            let mut layout: Vec<(String, egui::Rect)> = Vec::new();
            for slot in &version_slots {
                match slot {
                    Some(idx) => {
                        if let (Some(id), Some(rect)) = (
                            order.get(*idx),
                            order
                                .get(*idx)
                                .and_then(|id| cu.version_card_rects.get(id)),
                        ) {
                            layout.push((id.clone(), *rect));
                        }
                    }
                    None => {
                        if let (Some(id), Some(rect)) = (
                            version_dragged.first(),
                            version_placeholder_rect,
                        ) {
                            layout.push((id.clone(), rect));
                        }
                    }
                }
            }
            dragfloat_store_rects(ui, &version_rect_key, layout);
        }
        // Prune the gesture rects of versions that left
        // the wall (line YA).
        cu.version_card_rects
            .retain(|id, _| cu.versions.iter().any(|v| &v.id == id));
        ui.spacing_mut().item_spacing = prev_spacing;
        // The version drag's seam resolve (tail line A):
        // released outside every card's centre, the drag
        // reseats the version at the seam -- the shared
        // flat resolve paints the seam, batch_reseat_order
        // computes the new wall order, and the landing is
        // the menu's own MoveVersion act. A formal version
        // renumbers on move, so its drop arms the tier
        // pick below instead of firing; a draft lands
        // directly. A centre release never reaches here:
        // the merge drop inside the grid owns it.
        if let Some(drag) = cu.version_drag.as_ref().filter(|d| d.seat.armed()).cloned() {
            let rects: Vec<(String, egui::Rect)> = order
                .iter()
                .filter_map(|id| {
                    cu.version_card_rects.get(id).map(|r| (id.clone(), *r))
                })
                .collect();
            let centre = ui
                .input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))
                .map(|pos| centre_drop_target(&rects, pos, &drag.seat.ids));
            if centre == Some(CardDropTarget::Seam) {
                // The placeholder seat is the drop
                // (drag-float batch); no placeholder (the
                // centre hover stood it down, or the batch
                // off this render) keeps the shared flat
                // seam, ghost-free.
                let drop_before = match dragfloat_active_before_for(
                    ui,
                    &version_active_key,
                    std::slice::from_ref(&drag.id),
                ) {
                    Some(before) => {
                        let inside = ui
                            .input(|i| {
                                i.pointer
                                    .interact_pos()
                                    .or_else(|| i.pointer.hover_pos())
                            })
                            .is_some_and(|pos| ui.clip_rect().contains(pos));
                        if inside && ui.input(|i| i.pointer.any_released()) {
                            dragfloat_clear(ui, &version_active_key);
                            Some(before)
                        } else {
                            None
                        }
                    }
                    None => flat_drag_resolve(ui, &drag.seat, &rects, false),
                };
                if let Some(before) = drop_before {
                    if let Some(new_order) = batch_reseat_order(
                        &order,
                        std::slice::from_ref(&drag.id),
                        before.as_deref(),
                    ) {
                        let formal = cu
                            .versions
                            .iter()
                            .find(|v| v.id == drag.id)
                            .is_some_and(|v| v.is_formal());
                        if formal {
                            cu.version_move_pick =
                                Some((drag.id.clone(), new_order));
                        } else {
                            acts.push(CanonicalAct::MoveVersion {
                                version_id: drag.id.clone(),
                                ordered_ids: new_order,
                                increment: None,
                            });
                        }
                    }
                }
            }
        }
        // The version wall's insertion-seam seat (S4 grid
        // seat): gap click locates, hover previews, empty
        // version list seats seam 0 on a strip. List
        // identity for the paste dispatch (S3): Other +
        // "versions:{module_id}" -- independent of any
        // version card existing. Never while a drag rides.
        if !matches!(&cu.version_drag, Some(d) if d.seat.armed())
            && !matches!(&cu.page_drag, Some(d) if d.seat.armed())
        {
            let slots: Vec<(usize, egui::Rect)> = order
                .iter()
                .enumerate()
                .filter_map(|(i, id)| cu.version_card_rects.get(id).map(|r| (i, *r)))
                .collect();
            let empty_area = if slots.is_empty() {
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(wall_w, 28.0),
                    egui::Sense::hover(),
                );
                Some(rect)
            } else {
                None
            };
            if grid_seam_seat_cfg(
                ui,
                &slots,
                &order,
                &SeamSeatConfig::new(Some(version_list.clone()), empty_area),
                &mut self.page_ref.target,
            ) {
                // A click that landed on a version card
                // belongs to the card (user report
                // 2026-12-22: the seam seat's press/release
                // pair rule could also claim an edge click
                // while the wall scrolled, clearing the
                // pick so a change-version confirm landed
                // the seed version). The card activation
                // below overrides the seam target.
                if version_click.is_none() {
                    cu.selected_refs.clear();
                }
                ui.ctx().request_repaint();
            } else if grid_blank_click(ui, &slots) {
                self.page_ref.target.clear();
                cu.selected_refs.clear();
                ui.ctx().request_repaint();
            }
        }
        if let Some((vid, open)) = version_click {
            cu.selected_refs.clear();
            self.page_ref.target.activate_card(version_list, vid.clone());
            acts.push(CanonicalAct::SelectVersion(vid.clone()));
            if open {
                acts.push(CanonicalAct::OpenPageLight {
                    version_id: vid,
                    slot: 0,
                });
            }
            ui.ctx().request_repaint();
        }
        // The page card's float, deferred past the
        // version wall so its cards never cover it on the
        // trip down (drag-float batch).
        if let Some(drag) = cu.page_drag.as_ref().filter(|d| d.seat.armed()).cloned() {
            if let Some(pos) = ui.input(|i| {
                i.pointer.interact_pos().or_else(|| i.pointer.hover_pos())
            }) {
                if ui.clip_rect().contains(pos) {
                    let cover_page = cu
                        .pages
                        .iter()
                        .position(|pg| pg.reference_id == drag.id)
                        .unwrap_or(0);
                    let face = drag_float_face(
                        drag.seat.title.clone(),
                        cu.selected()
                            .map(|v| v.id.clone())
                            .unwrap_or_default(),
                        cover_page,
                        None,
                        None,
                        CardTags {
                            language: cu.pages_language.clone(),
                            missing: cu.pages_fallback,
                            ..Default::default()
                        },
                    );
                    let rect = drag_ghost_rect(
                        pos,
                        drag.seat.grab,
                        drag.seat.size,
                        ui.clip_rect(),
                    );
                    self.paint_drag_float(ui, rect, &face, drag.seat.ids.len());
                }
            }
        }
        // The version card itself floats (drag-float
        // batch, user ruling 2026-12-21): its first-page
        // cover, title and merged tags as the wall card
        // presents them. The shared float paints on this
        // ui — no Foreground-layer form in the contract —
        // so over the sidebar it stands down.
        if let Some(drag) = cu.version_drag.as_ref().filter(|d| d.seat.armed()).cloned() {
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cu.version_drag = None;
            } else if let Some(pos) = ui.input(|i| {
                i.pointer.interact_pos().or_else(|| i.pointer.hover_pos())
            }) {
                if ui.clip_rect().contains(pos) {
                    let tags = cu
                        .versions
                        .iter()
                        .find(|v| v.id == drag.id)
                        .map(|version| version_card_tags(version, &presented_lang, in_use_id.as_deref() == Some(version.id.as_str())))
                        .unwrap_or_default();
                    let face = drag_float_face(
                        drag.seat.title.clone(),
                        drag.id.clone(),
                        0,
                        None,
                        None,
                        tags,
                    );
                    let rect = drag_ghost_rect(
                        pos,
                        drag.seat.grab,
                        drag.seat.size,
                        ui.clip_rect(),
                    );
                    self.paint_drag_float(ui, rect, &face, 1);
                }
            }
        }
        if ui.input(|i| i.pointer.any_released()) {
            cu.version_drag = None;
            // The page drag's clear stands here too (line
            // WK): a page drag released over the version
            // wall was spent by the drop check above, and
            // its own section no longer clears it early.
            cu.page_drag = None;
        }
        // (No empty-wall note below the section: the
        // clean form carries no note rows under 版本管理
        // either, line WV — a module with no versions
        // shows the bare title; its first version
        // arrives through the drop import road.)
        // ---- 模块详情: import ledger + reference counts ----
        // Ruling 2026-12-21: the module's formal head,
        // import count, last import and reference counts
        // stand in their own section below 版本管理 — the
        // numbers never ride the module card. A failed
        // stats read shows the standing empty mark in
        // place of each ledger number; the face itself is
        // never blocked by the read.
        ui.add_space(20.0);
        group_header(ui, tr("模块详情"), None, 0, |_| {});
        {
            let stats = cu.import_stats;
            let latest_formal = canonical_latest_formal_number(&cu.versions)
                .map(|n| format!("v{n}"))
                .unwrap_or_else(|| "—".to_string());
            let batches = stats
                .map(|s| s.batches.to_string())
                .unwrap_or_else(|| "—".to_string());
            let last_import = match stats {
                Some(s) if s.last_created_ms > 0 => fmt_time(s.last_created_ms),
                _ => "—".to_string(),
            };
            let index_refs = stats
                .map(|s| {
                    format!(
                        "{} {} · {} {}",
                        tr("保持最新"),
                        s.latest_index_refs,
                        tr("固定版本"),
                        s.fixed_index_refs
                    )
                })
                .unwrap_or_else(|| "—".to_string());
            let demo_refs = stats
                .map(|s| {
                    format!(
                        "{} {} · {} {}",
                        tr("保持最新"),
                        s.latest_demo_refs,
                        tr("固定版本"),
                        s.fixed_demo_refs
                    )
                })
                .unwrap_or_else(|| "—".to_string());
            egui::Grid::new("canonical-module-detail")
                .num_columns(2)
                .spacing([24.0, 6.0])
                .show(ui, |ui| {
                    for (label, value) in [
                        (tr("正式版本"), latest_formal),
                        (tr("导入次数"), batches),
                        (tr("最近导入"), last_import),
                        (tr("引用索引"), index_refs),
                        (tr("关联演示"), demo_refs),
                    ] {
                        ui.label(egui::RichText::new(label).weak());
                        ui.label(value);
                        ui.end_row();
                    }
                });
        }
        // The republish dialog (ruling 2026-12-21, 我方
        // 新增): the chosen number (seeded with the latest
        // formal number's minor bump, editable, validated
        // for format and collision before anything
        // submits) and the impact in the standing caliber
        // — follow-latest index/presentation references
        // move to the new version, fixed references keep
        // their pin; the counts are the import-stats
        // read's. Confirm fires the Republish act; every
        // dismissal just closes.
        if let Some(prompt) = cu.republish_prompt.clone() {
            let check =
                canonical_republish_number_check(&cu.versions, &prompt.number_input);
            let subtitle = craft_i18n::fmt(
                tr("将 v{number} 的内容作为新的正式版发布"),
                &[("number", &prompt.source_number)],
            );
            let mut submitted = false;
            let resp = crate::modal_kit::show(
                ui.ctx(),
                crate::modal_kit::ModalSpec::new(
                    egui::Id::new("canonical-republish"),
                    tr("重新发布为新版本"),
                    ChromeIcon::Bell,
                )
                .no_icon()
                .subtitle(&subtitle)
                .width(460.0),
                |ui| {
                    ui.horizontal(|ui| {
                        ui.label(tr("新版本号"));
                        if let Some(standing) = &mut cu.republish_prompt {
                            ui.add(
                                egui::TextEdit::singleline(
                                    &mut standing.number_input,
                                )
                                .desired_width(160.0)
                                .hint_text("1.1.0"),
                            );
                        }
                    });
                    match &check {
                        Ok(_) => {}
                        Err("taken") => {
                            ui.label(
                                egui::RichText::new(tr(
                                    "该版本号已被活动正式版占用，请换一个",
                                ))
                                .color(egui::Color32::from_rgb(0xb0, 0x6a, 0x00)),
                            );
                        }
                        Err(_) => {
                            ui.label(
                                egui::RichText::new(tr(
                                    "版本号格式应为 X.Y.Z（如 1.1.0）",
                                ))
                                .color(egui::Color32::from_rgb(0xb0, 0x6a, 0x00)),
                            );
                        }
                    }
                    ui.add_space(6.0);
                    match cu.import_stats {
                        Some(stats) => {
                            ui.label(craft_i18n::fmt(
                                tr("保持最新的引用将跟随新版：索引 {index} 处、演示 {demo} 处"),
                                &[
                                    ("index", &stats.latest_index_refs.to_string()),
                                    ("demo", &stats.latest_demo_refs.to_string()),
                                ],
                            ));
                            ui.label(craft_i18n::fmt(
                                tr("固定版本的引用不受影响：索引 {index} 处、演示 {demo} 处"),
                                &[
                                    ("index", &stats.fixed_index_refs.to_string()),
                                    ("demo", &stats.fixed_demo_refs.to_string()),
                                ],
                            ));
                        }
                        None => {
                            ui.label(tr(
                                "保持最新的引用将跟随新版，固定版本的引用不受影响。",
                            ));
                        }
                    }
                    submitted = crate::modal_kit::footer(
                        ui,
                        tr("重新发布"),
                        check.is_ok(),
                    );
                },
            );
            if resp.should_close() {
                cu.republish_prompt = None;
            } else if submitted {
                if let Ok(number) = check {
                    acts.push(CanonicalAct::Republish {
                        version_id: prompt.version_id.clone(),
                        number,
                    });
                    cu.republish_prompt = None;
                }
            }
        }
        // ---- dialogs (the standard modal family) ----
        // (The version merge confirmation stands above the
        // version wall: the drop and the 合并到 pick arm it,
        // user ruling 2026-12-20 overturning 2026-12-07.)
        // The page merge survivor pick (line WV): the
        // standard confirmation modal with the two
        // entities as its two answers — the primary
        // keeps the first-selected entity, the alt keeps
        // the second; merging never auto-picks (design
        // V2 §2). Every dismissal clears the arm.
        if cu.page_merge_pick.is_some() && !merge_visible {
            cu.page_merge_pick = None;
        }
        if let Some((first_id, second_id)) = cu.page_merge_pick.clone() {
            let mut keep = None;
            let mut cancel = false;
            let dialog = egui::Modal::new(egui::Id::new("canonical-page-merge")).show(ui.ctx(), |ui| {
                ui.heading("合并所选两页");
                ui.label("另一页的全部引用将改指保留页。已发布固定页不能合并。");
                ui.horizontal(|ui| {
                    for id in [&first_id, &second_id] {
                        if let Some((slot,page)) = cu.pages.iter().enumerate().find(|(_,p)| &p.id == id) {
                            ui.vertical(|ui| {
                                ui.set_max_width(196.0);
                                self.thumb_ui_lang(ui, &selected_id, slot, 190.0, Some(&cu.pages_language));
                                ui.label(format!("{} · 第 {} 页 · {} 处引用", cu.pages_language, slot+1, page.reference_count));
                                ui.label(&page.title);
                                if ui.button(format!("保留第 {} 页", slot+1)).clicked() { keep = Some(id.to_string()); }
                            });
                        }
                    }
                });
                cancel = ui.button("取消").clicked();
            });
            if let Some(winner_id) = keep {
                let loser_id = if winner_id == first_id { second_id } else { first_id };
                acts.push(CanonicalAct::MergePages { winner_id, loser_id });
                cu.page_merge_pick = None;
            } else if cancel || dialog.should_close() {
                cu.page_merge_pick = None;
            }
        }
        // A seam drop or same-module paste shares the menu's preview.
        if let Some((id, new_order)) = cu.version_move_pick.take() {
            if let Some(slot) = new_order.iter().position(|v| v == &id) {
                cu.number_prompt = Some((id, NumberEdit::Place {
                    slot, increment: Increment::Patch, number: None,
                }));
            }
        }
        if let Some((id, mut edit)) = cu.number_prompt.take() {
            let expected: NumberOrder = cu.versions.iter()
                .map(|v| (v.id.clone(), v.number.clone())).collect();
            let mut submit = false;
            let undo = matches!(edit, NumberEdit::Undo);
            let resp = crate::modal_kit::show(
                ui.ctx(),
                crate::modal_kit::ModalSpec::new(
                    egui::Id::new("canonical-number-edit"),
                    if undo { tr("撤销上次版本号修订") } else { tr("修订版本号") },
                    ChromeIcon::Bell,
                ).no_icon().width(480.0),
                |ui| {
                    let numbers: std::collections::HashMap<_, _> = expected.iter()
                        .map(|(key, n)| (key.as_str(), n.as_deref().unwrap_or(tr("草稿")))).collect();
                    let old = |key: &str| numbers.get(key).copied().unwrap_or("—");
                    if undo {
                        ui.label(tr("恢复本模块上次修订前的版本号与排列，包含所有自动调整的版本。"));
                        submit = crate::modal_kit::footer(ui, tr("撤销"), true);
                        return;
                    }
                    ui.label(format!("{}  {}", tr("原版本号"), old(&id)));
                    match &mut edit {
                        NumberEdit::Rename { number } => {
                            ui.label(tr("修改后按版本号自动归位"));
                            ui.text_edit_singleline(number);
                        }
                        NumberEdit::Place { slot, increment, number } => {
                            let rest: Vec<_> = expected.iter().filter(|r| r.0 != id).collect();
                            if *slot > rest.len() { ui.label(tr("插入位置已变化")); return; }
                            let up = rest[..*slot].iter().rev().find_map(|r| r.1.as_deref());
                            let down = rest[*slot..].iter().find_map(|r| r.1.as_deref());
                            ui.label(format!("{}  {}      {}  {}", tr("上方版本"), up.unwrap_or("—"),
                                tr("下方版本"), down.unwrap_or("—")));
                            if down.is_some() {
                                ui.horizontal(|ui| {
                                    for (tier, label) in TIERS.into_iter().zip([tr("小修改"), tr("大修改"), tr("新版本")]) {
                                        if ui.selectable_label(number.is_none() && *increment == tier, label).clicked() {
                                            *increment = tier;
                                            *number = None;
                                        }
                                    }
                                });
                            }
                            let mut custom = number.is_some();
                            if ui.checkbox(&mut custom, tr("自定义版本号")).changed() {
                                *number = custom.then(String::new);
                            }
                            if let Some(text) = number { ui.text_edit_singleline(text); }
                        }
                        NumberEdit::Undo => unreachable!(),
                    }
                    let preview = plan_number_edit(&expected, &id, &edit);
                    let mut valid = false;
                    match preview {
                        Ok(rows) => {
                            valid = rows != expected;
                            ui.separator();
                            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                                for (index, (key, label)) in rows.iter().enumerate() {
                                    if let Some(n) = label {
                                        if key == &id || old(key) != n {
                                            let line = format!("{}.   {}  →  {}", index + 1, old(key), n);
                                            if key == &id { ui.strong(line); } else { ui.label(line); }
                                        }
                                    }
                                }
                            });
                        }
                        Err(message) => { ui.colored_label(ui.visuals().error_fg_color, message); }
                    }
                    submit = crate::modal_kit::footer(ui, tr("确认"), valid);
                },
            );
            if !resp.should_close() {
                if submit {
                    acts.push(CanonicalAct::EditNumber { version_id: id, expected, edit });
                } else {
                    cu.number_prompt = Some((id, edit));
                }
            }
        }
        // The group-input form modal (line WV): the one
        // text field the armed operation needs, on the
        // standard form surface (modal_kit::show +
        // footer — the form-dialog family). Confirm
        // fires the same act the retired section-row
        // button fired, against the same targets (the
        // add-language arm names its version; the page
        // arms land in the shown group of the active
        // version); every dismissal just closes.
        if let Some(input) = cu.group_input.clone() {
            let (title, hint, confirm_label) = match &input {
                CanonicalGroupInput::AddLanguage { .. } => {
                    (tr("添加语言组"), tr("语言代码"), tr("添加"))
                }
                CanonicalGroupInput::NewPage => {
                    (tr("新建页面"), tr("新页面标题"), tr("新建"))
                }
                CanonicalGroupInput::ReferencePage => {
                    (tr("引用已有页面"), tr("已有页面 ID"), tr("引用"))
                },
                CanonicalGroupInput::NewAssembly => {
                    (tr("存为拼装"), tr("拼装名称"), tr("保存"))
                }
                CanonicalGroupInput::RenameVersion { .. } => {
                    (tr("重命名"), tr("版本名称"), tr("确定"))
                }
            };
            let mut submitted = false;
            let resp = crate::modal_kit::show(
                ui.ctx(),
                crate::modal_kit::ModalSpec::new(
                    egui::Id::new("canonical-group-input"),
                    title,
                    ChromeIcon::Bell,
                )
                .no_icon()
                .width(420.0),
                |ui| {
                    {
                        let buffer = match &input {
                            CanonicalGroupInput::AddLanguage { .. } => {
                                &mut cu.new_language
                            }
                            CanonicalGroupInput::NewPage => &mut cu.new_page_title,
                            CanonicalGroupInput::ReferencePage => {
                                &mut cu.ref_page_id
                            }
                            CanonicalGroupInput::NewAssembly => {
                                &mut cu.assembly_name
                            }
                            CanonicalGroupInput::RenameVersion { .. } => {
                                &mut cu.version_name
                            }
                        };
                        ui.add(
                            egui::TextEdit::singleline(buffer)
                                .desired_width(260.0)
                                .hint_text(hint),
                        );
                    }
                    let enabled = match &input {
                        CanonicalGroupInput::NewPage => true,
                        CanonicalGroupInput::AddLanguage { .. } => {
                            !cu.new_language.trim().is_empty()
                        }
                        CanonicalGroupInput::ReferencePage => {
                            !cu.ref_page_id.trim().is_empty()
                        }
                        CanonicalGroupInput::NewAssembly => {
                            !cu.assembly_name.trim().is_empty()
                        }
                        CanonicalGroupInput::RenameVersion { .. } => {
                            !cu.version_name.trim().is_empty()
                        }
                    };
                    submitted = crate::modal_kit::footer(ui, confirm_label, enabled);
                },
            );
            if resp.should_close() {
                cu.group_input = None;
            } else if submitted {
                match &input {
                    CanonicalGroupInput::AddLanguage { version_id } => {
                        let lang = cu.new_language.trim().to_string();
                        if !lang.is_empty() {
                            acts.push(CanonicalAct::AddLanguage {
                                version_id: version_id.clone(),
                                language: lang,
                            });
                            cu.new_language.clear();
                        }
                    }
                    CanonicalGroupInput::NewPage => {
                        if let Some(version) = &version {
                            acts.push(CanonicalAct::AddPage {
                                version_id: version.id.clone(),
                                language: cu.pages_language.clone(),
                                title: cu.new_page_title.trim().to_string(),
                            });
                            cu.new_page_title.clear();
                        }
                    }
                    CanonicalGroupInput::ReferencePage => {
                        let pid = cu.ref_page_id.trim().to_string();
                        if !pid.is_empty() {
                            if let Some(version) = &version {
                                acts.push(CanonicalAct::ReferencePage {
                                    version_id: version.id.clone(),
                                    language: cu.pages_language.clone(),
                                    page_id: pid,
                                });
                                cu.ref_page_id.clear();
                            }
                        }
                    }
                    CanonicalGroupInput::RenameVersion { version_id } => {
                        let name = cu.version_name.trim().to_string();
                        if !name.is_empty() {
                            acts.push(CanonicalAct::RenameVersion {
                                version_id: version_id.clone(),
                                name,
                            });
                            cu.version_name.clear();
                        }
                    }
                    CanonicalGroupInput::NewAssembly => {
                        let name = cu.assembly_name.trim().to_string();
                        let page_ids: Vec<String> = cu
                            .selected_in_shown_order()
                            .iter()
                            .map(|p| p.id.clone())
                            .collect();
                        if !name.is_empty() && !page_ids.is_empty() {
                            acts.push(CanonicalAct::CreateAssembly {
                                name,
                                page_ids,
                            });
                            cu.assembly_name.clear();
                        }
                    }
                }
                cu.group_input = None;
            }
        }

        // The translation-link panel (line C): the page's
        // declared associations in both directions, each
        // with its stale state and its review / unlink
        // seats, then the version's other-group pages as
        // candidates with the two direction seats. The
        // association is optional and many-to-many — an
        // empty list is a language-unique page, a standing
        // state the panel says out loud rather than an
        // error. Writes fire acts; the runner refreshes
        // the rows and the reload carries the panel.
        if let Some(panel) = cu.translation_panel.clone() {
            let mut panel_acts: Vec<CanonicalAct> = Vec::new();
            let subtitle = format!(
                "{}「{}」{}",
                tr("页面"),
                panel.page_title,
                tr("的跨语言翻译关联（可选，可一对多 / 多对一）")
            );
            let resp = crate::modal_kit::show(
                ui.ctx(),
                crate::modal_kit::ModalSpec::new(
                    egui::Id::new("canonical-translation-links"),
                    tr("翻译关联"),
                    ChromeIcon::Bell,
                )
                .no_icon()
                .subtitle(&subtitle)
                .width(560.0),
                |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(420.0)
                        .show(ui, |ui| {
                            if panel.links.is_empty() {
                                ui.label(tr(
                                    "尚未建立关联：此页目前是语言独有页，不与任何其他语言页对应。",
                                ));
                            }
                            for link in &panel.links {
                                ui.horizontal(|ui| {
                                    let (direction, other_title) =
                                        if link.target_page_id == panel.page_id {
                                            (tr("译自"), &link.source_title)
                                        } else {
                                            (tr("译为"), &link.target_title)
                                        };
                                    let other = if other_title.is_empty() {
                                        tr("（无标题）").to_string()
                                    } else {
                                        other_title.clone()
                                    };
                                    ui.label(format!("{direction}「{other}」"));
                                    if link.stale
                                        && link.target_page_id == panel.page_id
                                    {
                                        chip(
                                            ui,
                                            tr("待更新"),
                                            palette_color(CHIP_ORANGE_FG),
                                            CHIP_ORANGE_BG,
                                        );
                                        if ui.button(tr("标记已复核")).clicked() {
                                            panel_acts.push(
                                                CanonicalAct::ReviewTranslationLink {
                                                    link_id: link.id.clone(),
                                                },
                                            );
                                        }
                                    } else if link.stale {
                                        ui.label(tr("对方待更新"));
                                    }
                                    if ui.button(tr("数字检查")).clicked() {
                                        panel_acts.push(
                                            CanonicalAct::CheckTranslationNumbers {
                                                link_id: link.id.clone(),
                                            },
                                        );
                                    }
                                    if ui.button(tr("解除关联")).clicked() {
                                        panel_acts.push(
                                            CanonicalAct::UnlinkTranslation {
                                                link_id: link.id.clone(),
                                            },
                                        );
                                    }
                                });
                            }
                            ui.add_space(8.0);
                            ui.separator();
                            ui.add_space(4.0);
                            ui.label(panel_title_text(tr(
                                "与本版本其他语言组的页面建立关联",
                            )));
                            if panel.candidates.is_empty() {
                                ui.label(tr(
                                    "本版本没有其他语言组的页面可关联。",
                                ));
                            }
                            for cand in &panel.candidates {
                                let already_out = panel.links.iter().any(|l| {
                                    l.source_page_id == panel.page_id
                                        && l.target_page_id == cand.page_id
                                });
                                let already_in = panel.links.iter().any(|l| {
                                    l.source_page_id == cand.page_id
                                        && l.target_page_id == panel.page_id
                                });
                                ui.horizontal(|ui| {
                                    chip(
                                        ui,
                                        &lang_display_name(&cand.language),
                                        palette_color(CHIP_GRAY_FG),
                                        CHIP_GRAY_BG,
                                    );
                                    let cand_title = if cand.title.is_empty() {
                                        tr("（无标题）").to_string()
                                    } else {
                                        cand.title.clone()
                                    };
                                    ui.label(cand_title);
                                    if ui
                                        .add_enabled(
                                            !already_in,
                                            egui::Button::new(tr("本页译自它")),
                                        )
                                        .clicked()
                                    {
                                        panel_acts.push(
                                            CanonicalAct::LinkTranslation {
                                                source_page_id: cand
                                                    .page_id
                                                    .clone(),
                                                target_page_id: panel
                                                    .page_id
                                                    .clone(),
                                            },
                                        );
                                    }
                                    if ui
                                        .add_enabled(
                                            !already_out,
                                            egui::Button::new(tr("它译自本页")),
                                        )
                                        .clicked()
                                    {
                                        panel_acts.push(
                                            CanonicalAct::LinkTranslation {
                                                source_page_id: panel
                                                    .page_id
                                                    .clone(),
                                                target_page_id: cand
                                                    .page_id
                                                    .clone(),
                                            },
                                        );
                                    }
                                });
                            }
                        });
                },
            );
            acts.extend(panel_acts);
            if resp.should_close() {
                cu.translation_panel = None;
            }
        }

        // ---- page editor panel ----
        let edit_page_id = match &cu.dialog {
            Some(CanonicalDialog::EditPage { page_id }) => Some(page_id.clone()),
            _ => None,
        };
        if let Some(pid) = edit_page_id {
            let page = cu.pages.iter().find(|p| p.id == pid).cloned();
            ui.add_space(6.0);
            let panel = egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.label(panel_title_text(tr("编辑页面（全局共享实体）")));
                if let Some(page) = &page {
                    if page.reference_count > 1 {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} {} {}",
                                tr("此页面正在被多个位置引用（共"),
                                page.reference_count,
                                tr("处）。保存时可选择更新所有引用、仅改当前位置，或存为待发布修订。")
                            ))
                            .color(egui::Color32::from_rgb(0xb0, 0x6a, 0x00)),
                        );
                    }
                    if let Some(size) = cu.edit_content_size {
                        ui.label(format!("{} {size} {}", tr("当前内容"), tr("字节")));
                    }
                    ui.horizontal(|ui| {
                        ui.label(tr("标题"));
                        ui.add(
                            egui::TextEdit::singleline(&mut cu.edit_title)
                                .desired_width(240.0),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label(tr("描述"));
                        ui.add(
                            egui::TextEdit::singleline(&mut cu.edit_desc)
                                .desired_width(240.0),
                        );
                    });
                    ui.label(tr("讲稿"));
                    ui.add(
                        egui::TextEdit::multiline(&mut cu.edit_notes)
                            .desired_width(360.0)
                            .desired_rows(4),
                    );
                    ui.horizontal(|ui| {
                        // Line B1b: a shared page's save parks
                        // for the three-way scope pick first
                        // (update-all default / current
                        // position only / pending-publish
                        // revision); a singly-referenced page
                        // saves directly under the default,
                        // as before.
                        if ui.button(tr("保存信息")).clicked() {
                            let request = ScopedPageEdit::SaveMeta {
                                page_id: pid.clone(),
                                reference_id: page.reference_id.clone(),
                                content_hash: page.content_hash.clone(),
                                title: cu.edit_title.trim().to_string(),
                                description: cu.edit_desc.trim().to_string(),
                                notes_text: cu.edit_notes.clone(),
                            };
                            if crate::page_edit_scope::needs_scope_choice(
                                page.reference_count,
                            ) {
                                cu.edit_scope_pick = Some((
                                    request,
                                    page.reference_count,
                                    Default::default(),
                                ));
                            } else {
                                acts.push(request.into_act(Default::default()));
                            }
                        }
                        if ui.button(tr("从文件替换内容…")).clicked() {
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("PPTX", &["pptx"])
                                .pick_file()
                            {
                                match std::fs::read(&path) {
                                    Ok(bytes) => {
                                        let request =
                                            ScopedPageEdit::ReplaceContent {
                                                page_id: pid.clone(),
                                                reference_id: page
                                                    .reference_id
                                                    .clone(),
                                                data_base64: b64e(&bytes),
                                                title: cu
                                                    .edit_title
                                                    .trim()
                                                    .to_string(),
                                                description: cu
                                                    .edit_desc
                                                    .trim()
                                                    .to_string(),
                                                notes_text: cu.edit_notes.clone(),
                                            };
                                        if crate::page_edit_scope::needs_scope_choice(
                                            page.reference_count,
                                        ) {
                                            cu.edit_scope_pick = Some((
                                                request,
                                                page.reference_count,
                                                Default::default(),
                                            ));
                                        } else {
                                            acts.push(
                                                request
                                                    .into_act(Default::default()),
                                            );
                                        }
                                    }
                                    Err(e) => {
                                        self.say(format!(
                                            "{}：{e}",
                                            tr("读取文件失败")
                                        ));
                                    }
                                }
                            }
                        }
                        if ui.button(tr("关闭")).clicked() {
                            dialog_clear = true;
                        }
                    });
                } else {
                    ui.label(tr("该页面已不在当前页面组中。"));
                    if ui.button(tr("关闭")).clicked() {
                        dialog_clear = true;
                    }
                }
            });
            let panel_rect = panel.response.rect;
            if cu.edit_panel_scroll_pending {
                cu.edit_panel_scroll_pending = false;
                ui.scroll_to_rect(panel_rect, Some(egui::Align::Min));
            }
        }

        // The shared-page scope pick (line B1b): the
        // parked save stands behind the three-way dialog
        // until the user confirms a scope — which fires
        // the same act the panel button would have fired,
        // carrying the pick — or dismisses it, which saves
        // nothing and leaves the editor panel as it was.
        if let Some((request, reference_count, mut picked)) =
            cu.edit_scope_pick.take()
        {
            match crate::page_edit_scope::show_scope_dialog(
                ui.ctx(),
                request.title(),
                reference_count,
                &mut picked,
            ) {
                crate::page_edit_scope::ScopeDialogOutcome::Confirmed(scope) => {
                    acts.push(request.into_act(scope));
                }
                crate::page_edit_scope::ScopeDialogOutcome::Cancelled => {}
                crate::page_edit_scope::ScopeDialogOutcome::Pending => {
                    cu.edit_scope_pick = Some((request, reference_count, picked));
                }
            }
        }

        if dialog_clear {
            cu.dialog = None;
        }
        // No row virtualization on this face (perf P2):
        // the grids are horizontal_wrapped (unequal card
        // heights centre in their row) and bounded by one
        // module's pages/versions; the log still records
        // the body cost so the call can be revisited with
        // numbers.
        wall_perf_log("#31", total_cards, rendered_cards, perf_started);
    }
}

#[test]
fn language_aliases_count_every_page_group_once() {
    let mut version = canonical_version_from(&json!({"kind":"formal","number":"1.0.0"}));
    version.languages = ["中文", "zh", "en"].into_iter().map(|language| CanonicalLanguage {
        language: language.into(), page_group_id: language.into(),
    }).collect();
    version.page_counts = vec![("中文".into(), 0), ("zh".into(), 3), ("en".into(), 0)];
    for _ in 0..2 {
        let tags = version_card_tags(&version, "中文", false);
        assert!(!tags.missing && !tags.empty);
        assert_eq!(tags.lang_pages, [("en".to_owned(), Some(0)), ("zh".to_owned(), Some(3))]);
        assert!(version_card_tags(&version, "en", false).missing);
        version.page_counts.reverse();
    }
}

#[test]
fn empty_language_group_is_not_a_translation() {
    let mut version = canonical_version_from(&json!({"kind":"formal","number":"1.0.0"}));
    version.languages = ["zh", "en"].into_iter().map(|language| CanonicalLanguage {
        language: language.into(), page_group_id: language.into(),
    }).collect();
    version.page_counts = vec![("zh".into(), 2), ("en".into(), 0)];
    let tags = version_card_tags(&version, "英文", true);
    assert!(tags.missing);
    let mut labels = Vec::new();
    tags.visit(|text, _, _| labels.push(text));
    assert_eq!(labels, ["v1.0.0".to_owned(), lang_display_name("zh"), tr("缺译").to_owned()]);
    assert!(!version_card_tags(&version, "中文", false).missing);
    version.page_counts[0].1 = 0;
    let empty = version_card_tags(&version, "en", false);
    assert!(empty.empty && !empty.missing);
    version.page_counts.clear();
    assert!(!version_card_tags(&version, "en", false).missing);
}
