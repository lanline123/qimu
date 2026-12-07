//! The lightweight assembly panel (line ZC, the D7
//! retirement rebuilt on the canonical model per the
//! user's 2026-12-07 correction "retire = rebuild on
//! the new architecture, not delete").
//!
//! An assembly is a purely local working collection:
//! an ordered list of page-entity references under a
//! name, saved from a #31 page selection （存为拼装）.
//! It carries no version slot, no commit and no branch
//! — that is the standing boundary against a module
//! index — and it is never submitted. This panel is
//! where assemblies are viewed, renamed, reordered,
//! exported and deleted; deleting one removes only the
//! assembly's own reference rows, never a page entity.
//!
//! The panel's rows are text rows (position + title):
//! the standing thumbnail channel is keyed by version
//! and slot, not by page entity, so assembly pages do
//! not ride it — the export is the visual check.

use super::*;

/// What the panel's buttons asked for this frame; the
/// calls run after the window's closure lets go of the
/// state borrow.
enum AsmAct {
    Select(String),
    Rename,
    Move(usize, i32),
    ExportPptx,
    ExportPdf,
    Delete,
}

#[derive(Default)]
pub(super) struct AssemblyPanelState {
    loaded: bool,
    assemblies: Vec<Value>,
    selected: String,
    detail: Option<Value>,
    rename_buf: String,
    confirm_delete: bool,
    msg: String,
}

impl App {
    pub(super) fn open_assemblies(&mut self) {
        self.overlays
            .push(Overlay::Assemblies(AssemblyPanelState::default()));
    }

    fn assembly_reload(&mut self, st: &mut AssemblyPanelState) {
        st.loaded = true;
        match self.call_work("GET", "/v1/module-assemblies", None) {
            Ok(resp) => {
                st.assemblies = resp
                    .get("assemblies")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
            }
            Err(e) => {
                st.msg = format!("{}：{e}", tr("读取拼装失败"));
                return;
            }
        }
        if st.selected.is_empty() {
            if let Some(first) = st.assemblies.first() {
                st.selected = s(first, "id");
            }
        }
        self.assembly_load_detail(st);
    }

    fn assembly_load_detail(&mut self, st: &mut AssemblyPanelState) {
        st.detail = None;
        if st.selected.is_empty() {
            return;
        }
        let path = format!("/v1/module-assemblies/{}", st.selected);
        match self.call_work("GET", &path, None) {
            Ok(resp) => {
                st.rename_buf = resp
                    .get("assembly")
                    .map(|a| s(a, "name"))
                    .unwrap_or_default();
                st.detail = Some(resp);
            }
            Err(e) => {
                st.msg = format!("{}：{e}", tr("读取拼装失败"));
            }
        }
    }

    fn assembly_export(&mut self, st: &mut AssemblyPanelState, pdf: bool) {
        let deck = self
            .local
            .as_ref()
            .and_then(|local| local.module_assembly_deck(&st.selected));
        let bytes = match deck {
            Some(Ok(bytes)) => bytes,
            Some(Err(e)) => {
                st.msg = format!("{}：{e}", tr("导出失败"));
                return;
            }
            None => {
                st.msg = tr("拼装不存在").to_string();
                return;
            }
        };
        let stem = st
            .detail
            .as_ref()
            .and_then(|d| d.get("assembly"))
            .map(|a| s(a, "name"))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| tr("拼装").to_string());
        if pdf {
            self.export_canon_bytes_pdf(bytes, &stem, None);
        } else {
            self.export_canon_bytes_pptx(&bytes, &stem);
        }
    }

    pub(super) fn assemblies_ui(
        &mut self,
        ui: &mut egui::Ui,
        mut st: AssemblyPanelState,
    ) -> Option<Overlay> {
        if !st.loaded {
            self.assembly_reload(&mut st);
        }
        let mut open = true;
        let mut close = false;
        let mut act: Option<AsmAct> = None;
        egui::Window::new(tr("拼装"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([620.0, 430.0])
            .show(ui.ctx(), |ui| {
                ui.horizontal_top(|ui| {
                    // The assembly list.
                    ui.vertical(|ui| {
                        ui.set_width(190.0);
                        if st.assemblies.is_empty() {
                            ui.label(tr("暂无拼装"));
                            ui.label(tr(
                                "在 #31 选中页面后，右键「存为拼装」新建拼装",
                            ));
                        }
                        for asm in &st.assemblies {
                            let id = s(asm, "id");
                            let name = s(asm, "name");
                            let count = asm
                                .get("page_count")
                                .and_then(Value::as_i64)
                                .unwrap_or(0);
                            let text = format!("{name} · {count} {}", tr("页"));
                            if ui
                                .selectable_label(st.selected == id, text)
                                .clicked()
                            {
                                act = Some(AsmAct::Select(id));
                            }
                        }
                    });
                    ui.separator();
                    // The selected assembly in full.
                    ui.vertical(|ui| {
                        ui.set_width(390.0);
                        let Some(detail) = &st.detail else {
                            ui.label(tr("选择左侧拼装查看"));
                            return;
                        };
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut st.rename_buf)
                                    .desired_width(220.0),
                            );
                            if ui.button(tr("改名")).clicked() {
                                act = Some(AsmAct::Rename);
                            }
                        });
                        ui.add_space(6.0);
                        let pages: Vec<Value> = detail
                            .get("pages")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        egui::ScrollArea::vertical()
                            .id_salt("assembly-pages")
                            .max_height(210.0)
                            .show(ui, |ui| {
                                for (i, page) in pages.iter().enumerate() {
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add_enabled(
                                                i > 0,
                                                egui::Button::new("↑"),
                                            )
                                            .clicked()
                                        {
                                            act = Some(AsmAct::Move(i, -1));
                                        }
                                        if ui
                                            .add_enabled(
                                                i + 1 < pages.len(),
                                                egui::Button::new("↓"),
                                            )
                                            .clicked()
                                        {
                                            act = Some(AsmAct::Move(i, 1));
                                        }
                                        let title = s(page, "title");
                                        let title = if title.is_empty() {
                                            s(page, "page_id")
                                        } else {
                                            title
                                        };
                                        ui.label(format!("{}. {title}", i + 1));
                                    });
                                }
                            });
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.button(tr("导出 PPTX")).clicked() {
                                act = Some(AsmAct::ExportPptx);
                            }
                            if ui.button(tr("导出 PDF")).clicked() {
                                act = Some(AsmAct::ExportPdf);
                            }
                        });
                        ui.add_space(8.0);
                        if st.confirm_delete {
                            ui.horizontal(|ui| {
                                ui.label(tr("只删拼装本身，不删页面"));
                                if ui.button(tr("确认删除")).clicked() {
                                    act = Some(AsmAct::Delete);
                                }
                                if ui.button(tr("取消")).clicked() {
                                    st.confirm_delete = false;
                                }
                            });
                        } else if ui.button(tr("删除拼装")).clicked() {
                            st.confirm_delete = true;
                        }
                    });
                });
                if !st.msg.is_empty() {
                    ui.add_space(6.0);
                    ui.label(&st.msg);
                }
            });
        match act {
            Some(AsmAct::Select(id)) => {
                st.selected = id;
                st.confirm_delete = false;
                st.msg.clear();
                self.assembly_load_detail(&mut st);
            }
            Some(AsmAct::Rename) => {
                let name = st.rename_buf.trim().to_string();
                if !name.is_empty() {
                    let path =
                        format!("/v1/module-assemblies/{}/rename", st.selected);
                    match self.call_work("POST", &path, Some(json!({ "name": name }))) {
                        Ok(_) => {
                            st.msg = tr("已改名").to_string();
                            self.assembly_reload(&mut st);
                        }
                        Err(e) => st.msg = format!("{}：{e}", tr("改名失败")),
                    }
                }
            }
            Some(AsmAct::Move(idx, delta)) => {
                let mut ids: Vec<String> = st
                    .detail
                    .as_ref()
                    .and_then(|d| d.get("pages"))
                    .and_then(Value::as_array)
                    .map(|pages| {
                        pages.iter().map(|p| s(p, "page_id")).collect()
                    })
                    .unwrap_or_default();
                let target = idx as i32 + delta;
                if target >= 0 && (target as usize) < ids.len() {
                    ids.swap(idx, target as usize);
                    let path = format!(
                        "/v1/module-assemblies/{}/reorder",
                        st.selected
                    );
                    match self.call_work(
                        "POST",
                        &path,
                        Some(json!({ "page_ids": ids })),
                    ) {
                        Ok(resp) => st.detail = Some(resp),
                        Err(e) => {
                            st.msg = format!("{}：{e}", tr("排序失败"))
                        }
                    }
                }
            }
            Some(AsmAct::ExportPptx) => self.assembly_export(&mut st, false),
            Some(AsmAct::ExportPdf) => self.assembly_export(&mut st, true),
            Some(AsmAct::Delete) => {
                let path =
                    format!("/v1/module-assemblies/{}/delete", st.selected);
                match self.call_work("POST", &path, Some(json!({}))) {
                    Ok(_) => {
                        st.selected.clear();
                        st.detail = None;
                        st.confirm_delete = false;
                        st.msg = tr("已删除拼装").to_string();
                        self.assembly_reload(&mut st);
                    }
                    Err(e) => st.msg = format!("{}：{e}", tr("删除失败")),
                }
            }
            None => {}
        }
        if !open || close {
            None
        } else {
            Some(Overlay::Assemblies(st))
        }
    }
}
