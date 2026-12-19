//! Page revision history panel (line B1c, 2026-12-19;
//! provenance: 我方新增 — the original product has no
//! per-page revision record; the ledger itself is line
//! B1's core layer, `module_page_revisions`).
//!
//! This face is the viewing half of that ledger, opened
//! from a #31 page card's right-click 「修订历史…」:
//!
//! * the revision list — number, recorded time, source
//!   and content hash per row, newest first, with the
//!   standing state badged （当前 / 待发布 / 历史）;
//! * 查看 — one revision in full: its snapshot's title,
//!   description and speaker notes beside the hash and
//!   the three content fingerprints;
//! * 恢复 — a history (or pending) revision's snapshot
//!   becomes the page's standing state again. The core
//!   records the restore as a NEW revision, so the
//!   history only ever grows and a restore is itself
//!   undoable by restoring the state it replaced;
//! * 待发布生效 — the pending-publish revision, when one
//!   stands, gets its explicit publish seat here:
//!   applying it by hand is the act the publish gate was
//!   waiting for (the core's restore-of-pending seat:
//!   the pending snapshot becomes current as a new
//!   revision). Formalize / index publish keep
//!   applying pending revisions on their own, unchanged.
//!
//! The panel is an overlay in the assemblies panel's
//! form (standard modal, shared buttons and badges,
//! radius 6 / chip radius 4 from the shared kit — no
//! hand-rolled geometry), and its one return seat sits
//! at the footer's right end, the bottom-bar-right
//! convention every face follows. All reads and writes
//! ride the local dispatch routes
//! (`/v1/module-pages/{page_id}/revisions…`), which are
//! a thin adapter over the core ledger — this module
//! owns no table and no second copy of the truth.

use super::*;

/// What the panel's buttons asked for this frame; the
/// calls run after the window's closure lets go of the
/// state borrow (the assemblies panel's discipline).
enum RevAct {
    Select(String),
    Restore(String),
    Publish(String),
    Close,
}

/// One armed confirmation over the panel: restoring a
/// named revision, or publishing the pending one. The
/// revision number rides along so the dialog can name
/// exactly what will take effect.
#[derive(Clone)]
enum RevConfirm {
    Restore { revision_id: String, revision_no: i64 },
    Publish { revision_id: String, revision_no: i64 },
}

pub(super) struct PageRevisionsState {
    /// The page entity whose ledger this is.
    page_id: String,
    /// The page's title as the opening card presented
    /// it — the panel header's subtitle. A snapshot
    /// only: restores reload the list, and the face
    /// behind reloads on close when anything changed.
    page_title: String,
    /// The module whose #31 face opened the panel, so
    /// closing after a restore / publish reloads that
    /// face instead of leaving it presenting the state
    /// the restore replaced. Empty when opened without
    /// a unit context.
    unit_id: String,
    loaded: bool,
    revisions: Vec<Value>,
    selected: String,
    detail: Option<Value>,
    confirm: Option<RevConfirm>,
    /// A restore or publish landed while the panel was
    /// open: the face behind must reload on close.
    changed: bool,
    msg: String,
    modal_size: egui::Vec2,
}

impl PageRevisionsState {
    fn new(page_id: String, page_title: String, unit_id: String) -> Self {
        Self {
            page_id,
            page_title,
            unit_id,
            loaded: false,
            revisions: Vec::new(),
            selected: String::new(),
            detail: None,
            confirm: None,
            changed: false,
            msg: String::new(),
            modal_size: egui::vec2(680.0, 440.0),
        }
    }

    /// Whether a confirmation modal stands over the
    /// panel — the overlay Esc chain reads it (main.rs):
    /// while the modal is up, Esc belongs to the modal,
    /// not to the panel — one press, one layer.
    pub(super) fn confirm_open(&self) -> bool {
        self.confirm.is_some()
    }

    /// The unit face to reload when the panel closes
    /// after a restore / publish changed what it
    /// presents — read by the overlay Esc chain, whose
    /// pop bypasses the panel's own close path.
    pub(super) fn close_reload_unit(&self) -> Option<String> {
        (self.changed && !self.unit_id.is_empty())
            .then(|| self.unit_id.clone())
    }

    fn pending_revision(&self) -> Option<&Value> {
        self.revisions
            .iter()
            .find(|r| s(r, "status") == "pending_publish")
    }
}

/// The standing state's badge: label and tone from the
/// shared badge kit. An unrecognized status (a newer
/// core's vocabulary) shows as-is in the neutral tone
/// rather than leaking a wrong label.
fn status_badge(ui: &mut egui::Ui, status: &str) {
    match status {
        "current" => badge(ui, tr("当前"), BadgeTone::Ok),
        "pending_publish" => badge(ui, tr("待发布"), BadgeTone::Warn),
        "history" => badge(ui, tr("历史"), BadgeTone::Neutral),
        other => badge(ui, other, BadgeTone::Neutral),
    }
}

/// What produced a revision, in the face's words. The
/// core's source vocabulary is open (a caller may name
/// its own); known sources translate, unknown ones show
/// as recorded — the ledger's own word, never a guess.
fn source_label(source: &str) -> String {
    match source {
        "baseline" => tr("初始状态").to_string(),
        "edit" => tr("编辑").to_string(),
        "editor_deck" => tr("编辑器保存").to_string(),
        "metadata" => tr("页面信息").to_string(),
        "notes" => tr("讲稿").to_string(),
        "media_compress" => tr("媒体压缩").to_string(),
        "pending" => tr("待发布保存").to_string(),
        "fork" => tr("分叉").to_string(),
        "restore" => tr("恢复").to_string(),
        "publish" => tr("发布生效").to_string(),
        other => other.to_string(),
    }
}

/// The hash as the list shows it: the first twelve
/// characters, enough to tell two states apart at a
/// glance; the detail pane carries the full value. An
/// empty hash (record-less stock) reads as a dash.
fn short_hash(hash: &str) -> String {
    if hash.is_empty() {
        return "—".to_string();
    }
    hash.chars().take(12).collect()
}

impl App {
    pub(super) fn open_page_revisions(
        &mut self,
        page_id: String,
        page_title: String,
        unit_id: String,
    ) {
        self.overlays.push(Overlay::PageRevisions(
            PageRevisionsState::new(page_id, page_title, unit_id),
        ));
    }

    fn revisions_reload(&mut self, st: &mut PageRevisionsState) {
        st.loaded = true;
        let path = format!("/v1/module-pages/{}/revisions", st.page_id);
        match self.call_work("GET", &path, None) {
            Ok(resp) => {
                st.revisions = resp
                    .get("revisions")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
            }
            Err(e) => {
                st.msg = format!("{}：{e}", tr("读取修订历史失败"));
                return;
            }
        }
        // Keep the selection standing when it still
        // exists (a restore reloads under the user's
        // eye); otherwise land on the current revision,
        // the state the page presents now.
        if !st.revisions.iter().any(|r| s(r, "id") == st.selected) {
            st.selected = st
                .revisions
                .iter()
                .find(|r| s(r, "status") == "current")
                .or_else(|| st.revisions.first())
                .map(|r| s(r, "id"))
                .unwrap_or_default();
        }
        self.revision_load_detail(st);
    }

    fn revision_load_detail(&mut self, st: &mut PageRevisionsState) {
        st.detail = None;
        if st.selected.is_empty() {
            return;
        }
        let path = format!(
            "/v1/module-pages/{}/revisions/{}",
            st.page_id, st.selected
        );
        match self.call_work("GET", &path, None) {
            Ok(resp) => {
                st.detail = resp.get("revision").cloned();
            }
            Err(e) => {
                st.msg = format!("{}：{e}", tr("读取修订失败"));
            }
        }
    }

    /// Restore one revision (or publish the pending
    /// one — the same core seat, told apart by the
    /// route's own pending gate). On success the list
    /// reloads with
    /// the new current revision selected, so the panel
    /// shows the state that just took effect.
    fn revision_apply(
        &mut self,
        st: &mut PageRevisionsState,
        revision_id: &str,
        publish: bool,
    ) {
        let path = if publish {
            format!(
                "/v1/module-pages/{}/revisions/{}/publish",
                st.page_id, revision_id
            )
        } else {
            format!(
                "/v1/module-pages/{}/revisions/{}/restore",
                st.page_id, revision_id
            )
        };
        match self.call_work("POST", &path, Some(json!({}))) {
            Ok(resp) => {
                st.changed = true;
                st.confirm = None;
                let revision = resp.get("revision").cloned().unwrap_or_default();
                let no = i(&revision, "revision_no");
                st.msg = if publish {
                    format!("{} · #{}", tr("待发布修订已发布生效"), no)
                } else {
                    format!("{} · #{}", tr("已恢复为新修订"), no)
                };
                st.selected = s(&revision, "id");
                self.revisions_reload(st);
            }
            Err(e) => {
                st.confirm = None;
                st.msg = if publish {
                    format!("{}：{e}", tr("发布生效失败"))
                } else {
                    format!("{}：{e}", tr("恢复失败"))
                };
            }
        }
    }

    pub(super) fn page_revisions_ui(
        &mut self,
        ui: &mut egui::Ui,
        mut st: PageRevisionsState,
    ) -> Option<Overlay> {
        if !st.loaded {
            self.revisions_reload(&mut st);
        }
        let mut close = false;
        let mut act: Option<RevAct> = None;
        let confirm_was_open = st.confirm_open();
        let mut modal_size = st.modal_size;
        let subtitle = if st.page_title.is_empty() {
            st.page_id.clone()
        } else {
            st.page_title.clone()
        };
        let dialog = crate::modal_kit::show(
            ui.ctx(),
            crate::modal_kit::ModalSpec::new(
                egui::Id::new("page-revisions"),
                tr("修订历史"),
                ChromeIcon::History,
            )
            .subtitle(&subtitle)
            .resizable(&mut modal_size),
            |ui| {
                // The pending seat stands above the list
                // whenever a pending revision exists: it
                // is the one state not yet presenting,
                // and its publish entry must not hide
                // behind selecting the right row first.
                if let Some(pending) = st.pending_revision().cloned() {
                    ui.horizontal(|ui| {
                        badge(ui, tr("待发布"), BadgeTone::Warn);
                        ui.label(format!(
                            "#{} · {} · {}",
                            i(&pending, "revision_no"),
                            fmt_time(i(&pending, "created_ms")),
                            source_label(&s(&pending, "source")),
                        ));
                        if q_primary_button(ui, tr("发布生效")).clicked() {
                            st.confirm = Some(RevConfirm::Publish {
                                revision_id: s(&pending, "id"),
                                revision_no: i(&pending, "revision_no"),
                            });
                        }
                    });
                    ui.label(title_note_text(tr(
                        "待发布修订尚未生效：所有引用仍呈现当前状态，发布后才替换。",
                    )));
                    dashed_rule(ui);
                }
                ui.horizontal_top(|ui| {
                    // The revision list: number, time,
                    // source and hash per row.
                    ui.vertical(|ui| {
                        ui.set_width(300.0);
                        if st.revisions.is_empty() {
                            empty_note(ui, tr("暂无修订记录"));
                        }
                        egui::ScrollArea::vertical()
                            .id_salt("page-revision-list")
                            .max_height(300.0)
                            .show(ui, |ui| {
                                for revision in &st.revisions {
                                    let id = s(revision, "id");
                                    let snapshot = revision
                                        .get("snapshot")
                                        .cloned()
                                        .unwrap_or_default();
                                    let text = format!(
                                        "#{} · {} · {} · {}",
                                        i(revision, "revision_no"),
                                        fmt_time(i(revision, "created_ms")),
                                        source_label(&s(revision, "source")),
                                        short_hash(&s(&snapshot, "content_hash")),
                                    );
                                    ui.horizontal(|ui| {
                                        if ui
                                            .selectable_label(
                                                st.selected == id,
                                                text,
                                            )
                                            .clicked()
                                        {
                                            act = Some(RevAct::Select(id));
                                        }
                                        status_badge(
                                            ui,
                                            &s(revision, "status"),
                                        );
                                    });
                                }
                            });
                    });
                    ui.separator();
                    // The selected revision in full （查看）.
                    ui.vertical(|ui| {
                        ui.set_width(330.0);
                        let Some(detail) = &st.detail else {
                            empty_note(ui, tr("选择左侧修订查看"));
                            return;
                        };
                        let snapshot = detail
                            .get("snapshot")
                            .cloned()
                            .unwrap_or_default();
                        ui.horizontal(|ui| {
                            ui.label(section_title_text(format!(
                                "#{}",
                                i(detail, "revision_no")
                            )));
                            status_badge(ui, &s(detail, "status"));
                        });
                        ui.label(format!(
                            "{} · {}",
                            fmt_time(i(detail, "created_ms")),
                            source_label(&s(detail, "source")),
                        ));
                        if let Some(from) = detail
                            .get("restored_from_revision_id")
                            .and_then(Value::as_str)
                            .filter(|v| !v.is_empty())
                        {
                            let from_no = st
                                .revisions
                                .iter()
                                .find(|r| s(r, "id") == from)
                                .map(|r| i(r, "revision_no"));
                            match from_no {
                                Some(no) => ui.label(format!(
                                    "{} #{}",
                                    tr("由恢复修订生成，源自"),
                                    no
                                )),
                                None => ui.label(tr("由恢复修订生成")),
                            };
                        }
                        dashed_rule(ui);
                        let title = s(&snapshot, "title");
                        ui.label(mini_title_text(if title.is_empty() {
                            tr("（无标题）").to_string()
                        } else {
                            title
                        }));
                        let description = s(&snapshot, "description");
                        if !description.is_empty() {
                            ui.add(
                                egui::Label::new(description).wrap(),
                            );
                        }
                        let notes = s(&snapshot, "notes_text");
                        if !notes.is_empty() {
                            ui.add_space(4.0);
                            ui.label(title_note_text(tr("讲稿")));
                            egui::ScrollArea::vertical()
                                .id_salt("page-revision-notes")
                                .max_height(90.0)
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(notes).wrap(),
                                    );
                                });
                        }
                        ui.add_space(6.0);
                        for (label, key) in [
                            (tr("内容哈希"), "content_hash"),
                            (tr("指纹"), "fingerprint"),
                            (tr("文本指纹"), "text_fp"),
                            (tr("宽松指纹"), "loose_fp"),
                        ] {
                            let value = s(&snapshot, key);
                            ui.label(
                                egui::RichText::new(format!(
                                    "{label} {}",
                                    if value.is_empty() {
                                        "—".to_string()
                                    } else {
                                        value
                                    }
                                ))
                                .size(11.5)
                                .color(palette_color(TEXT_WEAK)),
                            );
                        }
                        ui.add_space(8.0);
                        // Restore stands for every state
                        // but the current one: restoring
                        // the standing state would record
                        // a revision that changes nothing.
                        // The pending revision's own seat
                        // is 发布生效 above; restoring it
                        // here would be the same act under
                        // the wrong name, so it stands
                        // disabled with the reason beside
                        // it.
                        let status = s(detail, "status");
                        let detail_id = s(detail, "id");
                        let detail_no = i(detail, "revision_no");
                        ui.horizontal(|ui| {
                            let can_restore = status == "history";
                            if btn_default_enabled(
                                ui,
                                can_restore,
                                tr("恢复此修订"),
                            )
                            .clicked()
                            {
                                st.confirm = Some(RevConfirm::Restore {
                                    revision_id: detail_id.clone(),
                                    revision_no: detail_no,
                                });
                            }
                            if status == "current" {
                                ui.label(title_note_text(tr(
                                    "当前状态，无需恢复",
                                )));
                            } else if status == "pending_publish" {
                                ui.label(title_note_text(tr(
                                    "待发布修订请用上方「发布生效」",
                                )));
                            }
                        });
                        if can_restore_hint(status.as_str()) {
                            ui.label(title_note_text(tr(
                                "恢复会生成一条新修订，原历史保留不动。",
                            )));
                        }
                    });
                });
                if !st.msg.is_empty() {
                    ui.add_space(6.0);
                    ui.label(&st.msg);
                }
                // The footer's one return seat, at the
                // right end — the bottom-bar-right
                // convention; the panel carries no second
                // back entry in its body.
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if btn_default(ui, tr("返回")).clicked() {
                                act = Some(RevAct::Close);
                            }
                        },
                    );
                });
            },
        );
        st.modal_size = modal_size;
        if dialog.should_close() && !confirm_was_open {
            close = true;
        }
        // The armed confirmation, through the standard
        // dialog. Restore is not destructive (the ledger
        // only grows), so neither form wears the danger
        // variant; both name the revision number that
        // will take effect and what happens to the
        // standing state.
        if let Some(confirm) = st.confirm.clone() {
            let (title, body, label) = match confirm {
                RevConfirm::Restore { revision_no, .. } => (
                    format!("{} #{}？", tr("恢复修订"), revision_no),
                    tr("该修订的内容将成为页面的当前状态，并记录为一条新修订；现有历史全部保留，可再恢复回来。")
                        .to_string(),
                    tr("恢复"),
                ),
                RevConfirm::Publish { revision_no, .. } => (
                    format!("{} #{}？", tr("发布待发布修订"), revision_no),
                    tr("待发布修订将立即生效：所有引用该页面的版本都呈现新内容，并记录为一条新修订。")
                        .to_string(),
                    tr("发布生效"),
                ),
            };
            match crate::modal_kit::confirm(
                ui.ctx(),
                egui::Id::new("page-revision-confirm"),
                crate::modal_kit::ConfirmSpec::new(&title, &body, label),
            ) {
                crate::modal_kit::ConfirmOutcome::Confirmed => {
                    act = Some(match &confirm {
                        RevConfirm::Restore { revision_id, .. } => {
                            RevAct::Restore(revision_id.clone())
                        }
                        RevConfirm::Publish { revision_id, .. } => {
                            RevAct::Publish(revision_id.clone())
                        }
                    });
                }
                crate::modal_kit::ConfirmOutcome::Cancelled => {
                    st.confirm = None;
                }
                _ => {}
            }
        }
        match act {
            Some(RevAct::Select(id)) => {
                st.selected = id;
                st.msg.clear();
                self.revision_load_detail(&mut st);
            }
            Some(RevAct::Restore(id)) => {
                self.revision_apply(&mut st, &id, false);
            }
            Some(RevAct::Publish(id)) => {
                self.revision_apply(&mut st, &id, true);
            }
            Some(RevAct::Close) => {
                close = true;
            }
            None => {}
        }
        if close {
            // A restore / publish changed what the face
            // behind presents; reload it now rather than
            // leaving the replaced state on the wall.
            if st.changed && !st.unit_id.is_empty() {
                let unit_id = st.unit_id.clone();
                self.reload_unit_detail(&unit_id);
            }
            None
        } else {
            Some(Overlay::PageRevisions(st))
        }
    }
}

/// Whether the restore hint line stands under the
/// detail pane: only where restoring is actually
/// offered.
fn can_restore_hint(status: &str) -> bool {
    status == "history"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_hash_truncates_and_dashes_empty() {
        assert_eq!(short_hash(""), "—");
        assert_eq!(short_hash("abc"), "abc");
        assert_eq!(
            short_hash("0123456789abcdef0123"),
            "0123456789ab"
        );
    }

    #[test]
    fn source_label_keeps_unknown_sources_as_recorded() {
        // Known sources translate through tr (the source
        // string itself in the zh catalog); a caller-named
        // source the face does not know shows verbatim.
        assert_eq!(source_label("restore"), tr("恢复"));
        assert_eq!(source_label("custom_source"), "custom_source");
    }
}
