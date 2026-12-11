use super::*;
use crate::content_detail::{canonical_detail_payload, CanonicalUnit};

// 条目打开与重读：详情栈（恒走 canonical 快照）与 PDF 打开。

impl App {
    pub(crate) fn open_unit_detail(&mut self, unit_id: &str) {
        self.open_unit_detail_with_stack(unit_id, false);
    }

    /// Drill into an embedded child unit without clearing the parent
    /// #101 frame so the bottom bar back button / Esc returns step by step.
    pub(crate) fn push_unit_detail(&mut self, unit_id: &str) {
        self.open_unit_detail_with_stack(unit_id, true);
    }

    pub(crate) fn open_unit_detail_with_stack(&mut self, unit_id: &str, push: bool) {
        // A staged import's one-page wrappers are about to be
        // absorbed by grouping (audit N1): opening one now would
        // leave the detail frame pointing at a permanently
        // deleted id, and any edit made in it would be silently
        // discarded. Refuse until the import settles.
        if self.importing.is_some() && self.import_open_units.iter().any(|u| u == unit_id) {
            self.say("该页正在导入成块，完成后再打开");
            return;
        }
        if push
            && matches!(self.content.stack.top(), ContentFrame::Unit(st) if st.unit_id == unit_id)
        {
            return;
        }
        // The wall ring follows the open block when entered from top level.
        if !push {
            if let ContentFrame::Wall(w) = self.content.stack.root_mut() {
                w.selected = Some(unit_id.to_string());
            }
        }
        // Canonical face (phase-4 line D): #31 opens canonical
        // modules only. The open reads the module through the
        // canonical routes and lands the frame on the snapshot;
        // a miss lands the not-migrated face. The old-model
        // reads below (the TM unit / bindings legs) no longer
        // run for this page — the disconnect is deliberate;
        // the old code stays in the tree for the other faces
        // until phase 6 removes it.
        {
            let mut st = UnitState::new(unit_id, json!({}));
            match self.load_canonical_snapshot(unit_id, None) {
                Ok(cu) => {
                    st.detail = canonical_detail_payload(&cu);
                    let name = s(&cu.module, "name");
                    let number = cu
                        .selected()
                        .and_then(|v| v.number.clone())
                        .unwrap_or_default();
                    st.canonical = Some(cu);
                    if !push {
                        self.content.stack.pop_to(0);
                    }
                    self.content.stack.push(ContentFrame::Unit(st));
                    self.note_recent("unit", unit_id, &name, &number);
                }
                Err(e) => {
                    st.canonical = Some(CanonicalUnit::not_found(e));
                    if !push {
                        self.content.stack.pop_to(0);
                    }
                    self.content.stack.push(ContentFrame::Unit(st));
                }
            }
            return;
        }
    }

    pub(crate) fn reload_unit_detail(&mut self, unit_id: &str) {
        if self.rendering_unit.as_deref() == Some(unit_id) {
            self.pending_unit_reload = Some(unit_id.to_string());
            return;
        }
        // Canonical frames reload their snapshot, never the
        // old-model reads (phase-4 line D).
        if matches!(self.content.stack.top(), ContentFrame::Unit(st) if st.unit_id == unit_id && st.canonical.is_some())
        {
            self.reload_canonical_frame(unit_id);
            return;
        }
        // Every live Unit frame is canonical (the open
        // lands nothing else), so a same-unit frame was
        // reloaded by the canonical branch above; anything
        // else reopens. (The old-model TM reload leg retired
        // with the #31 old body, line R3.)
        self.open_unit_detail(unit_id);
    }

    /// reload_unit_detail for callers whose unit frame may not
    /// be open at all — writes exercised from a #105 light
    /// floating over another page (language module phase 1):
    /// when the block's own detail frame is not the stack
    /// top, a plain reload would NAVIGATE the content stack
    /// to that block (open_unit_detail), resetting the user's
    /// drill path behind the light. Those callers refresh
    /// their own surface instead, so this variant simply
    /// stands down. Frame-open callers see reload_unit_detail
    /// verbatim.
    pub(crate) fn reload_unit_detail_if_open(&mut self, unit_id: &str) {
        if self.rendering_unit.as_deref() == Some(unit_id) {
            self.pending_unit_reload = Some(unit_id.to_string());
            return;
        }
        let same_unit =
            matches!(self.content.stack.top(), ContentFrame::Unit(st) if st.unit_id == unit_id);
        if same_unit {
            self.reload_unit_detail(unit_id);
        }
    }

    /// Close the block drill-down (the former detail = None):
    /// pop the content stack back to the wall and clear the wall
    /// selection, exactly what the old field pair did.
    pub(crate) fn close_unit_detail(&mut self) {
        self.overlays.retain(|o| !matches!(o, Overlay::Light(_)));
        // A stack teardown ends any build-an-index
        // version drill standing on a popped frame (line
        // XN-3): this path pops without another draw, so
        // the drill context clears here — the module's
        // pick keeps the strategy it had, leaving never
        // writes back.
        if let Some(session) = &mut self.build_index {
            session.drill_module = None;
        }
        if let Some(session) = &mut self.insert_pick {
            session.drill_module = None;
        }
        // A change-version session standing on a popped
        // frame ends with it, unconfirmed and unwritten —
        // the same close the bar's cancel performs, minus
        // the return navigation this teardown's caller owns.
        self.change_version = None;
        self.content.stack.pop_to(0);
        if let ContentFrame::Wall(w) = self.content.stack.root_mut() {
            w.selected = None;
        }
    }

    /// Open the in-client PDF preview for an attachment: download it on a
    /// worker thread, render page 0 with PdfCraft, keep the bytes for flips.
    pub(crate) fn pdf_open(&mut self, att: &Value) {
        let att_id = s(att, "id");
        let filename = s(att, "filename");
        self.pdf_seq += 1;
        let seq = self.pdf_seq;
        self.pdf_view = Some(PdfView {
            att_id: att_id.clone(),
            filename,
            bytes: None,
            page: 0,
            pages: 0,
            tex: None,
            note: "正在加载…".into(),
            seq,
        });
        let (server, token, tx) = (self.server.clone(), self.token.clone(), self.pdf_tx.clone());
        // Local-first P4: an attachment held by the local library
        // is read from its CAS first (the T0 thumbnail pattern);
        // anything else keeps the server download below, unchanged.
        let local = self.local.clone();
        std::thread::spawn(move || {
            let out = match local
                .as_deref()
                .and_then(|store| store.attachment_bytes(&att_id))
            {
                Some(bytes) => {
                    let bytes = std::sync::Arc::new(bytes);
                    render_pdf_page(&bytes, 0).map(|img| (bytes, img))
                }
                None => raw_call(
                    &server,
                    token.as_deref(),
                    "GET",
                    &format!("/v1/attachments/{att_id}/download"),
                    None,
                    false,
                )
                .and_then(|v| {
                    v.get("data_base64")
                        .and_then(|x| x.as_str())
                        .map(str::to_string)
                        .ok_or_else(|| "附件下载响应异常".to_string())
                })
                .and_then(|b| b64d(&b))
                .map(std::sync::Arc::new)
                .and_then(|bytes| render_pdf_page(&bytes, 0).map(|img| (bytes, img))),
            };
            match out {
                Ok((bytes, img)) => {
                    let _ = tx.send((att_id, seq, 0, Some(bytes), Ok(img)));
                }
                Err(e) => {
                    let _ = tx.send((att_id, seq, 0, None, Err(e)));
                }
            }
        });
    }

}
