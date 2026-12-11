//! 从模板新建索引（线 YW，用户 2026-12-07 14:24 逐项过
//! YR 清单时点选补建）：新建索引入口的第二条路——选一个
//! 现有 canonical 索引作模板，它的条目结构（条目序、
//! 版本槽策略、文件夹归属）整份复制为新索引的起点，
//! 之后照常进 XN 的挑选会话增删、钉版、排序，完成走
//! 同一条 create 写路。模板不是独立对象：模板就是任意
//! 现有索引，本文件不立模板库。
//!
//! 复制是结构复制：条目 ID 与 payload 不带过来，完成时
//! 由现行写路（canonical_perform_create_index →
//! canonical_create_entries）按槽位规则整单校验重建——
//! 撞槽或指到已不可建的版本，整单失败、不静默裁剪。
//! 来源留痕走 YQ 的 lineage 台账（module_index_lineage，
//! kind = "template"），由会话完成时写入（build_session
//! 的 finish），本文件只负责把来源记进会话。

use super::*;

use super::canonical::{canonical_entry_module_id, canonical_policy_is_latest};

impl App {
    /// Open the build session seeded from a template index
    /// (line YW): the template's stored main-head entries
    /// become the session's picks in their stored order, its
    /// folder becomes the session's landing, and its name
    /// seeds the draft name with a 副本 suffix the user can
    /// edit in the bar. The session then runs the standing
    /// flow — toggle, re-pin in #31, reorder, finish — and
    /// the finish records the derivation against the new
    /// index (see build_index_finish). The template itself
    /// is only read, never written.
    pub(super) fn canonical_open_template_session(&mut self, template: &Value) {
        let template_id = s(template, "id");
        let template_name = s(template, "name");
        let template_folder = s(template, "folder_id");
        let stored = self.canonical_stored_entries_on(&template_id, "main");
        let picks = canonical_template_picks(&stored);
        let count = picks.len();
        self.navigate_to(Page::Content);
        self.build_index_open(Some(template_folder.clone()), picks, true);
        if let Some(session) = &mut self.build_index {
            // build_index_open's seat rule would trade an
            // unfiled template's empty folder for whatever
            // seat the user happens to stand in; the copy
            // keeps the template's own filing verbatim —
            // the folder landing is part of the structure
            // being copied.
            session.folder = template_folder;
            session.name = craft_i18n::fmt(tr("{name} 副本"), &[("name", template_name.as_str())]);
            session.template = Some(CanonicalTemplateSource {
                index_id: template_id,
                name: template_name,
            });
        }
        self.msg = craft_i18n::fmt(
            tr("已按模板带入 {n} 个条目，可在 #30 继续增删，横条里改名后点完成即建"),
            &[("n", &count.to_string())],
        );
    }

    /// The create-from-template picker (line YW): every
    /// index of the library offered as a template. Choosing
    /// one closes the picker and opens the seeded build
    /// session; the picker itself writes nothing. It stands
    /// on the index face as face-level state, beside the
    /// management and submission dialogs.
    pub(super) fn canonical_template_pick_panel(&mut self, ui: &mut egui::Ui, indexes: &[Value]) {
        let mut cancel = false;
        let mut chosen: Option<Value> = None;
        egui::Window::new("canonical-template-pick")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(dlg_frame())
            .show(ui.ctx(), |ui| {
                ui.set_min_width(380.0);
                // The standard dialog title row (line ZJ,
                // C30): the shared title kit on the left,
                // the dialog × on the right — the picker
                // drew no title row before (a bare strong
                // label), so it had no × dismiss path. The
                // frame is the C30 dialog frame in place of
                // the popup frame; the cancel button below
                // was already the shared weak button.
                ui.horizontal(|ui| {
                    ui.label(dialog_title_text(tr("从模板新建")));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        if dlg_close_x(ui) {
                            cancel = true;
                        }
                    });
                });
                ui.add_space(8.0);
                ui.label(tr(
                    "选择一个索引作模板，新索引将复制它的条目结构，再在挑选会话里增删。",
                ));
                ui.add_space(8.0);
                if indexes.is_empty() {
                    ui.label(tr("暂无可作模板的索引"));
                } else {
                    egui::ScrollArea::vertical()
                        .max_height(320.0)
                        .show(ui, |ui| {
                            for index in indexes {
                                let name = s(index, "name");
                                let note = s(index, "note");
                                ui.horizontal(|ui| {
                                    if ui.button(name).clicked() {
                                        chosen = Some(index.clone());
                                    }
                                    if !note.is_empty() {
                                        ui.label(
                                            egui::RichText::new(note)
                                                .size(12.0)
                                                .color(palette_color(TEXT_WEAK)),
                                        );
                                    }
                                });
                            }
                        });
                }
                ui.add_space(8.0);
                if btn_weak(ui, tr("取消")).clicked() {
                    cancel = true;
                }
            });
        if cancel {
            self.index.canonical_template_pick_open = false;
        }
        if let Some(index) = chosen {
            self.index.canonical_template_pick_open = false;
            self.canonical_open_template_session(&index);
        }
    }
}

/// The picks a template index contributes to a build
/// session (line YW): its stored head entries, in stored
/// order, each read back as the (module, slot) choice it
/// stands for — a follow-latest entry becomes the latest
/// pick, a locked entry the fixed pick naming the very
/// version it pins. The copy is structural only: entry IDs
/// and payloads stay behind, and the finish rebuilds fresh
/// rows through the standing create path, whose whole-order
/// slot validation remains the authority — a copied set
/// that collides, or names a version no longer buildable,
/// fails the finish whole, never silently trimmed.
pub(super) fn canonical_template_picks(stored_entries: &[Value]) -> Vec<CanonicalPick> {
    stored_entries
        .iter()
        .map(|entry| CanonicalPick {
            module_id: canonical_entry_module_id(entry),
            version_id: if canonical_policy_is_latest(&s(entry, "policy_json")) {
                None
            } else {
                Some(s(entry, "version_id"))
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::index::canonical::canonical_create_entries;

    /// One stored head entry in the branch read's shape:
    /// the module identity rides in the payload, the slot
    /// strategy in the policy.
    fn stored_entry(module_id: &str, version_id: &str, policy_json: &str) -> Value {
        json!({
            "version_id": version_id,
            "language": "zh",
            "policy_json": policy_json,
            "entry_json": json!({
                "module_id": module_id,
                "entry_id": format!("e-{module_id}-{version_id}"),
            })
            .to_string(),
        })
    }

    fn versions_fixture() -> Vec<Value> {
        vec![
            json!({ "id": "v1", "kind": "formal", "number": "1.0.0" }),
            json!({ "id": "v2", "kind": "formal", "number": "1.1.0" }),
            json!({ "id": "v3", "kind": "draft", "number": null }),
        ]
    }

    #[test]
    fn template_picks_copy_order_and_slots_verbatim() {
        // Line YW: a template's stored entries become the
        // session's picks in stored order — latest stays
        // latest (either stored spelling), a locked entry
        // pins the very version it names, and one module
        // may contribute several slots.
        let stored = vec![
            stored_entry("m1", "v2", "{\"mode\":\"latest\"}"),
            stored_entry("m1", "v1", "{\"mode\":\"locked\"}"),
            stored_entry("m2", "v7", "{\"mode\":\"locked\"}"),
            stored_entry("m3", "v4", "latest"),
        ];
        let picks = canonical_template_picks(&stored);
        assert_eq!(
            picks,
            vec![
                CanonicalPick {
                    module_id: "m1".to_string(),
                    version_id: None
                },
                CanonicalPick {
                    module_id: "m1".to_string(),
                    version_id: Some("v1".to_string()),
                },
                CanonicalPick {
                    module_id: "m2".to_string(),
                    version_id: Some("v7".to_string()),
                },
                CanonicalPick {
                    module_id: "m3".to_string(),
                    version_id: None
                },
            ]
        );
        // An empty template copies to an empty start — the
        // name-only create's session twin.
        assert!(canonical_template_picks(&[]).is_empty());
    }

    #[test]
    fn template_copy_builds_the_same_rows_through_the_create_door() {
        // Copy fidelity at the write door: the copied picks
        // run the standing create build and land with the
        // template's slots — the latest pick anchors on the
        // newest formal under a latest policy, the fixed
        // pick pins its version locked.
        let stored = vec![
            stored_entry("m1", "v2", "{\"mode\":\"latest\"}"),
            stored_entry("m1", "v1", "{\"mode\":\"locked\"}"),
        ];
        let picks = canonical_template_picks(&stored);
        let versions = versions_fixture();
        let prepared: Vec<(CanonicalPick, Vec<Value>, String)> = picks
            .into_iter()
            .map(|p| (p, versions.clone(), "zh".to_string()))
            .collect();
        let rows = canonical_create_entries(&prepared).expect("the copied slots are distinct");
        assert_eq!(rows.len(), 2);
        assert_eq!(s(&rows[0], "version_id"), "v2");
        assert_eq!(s(&rows[0], "policy_json"), "{\"mode\":\"latest\"}");
        assert_eq!(s(&rows[1], "version_id"), "v1");
        assert_eq!(s(&rows[1], "policy_json"), "{\"mode\":\"locked\"}");
    }

    #[test]
    fn template_copy_with_a_colliding_slot_fails_the_whole_order() {
        // A template whose stored set names one slot twice
        // (a corrupt or hand-merged head) copies verbatim —
        // the copy itself never trims — and the create door
        // then refuses the whole order instead of silently
        // dropping one of the pair.
        let stored = vec![
            stored_entry("m1", "v1", "{\"mode\":\"locked\"}"),
            stored_entry("m1", "v1", "{\"mode\":\"locked\"}"),
        ];
        let picks = canonical_template_picks(&stored);
        assert_eq!(picks.len(), 2, "the copy itself never trims");
        let versions = versions_fixture();
        let prepared: Vec<(CanonicalPick, Vec<Value>, String)> = picks
            .into_iter()
            .map(|p| (p, versions.clone(), "zh".to_string()))
            .collect();
        assert!(canonical_create_entries(&prepared).is_err());
    }
}
