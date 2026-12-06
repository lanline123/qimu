//! 模块新建与字节发布（中性安家，六阶段 R0）：空白新建、粘贴新建
//! 与「字节 → 新块首版」发布咽喉。原住 content/create.rs，因
//! host_capture（外部捕获落地）等旧墙之外的调用方共用而抽出；
//! 方法本体与行为逐字不变，调用方仍以 App 方法形式使用。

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
        // Duplicate guard (paste dedup, DESIGN §6 + ruling
        // 2026-12-02 10:39): this entry is a whole-form
        // landing — the fragment publishes filtered of its
        // duplicate pages, and an all-duplicate fragment
        // creates nothing at all.
        let mut dup_note: Option<String> = None;
        let bytes = match self.group_paste_plan(&bytes) {
            GroupPastePlan::AsIs => bytes,
            GroupPastePlan::Filtered {
                bytes: kept,
                hits,
                total,
            } => {
                dup_note = Some(paste_group_dup_say(total, hits.len()));
                kept
            }
            GroupPastePlan::AllDuplicate { hits, total } => {
                self.say(paste_group_dup_say(total, hits.len()));
                return;
            }
        };
        if let Some(uid) =
            self.publish_bytes_as_unit(&bytes, "未命名模块", "剪贴板粘贴新建", None)
        {
            // Undo (Ctrl+Z): the pasted block files into the
            // trash (see UndoAction::CreatedUnits).
            self.push_undo(
                "粘贴新建模块".to_string(),
                UndoAction::CreatedUnits { ids: vec![uid.clone()] },
            );
            self.msg = dup_note.unwrap_or_else(|| "已粘贴新建模块".to_string());
            // Phase-1 (design §3.1 point 8): same read-after-
            // write shape as point 7.
            self.changed_now(Change::Units);
            self.open_unit_detail(&uid);
        }
    }

    /// Create a content block from raw PPTX bytes and publish them
    /// as its first version. Shared by 粘贴新建 and every clipboard
    /// paste path. Returns the new unit id; failures land in
    /// `self.msg`.
    ///
    /// `lang` is the source version's effective language when the
    /// fragment came from an in-app version (paste-language fix,
    /// user ruling 2026-12-05): the new block is then born in
    /// that language — its `lead_lang` at creation and the
    /// publish's rendition language both take it, so the first
    /// version row is stamped with the language its pages
    /// actually speak. None keeps the standing default verbatim
    /// (no lead_lang in the create body, "zh" at publish): the
    /// host-capture and fixture routes have no in-app source to
    /// attribute, and their landing must not change.
    pub(crate) fn publish_bytes_as_unit(
        &mut self,
        bytes: &[u8],
        name: &str,
        note: &str,
        lang: Option<&str>,
    ) -> Option<String> {
        let folder = self
            .content
            .folder_filter
            .clone()
            .filter(|f| !f.is_empty());
        self.publish_bytes_as_unit_to(bytes, name, note, folder, lang)
    }

    /// publish_bytes_as_unit with an explicit home folder
    /// (None = the library root): 解除组合 lands the split
    /// single-page blocks in the original block's own folder,
    /// not in whatever folder the wall happens to target.
    pub(crate) fn publish_bytes_as_unit_to(
        &mut self,
        bytes: &[u8],
        name: &str,
        note: &str,
        folder_id: Option<String>,
        lang: Option<&str>,
    ) -> Option<String> {
        let mut create_body = json!({
            "name": name,
            "group_id": self.content.import_group,
            "folder_id": folder_id,
        });
        if let Some(l) = lang {
            // The block's lead language is its source's: names
            // and fallbacks keyed on the lead language then
            // agree with the version line born below.
            create_body["lead_lang"] = json!(l);
        }
        let created = self.call_work("POST", "/v1/units", Some(create_body));
        let uid = match created {
            Ok(v) => {
                if !s(&v, "id").is_empty() {
                    s(&v, "id")
                } else {
                    s(&v.get("unit").cloned().unwrap_or(json!({})), "id")
                }
            }
            Err(e) => {
                // Paste log + voice (pastefix2b): the
                // publish choke point's failures were bare
                // msg writes — on the paste routes an
                // identical repeat would never re-display.
                // They go through say() now; the text (and
                // so the msg every caller reads afterwards)
                // is unchanged.
                paste_log("publish", &format!("create unit failed: {e}"));
                self.say(format!("新建失败：{e}"));
                return None;
            }
        };
        if uid.is_empty() {
            paste_log("publish", "create unit failed: no id in response");
            self.say("新建失败：服务器未返回模块");
            return None;
        }
        match self.call_work(
            "POST",
            &format!("/v1/units/{uid}/publish"),
            Some(json!({
                "data_base64": b64e(bytes),
                "form": "标准",
                "lang": lang.unwrap_or("zh"),
                "bump": "minor",
                "note": note,
            })),
        ) {
            Ok(_) => Some(uid),
            Err(e) => {
                paste_log("publish", &format!("publish unit failed: {e}"));
                self.say(format!("发布失败：{e}"));
                None
            }
        }
    }
}
