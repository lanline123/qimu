use super::*;

// ----------------------------------------------------------------
// #101 模块详情页 — rebuild2 (user order 2026-11-25 21:09/21:22:
// 推倒重构 + 发布治理数据模型一起建). Written field-by-field
// from the extracted spec (~/workspace/qimu-101-spec2/SPEC.md;
// prototype 启幕原型-内容索引页.html, renderDetail @2589) with
// DIFFERENCES.md as the acceptance list; the previous page's
// code served only as the data-wiring reference.
//
// Page skeleton (SPEC §1): header (title + intro + hint +
// status badges) → thumbnails wall (rendition segctl, bind bar,
// bind panel directly after) → embedded blocks → history (the
// unnumbered working-draft card, then ONE line of version
// cards for the shown rendition). The wall always shows the
// rendition's working head (the unnumbered draft when one
// exists, else the latest version); history cards only SELECT
// — the bottom-bar views open the selection (user rulings
// 2026-11-25). The three client-only sections the old page
// carried below the body (AI 翻译 / 逐页讲稿编辑 / 发布新版本）
// are not part of this page; their whereabouts are recorded
// in the rebuild2 REPORT §四.
// ----------------------------------------------------------------


// ------------------------------------------------------------
// 拆分（S5b）：本文件原为单一平文件，按业务职责拆为同名目录
// 模块（纯搬移、零行为改动）。
//   （六阶段 R0 中性安家：notes/header/select/translate/
//   review_mark 已整文件迁到 crate 根的 unit_notes / unit_header /
//   unit_select / translate_service / review_mark；actions 曾迁
//   detail_act，已随 R3 与其全部生产者一并退役。）
//   （六阶段 R3 旧面退役：#31 旧机身 body / dispatch / write /
//   paste / bind_split / formalize 与 unit_version_history 的
//   历史墙 UI 已整批删除——#31 打开恒走 canonical 快照，旧机身
//   自 D 线起不可达；余下 versions 是旧载荷只读模型，借用方
//   （页头、deck_bar 席位、version_labels、content_light 等）
//   尚未归零，随其最后借用方退役；state 是 canonical 面共用的
//   帧状态；canonical 是 #31 本体。）
// ------------------------------------------------------------

mod versions;
mod state;
mod canonical;

// 对外再导出：与拆分前平文件的根可见面逐项相等。
pub(super) use versions::*;
pub(super) use state::*;
pub(super) use canonical::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_does_not_collapse_scroll_area_below() {
        let ctx = egui::Context::default();
        let mut header_rect = egui::Rect::NOTHING;
        let mut scroll_avail = egui::Vec2::ZERO;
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
                    header_rect = ui
                        .allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 28.0),
                            egui::Layout::left_to_right(egui::Align::BOTTOM).with_main_wrap(true),
                            |ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(
                                            "A complete infrastructure framework supporting battery circularity.",
                                        )
                                        .size(20.0)
                                        .strong(),
                                    )
                                    .wrap(),
                                );
                                ui.horizontal(|ui| {
                                    ui.label("当前 v1.0.0 · 跟随最新");
                                });
                            },
                        )
                        .response
                        .rect;
                    scroll_avail = ui.available_size();
                });
            },
        );
        out.textures_delta.clear();
        eprintln!("header_rect={header_rect:?}, scroll_avail={scroll_avail:?}");
        assert!(header_rect.max.y < 140.0, "header_rect={header_rect:?}");
        assert!(scroll_avail.y > 600.0, "scroll_avail={scroll_avail:?}");
    }

    // ---- three-key in-use derivation (user ruling
    // 2026-12-03) ----

    fn uk_ver(id: &str, semver: &str, status: &str, lang: &str) -> Value {
        json!({
            "id": id,
            "semver": semver,
            "status": status,
            "lang": lang,
            "page_count": 1,
        })
    }

    fn uk_row(versions: Vec<Value>, use_sel: Option<&str>) -> RendRow {
        RendRow {
            rendition_id: "r1".to_string(),
            form: "标准版".to_string(),
            lang: "zh".to_string(),
            versions,
            working: None,
            latest: None,
            line_order: Vec::new(),
            use_sel: use_sel.map(str::to_string),
        }
    }

    fn uk_order() -> Vec<String> {
        vec!["zh".to_string(), "en".to_string(), "ja".to_string()]
    }

    // Key ① over key ③: a higher FOREIGN number never
    // displaces the highest-priority language's head.
    #[test]
    fn using_prefers_priority_language_over_foreign_height() {
        let row = uk_row(
            vec![
                uk_ver("en9", "9.0.0", "normal", "en"),
                uk_ver("zh1", "1.0.0", "normal", "zh"),
            ],
            None,
        );
        let using = row_using_version(&row, &uk_order()).expect("published row");
        assert_eq!(s(&using, "id"), "zh1");
        // The shown derivation follows the same in-use pick.
        let shown = row_shown_version(&row, &uk_order()).expect("shown");
        assert_eq!(s(&shown, "id"), "zh1");
    }

    // Ruling 甲: a marker naming a FOREIGN language's
    // version is inert while another language outranks it;
    // when its language becomes the top one, the marker
    // governs — and inside its language it beats the
    // higher number (key ② over key ③).
    #[test]
    fn using_marker_stays_within_its_language() {
        let row = uk_row(
            vec![
                uk_ver("en9", "9.0.0", "normal", "en"),
                uk_ver("en1", "1.0.0", "normal", "en"),
                uk_ver("zh1", "1.0.0", "normal", "zh"),
            ],
            Some("en1"),
        );
        let using = row_using_version(&row, &uk_order()).expect("published row");
        assert_eq!(s(&using, "id"), "zh1");
        let en_first = vec!["en".to_string(), "zh".to_string(), "ja".to_string()];
        let using = row_using_version(&row, &en_first).expect("published row");
        assert_eq!(s(&using, "id"), "en1");
    }

    // No marker: within one language the derivation
    // follows the newest publication; a marker on a
    // non-published version counts as no marker.
    #[test]
    fn using_follows_newest_within_a_language() {
        let row = uk_row(
            vec![
                uk_ver("zh2", "2.0.0", "normal", "zh"),
                uk_ver("zh1", "1.0.0", "normal", "zh"),
            ],
            None,
        );
        let using = row_using_version(&row, &uk_order()).expect("published row");
        assert_eq!(s(&using, "id"), "zh2");

        let row = uk_row(
            vec![
                uk_ver("zhd", "5.0.0", "draft", "zh"),
                uk_ver("zh1", "1.0.0", "normal", "zh"),
            ],
            Some("zhd"),
        );
        let using = row_using_version(&row, &uk_order()).expect("published row");
        assert_eq!(s(&using, "id"), "zh1");
    }
}
