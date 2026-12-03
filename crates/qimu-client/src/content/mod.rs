//! 模块墙域（#6）：内容墙状态、墙渲染与流式网格、条目打开与元数据编辑（详情面板在 content_detail.rs）。

use super::*;
use crate::content_detail::UnitReloadAcc;



// ------------------------------------------------------------
// 拆分（S5b）：本文件原为单一平文件，按业务职责拆为同名目录
// 模块（纯搬移、零行为改动）。新代码按职责落点：页级状态 →
// state，墙数据派生 → wall_data，打开/重读 → open，新建 →
// create，墙本体 → wall，粘贴 → paste，拖拽 → drag，流式
// 网格 → flow，卡片 → card，缓存面 → cache，元数据 → meta。
// ------------------------------------------------------------

mod state;
mod wall_data;
mod meta;
mod open;
mod create;
mod wall;
mod paste;
mod drag;
mod flow;
mod card;
mod cache;

// 对外再导出：与拆分前平文件的根可见面逐项相等。
pub(super) use state::*;
pub(super) use wall_data::*;
pub(super) use meta::*;

#[cfg(test)]
mod wall_cover_tests {
    use super::*;

    fn wc_ver(id: &str, semver: &str, status: &str, lang: &str) -> Value {
        json!({
            "id": id,
            "semver": semver,
            "status": status,
            "lang": lang,
            "page_count": 1,
        })
    }

    fn wc_row(versions: Vec<Value>, use_sel: Option<&str>) -> Value {
        json!({
            "rendition": { "id": "r1", "form": "标准版", "lang": "zh" },
            "versions": versions,
            "use_sel": use_sel,
            "working": null,
            "latest": null,
        })
    }

    fn wc_order() -> Vec<String> {
        vec!["zh".to_string(), "en".to_string(), "ja".to_string()]
    }

    // The #30 cover runs the same three-key derivation as
    // #31 (user ruling 2026-12-03): a higher foreign number
    // does not take the cover from the priority language.
    #[test]
    fn cover_prefers_priority_language_over_foreign_height() {
        let row = wc_row(
            vec![
                wc_ver("en9", "9.0.0", "normal", "en"),
                wc_ver("zh1", "1.0.0", "normal", "zh"),
            ],
            None,
        );
        let cover = wall_cover_version(&row, &wc_order()).expect("a cover");
        assert_eq!(s(&cover, "id"), "zh1");
    }

    // Ruling 甲 on the cover face: a marker on a foreign
    // version is inert across languages; within the top
    // language the marker beats the higher number.
    #[test]
    fn cover_marker_stays_within_its_language() {
        let row = wc_row(
            vec![
                wc_ver("en9", "9.0.0", "normal", "en"),
                wc_ver("en1", "1.0.0", "normal", "en"),
                wc_ver("zh1", "1.0.0", "normal", "zh"),
            ],
            Some("en1"),
        );
        let cover = wall_cover_version(&row, &wc_order()).expect("a cover");
        assert_eq!(s(&cover, "id"), "zh1");
        let en_first = vec!["en".to_string(), "zh".to_string(), "ja".to_string()];
        let cover = wall_cover_version(&row, &en_first).expect("a cover");
        assert_eq!(s(&cover, "id"), "en1");
    }
}

