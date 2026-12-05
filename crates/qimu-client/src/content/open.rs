use super::*;
use crate::content_detail::{canonical_detail_payload, CanonicalUnit};

// 条目打开与重读：详情栈、远程落地回填、附件与 PDF 打开。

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
        // Any fresh drill into a block ends a version-dive
        // session that is not this opening (the dive sets
        // its target only after its own open returns).
        self.pick_version_for = None;
        // Lazy import: an unsplit page is unusable — every entry
        // that would open it (wall, home, search, history…) lands
        // here, so the guard lives here: the click just boosts
        // the page's split instead.
        if let Some((pid, idx)) = self.lazy_unit_page.get(unit_id).cloned() {
            self.lazy_boost(&pid, idx);
            return;
        }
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
                w.empty_selected = None;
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
        // Async P1-B (DESIGN §1.4 A class): the open's reads
        // ride the TaskManager — the frame is pushed at once
        // over an empty detail (the detail page's own empty
        // state is the loading face) and the fill-ins in
        // `on_unit_open_landed` land the payload. A failed
        // detail read pops the frame back off and reports
        // exactly as the synchronous open did; the outcome set
        // (frame + data, or no frame + 打开失败） is unchanged.
        let mut st = UnitState::new(unit_id, json!({}));
        st.open_in_flight = true;
        if !push {
            self.content.stack.pop_to(0);
        }
        self.content.stack.push(ContentFrame::Unit(st));
        self.load_attachments(unit_id);
        match self.remote_submit_work_get(
            RemoteKind::UnitOpenDetail,
            unit_id,
            format!("/v1/units/{unit_id}"),
        ) {
            SubmitResult::Flight(_) => {}
            SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                self.on_unit_open_landed(RemoteEvent {
                    token: 0,
                    kind: RemoteKind::UnitOpenDetail,
                    res_key: unit_id.to_string(),
                    session_gen: self.session_gen,
                    knocked: false,
                    outcome: Err(fail),
                });
                return;
            }
        }
        match self.remote_submit_work_get(
            RemoteKind::UnitOpenBindings,
            unit_id,
            format!("/v1/units/{unit_id}/page-bindings"),
        ) {
            SubmitResult::Flight(_) => {}
            SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                self.on_unit_open_landed(RemoteEvent {
                    token: 0,
                    kind: RemoteKind::UnitOpenBindings,
                    res_key: unit_id.to_string(),
                    session_gen: self.session_gen,
                    knocked: false,
                    outcome: Err(fail),
                });
            }
        }
    }

    /// Fill-in for the #31 open's two reads (async P1-B): the
    /// detail leg completes the frame the open pushed (or
    /// retires it, on failure), the bindings leg fills the
    /// frame's binding rows. A frame that has since closed or
    /// been replaced makes both legs no-ops — the synchronous
    /// open had no such window, the checks are what keep the
    /// asynchronous one honest.
    pub(crate) fn on_unit_open_landed(&mut self, ev: RemoteEvent) {
        let unit_id = ev.res_key.clone();
        match ev.kind {
            RemoteKind::UnitOpenDetail => match ev.outcome {
                Ok(v) => {
                    let mut landed = false;
                    for frame in self.content.stack.iter_mut() {
                        if let ContentFrame::Unit(st) = frame {
                            if st.unit_id == unit_id && st.open_in_flight {
                                st.detail = v.clone();
                                // default the publish target to
                                // the unit's first rendition
                                if let Some(first) = v
                                    .get("renditions")
                                    .and_then(|r| r.as_array())
                                    .and_then(|a| a.first())
                                    .and_then(|r| r.get("rendition"))
                                {
                                    st.publish_form = s(first, "form");
                                    st.publish_lang = s(first, "lang");
                                }
                                st.open_in_flight = false;
                                landed = true;
                            }
                        }
                    }
                    if landed {
                        if let Some(u) = v.get("unit") {
                            let rev = i(u, "current_revision");
                            let ver = if rev > 0 {
                                format!("r{rev}")
                            } else {
                                String::new()
                            };
                            self.note_recent("unit", &unit_id, &s(u, "name"), &ver);
                        }
                    }
                }
                Err(e) => {
                    // Retire the pending frame and report,
                    // exactly the synchronous open's failure
                    // shape. The frame is popped when it is the
                    // stack top; a pending frame somehow covered
                    // by a later push is marked dead instead
                    // (its empty detail never fills, and the
                    // user's current page is not yanked away).
                    let mut retired = false;
                    if matches!(self.content.stack.top(), ContentFrame::Unit(st) if st.unit_id == unit_id && st.open_in_flight)
                    {
                        self.content.stack.pop();
                        retired = true;
                    } else {
                        for frame in self.content.stack.iter_mut() {
                            if let ContentFrame::Unit(st) = frame {
                                if st.unit_id == unit_id && st.open_in_flight {
                                    st.open_in_flight = false;
                                    retired = true;
                                }
                            }
                        }
                    }
                    if retired {
                        self.msg = format!("打开失败：{}", e.into_string());
                    }
                }
            },
            RemoteKind::UnitOpenBindings => {
                if let Ok(b) = ev.outcome {
                    let rows = b
                        .get("bindings")
                        .and_then(|x| x.as_array())
                        .cloned()
                        .unwrap_or_default();
                    for frame in self.content.stack.iter_mut() {
                        if let ContentFrame::Unit(st) = frame {
                            if st.unit_id == unit_id {
                                st.bindings = rows.clone();
                            }
                        }
                    }
                }
            }
            _ => {}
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
        let same_unit = matches!(self.content.stack.top(), ContentFrame::Unit(st) if st.unit_id == unit_id);
        if !same_unit {
            self.open_unit_detail(unit_id);
            return;
        }
        // Async P1-B: both reads ride the TM; the pair is
        // applied together by `on_unit_reload_landed` when
        // both legs have landed — the synchronous version
        // applied nothing unless both reads succeeded, and
        // the asynchronous one keeps that all-or-nothing
        // shape (a failed leg reports and discards the pair).
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            st.reload_acc = Some(UnitReloadAcc {
                detail: None,
                bindings: None,
            });
        }
        match self.remote_submit_work_get(
            RemoteKind::UnitReloadDetail,
            unit_id,
            format!("/v1/units/{unit_id}"),
        ) {
            SubmitResult::Flight(_) => {}
            SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                self.on_unit_reload_landed(RemoteEvent {
                    token: 0,
                    kind: RemoteKind::UnitReloadDetail,
                    res_key: unit_id.to_string(),
                    session_gen: self.session_gen,
                    knocked: false,
                    outcome: Err(fail),
                });
                return;
            }
        }
        match self.remote_submit_work_get(
            RemoteKind::UnitReloadBindings,
            unit_id,
            format!("/v1/units/{unit_id}/page-bindings"),
        ) {
            SubmitResult::Flight(_) => {}
            SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                self.on_unit_reload_landed(RemoteEvent {
                    token: 0,
                    kind: RemoteKind::UnitReloadBindings,
                    res_key: unit_id.to_string(),
                    session_gen: self.session_gen,
                    knocked: false,
                    outcome: Err(fail),
                });
            }
        }
    }

    /// Fill-in for the #31 reload's two reads (async P1-B):
    /// legs accumulate in the frame's `reload_acc`; the pair
    /// applies together, or the first failure reports with
    /// the synchronous version's own wording and discards
    /// the pair. Legs that arrive after the frame has closed
    /// or changed are dropped.
    pub(crate) fn on_unit_reload_landed(&mut self, ev: RemoteEvent) {
        let unit_id = ev.res_key.clone();
        let is_detail = ev.kind == RemoteKind::UnitReloadDetail;
        // Stage the leg into the accumulator.
        let mut failed: Option<String> = None;
        let mut ready: Option<(Value, Vec<Value>)> = None;
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.unit_id != unit_id {
                return;
            }
            if st.reload_acc.is_none() {
                return;
            }
            match ev.outcome {
                Ok(v) => {
                    let acc = st.reload_acc.as_mut().unwrap();
                    if is_detail {
                        acc.detail = Some(v);
                    } else {
                        acc.bindings = Some(
                            v.get("bindings")
                                .and_then(|x| x.as_array())
                                .cloned()
                                .unwrap_or_default(),
                        );
                    }
                    if acc.detail.is_some() && acc.bindings.is_some() {
                        let acc = st.reload_acc.take().unwrap();
                        ready = Some((acc.detail.unwrap(), acc.bindings.unwrap()));
                    }
                }
                Err(e) => {
                    st.reload_acc = None;
                    failed = Some(
                        if is_detail {
                            format!("刷新失败：{}", e.into_string())
                        } else {
                            format!("刷新绑定失败：{}", e.into_string())
                        },
                    );
                }
            }
        } else {
            return;
        }
        if let Some(msg) = failed {
            self.msg = msg;
            return;
        }
        if let Some((detail, bindings)) = ready {
            if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                st.detail = detail.clone();
                st.bindings = bindings.clone();
            }
            for overlay in &mut self.overlays {
                if let Overlay::Light(light) = overlay {
                    if light.unit_id == unit_id {
                        light.bindings = bindings.clone();
                        light.targets = binding_targets(&detail, &s(&light.version, "id"));
                    }
                }
            }
        }
    }

    /// reload_unit_detail for callers whose unit frame may not
    /// be open at all — the page-binding writes exercised from
    /// a #105 light floating over another page (language module
    /// phase 1): when the block's own detail frame is not the
    /// stack top, a plain reload would NAVIGATE the content
    /// stack to that block (open_unit_detail), resetting the
    /// user's drill path behind the light. Those callers
    /// refresh their own surface instead (the light re-reads
    /// its bindings directly), so this variant simply stands
    /// down. Frame-open callers see reload_unit_detail verbatim.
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
        self.index_maintenance_return = None;
        self.overlays.retain(|o| !matches!(o, Overlay::Light(_)));
        self.content.stack.pop_to(0);
        if let ContentFrame::Wall(w) = self.content.stack.root_mut() {
            w.selected = None;
            w.empty_selected = None;
        }
    }

    pub(crate) fn return_from_index_maintenance(&mut self) -> bool {
        let Some(ret) = self.index_maintenance_return.take() else {
            return false;
        };
        self.overlays.retain(|o| !matches!(o, Overlay::Light(_)));
        self.content.stack.pop_to(0);
        self.page = Page::Index;
        self.open_index_detail_as(&ret.index_id, ret.branch);
        if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
            st.entry_sel.clear();
            st.entry_anchor = Some(ret.entry_pos);
        }
        true
    }

    pub(crate) fn load_attachments(&mut self, parent_id: &str) {
        // Async P1-B: a pure cache fill — the synchronous
        // version's failure shape was silence (the cache
        // simply stayed unfilled), so the TM flight is
        // fire-and-forget and `on_attachments_landed` keeps
        // the same silence. Repeated opens of the same parent
        // merge into the one in-flight GET (TM dedup).
        let _ = self.remote_submit_work_get(
            RemoteKind::Attachments,
            parent_id,
            format!("/v1/attachments?parent_id={parent_id}"),
        );
    }

    /// Fill-in for the attachment list read (async P1-B).
    pub(crate) fn on_attachments_landed(&mut self, ev: RemoteEvent) {
        if let Ok(v) = ev.outcome {
            let arr = v
                .get("attachments")
                .and_then(|a| a.as_array())
                .cloned()
                .unwrap_or_default();
            self.att_cache.insert(ev.res_key.clone(), arr);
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
