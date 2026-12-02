use super::*;
use crate::content_detail::page_id_at;

// ----------------------------------------------------------------
// #101 内容块详情 — 历史版本墙簇. Split from content_detail.rs
// (structure audit §4): unit_history_ui, the working / numbered
// version cards, the history thumbnail strip and drag resolve,
// plus the vh_* paint helpers the cards share.
// ----------------------------------------------------------------

/// Pages of `version` whose entity ids do not occur in
/// `head` — the prototype's 新增 count for a draft publish.
fn added_pages(version: &Value, head: Option<&Value>) -> usize {
    let Some(head) = head else {
        return i(version, "page_count").max(0) as usize;
    };
    let head_ids: Vec<String> = head
        .get("pages")
        .and_then(Value::as_array)
        .map(|pages| pages.iter().map(|p| s(p, "id")).collect())
        .unwrap_or_default();
    version
        .get("pages")
        .and_then(Value::as_array)
        .map(|pages| {
            pages
                .iter()
                .filter(|p| !head_ids.contains(&s(p, "id")))
                .count()
        })
        .unwrap_or_else(|| i(version, "page_count").max(0) as usize)
}

/// The #31 bind pick's target strip, resolved per frame
/// (user ruling 2026-12-01): the module language's latest
/// published version — bindings address published
/// versions, the module candidates' own rule — with every
/// page's state against the pick's binding snapshot:
/// (bound, occupied) per slot, plus the pick's effective
/// selection for the washes.
#[derive(Clone)]
pub(super) struct Bind31Strip {
    pub target_version_id: String,
    pub page_ids: Vec<String>,
    pub states: Vec<(bool, bool)>,
    pub selected: Vec<String>,
}

/// A candidate press on a numbered history thumbnail
/// (history drag-add, user supplement 2026-12-01): the
/// source version + slot and the shared long-press gate,
/// with the grab point and thumb size for the ghost.
#[derive(Clone)]
pub(super) struct HistAddPress {
    pub version_id: String,
    pub slot: usize,
    pub gate: LongPressGate,
    pub grab: egui::Vec2,
    pub size: egui::Vec2,
}

/// Shared context for one history line's rendering.
/// Right-click language marking (user ruling 2026-12-01):
/// the line a card's version belongs to, plus every line
/// of the block for the collision pre-check. The WORKING
/// card's strip carries one in page-selection form (its
/// pages hold the #31 page selection — full set relabels
/// the line, a subset migrates); numbered cards' strips
/// and every card's background layer carry one in
/// whole-line form (their pages are inert snapshots —
/// the card marks its whole rendition line).
#[derive(Clone)]
struct HistMarkCtx {
    rendition_id: String,
    form: String,
    lang: String,
    rows: Vec<RendRow>,
}

struct HistCtx {
    row: RendRow,
    /// The version the line is using (USE_SEL ?? the current
    /// published head).
    using_id: Option<String>,
    /// The current published head version (first normal in
    /// payload order), for 新增 counts and derivations.
    head_normal: Option<Value>,
    /// Enabled history languages: en first, then the other
    /// renditions' languages.
    langs: Vec<String>,
    mounts: Vec<Value>,
    is_super: bool,
    my_name: String,
    /// Version ids a live edit lock names as its opened
    /// version (phase 2, the 「编辑中」 badge): both lock key
    /// shapes record the opened version on the row, so one
    /// list serves every numbered card.
    editing_versions: Vec<String>,
    /// Rendition ids whose one working-draft slot a live
    /// `work:` lock writes through: their working card
    /// wears the badge too — the draft is where the other
    /// window's saves will land.
    editing_work: Vec<String>,
}

/// One history language's resolved state for one version:
/// an explicit mount wins; otherwise the derivation of
/// SPEC §10.7 (target rendition basis vs this version).
fn hist_lang_state(ctx: &HistCtx, detail: &Value, version: &Value, lang: &str) -> &'static str {
    let vid = s(version, "id");
    for m in &ctx.mounts {
        if s(m, "version_id") == vid && s(m, "lang") == lang {
            return match s(m, "state").as_str() {
                "synced" => "synced",
                "stale" => "stale",
                _ => "missing",
            };
        }
    }
    let target = detail
        .get("renditions")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter().find(|r| {
                s(&r["rendition"], "lang") == lang
                    && s(&r["rendition"], "id") != ctx.row.rendition_id
            })
        });
    let Some(target) = target else {
        return "missing";
    };
    let is_current = ctx
        .head_normal
        .as_ref()
        .is_some_and(|h| s(h, "id") == vid);
    if !is_current {
        return "missing";
    }
    let target_latest = target.get("latest").cloned().unwrap_or(Value::Null);
    if target_latest.is_object()
        && i(&target_latest, "basis_revision") >= i(version, "basis_revision")
    {
        "synced"
    } else {
        "stale"
    }
}

impl App {
    /// The live page-edit lock rows behind the version
    /// cards' 「编辑中」 badge (phase 2), through the App
    /// cache: read at most once per few seconds, so the
    /// history face's per-frame render never calls per
    /// frame, and another window's lock shows up (and
    /// clears) within the cadence. The dispatch list arm
    /// already filters to rows that still stand; a failed
    /// read (no local library — the locks are a
    /// local-library face) reads as no locks.
    fn edit_locks_cached(&mut self) -> Vec<Value> {
        let stale = self.edit_lock_cache.as_ref().map_or(true, |(at, _)| {
            at.elapsed() >= std::time::Duration::from_secs(3)
        });
        if stale {
            let locks = self
                .call_work("GET", "/v1/edit-locks", None)
                .ok()
                .and_then(|r| r.get("locks").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            self.edit_lock_cache = Some((std::time::Instant::now(), locks));
        }
        self.edit_lock_cache
            .as_ref()
            .map(|(_, locks)| locks.clone())
            .unwrap_or_default()
    }

    // ------------------------------------------------------------
    // History (SPEC §7, histHtmlForBlk @2555): ONE line for the
    // shown rendition — the unnumbered working-draft card
    // always first, then the numbered cards in display order.
    // Card anatomy follows the final cascade (SPEC §10.2);
    // interactions follow §10.10 as amended by the user's
    // rulings: a card click only SELECTS (accent border + ring;
    // the wall never follows — the bottom bar opens the
    // selection), a thumbnail click selects the thumbnail, a
    // thumbnail double-click opens #406 at that page, a card
    // drag reorders the line (the working card's drag is the
    // 定号插入）. Head segments hide under width pressure in
    // the prototype's order (languages first, then badges).
    // ------------------------------------------------------------
    pub(super) fn unit_history_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        acts: &mut Vec<DetailAct>,
    ) {
        ui.add_space(20.0);
        // Section title (16px strong, plain line box) + the
        // standard section gap add_space(10) below it — the
        // settings section_title construction. A RichText
        // line_height does not create this distance (the
        // layouter centers the glyphs in the taller line box);
        // the 2026-12-01 line-height attempt is replaced by
        // this direct spacing.
        ui.label(egui::RichText::new(tr("版本管理")).strong().size(16.0));
        ui.add_space(10.0);
        let rows = rendition_rows(&st.detail);
        let Some(row) = rows
            .iter()
            .find(|r| Some(&r.rendition_id) == st.selected_rendition.as_ref())
            .or_else(|| rows.first())
            .cloned()
        else {
            return;
        };
        let head_normal = row
            .versions
            .iter()
            .find(|v| s(v, "status") == "normal")
            .cloned();
        let using_id = row
            .use_sel
            .clone()
            .or_else(|| head_normal.as_ref().map(|v| s(v, "id")));
        let mut langs: Vec<String> = vec!["en".to_string()];
        for r in &rows {
            if r.rendition_id != row.rendition_id
                && r.lang != row.lang
                && !langs.contains(&r.lang)
            {
                langs.push(r.lang.clone());
            }
        }
        // Page edit lock badges (phase 2): which versions
        // a live lock names, and which renditions' working
        // slots one writes through.
        let locks = self.edit_locks_cached();
        let editing_versions: Vec<String> = locks
            .iter()
            .map(|l| s(l, "version_id"))
            .filter(|v| !v.is_empty())
            .collect();
        let editing_work: Vec<String> = locks
            .iter()
            .filter(|l| s(l, "lock_key").starts_with("work:"))
            .map(|l| s(l, "rendition_id"))
            .filter(|v| !v.is_empty())
            .collect();
        let ctx = HistCtx {
            using_id,
            head_normal,
            langs,
            mounts: st
                .detail
                .get("lang_mounts")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            is_super: self.role() == "super",
            my_name: self
                .user
                .as_ref()
                .and_then(|u| u.get("display_name"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            editing_versions,
            editing_work,
            row,
        };
        // Bind31 (user ruling 2026-12-01): while the #31
        // bind pick is live on this frame, resolve its
        // target strip into the frame scratch — the thumbs
        // below read their state from it — and say how the
        // face works while the pick owns it.
        let strip = self.bind31_strip_for(st, &rows);
        st.bind31_target_rects.clear();
        let has_strip = strip.is_some();
        st.bind31_strip = strip;
        if has_strip {
            ui.label(
                egui::RichText::new(tr("点选目标版本的页完成绑定，或把页拖到顶部当前页缩略图上"))
                    .size(12.5)
                    .color(palette_color(ACCENT_DEEP)),
            );
            ui.add_space(6.0);
        }
        if ctx.row.working.is_none() {
            st.selected_working_card = false;
            // The visual source follows the functional
            // flag: a working card that no longer exists
            // cannot stay lit, nor light up again if one
            // reappears.
            if matches!(st.visual_sel, Some(UnitVisualSel::WorkingCard)) {
                st.visual_sel = None;
            }
        }
        let versions = display_versions(&ctx.row);
        // Whole-card right-click language marking (user
        // ruling 2026-12-01, the version-card extension of
        // the page marking): the cards are not widgets —
        // their selection and drags resolve from raw
        // pointer state in hist_drag_resolve — so the menu
        // rides an interact layer over each card's
        // PREVIOUS-frame rect (the hist_card_h
        // measured-height precedent), created here, before
        // this frame's cards are drawn. The layer therefore
        // sits UNDER the card's own widgets: buttons and
        // thumbnails keep their clicks, and the layer only
        // hears the card's background — head, caption and
        // padding (the thumbnails carry the same menu in
        // the same whole-line form, see hist_thumbs_ui).
        // The pick is the whole line: every version of a
        // line shares the rendition's one language, so a
        // card marks its line — the #31 full-set relabel.
        // The stored rects carry their rendition id; a
        // line switch voids them.
        if let Some((rects_rendition, rects)) =
            st.hist_card_rects.clone().filter(|_| st.bind31_strip.is_none())
        {
            if rects_rendition == ctx.row.rendition_id {
                let mark_ctx = HistMarkCtx {
                    rendition_id: ctx.row.rendition_id.clone(),
                    form: ctx.row.form.clone(),
                    lang: ctx.row.lang.clone(),
                    rows: rows.clone(),
                };
                for (key, rect) in rects {
                    let version = if key == "working" {
                        ctx.row.working.clone()
                    } else {
                        versions.iter().find(|v| s(v, "id") == key).cloned()
                    };
                    let Some(version) = version else { continue };
                    let resp = ui.interact(
                        rect,
                        egui::Id::unique(("hist_card_mark", &st.unit_id, &key)),
                        egui::Sense::click(),
                    );
                    if resp.secondary_clicked() {
                        // A right-click selects the card
                        // first (the Explorer discipline
                        // the wall and the page menus
                        // follow), with the thumb click's
                        // own selection writes.
                        st.selected_working_card = key == "working";
                        st.selected_version = Some(s(&version, "id"));
                        st.bind_pick = None;
                        st.selected_page = None;
                        // Cross-face single activation (user
                        // ruling 2026-12-02): this selection
                        // also retires the page face's single
                        // selection — a standing page
                        // multi-selection (page_sel non-empty)
                        // is exempt, per the ruling's premise.
                        // Both seam pins retire with the
                        // click in the same gate
                        // (seam/selection mutual exclusion).
                        if st.page_sel.is_empty() {
                            st.page_anchor = None;
                            st.pinned_seam = None;
                            st.seam_press = None;
                            st.vh_pinned_seam = None;
                            st.vh_seam_press = None;
                        }
                        st.visual_sel = if key == "working" {
                            Some(UnitVisualSel::WorkingCard)
                        } else {
                            Some(UnitVisualSel::VersionCard(key.clone()))
                        };
                    }
                    let version_id = s(&version, "id");
                    resp.context_menu(|ui| {
                        self.hist_line_mark_menu(
                            ui,
                            &mark_ctx,
                            &version_id,
                            &version,
                            acts,
                        );
                    });
                }
            }
        }
        let mut keys: Vec<String> = if ctx.row.working.is_some() {
            vec!["working".to_string()]
        } else {
            Vec::new()
        };
        keys.extend(versions.iter().map(|v| s(v, "id")));
        // Geometry (user ruling 2026-11-30): the version
        // cards take the #6 width standard — showroom_columns
        // at the 280 minimum — replacing the prototype
        // grid's repeat(auto-fill, minmax(248px, 1fr)) with
        // its 300px cap and the <=640px full-width rule; a
        // single full-width column now falls out of the
        // shared formula on its own at narrow widths.
        let (cols, card_w) = showroom_columns(ui, 280.0);
        // H2 (visual pass 2026-11-26): measured heights are
        // only valid at the card width they were taken at.
        if (card_w - st.hist_card_w).abs() > 0.5 {
            st.hist_card_h.clear();
            st.hist_card_w = card_w;
        }
        // Uniform card height (user ruling 2026-11-27): the
        // prototype's .vh-list is align-items:stretch, but a
        // per-row max re-lays-out every card whenever the row
        // composition changes — publishing the draft removes its
        // card and the remaining cards jump to a new height. Use
        // ONE sticky max across the whole line: every card is the
        // same height, and the target never shrinks when the
        // draft card leaves (its measured height stays as the
        // floor). 0 = nothing measured yet, so cards render
        // naturally and are measured on this pass.
        let target_h = st
            .hist_card_h
            .values()
            .cloned()
            .fold(0.0f32, f32::max);
        let mut card_rects: Vec<(String, egui::Rect)> = Vec::new();
        let mut hot_rects: Vec<egui::Rect> = Vec::new();
        // The working card's thumbnail rects (slot order),
        // the working-page drag's hit geometry.
        let mut wp_rects: Vec<(usize, egui::Rect)> = Vec::new();
        for row_start in (0..keys.len()).step_by(cols) {
            let row_keys = &keys[row_start..(row_start + cols).min(keys.len())];
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for key in row_keys {
                    let (rect, hots) = if key == "working" {
                        self.hist_working_card_ui(ui, st, &ctx, &rows, card_w, target_h, &mut wp_rects, acts)
                    } else {
                        let version = versions
                            .iter()
                            .find(|v| s(v, "id") == *key)
                            .cloned()
                            .unwrap_or(Value::Null);
                        self.hist_version_card_ui(
                            ui,
                            st,
                            &ctx,
                            &rows,
                            &version,
                            card_w,
                            target_h,
                            acts,
                        )
                    };
                    card_rects.push((key.clone(), rect));
                    hot_rects.extend(hots);
                }
            });
            ui.add_space(12.0);
        }
        if st.bind31_strip.is_some() {
            // The pick owns the face's gestures: the card
            // drag, the working-page drag and the drag-add
            // all stand down, and any press they armed is
            // cleared so none can leak past the pick.
            st.vh_press = None;
            st.vh_drag = None;
            st.wp_press = None;
            st.wp_drag = None;
            st.hist_add_press = None;
            st.hist_add_drag = None;
            // The version seam's presses stand down with
            // them (the pin itself survives the pick — it is
            // a paste target, not a gesture).
            st.vh_seam_press = None;
            st.vh_blank_press = None;
        } else {
            self.hist_drag_resolve(ui, st, &ctx, &versions, &card_rects, &hot_rects, acts);
            self.wp_drag_resolve(ui, st, &ctx, &wp_rects, acts);
            self.hist_add_resolve(ui, st, &ctx, &wp_rects, acts);
            self.hist_seam_resolve(ui, st, &ctx, &versions, &card_rects);
        }
        // File this frame's card rects for the next frame's
        // whole-card right-click layer (see above).
        st.hist_card_rects = Some((ctx.row.rendition_id.clone(), card_rects));
    }

    /// The whole-line language-marking menu body the
    /// version cards' right-click surfaces share (user
    /// ruling 2026-12-01): identical in form and list to
    /// the page menus — 「标记语言」 over mark_lang_options(),
    /// the line's current language ticked and disabled.
    /// The pick names the card's version with its FULL
    /// page set as both the pick and the whole, so
    /// DetailAct::MarkLangPages takes its whole-line
    /// relabel branch (the #31 full-set form): the
    /// rendition's language changes, every version card
    /// of the line follows on the reload, and the relabel
    /// lands on the undo stack like the wall's. The
    /// collision pre-check mirrors the page menus (core
    /// re-checks as the backstop).
    fn hist_line_mark_menu(
        &self,
        ui: &mut egui::Ui,
        mark: &HistMarkCtx,
        version_id: &str,
        version: &Value,
        acts: &mut Vec<DetailAct>,
    ) {
        let mark_options = self.mark_lang_options();
        ui.menu_button(tr("标记语言"), |ui| {
            ui.set_min_width(140.0);
            for (code, label) in &mark_options {
                let current = mark.lang == *code;
                let text = if current {
                    format!("✓ {label}")
                } else {
                    label.clone()
                };
                if ui
                    .add_enabled(!current, egui::Button::new(text))
                    .clicked()
                {
                    let all_page_ids: Vec<String> = version
                        .get("pages")
                        .and_then(|ps| ps.as_array())
                        .map(|ps| {
                            ps.iter()
                                .map(|pg| s(pg, "id"))
                                .filter(|x| !x.is_empty())
                                .collect()
                        })
                        .unwrap_or_default();
                    let collides = mark.rows.iter().any(|r| {
                        r.rendition_id != mark.rendition_id
                            && r.form == mark.form
                            && r.lang == *code
                    });
                    acts.push(DetailAct::MarkLangPages {
                        version_id: version_id.to_string(),
                        rendition_id: mark.rendition_id.clone(),
                        page_ids: all_page_ids.clone(),
                        all_page_ids,
                        cur_lang: mark.lang.clone(),
                        lang: code.clone(),
                        collides,
                    });
                    ui.close();
                }
            }
        });
    }

    /// The unnumbered working-draft card. It exists only while
    /// the rendition has a real working row; publishing opens the
    /// version-type dialog instead of expanding the card.
    #[allow(clippy::too_many_arguments)]
    fn hist_working_card_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        ctx: &HistCtx,
        all_rows: &[RendRow],
        card_w: f32,
        target_h: f32,
        wp_rects: &mut Vec<(usize, egui::Rect)>,
        acts: &mut Vec<DetailAct>,
    ) -> (egui::Rect, Vec<egui::Rect>) {
        let mut hots: Vec<egui::Rect> = Vec::new();
        // H2: pad to the line's uniform stretch target by the
        // amount this card's natural height falls short of it.
        let own_natural = st.hist_card_h.get("working").copied().unwrap_or(0.0);
        let pad = (target_h - own_natural).max(0.0);
        let Some(src) = ctx.row.working.clone() else {
            return (egui::Rect::NOTHING, hots);
        };
        let added = added_pages(&src, ctx.head_normal.as_ref());
        let base_semver = ctx
            .head_normal
            .as_ref()
            .map(|v| s(v, "semver"))
            .or_else(|| {
                ctx.row
                    .versions
                    .iter()
                    .find(|v| s(v, "status") != "working")
                    .map(|v| s(v, "semver"))
            })
            .unwrap_or_default();
        let selected = matches!(&st.visual_sel, Some(UnitVisualSel::WorkingCard));
        let inner_w = (card_w - 22.0).max(160.0);
        // Card border (user ruling 2026-11-27, superseding
        // 2026-11-26): a constant 1.5px in every state — the
        // selected card changes the frame's COLOUR only, and
        // no outer ring is painted. The unnumbered working
        // card is never dashed (the prototype's .newver is
        // solid; dashes belong to numbered drafts / rejected).
        let frame_resp = egui::Frame::NONE
            .fill(palette_color(PANEL_BG))
            .stroke(egui::Stroke::new(
                1.5,
                if selected {
                    ACCENT
                } else {
                    palette_color(LINE_34)
                },
            ))
            .corner_radius(6)
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(inner_w);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.spacing_mut().button_padding = egui::vec2(10.0, 2.0);
                        self.bigver_chip(ui, tr("未定号"), false);
                        vh_badge(ui, tr("草稿"), palette_color(CHIP_ORANGE_FG), CHIP_ORANGE_BG);
                        if ctx.editing_versions.iter().any(|id| id == &s(&src, "id"))
                            || ctx
                                .editing_work
                                .iter()
                                .any(|r| r == &ctx.row.rendition_id)
                        {
                            // 「编辑中」 (phase 2): this draft
                            // is open in an editor, or it is
                            // the working slot a published
                            // version's editor writes through.
                            vh_badge(ui, tr("编辑中"), palette_color(ACCENT), CHIP_BLUE_BG);
                        }
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let pub_resp = vh_btn_primary(ui, tr("发布"));
                                hots.push(pub_resp.rect);
                                if pub_resp.clicked() {
                                    acts.push(DetailAct::OpenDraftPublish(DraftPublishState {
                                        unit_id: st.unit_id.clone(),
                                        kind: DraftPublishKind::Working {
                                            working_id: Some(s(&src, "id")),
                                            rendition_id: ctx.row.rendition_id.clone(),
                                            head_id: ctx
                                                .row
                                                .latest
                                                .as_ref()
                                                .map(|v| s(v, "id"))
                                                .unwrap_or_default(),
                                            head_is_draft: ctx
                                                .row
                                                .latest
                                                .as_ref()
                                                .is_some_and(|v| s(v, "status") == "draft"),
                                            added,
                                        },
                                        base_semver: base_semver.clone(),
                                        bump: 1,
                                        note: String::new(),
                                        focus: true,
                                    }));
                                }
                            },
                        );
                    });
                // Thumbs: the working page set.
                let mark_ctx = HistMarkCtx {
                    rendition_id: ctx.row.rendition_id.clone(),
                    form: ctx.row.form.clone(),
                    lang: ctx.row.lang.clone(),
                    rows: all_rows.to_vec(),
                };
                self.hist_thumbs_ui(
                    ui,
                    st,
                    &src,
                    &s(&src, "id"),
                    inner_w,
                    true,
                    ctx.row.working.as_ref().map(|w| s(w, "id")),
                    &mut hots,
                    Some(wp_rects),
                    acts,
                    Some(&mark_ctx),
                    None,
                );
                ui.add_space(8.0);
                let meta = if ctx.my_name.is_empty() {
                    tr("刚刚 · 我").to_string()
                } else {
                    craft_i18n::fmt(
                        tr("刚刚 · 我（{name}）"),
                        &[("name", &ctx.my_name)],
                    )
                };
                vh_caption_line(ui, &meta, palette_color(TEXT_FAINT));
                ui.add_space(2.0);
                vh_caption_line(ui, tr("未定号草稿"), palette_color(TEXT_FAINT));
                // H2: absorb the stretch pad at the card's
                // foot — the box grows, the content stays
                // top-aligned (flex stretch semantics).
                if pad > 0.0 {
                    ui.add_space(pad);
                }
                });
            });
        st.hist_card_h.insert(
            "working".to_string(),
            frame_resp.response.rect.height() - pad,
        );
        (frame_resp.response.rect, hots)
    }

    /// One numbered history card (SPEC §10.2/§10.9).
    #[allow(clippy::too_many_arguments)]
    fn hist_version_card_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        ctx: &HistCtx,
        all_rows: &[RendRow],
        version: &Value,
        card_w: f32,
        target_h: f32,
        acts: &mut Vec<DetailAct>,
    ) -> (egui::Rect, Vec<egui::Rect>) {
        let mut hots: Vec<egui::Rect> = Vec::new();
        let vid = s(version, "id");
        let status = s(version, "status");
        let is_draft = status == "draft";
        let is_rejected = status == "rejected";
        let is_recalled = status == "recalled";
        let is_using = ctx.using_id.as_deref() == Some(vid.as_str());
        // The visual selection is a single source, so the
        // old mirror guard (a numbered card mirroring the
        // working card must not light alongside it) is
        // subsumed: the working card and its mirror can
        // never be the visual selection at the same time.
        let selected = matches!(
            &st.visual_sel,
            Some(UnitVisualSel::VersionCard(id)) if id == &vid
        );
        let inner_w = (card_w - 22.0).max(160.0);
        // H2: the stretch pad for this card (see the working
        // card's note).
        let own_natural = st.hist_card_h.get(&vid).copied().unwrap_or(0.0);
        let pad = (target_h - own_natural).max(0.0);
        // Card border (user ruling 2026-11-27, superseding
        // 2026-11-26): a constant 1.5px in every state; a
        // state may change the border's COLOUR only, and no
        // outer ring is painted. Numbered drafts wear the
        // prototype's amber DASHED frame (.draftv) and
        // rejected cards the rose dashed frame (.pubrej):
        // a dashed card's frame stroke stays transparent at
        // the same 1.5 width (identical geometry) and the
        // dashes are painted over the rect below; a selected
        // dashed card's dashes turn accent, like the solid
        // cards' colour-only selection.
        let dashed = is_draft || is_rejected;
        let stroke = egui::Stroke::new(
            1.5,
            if dashed {
                egui::Color32::TRANSPARENT
            } else if selected {
                ACCENT
            } else {
                palette_color(LINE_34)
            },
        );
        let frame_resp = egui::Frame::NONE
            .fill(palette_color(PANEL_BG))
            .stroke(stroke)
            .corner_radius(6)
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(inner_w);
                    // ---- head (one line, segments hide under
                // pressure: languages first, then badges) ----
                let editing_renum = st
                    .renum_edit
                    .as_ref()
                    .is_some_and(|(id, _)| *id == vid);
                let semver_label = format!("v{}", s(version, "semver"));
                let bigver_w = {
                    let g = ui.painter().layout_no_wrap(
                        semver_label.clone(),
                        egui::FontId::new(12.0, egui::FontFamily::Monospace),
                        palette_color(TEXT_MAIN),
                    );
                    g.size().x + 16.0
                };
                let right_w = {
                    let mut w = 0.0f32;
                    if ctx.is_super && !is_draft && !is_recalled {
                        w += 48.0;
                    }
                    if is_draft {
                        w += 118.0 + 48.0 + 6.0;
                    } else if !is_recalled && !is_rejected {
                        w += 48.0;
                    }
                    if ctx.is_super && !is_draft && !is_recalled && !is_rejected {
                        w += 6.0;
                    }
                    w
                };
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.spacing_mut().button_padding = egui::vec2(10.0, 2.0);
                    if editing_renum {
                        if let Some((_, text)) = &mut st.renum_edit {
                            let resp = ui.add(
                                egui::TextEdit::singleline(text).desired_width(92.0),
                            );
                            hots.push(resp.rect);
                            if st.renum_focus {
                                resp.request_focus();
                                st.renum_focus = false;
                            }
                            let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                            if esc {
                                st.renum_edit = None;
                            } else if resp.lost_focus() {
                                if let Some((_, t)) = st.renum_edit.take() {
                                    let to = t.trim().trim_start_matches('v').to_string();
                                    let from = s(version, "semver");
                                    if !to.is_empty() && to != from {
                                        acts.push(DetailAct::RenumberVersion {
                                            version_id: vid.clone(),
                                            from,
                                            to,
                                        });
                                    }
                                }
                            }
                        }
                    } else {
                        // Accent follows the IN-USE version
                        // (user ruling 2026-12-01), not the
                        // latest published one — a deliberate
                        // deviation from the prototype's
                        // .vh-card.cur (latest) rule, aligned
                        // with the thumbnail wall's in-use
                        // accent (shown_tag_accent).
                        self.bigver_chip(ui, &semver_label, is_using);
                    }
                    // Width budget for the hide ladder using actual chip & button sizes.
                    // Multi-page marker (user ruling 2026-12-01):
                    // the card's thumbnail strip runs one thumb
                    // per row, so a multi-page version reads as
                    // a long strip with nothing saying why —
                    // versions with more than one page wear an
                    // accent-filled 「{n} 页」 badge in the head
                    // tag family. Accent fill, not the amber
                    // pair: amber in this row already means
                    // draft / stale, and a multi-page draft
                    // would stack two amber chips side by side;
                    // the row's other accent fills (the in-use
                    // bigver chip, a synced language chip) carry
                    // version numbers and language codes, never
                    // a page count, so the badge stays
                    // unambiguous. Single-page versions wear
                    // nothing.
                    let page_count = i(version, "page_count").max(0) as usize;
                    let multi_label = (page_count > 1).then(|| {
                        craft_i18n::fmt(tr("{n} 页"), &[("n", &page_count.to_string())])
                    });
                    let badges: Vec<(&str, egui::Color32, egui::Color32)> = {
                        let mut v = Vec::new();
                        if is_draft {
                            v.push((tr("草稿"), palette_color(CHIP_ORANGE_FG), CHIP_ORANGE_BG));
                        }
                        if is_rejected {
                            v.push((tr("未通过"), palette_color(ROSE), ROSE_SOFT_BG));
                        }
                        if is_recalled {
                            v.push((tr("已撤回"), palette_color(ROSE), ROSE_SOFT_BG));
                        }
                        if ctx.editing_versions.iter().any(|id| id == &vid) {
                            // 「编辑中」 (phase 2): a live edit
                            // lock names this version — it is
                            // open in an editor (this window's
                            // own session counts: the badge
                            // states a fact, not a warning).
                            // The blue chip pair, distinct
                            // from amber draft and rose
                            // rejected / recalled.
                            v.push((tr("编辑中"), palette_color(ACCENT), CHIP_BLUE_BG));
                        }
                        if let Some(label) = &multi_label {
                            v.push((label.as_str(), egui::Color32::WHITE, ACCENT));
                        }
                        v
                    };
                    let show_langs = !is_draft && !ctx.langs.is_empty();
                    let badges_w = badges.len() as f32 * 56.0;
                    let langs_w = if show_langs {
                        ctx.langs.len() as f32 * 36.0
                    } else {
                        0.0
                    };
                    let head_left_w = if editing_renum { 96.0 } else { bigver_w };
                    let gap_pad = if right_w > 0.0 { 12.0 } else { 4.0 };
                    let hide_langs = head_left_w + badges_w + langs_w + right_w + gap_pad > inner_w;
                    let hide_badges = hide_langs && (head_left_w + badges_w + right_w + gap_pad > inner_w);
                    if !hide_badges {
                        for (text, fg, bg) in &badges {
                            vh_badge(ui, text, *fg, *bg);
                        }
                    }
                    if show_langs && !hide_langs {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for lang in &ctx.langs {
                                let state = hist_lang_state(ctx, &st.detail, version, lang);
                                let (fill, fg) = match state {
                                    "synced" => (ACCENT, egui::Color32::WHITE),
                                    "stale" => (
                                        egui::Color32::TRANSPARENT,
                                        palette_color(CHIP_ORANGE_FG),
                                    ),
                                    _ => (
                                        palette_color(HOVER_BG),
                                        palette_color(TEXT_FAINT),
                                    ),
                                };
                                // Display-only language labels
                                // (user ruling 2026-12-01): the
                                // chip states the mount state and
                                // nothing more — no click, no
                                // action wording in the tooltip.
                                // The mount toggle that used to
                                // live on this click is gone
                                // with it; the ruling is recorded
                                // in the line's REPORT (the data
                                // layer's set_lang_mount API
                                // remains, UI-less).
                                let tip = match state {
                                    "synced" => craft_i18n::fmt(
                                        tr("{lang} · 已挂译文到该版"),
                                        &[("lang", &lang_display_name(lang))],
                                    ),
                                    "stale" => craft_i18n::fmt(
                                        tr("{lang} · 译文落后于该版"),
                                        &[("lang", &lang_display_name(lang))],
                                    ),
                                    _ => craft_i18n::fmt(
                                        tr("{lang} · 该版未挂译文"),
                                        &[("lang", &lang_display_name(lang))],
                                    ),
                                };
                                // A hand-painted chip in the head
                                // tag family (user ruling
                                // 2026-11-30), not an egui Button:
                                // exactly VH_TAG_H tall like the
                                // bigver chip and the badge, 12px
                                // text, 8px side padding, ink-
                                // centred paint. The Button form
                                // (10px text, own padding/min-size
                                // arithmetic) sat visibly taller
                                // than the version chip and read
                                // as a different family.
                                let font =
                                    egui::FontId::new(12.0, egui::FontFamily::Proportional);
                                let galley = ui
                                    .painter()
                                    .layout_no_wrap(lang.to_uppercase(), font, fg);
                                let chip_w = (galley.size().x + 16.0).max(32.0);
                                let (rect, resp) = ui.allocate_exact_size(
                                    egui::vec2(chip_w, VH_TAG_H),
                                    egui::Sense::hover(),
                                );
                                match state {
                                    "synced" => {
                                        ui.painter().rect_filled(rect, 6.0, fill);
                                    }
                                    "stale" => {}
                                    _ => {
                                        ui.painter().rect_filled(rect, 6.0, fill);
                                        ui.painter().rect_stroke(
                                            rect,
                                            6.0,
                                            egui::Stroke::new(
                                                1.0,
                                                palette_color(FIELD_BORDER),
                                            ),
                                            egui::StrokeKind::Inside,
                                        );
                                    }
                                }
                                paint_tag_text(ui.painter(), rect, galley, fg);
                                let resp = resp.on_hover_text(tip);
                                if state == "stale" {
                                    dashed_card_border(
                                        ui.painter(),
                                        resp.rect,
                                        6.0,
                                        palette_color(CHIP_ORANGE_FG),
                                        1.0,
                                    );
                                }
                            }
                        });
                    }
                    // Right group: [primary/default actions]
                    // then 改号 at the right edge (added first
                    // in right-to-left order).
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if ctx.is_super && !is_draft && !is_recalled {
                            let resp = vh_btn(ui, tr("改号"));
                            hots.push(resp.rect);
                            if resp.clicked() {
                                st.renum_edit =
                                    Some((vid.clone(), s(version, "semver")));
                                st.renum_focus = true;
                            }
                        }
                        if is_draft {
                            let drop_resp = vh_btn(ui, tr("放弃"));
                            hots.push(drop_resp.rect);
                            if drop_resp.clicked() {
                                acts.push(DetailAct::DropVersion(vid.clone()));
                            }
                            let pub_resp = vh_btn_primary(ui, tr("发布为最新版本"));
                            hots.push(pub_resp.rect);
                            if pub_resp.clicked() {
                                let added =
                                    added_pages(version, ctx.head_normal.as_ref());
                                let base_semver = ctx
                                    .head_normal
                                    .as_ref()
                                    .map(|v| s(v, "semver"))
                                    .filter(|v| !v.is_empty())
                                    .unwrap_or_else(|| s(version, "semver"));
                                acts.push(DetailAct::OpenDraftPublish(DraftPublishState {
                                    unit_id: st.unit_id.clone(),
                                    kind: DraftPublishKind::Numbered {
                                        version_id: vid.clone(),
                                        added,
                                    },
                                    base_semver,
                                    bump: 1,
                                    note: String::new(),
                                    focus: true,
                                }));
                            }
                        } else if !is_recalled && !is_rejected {
                            if is_using {
                                let resp = vh_btn_primary(ui, tr("使用"));
                                hots.push(resp.rect);
                                if resp.clicked() {
                                    acts.push(DetailAct::UseSel {
                                        rendition_id: ctx.row.rendition_id.clone(),
                                        version_id: None,
                                        semver: String::new(),
                                    });
                                }
                            } else {
                                let resp = vh_btn(ui, tr("选用"));
                                hots.push(resp.rect);
                                if resp.clicked() {
                                    acts.push(DetailAct::UseSel {
                                        rendition_id: ctx.row.rendition_id.clone(),
                                        version_id: Some(vid.clone()),
                                        semver: s(version, "semver"),
                                    });
                                }
                            }
                        }
                    });
                });
                // ---- thumbs ----
                // The numbered card's strip carries the
                // whole-line marking context (its pages are
                // inert snapshots — no page form, see
                // hist_thumbs_ui).
                let mark_ctx = HistMarkCtx {
                    rendition_id: ctx.row.rendition_id.clone(),
                    form: ctx.row.form.clone(),
                    lang: ctx.row.lang.clone(),
                    rows: all_rows.to_vec(),
                };
                self.hist_thumbs_ui(
                    ui,
                    st,
                    version,
                    &vid,
                    inner_w,
                    false,
                    Some(vid.clone()),
                    &mut hots,
                    None,
                    acts,
                    None,
                    Some(&mark_ctx),
                );
                // ---- caption ----
                ui.add_space(8.0);
                vh_caption_line(
                    ui,
                    &format!(
                        "{} · {}",
                        fmt_time(i(version, "created_ms")),
                        s(version, "author")
                    ),
                    palette_color(TEXT_FAINT),
                );
                // Always reserve the second caption line (the draft
                // card's reference height), even when the version
                // carries no revision note.
                ui.add_space(2.0);
                vh_caption_line(ui, &s(version, "note"), palette_color(TEXT_FAINT));
                if is_rejected && !s(version, "pub_reason").is_empty() {
                    ui.add_space(2.0);
                    vh_caption_line(
                        ui,
                        &craft_i18n::fmt(
                            tr("未通过理由：{r}（{by} · {t}）"),
                            &[
                                ("r", &s(version, "pub_reason")),
                                ("by", &s(version, "pub_by")),
                                ("t", &fmt_time(i(version, "pub_at"))),
                            ],
                        ),
                        palette_color(ROSE),
                    );
                }
                // H2: absorb the stretch pad at the foot.
                if pad > 0.0 {
                    ui.add_space(pad);
                }
                });
            });
        if dashed {
            let dash_color = if selected {
                ACCENT
            } else if is_draft {
                palette_color(CHIP_ORANGE_FG)
            } else {
                palette_color(ROSE)
            };
            dashed_card_border(
                ui.painter(),
                frame_resp.response.rect,
                6.0,
                dash_color,
                1.5,
            );
        }
        st.hist_card_h
            .insert(vid, frame_resp.response.rect.height() - pad);
        (frame_resp.response.rect, hots)
    }

    /// The .vh-bigver chip: --panel3 fill, radius 6, 12px
    /// medium; the in-use version's chip is accent-filled.
    /// Its height (VH_TAG_H) is the card head's reference:
    /// the status badge and the language chips match it
    /// exactly (user ruling 2026-11-30), and the label is
    /// ink-centred by paint_tag_text — box centring left the
    /// digits visibly off-centre in the Monospace face.
    /// Also the #101 thumb wall's per-card version tag
    /// (unit_thumbs_ui): the same chip under the same
    /// in-use accent rule, so a version number reads the
    /// same on both surfaces of the page.
    pub(super) fn bigver_chip(&self, ui: &mut egui::Ui, text: &str, accent_fill: bool) {
        // The prototype's bigver uses a monospace numeric stack
        // with tabular figures （差 35): the client's closest
        // face is egui's Monospace family.
        let font = egui::FontId::new(12.0, egui::FontFamily::Monospace);
        let fg = if accent_fill {
            egui::Color32::WHITE
        } else {
            palette_color(TEXT_MAIN)
        };
        let galley = ui.painter().layout_no_wrap(text.to_string(), font, fg);
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(galley.size().x + 16.0, VH_TAG_H),
            egui::Sense::hover(),
        );
        ui.painter().rect_filled(
            rect,
            6.0,
            if accent_fill {
                ACCENT
            } else {
                palette_color(PRESSED_BG)
            },
        );
        paint_tag_text(ui.painter(), rect, galley, fg);
    }

    /// A history card's thumbnail strip (.vh-thumbs): the
    /// prototype's flex-wrap row — thumbs flex at a 120px
    /// floor and wrap (H1, visual pass 2026-11-26) — and a
    /// foot line under each (desc left, version right; the
    /// working card's foot is 草稿 alone). There is NO page
    /// pill over the thumb (H3): the prototype's {i} / {n}
    /// is slide-art text, and over a real rendered thumbnail
    /// the prototype form carries nothing — the black chip
    /// that stood here is removed; the fraction survives in
    /// the no-thumbnail art placeholder's eyebrow (T2). A
    /// single click selects the thumbnail and its card; a
    /// double-click opens #406 at that page. On the WORKING
    /// card the click also notes the page in the #31
    /// multi-selection (the wall model — Ctrl toggles,
    /// Shift ranges), selected pages wear a translucent
    /// accent wash, and the thumbs' rects are collected for
    /// the working-page drag; numbered cards' pages stay
    /// inert snapshots for clicks and drags — their only
    /// gesture is the right-click whole-line language
    /// marking menu (card_mark).
    #[allow(clippy::too_many_arguments)]
    fn hist_thumbs_ui(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        version: &Value,
        thumb_version_id: &str,
        inner_w: f32,
        working_card: bool,
        select_version_id: Option<String>,
        hots: &mut Vec<egui::Rect>,
        mut page_rects: Option<&mut Vec<(usize, egui::Rect)>>,
        acts: &mut Vec<DetailAct>,
        mark: Option<&HistMarkCtx>,
        card_mark: Option<&HistMarkCtx>,
    ) {
        let page_count = i(version, "page_count").max(0) as usize;
        if page_count == 0 {
            return;
        }
        ui.add_space(9.0);
        // H1, re-based (user ruling 2026-11-30): the strip
        // lives inside a version card, so the #6 rule is
        // folded into the card's inner width — the same
        // formula (280 minimum; the strip's own 6 gap kept)
        // decides how many fit per row, and every thumb in
        // the strip takes that one width (the #6 wall's
        // equal-columns output), replacing the >=120px fit
        // and the old flex-grow that stretched a wrapped
        // lone thumb across the row.
        let per_row = (((inner_w + 6.0) / (280.0 + 6.0)).floor() as usize)
            .max(1)
            .min(page_count);
        let thumb_w = (inner_w - 6.0 * (per_row as f32 - 1.0)) / per_row as f32;
        for row_start in (0..page_count).step_by(per_row) {
            if row_start > 0 {
                ui.add_space(6.0);
            }
            let row_end = (row_start + per_row).min(page_count);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for p in row_start..row_end {
                    // No per-thumb frame and no outline in
                    // ANY state (user rulings 2026-11-30, both
                    // rounds): a version card's thumbnails
                    // wear square corners and NO border of
                    // their own — resting, hovered or picked,
                    // the flat art painter fills the whole
                    // thumb slot (thumb_w directly; the old
                    // -3 compensated the dropped frame's
                    // 2 x 1.5 stroke in the layout) and draws
                    // no line around it. A click still picks
                    // the CONTAINING card (the selection
                    // fields below); the thumbnail itself
                    // carries no border marker in any state —
                    // on the working card a selected page
                    // wears a translucent accent WASH over
                    // the art (fill, never an outline).
                    let resp = self.thumb_response_art_flat(
                        ui,
                        thumb_version_id,
                        p,
                        thumb_w.max(60.0),
                        false,
                        &format!("{} / {}", p + 1, page_count),
                        &page_title(version, p),
                    );
                    if working_card {
                        if let Some(rects) = page_rects.as_mut() {
                            rects.push((p, resp.rect));
                        }
                        if unit_page_is_selected(st, p) {
                            ui.painter().rect_filled(
                                resp.rect,
                                0.0,
                                egui::Color32::from_rgba_unmultiplied(
                                    ACCENT.r(),
                                    ACCENT.g(),
                                    ACCENT.b(),
                                    64,
                                ),
                            );
                        }
                        if self.pending_cut_covers(thumb_version_id, &page_id_at(version, p)) {
                            // Deferred cut (phase 2): the
                            // same ghost wash the page wall
                            // wears — this face's state
                            // vocabulary is washes, never
                            // outlines.
                            let bg = palette_color(PANEL_BG);
                            ui.painter().rect_filled(
                                resp.rect,
                                0.0,
                                egui::Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), 150),
                            );
                        }
                    }
                    // Bind31 target strip (user ruling
                    // 2026-12-01): this card's pages are the
                    // pick face — state washes (fill, never
                    // an outline: the strip's own rule), the
                    // rect collection the drag resolve reads,
                    // click-pick collection into the frame
                    // scratch, and the drag press. Bound /
                    // occupied pages are inert invalid
                    // targets. On any other card — and on
                    // every card when no pick is live — the
                    // strip keeps its normal behaviour below.
                    let b31_state = st.bind31_strip.as_ref().and_then(|strip| {
                        if thumb_version_id == strip.target_version_id {
                            strip.states.get(p).copied()
                        } else {
                            None
                        }
                    });
                    let b31_here = st.bind31_strip.is_some();
                    if let Some((bound, occupied)) = b31_state {
                        st.bind31_target_rects.push((p, resp.rect));
                        let picked = st.bind31_strip.as_ref().is_some_and(|strip| {
                            strip
                                .page_ids
                                .get(p)
                                .is_some_and(|id| strip.selected.contains(id))
                        });
                        if picked {
                            ui.painter().rect_filled(
                                resp.rect,
                                0.0,
                                egui::Color32::from_rgba_unmultiplied(
                                    ACCENT.r(),
                                    ACCENT.g(),
                                    ACCENT.b(),
                                    64,
                                ),
                            );
                        } else if bound {
                            ui.painter().rect_filled(
                                resp.rect,
                                0.0,
                                egui::Color32::from_rgba_unmultiplied(
                                    ACCENT.r(),
                                    ACCENT.g(),
                                    ACCENT.b(),
                                    36,
                                ),
                            );
                        } else if occupied {
                            ui.painter().rect_filled(
                                resp.rect,
                                0.0,
                                egui::Color32::from_rgba_unmultiplied(110, 110, 110, 70),
                            );
                        }
                        if !bound && !occupied {
                            // While a bind drag is armed the
                            // release belongs to the drop, not
                            // to the click (the page wall's
                            // rule for its own drags).
                            let drag_armed = matches!(
                                &self.pick,
                                Some(PickState::Bind31 { press: Some(pr), .. })
                                    if pr.gate.armed
                            );
                            if resp.clicked() && !drag_armed {
                                st.bind31_clicks
                                    .push((p, ui.input(|i| i.modifiers)));
                            }
                            if ui.input(|i| i.pointer.primary_pressed()) {
                                if let Some(origin) =
                                    ui.input(|i| i.pointer.press_origin())
                                {
                                    if resp.rect.contains(origin) {
                                        if let Some(PickState::Bind31 {
                                            press, ..
                                        }) = &mut self.pick
                                        {
                                            if press.is_none() {
                                                let now = ui.input(|i| i.time);
                                                *press = Some(Bind31Press {
                                                    source:
                                                        Bind31DragSource::TargetSlot(p),
                                                    gate: LongPressGate::start(
                                                        now, origin,
                                                    ),
                                                    grab: origin - resp.rect.min,
                                                    size: resp.rect.size(),
                                                });
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if !working_card && !b31_here {
                        // History drag-add press (user
                        // supplement 2026-12-01): a press on
                        // a numbered thumbnail is the
                        // add-drag's candidate — the shared
                        // long-press gate arms it in
                        // hist_add_resolve. A short press is
                        // untouched: the click below still
                        // selects the card.
                        if st.hist_add_press.is_none()
                            && st.hist_add_drag.is_none()
                            && ui.input(|i| i.pointer.primary_pressed())
                        {
                            if let Some(origin) =
                                ui.input(|i| i.pointer.press_origin())
                            {
                                if resp.rect.contains(origin) {
                                    let now = ui.input(|i| i.time);
                                    st.hist_add_press = Some(HistAddPress {
                                        version_id: thumb_version_id.to_string(),
                                        slot: p,
                                        gate: LongPressGate::start(now, origin),
                                        grab: origin - resp.rect.min,
                                        size: resp.rect.size(),
                                    });
                                }
                            }
                        }
                    }
                    if resp.clicked() && !b31_here && st.hist_add_drag.is_none() {
                        st.selected_working_card = working_card;
                        st.selected_version = select_version_id.clone();
                        st.bind_pick = None;
                        if working_card && st.wp_drag.is_none() {
                            // The working card's pages carry
                            // the #31 multi-selection (the
                            // wall model); a plain/Ctrl click
                            // also moves selected_page, so
                            // the paste seam and the page ops
                            // address the clicked page. While
                            // a page drag is armed the release
                            // belongs to the drop, not the
                            // click (the page wall's rule).
                            let mods = ui.input(|i| i.modifiers);
                            unit_page_note_click(st, p, mods.ctrl, mods.shift);
                            if !mods.shift {
                                st.selected_page = Some(p);
                            }
                            // Seam/selection mutual
                            // exclusion (user ruling
                            // 2026-12-02): this click's
                            // selection retires both seam
                            // pins, unless a page
                            // multi-selection stands
                            // (exempt).
                            if st.page_sel.is_empty() {
                                st.pinned_seam = None;
                                st.seam_press = None;
                                st.vh_pinned_seam = None;
                                st.vh_seam_press = None;
                            }
                        } else {
                            st.selected_page = None;
                            // Cross-face single activation
                            // (user ruling 2026-12-02): the
                            // page face's single selection
                            // retires with this card's — a
                            // standing page multi-selection
                            // is exempt. Both seam pins
                            // retire with the click in the
                            // same gate (seam/selection
                            // mutual exclusion).
                            if st.page_sel.is_empty() {
                                st.page_anchor = None;
                                st.pinned_seam = None;
                                st.seam_press = None;
                                st.vh_pinned_seam = None;
                                st.vh_seam_press = None;
                            }
                        }
                        st.visual_sel = if working_card {
                            Some(UnitVisualSel::WorkingCard)
                        } else {
                            select_version_id.clone().map(UnitVisualSel::VersionCard)
                        };
                    }
                    if resp.double_clicked() && !b31_here {
                        let v = version.clone();
                        self.open_light(st, &v, p);
                    }
                    if let Some(card_mark) = card_mark.filter(|_| !b31_here) {
                        // Right-click language marking on a
                        // NUMBERED card (user ruling
                        // 2026-12-01): its pages are inert
                        // snapshots — there is no page
                        // selection to mark — so the menu
                        // rides the thumb (the card's main
                        // surface) in whole-line form: a
                        // secondary click first selects the
                        // card (the primary click's own
                        // writes), and the pick relabels the
                        // version's whole rendition line.
                        if resp.secondary_clicked() {
                            st.selected_working_card = false;
                            st.selected_version = select_version_id.clone();
                            st.bind_pick = None;
                            st.selected_page = None;
                            // Cross-face single activation
                            // (user ruling 2026-12-02): the
                            // page face's single selection
                            // retires with this card's — a
                            // standing page multi-selection
                            // is exempt. Both seam pins
                            // retire with the click in the
                            // same gate (seam/selection
                            // mutual exclusion).
                            if st.page_sel.is_empty() {
                                st.page_anchor = None;
                                st.pinned_seam = None;
                                st.seam_press = None;
                                st.vh_pinned_seam = None;
                                st.vh_seam_press = None;
                            }
                            st.visual_sel = select_version_id
                                .clone()
                                .map(UnitVisualSel::VersionCard);
                        }
                        resp.context_menu(|ui| {
                            self.hist_line_mark_menu(
                                ui,
                                card_mark,
                                thumb_version_id,
                                version,
                                acts,
                            );
                        });
                    }
                    if let Some(mark) = mark.filter(|_| !b31_here) {
                        // Right-click language marking (user
                        // ruling 2026-12-01), working card
                        // only: a secondary click on an
                        // unselected page single-selects it
                        // first (the click branch's selection
                        // fields, plain form); the menu marks
                        // the working version's effective page
                        // selection — full set relabels the
                        // line, a subset migrates.
                        if resp.secondary_clicked() && !unit_page_is_selected(st, p) {
                            st.selected_working_card = true;
                            st.selected_version = select_version_id.clone();
                            st.bind_pick = None;
                            unit_page_note_click(st, p, false, false);
                            st.selected_page = Some(p);
                            st.visual_sel = Some(UnitVisualSel::WorkingCard);
                            // Seam/selection mutual
                            // exclusion (user ruling
                            // 2026-12-02): the converge is
                            // a plain single select, so
                            // both seam pins retire with
                            // it.
                            st.pinned_seam = None;
                            st.seam_press = None;
                            st.vh_pinned_seam = None;
                            st.vh_seam_press = None;
                        }
                        let mark_options = self.mark_lang_options();
                        let mark_targets = unit_page_targets(st, page_count);
                        resp.context_menu(|ui| {
                            ui.menu_button(tr("标记语言"), |ui| {
                                ui.set_min_width(140.0);
                                for (code, label) in &mark_options {
                                    let current = mark.lang == *code;
                                    let text = if current {
                                        format!("✓ {label}")
                                    } else {
                                        label.clone()
                                    };
                                    if ui
                                        .add_enabled(!current, egui::Button::new(text))
                                        .clicked()
                                    {
                                        let page_ids: Vec<String> = mark_targets
                                            .iter()
                                            .filter_map(|&t| {
                                                version
                                                    .get("pages")
                                                    .and_then(|ps| ps.get(t))
                                                    .map(|pg| s(pg, "id"))
                                            })
                                            .filter(|x| !x.is_empty())
                                            .collect();
                                        let all_page_ids: Vec<String> = version
                                            .get("pages")
                                            .and_then(|ps| ps.as_array())
                                            .map(|ps| {
                                                ps.iter()
                                                    .map(|pg| s(pg, "id"))
                                                    .filter(|x| !x.is_empty())
                                                    .collect()
                                            })
                                            .unwrap_or_default();
                                        if !page_ids.is_empty() {
                                            let collides = mark.rows.iter().any(|r| {
                                                r.rendition_id != mark.rendition_id
                                                    && r.form == mark.form
                                                    && r.lang == *code
                                            });
                                            acts.push(DetailAct::MarkLangPages {
                                                version_id: thumb_version_id
                                                    .to_string(),
                                                rendition_id: mark
                                                    .rendition_id
                                                    .clone(),
                                                page_ids,
                                                all_page_ids,
                                                cur_lang: mark.lang.clone(),
                                                lang: code.clone(),
                                                collides,
                                            });
                                        }
                                        ui.close();
                                    }
                                }
                            });
                        });
                    }
                    hots.push(resp.rect);
                }
            });
        }
    }

    /// The Bind31 target strip for this frame, when the
    /// pick is live on this unit: the module language's
    /// line, its latest published version (payload order's
    /// first normal — the head the face itself derives),
    /// and every page's state against the pick's binding
    /// snapshot. The target follows the LANGUAGE, not the
    /// shown line: entering the pick switched the frame's
    /// line to it, but the strip does not depend on that.
    fn bind31_strip_for(&self, st: &UnitState, rows: &[RendRow]) -> Option<Bind31Strip> {
        let Some(PickState::Bind31 {
            light,
            lang,
            anchor,
            selected,
            bindings,
            ..
        }) = &self.pick
        else {
            return None;
        };
        if light.unit_id != st.unit_id {
            return None;
        }
        let row = rows
            .iter()
            .find(|r| lang_code_of(&r.lang) == lang_code_of(lang))?;
        let version = row.versions.iter().find(|v| s(v, "status") == "normal")?;
        let version_id = s(version, "id");
        let page_rows = version
            .get("pages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut page_ids = Vec::new();
        let mut states = Vec::new();
        for (slot, page) in page_rows.iter().enumerate() {
            let page_id = s(page, "id");
            page_ids.push(if page_id.is_empty() {
                format!("{version_id}#{slot}")
            } else {
                page_id
            });
            let request = PageBindingRequest {
                unit_id: light.unit_id.clone(),
                from_version_id: s(&light.version, "id"),
                from_slot: light.slot as i64,
                to_version_id: version_id.clone(),
                to_slot: slot as i64,
            };
            states.push((
                exact_binding(bindings, &request).is_some(),
                occupied_binding(bindings, &request).is_some(),
            ));
        }
        let effective: Vec<String> = if selected.is_empty() {
            anchor.iter().cloned().collect()
        } else {
            selected.clone()
        };
        Some(Bind31Strip {
            target_version_id: version_id,
            page_ids,
            states,
            selected: effective,
        })
    }

    /// History drag-add resolution (user supplement
    /// 2026-12-01): a press on a NUMBERED card's thumbnail
    /// arms through the shared long-press gate; the seam
    /// paints over the WORKING card's strip — the only drop
    /// target: published cards are immutable history, and
    /// without a working draft there is nowhere for the
    /// page to land; a release over the strip inserts
    /// through the governed DetailAct::InsertDraggedPages
    /// at the seam, a release anywhere else cancels.
    /// Escape cancels.
    #[allow(clippy::too_many_arguments)]
    fn hist_add_resolve(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        ctx: &HistCtx,
        wp_rects: &[(usize, egui::Rect)],
        acts: &mut Vec<DetailAct>,
    ) {
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let primary_down = ui.input(|i| i.pointer.primary_down());
        let primary_released = ui.input(|i| i.pointer.primary_released());
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            st.hist_add_press = None;
            st.hist_add_drag = None;
        }
        let Some(pos) = pointer else {
            if !primary_down {
                st.hist_add_press = None;
                st.hist_add_drag = None;
            }
            return;
        };
        if primary_down && st.hist_add_drag.is_none() {
            let mut cancel = false;
            let mut arm = None;
            if let Some(press) = &mut st.hist_add_press {
                match press.gate.update(ui.ctx()) {
                    LongPressStep::Keep => {}
                    LongPressStep::Cancel => cancel = true,
                    LongPressStep::Arm => {
                        arm = Some((press.version_id.clone(), press.slot))
                    }
                }
            }
            if cancel {
                st.hist_add_press = None;
            }
            if let Some(drag) = arm {
                st.hist_add_drag = Some(drag);
            }
        }
        if let Some((src_vid, from)) = st.hist_add_drag.clone() {
            let painter = ui.painter();
            if !wp_rects.is_empty() {
                let target = deck_drag_target(wp_rects, pos);
                if let Some((_, r)) = wp_rects.get(target) {
                    let x = r.left() - 3.0;
                    painter.line_segment(
                        [egui::pos2(x, r.top()), egui::pos2(x, r.bottom())],
                        egui::Stroke::new(2.5, ACCENT),
                    );
                } else if let Some((_, r)) = wp_rects.last() {
                    let x = r.right() + 3.0;
                    painter.line_segment(
                        [egui::pos2(x, r.top()), egui::pos2(x, r.bottom())],
                        egui::Stroke::new(2.5, ACCENT),
                    );
                }
            }
            let (grab, size) = st
                .hist_add_press
                .as_ref()
                .map(|p| (p.grab, p.size))
                .unwrap_or((egui::vec2(30.0, 10.0), egui::vec2(120.0, 67.5)));
            let ghost = egui::Rect::from_min_size(pos - grab, size);
            if let Some(tex) = self.thumb(&src_vid, from) {
                painter.image(
                    tex.id(),
                    ghost,
                    egui::Rect::from_min_max(
                        egui::pos2(0.0, 0.0),
                        egui::pos2(1.0, 1.0),
                    ),
                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 205),
                );
            } else {
                painter.rect_filled(ghost, 0.0, palette_color(HOVER_BG));
            }
            painter.rect_stroke(
                ghost,
                0.0,
                egui::Stroke::new(1.5, ACCENT),
                egui::StrokeKind::Middle,
            );
        }
        if primary_released {
            if let Some((src_vid, from)) = st.hist_add_drag.take() {
                let over_strip =
                    wp_rects.iter().any(|(_, r)| r.expand(6.0).contains(pos));
                if over_strip {
                    if let Some(working) = &ctx.row.working {
                        let at = deck_drag_target(wp_rects, pos);
                        acts.push(DetailAct::InsertDraggedPages {
                            target_version_id: s(working, "id"),
                            at,
                            source_version_id: src_vid,
                            source_slot: from,
                        });
                    }
                }
            }
            st.hist_add_press = None;
        }
    }

    /// Working-card page drag resolution (the page wall's
    /// drag, transplanted onto the version wall): a press on
    /// a working thumbnail arms through the shared
    /// long-press gate, the insertion seam paints at the
    /// target thumb, the dragged page floats with the
    /// pointer, and the drop lands through the governed
    /// DetailAct::ReorderPages on the WORKING version — the
    /// draft reorders in place, published history is never
    /// touched. Escape cancels. Numbered cards never enter:
    /// their pages are snapshots, and only the working
    /// card's rects are collected.
    #[allow(clippy::too_many_arguments)]
    fn wp_drag_resolve(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        ctx: &HistCtx,
        wp_rects: &[(usize, egui::Rect)],
        acts: &mut Vec<DetailAct>,
    ) {
        let Some(working) = ctx.row.working.clone() else {
            st.wp_press = None;
            st.wp_drag = None;
            return;
        };
        let working_id = s(&working, "id");
        let page_count = i(&working, "page_count").max(0) as usize;
        let pages = working
            .get("pages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let draggable = page_count >= 2
            && wp_rects.len() == page_count
            && pages.len() == page_count
            && pages.iter().all(|p| !s(p, "id").is_empty());
        if !draggable {
            st.wp_press = None;
            st.wp_drag = None;
            return;
        }
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let primary_down = ui.input(|i| i.pointer.primary_down());
        let primary_released = ui.input(|i| i.pointer.primary_released());
        let now = ui.input(|i| i.time);
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            st.wp_press = None;
            st.wp_drag = None;
        }
        if let Some(pos) = pointer {
            if primary_down && st.wp_drag.is_none() {
                if st.wp_press.is_none() && ui.input(|i| i.pointer.primary_pressed()) {
                    if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
                        if let Some((idx, _)) =
                            wp_rects.iter().find(|(_, r)| r.contains(origin))
                        {
                            st.wp_press = Some(PagePress {
                                slot: *idx,
                                gate: LongPressGate::start(now, origin),
                            });
                        }
                    }
                }
                let mut cancel = false;
                let mut arm = None;
                if let Some(press) = &mut st.wp_press {
                    match press.gate.update(ui.ctx()) {
                        LongPressStep::Keep => {}
                        LongPressStep::Cancel => cancel = true,
                        LongPressStep::Arm => arm = Some(press.slot),
                    }
                }
                if cancel {
                    st.wp_press = None;
                }
                if let Some(slot) = arm {
                    st.wp_drag = Some(slot);
                }
            }
            if let Some(from) = st.wp_drag {
                let target = deck_drag_target(wp_rects, pos);
                let painter = ui.painter();
                // Insertion seam at the target thumb's left
                // edge (or the last thumb's right), the page
                // wall's geometry at this strip's 6px gap.
                if let Some((_, r)) = wp_rects.get(target) {
                    let x = r.left() - 3.0;
                    painter.line_segment(
                        [egui::pos2(x, r.top()), egui::pos2(x, r.bottom())],
                        egui::Stroke::new(2.5, ACCENT),
                    );
                } else if let Some((_, r)) = wp_rects.last() {
                    let x = r.right() + 3.0;
                    painter.line_segment(
                        [egui::pos2(x, r.top()), egui::pos2(x, r.bottom())],
                        egui::Stroke::new(2.5, ACCENT),
                    );
                }
                // The dragged page floats with the pointer.
                let tw = wp_rects
                    .iter()
                    .find(|(slot, _)| *slot == from)
                    .map(|(_, r)| r.width())
                    .unwrap_or(120.0);
                let ghost = egui::Rect::from_min_size(
                    pos - egui::vec2(tw / 2.0, 10.0),
                    egui::vec2(tw, tw * 9.0 / 16.0),
                );
                if let Some(tex) = self.thumb(&working_id, from) {
                    painter.image(
                        tex.id(),
                        ghost,
                        egui::Rect::from_min_max(
                            egui::pos2(0.0, 0.0),
                            egui::pos2(1.0, 1.0),
                        ),
                        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 205),
                    );
                } else {
                    painter.rect_filled(ghost, 0.0, palette_color(HOVER_BG));
                }
                painter.rect_stroke(
                    ghost,
                    0.0,
                    egui::Stroke::new(1.5, ACCENT),
                    egui::StrokeKind::Middle,
                );
            }
            if primary_released {
                if let Some(from) = st.wp_drag.take() {
                    let target = deck_drag_target(wp_rects, pos);
                    // Move semantics mirror the page wall:
                    // the seam indexes the pre-move sequence.
                    let mut order: Vec<usize> = (0..page_count).collect();
                    if from < order.len() {
                        let moved = order.remove(from);
                        let mut at = target;
                        if at > from {
                            at -= 1;
                        }
                        at = at.min(order.len());
                        order.insert(at, moved);
                        if order.iter().enumerate().any(|(n, o)| n != *o) {
                            let page_ids: Vec<String> = order
                                .iter()
                                .map(|&old| {
                                    pages.get(old).map(|p| s(p, "id")).unwrap_or_default()
                                })
                                .collect();
                            let old_page_ids: Vec<String> =
                                pages.iter().map(|p| s(p, "id")).collect();
                            st.selected_page = Some(at);
                            // The drop renumbers the slots
                            // behind it: the multi-selection
                            // clears with the commit.
                            st.page_anchor = None;
                            st.page_sel.clear();
                            // Seam/selection mutual
                            // exclusion (user ruling
                            // 2026-12-02): the commit's
                            // fresh single selection
                            // retires both seam pins.
                            st.pinned_seam = None;
                            st.seam_press = None;
                            st.vh_pinned_seam = None;
                            st.vh_seam_press = None;
                            acts.push(DetailAct::ReorderPages {
                                version_id: working_id.clone(),
                                page_ids,
                                old_page_ids,
                            });
                        }
                    }
                }
                st.wp_press = None;
            }
        } else if !primary_down {
            st.wp_press = None;
            st.wp_drag = None;
        }
    }

    /// Click-to-pin seam on the VERSION wall (user ruling
    /// 2026-12-02): the page wall's seam state machine
    /// (content_detail.rs) carried onto the numbered cards —
    /// a clean click in a card gap pins the seat, and a paste
    /// landing while the pin stands births a NEW version at
    /// that seat (paste_into_unit_version_seam). The seats
    /// index the DISPLAYED numbered line (display_versions
    /// order): seat i sits before display card i, and the
    /// trailing seat sits behind the oldest card. The working
    /// card takes no seat (it is not part of the numbered
    /// line) but counts as card ground for the blank rule.
    /// The bands are the grid's own 12px gaps, built from
    /// THIS frame's card rects (the cards are not widgets —
    /// the hist_card_rects precedent, without the one-frame
    /// lag: this resolver runs after the cards draw).
    /// Release rules mirror the page wall and the index
    /// detail seam: Esc releases the seam only (the
    /// app-level back key stands down for it —
    /// esc_interaction_active), a clean blank click inside
    /// the card row's extent releases it, an arming card
    /// drag retires it (the drag's own seam takes over the
    /// gesture), and a paste consumes it. A card click that
    /// produces a selection also releases it — seam and
    /// selection are mutually exclusive on both faces (user
    /// ruling 2026-12-02, the #30 discipline; the earlier
    /// coexistence note here is superseded). Pinning here
    /// releases the page wall's pin (one paste pin per
    /// detail page, last pin wins).
    fn hist_seam_resolve(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        ctx: &HistCtx,
        versions: &[Value],
        card_rects: &[(String, egui::Rect)],
    ) {
        // The numbered cards in display order, this frame's
        // rects (card_rects also carries the working card).
        let numbered: Vec<egui::Rect> = versions
            .iter()
            .filter_map(|v| {
                card_rects
                    .iter()
                    .find(|(k, _)| k == &s(v, "id"))
                    .map(|(_, r)| *r)
            })
            .collect();
        // Pin validity: the line it names must be the one on
        // screen, the seat must still exist, and the line
        // must be non-empty.
        if let Some((rid, seat)) = &st.vh_pinned_seam {
            if *rid != ctx.row.rendition_id
                || *seat > versions.len()
                || versions.is_empty()
            {
                st.vh_pinned_seam = None;
                st.vh_seam_press = None;
            }
        }
        if ui.ctx().memory(|m| m.focused().is_none())
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            st.vh_pinned_seam = None;
            st.vh_seam_press = None;
            st.vh_blank_press = None;
        }
        if st.vh_drag.is_some() {
            st.vh_pinned_seam = None;
            st.vh_seam_press = None;
            st.vh_blank_press = None;
        }
        if numbered.is_empty() {
            return;
        }
        let mut bands: Vec<(egui::Rect, usize)> = Vec::new();
        for (seat, r) in numbered.iter().enumerate() {
            bands.push((
                egui::Rect::from_min_max(
                    egui::pos2(r.left() - 12.0, r.top()),
                    egui::pos2(r.left(), r.bottom()),
                ),
                seat,
            ));
        }
        if let Some(r) = numbered.last() {
            bands.push((
                egui::Rect::from_min_max(
                    egui::pos2(r.right(), r.top()),
                    egui::pos2(r.right() + 12.0, r.bottom()),
                ),
                versions.len(),
            ));
        }
        let seam_at = |p: egui::Pos2| {
            bands
                .iter()
                .find(|(r, _)| r.contains(p))
                .map(|(_, seat)| *seat)
        };
        let on_card = |p: egui::Pos2| card_rects.iter().any(|(_, r)| r.contains(p));
        // Blank ground: inside the card rows' extent (every
        // card rect padded by the grid's own spacing) but on
        // no card and in no seam band.
        let blank_at = |p: egui::Pos2| {
            !on_card(p)
                && seam_at(p).is_none()
                && card_rects
                    .iter()
                    .any(|(_, r)| r.expand(12.0).contains(p))
        };
        let paint_seat = |ui: &egui::Ui, seat: usize, stroke: egui::Stroke| {
            let painter = ui.painter();
            if let Some(r) = numbered.get(seat) {
                let x = r.left() - 6.0;
                painter.line_segment(
                    [egui::pos2(x, r.top()), egui::pos2(x, r.bottom())],
                    stroke,
                );
            } else if let Some(r) = numbered.last() {
                let x = r.right() + 6.0;
                painter.line_segment(
                    [egui::pos2(x, r.top()), egui::pos2(x, r.bottom())],
                    stroke,
                );
            }
        };
        let pointer = ui.input(|i| i.pointer.interact_pos());
        if ui.input(|i| i.pointer.primary_pressed()) {
            st.vh_seam_press =
                pointer.and_then(|p| seam_at(p).map(|seat| (p, seat)));
            st.vh_blank_press = pointer.filter(|p| blank_at(*p));
        }
        if ui.input(|i| i.pointer.primary_released()) {
            if let Some((origin, seat)) = st.vh_seam_press.take() {
                let still = pointer.is_some_and(|p| {
                    p.distance(origin) <= BLANK_CLICK_TRAVEL
                        && seam_at(p) == Some(seat)
                });
                if still {
                    st.vh_pinned_seam =
                        Some((ctx.row.rendition_id.clone(), seat));
                    // One paste pin per detail page: this
                    // pin releases the page wall's.
                    st.pinned_seam = None;
                    st.seam_press = None;
                    // Cross-face single activation (user
                    // ruling 2026-12-02): the pin is a
                    // version-face activation — it also
                    // retires the page face's single
                    // selection AND the version face's
                    // own selection (seam/selection
                    // mutual exclusion: a pin clears
                    // every selection), unless a page
                    // multi-selection stands (exempt).
                    if st.page_sel.is_empty() {
                        st.selected_page = None;
                        st.page_anchor = None;
                        st.selected_version = None;
                        st.selected_working_card = false;
                    }
                }
            }
            if let Some(origin) = st.vh_blank_press.take() {
                let still = pointer.is_some_and(|p| {
                    p.distance(origin) <= BLANK_CLICK_TRAVEL && blank_at(p)
                });
                if still {
                    st.vh_pinned_seam = None;
                }
            }
        }
        if let Some(p) = pointer {
            if let Some(seat) = seam_at(p) {
                let pinned_here = matches!(
                    &st.vh_pinned_seam,
                    Some((rid, s)) if *rid == ctx.row.rendition_id && *s == seat
                );
                if !pinned_here {
                    paint_seat(
                        ui,
                        seat,
                        egui::Stroke::new(2.0, palette_color(TEXT_WEAK)),
                    );
                }
            }
        }
        if let Some((_, seat)) = &st.vh_pinned_seam {
            let seat = *seat;
            paint_seat(ui, seat, egui::Stroke::new(2.5, ACCENT));
        }
    }

    /// History card pointer resolution: background clicks
    /// select, background double-clicks open #406 at page 0,
    /// and drags reorder the line (numbered cards) or number
    /// the working draft in (working card dropped on a version
    /// card). Presses that start on a card's interactive
    /// children (its hot rects) never arm anything here. A
    /// drag arms through the shared long-press gate
    /// (2026-11-30 convergence ruling); a press released
    /// before the gate arms, still on its own card and clear
    /// of the hot rects, is the click that selects.
    #[allow(clippy::too_many_arguments)]
    fn hist_drag_resolve(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        ctx: &HistCtx,
        versions: &[Value],
        card_rects: &[(String, egui::Rect)],
        hot_rects: &[egui::Rect],
        acts: &mut Vec<DetailAct>,
    ) {
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let primary_down = ui.input(|i| i.pointer.primary_down());
        let primary_pressed = ui.input(|i| i.pointer.primary_pressed());
        let primary_released = ui.input(|i| i.pointer.primary_released());
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            st.vh_press = None;
            st.vh_drag = None;
        }
        let Some(pos) = pointer else {
            if !primary_down {
                st.vh_press = None;
                st.vh_drag = None;
            }
            return;
        };
        let in_hot = |p: egui::Pos2| hot_rects.iter().any(|r| r.contains(p));
        if primary_pressed && st.vh_drag.is_none() && !in_hot(pos) {
            if let Some((key, _)) = card_rects.iter().find(|(_, r)| r.contains(pos)) {
                let now = ui.input(|i| i.time);
                st.vh_press = Some(VhPress {
                    key: key.clone(),
                    gate: LongPressGate::start(now, pos),
                });
            }
        }
        if primary_down && st.vh_drag.is_none() {
            let mut cancel = false;
            let mut arm = None;
            if let Some(press) = &mut st.vh_press {
                match press.gate.update(ui.ctx()) {
                    LongPressStep::Keep => {}
                    LongPressStep::Cancel => cancel = true,
                    LongPressStep::Arm => arm = Some(press.key.clone()),
                }
            }
            if cancel {
                st.vh_press = None;
            }
            if let Some(key) = arm {
                st.vh_drag = Some(key);
            }
        }
        // Drag visuals: a seam at the target card's edge for a
        // line reorder; a highlight over the target card for a
        // 定号插入 (the prototype's .dragover form).
        if let Some(drag_key) = st.vh_drag.clone() {
            let target = card_rects
                .iter()
                .find(|(k, r)| *k != drag_key && r.contains(pos));
            if let Some((tkey, trect)) = target {
                if drag_key == "working" {
                    ui.painter()
                        .rect_filled(*trect, 6.0, palette_color(CHIP_ORANGE_BG));
                    dashed_card_border(
                        ui.painter(),
                        *trect,
                        6.0,
                        palette_color(CHIP_ORANGE_FG),
                        1.0,
                    );
                    let _ = tkey;
                } else {
                    let before = pos.x < trect.center().x;
                    let x = if before { trect.left() - 6.0 } else { trect.right() + 6.0 };
                    ui.painter().line_segment(
                        [egui::pos2(x, trect.top()), egui::pos2(x, trect.bottom())],
                        egui::Stroke::new(2.5, ACCENT),
                    );
                }
            }
            // The dragged card's ghost follows the pointer: the
            // WHOLE card lifts, not a version chip (user ruling
            // 2026-11-30). The ghost is the source card's own
            // size, anchored at the grab point inside the card
            // (the press start), so it does not jump when the
            // drag arms; its body is painted in the #101 page
            // ghost's idiom — content at alpha 205 under a
            // 1.5px accent stroke — in the card's own makeup:
            // panel fill, the head's tag row (bigver chip +
            // status badge) and the thumbnail strip at
            // hist_thumbs_ui's geometry. The head's interactive
            // furniture (language chips, action buttons) is not
            // painted: a ghost carries the card's identity, not
            // its controls.
            if let Some((_, drect)) = card_rects.iter().find(|(k, _)| *k == drag_key) {
                let grab = st
                    .vh_press
                    .as_ref()
                    .filter(|p| p.key == drag_key)
                    .map(|p| p.gate.origin - drect.min)
                    .unwrap_or_else(|| egui::vec2(30.0, 14.0));
                let ghost = egui::Rect::from_min_size(pos - grab, drect.size());
                let painter = ui.painter();
                let alpha = |c: egui::Color32| {
                    egui::Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 205)
                };
                painter.rect_filled(ghost, 6.0, alpha(palette_color(PANEL_BG)));
                // The dragged card's version row (the working
                // card reads its pages from the working row).
                let version = if drag_key == "working" {
                    ctx.row.working.clone()
                } else {
                    versions.iter().find(|v| s(v, "id") == drag_key).cloned()
                };
                let inner = painter.with_clip_rect(ghost.shrink(1.0));
                let inner_w = (ghost.width() - 22.0).max(160.0);
                let origin = ghost.min + egui::vec2(11.0, 11.0);
                // Head tag row: the bigver chip and the status
                // badge, in the head's own forms (VH_TAG_H tall,
                // ink-centred text).
                let (chip_text, chip_fill, chip_fg, badge) = if drag_key == "working" {
                    (
                        tr("未定号").to_string(),
                        palette_color(PRESSED_BG),
                        palette_color(TEXT_MAIN),
                        Some((tr("草稿"), palette_color(CHIP_ORANGE_FG), CHIP_ORANGE_BG)),
                    )
                } else {
                    let status = version.as_ref().map(|v| s(v, "status")).unwrap_or_default();
                    // Same in-use accent rule as the card
                    // itself (user ruling 2026-12-01): the
                    // ghost's bigver chip fills only when the
                    // dragged version is the one in use.
                    let is_using = ctx.using_id.as_deref() == Some(drag_key.as_str());
                    let badge = match status.as_str() {
                        "draft" => Some((tr("草稿"), palette_color(CHIP_ORANGE_FG), CHIP_ORANGE_BG)),
                        "rejected" => Some((tr("未通过"), palette_color(ROSE), ROSE_SOFT_BG)),
                        "recalled" => Some((tr("已撤回"), palette_color(ROSE), ROSE_SOFT_BG)),
                        _ => None,
                    };
                    (
                        format!(
                            "v{}",
                            version.as_ref().map(|v| s(v, "semver")).unwrap_or_default()
                        ),
                        if is_using {
                            ACCENT
                        } else {
                            palette_color(PRESSED_BG)
                        },
                        if is_using {
                            egui::Color32::WHITE
                        } else {
                            palette_color(TEXT_MAIN)
                        },
                        badge,
                    )
                };
                let chip_font = egui::FontId::new(12.0, egui::FontFamily::Monospace);
                let chip_galley = inner.layout_no_wrap(chip_text, chip_font, chip_fg);
                let chip_rect = egui::Rect::from_min_size(
                    origin,
                    egui::vec2(chip_galley.size().x + 16.0, VH_TAG_H),
                );
                inner.rect_filled(chip_rect, 6.0, alpha(chip_fill));
                paint_tag_text(&inner, chip_rect, chip_galley, chip_fg);
                if let Some((text, fg, bg)) = badge {
                    let font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
                    let galley = inner.layout_no_wrap(text.to_string(), font, fg);
                    let badge_rect = egui::Rect::from_min_size(
                        egui::pos2(chip_rect.right() + 6.0, origin.y),
                        egui::vec2(galley.size().x + 16.0, VH_TAG_H),
                    );
                    inner.rect_filled(badge_rect, 6.0, alpha(palette_color(bg)));
                    paint_tag_text(&inner, badge_rect, galley, fg);
                }
                // Thumbnail strip at the card's own geometry:
                // the strip's column math, textures at the page
                // ghost's alpha 205, clipped at the card's foot.
                if let Some(v) = version.as_ref() {
                    let page_count = i(v, "page_count").max(0) as usize;
                    if page_count > 0 {
                        let thumb_vid = s(v, "id");
                        let per_row = (((inner_w + 6.0) / (280.0 + 6.0)).floor() as usize)
                            .max(1)
                            .min(page_count);
                        let thumb_w = (inner_w - 6.0 * (per_row as f32 - 1.0)) / per_row as f32;
                        let mut y = origin.y + VH_TAG_H + 9.0;
                        for row_start in (0..page_count).step_by(per_row) {
                            let row_end = (row_start + per_row).min(page_count);
                            let img_w = (thumb_w - 3.0).max(60.0);
                            let img_h = img_w * 9.0 / 16.0;
                            for (n, p) in (row_start..row_end).enumerate() {
                                let trect = egui::Rect::from_min_size(
                                    egui::pos2(
                                        origin.x + n as f32 * (thumb_w + 6.0) + 1.5,
                                        y + 1.5,
                                    ),
                                    egui::vec2(img_w, img_h),
                                );
                                if let Some(tex) = self.thumb(&thumb_vid, p) {
                                    inner.image(
                                        tex.id(),
                                        trect,
                                        egui::Rect::from_min_max(
                                            egui::pos2(0.0, 0.0),
                                            egui::pos2(1.0, 1.0),
                                        ),
                                        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 205),
                                    );
                                } else {
                                    inner.rect_filled(trect, 0.0, alpha(palette_color(HOVER_BG)));
                                }
                            }
                            y += img_h + 3.0 + 6.0;
                        }
                    }
                }
                // The frame goes over the body's edge: a solid
                // accent stroke, or the dashed form for a
                // numbered draft / rejected card in the card
                // border's own status colour — amber for a
                // draft, rose for a rejected card (user ruling
                // 2026-11-30: the ghost's dashes take the
                // card's own colour, not the accent).
                let dash_color = if drag_key == "working" {
                    None
                } else {
                    version.as_ref().and_then(|v| match s(v, "status").as_str() {
                        "draft" => Some(palette_color(CHIP_ORANGE_FG)),
                        "rejected" => Some(palette_color(ROSE)),
                        _ => None,
                    })
                };
                if let Some(color) = dash_color {
                    dashed_card_border(&painter, ghost, 6.0, color, 1.5);
                } else {
                    painter.rect_stroke(
                        ghost,
                        6.0,
                        egui::Stroke::new(1.5, ACCENT),
                        egui::StrokeKind::Middle,
                    );
                }
            }
        }
        if primary_released {
            if let Some(drag_key) = st.vh_drag.take() {
                let target = card_rects
                    .iter()
                    .find(|(k, r)| *k != drag_key && r.contains(pos))
                    .cloned();
                if let Some((tkey, trect)) = target {
                    if drag_key == "working" {
                        if tkey != "working" {
                            let base = versions
                                .iter()
                                .find(|v| s(v, "id") == tkey);
                            if let Some(base) = base {
                                acts.push(DetailAct::InsertWorkingAt {
                                    working_id: ctx
                                        .row
                                        .working
                                        .as_ref()
                                        .map(|w| s(w, "id")),
                                    rendition_id: ctx.row.rendition_id.clone(),
                                    base_version_id: tkey.clone(),
                                    base_semver: s(base, "semver"),
                                });
                            }
                        }
                    } else {
                        // Line reorder over the display order
                        // (numbered cards only).
                        let mut order: Vec<String> =
                            versions.iter().map(|v| s(v, "id")).collect();
                        if let (Some(from), Some(tpos)) = (
                            order.iter().position(|id| *id == drag_key),
                            order.iter().position(|id| *id == tkey),
                        ) {
                            let moved = order.remove(from);
                            let after = pos.x >= trect.center().x;
                            let mut at = tpos;
                            if from < tpos {
                                at = tpos - 1 + if after { 1 } else { 0 };
                            } else if after {
                                at = tpos + 1;
                            }
                            at = at.min(order.len());
                            order.insert(at, moved);
                            let changed = order
                                .iter()
                                .enumerate()
                                .any(|(n, id)| versions.get(n).is_none_or(|v| s(v, "id") != *id));
                            if changed {
                                acts.push(DetailAct::ReorderLine {
                                    rendition_id: ctx.row.rendition_id.clone(),
                                    version_ids: order,
                                });
                            }
                        }
                    }
                }
                st.vh_press = None;
                return;
            }
            if let Some(press) = st.vh_press.take() {
                let key = press.key;
                if press.gate.origin.distance(pos) <= FOLDER_PRESS_MOVE_TOLERANCE {
                    if let Some((_, rect)) =
                        card_rects.iter().find(|(k, _)| *k == key)
                    {
                        if rect.contains(pos) && !in_hot(pos) {
                            // Select: the version this card stands for
                            // (working card keeps its own selection flag
                            // so mirror-state never double-highlights latest).
                            if key == "working" {
                                st.selected_working_card = true;
                                st.selected_version =
                                    ctx.row.working.as_ref().map(|w| s(w, "id"));
                            } else {
                                st.selected_working_card = false;
                                st.selected_version = Some(key.clone());
                            }
                            st.selected_page = None;
                            // Cross-face single activation
                            // (user ruling 2026-12-02): the
                            // page face's single selection
                            // retires with this card's — a
                            // standing page multi-selection
                            // (page_sel non-empty) is exempt,
                            // per the ruling's premise.
                            // Both seam pins retire with
                            // the click in the same gate
                            // (seam/selection mutual
                            // exclusion).
                            if st.page_sel.is_empty() {
                                st.page_anchor = None;
                                st.pinned_seam = None;
                                st.seam_press = None;
                                st.vh_pinned_seam = None;
                                st.vh_seam_press = None;
                            }
                            st.bind_pick = None;
                            st.visual_sel = Some(if key == "working" {
                                UnitVisualSel::WorkingCard
                            } else {
                                UnitVisualSel::VersionCard(key.clone())
                            });
                            // Double-click opens #406 at page 0
                            // with the card's own version.
                            let now = ui.input(|i| i.time);
                            let dbl = st
                                .vh_last_click
                                .as_ref()
                                .is_some_and(|(k, t)| *k == key && now - *t < 0.4);
                            if dbl {
                                let version = if key == "working" {
                                    ctx.row
                                        .working
                                        .clone()
                                        .or_else(|| ctx.row.latest.clone())
                                } else {
                                    versions
                                        .iter()
                                        .find(|v| s(v, "id") == key)
                                        .cloned()
                                };
                                if let Some(v) = version {
                                    self.open_light(st, &v, 0);
                                }
                                st.vh_last_click = None;
                            } else {
                                st.vh_last_click = Some((key.clone(), now));
                            }
                        }
                    }
                }
            }
        }
        if !primary_down && st.vh_drag.is_none() {
            // A press that never armed and never released inside
            // (scroll, window loss) dies quietly.
            if pointer.is_none() {
                st.vh_press = None;
            }
        }
    }
}

/// The #101 card head's tag height (user ruling 2026-11-30):
/// the .vh-bigver chip's 24px is the reference — the status
/// badge and the language chips are exactly this tall, so
/// the head's three tags read as one family (same height,
/// same radius 6, same 12px text, same 8px side padding,
/// same ink-centred paint). Widened to every card on the
/// page (user ruling 2026-12-01): the thumb wall's language
/// chip and the kid cards' chip in content_detail.rs take
/// this height too, through chip_h.
pub(super) const VH_TAG_H: f32 = 24.0;

/// Paint a laid-out tag label centred in `rect` by its INK
/// bounds (the galley's mesh bounds), not by the galley box.
/// The box carries the font's full line height (ascent +
/// descent + line gap), whose centre is not the ink's
/// centre, so box centring left the version digits visibly
/// off-centre — worst in the Monospace face (user report
/// 2026-11-30). Ink centring is font-independent; a galley
/// without mesh falls back to box centring.
fn paint_tag_text(
    painter: &egui::Painter,
    rect: egui::Rect,
    galley: std::sync::Arc<egui::Galley>,
    fg: egui::Color32,
) {
    let ink = galley.mesh_bounds;
    let pos = if ink.is_positive() {
        egui::pos2(
            rect.center().x - ink.center().x,
            rect.center().y - ink.center().y,
        )
    } else {
        egui::pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - galley.size().y / 2.0,
        )
    };
    painter.galley(pos, galley, fg);
}

/// The history card head's badge form (H4, visual pass
/// 2026-11-26): the prototype's `.vh-card-head .badge` over
/// the final `.badge` cascade — 24px tall, radius 6, 12px
/// text. Side padding is 8px since the 2026-11-30 family
/// unification (the prototype's 0/10 yields to the user's
/// one-family ruling; the bigver chip's 0/8 is the shared
/// value). The generic `chip` is the plain `.badge` form
/// (20px, 11px) and stays untouched for its other surfaces;
/// this head form is local to #101.
fn vh_badge(ui: &mut egui::Ui, text: &str, fg: egui::Color32, bg: egui::Color32) {
    let font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, fg);
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(galley.size().x + 16.0, VH_TAG_H),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(rect, 6.0, palette_color(bg));
    paint_tag_text(ui.painter(), rect, galley, fg);
}

/// One history-card caption line at the card's 11.5px faint
/// weight. The line is allocated at a FIXED line height, so the
/// caption block has the same height on every card — the draft
/// card's two-line caption (time · author, then 未定号草稿) is
/// the reference (user ruling 2026-11-27: the card labels'
/// heights were inconsistent). The number of wrapped lines is
/// taken from the laid-out galley so long revision notes still
/// reserve their own lines.
fn vh_caption_line(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    let font = egui::FontId::new(11.5, egui::FontFamily::Proportional);
    let w = ui.available_width();
    let galley = ui.painter().layout(text.to_string(), font, color, w);
    let lines = galley.lines().count().max(1);
    let line_h = 15.5;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(w, line_h * lines as f32),
        egui::Sense::hover(),
    );
    ui.painter().galley(rect.min, galley, color);
}

/// Hand-drawn dashed rounded-rect border (H5, visual pass
/// 2026-11-26): the prototype's draftv / pubrej history
/// cards carry a DASHED border (amber / rose). egui frame
/// strokes cannot dash, so a dashed card's frame keeps a
/// transparent stroke of the SAME width (identical
/// geometry) and the dashes are painted over its rect
/// afterwards — dashed_rule's segment technique carried
/// around a rounded path (5px on, 3.5px off). `width` is
/// the border width: history cards pass 1.5 (user ruling
/// 2026-11-27: card borders are a constant 1.5px in every
/// state); the chip / picking / drag-over outlines that
/// also use this helper keep their 1.0.
pub(super) fn dashed_card_border(
    painter: &egui::Painter,
    rect: egui::Rect,
    radius: f32,
    color: egui::Color32,
    width: f32,
) {
    let rect = rect.shrink(width * 0.5);
    let rad = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let (min, max) = (rect.min, rect.max);
    let mut path: Vec<egui::Pos2> = Vec::new();
    // Clockwise from the top edge's left end: straight,
    // corner arc, straight, … closing back at the start.
    path.push(egui::pos2(min.x + rad, min.y));
    path.push(egui::pos2(max.x - rad, min.y));
    let corners = [
        (
            egui::pos2(max.x - rad, min.y + rad),
            -std::f32::consts::FRAC_PI_2,
        ),
        (egui::pos2(max.x - rad, max.y - rad), 0.0),
        (
            egui::pos2(min.x + rad, max.y - rad),
            std::f32::consts::FRAC_PI_2,
        ),
        (egui::pos2(min.x + rad, min.y + rad), std::f32::consts::PI),
    ];
    let straights = [
        egui::pos2(max.x, max.y - rad),
        egui::pos2(min.x + rad, max.y),
        egui::pos2(min.x, min.y + rad),
        egui::pos2(min.x + rad, min.y),
    ];
    for (idx, (c, a0)) in corners.iter().enumerate() {
        for k in 1..=6 {
            let a = a0 + (k as f32) * (std::f32::consts::FRAC_PI_2 / 6.0);
            path.push(*c + egui::vec2(rad * a.cos(), rad * a.sin()));
        }
        path.push(straights[idx]);
    }
    let stroke = egui::Stroke::new(width, color);
    let period = 8.5f32;
    let mut phase = 0.0f32;
    for w in 0..path.len() {
        let a = path[w];
        let b = path[(w + 1) % path.len()];
        let seg = b - a;
        let len = seg.length();
        if len <= 0.0 {
            continue;
        }
        let dir = seg / len;
        let mut t = 0.0f32;
        while t < len {
            let cyc = (phase + t) % period;
            let step = if cyc < 5.0 {
                (5.0 - cyc).min(len - t)
            } else {
                (period - cyc).min(len - t)
            };
            if cyc < 5.0 && step > 0.0 {
                painter.line_segment([a + dir * t, a + dir * (t + step)], stroke);
            }
            t += step.max(0.01);
        }
        phase = (phase + len) % period;
    }
}

/// The history card head's button form (prototype: .btn at the
/// card-head size — min-height 24, 12px text, 0/10 padding).
/// The label carries .strong: the prototype's .btn weight is
/// 600 (final cascade) and strong is the client's standing
/// approximation for that tier (G1, visual pass 2026-11-26).
fn vh_btn(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            egui::RichText::new(label)
                .size(12.0)
                .strong()
                .color(palette_color(TEXT_MAIN)),
        )
        .fill(palette_color(HOVER_BG))
        .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
        .corner_radius(6)
        .min_size(egui::vec2(0.0, 24.0)),
    )
}

fn vh_btn_primary(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            egui::RichText::new(label)
                .size(12.0)
                .strong()
                .color(egui::Color32::WHITE),
        )
        .fill(ACCENT)
        .corner_radius(6)
        .min_size(egui::vec2(0.0, 24.0)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_card_stacks_head_thumbs_caption_vertically() {
        let ctx = egui::Context::default();
        let mut card_rect = egui::Rect::NOTHING;
        let mut head_rect = egui::Rect::NOTHING;
        let mut thumbs_rect = egui::Rect::NOTHING;
        let mut caption_rect = egui::Rect::NOTHING;
        let card_w = 280.0f32;
        let inner_w = card_w - 22.0;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(1200.0, 800.0),
                )),
                ..Default::default()
            },
            |ctx_ui| {
                egui::CentralPanel::default().show(ctx_ui, |ui| {
                    ui.horizontal_top(|ui| {
                        card_rect = egui::Frame::NONE
                            .stroke(egui::Stroke::new(1.0, egui::Color32::GRAY))
                            .inner_margin(egui::Margin::same(10))
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(inner_w);
                                    head_rect = ui
                                        .horizontal(|ui| {
                                            ui.label("v1.0.0");
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    let _ = ui.button("使用");
                                                },
                                            );
                                        })
                                        .response
                                        .rect;
                                    ui.add_space(9.0);
                                    thumbs_rect = ui
                                        .horizontal(|ui| {
                                            ui.allocate_exact_size(
                                                egui::vec2(inner_w, inner_w * 9.0 / 16.0),
                                                egui::Sense::hover(),
                                            );
                                        })
                                        .response
                                        .rect;
                                    ui.add_space(8.0);
                                    caption_rect = ui.label("2026-11-26 · 超级管理员").rect;
                                });
                            })
                            .response
                            .rect;
                    });
                });
            },
        );
        out.textures_delta.clear();
        assert!(card_rect.width() <= card_w + 1.0, "card_rect={card_rect:?}");
        assert!(
            head_rect.max.y < thumbs_rect.min.y,
            "head={head_rect:?}, thumbs={thumbs_rect:?}"
        );
        assert!(
            thumbs_rect.max.y < caption_rect.min.y,
            "thumbs={thumbs_rect:?}, caption={caption_rect:?}"
        );
    }
}
