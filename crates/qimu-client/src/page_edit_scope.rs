//! Shared-page edit scope: the three-way choice offered
//! when an edit is saved against a page entity that more
//! than one reference points at (line B1b, 2026-12-19;
//! provenance: 我方新增 — the canonical model made the page
//! a single shared entity edited in place, and the standing
//! UI only warned that every reference would follow).
//!
//! The choice itself, its impact wording (read off the
//! page's live `reference_count`, the same count the #31
//! page card chip and the editor panel already show), the
//! dialog surface, and the wire adapter to the revision
//! core (line B1) live here; the face that owns the edit
//! form only arms a request and fires its act with the
//! picked scope. This module builds no revision table and
//! keeps no ledger — recording, forking and pending-publish
//! application are the core's.
//!
//! Wire contract with the core/dispatch seat (expected API,
//! B1 `PageEditScope`): the page-edit PUT
//! (`/v1/module-pages/{id}`) carries two extra fields —
//! `edit_scope` (`update_all` / `current_position_only` /
//! `pending_publish`, the core enum's `as_str` forms) and
//! `reference_id` (the reference the edit was made from;
//! required by the core for `current_position_only`) — and
//! the response echoes the applied `edit_scope`. The echo
//! is the acknowledgement this adapter checks: a backend
//! that does not know the field yet would apply the edit
//! update-all style and echo nothing, and that must never
//! be reported to the user as the narrower scope they
//! picked (see `scope_acknowledged`).

use super::*;

/// One of the three scopes a shared-page edit can land
/// under. `UpdateAll` is the default and the standing
/// behaviour: the shared entity is replaced in place and
/// every reference observes the edit.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(crate) enum PageEditScopeChoice {
    #[default]
    UpdateAll,
    /// Only the reference the edit was made from moves,
    /// onto a forked entity carrying the edit; the shared
    /// entity and every other reference stand untouched.
    CurrentPositionOnly,
    /// The edit is saved as the page's pending-publish
    /// revision; nothing presents it until a publish
    /// action applies it.
    PendingPublish,
}

impl PageEditScopeChoice {
    /// The three choices in dialog order, default first.
    pub(crate) const ALL: [Self; 3] = [
        Self::UpdateAll,
        Self::CurrentPositionOnly,
        Self::PendingPublish,
    ];

    /// The wire form: line B1 core `PageEditScope::as_str`.
    pub(crate) fn wire(self) -> &'static str {
        match self {
            Self::UpdateAll => "update_all",
            Self::CurrentPositionOnly => "current_position_only",
            Self::PendingPublish => "pending_publish",
        }
    }

    /// The dialog row's title.
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::UpdateAll => tr("更新所有引用（默认）"),
            Self::CurrentPositionOnly => tr("仅改当前位置"),
            Self::PendingPublish => tr("存为待发布修订"),
        }
    }

    /// The dialog row's impact line, sized by the page's
    /// live reference count: how many places each choice
    /// reaches, so the pick is made on the real blast
    /// radius, not on the option names alone.
    pub(crate) fn impact(self, reference_count: i64) -> String {
        let others = (reference_count - 1).max(0);
        match self {
            Self::UpdateAll => format!(
                "{} {reference_count} {}",
                tr("共"),
                tr("处引用将同步看到这次修改，包括正式版中的引用。")
            ),
            Self::CurrentPositionOnly => format!(
                "{} {others} {}",
                tr("只有当前位置改用修改后的页面；其余"),
                tr("处引用保持原样，互不影响。")
            ),
            Self::PendingPublish => format!(
                "{} {reference_count} {}",
                tr("修改先存为待发布修订，发布前共"),
                tr("处引用仍显示当前内容；发布时才生效。")
            ),
        }
    }

    /// The toast after the edit lands under this scope.
    pub(crate) fn landed_message(self, replaced_content: bool) -> String {
        match (self, replaced_content) {
            (Self::UpdateAll, false) => tr("已保存页面信息").to_string(),
            (Self::UpdateAll, true) => tr("已替换页面内容").to_string(),
            (Self::CurrentPositionOnly, _) => {
                tr("已保存：仅当前位置改用修改后的页面").to_string()
            }
            (Self::PendingPublish, _) => {
                tr("已存为待发布修订，发布时生效").to_string()
            }
        }
    }
}

/// Whether saving this page needs the three-way choice at
/// all: only a page more than one reference points at has
/// a scope question. A singly-referenced page saves
/// directly under the default, exactly as before.
pub(crate) fn needs_scope_choice(reference_count: i64) -> bool {
    reference_count > 1
}

/// Merge the scope fields into a page-edit PUT body (the
/// adapter's outbound half). `reference_id` is always sent:
/// the core requires it for `current_position_only` and
/// records it on the outcome otherwise.
pub(crate) fn merge_scope_fields(
    body: &mut Value,
    scope: PageEditScopeChoice,
    reference_id: &str,
) {
    if let Some(map) = body.as_object_mut() {
        map.insert(
            "edit_scope".to_string(),
            Value::String(scope.wire().to_string()),
        );
        map.insert(
            "reference_id".to_string(),
            Value::String(reference_id.to_string()),
        );
    }
}

/// The adapter's inbound half: did the backend confirm it
/// applied the picked scope? `update_all` needs no echo —
/// it is what every backend already does. The two narrower
/// scopes require the response to echo the same
/// `edit_scope`; without the echo the edit may have been
/// applied update-all style by a backend that does not
/// know the field yet, and the caller must say so instead
/// of claiming the narrower landing.
pub(crate) fn scope_acknowledged(
    response: &Value,
    scope: PageEditScopeChoice,
) -> bool {
    match scope {
        PageEditScopeChoice::UpdateAll => true,
        _ => {
            response.get("edit_scope").and_then(Value::as_str)
                == Some(scope.wire())
        }
    }
}

/// One frame's answer from [`show_scope_dialog`].
pub(crate) enum ScopeDialogOutcome {
    /// Still open; `selected` carries the current pick.
    Pending,
    /// The user confirmed the carried scope.
    Confirmed(PageEditScopeChoice),
    /// Cancelled, dismissed, or closed: nothing saves.
    Cancelled,
}

/// The three-way dialog, on the standard modal surface
/// (`modal_kit::show` + `footer`, the form-dialog family):
/// the shared-page fact first (the live reference count),
/// then the three scope rows with their impact lines, the
/// default pre-selected. Option rows follow the site card
/// caliber — corner radius 6, the selected row's outline
/// 1.5px in the accent, only the outline's colour and the
/// fill change with selection. No back affordance of its
/// own: dismissal is the modal family's (cancel / × /
/// backdrop / Esc), and the page-level return stays the
/// bottom bar's rightmost seat, untouched by this dialog.
pub(crate) fn show_scope_dialog(
    ctx: &egui::Context,
    page_title: &str,
    reference_count: i64,
    selected: &mut PageEditScopeChoice,
) -> ScopeDialogOutcome {
    let subtitle = if page_title.trim().is_empty() {
        format!(
            "{} {reference_count} {}",
            tr("此页面正在被多个位置引用（共"),
            tr("处）。保存前请选择这次修改的影响范围。")
        )
    } else {
        format!(
            "「{}」{} {reference_count} {}",
            page_title.trim(),
            tr("正在被多个位置引用（共"),
            tr("处）。保存前请选择这次修改的影响范围。")
        )
    };
    let mut submitted = false;
    let resp = crate::modal_kit::show(
        ctx,
        crate::modal_kit::ModalSpec::new(
            egui::Id::new("page-edit-scope"),
            tr("保存共享页面"),
            ChromeIcon::Merge,
        )
        .no_icon()
        .subtitle(&subtitle)
        .width(460.0),
        |ui| {
            for choice in PageEditScopeChoice::ALL {
                if scope_row(ui, choice, reference_count, *selected == choice) {
                    *selected = choice;
                }
                ui.add_space(6.0);
            }
            submitted = crate::modal_kit::footer(ui, tr("保存"), true);
        },
    );
    if submitted {
        ScopeDialogOutcome::Confirmed(*selected)
    } else if resp.should_close() {
        ScopeDialogOutcome::Cancelled
    } else {
        ScopeDialogOutcome::Pending
    }
}

/// One scope row: radio dot, title, impact line. Returns
/// true on the frame it is clicked.
fn scope_row(
    ui: &mut egui::Ui,
    choice: PageEditScopeChoice,
    reference_count: i64,
    selected: bool,
) -> bool {
    ui.push_id(choice.wire(), |ui| {
        let frame = egui::Frame::new()
            .fill(if selected {
                palette_color(SEL_BG)
            } else {
                palette_color(FIELD_BG)
            })
            .stroke(egui::Stroke::new(
                if selected { 1.5 } else { 1.0 },
                if selected {
                    ACCENT
                } else {
                    palette_color(FIELD_BORDER)
                },
            ))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(11, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (dot, _) = ui.allocate_exact_size(
                        egui::vec2(20.0, 20.0),
                        egui::Sense::hover(),
                    );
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
                            egui::RichText::new(choice.title())
                                .strong()
                                .size(12.5)
                                .color(palette_color(TEXT_MAIN)),
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(
                                    choice.impact(reference_count),
                                )
                                .size(11.0)
                                .color(palette_color(TEXT_WEAK)),
                            )
                            .wrap(),
                        );
                    });
                });
            });
        let response = ui.interact(
            frame.response.rect,
            ui.scope_id().with("page-edit-scope-row"),
            egui::Sense::click(),
        );
        if response.hovered() && !selected {
            ui.painter().rect_stroke(
                frame.response.rect,
                6,
                egui::Stroke::new(1.0, ACCENT_DEEP),
                egui::StrokeKind::Inside,
            );
        }
        response.clicked()
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_update_all_and_wire_forms_match_the_core() {
        // Line B1 core `PageEditScope::as_str` forms,
        // verbatim — the adapter's whole contract.
        assert_eq!(
            PageEditScopeChoice::default(),
            PageEditScopeChoice::UpdateAll
        );
        assert_eq!(PageEditScopeChoice::UpdateAll.wire(), "update_all");
        assert_eq!(
            PageEditScopeChoice::CurrentPositionOnly.wire(),
            "current_position_only"
        );
        assert_eq!(
            PageEditScopeChoice::PendingPublish.wire(),
            "pending_publish"
        );
        assert_eq!(PageEditScopeChoice::ALL[0], PageEditScopeChoice::default());
    }

    #[test]
    fn only_a_shared_page_asks_the_scope_question() {
        assert!(!needs_scope_choice(0));
        assert!(!needs_scope_choice(1));
        assert!(needs_scope_choice(2));
        assert!(needs_scope_choice(9));
    }

    #[test]
    fn impact_lines_are_sized_by_the_reference_count() {
        // Update-all and pending name the whole reach;
        // current-position-only names the untouched rest.
        assert!(PageEditScopeChoice::UpdateAll.impact(4).contains('4'));
        assert!(PageEditScopeChoice::PendingPublish.impact(4).contains('4'));
        let only = PageEditScopeChoice::CurrentPositionOnly.impact(4);
        assert!(only.contains('3'), "{only}");
        assert!(!only.contains('4'), "{only}");
    }

    #[test]
    fn scope_fields_merge_into_the_edit_body() {
        let mut body = json!({ "title": "t" });
        merge_scope_fields(
            &mut body,
            PageEditScopeChoice::CurrentPositionOnly,
            "ref-1",
        );
        assert_eq!(body["title"], "t");
        assert_eq!(body["edit_scope"], "current_position_only");
        assert_eq!(body["reference_id"], "ref-1");
    }

    #[test]
    fn narrower_scopes_require_the_backend_echo() {
        let silent = json!({ "page": { "id": "p1" } });
        assert!(scope_acknowledged(
            &silent,
            PageEditScopeChoice::UpdateAll
        ));
        assert!(!scope_acknowledged(
            &silent,
            PageEditScopeChoice::CurrentPositionOnly
        ));
        assert!(!scope_acknowledged(
            &silent,
            PageEditScopeChoice::PendingPublish
        ));
        let echoed = json!({ "edit_scope": "pending_publish" });
        assert!(scope_acknowledged(
            &echoed,
            PageEditScopeChoice::PendingPublish
        ));
        // An echo of a different scope is not an ack.
        assert!(!scope_acknowledged(
            &echoed,
            PageEditScopeChoice::CurrentPositionOnly
        ));
    }
}
