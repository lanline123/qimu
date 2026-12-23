//! 消息中心域：消息类型与配色、通知同步、已读/删除/清理与消息页导航体。

use super::*;







/// Message-center kinds (full version, user ruling 2026-11-25):
/// the sidebar directory rows and the clear dialog's type list
/// both iterate this table, in this order. Kinds are stamped at
/// the producing transition point (server workflow events) or
/// locally (`system` — this machine's operation feedback); they
/// are never guessed from message text (the prototype's
/// keyword-based msgKind was a prototype shortcut).
pub const MSG_KINDS: [(&str, &str); 7] = [
    ("pending_review", "待审批"),
    ("approved", "已通过"),
    ("rejected", "被驳回"),
    ("expired", "已过期"),
    ("offline", "已下线"),
    ("system", "系统"),
    // Locally produced by the paste guard (paste dedup,
    // user rulings 2026-12-02): the pasted page already
    // exists; the card is a jump target, not feedback.
    ("duplicate", "重复页"),
];

/// Display label for a kind; unknown kinds (a newer server's
/// vocabulary) fall back to the raw kind string rather than
/// hiding the message.
pub(super) fn msg_kind_label(kind: &str) -> &str {
    MSG_KINDS
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, label)| *label)
        .unwrap_or(kind)
}

/// The kind's frame color — the single mapping the sidebar
/// dots, the unread card's scope stroke and kind chip, and
/// the clear dialog share.
/// Sources are existing palette constants: rejected = ROSE
/// (the prototype's --rose), approved = the chip green,
/// pending_review = the chip amber, offline = ACCENT,
/// expired = the folder palette's gray family (TEXT_FAINT),
/// system = neutral (TEXT_WEAK), duplicate = ACCENT (the
/// card is a jump target — the accent is the go-there
/// color everywhere else in the shell).
pub(super) fn msg_kind_color(kind: &str) -> egui::Color32 {
    match kind {
        "rejected" => ROSE,
        "approved" => CHIP_GREEN_FG,
        "pending_review" => CHIP_ORANGE_FG,
        "offline" => ACCENT,
        "duplicate" => ACCENT,
        "expired" => TEXT_FAINT,
        _ => TEXT_WEAK,
    }
}

/// The kind's soft fill (the prototype's .unread soft
/// pairing): the tag row's kind chip wears it as its ground
/// (line WS — the chip carries the pairing now, on read and
/// unread cards alike).
pub(super) fn msg_kind_soft(kind: &str) -> egui::Color32 {
    match kind {
        "rejected" => ROSE_SOFT_BG,
        "approved" => CHIP_GREEN_BG,
        "pending_review" => CHIP_ORANGE_BG,
        "offline" => ACCENT_SOFT,
        "duplicate" => ACCENT_SOFT,
        _ => CHIP_GRAY_BG,
    }
}
impl App {
    /// Message center (full version, 2026-11-25): re-read the
    /// local mirror list and re-derive the bell badge from it —
    /// the badge is the real unread count now, not the old
    /// "visits since page open" memory counter. Runs on the
    /// local refresh path, so the center works fully offline.
    pub(super) fn refresh_messages(&mut self) {
        let uid = self.user_id();
        if let Ok(v) = self.call_work(
            "GET",
            &format!("/v1/local-messages?user={uid}"),
            None,
        ) {
            self.messages = v
                .get("items")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
            self.msg_sync_unread();
        }
    }

    pub(super) fn msg_sync_unread(&mut self) {
        self.workspace_controls.unread = self
            .messages
            .iter()
            .filter(|m| i(m, "read") == 0)
            .count();
    }

    /// Pull the server's notification stream into the local
    /// mirror (the org refresh path calls this). The cursor
    /// rewinds a minute behind the newest merged row — clock
    /// skew and same-millisecond rows can never slip past it,
    /// and the merge dedupes the overlap by id and honors the
    /// local tombstones. Logged out, there is nothing to pull;
    /// the local list still refreshes.
    ///
    /// Async L0 (DESIGN §2, the pattern surface): the pull
    /// rides the TaskManager — the GET is a TM flight and the
    /// mirror merge a TM work write on the `messages` lane;
    /// what used to run inline after the synchronous call now
    /// runs in the fill-in handlers below
    /// (`on_notifications_pulled` / `on_notifications_merged`)
    /// when the results land. Timing, cursor rule, unread
    /// derivation and failure presentation are unchanged: a
    /// failed or gated pull still ends in the mirror re-read.
    pub(super) fn pull_notifications(&mut self) {
        if self.user.is_some() {
            // The sweep re-enters here every cycle: a pull
            // already in flight serves this beat too (stacking
            // a second one would only race the cursor), and the
            // mirror still re-reads, as it did. An overdue slot
            // (past every timeout the engine carries) is the
            // one exception — fall through and re-submit; a
            // late event for the overwritten slot is harmless
            // (the cursor only advances, the merge dedupes).
            if let CallState::Pending { started, .. } = self.msg_pull_state {
                if started.elapsed() < std::time::Duration::from_secs(150) {
                    self.refresh_messages();
                    return;
                }
            }
            // Instant channel (tail D): park a long-poll
            // wait on the server keyed by the exact seq
            // cursor — a share push (or any notification)
            // lands the moment it is written, not on the
            // sweep beat. A server predating the wait
            // face falls back to the plain overlapping
            // pull for this session.
            let path = if self.msg_wait_unsupported {
                let since = (self.msg_pull_since - 60_000).max(0);
                format!("/v1/notifications?since={since}")
            } else {
                format!(
                    "/v1/notifications/wait?since_seq={}&wait_ms=25000",
                    self.msg_pull_seq
                )
            };
            match self.remote_submit_get(RemoteKind::MessagesPull, "messages", path) {
                SubmitResult::Flight(token) => {
                    self.msg_pull_state = CallState::Pending {
                        token,
                        started: std::time::Instant::now(),
                    };
                    return;
                }
                SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                    self.msg_pull_state = CallState::Failed {
                        err: fail,
                        retry: None,
                    };
                }
            }
        }
        self.refresh_messages();
    }

    /// Fill-in for the pull's first leg (async L0): the cursor
    /// advance and the merge submission that used to sit after
    /// the synchronous GET. On failure the mirror re-read still
    /// runs — the synchronous version's tail, unchanged.
    pub(super) fn on_notifications_pulled(&mut self, outcome: Result<Value, CallFail>) {
        self.msg_pull_state = CallState::Idle;
        match outcome {
            Ok(v) => {
                let items = v.get("items").cloned().unwrap_or(json!([]));
                if let Some(arr) = items.as_array() {
                    let max_ms = arr.iter().map(|m| i(m, "created_ms")).max().unwrap_or(0);
                    if max_ms > self.msg_pull_since {
                        self.msg_pull_since = max_ms;
                    }
                    let max_seq = arr.iter().map(|m| i(m, "seq")).max().unwrap_or(0);
                    if max_seq > self.msg_pull_seq {
                        self.msg_pull_seq = max_seq;
                    }
                    // Follow-latest push (share architecture,
                    // 2026-12-15; instant channel tail D): a
                    // share_update / share_received
                    // notification re-reads the inbox and
                    // library seats at once. A link_share
                    // update additionally auto-claims the
                    // new package by identity (the saved
                    // copy's auto-update; no link re-paste)
                    // and lands it as a fresh copy — the
                    // copy already in my library is never
                    // overwritten.
                    if arr.iter().any(|m| {
                        matches!(s(m, "kind").as_str(), "share_update" | "share_received")
                    }) {
                        self.reread_inbox();
                        self.reread_library();
                        if arr.iter().any(|m| s(m, "kind") == "share_received") {
                            self.msg = "收到新的分享，已到收件箱".into();
                        } else {
                            self.msg = "分享已更新，已跟随最新同步".into();
                        }
                    }
                    let link_refs: Vec<String> = arr
                        .iter()
                        .filter(|m| {
                            s(m, "kind") == "share_update"
                                && s(m, "ref_kind") == "link_share"
                                && !s(m, "ref_id").is_empty()
                        })
                        .map(|m| s(m, "ref_id"))
                        .collect();
                    for ref_id in link_refs {
                        self.auto_claim_link_update(&ref_id);
                    }
                }
                let _ = self.remote_submit_work(
                    RemoteKind::MessagesMerge,
                    "messages",
                    "POST",
                    "/v1/local-messages/merge".to_string(),
                    Some(json!({ "items": items })),
                    None,
                );
                // Re-arm the instant channel at once
                // (tail D): the wait that just landed —
                // with rows or on a quiet timeout — is
                // replaced immediately, so the channel
                // stands parked for the next push
                // instead of waiting for the sweep. The
                // plain-pull fallback keeps the sweep
                // cadence (re-arming it would spin).
                if !self.msg_wait_unsupported && self.user.is_some() {
                    self.pull_notifications();
                }
            }
            Err(_) => {
                if !self.msg_wait_unsupported && self.user.is_some() {
                    // The wait face failed (older server,
                    // or transport): degrade to the plain
                    // pull for this session and fetch now,
                    // so notifications never stall on a
                    // missing endpoint.
                    self.msg_wait_unsupported = true;
                    self.pull_notifications();
                } else {
                    self.refresh_messages();
                }
            }
        }
    }

    /// Fill-in for the merge leg: the merge verdict was ignored
    /// by the synchronous version too (`let _ =`); the mirror
    /// re-read is the landing either way.
    pub(super) fn on_notifications_merged(&mut self, _outcome: Result<Value, CallFail>) {
        self.refresh_messages();
    }

    /// Only events requiring follow-up belong in the inbox. Persist at
    /// the event source so a later toast in the same frame cannot hide it.
    pub(super) fn say_important(&mut self, text: impl Into<String>) {
        self.say(text);
        if self.msg.is_empty() {
            return;
        }
        // A failed persist must never be silent
        // (fix-forward audit): with no local library open
        // the message cannot land in the inbox, so it is
        // recorded in the client log file instead of
        // vanishing behind the toast. The write itself is
        // local dispatch only — a claimed local write never
        // falls through to the server, signed in or not.
        if self.local.is_none() {
            startup_log(&format!(
                "important message not persisted (local library closed): {}",
                self.msg
            ));
            return;
        }
        let body = json!({
            "title": self.msg,
            "body": "",
            "user_id": self.user_id(),
        });
        // One immediate retry for a transient busy verdict,
        // then the log file carries the message and the
        // failure — never a silent drop.
        let first = self.call_work(
            "POST",
            "/v1/local-messages/system",
            Some(body.clone()),
        );
        if let Err(e) = first {
            if let Err(e2) = self.call_work(
                "POST",
                "/v1/local-messages/system",
                Some(body),
            ) {
                startup_log(&format!(
                    "important message persist failed (retry too): {} | first: {e} | retry: {e2}",
                    self.msg
                ));
            }
        }
        self.refresh_messages();
    }

    /// Per-card click: mark read in the mirror and drop the
    /// kind frame at once (the in-memory row flips with the
    /// stored one; the badge re-derives from the list).
    pub(super) fn msg_mark_read(&mut self, id: &str) {
        let _ = self.call_work(
            "POST",
            "/v1/local-messages/read",
            Some(json!({ "id": id })),
        );
        if let Some(m) = self.messages.iter_mut().find(|m| s(m, "id") == id) {
            m["read"] = json!(1);
        }
        self.msg_sync_unread();
    }

    /// Duplicate-card jump (paste dedup, user rulings
    /// 2026-12-02): the message payload is only the page's
    /// entity id (`ref_kind = "page"`, `ref_id`); where the
    /// page lives is re-derived at click time through the
    /// same classification the paste guard uses, so a block
    /// deleted — or a version selected — after the message
    /// landed can never leave the jump pointing at a stale
    /// home. No live home (the page's last live container
    /// was deleted or trashed since) earns an honest line,
    /// never a silent no-op or a jump into the trash.
    pub(super) fn msg_jump_duplicate(&mut self, page_id: &str) {
        let home = if page_id.is_empty() {
            None
        } else {
            self.local.as_ref().and_then(|l| l.page_home(page_id))
        };
        match home {
            // A: the page sits in the block's in-use version —
            // land on the #30 wall with that block selected
            // and scrolled into view.
            Some(local_store::PageHome::Wall {
                module_id: unit_id,
                folder_id,
            }) => {
                self.navigate_to(Page::Content);
                self.content.cache_open = false;
                self.content.stack.pop_to(0);
                // The sidebar's folder context follows the
                // block home. The wall flow renders every
                // group (the filter is the operational
                // context, never a display filter); setting
                // it directly registers no scroll intent —
                // the one-shot locate below is the scroll.
                self.content.folder_filter = folder_id;
                self.content.scroll_intent = None;
                if let ContentFrame::Wall(w) = self.content.stack.root_mut() {
                    w.selected = Some(unit_id.clone());
                    w.multi.clear();
                    w.scroll_to_unit = Some(unit_id);
                }
            }
            // B: the page only lives in a version that is not
            // in use, or only in the working draft — open the
            // block's #31 and activate that version card, the
            // pick_version_dive write-back shape (the working
            // form mirrors the working card's own click:
            // unit_version_history.rs writes all three fields).
            Some(local_store::PageHome::ModuleVersion {
                module_id: unit_id, ..
            }) => {
                self.navigate_to(Page::Content);
                self.open_unit_detail(&unit_id);
                let opened = matches!(
                    self.content.stack.top(),
                    ContentFrame::Unit(st) if st.unit_id == unit_id
                );
                if !opened {
                    return;
                }
            }
            None => self.say("目标已不存在"),
        }
    }

    /// Per-card delete: removes the local row (core tombstones
    /// server-origin rows so a later pull cannot resurrect
    /// them; the server's own row is never touched).
    pub(super) fn msg_delete(&mut self, id: &str) {
        let _ = self.call_work(
            "POST",
            "/v1/local-messages/delete",
            Some(json!({ "id": id })),
        );
        self.messages.retain(|m| s(m, "id") != id);
        self.msg_sync_unread();
    }

    /// The clear dialog's confirm: one conditional delete in
    /// the local mirror (read and unread alike — the chosen
    /// condition is the only filter), then the result is
    /// reported through the normal feedback channel.
    pub(super) fn run_msg_clear(&mut self) {
        let mode = match self.msg_clear_mode {
            1 => "kind",
            2 => "older",
            _ => "all",
        };
        let days: i64 = self.msg_clear_days.trim().parse().unwrap_or(7);
        let r = self.call_work(
            "POST",
            "/v1/local-messages/clear",
            Some(json!({
                "user_id": self.user_id(),
                "mode": mode,
                "kind": self.msg_clear_kind,
                "days": days,
            })),
        );
        self.msg_clear_open = false;
        match r {
            Ok(v) => {
                let n = i(&v, "removed");
                self.refresh_messages();
                self.say(format!("已清理 {n} 条消息"));
            }
            Err(e) => self.say(format!("清理消息失败：{e}")),
        }
    }

    /// The 清除消息 dialog (sidebar bottom button): three
    /// mutually exclusive modes — everything, one kind, or
    /// older than N days (default 7). Mode state is edited on
    /// locals and written back after the window closes its
    /// frame, the folder-sync dialog's pattern.
    pub(super) fn msg_clear_window(&mut self, ui: &mut egui::Ui) {
        if !self.msg_clear_open {
            return;
        }
        let mut act = false;
        let mut cancel = false;
        let mut mode = self.msg_clear_mode;
        let mut kind = self.msg_clear_kind.clone();
        let mut days = self.msg_clear_days.clone();
        // Converge batch 3: standard modal in place of
        // the dlg_frame three-piece seat; backdrop and
        // Esc land on the same cancel as the close
        // mark and the cancel button. The clear itself
        // keeps its in-dialog danger button -- the
        // delete-confirmation caliber question stays
        // with the user, only the shell converged.
        let dialog = crate::modal_kit::show(
            ui.ctx(),
            crate::modal_kit::ModalSpec::new(
                egui::Id::new("msg-clear"),
                "清除消息",
                ChromeIcon::Bell,
            )
            .no_icon()
            .width(420.0),
            |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(
                    egui::RichText::new("清理只删除本机保存的这一份，服务器上的记录保留；已读和未读一并清理。")
                        .size(13.5)
                        .color(palette_color(TEXT_MAIN)),
                );
                ui.add_space(12.0);
                ui.radio_value(&mut mode, 0, "清理全部消息");
                ui.add_space(6.0);
                ui.radio_value(&mut mode, 1, "只清理某个类型");
                if mode == 1 {
                    ui.add_space(4.0);
                    for (k, label) in MSG_KINDS {
                        ui.horizontal(|ui| {
                            ui.add_space(22.0);
                            ui.radio_value(&mut kind, k.to_string(), "");
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(10.0, 10.0),
                                egui::Sense::hover(),
                            );
                            ui.painter().circle_filled(
                                rect.center(),
                                4.0,
                                palette_color(msg_kind_color(k)),
                            );
                            ui.label(
                                egui::RichText::new(label)
                                    .size(12.5)
                                    .color(palette_color(TEXT_MAIN)),
                            );
                        });
                        ui.add_space(2.0);
                    }
                }
                ui.add_space(6.0);
                ui.radio_value(&mut mode, 2, "清理多少天之前的消息");
                if mode == 2 {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.add_space(22.0);
                        ui.label(
                            egui::RichText::new("清理")
                                .size(12.5)
                                .color(palette_color(TEXT_MAIN)),
                        );
                        let edit = egui::TextEdit::singleline(&mut days)
                            .desired_width(56.0)
                            .horizontal_align(egui::Align::Center);
                        ui.add(edit);
                        ui.label(
                            egui::RichText::new("天之前的消息")
                                .size(12.5)
                                .color(palette_color(TEXT_MAIN)),
                        );
                    });
                }
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if btn_danger(ui, "清除").clicked() {
                            act = true;
                        }
                        if btn_weak(ui, "取消").clicked() {
                            cancel = true;
                        }
                    });
                });
            },
        );
        if dialog.should_close() && !act {
            cancel = true;
        }
        self.msg_clear_mode = mode;
        self.msg_clear_kind = kind;
        self.msg_clear_days = days;
        if act {
            self.run_msg_clear();
        }
        if cancel {
            self.msg_clear_open = false;
        }
    }

    /// Message-center sidebar directory (user ruling
    /// 2026-11-25): a 「目录」 header over virtual rows — 全部
    /// on top, then one row per kind. The rows are NOT folder
    /// entities: they cannot be renamed, reordered or deleted,
    /// they only filter the list. Each row carries its unread
    /// count; a kind row's dot wears the kind color the card
    /// frames use.
    pub(super) fn msg_nav_body(&mut self, ui: &mut egui::Ui) {
        ui.label(
            egui::RichText::new("目录")
                .size(12.0)
                .color(palette_color(TEXT_WEAK)),
        );
        ui.add_space(2.0);
        let total_unread = self
            .messages
            .iter()
            .filter(|m| i(m, "read") == 0)
            .count();
        let mut rows: Vec<(Option<String>, String, usize)> =
            vec![(None, "全部".to_string(), total_unread)];
        for (k, label) in MSG_KINDS {
            let n = self
                .messages
                .iter()
                .filter(|m| s(m, "kind") == k && i(m, "read") == 0)
                .count();
            rows.push((Some(k.to_string()), label.to_string(), n));
        }
        let mut clicked: Option<Option<String>> = None;
        for (kind, label, unread) in &rows {
            let selected = self.msg_filter == *kind;
            let (rect, resp) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), 28.0),
                egui::Sense::click(),
            );
            if selected {
                ui.painter()
                    .rect_filled(rect, 6.0, palette_color(SEL_BG));
            } else if resp.hovered() {
                ui.painter()
                    .rect_filled(rect, 6.0, palette_color(HOVER_BG));
            }
            let cy = rect.center().y;
            match kind {
                Some(k) => {
                    ui.painter().circle_filled(
                        egui::pos2(rect.min.x + 9.0, cy),
                        4.0,
                        palette_color(msg_kind_color(k)),
                    );
                }
                None => {
                    ui.painter().circle_filled(
                        egui::pos2(rect.min.x + 9.0, cy),
                        4.0,
                        palette_color(TEXT_WEAK),
                    );
                }
            }
            let text_color = if selected {
                ACCENT
            } else {
                palette_color(TEXT_MAIN)
            };
            ui.painter().text(
                egui::pos2(rect.min.x + 22.0, cy),
                egui::Align2::LEFT_CENTER,
                tr(label),
                egui::FontId::proportional(12.5),
                text_color,
            );
            if *unread > 0 {
                ui.painter().text(
                    egui::pos2(rect.max.x - 6.0, cy),
                    egui::Align2::RIGHT_CENTER,
                    unread.to_string(),
                    egui::FontId::proportional(11.5),
                    palette_color(ROSE),
                );
            }
            if resp.clicked() {
                clicked = Some(kind.clone());
            }
            let _ = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        if let Some(kind) = clicked {
            self.msg_filter = kind;
        }
    }

}
