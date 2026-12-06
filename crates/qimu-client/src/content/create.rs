use super::*;

// 加号卡与块只读助手：新建/粘贴建块/字节发布已随 R0 抽到
// crate 根 unit_create.rs（中性安家），此处只剩墙面加号卡与
// unit_latest_* / unit_name / version_fragment_bytes 助手。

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
