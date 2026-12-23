use super::*;

pub(super) struct ModalSpec<'a> {
    id: egui::Id,
    title: &'a str,
    subtitle: Option<&'a str>,
    icon: Option<ChromeIcon>,
    width: f32,
    dismissible: bool,
    header: bool,
    size: Option<&'a mut egui::Vec2>,
}

impl<'a> ModalSpec<'a> {
    pub(super) fn new(id: egui::Id, title: &'a str, icon: ChromeIcon) -> Self {
        Self {
            id,
            title,
            subtitle: None,
            icon: Some(icon),
            width: 560.0,
            dismissible: true,
            header: true,
            size: None,
        }
    }

    /// Drop the header icon chip: title, subtitle and the
    /// close × carry the header alone (the standard
    /// confirmation dialog's form, see `confirm` below).
    pub(super) fn no_icon(mut self) -> Self {
        self.icon = None;
        self
    }

    pub(super) fn subtitle(mut self, subtitle: &'a str) -> Self {
        self.subtitle = Some(subtitle);
        self
    }

    pub(super) fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// The non-dismissible form (converge batch 3): no
    /// header close mark is drawn, Escape is consumed
    /// inside `show`, and a backdrop click reaches
    /// nobody but the Modal's own `should_close` --
    /// which a caller of this form must never act on.
    /// The dialog then ends only through its own
    /// content (the forced password change is the
    /// standing seat: it must not be bypassable).
    /// Pairing this with `modal_kit::footer` would
    /// re-open a cancel path through `ui.close()`;
    /// do not.
    pub(super) fn non_dismissible(mut self) -> Self {
        self.dismissible = false;
        self
    }

    /// Drop the header row whole (title, icon chip and
    /// close mark): the content carries its own
    /// title, or none at all (the submission panel's
    /// off-face seat, the editor-opening status face).
    /// Dismissal still rides `should_close` unless
    /// `non_dismissible` is also set.
    pub(super) fn no_header(mut self) -> Self {
        self.header = false;
        self
    }

    /// The resizable form (converge batch 3): the
    /// caller owns the content size the way it owns
    /// the open state, seeded with the dialog's
    /// default size; `show` draws a drag grip at the
    /// content's bottom-right corner and writes the
    /// dragged size back through this reference, so
    /// the size survives across frames in the
    /// caller's own state. The width half overrides
    /// `width` while set.
    pub(super) fn resizable(mut self, size: &'a mut egui::Vec2) -> Self {
        self.size = Some(size);
        self
    }
}

pub(super) fn show<T>(
    ctx: &egui::Context,
    mut spec: ModalSpec<'_>,
    content: impl FnOnce(&mut egui::Ui) -> T,
) -> egui::ModalResponse<T> {
    if !spec.dismissible {
        // The non-dismissible form eats Escape here so
        // the press cannot fall through to whatever
        // layer renders after this dialog in the same
        // frame; the backdrop click is already the
        // Modal's own and lands only in should_close,
        // which this form's callers never act on.
        ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
        });
    }
    egui::Modal::new(spec.id)
        .backdrop_color(egui::Color32::from_black_alpha(150))
        .frame(
            egui::Frame::new()
                .fill(palette_color(PANEL_BG))
                .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
                .corner_radius(16)
                .inner_margin(egui::Margin::same(20))
                .shadow(egui::Shadow {
                    offset: [0, 16],
                    blur: 36,
                    spread: 0,
                    color: egui::Color32::from_black_alpha(90),
                }),
        )
        .show(ctx, |ui| {
            if let Some(size) = spec.size.as_deref() {
                ui.set_width(size.x);
                ui.set_min_height(size.y);
            } else {
                ui.set_width(spec.width);
            }
            if spec.header {
                ui.horizontal(|ui| {
                    if let Some(icon) = spec.icon {
                        let (icon_rect, _) =
                            ui.allocate_exact_size(egui::vec2(42.0, 42.0), egui::Sense::hover());
                        ui.painter()
                            .rect_filled(icon_rect, 10, palette_color(ACCENT_SOFT));
                        ChromeIcons.paint(ui, icon, icon_rect.center(), 20.0, ACCENT_DEEP);
                        ui.add_space(12.0);
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.label(dialog_title_text(spec.title));
                        if let Some(subtitle) = spec.subtitle {
                            ui.add(egui::Label::new(title_note_text(subtitle)).wrap());
                        }
                    });
                    if spec.dismissible {
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                let (rect, response) = ui.allocate_exact_size(
                                    egui::vec2(30.0, 30.0),
                                    egui::Sense::click(),
                                );
                                if response.hovered() {
                                    ui.painter().rect_filled(
                                        rect,
                                        7,
                                        palette_color(ICON_HOVER),
                                    );
                                }
                                // Q7: the close mark is a Tab
                                // seat; its focus is visible.
                                paint_focus_ring(ui, &response, 7.0);
                                ui.painter().text(
                                    rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "×",
                                    egui::FontId::proportional(20.0),
                                    palette_color(TEXT_WEAK),
                                );
                                if response.clicked() {
                                    ui.close();
                                }
                            },
                        );
                    }
                });
                ui.add_space(16.0);
            }
            let inner = content(ui);
            if let Some(size) = spec.size.as_deref_mut() {
                // The resize grip: painted over the
                // content's bottom-right corner, no
                // layout row of its own (the Window form
                // this replaces gripped the frame corner
                // the same way). The dragged size lands
                // in the caller's state and takes effect
                // next frame.
                let corner = ui.min_rect().max;
                let grip = egui::Rect::from_min_size(
                    corner - egui::vec2(18.0, 18.0),
                    egui::vec2(18.0, 18.0),
                );
                let response = ui.interact(
                    grip,
                    spec.id.with("modal-kit-resize-grip"),
                    egui::Sense::drag(),
                );
                let stroke = egui::Stroke::new(1.5, palette_color(TEXT_WEAK));
                for inset in [4.0, 8.0, 12.0] {
                    ui.painter().line_segment(
                        [
                            egui::pos2(corner.x - inset, corner.y - 2.0),
                            egui::pos2(corner.x - 2.0, corner.y - inset),
                        ],
                        stroke,
                    );
                }
                if response.dragged() {
                    let delta = response.drag_delta();
                    size.x = (size.x + delta.x).clamp(360.0, 1600.0);
                    size.y = (size.y + delta.y).clamp(240.0, 1200.0);
                }
            }
            inner
        })
}

pub(super) fn section_label(ui: &mut egui::Ui, text: &str) {
    ui.label(mini_title_text(text));
}

pub(super) fn choice_row(ui: &mut egui::Ui, title: &str, subtitle: &str, selected: bool) -> bool {
    ui.push_id(ui.scope_id().with((title, subtitle)), |ui| {
        let frame = egui::Frame::new()
            .fill(if selected {
                palette_color(SEL_BG)
            } else {
                palette_color(FIELD_BG)
            })
            .stroke(egui::Stroke::new(
                1.0,
                if selected {
                    ACCENT
                } else {
                    palette_color(FIELD_BORDER)
                },
            ))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(11, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (dot, _) =
                        ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
                    let center = dot.center();
                    ui.painter().circle_stroke(
                        center,
                        7.0,
                        egui::Stroke::new(
                            1.5,
                            if selected {
                                ACCENT
                            } else {
                                palette_color(TEXT_WEAK)
                            },
                        ),
                    );
                    if selected {
                        ui.painter().circle_filled(center, 4.0, ACCENT);
                    }
                    ui.add_space(9.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(
                            egui::RichText::new(title)
                                .strong()
                                .size(12.5)
                                .color(palette_color(TEXT_MAIN)),
                        );
                        if !subtitle.is_empty() {
                            ui.label(
                                egui::RichText::new(subtitle)
                                    .size(11.0)
                                    .color(palette_color(TEXT_WEAK)),
                            );
                        }
                    });
                });
            });
        let response = ui.interact(
            frame.response.rect,
            ui.scope_id().with("choice-row"),
            egui::Sense::click(),
        );
        if response.hovered() {
            ui.painter().rect_stroke(
                frame.response.rect,
                8,
                egui::Stroke::new(1.0, ACCENT_DEEP),
                egui::StrokeKind::Inside,
            );
        }
        response.clicked()
    })
    .inner
}

pub(super) fn footer(ui: &mut egui::Ui, primary_label: &str, primary_enabled: bool) -> bool {
    ui.add_space(14.0);
    ui.separator();
    ui.add_space(10.0);
    let mut submitted = false;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        // C07 (line WR): the form-dialog footer row is the
        // same standard .btn / .btn.primary pair as the
        // confirmation dialog's — h28, radius 6, 12.5px,
        // through the shared button family. The self-drawn
        // 104x32 / 76x32, radius 7 form that stood here (line
        // UY's named tail) is retired; the disabled primary
        // keeps its greyed read from the enabled wrapper,
        // as btn_default_enabled's callers read theirs.
        let primary = ui
            .add_enabled_ui(primary_enabled, |ui| q_primary_button(ui, primary_label))
            .inner;
        submitted = primary.clicked();
        if btn_weak(ui, tr("取消")).clicked() {
            ui.close();
        }
    });
    submitted
}

// ---------------------------------------------------------------------------
// The standard confirmation dialog (line US, user ruling
// 2026-12-06 21:43: a delete confirmation should be a
// modern modal, built once as the standard dialog component
// for every dialog). Every "title + body + confirm/cancel"
// prompt in the app renders through `confirm` below, on the
// same Modal surface as the form dialogs above: centered,
// scrimmed, rounded, the title in the shared title kit, and
// ONE dismissal semantics — cancel button, ×, backdrop
// click and Esc all mean Cancelled (egui::Modal's
// should_close). The destructive variant fills the confirm
// button with the shared danger color; one optional third
// answer rides the alt slot. Form dialogs with real content
// keep using `show` + `footer` — this component is the
// confirm-shaped shell of the same kit, and its content
// extension point for richer prompts is exactly that
// `show` path (a custom content closure over this frame).
// ---------------------------------------------------------------------------

/// One frame's answer from [`confirm`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ConfirmOutcome {
    /// Still open: no answer yet.
    Pending,
    /// The confirm button was clicked.
    Confirmed,
    /// The optional third answer (`ConfirmSpec::alt`) was
    /// clicked.
    Alt,
    /// Dismissed without an answer: cancel button, ×,
    /// backdrop click or Esc.
    Cancelled,
}

pub(super) struct ConfirmSpec<'a> {
    title: &'a str,
    body: &'a str,
    confirm_label: &'a str,
    danger: bool,
    alt_label: Option<&'a str>,
    icon: Option<ChromeIcon>,
    width: f32,
}

impl<'a> ConfirmSpec<'a> {
    pub(super) fn new(title: &'a str, body: &'a str, confirm_label: &'a str) -> Self {
        Self {
            title,
            body,
            confirm_label,
            danger: false,
            alt_label: None,
            icon: None,
            width: 360.0,
        }
    }

    /// The destructive-answer variant: the confirm button
    /// takes the shared danger fill (deletes, purges,
    /// discards).
    pub(super) fn danger(title: &'a str, body: &'a str, confirm_label: &'a str) -> Self {
        Self {
            danger: true,
            ..Self::new(title, body, confirm_label)
        }
    }

    /// A third, weak answer at the button row's left end
    /// (the edit-lock prompt's 只读打开 is the standing
    /// example); most prompts never set it and keep the
    /// two-button form.
    pub(super) fn alt(mut self, label: &'a str) -> Self {
        self.alt_label = Some(label);
        self
    }

    /// Show the header icon chip after all (the form
    /// dialogs' furniture); the confirm family defaults to
    /// no chip.
    pub(super) fn icon(mut self, icon: ChromeIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub(super) fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }
}

/// Draw the standard confirmation dialog for one frame and
/// report the user's answer. The caller owns the open
/// state (the same take / put-back idiom as the form
/// dialogs): call while the prompt is up, run the work on
/// Confirmed (or Alt), and drop the state on any terminal
/// outcome — Confirmed, Alt and Cancelled all end the
/// prompt; Pending keeps it for the next frame.
pub(super) fn confirm(ctx: &egui::Context, id: egui::Id, spec: ConfirmSpec<'_>) -> ConfirmOutcome {
    confirm_with_option(ctx,id,spec,None)
}

pub(super) fn confirm_with_option(ctx:&egui::Context,id:egui::Id,spec:ConfirmSpec<'_>,mut option:Option<(&mut bool,&str)>) -> ConfirmOutcome {
    let mut outcome = ConfirmOutcome::Pending;
    let mut modal = ModalSpec::new(id, spec.title, spec.icon.unwrap_or(ChromeIcon::Bell));
    if spec.icon.is_none() {
        modal = modal.no_icon();
    }
    let response = show(ctx, modal.width(spec.width), |ui| {
        let body = |ui: &mut egui::Ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(spec.body)
                        .size(13.5)
                        .color(palette_color(TEXT_MAIN)),
                )
                .wrap(),
            );
        };
        if spec.body.chars().count() > 250 {
            egui::ScrollArea::vertical().max_height(280.0).show(ui, body);
        } else {
            body(ui);
        }
        if let Some((checked,label))=option.take(){ui.checkbox(checked,label);}
        ui.add_space(14.0);
        ui.separator();
        ui.add_space(10.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            // C07 (line UY): the dialog button row is the
            // standard .btn / .btn.primary pair — h28,
            // radius 6, 12.5px — so the confirm dialog must
            // not self-draw fixed-size buttons (the old
            // 104x32 / 76x32, radius 7 form is gone).
            // danger takes the .del-pop .danger form (rose
            // fill, white, 800); the plain form is the
            // standard primary; cancel is the weak form, as
            // the old confirm_ui had it.
            let confirm_button = if spec.danger {
                btn_danger_strong(ui, spec.confirm_label)
            } else {
                q_primary_button(ui, spec.confirm_label)
            };
            if confirm_button.clicked() {
                outcome = ConfirmOutcome::Confirmed;
            }
            if btn_weak(ui, tr("取消")).clicked() {
                ui.close();
            }
            if let Some(alt_label) = spec.alt_label {
                if btn_weak(ui, alt_label).clicked() {
                    outcome = ConfirmOutcome::Alt;
                }
            }
        });
    });
    if outcome == ConfirmOutcome::Pending && response.should_close() {
        outcome = ConfirmOutcome::Cancelled;
    }
    outcome
}
