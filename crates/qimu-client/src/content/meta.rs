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
                        MetaField::Name => TITLE_PAGE_SIZE,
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
        // writes through the canonical module route. (The
        // old-model org-copy gate below it retired with the
        // #31 old body, line R3 — every live frame is
        // canonical, so this branch is the only one.)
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
            }
        }
        let detail = st.detail.clone();
        let unit = detail.get("unit").cloned().unwrap_or(json!({}));
        // Prototype #101 removes the top breadcrumb/back row and starts
        // directly with the unit header; back navigation rides on the
        // bottom bar back button and Esc (stack pop one level at a time).
        self.unit_header_ui(ui, st, &unit);
        // The build-an-index drill's confirm bar (line
        // XN-3): while a build session's version drill
        // stands on this frame, the blue bar rides here —
        // under the header, outside the scroll area, so
        // the confirm seat never scrolls away with the
        // version wall. It renders nothing at any other
        // time; the drill's bookkeeping (confirm, and
        // clearing the drill on an unconfirmed close)
        // lives with the bar in content_detail/canonical.
        self.unit_drill_bar(ui, st);
        // The body rides the mount's body_frame sides
        // directly (line WR): the scroll area below is
        // this body's own statement, inside the one
        // standard 22px page margin — the separate
        // page_side_frame wrapper that re-applied the
        // same 22px here is retired.
        // (The content block's view is the unit slot now,
        // not a state this body renders — view slots
        // phase 4. The workspace dispatch renders the
        // slot over this page, so this body never runs
        // under it.)
        // Wall width measured outside the scroll area
        // (the #30 wrap discipline, 2026-12-11): inside,
        // available_width can ratchet wider than the
        // screen and the grid stops wrapping; the count
        // reads this width and the content is pinned to it.
        let wall_w = ui.available_width().max(1.0);
        egui::ScrollArea::vertical()
            // No horizontal auto-shrink — the bar docks at the box edge, not the content's (scroll sweep after the #20 fix, 2026-12-04).
            .auto_shrink([false, true])
            .show(ui, |ui| {
            ui.set_max_width(wall_w);
            if st.deck_view != UnitDeckView::Detail {
                // A native deck view (缩略 #211 / 备注
                // #212) replaces the detail face inside
                // this same scroll area, under the unit
                // header — the header, the bottom bar and
                // the Esc/back order stay the detail's
                // own. Pick mode never carries a deck
                // view (it is entered from other pages),
                // so the pick face keeps the detail body.
                self.unit_deck_view_body(ui, st, wall_w);
            } else {
                // The canonical body (phase-4 line D):
                // every live Unit frame holds a canonical
                // snapshot, and this dispatch — formerly
                // the head of the deleted unit_101_body —
                // is its only body. (The old-model body
                // below that head retired with the #31
                // old face, line R3.)
                let mut acts = Vec::new();
                let mut ref_acts = Vec::new();
                self.unit_canonical_body(ui, st, wall_w, &mut acts, &mut ref_acts);
                let unit_id = st.unit_id.clone();
                for act in acts {
                    self.run_canonical_act(&unit_id, st, act);
                }
                // Page-reference wiring actions (line W)
                // run in their own runner: they never
                // close the face's dialogs the way the
                // act runner does.
                for act in ref_acts {
                    self.run_canonical_ref_act(&unit_id, st, act);
                }
            }
        });
    }
}
