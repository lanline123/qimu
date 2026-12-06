//! 模块新建（中性安家，六阶段 R0）：空白新建与粘贴新建。
//! 原住 content/create.rs，因 host_capture（外部捕获落地）
//! 等旧墙之外的调用方共用而抽出；调用方仍以 App 方法形式
//! 使用。粘贴新建的落地在六阶段 R4 改走 canonical 内核
//! （land_paste_fragment）；原「字节 → 旧块首版」发布咽喉
//! （publish_bytes_as_unit）随旧剪贴板域一并退役。

use super::*;

impl App {
    pub(crate) fn create_blank_unit(&mut self) {
        if !self.need_identity_local("新建模块") {
            return;
        }
        let r = self.call_work(
            "POST",
            "/v1/units",
            Some(json!({
                "name": "未命名模块",
                "group_id": self.content.import_group,
                // The uncategorized sidebar row carries the
                // Some("") sentinel; normalize it to None here
                // (same rule as the import funnel) so no
                // empty-string folder id ever goes down.
                "folder_id": self.content.folder_filter.clone().filter(|f| !f.is_empty()),
            })),
        );
        match r {
            Ok(v) => {
                let id = if !s(&v, "id").is_empty() {
                    s(&v, "id")
                } else {
                    s(&v.get("unit").cloned().unwrap_or(json!({})), "id")
                };
                // Phase-1 (design §3.1 point 7): read-after-
                // write — the detail open below navigates from
                // the refreshed list, so consume at once.
                self.changed_now(Change::Units);
                if !id.is_empty() {
                    self.open_unit_detail(&id);
                }
            }
            Err(e) => self.msg = format!("新建失败：{e}"),
        }
    }

    /// Paste path: capture the slides copied in PowerPoint or WPS
    /// through the bridge, create a block and publish the fragment
    /// as its first version. QIMU_PASTE_FRAGMENT points at a prepared
    /// fragment file and stands in for the bridge capture in
    /// headless verification.
    pub(crate) fn create_unit_from_paste(&mut self) {
        if !self.need_identity_local("粘贴新建") {
            return;
        }
        let mut from_bridge = false;
        // The bridge leg goes through the capture gate (paste
        // hardening 2026-12-02): this button used to call the
        // bridge synchronously on the UI thread — the same
        // freeze class as the paste buttons. The headless
        // fixture stays synchronous (it is a plain file read,
        // no COM). The gate's detailed outcome maps onto this
        // path's plain-capture contract: Captured is the pair,
        // NoHost / NoSlides are the old Ok(None), Err is Err —
        // and an Err now returns with its own message instead
        // of falling through to the "copy something first"
        // line, which used to overwrite it (a real capture
        // error misreported as "you copied nothing").
        let fixture: Option<std::path::PathBuf> = std::env::var("QIMU_PASTE_FRAGMENT")
            .ok()
            .map(std::path::PathBuf::from)
            .filter(|p| p.exists());
        let frag: Option<std::path::PathBuf> = match fixture {
            Some(p) => Some(p),
            None => match self.capture_gate(Some(ClipResume::PasteNew)) {
                CaptureGate::Pending => return,
                CaptureGate::Outcome(Ok(qimu_bridge::CaptureOutcome::Captured(
                    path,
                    _host,
                ))) => {
                    from_bridge = true;
                    Some(path)
                }
                CaptureGate::Outcome(Ok(qimu_bridge::CaptureOutcome::NoHost))
                | CaptureGate::Outcome(Ok(qimu_bridge::CaptureOutcome::NoSlides(_))) => {
                    None
                }
                CaptureGate::Outcome(Err(e)) => {
                    self.msg = craft_i18n::fmt(
                        tr("无法读取 PowerPoint / WPS 剪贴板：{e}"),
                        &[("e", &e)],
                    );
                    return;
                }
            },
        };
        let Some(path) = frag else {
            self.msg = tr("先在 PowerPoint 或 WPS 里复制页面，再点「粘贴 PPT 页新建」").into();
            return;
        };
        let read = std::fs::read(&path);
        if from_bridge {
            // Audit2 E-L2: bridge captures are one-shot temps (the
            // QIMU_PASTE_FRAGMENT fixture file is the caller's own
            // and is never deleted).
            let _ = std::fs::remove_file(&path);
        }
        let Ok(bytes) = read else {
            self.msg = "读取粘贴片段失败".into();
            return;
        };
        // Line R4: the landing runs through the canonical
        // kernel (the SR1-d / G7 funnel): the fragment's
        // pages become shared entities + references in a
        // fresh draft module, fingerprint-identical pages
        // reusing the entities the library already holds.
        // The legacy whole-form duplicate filter
        // (group_paste_plan) and the legacy-unit publish
        // (publish_bytes_as_unit) retired with the legacy
        // clipboard domain (ruling D3) — under the kernel,
        // duplicates are shared references inside the new
        // draft, not pages dropped on the floor, and the
        // draft this entry opens is a canonical module, not
        // the retired face's placeholder. The landing is
        // atomic: a fragment either lands whole or leaves
        // nothing behind. (Its old-Undo producer —
        // CreatedUnits over the minted legacy unit — retires
        // with the migration; canonical creations are not
        // old-Undo citizens, ruling D4's accounting.)
        let Some(local) = self.local.clone() else {
            self.msg = "粘贴失败：本地库不可用".into();
            return;
        };
        match local.land_paste_fragment("未命名模块", &bytes, None) {
            Ok(landing) => {
                self.msg = "已粘贴新建模块".to_string();
                self.changed_now(Change::Units);
                self.open_unit_detail(&landing.module_id);
            }
            Err(e) => self.say(format!("粘贴失败：{e}")),
        }
    }
}
