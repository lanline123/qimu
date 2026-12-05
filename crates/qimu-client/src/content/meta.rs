use super::*;
use crate::content_detail::canonical_detail_payload;

// 元数据编辑与条目策略视图：MetaField / EntryPolicyView + 详情宿主。

/// Which header meta field the inline editor is standing in
/// for (prototype data-dbl-edit on the detail header).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MetaField {
    Name,
    Description,
}

/// One open content block: its detail payload plus every
/// detail-period form (publish, per-page language bindings,
/// scripts editor, AI translation target). Drafts die with the
/// frame — what used to leak from one block into the next through
/// ContentState now cannot.
/// The version policy of the index entry this block detail was
/// opened THROUGH (audit R1): the #101 header's third hint
/// segment is entry data （锁定版本 / 跟随最新）, and the same
/// block can sit in several indexes under different policies —
/// so the policy travels with the entry path that opened the
/// detail, never with the block itself. Set only by the index
/// entry path (`start_pick_pages`); every other entry point
/// leaves it None and the header renders the prototype's
/// default form (a block's policy defaults to follow — the
/// segment reads 跟随最新）.
#[derive(Clone)]
pub(crate) enum EntryPolicyView {
    FollowLatest,
    Locked { semver: String },
}

/// The header view of one index entry's stored policy
/// (`"follow_latest"` | `{"locked": {"version_id": …}}`). The
/// locked display number prefers the entry's captured
/// `locked_semver`; the resolved version (which for a locked
/// entry IS the locked version) backs it up.
pub(crate) fn entry_policy_view(entry: &Value, resolved: &Value) -> EntryPolicyView {
    if entry.get("policy").and_then(|p| p.get("locked")).is_some() {
        let semver = entry
            .get("locked_semver")
            .and_then(|x| x.as_str())
            .filter(|v| !v.is_empty())
            .map(|v| v.to_string())
            .unwrap_or_else(|| s(resolved, "semver"));
        EntryPolicyView::Locked { semver }
    } else {
        EntryPolicyView::FollowLatest
    }
}

impl App {
    /// Inline header meta editor (prototype data-dbl-edit): a
    /// single-line field standing in for the header text while
    /// editing. Focus loss commits (the prototype's focusout
    /// save); Esc cancels. Empty or unchanged text saves
    /// nothing, exactly as saveDrillMeta treats it.
    pub(crate) fn meta_edit_ui(&mut self, ui: &mut egui::Ui, st: &mut UnitState, field: MetaField) {
        let mut commit = false;
        let mut cancel = false;
        if let Some((f, text)) = &mut st.meta_edit {
            if *f == field {
                // SPEC 差 33: the prototype sizes the inline
                // editor to the text (name ~min(560, max(160,
                // len×12.4+32)); description the same family at
                // a smaller per-char advance). egui has no
                // content-sized singleline input, so the width
                // is computed from the current text — declared
                // approximation.
                let chars = text.chars().count() as f32;
                let width = match field {
                    MetaField::Name => (chars * 12.4 + 32.0).clamp(160.0, 560.0),
                    MetaField::Description => (chars * 8.0 + 32.0).clamp(120.0, 560.0),
                };
                // Font follows the display state (2026-11-30
                // fix): the field used to fall back to the
                // 13.5px Body font, so the header name visibly
                // shrank on double-click. The name's display
                // size is the std_title caliber, 18 (user
                // ruling 2026-12-01). Declared approximation,
                // same as idx_edit_field: no weight channel,
                // so the name edits in regular weight at the
                // display size.
                let font = egui::FontId::new(
                    match field {
                        MetaField::Name => 18.0,
                        MetaField::Description => 13.0,
                    },
                    egui::FontFamily::Proportional,
                );
                let resp = ui.add(
                    egui::TextEdit::singleline(text).desired_width(width).font(font),
                );
                if st.meta_edit_focus {
                    resp.request_focus();
                    st.meta_edit_focus = false;
                }
                if resp.lost_focus() {
                    commit = true;
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
            }
        }
        if cancel {
            st.meta_edit = None;
        } else if commit {
            self.commit_meta_edit(st);
        }
    }

    pub(crate) fn commit_meta_edit(&mut self, st: &mut UnitState) {
        let Some((field, text)) = st.meta_edit.take() else {
            return;
        };
        let text = text.trim().to_string();
        // Canonical modules (phase-4 line D): the header edit
        // writes through the canonical module route; the
        // org-copy gate below serves the old model only.
        if st.canonical.is_some() {
            let (cur_name, cur_desc) = match &st.canonical {
                Some(cu) => (s(&cu.module, "name"), s(&cu.module, "description")),
                None => (String::new(), String::new()),
            };
            let unchanged = match field {
                MetaField::Name => text.is_empty() || text == cur_name,
                MetaField::Description => text.is_empty() || text == cur_desc,
            };
            if unchanged {
                return;
            }
            let (name, description) = match field {
                MetaField::Name => (text, cur_desc),
                MetaField::Description => (cur_name, text),
            };
            let uid = st.unit_id.clone();
            match self.call_work(
                "PUT",
                &format!("/v1/modules/{uid}"),
                Some(json!({ "name": name, "description": description })),
            ) {
                Ok(resp) => {
                    if let Some(cu) = &mut st.canonical {
                        if let Some(m) = resp.get("module") {
                            cu.module = m.clone();
                        }
                        st.detail = canonical_detail_payload(cu);
                    }
                }
                Err(e) => {
                    self.say(format!("{}：{e}", tr("保存失败")));
                }
            }
            return;
        }
        let unit = st.detail.get("unit").cloned().unwrap_or(json!({}));
        // The shown language (names-by-language): the name
        // this frame displays — and the slot a rename here
        // writes — is the shown version's own language's.
        let shown_lang = crate::content_detail::unit_shown_lang(st, &self.lang_priority_codes());
        let current = match field {
            MetaField::Name => self.obj_name(&unit, "name", Some(&shown_lang)),
            MetaField::Description => s(&unit, "description"),
        };
        if text.is_empty() || text == current {
            return;
        }
        let body = match field {
            MetaField::Name => {
                let mut b = json!({ "name": text });
                if !shown_lang.is_empty() {
                    b["lang"] = json!(shown_lang);
                }
                b
            }
            MetaField::Description => json!({ "description": text }),
        };
        let uid = st.unit_id.clone();
        // The org-copy gate (the #31 funnels' locality rule,
        // 2026-12-03): a server-owned block's header edit
        // lands on its materialized copy, never the server
        // original. The copy is established through any of
        // the versions the open detail carries; when none
        // resolves, the edit fails with the honest reason
        // and nothing is written anywhere.
        let mut candidates: Vec<String> = Vec::new();
        for row in rendition_rows(&st.detail) {
            for v in &row.versions {
                candidates.push(s(v, "id"));
            }
            if let Some(w) = &row.working {
                candidates.push(s(w, "id"));
            }
            if let Some(l) = &row.latest {
                candidates.push(s(l, "id"));
            }
        }
        candidates.retain(|x| !x.is_empty());
        // Async P3: the resolution drives through the TM
        // pipeline; the PATCH tail runs in
        // `resolve_complete` (the UnitHeader completion)
        // with this same failure wording, inline whenever
        // no build is needed.
        let job = ResolveJob {
            unit_id: uid.clone(),
            mode: ResolveMode::Unit,
            pending: candidates,
            map: std::collections::HashMap::new(),
            last_err: None,
            then: ResolveThen::UnitHeader { uid, body },
        };
        self.drive_resolve(job, None);
    }

    pub(crate) fn unit_detail(&mut self, ui: &mut egui::Ui, st: &mut UnitState) {
        if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            if st.deck_view != UnitDeckView::Detail {
                // Esc folds a native deck view (缩略 / 备注)
                // back to the detail face, one level at a
                // time. The notes view
                // commits on the way out. (This branch reads
                // `st` directly: the frame is out of the
                // stack while the body renders, so the
                // stack-side close helper must not run here.)
                self.commit_unit_notes(st);
                st.deck_view = UnitDeckView::Detail;
            } else if let Some(PickState::Bind {
                restore_len,
                entry_pushed,
                ..
            }) = &self.pick
            {
                // The bind session's Esc on a detail frame
                // (user ruling 2026-12-03): a frame dived
                // deeper than the entry frame steps back one
                // level, session intact; the entry frame
                // itself (the stack at the session's restore
                // depth, plus its own frame when the entry
                // pushed it) cancels the session back to the
                // stashed #105 light.
                let entry_depth = *restore_len + usize::from(*entry_pushed);
                if self.content.stack.depth() > entry_depth {
                    st.closed = true;
                } else {
                    self.cancel_bind_pick();
                }
            }
        }
        if st.deck_view != UnitDeckView::Detail {
            // The version seam lives on the detail face
            // (user ruling 2026-12-02): leaving the face
            // destroys the pin and its presses, so a stale
            // pin can never meet a paste aimed at another
            // face.
            st.vh_pinned_seam = None;
            st.vh_seam_press = None;
            st.vh_blank_press = None;
        }
        let detail = st.detail.clone();
        let unit = detail.get("unit").cloned().unwrap_or(json!({}));
        // Prototype #101 removes the top breadcrumb/back row and starts
        // directly with the unit header; back navigation rides on the
        // bottom bar back button and Esc (stack pop one level at a time).
        self.unit_header_ui(ui, st, &unit);
        // Below the std_title row the body rides the page
        // side inset (22px): the embedded editor frame and
        // the scroll area (thumbnails / kids / version wall)
        // keep the page line, while the title row above
        // carries the same 22px by its own spec (its style
        // definition — UNIT_HEADER_SIDE_INSET). This frame is
        // the detail's last statement, so the editor branch's
        // returns end the detail exactly as the old bare
        // returns did.
        page_side_frame().show(ui, |ui| {
            // (The content block's view is the unit slot now,
            // not a state this body renders — view slots
            // phase 4. The workspace dispatch renders the
            // slot over this page, so this body never runs
            // under it.)
            egui::ScrollArea::vertical()
                // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
                .auto_shrink([false, true])
                .show(ui, |ui| {
                // pick-pages mode: the entry's currently resolved version,
                // page by page with checkboxes (initial state = the entry's
                // existing excerpt, all pages when there is none)
                let pick_vid = match &self.pick {
                    Some(PickState::Pages {
                        unit_id,
                        version_id,
                        ..
                    }) if *unit_id == s(&unit, "id") => Some(version_id.clone()),
                    _ => None,
                };
                let pick_none = pick_vid.is_none();
                if let Some(vid) = pick_vid {
                    let total = detail
                        .get("renditions")
                        .and_then(|r| r.as_array())
                        .and_then(|arr| {
                            arr.iter().find_map(|r| {
                                r.get("versions").and_then(|v| v.as_array()).and_then(|vs| {
                                    vs.iter()
                                        .find(|v| s(v, "id") == vid)
                                        .map(|v| i(v, "page_count") as usize)
                                })
                            })
                        })
                        .unwrap_or(0);
                    ui.label(
                        egui::RichText::new("当前解析版本 · 逐页勾选")
                            .strong()
                            .size(16.0),
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        for p in 0..total {
                            ui.vertical(|ui| {
                                self.thumb_ui(ui, &vid, p, 200.0);
                                if let Some(PickState::Pages { sel, .. }) = &mut self.pick {
                                    if p < sel.len() {
                                        ui.checkbox(&mut sel[p], format!("第 {} 页", p + 1));
                                    }
                                }
                            });
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.small_button("全选").clicked() {
                            if let Some(PickState::Pages { sel, .. }) = &mut self.pick {
                                for b in sel.iter_mut() {
                                    *b = true;
                                }
                            }
                        }
                        if ui.small_button("清空").clicked() {
                            if let Some(PickState::Pages { sel, .. }) = &mut self.pick {
                                for b in sel.iter_mut() {
                                    *b = false;
                                }
                            }
                        }
                    });
                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(6.0);
                }
                if pick_none && st.deck_view != UnitDeckView::Detail {
                    // A native deck view (缩略 #211 / 备注
                    // #212) replaces the detail face inside
                    // this same scroll area, under the unit
                    // header — the header, the bottom bar and
                    // the Esc/back order stay the detail's
                    // own. Pick mode never carries a deck
                    // view (it is entered from other pages),
                    // so the pick face keeps the detail body.
                    self.unit_deck_view_body(ui, st);
                } else {
                    self.unit_101_body(ui, st);
                }
            });
        });
    }
}
