//! Split from the parent file (converge batch 5, pure move).

use super::*;

// ----------------------------------------------------------------
// The canonical body (line VB, user ruling 2026-12-06
// 22:52): two sections and nothing else — 页面缩略图 (the
// active version's shown-language group as standard
// cards) over 版本管理 (the module's versions as standard
// cards). Line WV (user rulings 2026-12-07 01:12/01:14)
// finished the form: both section titles render through
// the title kit's group_header (section title + anchored
// rule), the sections carry no note rows and no button
// rows of their own, the page cards are the plain
// standard card (cover, title, facts chips, tag row —
// the version cards' form), and every operation lives
// in a card's right-click menu or the standard modal
// family. Draw collects CanonicalActs; the frame
// dispatcher executes them after the draw.
// ----------------------------------------------------------------

impl App {
    /// The build-an-index drill's confirm bar (line XN-3,
    /// user ruling 2026-12-07 03:32; XN plan §3.4): while
    /// a build session's version drill stands on this
    /// frame — the session's drill_module names this
    /// module — the blue bar rides at the top of #31,
    /// above the scroll area (unit_detail calls this
    /// between the header and the body), naming the
    /// module and the version the card pick currently
    /// selects. In this context the version cards' click
    /// keeps its standing SelectVersion act; the bar is
    /// what borrows that selection as the to-be-pinned
    /// version. Confirming re-pins the module's pick to
    /// fixed(selected) in place (the session's own
    /// pin_module_fixed), clears the drill and closes
    /// the frame, landing back on the #30 session face.
    /// A draft selection can never be confirmed (the
    /// fixed-purity caliber: drafts are never fixed
    /// options) — the bar names the reason and the
    /// confirm seat stays disabled.
    ///
    /// Leaving without confirming writes nothing back:
    /// every close path for this frame (bottom-bar back,
    /// Esc, the bottom-bar delete) funnels through the
    /// frame's closed flag, and the pop draw still runs
    /// this method once with the flag standing — the
    /// drill context clears there, the pick keeping the
    /// strategy it had on entry. The confirm itself is
    /// session state only (no store work), so it lands
    /// here in the draw rather than through
    /// run_canonical_act — whose trailing reload would
    /// reopen the very frame the confirm closes.
    ///
    /// Outside the drill this method renders nothing and
    /// the face is byte-identical to its standing form;
    /// the one other reconciliation it performs is for a
    /// frame standing over (or in place of) the drill
    /// frame: the drill survives a pushed child frame
    /// (its own frame still stands in the stack beneath),
    /// and clears when that frame is gone for good.
    pub(crate) fn unit_drill_bar(&mut self, ui: &mut egui::Ui, st: &mut UnitState) {
        // Three sessions drill here with the same bar: the
        // build-an-index session (line XN-3), the
        // insert-pick session (user ruling 2026-12-11 —
        // double-clicking a module on the #30 insert face
        // drills in to choose its concrete version) and
        // the change-version session (user rulings
        // 2026-12-04 23:20 / 2026-12-11 — #20.1.1's
        // 「更换版本」 lands straight on the entry module's
        // #31, the same selection-session page with the
        // 确认更换 / 取消 header). They never stand
        // together (each open clears the others), so one
        // drill seat serves all three; only the confirm's
        // landing differs, below.
        let insert_drill = self.insert_pick.is_some();
        let change_drill = self.change_version.is_some();
        let Some(drill) = self
            .build_index
            .as_ref()
            .and_then(|session| session.drill_module.clone())
            .or_else(|| {
                self.insert_pick
                    .as_ref()
                    .and_then(|session| session.drill_module.clone())
            })
            .or_else(|| {
                self.change_version
                    .as_ref()
                    .map(|session| session.module_id.clone())
            })
        else {
            return;
        };
        if drill != st.unit_id {
            let drill_frame_stands = self.content.stack.frames.iter().any(
                |frame| matches!(frame, ContentFrame::Unit(u) if u.unit_id == drill),
            );
            if !drill_frame_stands {
                if let Some(session) = &mut self.build_index {
                    session.drill_module = None;
                }
                if let Some(session) = &mut self.insert_pick {
                    session.drill_module = None;
                }
                self.change_version = None;
            }
            return;
        }
        if st.closed {
            if let Some(session) = &mut self.build_index {
                session.drill_module = None;
            }
            if let Some(session) = &mut self.insert_pick {
                session.drill_module = None;
            }
            // A change-version frame closed unconfirmed
            // (bottom-bar back / Esc — the confirm and
            // cancel seats spend the session before closing,
            // so a session still standing here is the
            // unconfirmed leave): nothing was written, and
            // the return lands back on the entry's #20.1.1,
            // the cancel seat's own landing.
            if self.change_version.is_some() {
                self.change_version_cancel();
                self.navigate_to(Page::Index);
            }
            return;
        }
        // The change-version arrival pre-selects the
        // version the entry currently resolves to (the
        // session's seed, consumed once): the standing
        // version is what the user sees selected, and the
        // pages below refill to that version's.
        if let Some(seed) = self
            .change_version
            .as_mut()
            .and_then(|session| session.seed_version.take())
        {
            let reseed = st.canonical.as_ref().is_some_and(|cu| {
                cu.versions.iter().any(|v| v.id == seed)
                    && cu.selected_version.as_deref() != Some(seed.as_str())
            });
            if reseed {
                if let Some(cu) = st.canonical.as_mut() {
                    cu.selected_version = Some(seed);
                }
                if let Some(mut cu) = st.canonical.take() {
                    self.fill_canonical_pages(&mut cu);
                    st.canonical = Some(cu);
                }
            }
        }
        let Some(cu) = st.canonical.as_ref() else {
            return;
        };
        if !cu.found {
            return;
        }
        let module_name = s(&cu.module, "name");
        let selected = cu.selected().cloned();
        let can_confirm = selected.as_ref().is_some_and(|v| v.is_formal());
        // The header row is the 标准确认栏 (std_confirm_bar,
        // user ruling 2026-12-11): this drill bar's own
        // 确定 / 取消 position and style, named and shared
        // with the #30 session heads — confirm rightmost
        // （确认更换 in the change-version session, the
        // standing 确认 in the drills), 取消 beside it,
        // leaving unconfirmed exactly as the bottom-bar
        // back does. The form here is unchanged.
        let act = std_confirm_bar(
            ui,
            tr(if change_drill { "确认更换" } else { "确认" }),
            can_confirm,
            None,
            |ui| {
                match &selected {
                    Some(version) => {
                        let version_label = version.label();
                        ui.label(
                            egui::RichText::new(
                                craft_i18n::fmt(
                                    tr(if change_drill {
                                        "为「{name}」更换版本 {version}"
                                    } else {
                                        "为「{name}」固定版本 {version}"
                                    }),
                                    &[
                                        ("name", module_name.as_str()),
                                        ("version", version_label.as_str()),
                                    ],
                                )
                                .to_string(),
                            )
                            .size(13.0)
                            .color(egui::Color32::WHITE),
                        );
                        if !version.is_formal() {
                            ui.label(
                                egui::RichText::new(tr(if change_drill {
                                    "草稿不能作为更换目标，请在下方版本管理中选择正式版本"
                                } else {
                                    "草稿不能固定，请在下方版本管理中选择正式版本"
                                }))
                                .size(12.5)
                                .color(egui::Color32::from_white_alpha(200)),
                            );
                        }
                    }
                    None => {
                        ui.label(
                            egui::RichText::new(
                                craft_i18n::fmt(
                                    tr(if change_drill {
                                        "为「{name}」更换版本"
                                    } else {
                                        "为「{name}」固定版本"
                                    }),
                                    &[("name", module_name.as_str())],
                                )
                                .to_string(),
                            )
                            .size(13.0)
                            .color(egui::Color32::WHITE),
                        );
                        ui.label(
                            egui::RichText::new(tr(if change_drill {
                                "暂无可更换的版本"
                            } else {
                                "暂无可固定的版本"
                            }))
                            .size(12.5)
                            .color(egui::Color32::from_white_alpha(200)),
                        );
                    }
                }
            },
        );
        let confirm = act.confirm;
        let cancel = act.cancel;
        ui.add_space(10.0);
        if cancel {
            if change_drill {
                self.change_version_cancel();
                st.closed = true;
                self.navigate_to(Page::Index);
                return;
            }
            // The drills' cancel is the unconfirmed leave:
            // the drill context clears, the pick keeps the
            // strategy it had, and the frame closes back
            // onto the #30 session face.
            if let Some(session) = &mut self.build_index {
                session.drill_module = None;
            }
            if let Some(session) = &mut self.insert_pick {
                session.drill_module = None;
            }
            st.closed = true;
            return;
        }
        if confirm {
            let version = selected.expect("a confirmable selection stands");
            let version_label = version.label();
            if change_drill {
                // The change-version landing (user rulings
                // 2026-12-04 23:20 / 2026-12-11): the
                // standing ChangeVersion write decides the
                // policy (latest formal -> follow-latest,
                // older formal -> pinned) and commits on
                // the session's branch; success returns to
                // the entry's #20.1.1, a refusal (slot held
                // by a sibling, commit refused) keeps the
                // session standing here for another choice.
                if self.change_version_confirm(&version.id) {
                    st.closed = true;
                    self.navigate_to(Page::Index);
                    self.say(
                        craft_i18n::fmt(
                            tr("已为「{name}」更换版本 {version}"),
                            &[
                                ("name", module_name.as_str()),
                                ("version", version_label.as_str()),
                            ],
                        )
                        .to_string(),
                    );
                }
                return;
            }
            if insert_drill {
                // The insert landing rule: choosing the
                // module's latest formal births the entry
                // follow-latest; any older formal pins it
                // fixed. The pick keeps its place in the
                // session's order either way, and the
                // frame closes back onto the #30 insert
                // face with the selection state intact.
                let latest = canonical_default_version(&cu.versions);
                let follow_latest = latest.as_deref() == Some(version.id.as_str());
                let replacing = self
                    .insert_pick
                    .as_ref()
                    .is_some_and(|session| session.replace.is_some());
                if let Some(session) = &mut self.insert_pick {
                    session.set_pick_version(
                        &st.unit_id,
                        if follow_latest {
                            None
                        } else {
                            Some(version.id.clone())
                        },
                    );
                    session.drill_module = None;
                }
                st.closed = true;
                self.say(if follow_latest {
                    craft_i18n::fmt(
                        tr(if replacing {
                            "已为「{name}」选择版本 {version}，更换后保持最新"
                        } else {
                            "已为「{name}」选择版本 {version}，插入后保持最新"
                        }),
                        &[
                            ("name", module_name.as_str()),
                            ("version", version_label.as_str()),
                        ],
                    )
                    .to_string()
                } else {
                    craft_i18n::fmt(
                        tr("已为「{name}」固定版本 {version}"),
                        &[
                            ("name", module_name.as_str()),
                            ("version", version_label.as_str()),
                        ],
                    )
                    .to_string()
                });
                return;
            }
            if let Some(session) = &mut self.build_index {
                session.pin_module_fixed(&st.unit_id, &version.id);
                session.drill_module = None;
            }
            st.closed = true;
            self.say(
                craft_i18n::fmt(
                    tr("已为「{name}」固定版本 {version}"),
                    &[
                        ("name", module_name.as_str()),
                        ("version", version_label.as_str()),
                    ],
                )
                .to_string(),
            );
        }
    }
    /// Open the bottom bar's 备注 view on the top frame's
    /// canonical module (line VB): the notes slot over the
    /// ACTIVE version's shown-language pages — the seat the
    /// retired in-page view row held (line UD's notes
    /// channel), moved to the bar. The note references key
    /// back to the canonical pages, so an edit writes the
    /// canonical page's notes (the PUT the notes view's own
    /// save path lands on).
    pub(crate) fn open_canonical_notes_for_top_frame(&mut self) {
        let ContentFrame::Unit(st) = self.content.stack.top() else {
            return;
        };
        let Some(cu) = st.canonical.as_ref() else {
            return;
        };
        let Some((view_title, view_pages, titles, canon_notes)) =
            canonical_notes_parts(cu)
        else {
            return;
        };
        let host = cu.selected().map(|v| {
            crate::CanonViewHost::Modules(vec![(s(&cu.module, "id"), v.id.clone())])
        });
        let st = self.build_canonical_pages_notes(
            &view_title,
            &view_pages,
            titles,
            canon_notes,
            host,
        );
        self.install_notes_slot(st);
    }

    /// The notes seat over a snapshot resolved off-frame
    /// (line WC): the bottom bar's 备注 on the #30 wall
    /// loads the selected module's snapshot without a
    /// detail frame standing, so the construction takes
    /// the snapshot it is handed — the same parts builder
    /// the top frame's seat spends.
    pub(crate) fn open_canonical_notes_for_snapshot(&mut self, cu: &CanonicalUnit) {
        let Some((view_title, view_pages, titles, canon_notes)) =
            canonical_notes_parts(cu)
        else {
            return;
        };
        let host = cu.selected().map(|v| {
            crate::CanonViewHost::Modules(vec![(s(&cu.module, "id"), v.id.clone())])
        });
        let st = self.build_canonical_pages_notes(
            &view_title,
            &view_pages,
            titles,
            canon_notes,
            host,
        );
        self.install_notes_slot(st);
    }

    /// Open the bottom bar's 播放 / 演示者 views on the top
    /// frame's canonical module (line VB): the ACTIVE
    /// version's pages assembled into deck bytes through
    /// the local material channel (the seat the retired
    /// in-page view row held, line UD) and fed to the
    /// hosted show — the bar's own Play/Presenter targets
    /// resolve legacy payloads, so the canonical module
    /// takes this channel instead.
    pub(crate) fn open_canonical_show_for_top_frame(&mut self, mode: DcMode) {
        let ContentFrame::Unit(st) = self.content.stack.top() else {
            return;
        };
        let Some(cu) = st.canonical.as_ref() else {
            return;
        };
        let Some(version) = cu.selected() else {
            return;
        };
        let view_title = format!(
            "{} · {}",
            s(&cu.module, "name"),
            version.label()
        );
        let version_id = version.id.clone();
        // Start at the selected current page (user report
        // 2026-12-22): a standing view slot's page first,
        // else the first picked page reference in shown
        // order; no pick starts at the head. The canonical
        // seats used to hard-code 0 here (line WC), so the
        // bottom bar always played from page one.
        let from = self.slot_selected_page().unwrap_or_else(|| {
            cu.pages
                .iter()
                .position(|p| {
                    cu.selected_refs.iter().any(|r| r == &p.reference_id)
                })
                .unwrap_or(0)
        });
        self.open_canonical_version_show(&view_title, &version_id, mode, from);
    }

    /// The show seat over a snapshot resolved off-frame
    /// (line WC): the bottom bar's 播放 / 演示者 on the
    /// #30 wall loads the selected module's snapshot
    /// without a detail frame standing; its selected
    /// version is the seat version the wall card presents.
    pub(crate) fn open_canonical_show_for_snapshot(
        &mut self,
        cu: &CanonicalUnit,
        mode: DcMode,
        from: usize,
    ) {
        let Some(version) = cu.selected() else {
            return;
        };
        let view_title = format!(
            "{} · {}",
            s(&cu.module, "name"),
            version.label()
        );
        let version_id = version.id.clone();
        self.open_canonical_version_show(&view_title, &version_id, mode, from);
    }

    /// The one show construction both canonical seats
    /// spend: the version's pages assembled into deck
    /// bytes through the local material channel and fed
    /// to the hosted show.
    pub(crate) fn open_canonical_version_show(
        &mut self,
        view_title: &str,
        version_id: &str,
        mode: DcMode,
        from: usize,
    ) {
        match self.local.as_ref().and_then(|l| {
            l.assemble_product_material_deck("module_version", version_id)
        }) {
            Some(Ok((bytes, count))) => {
                self.open_deck_views(view_title, &bytes, count, mode, from);
            }
            Some(Err(e)) => {
                self.say(format!("{}：{e}", tr("演示失败")));
            }
            None => {
                self.say(tr("本地库未打开，无法演示"));
            }
        }
    }
}
