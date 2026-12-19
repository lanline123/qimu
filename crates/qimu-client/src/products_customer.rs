//! 客户展示模式 (我方新增, 2026-12-19): a presentation
//! face over the standing product detail frame. No edit /
//! delete / review / internal-note / management seats
//! render, the window goes fullscreen, materials switch
//! continuously in list order and open through the
//! existing open paths (canonical faces, built-in PDF,
//! system default program for video / Office / image /
//! unknown kinds, browser for links). Exit sits at the
//! bottom bar's far right — the page-return seat's place
//! — and returns to the management face of the same
//! frame; no second page-level return is made. Material
//! kinds are an open set: unknown kinds label as 文件
//! and open externally, never error by themselves.

use super::*;

fn pd_customer_kind_label(kind: &str) -> &'static str {
    match kind.trim().to_ascii_lowercase().as_str() {
        "ppt" | "pptx" | "deck" | "index" | "presentation" | "slides" => "演示",
        "intro" | "text" => "介绍",
        "video" | "mp4" | "mov" => "视频",
        "image" | "photo" | "picture" | "png" | "jpg" | "jpeg" | "webp" => "照片",
        "pdf" => "PDF",
        "excel" | "xls" | "xlsx" | "sheet" | "spreadsheet" => "参数表",
        "word" | "doc" | "docx" | "office" => "方案",
        "model3d" | "3d" => "3D",
        "link" | "url" | "web" => "链接",
        _ => "文件",
    }
}

impl App {
    pub(super) fn pd_customer_active(&self) -> bool {
        self.page == Page::Products
            && matches!(
                self.products.stack.top(),
                ProductsFrame::Detail(d) if d.customer_mode
            )
    }

    pub(super) fn pd_enter_customer(&mut self, st: &mut ProductDetailState) {
        st.customer_mode = true;
        st.customer_idx = 0;
        st.info_editing = false;
        st.add_mat_open = false;
        st.folder_name_open = None;
        st.confirm_delete_material.clear();
        st.confirm_delete_product = false;
        if let Some(ctx) = &self.egui_ctx {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        }
    }

    fn pd_exit_customer(&mut self, st: &mut ProductDetailState) {
        st.customer_mode = false;
        if let Some(ctx) = &self.egui_ctx {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
    }

    /// The customer presentation face. Returns the
    /// pd_detail close flag (always false: exit returns
    /// to the management face of the same frame).
    pub(super) fn pd_customer_body(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut ProductDetailState,
    ) -> bool {
        let product = st.detail["product"].clone();
        let materials = st.detail["materials"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if st.customer_idx >= materials.len() {
            st.customer_idx = materials.len().saturating_sub(1);
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.pd_exit_customer(st);
            return false;
        }
        if ui.input(|i| i.key_pressed(egui::Key::ArrowRight))
            && st.customer_idx + 1 < materials.len()
        {
            st.customer_idx += 1;
        }
        if ui.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
            st.customer_idx = st.customer_idx.saturating_sub(1);
        }

        ui.label(std_title_text(&s(&product, "name")));
        let intro = s(&product, "intro");
        if !intro.is_empty() {
            ui.add_space(4.0);
            ui.add(egui::Label::new(egui::RichText::new(intro).size(13.0)).wrap());
        }
        ui.add_space(14.0);

        let mut open_idx: Option<usize> = None;
        ui.horizontal_top(|ui| {
            // Continuous material rail: every material in
            // standing order, one click to switch.
            ui.vertical(|ui| {
                ui.set_width(240.0);
                ui.set_min_width(240.0);
                egui::ScrollArea::vertical()
                    .id_salt("pd-customer-rail")
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for (idx, m) in materials.iter().enumerate() {
                            let title = {
                                let t = s(m, "title");
                                if t.is_empty() {
                                    tr(pd_customer_kind_label(&s(m, "kind")))
                                        .to_string()
                                } else {
                                    t
                                }
                            };
                            let label = format!(
                                "{} · {}",
                                tr(pd_customer_kind_label(&s(m, "kind"))),
                                title
                            );
                            if ui
                                .selectable_label(idx == st.customer_idx, label)
                                .clicked()
                            {
                                st.customer_idx = idx;
                            }
                        }
                        if materials.is_empty() {
                            ui.label(
                                egui::RichText::new(tr("暂无材料"))
                                    .size(12.5)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                        }
                    });
            });
            ui.add_space(18.0);
            ui.vertical(|ui| {
                let cover_ref = s(&product, "cover_ref");
                if !cover_ref.is_empty() {
                    let cover_w = 480.0f32.min(ui.available_width());
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(cover_w, cover_w * 9.0 / 16.0),
                        egui::Sense::hover(),
                    );
                    self.pd_paint_cover(ui, &cover_ref, rect, false);
                    ui.add_space(14.0);
                }
                if let Some(m) = materials.get(st.customer_idx) {
                    ui.horizontal(|ui| {
                        chip(
                            ui,
                            tr(pd_customer_kind_label(&s(m, "kind"))),
                            palette_color(CHIP_GRAY_FG),
                            CHIP_GRAY_BG,
                        );
                        let title = s(m, "title");
                        if !title.is_empty() {
                            ui.label(mini_title_text(title));
                        }
                    });
                    ui.add_space(10.0);
                    if matches!(s(m, "kind").as_str(), "intro" | "text") {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(s(m, "body")).size(13.5),
                            )
                            .wrap(),
                        );
                    } else if q_primary_button(ui, tr("打开")).clicked() {
                        open_idx = Some(st.customer_idx);
                    }
                }
            });
        });

        // Bottom bar: switch + language on the left/centre,
        // exit at the far right (the return seat's place).
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            if btn_default(ui, tr("上一份")).clicked() {
                st.customer_idx = st.customer_idx.saturating_sub(1);
            }
            if btn_default(ui, tr("下一份")).clicked()
                && st.customer_idx + 1 < materials.len()
            {
                st.customer_idx += 1;
            }
            if !materials.is_empty() {
                ui.label(
                    egui::RichText::new(format!(
                        "{} / {}",
                        st.customer_idx + 1,
                        materials.len()
                    ))
                    .size(12.0)
                    .color(palette_color(TEXT_WEAK)),
                );
            }
            // Language switch rides the standing product
            // switch; applied after the frame is restored
            // (pd_main_body), because the switch reads the
            // stack top.
            let langs = st.lang_avail.clone().unwrap_or_default();
            if !langs.is_empty() {
                ui.add_space(12.0);
                if ui
                    .selectable_label(st.view_lang.is_none(), tr("原文"))
                    .clicked()
                {
                    st.customer_lang_pending = Some(None);
                }
                for lang in &langs {
                    let name = self.lang_list_name(lang);
                    if ui
                        .selectable_label(
                            st.view_lang.as_deref() == Some(lang.as_str()),
                            name,
                        )
                        .clicked()
                    {
                        st.customer_lang_pending = Some(Some(lang.clone()));
                    }
                }
            }
            ui.with_layout(
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if btn_default(ui, tr("退出客户展示")).clicked() {
                        self.pd_exit_customer(st);
                    }
                },
            );
        });

        if let Some(idx) = open_idx {
            if let Some(m) = materials.get(idx).cloned() {
                // Existing open paths only; unknown kinds
                // fall to the external-open arm there.
                self.pd_open_material(st, &m);
            }
        }
        false
    }
}
