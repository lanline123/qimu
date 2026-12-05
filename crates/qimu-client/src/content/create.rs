use super::*;

// 新建与发布成块：加号卡、空白块、粘贴建块、字节发布。

impl App {
    /// Grid-end add card on the content page: blank block, or a block
    /// whose first version is pasted in from PowerPoint or WPS.
    pub(crate) fn content_add_card(&mut self, ui: &mut egui::Ui, card_w: f32, card_h: f32) {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(card_w, card_h), egui::Sense::click());
        ui.painter().rect_stroke(
            rect,
            6.0,
            egui::Stroke::new(1.0, palette_color(CARD_BORDER)),
            egui::StrokeKind::Middle,
        );
        let mut blank = resp.clicked();
        let mut paste = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(64.0);
                ui.label(
                    egui::RichText::new("+")
                        .size(34.0)
                        .color(palette_color(TEXT_FAINT)),
                );
                ui.label(
                    egui::RichText::new("新建模块")
                        .size(13.0)
                        .color(palette_color(TEXT_WEAK)),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    let w = ui.available_width();
                    ui.add_space((w - 196.0).max(0.0) / 2.0);
                    if ui
                        .add_sized(
                            [92.0, 28.0],
                            egui::Button::new(egui::RichText::new("新建空白块").size(11.5))
                                .fill(palette_color(BTN_BG))
                                .corner_radius(6),
                        )
                        .clicked()
                    {
                        blank = true;
                    }
                    if ui
                        .add_sized(
                            [104.0, 28.0],
                            egui::Button::new(egui::RichText::new("粘贴 PPT 页新建").size(11.5))
                                .fill(palette_color(BTN_BG))
                                .corner_radius(6),
                        )
                        .clicked()
                    {
                        paste = true;
                    }
                });
            });
        });
        // Same re-assertion as the empty-folder placeholder:
        // the scope above ends by assigning the parent cursor
        // from the child's min_rect, which is shorter than this
        // card — without this the flow would resume inside the
        // card's frame. (This function currently has no call
        // sites; the guard stays so the trap does not revive
        // with it.)
        ui.advance_cursor_after_rect(rect);
        if paste {
            self.create_unit_from_paste();
        } else if blank {
            self.create_blank_unit();
        }
    }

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

    // ---------------- PPT clipboard (PPT 剪贴板) ----------------
    //
    // The clipboard holds ONE fragment .pptx on disk plus a JSON
    // sidecar. Host interop goes through the bridge both ways:
    // capture (already shipped) reads slides the running host
    // (PowerPoint or WPS) put on the system clipboard; publish
    // (qimu-bridge) lets the host itself render the fragment onto
    // the system clipboard, because its slide format is a private
    // serialization. Copy/cut always fill the in-app clipboard;
    // the host leg is best-effort and the status message says
    // honestly whether it happened.

    pub(crate) fn unit_name(&self, uid: &str) -> String {
        for item in &self.units {
            if let Some(unit) = item.get("unit") {
                if s(unit, "id") == uid {
                    return s(unit, "name");
                }
            }
        }
        uid.to_string()
    }

    pub(crate) fn unit_latest_version(&self, uid: &str) -> Option<Value> {
        for item in &self.units {
            let Some(unit) = item.get("unit") else {
                continue;
            };
            if s(unit, "id") != uid {
                continue;
            }
            let rends = item.get("renditions")?.as_array()?;
            let latest = rends.first()?.get("latest")?;
            if !latest.is_object() || s(latest, "id").is_empty() {
                return None;
            }
            return Some(latest.clone());
        }
        None
    }

    pub(crate) fn unit_latest_version_id(&self, uid: &str) -> Option<String> {
        self.unit_latest_version(uid).map(|v| s(&v, "id"))
    }

    /// Page count of a block's lead rendition's latest version,
    /// from the wall list payload (the same `latest.page_count`
    /// the wall cards print). None when the block or its version
    /// is unknown.
    pub(crate) fn unit_latest_page_count(&self, uid: &str) -> Option<i64> {
        for item in &self.units {
            let Some(unit) = item.get("unit") else {
                continue;
            };
            if s(unit, "id") != uid {
                continue;
            }
            let rends = item.get("renditions")?.as_array()?;
            let latest = rends.first()?.get("latest")?;
            if !latest.is_object() {
                return None;
            }
            return Some(i(latest, "page_count"));
        }
        None
    }

    pub(crate) fn unit_lead_rendition(&self, uid: &str) -> Option<String> {
        for item in &self.units {
            let Some(unit) = item.get("unit") else {
                continue;
            };
            if s(unit, "id") != uid {
                continue;
            }
            let rends = item.get("renditions")?.as_array()?;
            let id = s(rends.first()?.get("rendition")?, "id");
            if id.is_empty() {
                return None;
            }
            return Some(id);
        }
        None
    }

    pub(crate) fn version_fragment_bytes(&mut self, vid: &str) -> Result<Vec<u8>, String> {
        let resp = self
            .call_work("GET", &format!("/v1/versions/{vid}/fragment"), None)
            .map_err(|e| format!("{e}"))?;
        let data = resp
            .get("data_base64")
            .and_then(|x| x.as_str())
            .ok_or("服务器未返回片段数据")?;
        b64d(data).map_err(|_| "片段数据损坏".to_string())
    }

}
