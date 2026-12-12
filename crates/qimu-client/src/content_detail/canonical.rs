use super::*;

use crate::page_history::{RefOpRecord, PAGE_REF_HISTORY};
// ----------------------------------------------------------------
use crate::page_ref_state::{
    ClipItem, ClipOp, ListId, PasteOutcome, PasteTargetPlan, WorkspaceKind,
};
use qimu_core::module_model::PageReferenceSnapshot;
use std::collections::HashMap;
// #31 canonical face (phase-4 line D): when the opened unit is
// a canonical module, the whole detail body renders from the
// CanonicalUnit snapshot below and EVERY read/write goes
// through the canonical local-dispatcher routes
// (/v1/modules, /v1/module-versions, /v1/module-pages). The
// old-model detail payload, rendition rows and page bindings
// are never loaded for such a frame — the old paths stay in
// the tree for the other faces until phase 6 removes them.
//
// Model recap (handover + rulings 2026-12-05/06): a version
// is one object (stable id; the number is a business label),
// each version owns one page group per language, languages
// are not bound to each other, pages are global shared
// entities reached through references (ordering and the
// reference count live on the reference side), drafts are
// independent and multiple, formalizing asks the three-tier
// increment, moving a formal renumbers through the same
// dialog while merging never asks, deletion goes to the
// recycle bin and restore may renumber on collision.
// ----------------------------------------------------------------

/// One language group of one canonical version, as the #31
/// face needs it: the language code and its page-group id.
#[derive(Clone)]
pub(crate) struct CanonicalLanguage {
    pub language: String,
    pub page_group_id: String,
}

/// One canonical version on the version wall.
#[derive(Clone)]
pub(crate) struct CanonicalVersion {
    pub id: String,
    /// "draft" | "formal" (VersionKind's wire form).
    pub kind: String,
    /// Formal versions only; drafts carry none.
    pub number: Option<String>,
    /// The version's user-given card name (schema 20, user
    /// ruling 2026-12-11), as the versions read carried it.
    /// Empty means unnamed — the card's first line falls
    /// back to `label()`, and the number keeps the tag
    /// row's leading chip either way.
    pub name: String,
    pub position: i64,
    pub languages: Vec<CanonicalLanguage>,
    /// Page count per language group, as the version detail
    /// read carried it (line UD — the version cards' tag
    /// row pairs each group with its count, line VF).
    /// Empty until that read lands (the versions list
    /// itself carries none).
    pub page_counts: Vec<(String, usize)>,
    /// The version's review mark source ("machine" /
    /// "manual"), as the version detail read carried it
    /// (line UD — the version card's chip). The mark itself
    /// lives in core's version_review_marks (line SR2-b);
    /// this is only its display copy.
    pub review_mark: Option<String>,
}

impl CanonicalVersion {
    pub(crate) fn is_formal(&self) -> bool {
        self.kind == "formal"
    }
    /// The wall label: the number for a formal version, the
    /// standing draft word otherwise.
    pub(crate) fn label(&self) -> String {
        match &self.number {
            Some(n) if self.is_formal() => format!("v{n}"),
            _ => tr("草稿").to_string(),
        }
    }
    /// The card's first line (user ruling 2026-12-11): the
    /// version's name, not its number — the number rides
    /// the tag row's leading chip. Unnamed versions fall
    /// back to the label, the standing first line.
    pub(crate) fn display_name(&self) -> String {
        if self.name.trim().is_empty() {
            self.label()
        } else {
            self.name.clone()
        }
    }
}

/// One page row of the shown language group: the shared
/// entity's data plus this reference's own identity and
/// ordering (handover §2.2/§2.3 — the two never mix).
///
/// SEAM (page-reference spec 2026-12-06 §4/§6/§12): the
/// unified clipboard / target / history layer identifies
/// pages by `reference_id` (never by entity id alone, never
/// by array index) and identifies this list as
/// (module_id, version_id, language group). The rows here
/// carry exactly those identities; selection and target
/// state attach to the face when that layer lands.
#[derive(Clone)]
pub(crate) struct CanonicalPage {
    /// Page entity id (stable, global).
    pub id: String,
    /// This reference's id (the delete/reorder handle).
    pub reference_id: String,
    pub group_id: String,
    pub position: i64,
    pub content_hash: String,
    pub title: String,
    pub description: String,
    /// Speaker notes (讲稿) on the entity's canonical content
    /// record, as the pages read carried them (line N1).
    pub notes_text: String,
    /// The entity's content fingerprints, as the pages read
    /// carried them from its canonical content record (line
    /// P5-1): the §9.2 snapshot enrichment below passes them
    /// through, so a history restore that resurrects the
    /// entity writes them back and the entity re-enters exact
    /// fingerprint reuse.
    pub fingerprint: String,
    pub text_fp: String,
    pub loose_fp: String,
    /// How this reference's landing in its language group was
    /// decided (design V2 §5, line P5-6): 'explicit' / 'auto' /
    /// 'manual', as the pages read carried it. The §9.2
    /// snapshot enrichment below passes it through, so a
    /// history restore writes the reference back with its own
    /// provenance instead of a default.
    pub provenance: String,
    /// Live references across all modules and versions —
    /// the §6.3 shared-edit notice reads this.
    pub reference_count: i64,
}

/// The canonical face's one remaining inline panel (line
/// WV, user ruling 2026-12-07 01:14): the page editor, a
/// text-field form that cannot live in a menu. Every other
/// former panel retired into the cards' right-click menus
/// and the standard modal family — the formalize / move
/// increment picks are menu submenus now, the version
/// merge picks fire their act directly with no
/// confirmation (user ruling 2026-12-07 13:27, line YK),
/// the page merge pick rides
/// `CanonicalUnit::page_merge_pick` through
/// modal_kit::confirm, and the text-input operations ride
/// `CanonicalUnit::group_input` through modal_kit::show.
pub(crate) enum CanonicalDialog {
    /// Page editor for one shared entity: metadata plus the
    /// canonical content channel (GET/PUT
    /// /v1/module-pages/{id}[/content]).
    EditPage { page_id: String },
}

/// A text-input operation whose entry moved into a card's
/// right-click menu (line WV): the menu names the operation,
/// the standard form modal (modal_kit::show) collects the
/// one text field it needs, and the confirm fires the same
/// act the retired section-row button fired.
#[derive(Clone)]
pub(crate) enum CanonicalGroupInput {
    /// Add a language group to the named version (the field
    /// is `CanonicalUnit::new_language`).
    AddLanguage { version_id: String },
    /// Create a blank page in the shown group (the field is
    /// `CanonicalUnit::new_page_title`).
    NewPage,
    /// Reference an existing page entity into the shown
    /// group by id (the field is `CanonicalUnit::ref_page_id`).
    ReferencePage,
    /// Save the shown page selection as a lightweight
    /// assembly (line ZC): the field is
    /// `CanonicalUnit::assembly_name`; the payload is the
    /// selection in shown order at confirm time.
    NewAssembly,
    /// Rename a version (user ruling 2026-12-11): the
    /// version card's right-click 重命名 seat; the field
    /// is `CanonicalUnit::version_name`, seeded with the
    /// card's current name when the menu item fires.
    RenameVersion { version_id: String },
}

/// Deferred outcomes of one canonical body draw, executed
/// after the draw (the DetailAct discipline: the draw
/// borrows the frame, the store work runs after).
pub(crate) enum CanonicalAct {
    SelectVersion(String),
    /// Pin this version as the module's in-use version
    /// (line YC, user ruling 2026-12-07 12:37): the version
    /// cards' 使用 button. The write lands in core
    /// (POST /v1/modules/{id}/in-use-pin); the face's
    /// selection follows the pin, so the pinned version is
    /// the one the face presents.
    PinInUse(String),
    /// Clear the module's in-use pin (line YC): the version
    /// section's 保持最新 button. The module returns to
    /// the automatic mode and the face's selection follows
    /// the derived in-use version.
    ClearInUsePin,
    Formalize {
        version_id: String,
        increment: &'static str,
    },
    MoveVersion {
        version_id: String,
        ordered_ids: Vec<String>,
        increment: Option<&'static str>,
    },
    Merge {
        subject_id: String,
        consumed_id: String,
    },
    /// Register the marked versions in the app clipboard as
    /// a copy payload (line L4): (module, version) items in
    /// mark order — the SS4.5 unit as ruled 2026-12-06 01:21.
    ClipCopyVersions {
        version_ids: Vec<String>,
    },
    /// The same registration as a cut. Pasting into #20
    /// still downgrades to a copy (SS4.5: versions never
    /// leave their module); the registration is all the cut
    /// ever is on this wall.
    ClipCutVersions {
        version_ids: Vec<String>,
    },
    TrashVersion(String),
    RestoreVersion(String),
    PurgeVersion(String),
    AddPage {
        version_id: String,
        language: String,
        title: String,
    },
    ReferencePage {
        version_id: String,
        language: String,
        page_id: String,
    },
    RemoveReference(String),
    /// Save the shown page selection as a lightweight
    /// assembly (line ZC): the selected entities in shown
    /// order become the assembly's reference list through
    /// POST /v1/module-assemblies. The assembly is a local
    /// working collection — no version slot, no commit —
    /// managed from the 文件 → 拼装 panel.
    CreateAssembly {
        name: String,
        page_ids: Vec<String>,
    },
    /// Merge one page entity into another (line P5-7, design
    /// V2 §2): every reference to the loser repoints to the
    /// winner through POST /v1/module-pages/merge; the loser
    /// entity itself is kept as the merged variant.
    MergePages { winner_id: String, loser_id: String },
    AddLanguage {
        version_id: String,
        language: String,
    },
    /// Write a version's card name (user ruling
    /// 2026-12-11): POST /v1/module-versions/{id}/rename.
    RenameVersion {
        version_id: String,
        name: String,
    },
    RemoveLanguage {
        version_id: String,
        language: String,
    },
    ReorderPages {
        version_id: String,
        language: String,
        ordered_reference_ids: Vec<String>,
    },
    OpenPageEditor {
        page_id: String,
    },
    /// Drill into one page of a version: the #105
    /// canonical light over that version's presented
    /// group, landing on the named slot — the page
    /// cards' double-click seat (the clicked slot) and
    /// the version cards' (slot 0, after selecting the
    /// version). Site-wide card gesture: single click
    /// selects, double click drills. The page-entity
    /// editor above stays on the page card's right-click
    /// 编辑… item only.
    OpenPageLight {
        version_id: String,
        slot: usize,
    },
    /// Open the #106 full editor on one version's presented
    /// language group (line VN — the canonical editor trio):
    /// the runner builds the CanonEditorSpec from the face's
    /// snapshot and hands it to the editor's canonical open;
    /// the editor session, not this face, owns everything
    /// from there.
    OpenFullEditor {
        version_id: String,
    },
    SavePageMeta {
        page_id: String,
        content_hash: String,
        title: String,
        description: String,
        notes_text: String,
    },
    ReplacePageContent {
        page_id: String,
        data_base64: String,
        title: String,
        description: String,
        notes_text: String,
    },
}

/// One armed card drag's press record on the canonical
/// face (line WK, the CardPress discipline): the dragged
/// card's id with its title, grip and size for the shared
/// drag ghost. Both the page wall's and the version wall's
/// drags carry it — one drag record shape for the one
/// shared feedback layer.
#[derive(Clone)]
pub(crate) struct CanonCardDrag {
    pub id: String,
    pub title: String,
    pub grab: egui::Vec2,
    pub size: egui::Vec2,
}

/// The canonical face's whole state: the loaded snapshot
/// plus the face's own session fields. Reloads rebuild the
/// snapshot half and carry the session half over (see
/// `preserve_session_from`).
pub(crate) struct CanonicalUnit {
    /// False when the opened id is not a canonical module:
    /// the face renders the not-migrated notice and nothing
    /// else — #31 no longer falls back to the old model.
    pub found: bool,
    pub load_error: String,
    /// The module record as the route returned it.
    pub module: Value,
    /// Active versions in wall order (position order; the
    /// route already excludes trashed and consumed ones).
    pub versions: Vec<CanonicalVersion>,
    /// Recycle-bin versions of this module.
    pub trashed: Vec<CanonicalVersion>,
    pub selected_version: Option<String>,
    // No per-instance presentation language (line L2 / spec
    // SS2.2): the shown group is whatever the global
    // content-language preference resolves to for the selected
    // version; `pages_language` records that landing.
    /// Pages of the selected version's shown language group.
    pub pages: Vec<CanonicalPage>,
    /// The language the pages read actually resolved to
    /// (after the base-language fallback chain).
    pub pages_language: String,
    /// True when the resolved language is not the requested
    /// one (the read fell back along the base chain).
    pub pages_fallback: bool,
    /// Page count per language of the selected version.
    pub page_counts: Vec<(String, usize)>,
    // ---- session fields (survive snapshot reloads) ----
    pub dialog: Option<CanonicalDialog>,
    /// Two-step purge: the trashed version id whose purge is
    /// armed (the next click on it executes).
    pub purge_armed: Option<String>,
    /// Versions marked for the app clipboard (line L4), in
    /// click order: the SS4.5 payload's selection. The wall's
    /// mark toggle writes it, the copy/cut buttons register
    /// it; the clipboard itself lives on the App (page_ref),
    /// never here.
    pub clip_version_selection: Vec<String>,
    /// The manual page merge awaiting its survivor pick
    /// (line WV, line P5-7's pair): the two selected page
    /// entities, answered through the standard
    /// confirmation modal — merging never auto-picks a
    /// winner, the user names the entity that survives
    /// (design V2 §2).
    pub page_merge_pick: Option<(String, String)>,
    /// The text-input operation a card menu opened (line
    /// WV): while it stands, the standard form modal
    /// collects its field; its buffers are the standing
    /// `new_language` / `new_page_title` / `ref_page_id`
    /// fields below.
    pub group_input: Option<CanonicalGroupInput>,
    /// The version card being dragged (line VB), as its
    /// press record (line WK): set at drag start, spent by
    /// the drop check over another version card, cleared
    /// when the pointer releases. Session-transient — a
    /// snapshot reload drops it with the gesture.
    pub version_drag: Option<CanonCardDrag>,
    /// The page card being dragged (line VB), as its
    /// press record (line WK) — the page twin of
    /// `version_drag`, by reference id.
    pub page_drag: Option<CanonCardDrag>,
    /// Page references currently selected on this face
    /// (line W): a membership set, nothing more — no
    /// click order is recorded (user ruling 2026-12-07
    /// 09:57, line YA: the page mark set and its order
    /// mechanism retired). Every consumer that works the
    /// selection (the clipboard chords, the delete seats,
    /// the picked-refs export, the full editor's entry
    /// page) takes it in the shown group's presentation
    /// order, through `selected_in_shown_order`.
    /// Selection is by reference ID, never by row index
    /// (§2.4), and belongs to one page group:
    /// `selection_group` names it, and the draw voids the
    /// selection when the shown group differs.
    pub selected_refs: Vec<String>,
    pub selection_group: String,
    pub new_page_title: String,
    pub ref_page_id: String,
    pub new_language: String,
    /// The name field of the save-as-assembly input
    /// (line ZC): the page menu's 存为拼装 seat collects
    /// it through the group-input modal.
    pub assembly_name: String,
    /// The name field of the version rename input (user
    /// ruling 2026-12-11): the version card menu's 重命名
    /// seat collects it through the group-input modal,
    /// seeded with the card's current name.
    pub version_name: String,
    pub edit_title: String,
    pub edit_desc: String,
    pub edit_notes: String,
    /// Byte size of the edited page's canonical content, as
    /// read through the content route when the editor opened
    /// (None until that read lands).
    pub edit_content_size: Option<usize>,
    /// The page editor panel owes the viewport a scroll
    /// (line XA): armed by the editor-open act, carried
    /// over the act's snapshot reload, and spent by the
    /// panel's first render. The panel stands below the
    /// version wall, so an opening that lands off-screen
    /// reads as no opening at all.
    pub edit_panel_scroll_pending: bool,
    /// Version card rects from the previous frame, by
    /// version id (line YA): the version cards carry one
    /// clickable face button (the tag row's 使用 / 在用
    /// seat), so their gesture signals are allocated
    /// BEFORE the card renders, over the rect the last
    /// frame left — the site-wide stop-propagation
    /// discipline for card-face buttons (line XF's
    /// card_rects faces): the card's own button keeps its
    /// rect in the hit test, and the signals never read
    /// the button's clicks as card clicks.
    pub version_card_rects: HashMap<String, egui::Rect>,
}

impl CanonicalUnit {
    pub(crate) fn not_found(error: String) -> Self {
        Self {
            found: false,
            load_error: error,
            module: Value::Null,
            versions: Vec::new(),
            trashed: Vec::new(),
            selected_version: None,
            pages: Vec::new(),
            pages_language: String::new(),
            pages_fallback: false,
            page_counts: Vec::new(),
            dialog: None,
            purge_armed: None,
            clip_version_selection: Vec::new(),
            page_merge_pick: None,
            group_input: None,
            version_drag: None,
            page_drag: None,
            selected_refs: Vec::new(),
            selection_group: String::new(),
            new_page_title: String::new(),
            ref_page_id: String::new(),
            new_language: String::new(),
            assembly_name: String::new(),
            version_name: String::new(),
            edit_title: String::new(),
            edit_desc: String::new(),
            edit_notes: String::new(),
            edit_content_size: None,
            edit_panel_scroll_pending: false,
            version_card_rects: HashMap::new(),
        }
    }

    pub(crate) fn selected(&self) -> Option<&CanonicalVersion> {
        self.selected_version
            .as_ref()
            .and_then(|id| self.versions.iter().find(|v| &v.id == id))
    }

    /// Carry the session fields of a previous snapshot into
    /// this fresh one, dropping what the new data voids (a
    /// dialog naming a version or page that no longer
    /// exists, a selection that is gone).
    pub(crate) fn preserve_session_from(&mut self, old: &CanonicalUnit) {
        self.new_page_title = old.new_page_title.clone();
        self.ref_page_id = old.ref_page_id.clone();
        self.new_language = old.new_language.clone();
        if let Some(id) = &old.selected_version {
            if self.versions.iter().any(|v| &v.id == id) {
                self.selected_version = Some(id.clone());
            }
        }
        self.dialog = match &old.dialog {
            Some(CanonicalDialog::EditPage { page_id }) => {
                if self.pages.iter().any(|p| &p.id == page_id) {
                    self.edit_title = old.edit_title.clone();
                    self.edit_desc = old.edit_desc.clone();
                    self.edit_notes = old.edit_notes.clone();
                    self.edit_content_size = old.edit_content_size;
                    self.edit_panel_scroll_pending = old.edit_panel_scroll_pending;
                    Some(CanonicalDialog::EditPage {
                        page_id: page_id.clone(),
                    })
                } else {
                    None
                }
            }
            None => None,
        };
        // The page-merge survivor pick (line WV)
        // carries over while both named entities still
        // stand in the shown group; the merge
        // confirmation and the group-input modal are
        // transient prompts and do not survive a reload.
        self.page_merge_pick = match &old.page_merge_pick {
            Some((first_id, second_id))
                if self.pages.iter().any(|p| &p.id == first_id)
                    && self.pages.iter().any(|p| &p.id == second_id) =>
            {
                Some((first_id.clone(), second_id.clone()))
            }
            _ => None,
        };
        if let Some(id) = &old.purge_armed {
            if self.trashed.iter().any(|v| &v.id == id) {
                self.purge_armed = Some(id.clone());
            }
        }
        self.clip_version_selection = old
            .clip_version_selection
            .iter()
            .filter(|id| self.versions.iter().any(|v| &v.id == *id))
            .cloned()
            .collect();
        // Page-reference selection (line W) carries over
        // verbatim; the draw reconciles it against the shown
        // group and rows (a group switch or a vanished row
        // voids the stale half there).
        self.selected_refs = old.selected_refs.clone();
        self.selection_group = old.selection_group.clone();
        // Card geometry carries as it stands (line YA):
        // the version cards' gesture read rides the
        // previous frame's rects, and a reload must not
        // blank them for a frame — the draw prunes the
        // ids the new wall no longer holds.
        self.version_card_rects = old.version_card_rects.clone();
    }

    /// Drop the whole session half for a content-language
    /// preference rebuild (language spec 2026-12-06 §五,
    /// line L3): selections clear, any open dialog ends —
    /// the page editor included, so its unsaved buffers
    /// (title / description / notes) are discarded with it,
    /// never committed and never carried into the new
    /// language's group — and the add-page panel's input
    /// drafts go with them. The snapshot half (module,
    /// versions, the selected version, the shown pages) is
    /// NOT touched here: the caller's reload re-resolves
    /// the pages under the new preference, and its
    /// `preserve_session_from` then carries exactly this
    /// cleared session over, so the cleared state is what
    /// survives the rebuild.
    pub(crate) fn clear_session_for_language_rebuild(&mut self) {
        self.dialog = None;
        self.purge_armed = None;
        self.page_merge_pick = None;
        self.group_input = None;
        self.version_drag = None;
        self.page_drag = None;
        self.clip_version_selection.clear();
        self.selected_refs.clear();
        self.selection_group.clear();
        self.new_page_title.clear();
        self.ref_page_id.clear();
        self.new_language.clear();
        self.edit_title.clear();
        self.edit_desc.clear();
        self.edit_notes.clear();
        self.edit_content_size = None;
        self.edit_panel_scroll_pending = false;
    }

    /// The shown language group's id: the (version,
    /// language) group the page rows belong to. Falls back
    /// to the first row's group when the group reads empty.
    pub(crate) fn current_group_id(&self) -> Option<String> {
        let version = self.selected()?;
        version
            .languages
            .iter()
            .find(|l| l.language == self.pages_language)
            .map(|l| l.page_group_id.clone())
            .or_else(|| self.pages.first().map(|p| p.group_id.clone()))
    }

    /// This face's page-list identity for the state layer
    /// (§6.2): workspace kind + the group id as the key.
    pub(crate) fn page_list_id(&self) -> Option<ListId> {
        self.current_group_id().map(|g| {
            ListId::new(WorkspaceKind::UnitDetail, format!("group:{g}"))
        })
    }

    /// Toggle one reference in the selection (line YA:
    /// membership only — a re-click removes it; the set
    /// records no order, and consumers read the selection
    /// back in the shown group's presentation order).
    pub(crate) fn toggle_ref_selection(&mut self, reference_id: &str) {
        if let Some(pos) = self
            .selected_refs
            .iter()
            .position(|r| r == reference_id)
        {
            self.selected_refs.remove(pos);
        } else {
            self.selected_refs.push(reference_id.to_string());
        }
    }

    /// The selected pages in the shown group's
    /// presentation order (line YA): the one order every
    /// selection consumer works in, now that the
    /// selection itself records no click order (user
    /// ruling 2026-12-07 09:57).
    pub(crate) fn selected_in_shown_order(&self) -> Vec<&CanonicalPage> {
        self.pages
            .iter()
            .filter(|p| self.selected_refs.iter().any(|r| r == &p.reference_id))
            .collect()
    }
}

// ----------------------------------------------------------------
// Pure assembly (the testable half): route payloads in,
// render data out. Field names follow the core model's
// serde shapes verbatim (module_model.rs).
// ----------------------------------------------------------------

pub(crate) fn canonical_version_from(v: &Value) -> CanonicalVersion {
    CanonicalVersion {
        id: s(v, "id"),
        kind: s(v, "kind"),
        number: v
            .get("number")
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty())
            .map(str::to_string),
        name: s(v, "name"),
        position: i(v, "position"),
        languages: Vec::new(),
        page_counts: Vec::new(),
        review_mark: None,
    }
}

/// The version detail read's per-language page counts
/// (line UD): [{language, page_count}] in group order.
pub(crate) fn canonical_page_counts_from(
    resp: &Value,
) -> Vec<(String, usize)> {
    resp.get("page_counts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|c| {
            (
                s(c, "language"),
                i(c, "page_count").max(0) as usize,
            )
        })
        .collect()
}

/// The version detail read's review mark (line UD): the
/// mark's source wording, None when the version carries
/// no mark.
pub(crate) fn canonical_review_mark_from(resp: &Value) -> Option<String> {
    resp.get("review_mark")
        .and_then(|m| m.get("source"))
        .and_then(Value::as_str)
        .filter(|x| !x.is_empty())
        .map(str::to_string)
}

pub(crate) fn canonical_versions_from(resp: &Value) -> Vec<CanonicalVersion> {
    resp.get("versions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(canonical_version_from)
        .collect()
}

pub(crate) fn canonical_languages_from(resp: &Value) -> Vec<CanonicalLanguage> {
    resp.get("languages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|l| CanonicalLanguage {
            language: s(l, "language"),
            page_group_id: s(l, "page_group_id"),
        })
        .collect()
}

/// The pages read's render data: the resolved language, the
/// fallback flag and the page rows (entity fields and
/// reference fields kept apart, §2.2/§2.3).
pub(crate) fn canonical_pages_from(
    resp: &Value,
) -> (String, bool, Vec<CanonicalPage>) {
    let pages = resp
        .get("pages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|p| CanonicalPage {
            id: s(p, "id"),
            reference_id: s(p, "reference_id"),
            group_id: s(p, "group_id"),
            position: i(p, "position"),
            content_hash: s(p, "content_hash"),
            title: s(p, "title"),
            description: s(p, "description"),
            notes_text: s(p, "notes_text"),
            fingerprint: s(p, "fingerprint"),
            text_fp: s(p, "text_fp"),
            loose_fp: s(p, "loose_fp"),
            provenance: {
                let v = s(p, "provenance");
                if v.is_empty() { "auto".to_string() } else { v }
            },
            reference_count: i(p, "reference_count"),
        })
        .collect();
    (
        s(resp, "language"),
        resp.get("fallback").and_then(Value::as_bool).unwrap_or(false),
        pages,
    )
}

/// The face's default selection: the formal version with
/// the greatest number (the module's current formal head);
/// with no formal version, the first version in wall order.
/// Drafts never outrank a formal version here — a draft is
/// work in progress, not the module's face.
pub(crate) fn canonical_default_version(
    versions: &[CanonicalVersion],
) -> Option<String> {
    let mut best: Option<(&CanonicalVersion, qimu_core::semver::SemVer)> = None;
    for v in versions {
        if !v.is_formal() {
            continue;
        }
        let Some(number) = &v.number else { continue };
        let Ok(parsed) = qimu_core::semver::SemVer::parse(number) else {
            continue;
        };
        if best.is_none_or(|(_, b)| parsed > b) {
            best = Some((v, parsed));
        }
    }
    best.map(|(v, _)| v.id.clone())
        .or_else(|| versions.first().map(|v| v.id.clone()))
}

/// The module record's pinned in-use version ID (line YC),
/// read off the module payload the snapshot carries; None
/// in the automatic mode （保持最新） and on payloads that
/// predate the field.
pub(crate) fn canonical_pinned_in_use(module: &Value) -> Option<&str> {
    module
        .get("pinned_in_use_version_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
}

/// The module's in-use version on this face (line YC, user
/// ruling 2026-12-07 12:37): the pinned version while a pin
/// stands, the derived default above otherwise. Core's
/// resolution is the authority — it validates the pin
/// against the module's active formal set on every read —
/// and the listing this face holds is that same active set
/// (trashed and consumed rows never reach it), so a pin
/// naming a listed formal version IS core's answer; any
/// other pin value falls back to the derivation exactly as
/// core's read does.
pub(crate) fn canonical_in_use_version(
    versions: &[CanonicalVersion],
    pinned: Option<&str>,
) -> Option<String> {
    if let Some(pinned) = pinned {
        if versions.iter().any(|v| v.id == pinned && v.is_formal()) {
            return Some(pinned.to_string());
        }
    }
    canonical_default_version(versions)
}

/// The detail payload the shared frame chrome (header) reads
/// for a canonical frame: the module record under "unit" so
/// the standing header renders its name and description; no
/// "renditions" — the old body stays empty by construction.
pub(crate) fn canonical_detail_payload(cu: &CanonicalUnit) -> Value {
    let module = &cu.module;
    json!({
        "unit": {
            "id": s(module, "id"),
            "name": s(module, "name"),
            "description": s(module, "description"),
        },
        "module": module.clone(),
        "versions": cu.versions.iter().map(|v| json!({
            "id": v.id,
            "kind": v.kind,
            "number": v.number,
            "position": v.position,
            "languages": v.languages.iter().map(|l| l.language.clone()).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

/// The bottom bar's view target for a canonical module
/// frame (line VB, user ruling 2026-12-06 22:53: the five
/// views' only entry is the bottom bar): the ACTIVE
/// version's shown-language pages as a Pages target, so
/// the bar's 缩略图 / 普通 seats — and the target's own
/// enablement — resolve the canonical face exactly as
/// they resolve a showroom deck. The legacy seat chain
/// (resolve_unit_bar_version) reads the frame detail's
/// renditions, which a canonical payload never carries,
/// so without this seat every bar view button stands
/// grey on #31. 播放 / 演示者 / 备注 take their canonical
/// channels in the bar's click arms (the hosted show
/// assembles from local material; the notes slot reads
/// the canonical pages) — this target is what lights
/// them.
/// The notes view's construction parts over one snapshot
/// (line WC, factored out of the top frame's seat): the
/// view title, the shown group's pages as view pages, the
/// page titles, and the note references keyed back to the
/// canonical pages — an edit in the notes view writes the
/// canonical page's notes. `None` when the snapshot has no
/// selected version or the shown group is empty.
pub(crate) fn canonical_notes_parts(
    cu: &CanonicalUnit,
) -> Option<(
    String,
    Vec<ShowroomPage>,
    Vec<String>,
    HashMap<(String, usize), CanonNoteRef>,
)> {
    let version = cu.selected()?;
    if cu.pages.is_empty() {
        return None;
    }
    let view_title = format!("{} · {}", s(&cu.module, "name"), version.label());
    let view_pages: Vec<ShowroomPage> = cu
        .pages
        .iter()
        .enumerate()
        .map(|(slot, p)| ShowroomPage {
            version_id: version.id.clone(),
            slot,
            note: p.notes_text.clone(),
        })
        .collect();
    let titles: Vec<String> = cu.pages.iter().map(|p| p.title.clone()).collect();
    let mut canon_notes: HashMap<(String, usize), CanonNoteRef> = HashMap::new();
    for (slot, p) in cu.pages.iter().enumerate() {
        canon_notes.insert(
            (version.id.clone(), slot),
            CanonNoteRef {
                page_id: p.id.clone(),
                reference_id: p.reference_id.clone(),
                content_hash: p.content_hash.clone(),
                title: p.title.clone(),
                description: p.description.clone(),
            },
        );
    }
    Some((view_title, view_pages, titles, canon_notes))
}

pub(crate) fn canonical_pages_bar_target(
    cu: &CanonicalUnit,
) -> Option<crate::BarViewTarget> {
    let version = cu.selected()?;
    if cu.pages.is_empty() {
        return None;
    }
    Some(crate::BarViewTarget::Pages {
        title: format!("{} · {}", s(&cu.module, "name"), version.label()),
        pages: cu
            .pages
            .iter()
            .enumerate()
            .map(|(slot, p)| crate::ShowroomPage {
                version_id: version.id.clone(),
                slot,
                note: p.notes_text.clone(),
            })
            .collect(),
    })
}

// ----------------------------------------------------------------
// App side: probe, snapshot loading, act execution. Every
// call goes through call_work onto the canonical routes.
// ----------------------------------------------------------------

impl App {
    /// Full snapshot load: module + versions, the recycle
    /// bin, every version's language groups, and the shown
    /// version's pages (per-language counts included). `keep`
    /// is the previous snapshot whose session fields and
    /// still-valid selections carry over.
    pub(crate) fn load_canonical_snapshot(
        &mut self,
        unit_id: &str,
        keep: Option<&CanonicalUnit>,
    ) -> Result<CanonicalUnit, String> {
        // Face-level bin interception (line XT-6, gap G5):
        // the core's module read stays a raw loader (line
        // XT-1 left it so deliberately), so a module
        // standing in the module bin still answers the
        // detail read below — but its versions all sit in
        // the version bin, and the snapshot would present
        // an empty shell as if it were live stock. The
        // face refuses it here instead: an open lands the
        // not-found face with the bin named, and a reload
        // keeps the standing snapshot under the standing
        // failed-load discipline.
        if self
            .call_work("GET", "/v1/modules/trashed", None)
            .ok()
            .and_then(|v| {
                v.get("modules").and_then(Value::as_array).cloned()
            })
            .is_some_and(|rows| rows.iter().any(|m| s(m, "id") == unit_id))
        {
            return Err(tr("该模块已在回收站").to_string());
        }
        let resp = self
            .call_work("GET", &format!("/v1/modules/{unit_id}"), None)
            .map_err(|e| e.to_string())?;
        let module = resp.get("module").cloned().unwrap_or(Value::Null);
        if module.is_null() {
            return Err(tr("模块不存在").to_string());
        }
        let mut versions = canonical_versions_from(&resp);
        // Language groups per version (one bounded read per
        // version; a module's version count is small).
        for v in &mut versions {
            let vid = v.id.clone();
            if let Ok(lresp) = self.call_work(
                "GET",
                &format!("/v1/module-versions/{vid}"),
                None,
            ) {
                v.languages = canonical_languages_from(&lresp);
                // The version cards' presentation facts ride
                // the same read (line UD).
                v.page_counts = canonical_page_counts_from(&lresp);
                v.review_mark = canonical_review_mark_from(&lresp);
            }
        }
        let trashed = self
            .call_work(
                "GET",
                &format!("/v1/modules/{unit_id}/trashed-versions"),
                None,
            )
            .map(|r| canonical_versions_from(&r))
            .unwrap_or_default();
        let mut cu = CanonicalUnit {
            found: true,
            load_error: String::new(),
            module,
            versions,
            trashed,
            selected_version: None,
            pages: Vec::new(),
            pages_language: String::new(),
            pages_fallback: false,
            page_counts: Vec::new(),
            dialog: None,
            purge_armed: None,
            clip_version_selection: Vec::new(),
            page_merge_pick: None,
            group_input: None,
            version_drag: None,
            page_drag: None,
            selected_refs: Vec::new(),
            selection_group: String::new(),
            new_page_title: String::new(),
            ref_page_id: String::new(),
            new_language: String::new(),
            assembly_name: String::new(),
            version_name: String::new(),
            edit_title: String::new(),
            edit_desc: String::new(),
            edit_notes: String::new(),
            edit_content_size: None,
            edit_panel_scroll_pending: false,
            version_card_rects: HashMap::new(),
        };
        // The previous snapshot's selected version carries
        // FIRST, on its own: the pages fill below reads the
        // selection, so the pick must stand before it runs.
        if let Some(old) = keep {
            if let Some(id) = &old.selected_version {
                if cu.versions.iter().any(|v| &v.id == id) {
                    cu.selected_version = Some(id.clone());
                }
            }
        }
        if cu.selected_version.is_none() {
            // The default landing is the module's in-use
            // version (line VB, carried to the dual mode by
            // line YC): the pinned version while a pin
            // stands, the derived greatest formal otherwise.
            cu.selected_version =
                canonical_in_use_version(&cu.versions, canonical_pinned_in_use(&cu.module));
        }
        self.fill_canonical_pages(&mut cu);
        // The rest of the session carries only AFTER the
        // fill: `preserve_session_from` judges the page
        // editor dialog and the merge pick against the
        // fresh snapshot's pages, and before this line
        // those pages are still empty — carrying earlier
        // dropped the editor on every act reload, however
        // it was opened (line YA: the page cards' double
        // click fired, the act set the dialog, and this
        // same reload discarded it, so the panel never
        // rendered and the drill read as dead).
        if let Some(old) = keep {
            cu.preserve_session_from(old);
        }
        Ok(cu)
    }

    /// A snapshot pinned to one seat version (line WC):
    /// the #30 wall's view and export seats present the
    /// version the wall card resolves (the latest
    /// resolution, or the draft cover), which is not
    /// always the snapshot's default selection — load,
    /// then re-point the selection at the seat version
    /// and refill its pages through the same read the
    /// default selection spends. A seat version the
    /// module no longer holds leaves the default
    /// selection standing.
    pub(crate) fn canonical_snapshot_for_seat(
        &mut self,
        module_id: &str,
        version_id: &str,
    ) -> Option<CanonicalUnit> {
        let mut cu = self.load_canonical_snapshot(module_id, None).ok()?;
        if cu.selected_version.as_deref() != Some(version_id)
            && cu.versions.iter().any(|v| v.id == version_id)
        {
            cu.selected_version = Some(version_id.to_string());
            self.fill_canonical_pages(&mut cu);
        }
        Some(cu)
    }

    /// (Re)read the shown version's pages: counts for every
    /// language group of the version, rows for the shown one.
    /// The read asks for the global content-language preference
    /// (line L2 / spec SS2.2 — this face keeps no language
    /// of its own) and the route resolves it along the
    /// base-language chain; the version's first group remains
    /// only as the last resort when no preference is known.
    fn fill_canonical_pages(&mut self, cu: &mut CanonicalUnit) {
        let Some(version) = cu.selected().cloned() else {
            cu.pages.clear();
            cu.page_counts.clear();
            return;
        };
        let requested = {
            let pref = self.pref_lang();
            if !pref.is_empty() {
                pref
            } else {
                version
                    .languages
                    .first()
                    .map(|g| g.language.clone())
                    .unwrap_or_default()
            }
        };
        cu.page_counts.clear();
        cu.pages.clear();
        cu.pages_language.clear();
        cu.pages_fallback = false;
        for group in &version.languages {
            let path = format!(
                "/v1/module-versions/{}/pages?language={}",
                version.id, group.language
            );
            match self.call_work("GET", &path, None) {
                Ok(resp) => {
                    let (resolved, fallback, pages) = canonical_pages_from(&resp);
                    cu.page_counts.push((group.language.clone(), pages.len()));
                    if group.language == requested && resolved == group.language {
                        cu.pages = pages;
                        cu.pages_language = resolved;
                        cu.pages_fallback = fallback;
                    }
                }
                Err(_) => {
                    cu.page_counts.push((group.language.clone(), 0));
                }
            }
        }
        // The requested language may not be a group of this
        // version at all: one resolved read names what the
        // base-language chain lands on (§3.3).
        if cu.pages_language.is_empty() && !requested.is_empty() {
            let path = format!(
                "/v1/module-versions/{}/pages?language={}",
                version.id, requested
            );
            if let Ok(resp) = self.call_work("GET", &path, None) {
                let (resolved, fallback, pages) = canonical_pages_from(&resp);
                cu.pages = pages;
                cu.pages_language = resolved;
                cu.pages_fallback = fallback;
            }
        }
    }

    /// Reload the canonical snapshot into the unit's frame
    /// (the reload_unit_detail canonical branch and the act
    /// runner both land here).
    pub(crate) fn reload_canonical_frame(&mut self, unit_id: &str) {
        let old_snapshot = match self.content.stack.top_mut() {
            ContentFrame::Unit(st) if st.unit_id == unit_id => st.canonical.take(),
            _ => None,
        };
        let loaded = self.load_canonical_snapshot(unit_id, old_snapshot.as_ref());
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.unit_id == unit_id {
                match loaded {
                    Ok(cu) => {
                        st.detail = canonical_detail_payload(&cu);
                        st.canonical = Some(cu);
                    }
                    Err(e) => {
                        // Keep the previous snapshot rather than
                        // blanking the face on a transient read
                        // failure.
                        match old_snapshot {
                            Some(old) => {
                                st.canonical = Some(old);
                            }
                            None => {
                                st.canonical = Some(CanonicalUnit::not_found(e));
                            }
                        }
                    }
                }
            }
        }
    }

    /// Reload the canonical snapshot of the unit frame
    /// named `unit_id`, wherever it stands in the content
    /// stack (line L3's language rebuild walks suspended
    /// frames too, not just the top one
    /// `reload_canonical_frame` serves). The landing
    /// discipline is the standing one's: the previous
    /// snapshot's session fields carry over through the
    /// load (the rebuild clears them first, so the cleared
    /// state is what carries), and a failed load puts the
    /// previous snapshot back rather than blanking the
    /// face — only a frame that never held a snapshot
    /// lands the not-found face.
    pub(crate) fn reload_canonical_frame_by_id(&mut self, unit_id: &str) {
        let mut taken: Option<CanonicalUnit> = None;
        for frame in self.content.stack.iter_mut() {
            if let ContentFrame::Unit(st) = frame {
                if st.unit_id == unit_id {
                    taken = st.canonical.take();
                    break;
                }
            }
        }
        let Some(old) = taken else {
            return;
        };
        match self.load_canonical_snapshot(unit_id, Some(&old)) {
            Ok(cu) => {
                let payload = canonical_detail_payload(&cu);
                for frame in self.content.stack.iter_mut() {
                    if let ContentFrame::Unit(st) = frame {
                        if st.unit_id == unit_id {
                            st.detail = payload.clone();
                            st.canonical = Some(cu);
                            break;
                        }
                    }
                }
            }
            Err(_) => {
                for frame in self.content.stack.iter_mut() {
                    if let ContentFrame::Unit(st) = frame {
                        if st.unit_id == unit_id {
                            st.canonical = Some(old);
                            break;
                        }
                    }
                }
            }
        }
    }

    /// Execute one deferred canonical act: the route call,
    /// its toast, and the snapshot reload that follows every
    /// successful write. Session-only acts mutate the drawn
    /// frame's snapshot directly (`st` — during the draw the
    /// frame is out of the stack, the standing reload
    /// discipline carries the rest).
    ///
    /// SEAM (page-reference spec 2026-12-06 §8.3/§12/§13.14):
    /// this runner is the ONE dispatch point for the
    /// canonical face's page-reference mutations
    /// (ReferencePage / RemoveReference / ReorderPages /
    /// AddPage). The unified Page Reference Operation
    /// Service has landed (line W): RemoveReference and
    /// ReorderPages run through it (and record history);
    /// ReferencePage / AddPage stay on their creation
    /// routes — creating a page or a first reference is not
    /// a clipboard operation. Copy / cut / paste / delete /
    /// undo / redo gestures funnel through the sibling
    /// runner `run_canonical_ref_act`, which never touches
    /// this face's dialog state.
    /// Merge `consumed_id` into `subject_id` (the subject
    /// survives, the consumed version is spent) — the one
    /// POST behind the version card's 合并到 menu, the
    /// card drag, and the toolbar's 发起合并 seat (toolbar
    /// fix 2026-12-12). Returns the receipt line; the
    /// caller reloads its face.
    pub(crate) fn merge_version_into(
        &mut self,
        subject_id: &str,
        consumed_id: &str,
    ) -> Result<String, String> {
        self.call_work(
            "POST",
            "/v1/module-versions/merge",
            Some(json!({
                "subject_version_id": subject_id,
                "consumed_version_ids": [consumed_id],
            })),
        )
        .map_err(|e| e.to_string())?;
        Ok(tr("已合并，被合并版本已消耗").to_string())
    }

    pub(crate) fn run_canonical_act(
        &mut self,
        unit_id: &str,
        st: &mut UnitState,
        act: CanonicalAct,
    ) {
        // Only the editor-open act leaves a dialog standing;
        // every other successful act closes the face's panel
        // before the reload (whose session carry-over would
        // otherwise resurrect it).
        let opens_editor = matches!(
            act,
            CanonicalAct::OpenPageEditor { .. }
                | CanonicalAct::OpenPageLight { .. }
                | CanonicalAct::OpenFullEditor { .. }
        );
        let result: Result<Option<String>, String> = (|| {
            match act {
                CanonicalAct::SelectVersion(version_id) => {
                    // Clicking a version card activates that
                    // version for the face (user ruling
                    // 2026-12-11): the 页面缩略图 section
                    // above shows the clicked version's
                    // page set in the presented language —
                    // it is not fixed on the in-use
                    // version. Refill the shown pages
                    // here, on the act itself, so the
                    // thumbnails switch with the click
                    // rather than only when the trailing
                    // snapshot reload lands; the reload
                    // still follows and reconciles. This
                    // activation is view-only: it never
                    // pins the in-use version (使用 /
                    // 在用 keep that seat).
                    if let Some(mut cu) = st.canonical.take() {
                        let changed =
                            cu.selected_version.as_deref() != Some(version_id.as_str());
                        cu.selected_version = Some(version_id);
                        cu.dialog = None;
                        if changed {
                            cu.selected_refs.clear();
                            cu.selection_group.clear();
                            self.fill_canonical_pages(&mut cu);
                        }
                        st.canonical = Some(cu);
                    }
                    Ok(None)
                }
                CanonicalAct::PinInUse(version_id) => {
                    self.call_work(
                        "POST",
                        &format!("/v1/modules/{unit_id}/in-use-pin"),
                        Some(json!({ "version_id": version_id })),
                    )
                    .map_err(|e| e.to_string())?;
                    // The face presents the version it just
                    // pinned: the selection follows the pin
                    // into the reload (the standing carry
                    // keeps it standing).
                    if let Some(cu) = &mut st.canonical {
                        cu.selected_version = Some(version_id);
                        cu.dialog = None;
                    }
                    Ok(Some(tr("已设为在用").to_string()))
                }
                CanonicalAct::ClearInUsePin => {
                    self.call_work(
                        "POST",
                        &format!("/v1/modules/{unit_id}/in-use-pin/clear"),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    // Back in the automatic mode, the face
                    // lands on the derived in-use version —
                    // the same default a fresh open takes.
                    if let Some(cu) = &mut st.canonical {
                        cu.selected_version = canonical_default_version(&cu.versions);
                        cu.dialog = None;
                    }
                    Ok(Some(tr("已恢复保持最新").to_string()))
                }
                CanonicalAct::Formalize {
                    version_id,
                    increment,
                } => {
                    let resp = self
                        .call_work(
                            "POST",
                            &format!("/v1/module-versions/{version_id}/formalize"),
                            Some(json!({ "increment": increment })),
                        )
                        .map_err(|e| e.to_string())?;
                    let number = resp
                        .get("version")
                        .map(|v| s(v, "number"))
                        .unwrap_or_default();
                    Ok(Some(format!("{} v{number}", tr("已转正为"))))
                }
                CanonicalAct::MoveVersion {
                    version_id,
                    ordered_ids,
                    increment,
                } => {
                    self.call_work(
                        "POST",
                        &format!("/v1/modules/{unit_id}/versions/reorder"),
                        Some(json!({
                            "moved_version_id": version_id,
                            "ordered_version_ids": ordered_ids,
                            "increment": increment,
                        })),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已移动版本").to_string()))
                }
                CanonicalAct::Merge {
                    subject_id,
                    consumed_id,
                } => self
                    .merge_version_into(&subject_id, &consumed_id)
                    .map(Some),
                CanonicalAct::MergePages {
                    winner_id,
                    loser_id,
                } => {
                    let resp = self
                        .call_work(
                            "POST",
                            "/v1/module-pages/merge",
                            Some(json!({
                                "winner_id": winner_id,
                                "loser_id": loser_id,
                            })),
                        )
                        .map_err(|e| e.to_string())?;
                    // Line YS: the merge joins the
                    // application history — the outcome's
                    // merge record id is the undo's handle
                    // (the core unmerge is its inverse).
                    let merge_id = s(resp.get("record").unwrap_or(&Value::Null), "id");
                    if !merge_id.is_empty() {
                        let moved_refs = resp
                            .get("record")
                            .and_then(|r| r.get("reference_ids"))
                            .and_then(Value::as_array)
                            .map(|a| a.len())
                            .unwrap_or(0);
                        self.hist_record_local(
                            crate::page_history::RefOpRecord::PageMerged {
                                merge_id,
                                winner_id: winner_id.clone(),
                                loser_id: loser_id.clone(),
                                author: "local".to_string(),
                                moved_refs,
                            },
                        );
                    }
                    Ok(Some(tr("已合并页面：被合并页面的引用已全部改指保留页").to_string()))
                }
                CanonicalAct::ClipCopyVersions { version_ids } => {
                    let count = version_ids.len();
                    let versions = version_ids
                        .iter()
                        .map(|vid| crate::page_ref_state::ClipVersion {
                            module_id: unit_id.to_string(),
                            version_id: vid.clone(),
                        })
                        .collect();
                    let source = crate::page_ref_state::ListId::new(
                        crate::page_ref_state::WorkspaceKind::UnitDetail,
                        format!("module:{unit_id}"),
                    );
                    self.page_ref.clipboard.set_copy_versions(versions, source);
                    Ok(Some(format!("已复制 {count} 个版本：粘贴到索引将生成钉住该版本的条目")))
                }
                CanonicalAct::ClipCutVersions { version_ids } => {
                    let count = version_ids.len();
                    let versions = version_ids
                        .iter()
                        .map(|vid| crate::page_ref_state::ClipVersion {
                            module_id: unit_id.to_string(),
                            version_id: vid.clone(),
                        })
                        .collect();
                    let source = crate::page_ref_state::ListId::new(
                        crate::page_ref_state::WorkspaceKind::UnitDetail,
                        format!("module:{unit_id}"),
                    );
                    self.page_ref.clipboard.set_cut_versions(versions, source);
                    Ok(Some(format!(
                        "已剪切 {count} 个版本：粘贴到索引按复制生成条目，版本不离开模块（规范 §4.5）"
                    )))
                }
                CanonicalAct::TrashVersion(version_id) => {
                    self.call_work(
                        "DELETE",
                        &format!("/v1/module-versions/{version_id}"),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    // Line YS: the delete joins the
                    // application history — its undo is the
                    // bin restore of the same version.
                    self.hist_record_local(
                        crate::page_history::RefOpRecord::VersionsTrashed {
                            version_ids: vec![version_id.clone()],
                        },
                    );
                    // The bin page's freshness is the
                    // standing loaded flag: a version
                    // trashed here invalidates its list.
                    self.trash.loaded = false;
                    Ok(Some(tr("版本已移入回收站").to_string()))
                }
                CanonicalAct::RestoreVersion(version_id) => {
                    let resp = self
                        .call_work(
                            "POST",
                            &format!("/v1/module-versions/{version_id}/restore"),
                            None,
                        )
                        .map_err(|e| e.to_string())?;
                    // Ruling 2026-12-05 23:48: a restore whose
                    // original number was taken renumbers by
                    // the standing generation rule — and the
                    // user is told.
                    let renumbered = resp
                        .get("renumbered")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if renumbered {
                        let original = resp
                            .get("original_number")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let new_number = resp
                            .get("version")
                            .map(|v| s(v, "number"))
                            .unwrap_or_default();
                        Ok(Some(format!(
                            "{} v{original} {} v{new_number}",
                            tr("已恢复；原版本号"),
                            tr("已被占用，自动改号为")
                        )))
                    } else {
                        Ok(Some(tr("已从回收站恢复").to_string()))
                    }
                }
                CanonicalAct::PurgeVersion(version_id) => {
                    self.call_work(
                        "POST",
                        &format!("/v1/module-versions/{version_id}/purge"),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已彻底删除").to_string()))
                }
                CanonicalAct::AddPage {
                    version_id,
                    language,
                    title,
                } => {
                    self.call_work(
                        "POST",
                        &format!("/v1/module-versions/{version_id}/pages"),
                        Some(json!({
                            "language": language,
                            "content_hash": "",
                            "title": title,
                            "description": "",
                        })),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已新建页面").to_string()))
                }
                CanonicalAct::ReferencePage {
                    version_id,
                    language,
                    page_id,
                } => {
                    self.call_work(
                        "POST",
                        &format!("/v1/module-versions/{version_id}/page-references"),
                        Some(json!({
                            "language": language,
                            "page_id": page_id,
                        })),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已引用该页面（共享同一实体）").to_string()))
                }
                CanonicalAct::RemoveReference(reference_id) => {
                    // Through the unified service (line W):
                    // the deletion is validated as one plan
                    // and recorded for undo (§9).
                    let pages = st
                        .canonical
                        .as_ref()
                        .map(|cu| cu.pages.clone())
                        .unwrap_or_default();
                    self.page_ref_delete(&pages, &[reference_id])?;
                    Ok(Some(tr("已移除引用").to_string()))
                }
                CanonicalAct::CreateAssembly { name, page_ids } => {
                    // A purely local working object (line
                    // ZC): the local dispatch arm is the only
                    // arm, and the receipt names the panel
                    // where the assembly is viewed, reordered
                    // and exported.
                    let resp = self
                        .call_work(
                            "POST",
                            "/v1/module-assemblies",
                            Some(json!({ "name": name, "page_ids": page_ids })),
                        )
                        .map_err(|e| e.to_string())?;
                    let saved = resp
                        .get("assembly")
                        .map(|a| s(a, "name"))
                        .unwrap_or(name);
                    Ok(Some(format!("{}「{}」", tr("已存为拼装"), saved)))
                }
                CanonicalAct::RenameVersion { version_id, name } => {
                    self.call_work(
                        "POST",
                        &format!("/v1/module-versions/{version_id}/rename"),
                        Some(json!({ "name": name })),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已重命名").to_string()))
                }
                CanonicalAct::AddLanguage {
                    version_id,
                    language,
                } => {
                    self.call_work(
                        "POST",
                        &format!("/v1/module-versions/{version_id}/languages"),
                        Some(json!({ "language": language })),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已添加语言组").to_string()))
                }
                CanonicalAct::RemoveLanguage {
                    version_id,
                    language,
                } => {
                    self.call_work(
                        "DELETE",
                        &format!("/v1/module-versions/{version_id}/languages/{language}"),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已删除语言组").to_string()))
                }
                CanonicalAct::ReorderPages {
                    version_id,
                    language,
                    ordered_reference_ids,
                } => {
                    // Through the unified service (line W):
                    // the outcome carries both orders, which
                    // is exactly the history record (§9.2).
                    let group_id = st.canonical.as_ref().and_then(|cu| {
                        cu.versions
                            .iter()
                            .find(|v| v.id == version_id)
                            .and_then(|v| {
                                v.languages
                                    .iter()
                                    .find(|l| l.language == language)
                            })
                            .map(|l| l.page_group_id.clone())
                    });
                    let body = match &group_id {
                        Some(group_id) => json!({
                            "group_id": group_id,
                            "ordered_reference_ids": ordered_reference_ids,
                        }),
                        None => json!({
                            "version_id": &version_id,
                            "language": &language,
                            "ordered_reference_ids": ordered_reference_ids,
                        }),
                    };
                    let resp = self
                        .call_work("POST", "/v1/page-ref-ops/reorder", Some(body))
                        .map_err(|e| e.to_string())?;
                    let record =
                        reorder_record_from_outcome(&resp, &version_id, &language);
                    PAGE_REF_HISTORY.lock().unwrap().record(record);
                    Ok(None)
                }
                CanonicalAct::OpenPageEditor { page_id } => {
                    // The editor opens on the canonical
                    // content read (§ S5): the bytes route
                    // proves the content is there and names
                    // its size for the panel.
                    let resp = self
                        .call_work(
                            "GET",
                            &format!("/v1/module-pages/{page_id}/content"),
                            None,
                        )
                        .map_err(|e| e.to_string())?;
                    let size = resp
                        .get("size")
                        .and_then(Value::as_i64)
                        .unwrap_or(0)
                        .max(0) as usize;
                    if let Some(cu) = &mut st.canonical {
                        if let Some(page) =
                            cu.pages.iter().find(|p| p.id == page_id).cloned()
                        {
                            cu.edit_title = page.title.clone();
                            cu.edit_desc = page.description.clone();
                            cu.edit_notes = page.notes_text.clone();
                            cu.edit_content_size = Some(size);
                            cu.dialog = Some(CanonicalDialog::EditPage { page_id });
                            cu.edit_panel_scroll_pending = true;
                        }
                    }
                    Ok(None)
                }
                CanonicalAct::OpenPageLight { version_id, slot } => {
                    // The drill seat (the #20.1.1 entry
                    // tiles' landing): the #105 canonical
                    // light over the shown version, on the
                    // clicked page's slot. A failed open
                    // keeps the standing not-ready report
                    // the other light doors use.
                    if self.open_canonical_light(&version_id, slot) {
                        Ok(None)
                    } else {
                        Err("该页的版本信息未就绪，无法打开预览".to_string())
                    }
                }
                CanonicalAct::OpenFullEditor { version_id } => {
                    // The spec comes from this face's own
                    // snapshot: the module record names the
                    // module, the version row its kind and
                    // number; the edited group is the global
                    // content-language preference's landing
                    // (the editor's load resolves it through
                    // the unified fallback chain). The entry
                    // page is the face's first selected
                    // reference in the shown group's
                    // presentation order when the opened
                    // version is the shown one, else the
                    // group's first page.
                    let cu = st
                        .canonical
                        .as_ref()
                        .ok_or_else(|| "内容未加载".to_string())?;
                    let version = cu
                        .versions
                        .iter()
                        .find(|v| v.id == version_id)
                        .ok_or_else(|| "版本不存在".to_string())?;
                    let page = if cu.selected_version.as_deref() == Some(version_id.as_str())
                    {
                        cu.selected_in_shown_order()
                            .first()
                            .and_then(|first| {
                                cu.pages
                                    .iter()
                                    .position(|p| p.reference_id == first.reference_id)
                            })
                            .unwrap_or(0)
                    } else {
                        0
                    };
                    let spec = crate::full_editor::CanonEditorSpec {
                        module_id: unit_id.to_string(),
                        module_name: s(&cu.module, "name"),
                        version_id: version_id.clone(),
                        kind: version.kind.clone(),
                        number: version.number.clone(),
                        language: self.pref_lang(),
                    };
                    self.open_canonical_page_editor(spec, page);
                    Ok(None)
                }
                CanonicalAct::SavePageMeta {
                    page_id,
                    content_hash,
                    title,
                    description,
                    notes_text,
                } => {
                    self.call_work(
                        "PUT",
                        &format!("/v1/module-pages/{page_id}"),
                        Some(json!({
                            "content_hash": content_hash,
                            "title": title,
                            "description": description,
                            "notes_text": notes_text,
                        })),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已保存页面信息").to_string()))
                }
                CanonicalAct::ReplacePageContent {
                    page_id,
                    data_base64,
                    title,
                    description,
                    notes_text,
                } => {
                    self.call_work(
                        "PUT",
                        &format!("/v1/module-pages/{page_id}"),
                        Some(json!({
                            "data_base64": data_base64,
                            "fingerprint": "",
                            "title": title,
                            "description": description,
                            "notes_text": notes_text,
                        })),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已替换页面内容").to_string()))
                }
            }
        })();
        match result {
            Ok(msg) => {
                if let Some(msg) = msg {
                    self.say(msg);
                }
                if !opens_editor {
                    if let Some(cu) = &mut st.canonical {
                        cu.dialog = None;
                        cu.purge_armed = None;
                    }
                }
                self.reload_unit_detail(unit_id);
            }
            Err(e) => {
                self.say(format!("{}：{e}", tr("操作失败")));
            }
        }
    }
}


// ----------------------------------------------------------------
// Page-reference wiring (line W): record assembly, the
// clipboard / paste / history execution, and the key-dispatch
// predicates. The bookkeeping rule (main-chat ruling): a
// history record is assembled from the operation service's
// OWN return shapes (InsertedRef / RemovedRef / GroupOrder
// payloads); the snapshot type is the history layer's
// internal restore representation, never a third ledger.
// ----------------------------------------------------------------

/// Enrichment for one reference, keyed by reference ID: the
/// entity fields a restore snapshot carries (§9.2). A
/// surviving entity is never modified by a restore — these
/// fields only matter if the entity was reclaimed before an
/// undo resurrects it, so assembly takes them best-effort
/// from the face's rows / a fresh group read.
pub(crate) type RefEnrichment = HashMap<
    String,
    (String, String, String, String, String, String, String, String),
>;

pub(crate) fn enrichment_from_pages(pages: &[CanonicalPage]) -> RefEnrichment {
    pages
        .iter()
        .map(|p| {
            (
                p.reference_id.clone(),
                (
                    p.content_hash.clone(),
                    p.title.clone(),
                    p.description.clone(),
                    p.notes_text.clone(),
                    p.fingerprint.clone(),
                    p.text_fp.clone(),
                    p.loose_fp.clone(),
                    p.provenance.clone(),
                ),
            )
        })
        .collect()
}

fn snapshot_from_outcome_ref(
    v: &Value,
    enrich: &RefEnrichment,
) -> PageReferenceSnapshot {
    let reference_id = s(v, "reference_id");
    let (content_hash, title, description, notes_text, fingerprint, text_fp, loose_fp, provenance) =
        enrich.get(&reference_id).cloned().unwrap_or_default();
    PageReferenceSnapshot {
        reference_id,
        group_id: s(v, "group_id"),
        page_id: s(v, "page_id"),
        position: i(v, "position"),
        content_hash,
        title,
        description,
        notes_text,
        fingerprint,
        text_fp,
        loose_fp,
        // Line P5-6: the reference's landing provenance, from
        // the enrichment; an unenriched row (a created
        // reference the face's rows did not cover) falls back
        // to 'auto' rather than inventing a human decision.
        provenance: if provenance.is_empty() { "auto".to_string() } else { provenance },
    }
}

fn snapshots_from_outcome(
    list: Option<&Vec<Value>>,
    enrich: &RefEnrichment,
) -> Vec<PageReferenceSnapshot> {
    list.into_iter()
        .flatten()
        .map(|v| snapshot_from_outcome_ref(v, enrich))
        .collect()
}

/// §7.3 step 7 for a copy: the record is the outcome's
/// `inserted` list, nothing else.
pub(crate) fn copy_record_from_outcome(
    outcome: &Value,
    enrich: &RefEnrichment,
) -> RefOpRecord {
    RefOpRecord::Copy {
        created: snapshots_from_outcome(
            outcome.get("inserted").and_then(Value::as_array),
            enrich,
        ),
    }
}

/// §7.3 step 7 for a cut-move: removed sources + created
/// targets, both from the outcome.
pub(crate) fn move_record_from_outcome(
    outcome: &Value,
    enrich: &RefEnrichment,
) -> RefOpRecord {
    RefOpRecord::Move {
        removed: snapshots_from_outcome(
            outcome.get("removed").and_then(Value::as_array),
            enrich,
        ),
        created: snapshots_from_outcome(
            outcome.get("inserted").and_then(Value::as_array),
            enrich,
        ),
    }
}

/// §7.3 step 7 for a delete: the outcome's `removed` list.
pub(crate) fn delete_record_from_outcome(
    outcome: &Value,
    enrich: &RefEnrichment,
) -> RefOpRecord {
    RefOpRecord::Delete {
        removed: snapshots_from_outcome(
            outcome.get("removed").and_then(Value::as_array),
            enrich,
        ),
    }
}

/// §7.3 step 7 for a reorder: the outcome's two orders,
/// addressed by the face's (version, language).
pub(crate) fn reorder_record_from_outcome(
    outcome: &Value,
    version_id: &str,
    language: &str,
) -> RefOpRecord {
    let ids = |key: &str| -> Vec<String> {
        outcome
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    };
    RefOpRecord::Reorder {
        version_id: version_id.to_string(),
        language: language.to_string(),
        before: ids("previous_order"),
        after: ids("new_order"),
    }
}

/// The page group a state-layer list identity names, when
/// it is one of this face's `group:` lists (§6.2 keys are
/// built in `CanonicalUnit::page_list_id`).
fn group_of_list(list: &ListId) -> Option<&str> {
    if list.kind != WorkspaceKind::UnitDetail {
        return None;
    }
    list.key.strip_prefix("group:")
}

/// Deferred page-reference wiring actions (line W): the
/// clipboard / paste / delete / history gestures of the
/// canonical face. They run in their own runner (not
/// `run_canonical_act`) because they must not close the
/// face's dialogs the way the standing act runner does —
/// copying pages while the page editor stands open is
/// legitimate.
pub(crate) enum CanonicalRefAct {
    CopySelection {
        items: Vec<ClipItem>,
        source: ListId,
    },
    CutSelection {
        items: Vec<ClipItem>,
        source: ListId,
    },
    PasteRefs,
    DeleteSelection {
        reference_ids: Vec<String>,
    },
    /// Move one shown reference into another language group
    /// of the active version (line VB, user ruling
    /// 2026-12-06 23:08 — the page card's 标记语言 menu).
    /// The runner lands it through the unified service's
    /// standing move route; `create_group` first walks the
    /// standing language-group creation seat when the
    /// active version has no group for the language yet.
    MoveRefToLanguage {
        reference_id: String,
        language: String,
        create_group: bool,
    },
    /// Move one shown reference into another VERSION of
    /// the same module (line WK, restoring the retired
    /// face's page-onto-version drag): the drop on a
    /// version card in the version wall below. The runner
    /// lands it in the target version's
    /// presented-language group through the same unified
    /// move the language mark rides.
    MoveRefToVersion {
        reference_id: String,
        target_version_id: String,
    },
    UndoHistory,
    RedoHistory,
}

impl App {
    /// Execute a page-reference delete through the unified
    /// service and record it (§7.3). `pages` is the face's
    /// current rows of the affected group, used to enrich
    /// the removed snapshots (§9.2). Returns how many
    /// references were removed.
    pub(crate) fn page_ref_delete(
        &mut self,
        pages: &[CanonicalPage],
        reference_ids: &[String],
    ) -> Result<usize, String> {
        if reference_ids.is_empty() {
            return Ok(0);
        }
        let resp = self
            .call_work(
                "POST",
                "/v1/page-ref-ops/delete",
                Some(json!({ "reference_ids": reference_ids })),
            )
            .map_err(|e| e.to_string())?;
        let enrich = enrichment_from_pages(pages);
        let record = delete_record_from_outcome(&resp, &enrich);
        let RefOpRecord::Delete { removed } = &record else {
            return Ok(0);
        };
        let count = removed.len();
        let removed: Vec<(String, String)> = removed
            .iter()
            .map(|r| (r.group_id.clone(), r.reference_id.clone()))
            .collect();
        if count == 0 {
            return Ok(0);
        }
        PAGE_REF_HISTORY.lock().unwrap().record(record);
        // §3.5 last row: deleting the reference an active
        // card target points at clears that target (the
        // Target Manager decides which targets qualify).
        for (group_id, reference_id) in removed {
            let list = ListId::new(
                WorkspaceKind::UnitDetail,
                format!("group:{group_id}"),
            );
            self.page_ref
                .target
                .reference_deleted(&list, &reference_id);
        }
        Ok(count)
    }

    /// Execute a paste of the app clipboard's page references
    /// into one page group (spec §5): the target comes from
    /// the Target Manager's paste plan, the copy/move choice
    /// from the Clipboard Manager, the data change from the
    /// unified service, and the record lands in the history
    /// (§7.3). Clipboard/target consumption follows §5.2 via
    /// `PageRefState::on_paste_outcome` on both outcomes.
    /// `pages` / `version_id` / `pages_language` describe the
    /// destination face for the after-card lookup and the
    /// enrichment read.
    pub(crate) fn page_ref_paste(
        &mut self,
        group_id: &str,
        pages: &[CanonicalPage],
        version_id: &str,
        pages_language: &str,
    ) -> Result<String, String> {
        let Some(clip) = self.page_ref.clipboard.current().cloned() else {
            return Err("剪贴板为空".to_string());
        };
        let items: Vec<ClipItem> = clip.page_items().to_vec();
        if items.is_empty() {
            return Err("剪贴板中没有页面引用".to_string());
        }
        // Target (§5): the seam or the card of THIS face's
        // list, resolved against the shown rows; no target
        // means no paste (never an implicit append).
        let anchor = match self.page_ref.paste_plan(WorkspaceKind::UnitDetail) {
            PasteTargetPlan::AtSeam { anchor, .. } => {
                if group_of_list(&anchor.list) != Some(group_id) {
                    return Err(
                        "激活的插入位置不属于当前页面组".to_string()
                    );
                }
                json!({
                    "group_id": group_id,
                    "before_reference_id": anchor.before,
                    "after_reference_id": anchor.after,
                })
            }
            PasteTargetPlan::AfterCard { card, .. } => {
                if group_of_list(&card.list) != Some(group_id) {
                    return Err("激活的卡片不属于当前页面组".to_string());
                }
                let after = pages
                    .iter()
                    .position(|p| p.reference_id == card.reference_id)
                    .and_then(|pos| pages.get(pos + 1))
                    .map(|p| p.reference_id.clone());
                json!({
                    "group_id": group_id,
                    "before_reference_id": card.reference_id,
                    "after_reference_id": after,
                })
            }
            PasteTargetPlan::NoTarget => {
                return Err(
                    "没有激活目标：先点击一张页面卡片再粘贴".to_string()
                );
            }
        };
        let source_ids: Vec<String> =
            items.iter().map(|i| i.reference_id.clone()).collect();
        let (path, is_cut) = match clip.op {
            ClipOp::Copy => ("/v1/page-ref-ops/copy", false),
            ClipOp::Cut => ("/v1/page-ref-ops/move", true),
        };
        let resp = match self.call_work(
            "POST",
            path,
            Some(json!({
                "source_reference_ids": source_ids,
                "anchor": anchor,
            })),
        ) {
            Ok(resp) => resp,
            Err(e) => {
                self.page_ref.on_paste_outcome(PasteOutcome::Failed);
                return Err(e.to_string());
            }
        };
        // Enrich the created snapshots from a fresh read of
        // the destination group (every created row is in
        // it); the removed half of a move enriches from the
        // face's rows where they are visible there.
        let mut enrich = enrichment_from_pages(pages);
        if !version_id.is_empty() && !pages_language.is_empty() {
            let read = format!(
                "/v1/module-versions/{version_id}/pages?language={pages_language}"
            );
            if let Ok(fresh) = self.call_work("GET", &read, None) {
                let (_, _, fresh_pages) = canonical_pages_from(&fresh);
                enrich.extend(enrichment_from_pages(&fresh_pages));
            }
        }
        let record = if is_cut {
            move_record_from_outcome(&resp, &enrich)
        } else {
            copy_record_from_outcome(&resp, &enrich)
        };
        let count = items.len();
        PAGE_REF_HISTORY.lock().unwrap().record(record);
        self.page_ref.on_paste_outcome(if is_cut {
            PasteOutcome::CutMoveSucceeded
        } else {
            PasteOutcome::CopySucceeded
        });
        Ok(if is_cut {
            format!("已移动 {count} 页")
        } else {
            format!("已粘贴 {count} 页")
        })
    }

    /// Move one shown reference into another language group
    /// of the same version (line VB, user ruling 2026-12-06
    /// 23:08 — the page card's 标记语言 menu): the unified
    /// service's move through its standing route, anchored
    /// on the (version, language) pair so the landing names
    /// the group itself — an EMPTY target group is landable
    /// this way, which the clipboard detour (cut, switch the
    /// global preference, click a card of the target group
    /// to arm the paste) could never do, an empty group
    /// having no card to click (DIAG-31-LANGMARK). The
    /// created reference is born 'manual' by the service's
    /// own stamp (page_ref_ops' insert_new_refs), and the
    /// move records into the app history like a cut-paste
    /// (§9). `pages` is the face's shown rows, for the
    /// removed half's snapshot enrichment.
    pub(crate) fn page_ref_move_to_language(
        &mut self,
        reference_id: &str,
        version_id: &str,
        language: &str,
        pages: &[CanonicalPage],
    ) -> Result<String, String> {
        // The target group's current rows, for the anchor:
        // the strict move resolution wants the seam named —
        // appended after the group's last reference, or the
        // bare (version, language) anchor while the group
        // is still empty.
        let read =
            format!("/v1/module-versions/{version_id}/pages?language={language}");
        let fresh_pages = match self.call_work("GET", &read, None) {
            Ok(fresh) => {
                let (_, _, rows) = canonical_pages_from(&fresh);
                rows
            }
            Err(e) => return Err(e.to_string()),
        };
        let mut anchor = json!({
            "version_id": version_id,
            "language": language,
        });
        if let Some(last) = fresh_pages.last() {
            anchor["before_reference_id"] = json!(last.reference_id);
        }
        let resp = self
            .call_work(
                "POST",
                "/v1/page-ref-ops/move",
                Some(json!({
                    "source_reference_ids": [reference_id],
                    "anchor": anchor,
                })),
            )
            .map_err(|e| e.to_string())?;
        let mut enrich = enrichment_from_pages(pages);
        enrich.extend(enrichment_from_pages(&fresh_pages));
        let record = move_record_from_outcome(&resp, &enrich);
        PAGE_REF_HISTORY.lock().unwrap().record(record);
        Ok(format!(
            "{} {}",
            tr("已标记为"),
            lang_display_name(language)
        ))
    }

    /// Move one shown reference into another version's
    /// presented-language group (line WK — the page card
    /// dropped on a version card). The presented language
    /// is read the way the face's own fill reads it: the
    /// global content-language preference resolved against
    /// the target version's groups, the version's first
    /// group when the preference names none of them — the
    /// group the target version would present. From there
    /// the landing is the language move's own shape: the
    /// unified service's move onto the (version, language)
    /// anchor, appended after the group's last reference,
    /// recorded into the app history the same way.
    /// `target_label` names the version in the report.
    pub(crate) fn page_ref_move_to_version(
        &mut self,
        reference_id: &str,
        target_version_id: &str,
        target_label: &str,
        pages: &[CanonicalPage],
    ) -> Result<String, String> {
        let target = self
            .call_work(
                "GET",
                &format!("/v1/module-versions/{target_version_id}"),
                None,
            )
            .map_err(|e| e.to_string())?;
        let groups: Vec<String> = target
            .get("languages")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(|g| g.get("language").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if groups.is_empty() {
            return Err("目标版本还没有页面组".to_string());
        }
        let pref = self.pref_lang();
        let language = if groups.iter().any(|g| g == &pref) {
            pref
        } else {
            groups[0].clone()
        };
        // The landing group exists by construction (it is
        // one of the target's own groups), so the move
        // names it directly — the language move's anchor
        // shape, no group creation on the way in.
        let read = format!(
            "/v1/module-versions/{target_version_id}/pages?language={language}"
        );
        let fresh_pages = match self.call_work("GET", &read, None) {
            Ok(fresh) => {
                let (_, _, rows) = canonical_pages_from(&fresh);
                rows
            }
            Err(e) => return Err(e.to_string()),
        };
        let mut anchor = json!({
            "version_id": target_version_id,
            "language": language,
        });
        if let Some(last) = fresh_pages.last() {
            anchor["before_reference_id"] = json!(last.reference_id);
        }
        let resp = self
            .call_work(
                "POST",
                "/v1/page-ref-ops/move",
                Some(json!({
                    "source_reference_ids": [reference_id],
                    "anchor": anchor,
                })),
            )
            .map_err(|e| e.to_string())?;
        let mut enrich = enrichment_from_pages(pages);
        enrich.extend(enrichment_from_pages(&fresh_pages));
        let record = move_record_from_outcome(&resp, &enrich);
        PAGE_REF_HISTORY.lock().unwrap().record(record);
        Ok(format!("{} {target_label}", tr("已移到版本")))
    }

    /// Record a freshly executed store-domain operation into
    /// the application history (line YS). Store-domain records
    /// replay on the LOCAL store, so they are only recorded
    /// while a local library is open — an operation that ran
    /// against a server in REST-fallback mode belongs to that
    /// server's library, not to this history. External
    /// (showroom) records describe client state and are
    /// recorded directly by their producers.
    pub(crate) fn hist_record_local(&mut self, rec: crate::page_history::RefOpRecord) {
        if self.local.is_some() {
            PAGE_REF_HISTORY.lock().unwrap().record(rec);
        }
    }

    /// Undo/redo against the app-level history (§9): the
    /// replay runs on the local store directly, through the
    /// history layer's mechanical primitives — never through
    /// the old session undo stack. Returns the recorded
    /// summary of what was reverted / re-applied.
    ///
    /// Line YS widened the record domain beyond page
    /// references, and two record shapes do not replay on the
    /// store alone: EXTERNAL records (showroom seats / filing)
    /// are client-settings state, applied by
    /// `apply_external_history` before their stack move is
    /// committed; a RemovedDecks record additionally carries
    /// org deck ids whose local shadows this method lifts
    /// (undo) / re-sets (redo) around the store replay — the
    /// shadow set is client state too.
    pub(crate) fn page_ref_history_apply(
        &mut self,
        undo: bool,
    ) -> Result<Option<String>, String> {
        let record = {
            let history = PAGE_REF_HISTORY.lock().unwrap();
            if undo {
                history.peek_undo_record()
            } else {
                history.peek_redo_record()
            }
        };
        let Some(record) = record else {
            return Ok(None);
        };
        if record.is_external() {
            self.apply_external_history(&record, undo)?;
            let mut history = PAGE_REF_HISTORY.lock().unwrap();
            return Ok(history.commit_external(undo));
        }
        let Some(local) = self.local.clone() else {
            return Err("本地库未打开".to_string());
        };
        let org_ids: Vec<String> = match &record {
            crate::page_history::RefOpRecord::RemovedDecks { org_ids, .. } => {
                org_ids.clone()
            }
            _ => Vec::new(),
        };
        let summary = record.summary();
        let done = {
            let mut history = PAGE_REF_HISTORY.lock().unwrap();
            let mut store = local.store.lock().unwrap();
            if undo {
                history.undo(&mut *store)
            } else {
                history.redo(&mut *store)
            }?
        };
        if done && !org_ids.is_empty() {
            for id in &org_ids {
                if undo {
                    self.org_shadow_remove(id);
                } else {
                    self.org_shadow_add(id);
                }
            }
            self.changed(Change::ShowroomLive);
        }
        Ok(if done { Some(summary) } else { None })
    }

    /// The Ctrl+Z / Ctrl+Y path on canonical faces (keys.rs
    /// dispatches here): apply, report, and refresh the face
    /// in front.
    pub(crate) fn page_ref_history_key(&mut self, undo: bool) {
        match self.page_ref_history_apply(undo) {
            Ok(Some(summary)) => {
                self.say(if undo {
                    format!("已撤销：{summary}")
                } else {
                    format!("已重做：{summary}")
                });
                self.refresh_after_page_ref_history();
            }
            Ok(None) => {}
            Err(e) => self.say(format!("操作失败：{e}")),
        }
    }

    /// After a history replay changed page references under
    /// the canonical faces, refresh the face in front (the
    /// #31 snapshot reloads; the #30 wall re-reads its list
    /// every frame already; the #20 index workspace re-reads
    /// its heads on every frame and action, so an entry-set
    /// replay needs no reload there either).
    pub(crate) fn refresh_after_page_ref_history(&mut self) {
        let unit_id = match self.content.stack.top() {
            ContentFrame::Unit(st) if st.canonical.is_some() => {
                Some(st.unit_id.clone())
            }
            _ => None,
        };
        if let Some(unit_id) = unit_id {
            self.reload_canonical_frame(&unit_id);
        }
        // Line YS: the widened record domain touches state
        // beyond the canonical faces — the sidebar folder tree
        // (folder records) and the bin (trash / version /
        // module records). Both re-read cheaply and lazily:
        // the folder list reloads outright, the bin page just
        // drops its loaded flag and re-reads on next render.
        self.reload_folders();
        self.trash.loaded = false;
        self.changed(Change::Trash);
    }

    /// Whether the face in front takes the application
    /// history's chords (the key dispatch of line W): the
    /// #31 canonical unit detail, the #30 canonical
    /// module wall, or the #20 canonical index workspace
    /// (line G9 — its entry operations record into the same
    /// history, so the chords belong to the same stack there).
    ///
    /// Line YS: the history is application-global (§9.5) and,
    /// since the old session stacks retired with ruling D4,
    /// no other undo system competes for the chords anywhere
    /// — while the widened record domain's producers (the
    /// sidebar folder tree on every page, the showroom walls,
    /// the bin) sit on faces the old test never named. The
    /// chords therefore belong to the application history on
    /// every page; the key handlers' own gates (no widget
    /// focus, no dialog open) keep them out of text editing
    /// and modal flows, exactly as before.
    pub(crate) fn page_ref_face_active(&self) -> bool {
        true
    }

    /// Whether the face in front is the canonical #31 unit
    /// detail (the paste chord's face test).
    pub(crate) fn canonical_unit_face_active(&self) -> bool {
        match self.content.stack.top() {
            ContentFrame::Unit(st) => {
                st.canonical.as_ref().is_some_and(|cu| cu.found)
            }
            _ => false,
        }
    }

    /// The canonical #31 face's clipboard payload for the
    /// copy/cut chords: Some((items, source)) when the top
    /// frame is the canonical unit face (items empty when
    /// nothing is selected), None on any other face.
    pub(crate) fn canonical_clip_source(
        &self,
    ) -> Option<(Vec<ClipItem>, ListId)> {
        let ContentFrame::Unit(st) = self.content.stack.top() else {
            return None;
        };
        let cu = st.canonical.as_ref().filter(|cu| cu.found)?;
        let list = cu.page_list_id()?;
        // The payload walks the selection in the shown
        // group's presentation order (line YA — the
        // selection records no click order any more).
        let items = cu
            .selected_in_shown_order()
            .into_iter()
            .map(|p| ClipItem {
                reference_id: p.reference_id.clone(),
                page_id: p.id.clone(),
            })
            .collect();
        Some((items, list))
    }

    /// The canonical #31 face's Delete-chord context:
    /// (unit id, shown rows, selected reference ids in
    /// the shown group's presentation order), or None
    /// when the chord is not this face's.
    pub(crate) fn canonical_delete_ctx(
        &self,
    ) -> Option<(String, Vec<CanonicalPage>, Vec<String>)> {
        let ContentFrame::Unit(st) = self.content.stack.top() else {
            return None;
        };
        let cu = st.canonical.as_ref().filter(|cu| cu.found)?;
        let ids: Vec<String> = cu
            .selected_in_shown_order()
            .into_iter()
            .map(|p| p.reference_id.clone())
            .collect();
        if ids.is_empty() {
            return None;
        }
        Some((st.unit_id.clone(), cu.pages.clone(), ids))
    }

    /// The Ctrl+V path on the canonical #31 face: paste
    /// through the unified service, report, reload.
    pub(crate) fn canonical_paste_key(&mut self) {
        let ctx = match self.content.stack.top() {
            ContentFrame::Unit(st) => st.canonical.as_ref().and_then(|cu| {
                cu.current_group_id().map(|group_id| {
                    (
                        st.unit_id.clone(),
                        group_id,
                        cu.pages.clone(),
                        cu.selected().map(|v| v.id.clone()).unwrap_or_default(),
                        cu.pages_language.clone(),
                    )
                })
            }),
            _ => None,
        };
        let Some((unit_id, group_id, pages, version_id, language)) = ctx
        else {
            return;
        };
        match self.page_ref_paste(&group_id, &pages, &version_id, &language) {
            Ok(msg) => {
                self.say(msg);
                self.reload_canonical_frame(&unit_id);
            }
            Err(e) => self.say(format!("粘贴失败：{e}")),
        }
    }

    /// Execute one deferred page-reference wiring action.
    /// Unlike `run_canonical_act` this runner never touches
    /// the face's dialog state; data-changing actions reload
    /// the snapshot through the standing path.
    pub(crate) fn run_canonical_ref_act(
        &mut self,
        unit_id: &str,
        st: &mut UnitState,
        act: CanonicalRefAct,
    ) {
        let clipboard_only = matches!(
            act,
            CanonicalRefAct::CopySelection { .. }
                | CanonicalRefAct::CutSelection { .. }
        );
        let result: Result<Option<String>, String> = (|| {
            match act {
                CanonicalRefAct::CopySelection { items, source } => {
                    let count = items.len();
                    self.page_ref.clipboard.set_copy(items, source);
                    Ok(Some(format!("已复制 {count} 页")))
                }
                CanonicalRefAct::CutSelection { items, source } => {
                    let count = items.len();
                    self.page_ref.clipboard.set_cut(items, source);
                    Ok(Some(format!(
                        "已剪切 {count} 页：粘贴成功后来源引用才会移除"
                    )))
                }
                CanonicalRefAct::PasteRefs => {
                    let Some(cu) = st.canonical.as_ref() else {
                        return Ok(None);
                    };
                    let Some(group_id) = cu.current_group_id() else {
                        return Err("当前没有可粘贴的页面组".to_string());
                    };
                    let version_id = cu
                        .selected()
                        .map(|v| v.id.clone())
                        .unwrap_or_default();
                    let msg = self.page_ref_paste(
                        &group_id,
                        &cu.pages,
                        &version_id,
                        &cu.pages_language,
                    )?;
                    Ok(Some(msg))
                }
                CanonicalRefAct::DeleteSelection { reference_ids } => {
                    let Some(cu) = st.canonical.as_ref() else {
                        return Ok(None);
                    };
                    let pages = cu.pages.clone();
                    let count =
                        self.page_ref_delete(&pages, &reference_ids)?;
                    Ok(Some(format!("已删除 {count} 条页面引用")))
                }
                CanonicalRefAct::MoveRefToLanguage {
                    reference_id,
                    language,
                    create_group,
                } => {
                    let Some(cu) = st.canonical.as_ref() else {
                        return Ok(None);
                    };
                    let Some(version) = cu.selected() else {
                        return Ok(None);
                    };
                    let version_id = version.id.clone();
                    let pages = cu.pages.clone();
                    if create_group {
                        // The standing group-creation seat
                        // (the same POST the 添加语言组
                        // button lands on): the group exists
                        // before the move names it as its
                        // anchor.
                        self.call_work(
                            "POST",
                            &format!(
                                "/v1/module-versions/{version_id}/languages"
                            ),
                            Some(json!({ "language": language })),
                        )
                        .map_err(|e| e.to_string())?;
                    }
                    let msg = self.page_ref_move_to_language(
                        &reference_id,
                        &version_id,
                        &language,
                        &pages,
                    )?;
                    Ok(Some(msg))
                }
                CanonicalRefAct::MoveRefToVersion {
                    reference_id,
                    target_version_id,
                } => {
                    let Some(cu) = st.canonical.as_ref() else {
                        return Ok(None);
                    };
                    let pages = cu.pages.clone();
                    let target_label = cu
                        .versions
                        .iter()
                        .find(|v| v.id == target_version_id)
                        .map(|v| v.label())
                        .unwrap_or_else(|| target_version_id.clone());
                    let msg = self.page_ref_move_to_version(
                        &reference_id,
                        &target_version_id,
                        &target_label,
                        &pages,
                    )?;
                    Ok(Some(msg))
                }
                CanonicalRefAct::UndoHistory => {
                    let summary = self.page_ref_history_apply(true)?;
                    Ok(summary.map(|s| format!("已撤销：{s}")))
                }
                CanonicalRefAct::RedoHistory => {
                    let summary = self.page_ref_history_apply(false)?;
                    Ok(summary.map(|s| format!("已重做：{s}")))
                }
            }
        })();
        match result {
            Ok(msg) => {
                if let Some(msg) = msg {
                    self.say(msg);
                }
                if !clipboard_only {
                    self.reload_unit_detail(unit_id);
                }
            }
            Err(e) => self.say(format!("操作失败：{e}")),
        }
    }
}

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

    pub(crate) fn unit_canonical_body(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
        wall_w: f32,
        acts: &mut Vec<CanonicalAct>,
        ref_acts: &mut Vec<CanonicalRefAct>,
    ) {
        let Some(cu) = st.canonical.as_mut() else {
            return;
        };
        if !cu.found {
            ui.add_space(16.0);
            ui.label(section_title_text(tr("这个模块不在新基座中")));
            ui.label(tr(
                "＃31 已切换到新基座：旧模型模块不再从这里打开。待模块墙切换完成后，这里只处理新基座模块。",
            ));
            if !cu.load_error.is_empty() {
                ui.label(cu.load_error.clone());
            }
            return;
        }

        // Esc cancels the pending clipboard (spec §4.2/
        // §4.5) — including a version cut registered on
        // this very wall. Overlays own Esc while any is
        // open.
        if self.overlays.is_empty()
            && !self.page_ref.clipboard.is_empty()
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.page_ref.clipboard.escape();
            self.say("已取消剪贴板中的待粘贴内容");
        }

        let mut dialog_clear = false;

        // ---- 页面缩略图: the active version's pages ----
        // The active version (the face's standing
        // selection caliber): the module's in-use version
        // by default — the greatest active formal number,
        // else the first version in wall order — and the
        // version the 版本管理 section's pick last named;
        // the snapshot reload that follows every act
        // re-reads its pages, so this section follows the
        // pick on its own. (The prototype's renderDetail
        // runs the same caliber: USE_SEL marks the
        // current version 使用中 until 选用 moves the
        // mark.) The pages shown are the version's group
        // for the global content-language preference,
        // resolved along the base chain (line L2): the
        // whole card follows the presentation language.
        let version = cu.selected().cloned();
        // The section title is the title kit's section
        // form alone (line WV, user ruling 2026-12-07
        // 01:14): group_header — the kit section title
        // with its anchored rule — and nothing else in
        // the section head: no version note riding the
        // title row, no fallback note under it, no input
        // rows. The fallback fact itself rides the page
        // cards' tag row as the 缺译 tag; the title-row
        // note's per-language counts live in the version
        // card's tag row (lines VF/VH), as before.
        group_header(ui, tr("页面缩略图"), None, 0, |_| {});
        if let Some(version) = &version {
            // The language-group input row that stood here
            // retired with the section's clean form (line
            // WV): 添加语言组 / 删除当前语言组 live in the
            // version cards' right-click menus now (the
            // add's text field rides the group-input
            // modal), and the no-groups note is gone with
            // the section's note rows — a version with no
            // groups shows the bare title until its card
            // menu adds one.
            if !version.languages.is_empty() {
                // The selection reconciles against the
                // shown group first (line W, spec §2.4):
                // a group switch or a vanished row voids
                // the stale half — selection never
                // outlives its list. The wiring toolbar's
                // button row that stood under this
                // reconcile retired with the section's
                // clean form (line WV): 复制所选 /
                // 剪切所选 / 粘贴 / 撤销 /
                // 重做 keep their standing keyboard
                // seats (Ctrl+C / Ctrl+X / Ctrl+V /
                // Ctrl+Z / Ctrl+Y on this face) and
                // 删除所选 its bottom-bar delete
                // seat; 合并所选两页 moved into the
                // page cards' right-click menu, and the
                // 已选 / 剪贴板 labels went with the
                // section's note rows.
                {
                    let group_id = cu.current_group_id().unwrap_or_default();
                    if cu.selection_group != group_id {
                        cu.selected_refs.clear();
                        cu.selection_group = group_id;
                    }
                    cu.selected_refs.retain(|rid| {
                        cu.pages.iter().any(|p| &p.reference_id == rid)
                    });
                }
            // Page cards (line VB; pure standard form by
            // line WV, user ruling 2026-12-07 01:12): the
            // shown group's pages as standard cards — the
            // component's own skeleton, its cover slot
            // painting the page's thumbnail through the
            // UA channel (the cover names the version and
            // the page's slot in its group; local_thumb
            // resolves a canonical version id through
            // module_page_thumb, in the presentation
            // language the group read resolved). The body
            // is the standard card's own two rows and
            // nothing else: the facts chip (the
            // shared-entity reference count — the page
            // selection wears no face mark since line YA)
            // over the tag
            // row (the shown language, 缺译 on fallback,
            // and the reference's landing provenance
            // riding the tag row's caller seat — the one
            // place language facts appear). One card per
            // reference: the same entity twice in the
            // group is two cards, each with its own
            // selection place and its own reorder seats —
            // identity stays the reference's (§2.2/§2.3).
            // The gestures read through the standard
            // card's one gesture reader: a click toggles
            // the reference's membership in the selection
            // and activates the card as the paste target
            // (§3.2 — the brick wall's standing seats,
            // unchanged; the selection itself records no
            // order since line YA, user ruling 2026-12-07
            // 09:57); a double click drills
            // into the page editor; a drag reorders the
            // reference — the drop lands through the
            // standing ReorderPages act, so the unified
            // service validates it and the history
            // records it (§9), exactly as the right-click
            // menu's 上移 / 下移 seats do.
            // The 标记语言 menu's candidates (line VB):
            // every language this module speaks — the union
            // over its versions' groups — plus the shown
            // language. A candidate the ACTIVE version has
            // no group for is created on the way in (the
            // menu marks it, the runner arms it); the shown
            // language itself is the cards' current seat and
            // stands disabled in the menu.
            let mut mark_languages: Vec<String> = Vec::new();
            for v in cu.versions.iter() {
                for g in v.languages.iter() {
                    if !mark_languages.contains(&g.language) {
                        mark_languages.push(g.language.clone());
                    }
                }
            }
            if !mark_languages.contains(&cu.pages_language) {
                mark_languages.push(cu.pages_language.clone());
            }
            mark_languages.sort();
            let active_languages: Vec<String> = version
                .languages
                .iter()
                .map(|g| g.language.clone())
                .collect();
            let refs: Vec<String> =
                cu.pages.iter().map(|p| p.reference_id.clone()).collect();
            // Toggle requests from the card closures land
            // after the loop (the loop borrows the rows,
            // so the selection cannot mutate inside it).
            let mut ref_toggles: Vec<String> = Vec::new();
            // The page drag resolve's geometry (line WK):
            // every page card's rect with its slot, read by
            // the resolve after the grid.
            let mut page_rects: Vec<(usize, egui::Rect)> = Vec::new();
            let shown_pages = cu.pages.clone();
            let version_id = version.id.clone();
            let (_, page_cell_w) = showroom_columns_for_width(wall_w, 280.0);
            let prev_spacing = ui.spacing().item_spacing;
            ui.spacing_mut().item_spacing =
                egui::vec2(CARD_GRID_GAP, CARD_GRID_GAP);
            ui.horizontal_wrapped(|ui| {
                for (slot, page) in shown_pages.iter().enumerate() {
                    // Selection is membership only (line
                    // YA): the card wears the selected
                    // outline, and no order mark stands on
                    // its face — the ✓N chip retired with
                    // the mark-order mechanism (user ruling
                    // 2026-12-07 09:57).
                    let is_selected = cu
                        .selected_refs
                        .iter()
                        .any(|r| r == &page.reference_id);
                    let title = if page.title.is_empty() {
                        tr("（无标题）").to_string()
                    } else {
                        page.title.clone()
                    };
                    let shared_count = page.reference_count;
                    // The card's tag row (line WV): the
                    // shown language is the group's one
                    // language fact, and a fallback landing
                    // wears 缺译 — the standard tags, in the
                    // standard order, on the version cards'
                    // caliber.
                    let page_tags = CardTags {
                        language: cu.pages_language.clone(),
                        missing: cu.pages_fallback,
                        ..Default::default()
                    };
                    let resp = self.std_card(
                        ui,
                        StdCard {
                            width: page_cell_w,
                            min_height: page_cell_w * 9.0 / 16.0
                                + CARD_BODY_H,
                            title: &title,
                            cover: &version_id,
                            cover_page: slot,
                            cover_lang: None,
                            cover_presentation: None,
                            selected: is_selected,
                            scope: None,
                            variant: CardVariant::Normal,
                        },
                        |_app, ui| {
                            if shared_count > 1 {
                                ui.horizontal(|ui| {
                                    // The shared-entity fact
                                    // (the version cards'
                                    // chip form): how many
                                    // references across the
                                    // library point at this
                                    // page entity.
                                    chip(
                                        ui,
                                        &format!(
                                            "{} {} {}",
                                            tr("共享 · 被引用"),
                                            shared_count,
                                            tr("处")
                                        ),
                                        palette_color(CHIP_GRAY_FG),
                                        CHIP_GRAY_BG,
                                    );
                                });
                            }
                            card_tag_row(ui, &page_tags, |ui| {
                                // The reference's landing
                                // provenance (V2 §5, line
                                // P5-6): the data rode the
                                // pages read all along.
                                // 自动标记 = detection
                                // decided the landing,
                                // 显式标记 = an import named
                                // the language, 手动标记 =
                                // a user gesture placed it
                                // (the labels name the
                                // marking itself — user
                                // ruling 2026-12-07 09:58,
                                // line YA; the stored
                                // values 'auto' / 'explicit'
                                // / 'manual' and their
                                // meaning do not change).
                                // It rides the tag row's
                                // caller seat (line WV): the
                                // card's language facts live
                                // in the tag row only.
                                let (prov_label, prov_fg, prov_bg) =
                                    match page.provenance.as_str() {
                                        "manual" => (
                                            tr("手动标记"),
                                            CHIP_GREEN_FG,
                                            CHIP_GREEN_BG,
                                        ),
                                        "explicit" => (
                                            tr("显式标记"),
                                            palette_color(ACCENT_DEEP),
                                            CHIP_BLUE_BG,
                                        ),
                                        _ => (
                                            tr("自动标记"),
                                            palette_color(CHIP_GRAY_FG),
                                            CHIP_GRAY_BG,
                                        ),
                                    };
                                chip(ui, prov_label, prov_fg, prov_bg);
                            });
                        },
                    );
                    // The gesture unit is the whole card
                    // (line XA): the signals read over the
                    // card frame's full rect, as the #30
                    // wall and the #20.1.1 entries read
                    // theirs — over the cover rect alone,
                    // clicks on the card body (title, tag
                    // row) sensed nothing, and a double
                    // click there never drilled.
                    let signals = std_card_signals(
                        ui,
                        resp.response.rect,
                        ui.id().with((
                            "canonical-page-card",
                            page.reference_id.as_str(),
                        )),
                        egui::Sense::click_and_drag(),
                    );
                    if signals.open {
                        // Double click drills (site-wide
                        // card gesture): into the #105
                        // canonical light on this page.
                        // The page-entity editor is the
                        // right-click 编辑… item below,
                        // not this seat.
                        acts.push(CanonicalAct::OpenPageLight {
                            version_id: version_id.clone(),
                            slot,
                        });
                    } else if signals.select {
                        ref_toggles.push(page.reference_id.clone());
                    }
                    page_rects.push((slot, resp.response.rect));
                    if signals.response.drag_started() {
                        // The drag's press record (line WK):
                        // the reference id with the card's
                        // title, grip and size for the shared
                        // ghost.
                        let grab_pos = signals
                            .response
                            .interact_pointer_pos()
                            .unwrap_or(resp.response.rect.center());
                        cu.page_drag = Some(CanonCardDrag {
                            id: page.reference_id.clone(),
                            title: title.clone(),
                            grab: grab_pos - resp.response.rect.min,
                            size: resp.response.rect.size(),
                        });
                    }
                    // (The drop resolves after the grid,
                    // line WK: a dragged reference released
                    // over a card takes that card's place in
                    // the order — the same full-order payload
                    // the ↑/↓ seats send.)
                    // Right-click: the page card's whole
                    // operation set (line WV, on the WI
                    // precedent — the card face carries no
                    // buttons). The 标记语言 submenu
                    // (line VB, user ruling 2026-12-06
                    // 23:08) moves this reference into
                    // another language group of the active
                    // version: the landing goes through the
                    // unified service's move (the runner
                    // stamps the created reference
                    // 'manual'); a language the version has
                    // no group for is created on the way
                    // in, and an empty group is a landable
                    // target — the two seats the clipboard
                    // detour never had (DIAG-31-LANGMARK).
                    // The items below it are the seats the
                    // retired card-body button row and
                    // section rows held, with their gating:
                    // the reorder pair grey at the group's
                    // ends and fire the same full-order
                    // ReorderPages payload the drag drop
                    // lands; 合并所选两页 arms only on
                    // exactly two distinct selected
                    // entities; the two input operations
                    // open the group-input modal.
                    let lang_labels: Vec<String> = mark_languages
                        .iter()
                        .map(|lang| {
                            let lang_name = lang_display_name(lang);
                            if lang == &cu.pages_language {
                                format!("{lang_name} · {}", tr("当前"))
                            } else if active_languages.contains(lang) {
                                lang_name
                            } else {
                                format!("{lang_name} · {}", tr("新建组"))
                            }
                        })
                        .collect();
                    let lang_nodes: Vec<CardMenuNode> = mark_languages
                        .iter()
                        .enumerate()
                        .map(|(n, lang)| {
                            CardMenuNode::item_enabled(
                                n,
                                &lang_labels[n],
                                lang != &cu.pages_language,
                            )
                        })
                        .collect();
                    // Manual page merge (line P5-7,
                    // design V2 §2): arms only when
                    // the selection names exactly two
                    // DISTINCT entities — the same
                    // entity referenced twice is one
                    // page, not a merge pair. The pick
                    // itself is answered in the
                    // standard modal below (the panel
                    // this gesture used to arm never
                    // rendered; menu + modal are its
                    // working form, line WV).
                    let distinct_sel: Vec<String> = {
                        let mut ids: Vec<String> = Vec::new();
                        for p in cu.selected_in_shown_order() {
                            if !ids.contains(&p.id) {
                                ids.push(p.id.clone());
                            }
                        }
                        ids
                    };
                    let page_nodes: Vec<CardMenuNode> = vec![
                        CardMenuNode::submenu(tr("标记语言"), lang_nodes),
                        CardMenuNode::Separator,
                        CardMenuNode::item_enabled(100, tr("上移"), slot > 0),
                        CardMenuNode::item_enabled(
                            101,
                            tr("下移"),
                            slot + 1 < refs.len(),
                        ),
                        CardMenuNode::item(102, tr("编辑…")),
                        CardMenuNode::item(103, tr("移除引用")),
                        CardMenuNode::Separator,
                        CardMenuNode::item_enabled(
                            104,
                            tr("合并所选两页"),
                            distinct_sel.len() == 2,
                        ),
                        CardMenuNode::Separator,
                        CardMenuNode::item(105, tr("新建页面…")),
                        CardMenuNode::item(106, tr("引用已有页面…")),
                        CardMenuNode::Separator,
                        CardMenuNode::item_enabled(
                            107,
                            tr("存为拼装…"),
                            !distinct_sel.is_empty(),
                        ),
                    ];
                    match card_context_menu(&signals.response, 160.0, &page_nodes) {
                        Some(n) if n < 100 => {
                            let lang = &mark_languages[n];
                            ref_acts.push(
                                CanonicalRefAct::MoveRefToLanguage {
                                    reference_id: page
                                        .reference_id
                                        .clone(),
                                    language: lang.clone(),
                                    create_group: !active_languages
                                        .contains(lang),
                                },
                            );
                        }
                        Some(100) => {
                            let mut ids = refs.clone();
                            ids.swap(slot, slot - 1);
                            acts.push(CanonicalAct::ReorderPages {
                                version_id: version_id.clone(),
                                language: cu.pages_language.clone(),
                                ordered_reference_ids: ids,
                            });
                        }
                        Some(101) => {
                            let mut ids = refs.clone();
                            ids.swap(slot, slot + 1);
                            acts.push(CanonicalAct::ReorderPages {
                                version_id: version_id.clone(),
                                language: cu.pages_language.clone(),
                                ordered_reference_ids: ids,
                            });
                        }
                        Some(102) => {
                            acts.push(CanonicalAct::OpenPageEditor {
                                page_id: page.id.clone(),
                            });
                        }
                        Some(103) => {
                            acts.push(CanonicalAct::RemoveReference(
                                page.reference_id.clone(),
                            ));
                        }
                        Some(104) => {
                            cu.page_merge_pick = Some((
                                distinct_sel[0].clone(),
                                distinct_sel[1].clone(),
                            ));
                        }
                        Some(105) => {
                            cu.group_input =
                                Some(CanonicalGroupInput::NewPage);
                        }
                        Some(106) => {
                            cu.group_input =
                                Some(CanonicalGroupInput::ReferencePage);
                        }
                        Some(107) => {
                            // Save the selection as an
                            // assembly (line ZC): the name
                            // comes through the group-input
                            // modal, the payload is the
                            // selection in shown order at
                            // confirm time.
                            cu.group_input =
                                Some(CanonicalGroupInput::NewAssembly);
                        }
                        _ => {}
                    }
                }
            });
            ui.spacing_mut().item_spacing = prev_spacing;
            // The page drag's resolve (line WK): the shared
            // drag machine's feedback layer and the drop,
            // resolved after the grid when every page rect is
            // known — the deck walls' deck_drag_target over
            // the collected slots, the shared seam lines at
            // the seat, and the shared title ghost on the
            // Foreground layer (it must survive the trip
            // down to the version wall, where a drop moves
            // the reference into that version — judged in the
            // version wall below). A release below the page
            // wall's band belongs to the version wall, never
            // to a page reorder: the seam resolves only
            // inside the band. The drag state itself clears
            // after the version wall, beside the version
            // drag's own clear.
            if let Some(drag) = cu.page_drag.clone() {
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cu.page_drag = None;
                } else if let Some(pos) = ui.input(|i| {
                    i.pointer.interact_pos().or_else(|| i.pointer.hover_pos())
                }) {
                    let released =
                        ui.input(|i| i.pointer.any_released());
                    let in_band = page_rects
                        .last()
                        .map(|(_, r)| pos.y <= r.bottom() + CARD_GRID_GAP)
                        .unwrap_or(false);
                    if in_band {
                        let target = deck_drag_target(&page_rects, pos);
                        {
                            // The seam marks where the
                            // dragged card lands: in front
                            // of the card under the pointer
                            // (it takes that card's place),
                            // or behind the last card below
                            // the wall.
                            if target < page_rects.len() {
                                paint_seam_line_before(
                                    ui.painter(),
                                    page_rects[target].1,
                                    ui.clip_rect(),
                                );
                            } else if let Some((_, last)) =
                                page_rects.last()
                            {
                                paint_seam_line_after(
                                    ui.painter(),
                                    *last,
                                    ui.clip_rect(),
                                );
                            }
                            if released {
                                if let Some(from) = refs
                                    .iter()
                                    .position(|r| r == &drag.id)
                                {
                                    let mut at = target;
                                    if at > from {
                                        at -= 1;
                                    }
                                    if at != from {
                                        let mut ids = refs.clone();
                                        let moved = ids.remove(from);
                                        ids.insert(at.min(ids.len()), moved);
                                        acts.push(
                                            CanonicalAct::ReorderPages {
                                                version_id: version_id
                                                    .clone(),
                                                language: cu
                                                    .pages_language
                                                    .clone(),
                                                ordered_reference_ids: ids,
                                            },
                                        );
                                    }
                                }
                            }
                        }
                    }
                    let ghost = drag_ghost_rect(
                        pos,
                        drag.grab,
                        drag.size,
                        ui.ctx().content_rect(),
                    );
                    paint_drag_ghost_on(
                        &ui.ctx().layer_painter(egui::LayerId::new(
                            egui::Order::Foreground,
                            egui::Id::new("canon-page-drag-ghost"),
                        )),
                        ghost,
                        &drag.title,
                        1,
                    );
                }
            }
            // The insertion-seam seat (user rulings
            // 2026-12-11 / 2026-12-12, the shared grid
            // seat in drag.rs): clicking the gap between
            // two page cards shows and locates the seam
            // there — it becomes the activation target,
            // its line stays lit, and a later paste lands
            // at that position (page_ref_paste's AtSeam
            // arm). Hovering a gap previews the seam
            // line; the located seam repaints from the
            // shared target every frame. The seat lives
            // only inside the page wall's band, and never
            // while a page drag is armed (the drag owns
            // the seam then).
            if cu.page_drag.is_none() && !page_rects.is_empty() {
                let card_rects: Vec<egui::Rect> =
                    page_rects.iter().map(|(_, r)| *r).collect();
                let band_top = page_rects.first().map(|(_, r)| r.top() - 12.0);
                let band_bottom =
                    page_rects.last().map(|(_, r)| r.bottom() + 12.0);
                let in_band = |pos: egui::Pos2| {
                    band_top.is_some_and(|t| pos.y >= t)
                        && band_bottom.is_some_and(|b| pos.y <= b)
                };
                if let Some(pos) = gap_click_pos(ui, &card_rects) {
                    if in_band(pos) {
                        if let Some(list) = cu.page_list_id() {
                            let seam = deck_drag_target(&page_rects, pos);
                            self.page_ref.target.activate_seam(
                                crate::page_ref_state::SeamAnchor {
                                    list,
                                    before: seam
                                        .checked_sub(1)
                                        .and_then(|i| refs.get(i).cloned()),
                                    after: refs.get(seam).cloned(),
                                },
                            );
                        }
                    }
                }
                let clip = ui.clip_rect();
                let located = match self.page_ref.target.current() {
                    crate::page_ref_state::ActivationTarget::Seam(anchor)
                        if cu.page_list_id().as_ref() == Some(&anchor.list) =>
                    {
                        Some(seam_slot_of(&refs, &anchor.before, &anchor.after))
                    }
                    _ => None,
                };
                if let Some(seam) = located {
                    paint_grid_seam(ui.painter(), &page_rects, seam, clip);
                } else if let Some(pos) = gap_hover_pos(ui, &card_rects) {
                    if in_band(pos) {
                        let seam = deck_drag_target(&page_rects, pos);
                        paint_grid_seam(ui.painter(), &page_rects, seam, clip);
                    }
                }
            }
            // Apply the card toggles (membership only,
            // line YA) and the target activation that
            // rides each click (§3.2).
            for rid in ref_toggles {
                cu.toggle_ref_selection(&rid);
                if let Some(list) = cu.page_list_id() {
                    self.page_ref.target.activate_card(list, rid);
                }
            }
            // (No empty-group note: the section's clean
            // form carries no note rows, line WV — an
            // empty group shows the bare title and grid
            // area, and its first page arrives through a
            // page card's neighbours or the version
            // card's menu seats.)
            }
        }
        // ---- 版本管理: the module's versions ----
        ui.add_space(20.0);
        // The version order the move seats and the merge
        // dialog read, in wall order.
        let order: Vec<String> =
            cu.versions.iter().map(|v| v.id.clone()).collect();
        // The section title is the title kit's section
        // form (line WV): group_header — the kit section
        // title with its anchored rule, in its bare form.
        // All four module-level seats that rode the
        // header's extra slot have retired (user rulings
        // 2026-12-07 08:42 and 08:51, lines XR/XR-2):
        // the into-module 导入 PPT is carried by the OS
        // drop road (a deck dropped on this face lands in
        // the open module as its next formal version
        // through the standing funnel), and the
        // §4.5 clipboard pair （复制版本/剪切版本） by the
        // version cards' right-click menu below, acting
        // on the marked set — the header keeps no seats
        // of its own. (The version cards' own 复制 seat —
        // a new draft born as a copy of the clicked
        // version — was itself retired by the ruling of
        // 2026-12-07 08:54, line XV: 复制 on this face
        // is the §4.5 clipboard registration and
        // nothing else.)
        // One seat hangs here by a LATER ruling (2026-12-07
        // 12:37, line YC): the 保持最新 button, the
        // in-use pin's return-to-automatic — a mode switch
        // for the section as a whole, not a module-level
        // operation of the retired four's kind.
        // The module's in-use state (line YC): the pin,
        // when one stands on a listed formal version, else
        // the automatic mode. The header seat and every
        // version card below read this same state.
        let pinned_id = canonical_pinned_in_use(&cu.module)
            .filter(|p| cu.versions.iter().any(|v| v.id == *p && v.is_formal()))
            .map(str::to_string);
        let pin_stands = pinned_id.is_some();
        group_header(ui, tr("版本管理"), None, 0, |ui| {
            // While a pin stands the button is live and
            // clears it — the module's in-use version
            // derives again （保持最新）. In the automatic
            // state there is nothing to clear, so the
            // button stands greyed with the reason on
            // hover.
            if pin_stands {
                if ui.button(tr("保持最新")).clicked() {
                    acts.push(CanonicalAct::ClearInUsePin);
                }
            } else {
                ui.add_enabled(false, egui::Button::new(tr("保持最新")))
                    .on_disabled_hover_text(tr("当前已是保持最新"));
            }
        });
        let selected_id = cu.selected_version.clone().unwrap_or_default();
        // The module's in-use version, for the card marks:
        // the pinned version while a pin stands, otherwise
        // the same derivation the face's default selection
        // uses — the greatest active formal number, else
        // the first version in wall order.
        let in_use_id = canonical_in_use_version(&cu.versions, pinned_id.as_deref());
        // The language this face presents (line VF, the
        // version cards' 缺译 tag): the global
        // content-language preference — the face keeps no
        // language of its own (line L2); when no
        // preference is known, the face's own resolved
        // landing stands, the loader's last-resort
        // caliber.
        let presented_lang = {
            let pref = self.pref_lang();
            if !pref.is_empty() {
                pref
            } else {
                cu.pages_language.clone()
            }
        };
        // Version cards (line VB): the versions as
        // standard cards — the component's skeleton, the
        // cover the version's first page through the UA
        // channel. A click on the cover picks the version
        // (the thumbnails section above follows the pick
        // — the standing SelectVersion seat, in card
        // form); a double click activates it the same
        // way. Drafts wear the dashed amber border (the
        // Draft card variant stands the frame stroke
        // aside and the dashes are painted over the card
        // rect). Dragging a version card onto another
        // arms the merge confirmation for that pair (the
        // drop itself never merges). The card face is
        // the plain standard card — cover, title, the
        // facts chips and the tag row (line VF: the
        // language facts ride the tag row — draft,
        // per-language pairs, 缺译 — in the seat the
        // overview text line held). Per-version
        // management actions live in the card's
        // right-click menu below, on the same seats and
        // gating the card-body button row used to hold
        // (user ruling 2026-12-07 00:44) — the tag row
        // carries the one face element the later rulings
        // added (2026-12-07 10:01/10:02, line YA): the
        // version number as the row's leading status tag
        // and the 使用 / 在用 button at its right end,
        // both reading the one in-use state — pinned or
        // derived (line YC's dual mode).
        let versions_snapshot = cu.versions.clone();
        let (_, version_cell_w) = showroom_columns_for_width(wall_w, 280.0);
        let prev_spacing = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing =
            egui::vec2(CARD_GRID_GAP, CARD_GRID_GAP);
        ui.horizontal_wrapped(|ui| {
            for (idx, v) in versions_snapshot.iter().enumerate() {
                let vid = v.id.clone();
                let is_selected = vid == selected_id;
                let is_in_use = in_use_id.as_deref() == Some(vid.as_str());
                let is_draft = !v.is_formal();
                let title = v.display_name();
                // The version's merged tags (line VF, on
                // the VC tag caliber): the draft state,
                // one language/count chip pair per
                // language group in stable language order
                // (the code alone until the count read
                // lands), and 缺译 when the version holds
                // no group in the language this face
                // presents. The tag row in the card body
                // carries them; the per-language overview
                // text line gives way to it.
                let mut version_tags = CardTags {
                    draft: is_draft,
                    missing: !presented_lang.is_empty()
                        && !v.languages.iter().any(|l| l.language == presented_lang),
                    // User ruling 2026-12-11: the #31
                    // version cards show no page count —
                    // a new exception beside the #30
                    // module wall's, on the component's
                    // own 页数 switch. The language
                    // chips, 草稿 and 缺译 ride as usual.
                    show_pages: false,
                    ..Default::default()
                };
                let mut groups: Vec<&CanonicalLanguage> = v.languages.iter().collect();
                groups.sort_by(|a, b| a.language.cmp(&b.language));
                for l in groups {
                    let count = v
                        .page_counts
                        .iter()
                        .find(|(lang, _)| lang == &l.language)
                        .map(|(_, count)| *count as i64);
                    version_tags.lang_pages.push((l.language.clone(), count));
                }
                // This version's place in the §4.5
                // clipboard selection (mark order is
                // payload order, §7.1): the card face
                // shows it as a chip, the right-click
                // menu toggles it.
                let mark_pos = cu.clip_version_selection.iter().position(|x| x == &vid);
                // The gesture read comes BEFORE the card
                // (line YA — the XF card_rects discipline,
                // the site-wide stop-propagation form for
                // cards that carry a face button): the tag
                // row's use button must keep its own rect
                // in the hit test, and a signals read
                // allocated after the card would sense the
                // button's clicks as card clicks. The rect
                // is the previous frame's; a card in its
                // first frame has none and reads no
                // gestures that frame.
                let pre_signals = cu.version_card_rects.get(&vid).map(|rect| {
                    std_card_signals(
                        ui,
                        *rect,
                        ui.id().with(("canonical-version-card", vid.as_str())),
                        egui::Sense::click_and_drag(),
                    )
                });
                // The tag-row use button's clicks, reported
                // out of the card body closure; the acts are
                // pushed after the card. Two seats share the
                // button's place (line YC): pinning （使用 on
                // a formal version) and plain activation
                // （在用 on the in-use version).
                let mut pin_hit = false;
                let mut activate_hit = false;
                let resp = self.std_card(
                    ui,
                    StdCard {
                        width: version_cell_w,
                        min_height: version_cell_w * 9.0 / 16.0
                            + CARD_BODY_H,
                        title: &title,
                        cover: &vid,
                        cover_page: 0,
                        cover_lang: None,
                        cover_presentation: None,
                        selected: is_selected,
                        scope: None,
                        variant: if is_draft {
                            CardVariant::Draft
                        } else {
                            CardVariant::Normal
                        },
                    },
                    |app, ui| {
                        // The tag row (line YA, user rulings
                        // 2026-12-07 10:01/10:02; the button's
                        // semantics completed by line YC,
                        // ruling 2026-12-07 12:37). The
                        // version number leads the row as a
                        // status tag: accent-filled while
                        // this version is the in-use one,
                        // the standing grey chip colours
                        // otherwise. The facts tags follow,
                        // and the row's right end carries
                        // the use button — 在用 on the
                        // in-use version, 使用 on the rest —
                        // the button the operation seat, the
                        // number's colour the state echo,
                        // both reading the same in-use state
                        // (`canonical_in_use_version`). That
                        // state is dual-mode since line YC:
                        // pinned by this very button （使用
                        // on a formal version writes the pin
                        // through PinInUse, and the face's
                        // selection follows it), or derived
                        // in the automatic mode the section
                        // header's 保持最新 button restores.
                        // A draft's 使用 stands greyed with
                        // its reason — drafts can never be
                        // pinned (pin purity), and core
                        // refuses the write as well. The
                        // 在用 button keeps the standing
                        // activation seat, SelectVersion, so
                        // the thumbnails section above
                        // follows the pick, as it follows
                        // every version pick (line VB).
                        ui.horizontal_wrapped(|ui| {
                            // The number's chip (line YA):
                            // the version number leads the
                            // tag row even though the card's
                            // first line is now the name
                            // (user ruling 2026-12-11).
                            let number_label = v.label();
                            if is_in_use {
                                chip(ui, &number_label, egui::Color32::WHITE, ACCENT);
                            } else {
                                chip(
                                    ui,
                                    &number_label,
                                    palette_color(CHIP_GRAY_FG),
                                    CHIP_GRAY_BG,
                                );
                            }
                            card_tags(ui, &version_tags);
                            // The review chip stands IN
                            // the tag row with the rest
                            // (user ruling 2026-12-12),
                            // never on a row of its own;
                            // read live from the local
                            // library, not the snapshot's
                            // `review_mark`, so the
                            // toolbar toggle shows or
                            // clears it in the same
                            // frame — the snapshot copy
                            // only refreshes on reload,
                            // which read as "needs a
                            // refresh" on the device.
                            let review_source = app
                                .review_mark_source(&vid)
                                .or_else(|| v.review_mark.clone());
                            if let Some(source) = &review_source {
                                App::paint_review_chip(ui, source);
                            }
                            // The §4.5 clipboard mark as
                            // a fact on the face (its
                            // toggle lives in the card's
                            // right-click menu): the
                            // number is the version's
                            // place in the payload's
                            // selection order (§7.1) —
                            // what you mark is what
                            // pastes, in this order. It
                            // rides the tag row beside
                            // the review chip.
                            if let Some(pos) = mark_pos {
                                chip(
                                    ui,
                                    &format!("✓{}", pos + 1),
                                    palette_color(CHIP_GRAY_FG),
                                    CHIP_GRAY_BG,
                                );
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if is_in_use {
                                        let btn = egui::Button::new(
                                            egui::RichText::new(tr("在用"))
                                                .color(egui::Color32::WHITE),
                                        )
                                        .fill(ACCENT);
                                        if ui.add(btn).clicked() {
                                            activate_hit = true;
                                        }
                                    } else if is_draft {
                                        ui.add_enabled(false, egui::Button::new(tr("使用")))
                                            .on_disabled_hover_text(tr("草稿不能设为在用"));
                                    } else if ui.button(tr("使用")).clicked() {
                                        pin_hit = true;
                                    }
                                },
                            );
                        });
                    },
                );
                if is_draft {
                    dashed_card_border(
                        ui.painter(),
                        resp.response.rect,
                        CARD_RADIUS as f32,
                        if is_selected {
                            ACCENT
                        } else {
                            palette_color(CHIP_ORANGE_FG)
                        },
                        CARD_STROKE_W,
                    );
                }
                // The rect this frame leaves behind for
                // the next frame's gesture read (line YA).
                cu.version_card_rects
                    .insert(vid.clone(), resp.response.rect);
                if pin_hit {
                    acts.push(CanonicalAct::PinInUse(vid.clone()));
                }
                if activate_hit {
                    acts.push(CanonicalAct::SelectVersion(vid.clone()));
                }
                // The whole card is the gesture unit here
                // too (line XA, the page cards' note
                // above) — consumed from the pre-allocated
                // read above (line YA); a card in its
                // first frame has no read yet.
                if let Some(signals) = &pre_signals {
                    if signals.open {
                        // Double click drills (site-wide
                        // card gesture, user ruling
                        // 2026-12-06): select this version
                        // so the thumbnails above follow,
                        // then into the #105 canonical
                        // light over this version's
                        // presented group on its first
                        // page — the version card's drill
                        // landing, the same light the page
                        // cards above open on the clicked
                        // slot. The card's operations stay
                        // on the right-click menu and the
                        // tag row's use button.
                        acts.push(CanonicalAct::SelectVersion(vid.clone()));
                        acts.push(CanonicalAct::OpenPageLight {
                            version_id: vid.clone(),
                            slot: 0,
                        });
                    } else if signals.select {
                        acts.push(CanonicalAct::SelectVersion(vid.clone()));
                    }
                    if signals.response.drag_started() {
                        // The drag's press record (line
                        // WK): the version id with the
                        // card's title, grip and size for
                        // the shared ghost.
                        let grab_pos = signals
                            .response
                            .interact_pointer_pos()
                            .unwrap_or(resp.response.rect.center());
                        cu.version_drag = Some(CanonCardDrag {
                            id: vid.clone(),
                            title: title.clone(),
                            grab: grab_pos - resp.response.rect.min,
                            size: resp.response.rect.size(),
                        });
                    }
                }
                // The drop: a dragged version released over
                // this card merges into it on release
                // (consumed = dragged, subject = this
                // card) — no confirmation stands between
                // the drop and the merge (user ruling
                // 2026-12-07 13:27, line YK). While the drag
                // hovers this card, the shared dashed onto
                // frame marks it as the merge subject (line
                // WK — the feedback layer the drag used to
                // lack).
                if let Some(src) = cu.version_drag.clone() {
                    if src.id != vid {
                        let drop = ui.interact(
                            resp.response.rect,
                            ui.id().with((
                                "canonical-version-drop",
                                vid.as_str(),
                            )),
                            egui::Sense::hover(),
                        );
                        if drop.hovered() {
                            let r = resp.response.rect.shrink(0.5);
                            let stroke =
                                egui::Stroke::new(1.0, palette_color(ACCENT));
                            let corners = [
                                r.left_top(),
                                r.right_top(),
                                r.right_bottom(),
                                r.left_bottom(),
                                r.left_top(),
                            ];
                            for shape in egui::Shape::dashed_line(
                                &corners,
                                stroke,
                                5.0,
                                4.0,
                            ) {
                                ui.painter().add(shape);
                            }
                            if ui.input(|i| i.pointer.any_released())
                            {
                                // The drop fires the merge
                                // act directly (line YK):
                                // subject = the dropped-on
                                // card, consumed = the
                                // dragged version.
                                acts.push(CanonicalAct::Merge {
                                    subject_id: vid.clone(),
                                    consumed_id: src.id.clone(),
                                });
                            }
                        }
                    }
                }
                // A page card dragged onto this version card
                // moves the reference into this version
                // (line WK, restoring the retired face's
                // page-onto-version drop): the landing is
                // the target version's presented-language
                // group, through the unified service's move
                // — the runner's MoveRefToVersion works it
                // out. The selected version itself is no
                // target: its group is the page wall above.
                // The hovered target wears the same dashed
                // onto frame while the page drag rides over
                // it.
                if let Some(pdrag) = cu.page_drag.clone() {
                    if vid != selected_id {
                        let drop = ui.interact(
                            resp.response.rect,
                            ui.id().with((
                                "canonical-page-version-drop",
                                vid.as_str(),
                            )),
                            egui::Sense::hover(),
                        );
                        if drop.hovered() {
                            let r = resp.response.rect.shrink(0.5);
                            let stroke =
                                egui::Stroke::new(1.0, palette_color(ACCENT));
                            let corners = [
                                r.left_top(),
                                r.right_top(),
                                r.right_bottom(),
                                r.left_bottom(),
                                r.left_top(),
                            ];
                            for shape in egui::Shape::dashed_line(
                                &corners,
                                stroke,
                                5.0,
                                4.0,
                            ) {
                                ui.painter().add(shape);
                            }
                            if ui.input(|i| i.pointer.any_released())
                            {
                                ref_acts.push(
                                    CanonicalRefAct::MoveRefToVersion {
                                        reference_id: pdrag.id.clone(),
                                        target_version_id: vid.clone(),
                                    },
                                );
                            }
                        }
                    }
                }
                // Right-click: every per-version operation
                // (user ruling 2026-12-07 00:44 — the card
                // face carries no buttons). The items are
                // the seats the card-body button row held,
                // with the same gating: the mark toggles
                // this version's place in the §4.5
                // clipboard selection, the copy/cut pair
                // beside it registers that marked set
                // (line XR-2), 转正 exists only on
                // drafts, the move seats grey at the
                // wall's ends, and each item fires the
                // same act or dialog its button fired.
                let tier_labels = [tr("小修改"), tr("大修改"), tr("新版本")];
                const TIERS: [&str; 3] = ["patch", "minor", "major"];
                let mut version_nodes: Vec<CardMenuNode> = Vec::new();
                version_nodes.push(CardMenuNode::item(
                    0,
                    if mark_pos.is_some() {
                        tr("取消标记")
                    } else {
                        tr("标记")
                    },
                ));
                // The §4.5 clipboard registration (line
                // XR-2, user ruling 2026-12-07 08:51):
                // copy/cut the marked set, in mark order.
                // The pair rode the section header's
                // extra slot until this line; the acts
                // fired and the payload are the header
                // seats' own, and the gating is theirs
                // too — grey while nothing is marked.
                version_nodes.push(CardMenuNode::item_enabled(
                    505,
                    tr("复制版本"),
                    !cu.clip_version_selection.is_empty(),
                ));
                version_nodes.push(CardMenuNode::item_enabled(
                    506,
                    tr("剪切版本"),
                    !cu.clip_version_selection.is_empty(),
                ));
                if !v.is_formal() {
                    // The three-tier increment pick
                    // rides the item as a submenu (line
                    // WV — the inline panel this
                    // replaces asked the same three
                    // tiers; the act fired is the
                    // panel's own Formalize).
                    version_nodes.push(CardMenuNode::submenu(
                        tr("转正"),
                        tier_labels
                            .iter()
                            .enumerate()
                            .map(|(n, label)| {
                                CardMenuNode::item(100 + n, *label)
                            })
                            .collect(),
                    ));
                }
                if v.is_formal() {
                    // A formal move renumbers (move !=
                    // merge, handover §4.5): the
                    // increment pick rides the item as
                    // a submenu (line WV — the panel
                    // this replaces asked the same
                    // three tiers after the seat was
                    // chosen; the submenu asks them on
                    // the seat itself, and the act is
                    // the panel's own MoveVersion
                    // payload — swap is remove +
                    // insert for an adjacent target).
                    // The seats grey at the wall's
                    // ends, as the buttons did.
                    version_nodes.push(CardMenuNode::submenu_enabled(
                        tr("上移"),
                        idx > 0,
                        tier_labels
                            .iter()
                            .enumerate()
                            .map(|(n, label)| {
                                CardMenuNode::item(200 + n, *label)
                            })
                            .collect(),
                    ));
                    version_nodes.push(CardMenuNode::submenu_enabled(
                        tr("下移"),
                        idx + 1 < order.len(),
                        tier_labels
                            .iter()
                            .enumerate()
                            .map(|(n, label)| {
                                CardMenuNode::item(300 + n, *label)
                            })
                            .collect(),
                    ));
                } else {
                    version_nodes.push(CardMenuNode::item_enabled(
                        210,
                        tr("上移"),
                        idx > 0,
                    ));
                    version_nodes.push(CardMenuNode::item_enabled(
                        310,
                        tr("下移"),
                        idx + 1 < order.len(),
                    ));
                }
                // The merge pick (line WV): the
                // subjects ride the item as a submenu,
                // and the pick fires the merge act
                // directly — the same direct execution
                // a version-card drop lands (line YK).
                // Merging never asks an increment
                // (§5.3).
                let merge_rows: Vec<(usize, String)> = versions_snapshot
                    .iter()
                    .enumerate()
                    .filter(|(_, other)| other.id != vid)
                    .map(|(n, other)| (n, other.label()))
                    .collect();
                let merge_nodes: Vec<CardMenuNode> = merge_rows
                    .iter()
                    .map(|(n, label)| CardMenuNode::item(400 + n, label))
                    .collect();
                version_nodes.push(CardMenuNode::submenu_enabled(
                    tr("合并到"),
                    order.len() > 1,
                    merge_nodes,
                ));
                // The card name's seat (user ruling
                // 2026-12-11): rename rides the same
                // group-input modal as the other text
                // operations, seeded with the current name.
                version_nodes.push(CardMenuNode::item(507, tr("重命名")));
                version_nodes.push(CardMenuNode::item(501, tr("全屏编辑")));
                version_nodes.push(CardMenuNode::item(502, tr("删除")));
                version_nodes.push(CardMenuNode::Separator);
                // Language-group seats (line WV —
                // the thumbnail section's retired
                // input row): the add names its
                // target version on this very card
                // (its text field rides the
                // group-input modal below); the
                // remove names the face's shown
                // group, so it stands only on the
                // ACTIVE version's card, while a
                // group is shown.
                version_nodes.push(CardMenuNode::item(503, tr("添加语言组…")));
                let drop_lang_label = format!(
                    "{}「{}」",
                    tr("删除语言组"),
                    cu.pages_language
                );
                if vid == selected_id && !cu.pages_language.is_empty() {
                    version_nodes.push(CardMenuNode::item(
                        504,
                        &drop_lang_label,
                    ));
                }
                // The menu hangs on the pre-allocated
                // read's response (line YA); a card in its
                // first frame offers no menu yet.
                let picked = pre_signals.as_ref().and_then(|signals| {
                    card_context_menu(&signals.response, 160.0, &version_nodes)
                });
                match picked {
                    Some(0) => {
                        if let Some(pos) = mark_pos {
                            cu.clip_version_selection.remove(pos);
                        } else {
                            cu.clip_version_selection.push(vid.clone());
                        }
                    }
                    Some(505) => {
                        acts.push(CanonicalAct::ClipCopyVersions {
                            version_ids: cu.clip_version_selection.clone(),
                        });
                    }
                    Some(506) => {
                        acts.push(CanonicalAct::ClipCutVersions {
                            version_ids: cu.clip_version_selection.clone(),
                        });
                    }
                    Some(n) if (100..103).contains(&n) => {
                        acts.push(CanonicalAct::Formalize {
                            version_id: vid.clone(),
                            increment: TIERS[n - 100],
                        });
                    }
                    Some(n) if (200..203).contains(&n) => {
                        let mut ids = order.clone();
                        ids.swap(idx, idx - 1);
                        acts.push(CanonicalAct::MoveVersion {
                            version_id: vid.clone(),
                            ordered_ids: ids,
                            increment: Some(TIERS[n - 200]),
                        });
                    }
                    Some(210) => {
                        let mut ids = order.clone();
                        ids.swap(idx, idx - 1);
                        acts.push(CanonicalAct::MoveVersion {
                            version_id: vid.clone(),
                            ordered_ids: ids,
                            increment: None,
                        });
                    }
                    Some(n) if (300..303).contains(&n) => {
                        let mut ids = order.clone();
                        ids.swap(idx, idx + 1);
                        acts.push(CanonicalAct::MoveVersion {
                            version_id: vid.clone(),
                            ordered_ids: ids,
                            increment: Some(TIERS[n - 300]),
                        });
                    }
                    Some(310) => {
                        let mut ids = order.clone();
                        ids.swap(idx, idx + 1);
                        acts.push(CanonicalAct::MoveVersion {
                            version_id: vid.clone(),
                            ordered_ids: ids,
                            increment: None,
                        });
                    }
                    Some(n) if n >= 400 && n < 500 => {
                        // The 合并到 pick fires the merge
                        // directly, like the drop (line YK):
                        // subject = the picked version,
                        // consumed = this card.
                        let other = &versions_snapshot[n - 400];
                        acts.push(CanonicalAct::Merge {
                            subject_id: other.id.clone(),
                            consumed_id: vid.clone(),
                        });
                    }
                    Some(507) => {
                        cu.version_name = v.name.clone();
                        cu.group_input = Some(
                            CanonicalGroupInput::RenameVersion {
                                version_id: vid.clone(),
                            },
                        );
                    }
                    Some(501) => {
                        // #106 on this version (line
                        // VN): the editor opens on the
                        // version's presented language
                        // group; drafts save back in
                        // place, formal versions save as
                        // new drafts — the editor session
                        // owns the governance from here.
                        acts.push(CanonicalAct::OpenFullEditor {
                            version_id: vid.clone(),
                        });
                    }
                    Some(502) => {
                        acts.push(CanonicalAct::TrashVersion(vid.clone()));
                    }
                    Some(503) => {
                        cu.group_input = Some(
                            CanonicalGroupInput::AddLanguage {
                                version_id: vid.clone(),
                            },
                        );
                    }
                    Some(504) => {
                        acts.push(CanonicalAct::RemoveLanguage {
                            version_id: vid.clone(),
                            language: cu.pages_language.clone(),
                        });
                    }
                    _ => {}
                }
            }
        });
        // Prune the gesture rects of versions that left
        // the wall (line YA).
        cu.version_card_rects.retain(|id, _| {
            versions_snapshot.iter().any(|v| &v.id == id)
        });
        ui.spacing_mut().item_spacing = prev_spacing;
        // The version drag's ghost (line WK): the shared
        // transparent title ghost on the Foreground layer —
        // the layer the page drag's ghost rides above.
        if let Some(drag) = cu.version_drag.clone() {
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cu.version_drag = None;
            } else if let Some(pos) = ui.input(|i| {
                i.pointer.interact_pos().or_else(|| i.pointer.hover_pos())
            }) {
                let ghost = drag_ghost_rect(
                    pos,
                    drag.grab,
                    drag.size,
                    ui.ctx().content_rect(),
                );
                paint_drag_ghost_on(
                    &ui.ctx().layer_painter(egui::LayerId::new(
                        egui::Order::Foreground,
                        egui::Id::new("canon-version-drag-ghost"),
                    )),
                    ghost,
                    &drag.title,
                    1,
                );
            }
        }
        if ui.input(|i| i.pointer.any_released()) {
            cu.version_drag = None;
            // The page drag's clear stands here too (line
            // WK): a page drag released over the version
            // wall was spent by the drop check above, and
            // its own section no longer clears it early.
            cu.page_drag = None;
        }
        // (No empty-wall note below the section: the
        // clean form carries no note rows under 版本管理
        // either, line WV — a module with no versions
        // shows the bare title; its first version
        // arrives through the drop import road.)
        // ---- dialogs (the standard modal family) ----
        // (No version merge confirmation stands here: the
        // drop and the 合并到 pick fire the merge act
        // directly, user ruling 2026-12-07 13:27, line YK.)
        // The page merge survivor pick (line WV): the
        // standard confirmation modal with the two
        // entities as its two answers — the primary
        // keeps the first-selected entity, the alt keeps
        // the second; merging never auto-picks (design
        // V2 §2). Every dismissal clears the arm.
        if let Some((first_id, second_id)) = cu.page_merge_pick.clone() {
            let title_of = |id: &str| {
                cu.pages
                    .iter()
                    .find(|p| p.id == id)
                    .map(|p| {
                        if p.title.is_empty() {
                            tr("（无标题）").to_string()
                        } else {
                            p.title.clone()
                        }
                    })
                    .unwrap_or_else(|| id.to_string())
            };
            let keep_first = format!("{}「{}」", tr("保留"), title_of(&first_id));
            let keep_second = format!("{}「{}」", tr("保留"), title_of(&second_id));
            match crate::modal_kit::confirm(
                ui.ctx(),
                egui::Id::new("canonical-page-merge"),
                crate::modal_kit::ConfirmSpec::new(
                    tr("合并所选两页"),
                    tr("合并后保留页的身份存续，被合并页的全部引用改指保留页。请选择保留哪一页。"),
                    &keep_first,
                )
                .alt(&keep_second),
            ) {
                crate::modal_kit::ConfirmOutcome::Confirmed => {
                    acts.push(CanonicalAct::MergePages {
                        winner_id: first_id,
                        loser_id: second_id,
                    });
                    cu.page_merge_pick = None;
                }
                crate::modal_kit::ConfirmOutcome::Alt => {
                    acts.push(CanonicalAct::MergePages {
                        winner_id: second_id,
                        loser_id: first_id,
                    });
                    cu.page_merge_pick = None;
                }
                crate::modal_kit::ConfirmOutcome::Cancelled => {
                    cu.page_merge_pick = None;
                }
                _ => {}
            }
        }
        // The group-input form modal (line WV): the one
        // text field the armed operation needs, on the
        // standard form surface (modal_kit::show +
        // footer — the form-dialog family). Confirm
        // fires the same act the retired section-row
        // button fired, against the same targets (the
        // add-language arm names its version; the page
        // arms land in the shown group of the active
        // version); every dismissal just closes.
        if let Some(input) = cu.group_input.clone() {
            let (title, hint, confirm_label) = match &input {
                CanonicalGroupInput::AddLanguage { .. } => {
                    (tr("添加语言组"), tr("语言代码"), tr("添加"))
                }
                CanonicalGroupInput::NewPage => {
                    (tr("新建页面"), tr("新页面标题"), tr("新建"))
                }
                CanonicalGroupInput::ReferencePage => {
                    (tr("引用已有页面"), tr("已有页面 ID"), tr("引用"))
                },
                CanonicalGroupInput::NewAssembly => {
                    (tr("存为拼装"), tr("拼装名称"), tr("保存"))
                }
                CanonicalGroupInput::RenameVersion { .. } => {
                    (tr("重命名"), tr("版本名称"), tr("确定"))
                }
            };
            let mut submitted = false;
            let resp = crate::modal_kit::show(
                ui.ctx(),
                crate::modal_kit::ModalSpec::new(
                    egui::Id::new("canonical-group-input"),
                    title,
                    ChromeIcon::Bell,
                )
                .no_icon()
                .width(420.0),
                |ui| {
                    {
                        let buffer = match &input {
                            CanonicalGroupInput::AddLanguage { .. } => {
                                &mut cu.new_language
                            }
                            CanonicalGroupInput::NewPage => &mut cu.new_page_title,
                            CanonicalGroupInput::ReferencePage => {
                                &mut cu.ref_page_id
                            }
                            CanonicalGroupInput::NewAssembly => {
                                &mut cu.assembly_name
                            }
                            CanonicalGroupInput::RenameVersion { .. } => {
                                &mut cu.version_name
                            }
                        };
                        ui.add(
                            egui::TextEdit::singleline(buffer)
                                .desired_width(260.0)
                                .hint_text(hint),
                        );
                    }
                    let enabled = match &input {
                        CanonicalGroupInput::NewPage => true,
                        CanonicalGroupInput::AddLanguage { .. } => {
                            !cu.new_language.trim().is_empty()
                        }
                        CanonicalGroupInput::ReferencePage => {
                            !cu.ref_page_id.trim().is_empty()
                        }
                        CanonicalGroupInput::NewAssembly => {
                            !cu.assembly_name.trim().is_empty()
                        }
                        CanonicalGroupInput::RenameVersion { .. } => {
                            !cu.version_name.trim().is_empty()
                        }
                    };
                    submitted = crate::modal_kit::footer(ui, confirm_label, enabled);
                },
            );
            if resp.should_close() {
                cu.group_input = None;
            } else if submitted {
                match &input {
                    CanonicalGroupInput::AddLanguage { version_id } => {
                        let lang = cu.new_language.trim().to_string();
                        if !lang.is_empty() {
                            acts.push(CanonicalAct::AddLanguage {
                                version_id: version_id.clone(),
                                language: lang,
                            });
                            cu.new_language.clear();
                        }
                    }
                    CanonicalGroupInput::NewPage => {
                        if let Some(version) = &version {
                            acts.push(CanonicalAct::AddPage {
                                version_id: version.id.clone(),
                                language: cu.pages_language.clone(),
                                title: cu.new_page_title.trim().to_string(),
                            });
                            cu.new_page_title.clear();
                        }
                    }
                    CanonicalGroupInput::ReferencePage => {
                        let pid = cu.ref_page_id.trim().to_string();
                        if !pid.is_empty() {
                            if let Some(version) = &version {
                                acts.push(CanonicalAct::ReferencePage {
                                    version_id: version.id.clone(),
                                    language: cu.pages_language.clone(),
                                    page_id: pid,
                                });
                                cu.ref_page_id.clear();
                            }
                        }
                    }
                    CanonicalGroupInput::RenameVersion { version_id } => {
                        let name = cu.version_name.trim().to_string();
                        if !name.is_empty() {
                            acts.push(CanonicalAct::RenameVersion {
                                version_id: version_id.clone(),
                                name,
                            });
                            cu.version_name.clear();
                        }
                    }
                    CanonicalGroupInput::NewAssembly => {
                        let name = cu.assembly_name.trim().to_string();
                        let page_ids: Vec<String> = cu
                            .selected_in_shown_order()
                            .iter()
                            .map(|p| p.id.clone())
                            .collect();
                        if !name.is_empty() && !page_ids.is_empty() {
                            acts.push(CanonicalAct::CreateAssembly {
                                name,
                                page_ids,
                            });
                            cu.assembly_name.clear();
                        }
                    }
                }
                cu.group_input = None;
            }
        }

        // ---- page editor panel ----
        let edit_page_id = match &cu.dialog {
            Some(CanonicalDialog::EditPage { page_id }) => Some(page_id.clone()),
            _ => None,
        };
        if let Some(pid) = edit_page_id {
            let page = cu.pages.iter().find(|p| p.id == pid).cloned();
            ui.add_space(6.0);
            let panel = egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.label(panel_title_text(tr("编辑页面（全局共享实体）")));
                if let Some(page) = &page {
                    if page.reference_count > 1 {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} {} {}",
                                tr("此页面正在被多个位置引用（共"),
                                page.reference_count,
                                tr("处）。修改页面内容后，其他引用位置也会同步受到影响。")
                            ))
                            .color(egui::Color32::from_rgb(0xb0, 0x6a, 0x00)),
                        );
                    }
                    if let Some(size) = cu.edit_content_size {
                        ui.label(format!("{} {size} {}", tr("当前内容"), tr("字节")));
                    }
                    ui.horizontal(|ui| {
                        ui.label(tr("标题"));
                        ui.add(
                            egui::TextEdit::singleline(&mut cu.edit_title)
                                .desired_width(240.0),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label(tr("描述"));
                        ui.add(
                            egui::TextEdit::singleline(&mut cu.edit_desc)
                                .desired_width(240.0),
                        );
                    });
                    ui.label(tr("讲稿"));
                    ui.add(
                        egui::TextEdit::multiline(&mut cu.edit_notes)
                            .desired_width(360.0)
                            .desired_rows(4),
                    );
                    ui.horizontal(|ui| {
                        if ui.button(tr("保存信息")).clicked() {
                            acts.push(CanonicalAct::SavePageMeta {
                                page_id: pid.clone(),
                                content_hash: page.content_hash.clone(),
                                title: cu.edit_title.trim().to_string(),
                                description: cu.edit_desc.trim().to_string(),
                                notes_text: cu.edit_notes.clone(),
                            });
                        }
                        if ui.button(tr("从文件替换内容…")).clicked() {
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("PPTX", &["pptx"])
                                .pick_file()
                            {
                                match std::fs::read(&path) {
                                    Ok(bytes) => {
                                        acts.push(
                                            CanonicalAct::ReplacePageContent {
                                                page_id: pid.clone(),
                                                data_base64: b64e(&bytes),
                                                title: cu
                                                    .edit_title
                                                    .trim()
                                                    .to_string(),
                                                description: cu
                                                    .edit_desc
                                                    .trim()
                                                    .to_string(),
                                                notes_text: cu.edit_notes.clone(),
                                            },
                                        );
                                    }
                                    Err(e) => {
                                        self.say(format!(
                                            "{}：{e}",
                                            tr("读取文件失败")
                                        ));
                                    }
                                }
                            }
                        }
                        if ui.button(tr("关闭")).clicked() {
                            dialog_clear = true;
                        }
                    });
                } else {
                    ui.label(tr("该页面已不在当前页面组中。"));
                    if ui.button(tr("关闭")).clicked() {
                        dialog_clear = true;
                    }
                }
            });
            let panel_rect = panel.response.rect;
            if cu.edit_panel_scroll_pending {
                cu.edit_panel_scroll_pending = false;
                ui.scroll_to_rect(panel_rect, Some(egui::Align::Min));
            }
        }

        if dialog_clear {
            cu.dialog = None;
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
        let st = self.build_canonical_pages_notes(
            &view_title,
            &view_pages,
            titles,
            canon_notes,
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
        let st = self.build_canonical_pages_notes(
            &view_title,
            &view_pages,
            titles,
            canon_notes,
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
        self.open_canonical_version_show(&view_title, &version_id, mode);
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
        self.open_canonical_version_show(&view_title, &version_id, mode);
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
    ) {
        match self.local.as_ref().and_then(|l| {
            l.assemble_product_material_deck("module_version", version_id)
        }) {
            Some(Ok((bytes, count))) => {
                self.open_deck_views(view_title, &bytes, count, mode, 0);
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

// ----------------------------------------------------------------
// Tests: the canonical face's render-data assembly, in the
// detail page's standing test shape (pure functions over the
// route payloads).
// ----------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn ver(id: &str, kind: &str, number: Option<&str>, position: i64) -> Value {
        json!({
            "id": id,
            "module_id": "m1",
            "kind": kind,
            "number": number,
            "created_ms": 1,
            "position": position,
            "trashed_ms": null,
        })
    }

    #[test]
    fn versions_parse_and_default_picks_greatest_formal_number() {
        let resp = json!({ "versions": [
            ver("d1", "draft", None, 0),
            ver("f2", "formal", Some("2.0.0"), 1),
            ver("f10", "formal", Some("10.0.0"), 2),
            ver("f15", "formal", Some("1.5.0"), 3),
        ]});
        let versions = canonical_versions_from(&resp);
        assert_eq!(versions.len(), 4);
        assert_eq!(versions[0].kind, "draft");
        assert_eq!(versions[0].number, None);
        assert_eq!(versions[1].label(), "v2.0.0");
        assert_eq!(versions[0].label(), tr("草稿"));
        // SemVer comparison, not lexicographic: 10.0.0 > 2.0.0,
        // and the draft never outranks a formal version.
        assert_eq!(
            canonical_default_version(&versions).as_deref(),
            Some("f10")
        );
    }

    #[test]
    fn in_use_version_prefers_a_formal_pin_and_falls_back_to_the_derivation() {
        let resp = json!({ "versions": [
            ver("d1", "draft", None, 0),
            ver("f2", "formal", Some("2.0.0"), 1),
            ver("f10", "formal", Some("10.0.0"), 2),
        ]});
        let versions = canonical_versions_from(&resp);
        // A pin on a listed formal version wins over the
        // greatest number (line YC).
        assert_eq!(
            canonical_in_use_version(&versions, Some("f2")).as_deref(),
            Some("f2")
        );
        // No pin: the derived greatest formal answers.
        assert_eq!(
            canonical_in_use_version(&versions, None).as_deref(),
            Some("f10")
        );
        // A pin naming a draft or an unlisted version is
        // not honored on the face either — core's read
        // falls back the same way.
        assert_eq!(
            canonical_in_use_version(&versions, Some("d1")).as_deref(),
            Some("f10")
        );
        assert_eq!(
            canonical_in_use_version(&versions, Some("gone")).as_deref(),
            Some("f10")
        );
        // The pin reads off the module payload; a payload
        // without the field is the automatic mode.
        let module = json!({ "id": "m", "pinned_in_use_version_id": "f2" });
        assert_eq!(canonical_pinned_in_use(&module), Some("f2"));
        let module = json!({ "id": "m", "pinned_in_use_version_id": null });
        assert_eq!(canonical_pinned_in_use(&module), None);
        let module = json!({ "id": "m" });
        assert_eq!(canonical_pinned_in_use(&module), None);
    }

    #[test]
    fn default_version_falls_back_to_first_when_only_drafts() {
        let resp = json!({ "versions": [
            ver("d1", "draft", None, 0),
            ver("d2", "draft", None, 1),
        ]});
        let versions = canonical_versions_from(&resp);
        assert_eq!(
            canonical_default_version(&versions).as_deref(),
            Some("d1")
        );
        assert_eq!(canonical_default_version(&[]), None);
    }

    #[test]
    fn pages_carry_reference_identity_apart_from_entity() {
        let resp = json!({
            "version_id": "f1",
            "requested_language": "en",
            "language": "zh",
            "fallback": true,
            "pages": [{
                "id": "page-entity-1",
                "reference_id": "ref-9",
                "group_id": "g1",
                "position": 0,
                "content_hash": "abc",
                "title": "封面",
                "description": "",
                "reference_count": 3,
            }],
        });
        let (language, fallback, pages) = canonical_pages_from(&resp);
        assert_eq!(language, "zh");
        assert!(fallback);
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].id, "page-entity-1");
        assert_eq!(pages[0].reference_id, "ref-9");
        assert_eq!(pages[0].reference_count, 3);
    }

    #[test]
    fn version_detail_facts_parse_counts_and_review_mark() {
        // Line UD: the version detail read carries the
        // card facts — per-language page counts and the
        // review mark — beside the language groups.
        let resp = json!({
            "version_id": "f1",
            "languages": [
                { "id": "lc1", "version_id": "f1", "language": "zh", "page_group_id": "g-zh" },
                { "id": "lc2", "version_id": "f1", "language": "en", "page_group_id": "g-en" },
            ],
            "page_counts": [
                { "language": "zh", "page_count": 12 },
                { "language": "en", "page_count": 8 },
            ],
            "review_mark": { "source": "machine" },
        });
        let counts = canonical_page_counts_from(&resp);
        assert_eq!(
            counts,
            [("zh".to_string(), 12), ("en".to_string(), 8)]
        );
        assert_eq!(
            canonical_review_mark_from(&resp).as_deref(),
            Some("machine")
        );
        // A read without the facts (an older payload shape)
        // parses to no counts and no mark, never a panic.
        let bare = json!({ "version_id": "f1", "languages": [] });
        assert!(canonical_page_counts_from(&bare).is_empty());
        assert_eq!(canonical_review_mark_from(&bare), None);
        let unmarked = json!({ "review_mark": null });
        assert_eq!(canonical_review_mark_from(&unmarked), None);
    }

    #[test]
    fn languages_attach_per_version_from_detail_payload() {
        let resp = json!({
            "version_id": "f1",
            "languages": [
                { "id": "lc1", "version_id": "f1", "language": "zh", "page_group_id": "g-zh" },
                { "id": "lc2", "version_id": "f1", "language": "en", "page_group_id": "g-en" },
            ],
        });
        let langs = canonical_languages_from(&resp);
        assert_eq!(langs.len(), 2);
        assert_eq!(langs[0].language, "zh");
        assert_eq!(langs[1].page_group_id, "g-en");
    }

    #[test]
    fn session_preservation_keeps_valid_selection_and_drops_dead_dialog() {
        let mut fresh = CanonicalUnit::not_found(String::new());
        fresh.found = true;
        fresh.versions = vec![
            canonical_version_from(&ver("f1", "formal", Some("1.0.0"), 0)),
            canonical_version_from(&ver("d1", "draft", None, 1)),
        ];
        let mut old = CanonicalUnit::not_found(String::new());
        old.selected_version = Some("d1".to_string());
        old.dialog = Some(CanonicalDialog::EditPage {
            page_id: "gone".to_string(),
        });
        old.new_page_title = "草稿标题".to_string();
        fresh.preserve_session_from(&old);
        assert_eq!(fresh.selected_version.as_deref(), Some("d1"));
        assert!(fresh.dialog.is_none());
        assert_eq!(fresh.new_page_title, "草稿标题");
    }

    #[test]
    fn language_rebuild_clears_session_and_keeps_snapshot() {
        let mut cu = CanonicalUnit::not_found(String::new());
        cu.found = true;
        cu.versions = vec![canonical_version_from(&ver(
            "f1",
            "formal",
            Some("1.0.0"),
            0,
        ))];
        cu.selected_version = Some("f1".to_string());
        cu.pages_language = "zh".to_string();
        cu.dialog = Some(CanonicalDialog::EditPage {
            page_id: "p1".to_string(),
        });
        cu.edit_title = "未保存标题".to_string();
        cu.edit_desc = "未保存简介".to_string();
        cu.edit_notes = "未保存讲稿".to_string();
        cu.edit_content_size = Some(42);
        cu.selected_refs = vec!["ref-1".to_string(), "ref-2".to_string()];
        cu.selection_group = "g-zh".to_string();
        cu.clip_version_selection = vec!["f1".to_string()];
        cu.purge_armed = Some("t1".to_string());
        cu.new_page_title = "新页".to_string();
        cu.ref_page_id = "p9".to_string();
        cu.new_language = "en".to_string();
        cu.clear_session_for_language_rebuild();
        // Session half: everything is gone — the unsaved
        // edit buffers are discarded with the dialog that
        // held them (spec §五: no commit, no draft kept).
        assert!(cu.dialog.is_none());
        assert!(cu.edit_title.is_empty());
        assert!(cu.edit_desc.is_empty());
        assert!(cu.edit_notes.is_empty());
        assert!(cu.edit_content_size.is_none());
        assert!(cu.selected_refs.is_empty());
        assert!(cu.selection_group.is_empty());
        assert!(cu.clip_version_selection.is_empty());
        assert!(cu.purge_armed.is_none());
        assert!(cu.new_page_title.is_empty());
        assert!(cu.ref_page_id.is_empty());
        assert!(cu.new_language.is_empty());
        // Snapshot half: untouched — the reload that
        // follows the clear owns the re-resolution.
        assert_eq!(cu.selected_version.as_deref(), Some("f1"));
        assert_eq!(cu.versions.len(), 1);
        assert_eq!(cu.pages_language, "zh");
    }

    #[test]
    fn detail_payload_feeds_header_and_keeps_old_body_out() {
        let mut cu = CanonicalUnit::not_found(String::new());
        cu.found = true;
        cu.module = json!({
            "id": "m1", "name": "模块甲", "description": "简介",
            "group_id": "g", "folder_id": "", "created_ms": 1,
        });
        let payload = canonical_detail_payload(&cu);
        assert_eq!(s(&payload["unit"], "name"), "模块甲");
        // No renditions: the old-model body renders nothing
        // for a canonical frame by construction.
        assert!(payload.get("renditions").is_none());
    }

    // ---- Line W: page-reference wiring -------------------

    fn page_row(id: &str, reference_id: &str) -> CanonicalPage {
        CanonicalPage {
            id: id.to_string(),
            reference_id: reference_id.to_string(),
            group_id: "g1".to_string(),
            position: 0,
            content_hash: String::new(),
            title: String::new(),
            description: String::new(),
            notes_text: String::new(),
            fingerprint: String::new(),
            text_fp: String::new(),
            loose_fp: String::new(),
            provenance: "auto".to_string(),
            reference_count: 1,
        }
    }

    #[test]
    fn selection_toggles_are_membership_only() {
        // Line YA (user ruling 2026-12-07 09:57): the
        // selection records no click order — a re-click
        // removes the reference, and nothing about the
        // set remembers when a member arrived.
        let mut cu = CanonicalUnit::not_found(String::new());
        cu.toggle_ref_selection("r2");
        cu.toggle_ref_selection("r1");
        cu.toggle_ref_selection("r3");
        assert_eq!(cu.selected_refs.len(), 3);
        cu.toggle_ref_selection("r1");
        assert_eq!(cu.selected_refs.len(), 2);
        assert!(!cu.selected_refs.iter().any(|r| r == "r1"));
        cu.toggle_ref_selection("r1");
        assert_eq!(cu.selected_refs.len(), 3);
    }

    #[test]
    fn selection_reads_back_in_shown_order() {
        // Whatever order the clicks landed in, the
        // selection's consumers (clipboard, delete,
        // export, the full editor's entry page) see the
        // shown group's presentation order (line YA).
        let mut cu = CanonicalUnit::not_found(String::new());
        cu.pages = vec![
            page_row("p1", "r1"),
            page_row("p2", "r2"),
            page_row("p3", "r3"),
        ];
        cu.toggle_ref_selection("r3");
        cu.toggle_ref_selection("r1");
        let shown: Vec<&str> = cu
            .selected_in_shown_order()
            .iter()
            .map(|p| p.reference_id.as_str())
            .collect();
        assert_eq!(shown, ["r1", "r3"]);
    }

    #[test]
    fn session_preservation_keeps_editor_for_a_standing_page() {
        // Line YA's regression pin: the snapshot reload
        // validates the page editor against the FILLED
        // pages (the loader now preserves only after its
        // fill — preserved against the still-empty page
        // list, the dialog died on every act reload and
        // the page cards' double click never landed).
        // This test pins the contract that ordering
        // relies on: with the fresh snapshot's pages
        // populated, a standing page's editor — fields
        // and scroll debt included — survives.
        let mut old = CanonicalUnit::not_found(String::new());
        old.dialog = Some(CanonicalDialog::EditPage {
            page_id: "p1".to_string(),
        });
        old.edit_title = "标题".to_string();
        old.edit_desc = "说明".to_string();
        old.edit_notes = "讲稿".to_string();
        old.edit_content_size = Some(42);
        old.edit_panel_scroll_pending = true;
        let mut fresh = CanonicalUnit::not_found(String::new());
        fresh.pages = vec![page_row("p1", "r1"), page_row("p2", "r2")];
        fresh.preserve_session_from(&old);
        assert!(matches!(
            fresh.dialog,
            Some(CanonicalDialog::EditPage { ref page_id }) if page_id.as_str() == "p1"
        ));
        assert_eq!(fresh.edit_title, "标题");
        assert_eq!(fresh.edit_desc, "说明");
        assert_eq!(fresh.edit_notes, "讲稿");
        assert_eq!(fresh.edit_content_size, Some(42));
        assert!(fresh.edit_panel_scroll_pending);
    }

    #[test]
    fn group_identity_comes_from_the_shown_language() {
        // §6.2: the face's list identity is (UnitDetail,
        // group:<shown group>) — the group of the language
        // the pages actually resolved to.
        let mut cu = CanonicalUnit::not_found(String::new());
        cu.found = true;
        cu.versions = vec![CanonicalVersion {
            id: "v1".to_string(),
            kind: "draft".to_string(),
            number: None,
            name: String::new(),
            position: 0,
            page_counts: Vec::new(),
            review_mark: None,
            languages: vec![
                CanonicalLanguage {
                    language: "zh".to_string(),
                    page_group_id: "g-zh".to_string(),
                },
                CanonicalLanguage {
                    language: "en".to_string(),
                    page_group_id: "g-en".to_string(),
                },
            ],
        }];
        cu.selected_version = Some("v1".to_string());
        cu.pages_language = "en".to_string();
        assert_eq!(cu.current_group_id().as_deref(), Some("g-en"));
        let list = cu.page_list_id().expect("list id");
        assert_eq!(list.kind, WorkspaceKind::UnitDetail);
        assert_eq!(list.key, "group:g-en");
        assert_eq!(group_of_list(&list), Some("g-en"));
        // Another workspace's list never names a group here.
        let other = ListId::new(WorkspaceKind::Index, "group:g-en");
        assert_eq!(group_of_list(&other), None);
    }

    #[test]
    fn records_assemble_from_outcome_shapes() {
        // The bookkeeping rule: records come from the
        // service's own outcome shapes; enrichment only
        // fills the entity fields of §9.2 snapshots.
        let mut enrich = RefEnrichment::new();
        enrich.insert(
            "r-new".to_string(),
            (
                "h-a".to_string(),
                "甲".to_string(),
                "d".to_string(),
                "讲稿甲".to_string(),
                "fp-a".to_string(),
                "tfp-a".to_string(),
                "lfp-a".to_string(),
                "manual".to_string(),
            ),
        );
        let copy = copy_record_from_outcome(
            &json!({
                "target_group_id": "g2",
                "inserted": [
                    {"reference_id": "r-new", "page_id": "p-a", "group_id": "g2", "position": 0},
                    {"reference_id": "r-new2", "page_id": "p-b", "group_id": "g2", "position": 1},
                ],
            }),
            &enrich,
        );
        let RefOpRecord::Copy { created } = copy else {
            panic!("copy record");
        };
        assert_eq!(created.len(), 2);
        assert_eq!(created[0].reference_id, "r-new");
        assert_eq!(created[0].page_id, "p-a");
        assert_eq!(created[0].group_id, "g2");
        assert_eq!(created[0].position, 0);
        assert_eq!(created[0].content_hash, "h-a");
        assert_eq!(created[0].title, "甲");
        assert_eq!(created[0].notes_text, "讲稿甲");
        assert_eq!(created[0].provenance, "manual");
        // No enrichment available: identity fields still
        // land verbatim, entity fields stay empty.
        assert_eq!(created[1].reference_id, "r-new2");
        assert_eq!(created[1].content_hash, "");
        assert_eq!(created[1].provenance, "auto");

        let delete = delete_record_from_outcome(
            &json!({
                "removed": [
                    {"reference_id": "r-old", "page_id": "p-a", "group_id": "g1", "position": 3},
                ],
                "group_orders": [{"group_id": "g1", "reference_ids": []}],
            }),
            &enrich,
        );
        let RefOpRecord::Delete { removed } = delete else {
            panic!("delete record");
        };
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].position, 3);

        let reorder = reorder_record_from_outcome(
            &json!({
                "group_id": "g1",
                "previous_order": ["a", "b"],
                "new_order": ["b", "a"],
            }),
            "v1",
            "zh",
        );
        assert_eq!(
            reorder,
            RefOpRecord::Reorder {
                version_id: "v1".to_string(),
                language: "zh".to_string(),
                before: vec!["a".to_string(), "b".to_string()],
                after: vec!["b".to_string(), "a".to_string()],
            }
        );
    }

    // -- End-to-end chains: gesture-shaped route calls ->
    // record assembly -> history replay (acceptance C/D/G
    // at the deepest UI-reachable seam: the local dispatch
    // the face's runners call). --

    fn ref_chain_call(
        local: &crate::local_store::LocalStore,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Value {
        local
            .dispatch(method, path, body.as_ref())
            .expect("route claimed")
            .expect("route ok")
    }

    /// (local, root, v1, v2, g1, g2, v1 rows as
    /// (reference_id, page_id) in order A/B/C)
    fn ref_chain_fixture() -> (
        crate::local_store::LocalStore,
        std::path::PathBuf,
        String,
        String,
        String,
        String,
        Vec<(String, String)>,
    ) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qimu-line-w-{}-{stamp}",
            std::process::id()
        ));
        let local = crate::local_store::LocalStore::open(&root).unwrap();
        let module = ref_chain_call(
            &local,
            "POST",
            "/v1/modules",
            Some(json!({
                "name": "线W链路模块",
                "description": "",
                "group_id": local.default_group_id.clone(),
                "folder_id": "",
            })),
        );
        let module_id = s(&module["module"], "id");
        let mk_version = |local: &crate::local_store::LocalStore| -> String {
            let v = ref_chain_call(
                local,
                "POST",
                &format!("/v1/modules/{module_id}/versions"),
                Some(json!({ "kind": "draft" })),
            );
            s(&v["version"], "id")
        };
        let v1 = mk_version(&local);
        let v2 = mk_version(&local);
        let mut rows = Vec::new();
        for (hash, title) in [("h-a", "甲"), ("h-b", "乙"), ("h-c", "丙")] {
            let page = ref_chain_call(
                &local,
                "POST",
                &format!("/v1/module-versions/{v1}/pages"),
                Some(json!({
                    "language": "zh",
                    "content_hash": hash,
                    "title": title,
                    "description": "",
                })),
            );
            rows.push((
                s(&page["page"], "reference_id"),
                s(&page["page"], "id"),
            ));
        }
        ref_chain_call(
            &local,
            "POST",
            &format!("/v1/module-versions/{v2}/languages"),
            Some(json!({ "language": "zh" })),
        );
        let group_of = |local: &crate::local_store::LocalStore,
                        vid: &str|
         -> String {
            let langs = ref_chain_call(
                local,
                "GET",
                &format!("/v1/module-versions/{vid}/languages"),
                None,
            );
            s(&langs["languages"][0], "page_group_id")
        };
        let g1 = group_of(&local, &v1);
        let g2 = group_of(&local, &v2);
        (local, root, v1, v2, g1, g2, rows)
    }

    fn ref_chain_pages(
        local: &crate::local_store::LocalStore,
        vid: &str,
    ) -> Vec<CanonicalPage> {
        let resp = ref_chain_call(
            local,
            "GET",
            &format!("/v1/module-versions/{vid}/pages?language=zh"),
            None,
        );
        canonical_pages_from(&resp).2
    }

    fn ref_ids(pages: &[CanonicalPage]) -> Vec<String> {
        pages.iter().map(|p| p.reference_id.clone()).collect()
    }

    #[test]
    fn copy_chain_records_then_undo_redo_replays() {
        // Acceptance C/D: copy A into v2 through the
        // service, assemble the record the way the face's
        // paste runner does, replay it back and forth.
        let (local, root, v1, v2, _g1, g2, rows) = ref_chain_fixture();
        let outcome = ref_chain_call(
            &local,
            "POST",
            "/v1/page-ref-ops/copy",
            Some(json!({
                "source_reference_ids": [rows[0].0.clone()],
                "anchor": { "group_id": g2 },
            })),
        );
        let created_id = s(&outcome["inserted"][0], "reference_id");
        // Enrichment from the fresh destination read, as in
        // page_ref_paste.
        let enrich = enrichment_from_pages(&ref_chain_pages(&local, &v2));
        let record = copy_record_from_outcome(&outcome, &enrich);
        let RefOpRecord::Copy { created } = &record else {
            panic!("copy record");
        };
        assert_eq!(created[0].reference_id, created_id);
        assert_eq!(created[0].page_id, rows[0].1);
        assert_eq!(created[0].content_hash, "h-a");

        let mut history = crate::page_history::PageRefHistory::new();
        history.record(record);
        {
            let mut store = local.store.lock().unwrap();
            assert!(history.undo(&mut *store).unwrap());
        }
        assert!(ref_chain_pages(&local, &v2).is_empty());
        assert_eq!(ref_chain_pages(&local, &v1).len(), 3);
        {
            let mut store = local.store.lock().unwrap();
            assert!(history.redo(&mut *store).unwrap());
        }
        assert_eq!(ref_ids(&ref_chain_pages(&local, &v2)), [created_id]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn move_chain_undo_restores_the_source_order() {
        // Acceptance C (cut): B leaves v1 for v2; undo puts
        // the source group's order back exactly (§9.3).
        let (local, root, v1, v2, _g1, g2, rows) = ref_chain_fixture();
        let before = ref_chain_pages(&local, &v1);
        let outcome = ref_chain_call(
            &local,
            "POST",
            "/v1/page-ref-ops/move",
            Some(json!({
                "source_reference_ids": [rows[1].0.clone()],
                "anchor": { "group_id": g2 },
            })),
        );
        let mut enrich = enrichment_from_pages(&before);
        enrich.extend(enrichment_from_pages(&ref_chain_pages(&local, &v2)));
        let record = move_record_from_outcome(&outcome, &enrich);
        assert_eq!(
            ref_ids(&ref_chain_pages(&local, &v1)),
            [rows[0].0.clone(), rows[2].0.clone()]
        );
        let mut history = crate::page_history::PageRefHistory::new();
        history.record(record);
        {
            let mut store = local.store.lock().unwrap();
            assert!(history.undo(&mut *store).unwrap());
        }
        assert_eq!(
            ref_ids(&ref_chain_pages(&local, &v1)),
            [
                rows[0].0.clone(),
                rows[1].0.clone(),
                rows[2].0.clone()
            ]
        );
        assert!(ref_chain_pages(&local, &v2).is_empty());
        {
            let mut store = local.store.lock().unwrap();
            assert!(history.redo(&mut *store).unwrap());
        }
        assert_eq!(
            ref_ids(&ref_chain_pages(&local, &v1)),
            [rows[0].0.clone(), rows[2].0.clone()]
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn delete_chain_undo_restores_the_position() {
        // Acceptance G: deleting a reference removes no
        // entity; undo restores the reference at its slot.
        let (local, root, v1, _v2, _g1, _g2, rows) = ref_chain_fixture();
        let before = ref_chain_pages(&local, &v1);
        let outcome = ref_chain_call(
            &local,
            "POST",
            "/v1/page-ref-ops/delete",
            Some(json!({ "reference_ids": [rows[1].0.clone()] })),
        );
        let record = delete_record_from_outcome(
            &outcome,
            &enrichment_from_pages(&before),
        );
        assert_eq!(
            ref_ids(&ref_chain_pages(&local, &v1)),
            [rows[0].0.clone(), rows[2].0.clone()]
        );
        let mut history = crate::page_history::PageRefHistory::new();
        history.record(record);
        {
            let mut store = local.store.lock().unwrap();
            assert!(history.undo(&mut *store).unwrap());
        }
        assert_eq!(
            ref_ids(&ref_chain_pages(&local, &v1)),
            [
                rows[0].0.clone(),
                rows[1].0.clone(),
                rows[2].0.clone()
            ]
        );
        {
            let mut store = local.store.lock().unwrap();
            assert!(history.redo(&mut *store).unwrap());
        }
        assert_eq!(
            ref_ids(&ref_chain_pages(&local, &v1)),
            [rows[0].0.clone(), rows[2].0.clone()]
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn reorder_chain_undo_redo_swaps_the_orders() {
        // Acceptance D: a drag reorder records both orders;
        // undo/redo swap them mechanically (§9.3).
        let (local, root, v1, _v2, _g1, _g2, rows) = ref_chain_fixture();
        let new_order = vec![
            rows[2].0.clone(),
            rows[0].0.clone(),
            rows[1].0.clone(),
        ];
        let outcome = ref_chain_call(
            &local,
            "POST",
            "/v1/page-ref-ops/reorder",
            Some(json!({
                "version_id": v1.clone(),
                "language": "zh",
                "ordered_reference_ids": new_order,
            })),
        );
        let record = reorder_record_from_outcome(&outcome, &v1, "zh");
        assert_eq!(ref_ids(&ref_chain_pages(&local, &v1)), new_order);
        let mut history = crate::page_history::PageRefHistory::new();
        history.record(record);
        {
            let mut store = local.store.lock().unwrap();
            assert!(history.undo(&mut *store).unwrap());
        }
        assert_eq!(
            ref_ids(&ref_chain_pages(&local, &v1)),
            [
                rows[0].0.clone(),
                rows[1].0.clone(),
                rows[2].0.clone()
            ]
        );
        {
            let mut store = local.store.lock().unwrap();
            assert!(history.redo(&mut *store).unwrap());
        }
        assert_eq!(ref_ids(&ref_chain_pages(&local, &v1)), new_order);
        std::fs::remove_dir_all(&root).ok();
    }
}
