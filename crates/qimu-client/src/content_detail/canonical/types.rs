//! Split from the parent file (converge batch 5, pure move).

use super::*;

use crate::page_edit_scope::PageEditScopeChoice;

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

/// One module's import ledger and reference counts
/// (ruling 2026-12-21), as GET
/// /v1/modules/{id}/import-stats answered them: the #31
/// detail panel's numbers and the republish dialog's
/// impact sizing. `last_created_ms` is 0 when no import
/// ever landed in the module.
#[derive(Clone, Copy, Default)]
pub(crate) struct ModuleImportStats {
    pub batches: i64,
    pub occurrences: i64,
    pub reused: i64,
    pub last_created_ms: i64,
    pub latest_index_refs: i64,
    pub fixed_index_refs: i64,
    pub latest_demo_refs: i64,
    pub fixed_demo_refs: i64,
}

/// The republish dialog's standing state (ruling
/// 2026-12-21, 我方新增): the historical formal version
/// being republished, its number for the dialog's
/// wording, and the editable new-number field seeded
/// with the latest formal number's minor bump.
#[derive(Clone)]
pub(crate) struct RepublishPrompt {
    pub version_id: String,
    pub source_number: String,
    pub number_input: String,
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
    /// Optional cross-language translation associations
    /// touching this page entity, either direction (line
    /// C), as the pages read carried them. Zero is the
    /// language-unique default, not a missing translation.
    pub translation_link_count: i64,
    /// True while some source page this page translates
    /// from has moved since the link was declared / last
    /// reviewed — the card's 「待更新」 tag (line C).
    /// Derived in core at read time; editing this page
    /// never clears it, only a review does.
    pub translation_stale: bool,
}

/// One declared translation association as the link panel
/// lists it (line C): the route's row, direction read
/// against the panel's page.
#[derive(Clone)]
pub(crate) struct TranslationLinkRow {
    pub id: String,
    pub source_page_id: String,
    pub target_page_id: String,
    pub source_title: String,
    pub target_title: String,
    pub stale: bool,
}

/// One candidate page for a new association: a page of
/// another language group of the shown version (line C).
/// Candidates are a convenience seat, not a constraint —
/// the core link names any two page entities; this face
/// offers the same version's other groups, where a
/// translation pair ordinarily stands.
#[derive(Clone)]
pub(crate) struct TranslationCandidate {
    pub page_id: String,
    pub language: String,
    pub title: String,
}

/// The translation-link panel's standing state (line C):
/// the page it was opened on, its associations as last
/// read, and the candidate pages of the version's other
/// language groups. Session state — it survives the act
/// reloads its own writes trigger (the runner refetches
/// the rows), and dies with a language rebuild like every
/// other session prompt.
#[derive(Clone)]
pub(crate) struct TranslationLinkPanel {
    pub page_id: String,
    pub page_title: String,
    pub links: Vec<TranslationLinkRow>,
    pub candidates: Vec<TranslationCandidate>,
}

/// The canonical face's one remaining inline panel (line
/// WV, user ruling 2026-12-07 01:14): the page editor, a
/// text-field form that cannot live in a menu. Every other
/// former panel retired into the cards' right-click menus
/// and the standard modal family — the formalize / move
/// increment picks are menu submenus now, the version
/// merge picks arm the merge confirmation (user
/// ruling 2026-12-20, overturning 2026-12-07),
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
    EditNumber {
        version_id: String,
        expected: qimu_core::module_model::NumberOrder,
        edit: qimu_core::module_model::NumberEdit,
    },
    /// Republish a historical formal version as a new
    /// formal version under the chosen number (ruling
    /// 2026-12-21, 我方新增): POST
    /// /v1/module-versions/{id}/republish. The face's
    /// selection follows the new version.
    Republish {
        version_id: String,
        number: String,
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
    /// Paste the clipboard into this module (line S6
    /// menu wiring): S3's dispatch decides the landing
    /// (version payload → version zone, page payload →
    /// page group).
    IndependentDraft(String),
    ClipPaste,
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
    /// Open the page revision history panel (line
    /// B1c): the page card's right-click 修订历史…
    /// seat. Carries the entity id and the title the
    /// card presented; the panel itself reads the
    /// ledger through the local dispatch routes.
    OpenPageRevisions {
        page_id: String,
        page_title: String,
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
        /// The reference the edit was made from (line B1b):
        /// the scope adapter names it on the wire, and the
        /// core requires it for a current-position-only
        /// landing.
        reference_id: String,
        /// The picked edit scope (line B1b): update-all by
        /// default and for a singly-referenced page, else
        /// whatever the three-way dialog confirmed.
        scope: PageEditScopeChoice,
        content_hash: String,
        title: String,
        description: String,
        notes_text: String,
    },
    ReplacePageContent {
        page_id: String,
        reference_id: String,
        scope: PageEditScopeChoice,
        data_base64: String,
        title: String,
        description: String,
        notes_text: String,
    },
    /// Open the translation-link panel on one page (line
    /// C): the runner reads the page's associations and
    /// the version's other-group candidates, then arms
    /// the panel in the session state.
    OpenTranslationLinks {
        page_id: String,
        page_title: String,
    },
    /// Declare one association from the panel (line C):
    /// source = original, target = its translation. The
    /// panel stays open on refreshed rows.
    LinkTranslation {
        source_page_id: String,
        target_page_id: String,
    },
    /// Remove one association from the panel (line C).
    UnlinkTranslation {
        link_id: String,
    },
    /// Review one association from the panel (line C):
    /// clears that link's stale state.
    ReviewTranslationLink {
        link_id: String,
    },
    /// Numeric-consistency check of one association from
    /// the panel (line C): report-only, raises the report
    /// window; edits neither page and clears no stale mark.
    CheckTranslationNumbers {
        link_id: String,
    },
    /// Review every incoming association of one page
    /// (line C): the page card menu's mark-reviewed seat,
    /// clearing the card's 「待更新」 tag.
    ReviewPageTranslations {
        page_id: String,
    },
}

/// A shared-page edit held for its scope pick (line B1b):
/// the save the editor panel was about to fire, parked
/// while the three-way dialog stands. Confirming fires the
/// same act with the picked scope; cancelling drops the
/// request and saves nothing. Only a page with more than
/// one reference parks here — a singly-referenced page
/// saves directly, as before.
#[derive(Clone)]
pub(crate) enum ScopedPageEdit {
    SaveMeta {
        page_id: String,
        reference_id: String,
        content_hash: String,
        title: String,
        description: String,
        notes_text: String,
    },
    ReplaceContent {
        page_id: String,
        reference_id: String,
        data_base64: String,
        title: String,
        description: String,
        notes_text: String,
    },
    /// Open the translation-link panel on one page (line
    /// C): the runner reads the page's associations and
    /// the version's other-group candidates, then arms
    /// the panel in the session state.
    OpenTranslationLinks {
        page_id: String,
        page_title: String,
    },
    /// Declare one association from the panel (line C):
    /// source = original, target = its translation. The
    /// panel stays open on refreshed rows.
    LinkTranslation {
        source_page_id: String,
        target_page_id: String,
    },
    /// Remove one association from the panel (line C).
    UnlinkTranslation {
        link_id: String,
    },
    /// Review one association from the panel (line C):
    /// clears that link's stale state.
    ReviewTranslationLink {
        link_id: String,
    },
    /// Numeric-consistency check of one association from
    /// the panel (line C): report-only, raises the report
    /// window; edits neither page and clears no stale mark.
    CheckTranslationNumbers {
        link_id: String,
    },
    /// Review every incoming association of one page
    /// (line C): the page card menu's mark-reviewed seat,
    /// clearing the card's 「待更新」 tag.
    ReviewPageTranslations {
        page_id: String,
    },
}

impl ScopedPageEdit {
    /// The edited page's title as the request carries it,
    /// for the scope dialog's subtitle.
    pub(crate) fn title(&self) -> &str {
        match self {
            Self::SaveMeta { title, .. } | Self::ReplaceContent { title, .. } => {
                title
            }
            Self::OpenTranslationLinks { page_title, .. } => page_title,
            // The remaining translation requests carry no
            // page title (only ids); the scope dialog's
            // subtitle reads empty for them. They never
            // park for a scope pick in practice — the
            // panel and card-menu seats fire the matching
            // CanonicalAct directly.
            Self::LinkTranslation { .. } => "",
            Self::UnlinkTranslation { .. } => "",
            Self::ReviewTranslationLink { .. } => "",
            Self::CheckTranslationNumbers { .. } => "",
            Self::ReviewPageTranslations { .. } => "",
        }
    }

    /// The act this request fires once its scope is picked.
    pub(crate) fn into_act(self, scope: PageEditScopeChoice) -> CanonicalAct {
        match self {
            Self::SaveMeta {
                page_id,
                reference_id,
                content_hash,
                title,
                description,
                notes_text,
            } => CanonicalAct::SavePageMeta {
                page_id,
                reference_id,
                scope,
                content_hash,
                title,
                description,
                notes_text,
            },
            Self::ReplaceContent {
                page_id,
                reference_id,
                data_base64,
                title,
                description,
                notes_text,
            } => CanonicalAct::ReplacePageContent {
                page_id,
                reference_id,
                scope,
                data_base64,
                title,
                description,
                notes_text,
            },
            // Translation requests carry no edit scope:
            // they forward to the same-named act as-is
            // (the picked scope does not apply).
            Self::OpenTranslationLinks {
                page_id,
                page_title,
            } => CanonicalAct::OpenTranslationLinks {
                page_id,
                page_title,
            },
            Self::LinkTranslation {
                source_page_id,
                target_page_id,
            } => CanonicalAct::LinkTranslation {
                source_page_id,
                target_page_id,
            },
            Self::UnlinkTranslation { link_id } => {
                CanonicalAct::UnlinkTranslation { link_id }
            }
            Self::ReviewTranslationLink { link_id } => {
                CanonicalAct::ReviewTranslationLink { link_id }
            }
            Self::CheckTranslationNumbers { link_id } => {
                CanonicalAct::CheckTranslationNumbers { link_id }
            }
            Self::ReviewPageTranslations { page_id } => {
                CanonicalAct::ReviewPageTranslations { page_id }
            }
        }
    }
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
    /// The shared card-drag seat (line B): the whole
    /// dragged set in display order (S5 batch drag --
    /// the selection when the pressed card stands in it,
    /// else the pressed card alone), the ghost's title /
    /// grip / size, and the site-wide 0.25s long-press
    /// gate. `id` stays the pressed card (merge subject
    /// checks read it). Both drags were movement-armed
    /// (drag_started) until the six-capability
    /// convergence put every card wall on the one seat.
    pub seat: CardDragSeat,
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
    /// Whether the number-undo seat can fire: the module
    /// detail read's verdict (snapshot present and the
    /// wall still matches it). Stale = greyed menu seat.
    pub number_undo_available: bool,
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
    /// The module's import ledger + reference counts
    /// (ruling 2026-12-21): the detail panel's data and
    /// the republish dialog's impact sizing. None when
    /// the stats read failed — the face renders without
    /// it, never blocked by it.
    pub import_stats: Option<ModuleImportStats>,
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
    /// The republish dialog (ruling 2026-12-21) while it
    /// stands: a transient prompt like `group_input`,
    /// armed by the version card menu and spent by the
    /// dialog's confirm / dismissal.
    pub republish_prompt: Option<RepublishPrompt>,
    /// A shared-page edit awaiting its scope pick (line
    /// B1b): the parked request, the page's live reference
    /// count as the editor panel read it (the dialog's
    /// impact sizing), and the current pick, defaulting to
    /// update-all. A transient prompt like `group_input`:
    /// it does not survive a snapshot reload.
    pub edit_scope_pick: Option<(ScopedPageEdit, i64, PageEditScopeChoice)>,
    /// The version card being dragged (line VB), as its
    /// press record (line WK): set at drag start, spent by
    /// the drop check over another version card, cleared
    /// when the pointer releases. Session-transient — a
    /// snapshot reload drops it with the gesture.
    pub version_drag: Option<CanonCardDrag>,
    /// One modal for draft promotion, formal moves, rename and undo.
    pub number_prompt: Option<(String, qimu_core::module_model::NumberEdit)>,
    pub version_move_pick: Option<(String, Vec<String>)>,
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
    /// The translation-link panel (line C), while it
    /// stands open on one page of the shown group.
    pub translation_panel: Option<TranslationLinkPanel>,
}

impl CanonicalUnit {
    pub(crate) fn not_found(error: String) -> Self {
        Self {
            found: false,
            load_error: error,
            module: Value::Null,
            versions: Vec::new(),
            number_undo_available: false,
            trashed: Vec::new(),
            selected_version: None,
            pages: Vec::new(),
            pages_language: String::new(),
            pages_fallback: false,
            page_counts: Vec::new(),
            import_stats: None,
            dialog: None,
            purge_armed: None,
            clip_version_selection: Vec::new(),
            page_merge_pick: None,
            group_input: None,
            republish_prompt: None,
            edit_scope_pick: None,
            version_drag: None,
            number_prompt: None,
            version_move_pick: None,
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
            translation_panel: None,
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
        // A formal move's armed tier pick carries over
        // while its version stands: the same-module cut
        // paste arms it and its caller reloads the frame
        // before the dialog renders (§4.5, ruling
        // 2026-12-20), so dropping it here would eat the
        // renumber dialog the paste just asked for.
        self.version_move_pick = match &old.version_move_pick {
            Some((version_id, order))
                if self.versions.iter().any(|v| &v.id == version_id) =>
            {
                Some((version_id.clone(), order.clone()))
            }
            _ => None,
        };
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
        // The translation-link panel (line C) carries over
        // while its page stands in the shown group: its
        // own writes reload the snapshot, and the runner
        // refetches the rows into the carried panel.
        self.translation_panel = match &old.translation_panel {
            Some(panel) if self.pages.iter().any(|p| p.id == panel.page_id) => {
                Some(panel.clone())
            }
            _ => None,
        };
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
        self.republish_prompt = None;
        self.edit_scope_pick = None;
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
        self.translation_panel = None;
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
            ListId::page_group(&g)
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

    /// Card actions use the visible selection only when it includes this card.
    pub(crate) fn card_reference_ids(&self, reference_id: &str) -> Vec<String> {
        if !self.selected_refs.iter().any(|id| id == reference_id) {
            return vec![reference_id.to_owned()];
        }
        self.selected_in_shown_order()
            .into_iter()
            .map(|page| page.reference_id.clone())
            .collect()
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
