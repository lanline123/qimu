//! Root-window close requests, shared by the Windows installer and the title bar.
//! Child viewports (especially the audience window) never publish this marker.
use super::*;

#[derive(Default)]
pub(super) struct ExitGuard {
    published: usize,
    pub(super) prompt: Option<bool>, // Some(true) for an installer request
    confirmed: bool,
}

// Contract with packaging/启幕-客户端.nsi. The installer only posts WM_CLOSE
// to the root window of the selected executable on the current desktop.
const READY: usize = 1;
const SHOW: usize = 2;
const BUSY: usize = 3;

#[cfg(windows)]
mod native {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[link(name = "user32")]
    extern "system" {
        fn SetPropW(hwnd: isize, name: *const u16, value: isize) -> i32;
        fn GetPropW(hwnd: isize, name: *const u16) -> isize;
        fn RemovePropW(hwnd: isize, name: *const u16) -> isize;
    }

    fn hwnd(window: &winit::window::Window) -> Option<isize> {
        match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(win) => Some(win.hwnd.get()),
            _ => None,
        }
    }

    pub(super) fn publish(window: &winit::window::Window, status: usize) -> bool {
        let Some(h) = hwnd(window) else { return false };
        let name: Vec<_> = "Qimu.SafeExit.v1\0".encode_utf16().collect();
        // Window properties contain small integers, never cross-process pointers.
        unsafe { SetPropW(h, name.as_ptr(), status as isize) != 0 }
    }

    pub(super) fn request(window: &winit::window::Window, cancel: bool) -> usize {
        let Some(h) = hwnd(window) else { return 0 };
        let name: Vec<_> = "Qimu.SetupRequest.v1\0".encode_utf16().collect();
        unsafe {
            if cancel {
                RemovePropW(h, name.as_ptr()) as usize
            } else {
                GetPropW(h, name.as_ptr()) as usize
            }
        }
    }
}

#[derive(Debug, PartialEq)]
enum Decision {
    Wait,
    ProtectShow,
    Confirm,
    Close,
}

fn decide(status: usize, request: usize, dirty: bool, confirmed: bool) -> Decision {
    if status == BUSY {
        Decision::Wait
    } else if status == SHOW && request != SHOW {
        Decision::ProtectShow
    } else if dirty && !confirmed {
        Decision::Confirm
    } else {
        Decision::Close
    }
}

impl App {
    fn setup_request(&self, cancel: bool) -> usize {
        #[cfg(windows)]
        if let Some(window) = &self.winit_window {
            return native::request(window, cancel);
        }
        let _ = cancel;
        0
    }

    fn exit_status(&self) -> usize {
        if self.importing.is_some()
            || self.translating.is_some()
            || self.translate_batch.is_some()
            || self.translate_prepping
            || self.export_batch.is_some()
            || self.settings.backup_job.is_some()
            || self.settings.mig_running
            || self.folder_deleting.is_some()
            || !self.lan_saving.is_empty()
            || self.lan_import.is_some()
            || !self.org_write_ctx.is_empty()
            || crate::transfer::active_transfer().is_some()
        {
            BUSY
        } else if self.pending_show.is_some()
            || self.dc.is_some()
            || self.view_slots.show.is_some()
            || self
                .overlays
                .iter()
                .any(|o| matches!(o, Overlay::Present(_)))
        {
            SHOW
        } else {
            READY
        }
    }

    fn other_edits_open(&self) -> bool {
        self.folder_edit.is_some()
            || self.deck_title_edit.is_some()
            || self.overlays
            .iter()
            .any(|o| matches!(o, Overlay::Light(l) if l.note_edit.is_some()))
            || self
                .view_slots
                .notes
                .as_ref()
                .is_some_and(|n| n.editing.is_some() || n.edit_failed.is_some())
            || self
                .view_slots
                .normal
                .as_ref()
                .is_some_and(|n| n.note_edit.is_some() || n.order_changed)
            || self.showroom.stack.frames.iter().any(|f| {
                matches!(f,
                SrFrame::Deck(d) if deck_reorder_changed(d))
            })
            || self.content.stack.frames.iter().any(|f| {
                matches!(f,
                ContentFrame::Unit(u) if u.canonical.as_ref().is_some_and(|c| c.dialog.is_some()))
            })
    }

    fn has_open_edits(&self) -> bool {
        self.other_edits_open()
            || self
                .overlays
                .iter()
                .any(|o| matches!(o, Overlay::PageEdit(p) if p.dirty()))
    }

    pub(super) fn guard_root_close(&mut self, ctx: &egui::Context) {
        let status = self.exit_status();
        #[cfg(windows)]
        if self.exit_guard.published != status
            && self
                .winit_window
                .as_ref()
                .is_some_and(|w| native::publish(w, status))
        {
            self.exit_guard.published = status;
        }
        if !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        let request = self.setup_request(false);
        let confirmed = std::mem::take(&mut self.exit_guard.confirmed);
        let decision = decide(status, request, self.has_open_edits(), confirmed);
        if decision == Decision::Close {
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        if decision != Decision::Confirm {
            self.setup_request(true);
            if request == 0 {
                let text = if decision == Decision::Wait {
                    tr("任务正在进行，请等待完成后再退出启幕。")
                } else {
                    tr("正在放映，请先结束放映再退出启幕。")
                };
                self.say(text);
            }
            return;
        }
        if status == SHOW {
            // The installer explicitly confirmed ending the show. Restore
            // input to the root before asking about edits behind the show.
            self.pending_show = None;
            self.close_show_slot();
            self.overlays.retain(|o| !matches!(o, Overlay::Present(_)));
        }
        self.exit_guard.prompt = Some(request != 0);
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }

    pub(super) fn exit_prompt_ui(&mut self, ctx: &egui::Context) {
        let Some(updating) = self.exit_guard.prompt else {
            return;
        };
        if updating && self.setup_request(false) == 0 {
            self.exit_guard.prompt = None;
            return;
        }
        let can_save = !self.other_edits_open()
            && matches!(self.overlays.last(), Some(Overlay::PageEdit(p))
                if p.dirty() && !p.lock_lost && !p.save_as_open && p.canon.as_ref().is_some_and(|c| c.is_draft))
            && self
                .overlays
                .iter()
                .filter(|o| matches!(o, Overlay::PageEdit(p) if p.dirty()))
                .count()
                == 1;
        let mut cancel = false;
        let mut discard = false;
        let mut save = false;
        egui::Modal::new(egui::Id::unique("qimu_exit_guard")).show(ctx, |ui| {
            ui.set_width(410.0);
            ui.heading(tr("存在未保存的修改"));
            ui.add_space(8.0);
            ui.label(if can_save {
                tr("关闭启幕前是否保存当前草稿？放弃修改将丢失未保存的内容。")
            } else {
                tr("请返回编辑界面保存修改，或明确放弃所有未保存的内容。")
            });
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                cancel = ui
                    .button(if updating {
                        tr("取消更新")
                    } else {
                        tr("返回编辑")
                    })
                    .clicked();
                if can_save {
                    save = ui
                        .button(if updating {
                            tr("保存并继续")
                        } else {
                            tr("保存并退出")
                        })
                        .clicked();
                }
                discard = ui.button(tr("放弃修改并退出")).clicked();
            });
        });
        if cancel
            || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.setup_request(true);
            self.exit_guard.prompt = None;
        } else if save || discard {
            self.exit_guard.prompt = None;
            if self.exit_status() != READY || (save && (!can_save || !self.deckbar_save_block())) {
                self.setup_request(true);
                return;
            }
            self.exit_guard.confirmed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn update_never_bypasses_edits_or_tasks() {
        for request in [0, READY, SHOW] {
            assert_eq!(decide(BUSY, request, true, true), Decision::Wait);
            assert_eq!(decide(READY, request, true, false), Decision::Confirm);
        }
        assert_eq!(decide(READY, READY, false, false), Decision::Close);
        assert_eq!(decide(READY, 0, true, true), Decision::Close);
    }

    #[test]
    fn starting_a_show_after_the_prompt_invalidates_normal_consent() {
        assert_eq!(decide(SHOW, READY, false, false), Decision::ProtectShow);
        assert_eq!(decide(SHOW, 0, false, false), Decision::ProtectShow);
        assert_eq!(decide(SHOW, SHOW, true, false), Decision::Confirm);
        assert_eq!(decide(SHOW, SHOW, false, false), Decision::Close);
    }
}
