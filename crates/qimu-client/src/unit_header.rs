//! #101 页头 unit_header_ui 与标题行横向规格常量（中性安家，
//! 六阶段 R0）：原住 content_detail/header.rs，被 cards、
//! content/meta、content_light 等多面借用，现整文件迁此；
//! 本体逐字不变。

use super::*;

// #101 页头（unit_header_ui）与标题行横向规格常量。

/// #101 标题行的横向规格（用户 2026-11-30 样式定义，
/// 2026-12-01 随标准标题收编）：标题行左右缘距内容区边缘
/// 各 22px。原是带框标题盒自身样式定义的一部分，2026-12-01
/// 去框后改由 std_title 行同值承接（见 unit_header_ui 外层
/// 的定位 Frame），不借页面 body 的通用内边距凑数：页面
/// body 的 22px 页面边距（PAGE_PAD_L）管的是标题行以下的
/// 正文（缩略图墙 / 版本墙），两条线数值相同、来
/// 源独立，版本墙的左缘线因此不因去框漂移。原型侧 main 的
/// 一条 padding（20px 22px，启幕原型-内容索引页.html:1052）
/// 同管头部与正文，几何与此一致。
pub(crate) const UNIT_HEADER_SIDE_INSET: f32 = 22.0;

impl App {
    // ------------------------------------------------------------
    // Header (SPEC §2): the std_title row (user ruling
    // 2026-12-01 — the framed title box is gone): the name at
    // the std_title caliber (double-click inline edit, its
    // own meta_edit channel unchanged), the intro beside it,
    // and the version/policy run + the status badges from
    // the payload (governance data, SPEC §15.1) as the row's
    // right-side elements. The prototype's header carries NO
    // kind tag and NO delete button (D1); the kind tag lives
    // on the wall cards. The policy segment is the version
    // POLICY of the entry this detail was opened through
    // (audit R1, EntryPolicyView); opened through no entry
    // it renders the prototype's default form, 跟随最新.
    // ------------------------------------------------------------
    pub(crate) fn unit_header_ui(&mut self, ui: &mut egui::Ui, st: &mut UnitState, unit: &Value) {
        let rows = rendition_rows(&st.detail);
        let active_row = st
            .selected_rendition
            .as_ref()
            .and_then(|id| rows.iter().find(|r| &r.rendition_id == id))
            .or_else(|| rows.first());
        let head_ver = active_row
            .and_then(|r| r.latest.clone().or_else(|| r.working.clone()))
            .unwrap_or(Value::Null);
        let missing_lang = active_row
            .is_some_and(|r| r.lang != "zh" && r.latest.is_none() && r.working.is_none());
        // The std_title row's own horizontal spec (its style
        // definition, user ruling 2026-11-30, carried by the
        // row itself since the de-framing, user ruling
        // 2026-12-01): the row's side edges sit 22px from the
        // content area's edges, applied by this positioning
        // frame — the page body's side inset governs only
        // what is below it, and the version wall's left edge
        // line does not move.
        egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: UNIT_HEADER_SIDE_INSET as i8,
                right: UNIT_HEADER_SIDE_INSET as i8,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                // HD1 (visual pass 2026-11-26), label alignment
                // superseded in part (user ruling 2026-11-30) and
                // the row restructured (user ruling 2026-12-01):
                // the prototype's head group is a flex row with
                // 12px gaps (renderDetail @2589). egui has no
                // baseline layout; for the 18px TITLE (the
                // std_title caliber) the row's bottom-of-line-box
                // alignment remains the closest faithful form
                // (within ~2px of the shared baseline, where a
                // centered row visibly floated the title's line).
                // The LABELS — the intro and the right-side run +
                // badges — do not ride that bottom alignment:
                // they sit in their own sub-layouts centered
                // vertically in the 28px row.
                // Use a bounded initial row height (28px) instead of `with_layout`
                // over the whole remaining viewport height: `Align::BOTTOM` inside
                // an unbounded `max_rect` places the header at the bottom edge of
                // the window and collapses the ScrollArea below it to 0px height.
                // One line, always (user ruling 2026-11-30):
                // name, intro and the right-side elements share
                // the row and never wrap; tight space is absorbed
                // by ellipsizing in a fixed order — the intro
                // first, the name only when even a dropped intro
                // leaves the row over budget. The inline editors
                // ride the same row: the name field's computed
                // width stands in for the name, the description
                // field's for the intro, so an edit never breaks
                // the line either.
                    let (
                        name_show,
                        name_full,
                        intro_render,
                        right_run,
                        badge_texts,
                        intro_w,
                    ) = {
                        let font18 = egui::FontId::new(TITLE_PAGE_SIZE, egui::FontFamily::Proportional);
                        let font13 = egui::FontId::new(13.0, egui::FontFamily::Proportional);
                        let font11 = egui::FontId::new(11.0, egui::FontFamily::Proportional);
                        let text_w = |t: &str, font: &egui::FontId| -> f32 {
                            ui.painter()
                                .layout_no_wrap(
                                    t.to_string(),
                                    font.clone(),
                                    egui::Color32::WHITE,
                                )
                                .size()
                                .x
                        };
                        let ellipsize =
                            |text: &str, font: &egui::FontId, budget: f32| -> String {
                                if text_w(text, font) <= budget {
                                    return text.to_string();
                                }
                                if text_w("…", font) > budget {
                                    return String::new();
                                }
                                let chars: Vec<char> = text.chars().collect();
                                let (mut lo, mut hi) = (0usize, chars.len());
                                while lo < hi {
                                    let mid = (lo + hi + 1) / 2;
                                    let cand: String =
                                        chars[..mid].iter().collect::<String>() + "…";
                                    if text_w(&cand, font) <= budget {
                                        lo = mid;
                                    } else {
                                        hi = mid - 1;
                                    }
                                }
                                if lo == 0 {
                                    return String::new();
                                }
                                let mut out: String = chars[..lo].iter().collect();
                                out.push('…');
                                out
                            };
                        let row_w = ui.available_width();
                        // The header name resolves in the
                        // language the detail currently
                        // shows (names-by-language, user
                        // ruling 2026-12-04): the shown
                        // version's own language, derived
                        // by unit_shown_lang on the body's
                        // own derivation.
                        let shown_lang = unit_shown_lang(st, &self.lang_priority_codes());
                        let name_full = self.obj_name(unit, "name", Some(&shown_lang));
                        let intro_full = s(unit, "description");
                        let editing_name = matches!(&st.meta_edit, Some((MetaField::Name, _)));
                        let editing_desc =
                            matches!(&st.meta_edit, Some((MetaField::Description, _)));
                        // The hint's version and policy segments,
                        // computed once here (they used to be
                        // derived inside the hint row): the
                        // textual " · " joins ride as prefixes,
                        // keyed on what precedes them.
                        let head_semver = s(&head_ver, "semver");
                        let head_ver_label = if !head_semver.is_empty() {
                            Some(format!("当前 v{head_semver}"))
                        } else if s(&head_ver, "status") == "working" {
                            Some("当前 草稿".to_string())
                        } else {
                            None
                        };
                        let policy_text = match &st.entry_policy {
                            Some(EntryPolicyView::Locked { semver }) if !semver.is_empty() => {
                                format!("锁定版本 v{semver}")
                            }
                            Some(EntryPolicyView::Locked { .. }) => "锁定版本".to_string(),
                            _ => "跟随最新".to_string(),
                        };
                        let badge_texts: Vec<(String, bool)> = st
                            .detail
                            .get("status_badges")
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|b| {
                                        let t = s(b, "text");
                                        if t.is_empty() {
                                            None
                                        } else {
                                            Some((t, s(b, "kind") == "warn"))
                                        }
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        // Each badge: its chip width (text at
                        // 11px + 14, the chip() construction)
                        // plus the cluster's 12px item spacing.
                        let badges_w: f32 = badge_texts
                            .iter()
                            .map(|(t, _)| text_w(t, &font11) + 14.0 + 12.0)
                            .sum();
                        // The name slot's width: the inline
                        // editor's own computed width while
                        // renaming (meta_edit_ui's formula), the
                        // name's measured width otherwise — plus
                        // 2px of slack, as the strong face lays
                        // out a touch wider than the regular face
                        // measured here.
                        let name_w = if editing_name {
                            let chars = st
                                .meta_edit
                                .as_ref()
                                .map(|(_, t)| t.chars().count() as f32)
                                .unwrap_or(0.0);
                            (chars * 12.4 + 32.0).clamp(160.0, 560.0)
                        } else {
                            text_w(&name_full, &font18) + 2.0
                        };
                        let intro_slot_w = if editing_desc {
                            let chars = st
                                .meta_edit
                                .as_ref()
                                .map(|(_, t)| t.chars().count() as f32)
                                .unwrap_or(0.0);
                            (chars * 8.0 + 32.0).clamp(120.0, 560.0)
                        } else {
                            text_w(&intro_full, &font13)
                        };
                        // The version + policy segments form
                        // the row's RIGHT run (user ruling
                        // 2026-12-01: they moved to the row's
                        // right side together with the badge
                        // cluster): one string, the " · " join
                        // between the two segments only — no
                        // segment carries a prefix keyed on
                        // the intro any more; the intro is its
                        // own element beside the name.
                        let right_run = match &head_ver_label {
                            Some(v) => format!("{v} · {policy_text}"),
                            None => policy_text.clone(),
                        };
                        let fixed_w = text_w(&right_run, &font13);
                        let mut intro_render: Option<String> =
                            if editing_desc || intro_full.is_empty() {
                                None
                            } else {
                                Some(intro_full.clone())
                            };
                        let mut intro_w = intro_slot_w;
                        // The row's full budget: name + 12 +
                        // intro + (12 when an intro rides) +
                        // the right run + the badges (each
                        // badge's width already carries its
                        // 12px gap, see badges_w above).
                        let mut cluster_w = intro_w
                            + fixed_w
                            + badges_w
                            + if intro_w > 0.0 { 12.0 } else { 0.0 };
                        if name_w + 12.0 + cluster_w > row_w
                            && !editing_desc
                            && !intro_full.is_empty()
                        {
                            // 24 = the name gap (12) plus the
                            // intro's own gap to the right run
                            // (12) in the de-framed row.
                            let budget = row_w - name_w - 24.0 - fixed_w - badges_w;
                            let cut = ellipsize(&intro_full, &font13, budget);
                            if cut.is_empty() {
                                // No room even for an ellipsis:
                                // the intro drops out. The
                                // right run is unaffected — it
                                // no longer keys on the intro.
                                intro_render = None;
                                intro_w = 0.0;
                            } else {
                                intro_w = text_w(&cut, &font13);
                                intro_render = Some(cut);
                            }
                            cluster_w = intro_w
                                + fixed_w
                                + badges_w
                                + if intro_w > 0.0 { 12.0 } else { 0.0 };
                        }
                        let mut name_show = name_full.clone();
                        if name_w + 12.0 + cluster_w > row_w && !editing_name {
                            let budget = row_w - 12.0 - cluster_w;
                            name_show = ellipsize(&name_full, &font18, budget);
                        }
                        (
                            name_show,
                            name_full,
                            intro_render,
                            right_run,
                            badge_texts,
                            intro_w,
                        )
                    };
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 28.0),
                        egui::Layout::left_to_right(egui::Align::BOTTOM).with_main_wrap(false),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            if matches!(&st.meta_edit, Some((MetaField::Name, _))) {
                                self.meta_edit_ui(ui, st, MetaField::Name);
                            } else {
                                let title = ui.add(
                                    egui::Label::new(std_title_text(&name_show))
                                        .wrap()
                                        .sense(egui::Sense::click()),
                                )
                                .on_hover_text("双击重命名");
                                if title.double_clicked() {
                                    st.meta_edit = Some((MetaField::Name, name_full.clone()));
                                    st.meta_edit_focus = true;
                                }
                            }
                            // The intro rides beside the name in
                            // its own sub-layout, centered
                            // vertically in the 28px row (the
                            // 2026-11-30 label discipline); only
                            // the title keeps the bottom
                            // alignment. Allocated at the intro's
                            // measured width only — the rest of
                            // the row belongs to the right side.
                            if intro_w > 0.0 {
                                ui.allocate_ui_with_layout(
                                    egui::vec2(intro_w, 28.0),
                                    egui::Layout::left_to_right(egui::Align::Center)
                                        .with_main_wrap(false),
                                    |ui| {
                                        if matches!(
                                            &st.meta_edit,
                                            Some((MetaField::Description, _))
                                        ) {
                                            self.meta_edit_ui(ui, st, MetaField::Description);
                                        } else if let Some(intro_show) = &intro_render {
                                            let intro = ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(intro_show.as_str())
                                                        .size(13.0)
                                                        .color(palette_color(TEXT_FAINT)),
                                                )
                                                .sense(egui::Sense::click()),
                                            );
                                            if intro.double_clicked() {
                                                st.meta_edit = Some((
                                                    MetaField::Description,
                                                    s(unit, "description"),
                                                ));
                                                st.meta_edit_focus = true;
                                            }
                                        }
                                    },
                                );
                            }
                            // The row's right side (user ruling
                            // 2026-12-01): the version/policy run
                            // and the status badges, the same
                            // right-side caliber as the deck
                            // pages' std_title rows. The badges
                            // go in first in RTL order — the
                            // row's rightmost block — inside a
                            // nested left-to-right row so their
                            // payload order reads unchanged.
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 12.0;
                                    // Status badges (prototype .h-badges): derived
                                    // server/core-side from the unit's rendition state
                                    // and shipped on the payload — ok badges take the
                                    // info form, warn badges the warn form. The 编辑中
                                    // badge has no state source in the client and is
                                    // not fabricated (REPORT).
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 12.0;
                                        for (text, warn) in &badge_texts {
                                            if *warn {
                                                chip(
                                                    ui,
                                                    text,
                                                    palette_color(CHIP_ORANGE_FG),
                                                    CHIP_ORANGE_BG,
                                                );
                                            } else {
                                                chip(
                                                    ui,
                                                    text,
                                                    palette_color(ACCENT_DEEP),
                                                    CHIP_BLUE_BG,
                                                );
                                            }
                                        }
                                    });
                                    ui.label(
                                        egui::RichText::new(right_run.as_str())
                                            .size(13.0)
                                            .color(palette_color(TEXT_FAINT)),
                                    );
                                },
                            );
                        },
                    );
                if missing_lang {
                    ui.add_space(10.0);
                    egui::Frame::NONE
                        .fill(palette_color(CHIP_ORANGE_BG))
                        .stroke(egui::Stroke::new(1.0, palette_color(CHIP_ORANGE_FG)))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new("缺译 · 此条目尚无对应语言版")
                                    .size(13.0)
                                    .strong(),
                            );
                        });
                }
            });
        // The std_title B segment (the definition's
        // title-to-content distance, user ruling 2026-12-01):
        // the standing item_spacing 5 plus this add_space(15),
        // trailing item_spacing zeroed — the same composition
        // the deck pages carry after their title rows. The
        // bodies below no longer add their own 20 on top (the
        // framed box's 8 + spacing + 20 composite is replaced
        // by exactly this 20); the missing-lang block above
        // keeps its own in-header spacing, as before.
        ui.add_space(15.0);
        ui.spacing_mut().item_spacing.y = 0.0;
    }

}
