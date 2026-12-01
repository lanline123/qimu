//! The converged view for content blocks — the 内容块视图
//! 31.1 on the unit chain (user ruling 2026-11-30; renumber
//! 2026-12-01: it is NOT the 普通视图 104): a 演示详情
//! (10.1)-family page frame — page rail with the wall's
//! long-press drag reorder,
//! the full-size stage, the standard notes box — with the
//! DeckCraft editor's right detail block (the task pane,
//! `hosted_show::NormalEditCore`) embedded whole at the right.
//! It replaces the embedded-editor face
//! (`EmbeddedEditor`, retained in hosted_show.rs): edits in
//! the pane land on a live session document and leave ONLY
//! through this view's two explicit saves — overwrite
//! (governed: draft rows in place; a published version's edits
//! land on its working draft) or save-as (the existing
//! units/publish channel, §8 bump rule). Closing with unsaved
//! edits asks first; nothing is silently discarded any more.
//! Design: ~/workspace/qimu-normaledit/DESIGN.md.

use super::*;

/// One open unit normal view. Carried in the unit view
/// slot (`App::view_slots.unit`, view slots phase 4 — the
/// App::embedded_normal field it used to live in is
/// retired): the shell badge, the deck bar's activation
/// scope and the slot body's render all key on the slot
/// exactly as they did on the field.
pub(super) struct UnitNormalState {
    /// The page this view was opened from (view slots
    /// phase 4): the slot renders only while this page is
    /// the current page — the seq_thumbs home discipline.
    /// A separate slot from the normal view's (ruling
    /// 2026-12-01 00:29): neither view closes the other.
    pub(super) home: Page,
    pub(super) unit_id: String,
    pub(super) title: String,
    /// The version the view opened on — and, after a save, the
    /// version the save landed on (save-as re-bases onto the
    /// new version; overwrite on a published version re-bases
    /// onto its working draft).
    pub(super) version_id: String,
    pub(super) semver: String,
    /// normal | draft | working | recalled | rejected, as the
    /// version payload carried it (empty reads as normal).
    pub(super) status: String,
    pub(super) rendition_id: String,
    /// One-page opening (a single page picked in version
    /// management): the session holds one slide, so a whole-
    /// deck save would destroy the other pages — both saves
    /// are disabled with the reason shown (DESIGN §4).
    pub(super) single_page: bool,
    pub(super) core: hosted_show::NormalEditCore,
    /// Display order over the session's slides:
    /// `order[display] = session index`. The rail drag moves
    /// this; saves bake it into the fragment.
    pub(super) order: Vec<usize>,
    /// The selected DISPLAY index.
    pub(super) selected: usize,
    pub(super) rail_w: f32,
    /// The notes box's height (its top edge is a drag divider)
    /// — the 普通视图 (104) caliber, kept as-is: the detail block's
    /// notes-area height / hideability has a pending user
    /// confirmation (DESIGN §7) and is not decided here.
    pub(super) notes_h: f32,
    /// Per-SESSION-slide page titles from the version payload.
    pub(super) titles: Vec<String>,
    /// Per-SESSION-slide speaker scripts: the notes box edits
    /// here; a save re-applies them onto the exported fragment
    /// (the fragment is the only payload — no separate scripts
    /// PUT, so notes and content can never double-write).
    pub(super) scripts: Vec<String>,
    pub(super) scripts_base: Vec<String>,
    /// The open notes editor's buffer (the 105/104 box
    /// shape): commits LOCALLY into `scripts` on focus loss,
    /// page switch or reorder; dropped on Esc (the close path
    /// cancels it first — see close_embedded_normal).
    pub(super) note_edit: Option<String>,
    /// The DISPLAY index `note_edit` belongs to.
    pub(super) note_edit_page: usize,
    pub(super) note_edit_focus: bool,
    pub(super) page_press: Option<PagePress>,
    pub(super) page_drag: Option<usize>,
    /// Live stage preview of the edited document (a debounced
    /// re-render from the session bytes while dirty, the page
    /// editor preview's thread + channel shape): the session
    /// index it shows, and the in-flight render, if any.
    pub(super) preview: Option<(usize, egui::TextureHandle)>,
    pub(super) preview_rx:
        Option<std::sync::mpsc::Receiver<(usize, egui::ColorImage)>>,
    /// When the current dirty episode was first seen (the
    /// settle timer for the preview re-render).
    pub(super) dirty_since: Option<f64>,
    /// Save-as panel: bump segment (0 major / 1 minor /
    /// 2 patch — the page editor's §8 set) and the note.
    pub(super) save_as_open: bool,
    pub(super) bump: usize,
    pub(super) save_note: String,
    /// Close guard (set by close_embedded_normal): the view
    /// renders the unsaved-edits confirm strip; a save from
    /// the strip closes the view when it succeeds.
    pub(super) close_confirm: bool,
    pub(super) close_after_save: bool,
    /// Set by the confirm strip （放弃 / 保存并关闭）: the
    /// render host (the unit slot body below) drops the
    /// state right after putting it back — the view cannot
    /// drop itself mid-render, since the host holds it
    /// outside `self` then.
    pub(super) close_request: bool,
}

impl UnitNormalState {
    /// Anything a save would carry: pane edits on the session
    /// document, a rail reorder, or notes edits.
    pub(super) fn view_dirty(&self) -> bool {
        self.core.is_dirty()
            || self.order.iter().enumerate().any(|(d, &s)| d != s)
            || self.scripts != self.scripts_base
    }

    pub(super) fn version_chip(&self) -> String {
        match self.status.as_str() {
            "working" => "未定号草稿".to_string(),
            "draft" => format!("草稿 v{}", self.semver),
            "recalled" => format!("已回收 v{}", self.semver),
            "rejected" => format!("未通过 v{}", self.semver),
            _ => format!("v{}", self.semver),
        }
    }
}

/// Commit the open notes editor's buffer into the scripts
/// array (local commit — the save channels carry it from
/// there). A no-op when no editor is open.
pub(super) fn normal_commit_note(st: &mut UnitNormalState) {
    let Some(text) = st.note_edit.take() else {
        return;
    };
    let Some(&session_idx) = st.order.get(st.note_edit_page) else {
        return;
    };
    if st.scripts.len() <= session_idx {
        st.scripts.resize(session_idx + 1, String::new());
    }
    st.scripts[session_idx] = text;
}

/// Move one rail entry (the 104 rail's drop semantics on the
/// display order): remove at `from`, insert at the deck drag
/// target; the selection follows the moved page.
pub(super) fn normal_move_page(st: &mut UnitNormalState, from: usize, target_insert: usize) {
    if from >= st.order.len() {
        return;
    }
    let page = st.order.remove(from);
    let mut at = target_insert;
    if at > from {
        at -= 1;
    }
    at = at.min(st.order.len());
    st.order.insert(at, page);
    st.selected = at;
}

/// The fragment a save ships: the session document exported
/// to PPTX, re-assembled in display order when the rail was
/// reordered, with the view's scripts re-applied per slot
/// (the load path's set_notes_text, run in reverse). When
/// nothing but the document itself changed, the exported
/// bytes pass through untouched — no gratuitous round-trip.
fn normal_payload_bytes(st: &UnitNormalState) -> Result<Vec<u8>, String> {
    let raw = st.core.export_bytes()?;
    let identity = st.order.iter().enumerate().all(|(d, &s)| d == s);
    if identity && st.scripts == st.scripts_base {
        return Ok(raw);
    }
    let mut pkg = qimu_core::pptx::Package::load(&raw)
        .map_err(|e| format!("编辑结果读取失败：{e}"))?;
    if !identity {
        let singles =
            qimu_core::pptx::split(&pkg).map_err(|e| format!("编辑结果拆页失败：{e}"))?;
        if singles.len() != st.order.len() {
            return Err("编辑后页数与视图不一致，无法保存".into());
        }
        let ordered: Vec<qimu_core::pptx::Package> =
            st.order.iter().map(|&si| singles[si].clone()).collect();
        pkg = qimu_core::assemble::assemble(&ordered)
            .map_err(|e| format!("编辑结果重组失败：{e}"))?;
    }
    // The assembled fragment carries each page's BASE script
    // (in display order after a reorder); re-apply only the
    // slots the notes box actually changed.
    for (slot, &si) in st.order.iter().enumerate() {
        let cur = st.scripts.get(si).map(String::as_str).unwrap_or("");
        let base = st.scripts_base.get(si).map(String::as_str).unwrap_or("");
        if cur != base {
            qimu_core::pptx::set_notes_text(&mut pkg, slot, cur);
        }
    }
    pkg.to_bytes()
        .map_err(|e| format!("编辑结果打包失败：{e}"))
}

/// The rendition row (form / lang / working draft) for the
/// view's rendition, from the unit detail payload — the one
/// read both save paths resolve through.
fn normal_rendition_row(detail: &Value, rendition_id: &str) -> Option<Value> {
    detail
        .get("renditions")
        .and_then(|r| r.as_array())?
        .iter()
        .find(|row| {
            row.get("rendition").map(|r| s(r, "id")).unwrap_or_default() == rendition_id
        })
        .cloned()
}

impl App {
    /// Post-save re-base: the saved bytes are the session's
    /// new truth — titles/scripts fold into the saved (display)
    /// order, the order resets to identity, the session
    /// reloads from exactly what landed, and the detail behind
    /// the view refreshes (save_page_edit's closing moves).
    /// Returns false when the session reload failed (the save
    /// itself landed; the caller appends the note to its
    /// message instead of masking it).
    fn normal_after_save(&mut self, st: &mut UnitNormalState, bytes: Vec<u8>) -> bool {
        let display_len = st.order.len();
        let titles: Vec<String> = st
            .order
            .iter()
            .map(|&si| st.titles.get(si).cloned().unwrap_or_default())
            .collect();
        let scripts: Vec<String> = st
            .order
            .iter()
            .map(|&si| st.scripts.get(si).cloned().unwrap_or_default())
            .collect();
        st.titles = titles;
        st.scripts = scripts.clone();
        st.scripts_base = scripts;
        st.order = (0..display_len).collect();
        st.note_edit = None;
        st.dirty_since = None;
        // The in-memory thumb/stage caches key on version id:
        // an overwrite keeps the id, so without this the view
        // (and the detail behind it) would go on showing the
        // pre-edit renders for the rest of the session. The
        // live preview texture is kept — it was rendered from
        // the very bytes that just landed.
        let vid = st.version_id.clone();
        self.thumbs.retain(|k, _| !k.starts_with(&format!("{vid}:")));
        self.stage_slides
            .retain(|k, _| !k.starts_with(&format!("stage:{vid}:")));
        let at = st.selected.min(display_len.saturating_sub(1));
        let name = st.title.clone();
        let reloaded = match st.core.reload(&name, &bytes, at) {
            Ok(()) => true,
            Err(e) => {
                self.msg = format!("已保存，但视图重载失败：{e}");
                false
            }
        };
        let uid = st.unit_id.clone();
        self.reload_unit_detail(&uid);
        self.changed(Change::Units);
        reloaded
    }

    /// 覆盖保存 (DESIGN §3.2): a draft / working version is
    /// replaced in place through the replace-content channel;
    /// a published version's edits land on its working draft
    /// (seeded on the spot — never a silent rewrite of closed
    /// history, and never over an existing working draft);
    /// recalled / rejected versions refuse and point at
    /// save-as. Returns true when the save landed.
    pub(super) fn normal_save_overwrite(&mut self, st: &mut UnitNormalState) -> bool {
        if st.single_page {
            self.msg = "单页视图不保存到版本，请从整块打开普通视图编辑".into();
            return false;
        }
        let target = if st.status == "draft" || st.status == "working" {
            st.version_id.clone()
        } else if st.status == "normal" || st.status.is_empty() {
            let detail = match self.call_work("GET", &format!("/v1/units/{}", st.unit_id), None)
            {
                Ok(d) => d,
                Err(e) => {
                    self.msg = format!("覆盖保存失败：{e}");
                    return false;
                }
            };
            let row = normal_rendition_row(&detail, &st.rendition_id);
            let has_working = row
                .as_ref()
                .and_then(|r| r.get("working"))
                .is_some_and(|w| w.is_object());
            if has_working {
                self.msg = "已有未定号草稿，请先在内容页处理草稿后再覆盖".into();
                return false;
            }
            match self.call_work(
                "POST",
                &format!("/v1/renditions/{}/seed-working", st.rendition_id),
                Some(json!({})),
            ) {
                Ok(resp) => {
                    let v = resp.get("version").cloned().unwrap_or(Value::Null);
                    let id = s(&v, "id");
                    if id.is_empty() {
                        self.msg = "建立未定号草稿失败".into();
                        return false;
                    }
                    id
                }
                Err(e) => {
                    self.msg = format!("覆盖保存失败：{e}");
                    return false;
                }
            }
        } else {
            self.msg = "已回收/未通过的版本不能覆盖，请另存为新版本".into();
            return false;
        };
        let bytes = match normal_payload_bytes(st) {
            Ok(b) => b,
            Err(e) => {
                self.msg = format!("覆盖保存失败：{e}");
                return false;
            }
        };
        let landed_on_draft = target != st.version_id;
        match self.call_work(
            "POST",
            &format!("/v1/versions/{target}/replace-content"),
            Some(json!({ "data_base64": b64e(&bytes) })),
        ) {
            Ok(resp) => {
                let v = resp.get("version").cloned().unwrap_or(Value::Null);
                st.version_id = target;
                let landed_status = s(&v, "status");
                if !landed_status.is_empty() {
                    st.status = landed_status;
                }
                st.semver = s(&v, "semver");
                if self.normal_after_save(st, bytes) {
                    self.msg = if landed_on_draft {
                        "已写入未定号草稿（发布后定号）".into()
                    } else {
                        "已覆盖保存到草稿".into()
                    };
                }
                true
            }
            Err(e) => {
                self.msg = format!("覆盖保存失败：{e}");
                false
            }
        }
    }

    /// 另存为新版本 (DESIGN §3.1): the existing units/publish
    /// channel — the edited fragment becomes a new numbered
    /// version under the §8 bump rule; the edited version
    /// itself is never mutated. The view re-bases onto the
    /// version the save landed on.
    pub(super) fn normal_save_as(&mut self, st: &mut UnitNormalState) -> bool {
        if st.single_page {
            self.msg = "单页视图不保存到版本，请从整块打开普通视图编辑".into();
            return false;
        }
        let bytes = match normal_payload_bytes(st) {
            Ok(b) => b,
            Err(e) => {
                self.msg = format!("另存失败：{e}");
                return false;
            }
        };
        let (mut form, mut lang) = ("标准".to_string(), "zh".to_string());
        if let Ok(detail) = self.call_work("GET", &format!("/v1/units/{}", st.unit_id), None) {
            if let Some(row) = normal_rendition_row(&detail, &st.rendition_id) {
                let rend = row.get("rendition").cloned().unwrap_or(Value::Null);
                if !s(&rend, "form").is_empty() {
                    form = s(&rend, "form");
                }
                if !s(&rend, "lang").is_empty() {
                    lang = s(&rend, "lang");
                }
            }
        }
        let bump = ["major", "minor", "patch"][st.bump.min(2)];
        match self.call_work(
            "POST",
            &format!("/v1/units/{}/publish", st.unit_id),
            Some(json!({
                "data_base64": b64e(&bytes),
                "form": form,
                "lang": lang,
                "bump": bump,
                "note": st.save_note,
            })),
        ) {
            Ok(resp) => {
                let v = resp.get("version").cloned().unwrap_or(resp);
                let id = s(&v, "id");
                if !id.is_empty() {
                    st.version_id = id;
                }
                if !s(&v, "semver").is_empty() {
                    st.semver = s(&v, "semver");
                }
                // The landed version's own status rules the
                // chip (publish governance may land it as a
                // draft); fall back to normal only when the
                // response carries none.
                let landed_status = s(&v, "status");
                st.status = if landed_status.is_empty() {
                    "normal".into()
                } else {
                    landed_status
                };
                st.save_as_open = false;
                let semver = st.semver.clone();
                if self.normal_after_save(st, bytes) {
                    self.msg = format!("已保存为新版本 v{semver}");
                }
                true
            }
            Err(e) => {
                self.msg = format!("另存失败：{e}");
                false
            }
        }
    }
}

impl App {
    /// One rail tile: the page's stored thumbnail fitted into
    /// a 16:9 frame, the constant 1.5px border (selection
    /// changes its color only — the site-wide card rule).
    fn normal_rail_tile(
        &mut self,
        ui: &mut egui::Ui,
        version_id: &str,
        session_idx: usize,
        width: f32,
        selected: bool,
    ) -> egui::Response {
        let h = width * 9.0 / 16.0;
        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(width, h), egui::Sense::click());
        ui.painter()
            .rect_filled(rect, 4.0, palette_color(HOVER_BG));
        if let Some(tex) = self.thumb(version_id, session_idx) {
            let ts = tex.size_vec2();
            if ts.x > 0.0 && ts.y > 0.0 {
                let scale = (rect.width() / ts.x).min(rect.height() / ts.y);
                let draw = egui::Rect::from_center_size(rect.center(), ts * scale);
                ui.painter().image(
                    tex.id(),
                    draw,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
        }
        let color = if selected {
            ACCENT
        } else {
            palette_color(FIELD_BORDER)
        };
        ui.painter().rect_stroke(
            rect,
            4.0,
            egui::Stroke::new(1.5, color),
            egui::StrokeKind::Middle,
        );
        resp
    }

    /// The unit slot's body: covers its home page's body
    /// while open (the workspace dispatch checks unit_here
    /// first, the seq_thumbs pattern). A Light above it
    /// renders instead of the view, the seq_thumbs_body
    /// hosting verbatim. The render hosting is the 31
    /// detail body's own (the panel frame, the full-size
    /// child Ui), moved here with the slot — the view no
    /// longer renders inside 31, so an opening from any
    /// entry (a 20.1 single entry included) lands on a body
    /// that actually draws it: the embedded_normal orphan
    /// (state set, rendered only inside the detail) is
    /// retired with the field.
    pub(super) fn unit_slot_body(&mut self, ui: &mut egui::Ui) {
        if let Some(light_pos) = self
            .overlays
            .iter()
            .rposition(|o| matches!(o, Overlay::Light(_)))
        {
            let modal_above = light_pos + 1 < self.overlays.len();
            if let Overlay::Light(light) = self.overlays.remove(light_pos) {
                let next = ui
                    .add_enabled_ui(!modal_above, |ui| self.light_ui(ui, light))
                    .inner;
                if let Some(back) = next {
                    let at = light_pos.min(self.overlays.len());
                    self.overlays.insert(at, back);
                }
            }
            return;
        }
        let Some(mut state) = self.view_slots.unit.take() else {
            return;
        };
        page_side_frame().show(ui, |ui| {
            egui::Frame::new()
                .fill(palette_color(PANEL_BG))
                .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                .corner_radius(8)
                .show(ui, |ui| {
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), ui.available_height()),
                        egui::Sense::hover(),
                    );
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                    self.unit_normal_ui(&mut child, &mut state);
                });
        });
        self.view_slots.unit = Some(state);
        // The view asked to close from inside its own
        // render (the unsaved-edits strip's 放弃 /
        // save-and-close): it cannot drop itself while the
        // host holds it outside `self`, so the drop lands
        // here, right after the put-back.
        if self
            .view_slots
            .unit
            .as_ref()
            .is_some_and(|st| st.close_request)
        {
            self.discard_embedded_normal();
            self.msg = "已返回内容页".into();
        }
    }

    /// The view itself, rendered by the unit slot body
    /// while its slot is open on its home page.
    /// Layout (DESIGN §2): title row, save row, pane switcher,
    /// then the body — the embedded detail pane docked right,
    /// the 104 rail + splitter at the left, the stage and the
    /// standard notes box in the middle column.
    pub(super) fn unit_normal_ui(&mut self, ui: &mut egui::Ui, st: &mut UnitNormalState) {
        // A finished live-preview render lands here.
        if let Some(rx) = &st.preview_rx {
            match rx.try_recv() {
                Ok((idx, img)) => {
                    let tex = ui.ctx().load_texture(
                        "unit-normal-preview",
                        img,
                        egui::TextureOptions::LINEAR,
                    );
                    st.preview = Some((idx, tex));
                    st.preview_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    st.preview_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let count = st.core.slide_count();
        if count == 0 || st.order.is_empty() {
            ui.label(
                egui::RichText::new("该版本暂无可查看的页面")
                    .color(palette_color(TEXT_WEAK)),
            );
            return;
        }
        st.selected = st.selected.min(st.order.len() - 1);
        let session_idx = st.order[st.selected];
        st.core.go_to(session_idx);
        // Paging keys are inert while a widget wants the
        // keyboard (the notes editor, a pane field): typing
        // arrows never flips the page under an edit. A flip
        // commits an open notes editor first (its buffer is
        // positional).
        if !ui.ctx().egui_wants_keyboard_input() {
            if ui.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                normal_commit_note(st);
                st.selected = st.selected.saturating_sub(1);
            }
            if ui.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                normal_commit_note(st);
                st.selected = (st.selected + 1).min(st.order.len() - 1);
            }
        }
        let session_idx = st.order[st.selected];
        // Live stage preview: while the document is dirty, a
        // settled re-render from the session bytes keeps the
        // stage honest before any save (the settle heuristic
        // is DESIGN §5's declared approximation).
        let now = ui.input(|i| i.time);
        if st.core.is_dirty() {
            if st.dirty_since.is_none() {
                st.dirty_since = Some(now);
            }
        } else {
            st.dirty_since = None;
        }
        if st.core.is_dirty()
            && st.preview_rx.is_none()
            && !ui.input(|i| i.pointer.primary_down())
            && st.dirty_since.is_some_and(|t| now - t > 0.9)
        {
            if let Ok(bytes) = st.core.export_bytes() {
                let (tx, rx) = std::sync::mpsc::channel();
                st.preview_rx = Some(rx);
                st.dirty_since = Some(now);
                let ctx = ui.ctx().clone();
                std::thread::spawn(move || {
                    let img = crate::local_render::render_stage_image(&bytes, session_idx, 1920)
                        .map(|(w, h, rgba)| {
                            egui::ColorImage::from_rgba_unmultiplied(
                                [w as usize, h as usize],
                                &rgba,
                            )
                        });
                    if let Some(img) = img {
                        let _ = tx.send((session_idx, img));
                    }
                    ctx.request_repaint();
                });
            }
        }
        // Title row: name + version chip + the unsaved mark.
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(st.title.as_str())
                    .strong()
                    .size(18.0)
                    .color(palette_color(TEXT_MAIN)),
            );
            ui.label(
                egui::RichText::new(st.version_chip())
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
            );
            if st.view_dirty() {
                ui.label(
                    egui::RichText::new("● 未保存")
                        .size(12.0)
                        .color(ACCENT),
                );
            }
        });
        ui.add_space(6.0);
        // The close guard's confirm strip.
        if st.close_confirm {
            let mut act: Option<&str> = None;
            egui::Frame::NONE
                .fill(palette_color(HOVER_BG))
                .corner_radius(8)
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.label("有未保存的编辑，关闭后将丢失。");
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if !st.single_page && ui.button("覆盖保存并关闭").clicked() {
                            act = Some("overwrite");
                        }
                        if !st.single_page && ui.button("另存为新版本…").clicked() {
                            act = Some("saveas");
                        }
                        if ui.button("放弃编辑并关闭").clicked() {
                            act = Some("discard");
                        }
                        if ui.button("继续编辑").clicked() {
                            act = Some("cancel");
                        }
                    });
                });
            match act {
                Some("overwrite") => {
                    if self.normal_save_overwrite(st) {
                        st.close_request = true;
                        return;
                    }
                }
                Some("saveas") => {
                    st.close_confirm = false;
                    st.close_after_save = true;
                    st.save_as_open = true;
                }
                Some("discard") => {
                    st.close_request = true;
                    return;
                }
                Some("cancel") => {
                    st.close_confirm = false;
                }
                _ => {}
            }
            ui.add_space(8.0);
        }
        // Save row (single-page openings are view-only for
        // saves — DESIGN §4).
        if st.single_page {
            ui.label(
                egui::RichText::new("单页视图：可以试编辑，但不保存到版本（请从整块打开普通视图编辑）")
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
            );
        } else {
            ui.horizontal(|ui| {
                let dirty = st.view_dirty();
                if ui
                    .add_enabled(dirty, egui::Button::new("覆盖保存"))
                    .on_disabled_hover_text("没有未保存的编辑")
                    .clicked()
                {
                    if self.normal_save_overwrite(st)
                        && (st.close_confirm || st.close_after_save)
                    {
                        st.close_request = true;
                        return;
                    }
                }
                if ui
                    .add_enabled(dirty, egui::Button::new("另存为新版本…"))
                    .on_disabled_hover_text("没有未保存的编辑")
                    .clicked()
                {
                    st.save_as_open = !st.save_as_open;
                }
                if dirty {
                    ui.label(
                        egui::RichText::new("覆盖 = 写回草稿/未定号草稿；另存 = 生成新版本")
                            .size(12.0)
                            .color(palette_color(TEXT_FAINT)),
                    );
                }
            });
        }
        ui.add_space(4.0);
        // Save-as panel: the §8 bump segment + note (the page
        // editor's save caliber).
        if st.save_as_open && !st.single_page {
            egui::Frame::NONE
                .fill(palette_color(HOVER_BG))
                .corner_radius(8)
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("升版：");
                        for (idx, label) in ["大版本", "小版本", "修订"].iter().enumerate() {
                            if ui.selectable_label(st.bump == idx, *label).clicked() {
                                st.bump = idx;
                            }
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("备注：");
                        ui.add(
                            egui::TextEdit::singleline(&mut st.save_note)
                                .desired_width(240.0),
                        );
                        if ui
                            .button(if st.close_after_save {
                                "发布新版本并关闭"
                            } else {
                                "发布新版本"
                            })
                            .clicked()
                        {
                            if self.normal_save_as(st)
                                && (st.close_confirm || st.close_after_save)
                            {
                                st.close_request = true;
                                return;
                            }
                        }
                        if ui.button("取消").clicked() {
                            st.save_as_open = false;
                            st.close_after_save = false;
                        }
                    });
                });
            ui.add_space(8.0);
        }
        // Pane switcher: which of the editor's detail panes
        // the right block shows (the pane itself, its title
        // and its close button are DeckCraft's own).
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("详情")
                    .size(12.5)
                    .color(palette_color(TEXT_WEAK)),
            );
            for (kind, label) in [
                ("format", "格式"),
                ("background", "背景"),
                ("animation", "动画"),
                ("selection", "选择"),
                ("comments", "批注"),
                ("designer", "设计"),
            ] {
                let active = st.core.pane() == Some(kind);
                if ui.selectable_label(active, label).clicked() {
                    st.core.set_pane(if active { None } else { Some(kind) });
                }
            }
        });
        ui.add_space(8.0);
        // Body. The detail pane docks first (it takes its
        // width off the right of the remaining rect, the full
        // editor's own composition), then the rail + stage
        // share what is left.
        let body_h = ui.available_height();
        if st.core.pane().is_some() {
            st.core.pane_ui(ui);
        }
        let sel = st.selected;
        ui.horizontal_top(|ui| {
            let total_w = ui.available_width();
            let max_rail = (total_w - 360.0).max(140.0);
            let rail_w = st.rail_w.clamp(110.0, max_rail);
            let mut goto: Option<usize> = None;
            ui.allocate_ui_with_layout(
                egui::vec2(rail_w, body_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("unit-normal-rail")
                        .show(ui, |ui| {
                            let tile_w = rail_w - 14.0;
                            let mut rects: Vec<(usize, egui::Rect)> = Vec::new();
                            for (index, &si) in st.order.iter().enumerate() {
                                let resp = self.normal_rail_tile(
                                    ui,
                                    &st.version_id.clone(),
                                    si,
                                    tile_w,
                                    index == sel,
                                );
                                rects.push((index, resp.rect));
                                if resp.clicked() && st.page_drag.is_none() {
                                    goto = Some(index);
                                }
                                ui.label(
                                    egui::RichText::new(format!("第 {} 页", index + 1))
                                        .size(11.0)
                                        .color(palette_color(TEXT_FAINT)),
                                );
                                ui.add_space(8.0);
                            }
                            // The 10.1 wall's press/drag
                            // resolution against the tile
                            // rects (showroom_normal's block,
                            // on the display order).
                            let pointer = ui.input(|i| i.pointer.interact_pos());
                            let primary_down = ui.input(|i| i.pointer.primary_down());
                            let primary_released =
                                ui.input(|i| i.pointer.primary_released());
                            let now = ui.input(|i| i.time);
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                st.page_press = None;
                                st.page_drag = None;
                            }
                            if let Some(pos) = pointer {
                                if primary_down && st.page_drag.is_none() {
                                    if st.page_press.is_none()
                                        && ui.input(|i| i.pointer.primary_pressed())
                                    {
                                        if let Some(origin) =
                                            ui.input(|i| i.pointer.press_origin())
                                        {
                                            if let Some((idx, _)) = rects
                                                .iter()
                                                .find(|(_, r)| r.contains(origin))
                                            {
                                                st.page_press = Some(PagePress {
                                                    slot: *idx,
                                                    gate: LongPressGate::start(now, origin),
                                                });
                                            }
                                        }
                                    }
                                    let mut cancel = false;
                                    let mut arm = None;
                                    if let Some(press) = &mut st.page_press {
                                        match press.gate.update(ui.ctx()) {
                                            LongPressStep::Keep => {}
                                            LongPressStep::Cancel => cancel = true,
                                            LongPressStep::Arm => arm = Some(press.slot),
                                        }
                                    }
                                    if cancel {
                                        st.page_press = None;
                                    }
                                    if let Some(slot) = arm {
                                        if st.note_edit.is_some() {
                                            normal_commit_note(st);
                                        }
                                        st.page_drag = Some(slot);
                                    }
                                }
                                if let Some(from) = st.page_drag {
                                    let target = deck_drag_target(&rects, pos);
                                    let painter = ui.painter();
                                    if let Some((_, r)) = rects.get(target) {
                                        painter.hline(
                                            r.x_range(),
                                            r.top() - 4.0,
                                            egui::Stroke::new(2.5, ACCENT),
                                        );
                                    } else if let Some((_, r)) = rects.last() {
                                        painter.hline(
                                            r.x_range(),
                                            r.bottom() + 4.0,
                                            egui::Stroke::new(2.5, ACCENT),
                                        );
                                    }
                                    if let Some(&si) = st.order.get(from) {
                                        let ghost = egui::Rect::from_min_size(
                                            pos - egui::vec2(tile_w / 2.0, 10.0),
                                            egui::vec2(tile_w, tile_w * 9.0 / 16.0),
                                        );
                                        if let Some(tex) =
                                            self.thumb(&st.version_id.clone(), si)
                                        {
                                            painter.image(
                                                tex.id(),
                                                ghost,
                                                egui::Rect::from_min_max(
                                                    egui::pos2(0.0, 0.0),
                                                    egui::pos2(1.0, 1.0),
                                                ),
                                                egui::Color32::from_rgba_unmultiplied(
                                                    255, 255, 255, 205,
                                                ),
                                            );
                                        } else {
                                            painter.rect_filled(
                                                ghost,
                                                0.0,
                                                palette_color(HOVER_BG),
                                            );
                                        }
                                        painter.rect_stroke(
                                            ghost,
                                            0.0,
                                            egui::Stroke::new(1.5, ACCENT),
                                            egui::StrokeKind::Middle,
                                        );
                                    }
                                }
                                if primary_released {
                                    if let Some(from) = st.page_drag.take() {
                                        let target = deck_drag_target(&rects, pos);
                                        normal_move_page(st, from, target);
                                    }
                                    st.page_press = None;
                                }
                            } else if !primary_down {
                                st.page_press = None;
                                st.page_drag = None;
                            }
                        });
                },
            );
            if let Some(index) = goto {
                if st.note_edit.is_some() && st.note_edit_page != index {
                    normal_commit_note(st);
                }
                st.selected = index;
            }
            // Rail splitter (the 104 gesture).
            let (split_rect, split_resp) = ui.allocate_exact_size(
                egui::vec2(7.0, body_h),
                egui::Sense::click_and_drag(),
            );
            ui.painter().vline(
                split_rect.center().x,
                split_rect.y_range(),
                egui::Stroke::new(1.0, palette_color(SEPARATOR)),
            );
            if split_resp.dragged() {
                st.rail_w = (st.rail_w + split_resp.drag_delta().x).clamp(110.0, max_rail);
            }
            if split_resp.hovered() || split_resp.dragged() {
                ui.ctx()
                    .set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            // Stage column: the large page, then the notes
            // divider and the standard notes box.
            ui.vertical(|ui| {
                let session_idx = st.order[st.selected];
                let note = st
                    .scripts
                    .get(session_idx)
                    .cloned()
                    .unwrap_or_default();
                let stage_w = ui.available_width();
                let notes_max = (body_h - 200.0).max(72.0);
                let notes_h = st.notes_h.clamp(72.0, notes_max);
                let img_h = (body_h - notes_h - 7.0).max(120.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(stage_w, img_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("unit-normal-stage")
                            .show(ui, |ui| {
                                // The shared height-driven
                                // fit (stage_fit — the same
                                // implementation 104 calls):
                                // the page fills the stage
                                // height; only a stage too
                                // narrow for that falls back
                                // to width-driven, centered in
                                // the leftover height. stage_w
                                // here is already net of the
                                // docked detail pane and the
                                // rail + splitter.
                                let size = stage_fit(stage_w, img_h, STAGE_ASPECT);
                                if size.y < img_h {
                                    ui.add_space((img_h - size.y) / 2.0);
                                }
                                // The live preview of the
                                // edited document wins over
                                // the stored stage render
                                // while it matches the page.
                                let preview_tex = match &st.preview {
                                    Some((idx, tex)) if *idx == session_idx => {
                                        Some(tex.clone())
                                    }
                                    _ => None,
                                };
                                if let Some(tex) = preview_tex {
                                    let (rect, _) = ui.allocate_exact_size(
                                        size,
                                        egui::Sense::hover(),
                                    );
                                    let ts = tex.size_vec2();
                                    let draw = if ts.x > 0.0 && ts.y > 0.0 {
                                        let scale =
                                            (rect.width() / ts.x).min(rect.height() / ts.y);
                                        egui::Rect::from_center_size(
                                            rect.center(),
                                            ts * scale,
                                        )
                                    } else {
                                        rect
                                    };
                                    ui.painter().image(
                                        tex.id(),
                                        draw,
                                        egui::Rect::from_min_max(
                                            egui::pos2(0.0, 0.0),
                                            egui::pos2(1.0, 1.0),
                                        ),
                                        egui::Color32::WHITE,
                                    );
                                } else {
                                    let vid = st.version_id.clone();
                                    self.stage_ui(ui, &vid, session_idx, size);
                                }
                            });
                    },
                );
                // Notes divider: drag to resize the box (the
                // 104 caliber — DESIGN §7 reserves this
                // divider for the pending notes-area ruling;
                // its behavior is NOT changed here).
                let (nrect, nresp) = ui.allocate_exact_size(
                    egui::vec2(stage_w, 7.0),
                    egui::Sense::click_and_drag(),
                );
                ui.painter().hline(
                    nrect.x_range(),
                    nrect.center().y,
                    egui::Stroke::new(1.0, palette_color(SEPARATOR)),
                );
                if nresp.dragged() {
                    st.notes_h =
                        (st.notes_h - nresp.drag_delta().y).clamp(72.0, notes_max);
                }
                if nresp.hovered() || nresp.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                }
                // The notes box: the site-standard box (the
                // 105 form, as converged on 104): HOVER_BG
                // fill, radius 6 (pulled back from 12 into
                // the site scale 0/2/4/6; user ruling
                // 2026-11-30), no title, weak display
                // text, whole-box double-click to edit. The
                // commit is LOCAL (into the scripts array —
                // the saves carry it), Esc cancels.
                let editing = st.note_edit.is_some() && st.note_edit_page == st.selected;
                let mut commit = false;
                let mut cancel = false;
                let mut open_editor = false;
                ui.allocate_ui_with_layout(
                    egui::vec2(stage_w, notes_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        let frame = egui::Frame::NONE
                            .fill(palette_color(HOVER_BG))
                            .corner_radius(6)
                            .inner_margin(egui::Margin {
                                left: 14,
                                right: 14,
                                top: 12,
                                bottom: 12,
                            })
                            .show(ui, |ui| {
                                ui.set_min_width((stage_w - 28.0).max(120.0));
                                ui.set_min_height((notes_h - 24.0).max(0.0));
                                if editing {
                                    let resp = ui.add(
                                        egui::TextEdit::multiline(
                                            st.note_edit
                                                .as_mut()
                                                .expect("note editor open"),
                                        )
                                        .desired_width((stage_w - 28.0).max(120.0))
                                        .desired_rows(
                                            (((notes_h - 32.0) / 18.0).floor() as usize)
                                                .clamp(2, 12),
                                        ),
                                    );
                                    if st.note_edit_focus {
                                        resp.request_focus();
                                        st.note_edit_focus = false;
                                    }
                                    if resp.has_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Escape))
                                    {
                                        cancel = true;
                                        resp.surrender_focus();
                                    }
                                    if resp.lost_focus() && !cancel {
                                        commit = true;
                                    }
                                } else {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(if note.is_empty() {
                                                "这一页暂无备注。"
                                            } else {
                                                note.as_str()
                                            })
                                            .size(13.5)
                                            .color(palette_color(TEXT_WEAK)),
                                        )
                                        .wrap(),
                                    );
                                }
                            });
                        if !editing {
                            let box_resp = ui.interact(
                                frame.response.rect,
                                ui.scope_id().with(("note_box_216_unit", session_idx)),
                                egui::Sense::click(),
                            );
                            if box_resp.double_clicked() {
                                open_editor = true;
                            }
                            let _ = box_resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("双击编辑备注（随内容一起保存）");
                        }
                    },
                );
                if cancel {
                    st.note_edit = None;
                } else if commit {
                    normal_commit_note(st);
                } else if open_editor {
                    st.note_edit = Some(note.clone());
                    st.note_edit_page = st.selected;
                    st.note_edit_focus = true;
                }
            });
        });
    }
}
