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
    pub position: i64,
    pub languages: Vec<CanonicalLanguage>,
    /// Page count per language group, as the version detail
    /// read carried it (line UD — the version cards show the
    /// group overview with its counts). Empty until that
    /// read lands (the versions list itself carries none).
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

/// The modal-ish inline panels of the canonical face. They
/// render inside the body (the face owns no overlay), one at
/// a time.
pub(crate) enum CanonicalDialog {
    /// Three-tier formalize choice for one draft.
    Formalize { version_id: String },
    /// Move one formal version: the drop seat is chosen, the
    /// increment is what this panel asks (move != merge,
    /// handover §4.5). Drafts never see this panel — their
    /// moves carry no increment and execute at once.
    Move {
        version_id: String,
        target_index: usize,
    },
    /// Pick the merge subject for one consumed version.
    /// Merging never asks an increment (§5.3).
    MergePick { consumed_id: String },
    /// Page editor for one shared entity: metadata plus the
    /// canonical content channel (GET/PUT
    /// /v1/module-pages/{id}[/content]).
    EditPage { page_id: String },
    /// Pick the survivor of a manual page merge between the
    /// two selected page entities (line P5-7, design V2 §2):
    /// merging never auto-picks a winner -- the user names
    /// the entity that survives.
    PageMergePick { first_id: String, second_id: String },
}

/// Deferred outcomes of one canonical body draw, executed
/// after the draw (the DetailAct discipline: the draw
/// borrows the frame, the store work runs after).
pub(crate) enum CanonicalAct {
    SelectVersion(String),
    CreateDraft,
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
    CopyVersion {
        source_id: String,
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
    /// Merge one page entity into another (line P5-7, design
    /// V2 §2): every reference to the loser repoints to the
    /// winner through POST /v1/module-pages/merge; the loser
    /// entity itself is kept as the merged variant.
    MergePages { winner_id: String, loser_id: String },
    AddLanguage {
        version_id: String,
        language: String,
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
    /// Page references selected for the clipboard / delete
    /// gestures (line W), in click order (spec §7.1).
    /// Selection is by reference ID, never by row index
    /// (§2.4), and belongs to one page group:
    /// `selection_group` names it, and the draw voids the
    /// selection when the shown group differs.
    pub selected_refs: Vec<String>,
    pub selection_group: String,
    pub new_page_title: String,
    pub ref_page_id: String,
    pub new_language: String,
    pub edit_title: String,
    pub edit_desc: String,
    pub edit_notes: String,
    /// Byte size of the edited page's canonical content, as
    /// read through the content route when the editor opened
    /// (None until that read lands).
    pub edit_content_size: Option<usize>,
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
            selected_refs: Vec::new(),
            selection_group: String::new(),
            new_page_title: String::new(),
            ref_page_id: String::new(),
            new_language: String::new(),
            edit_title: String::new(),
            edit_desc: String::new(),
            edit_notes: String::new(),
            edit_content_size: None,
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
            Some(CanonicalDialog::Formalize { version_id })
            | Some(CanonicalDialog::Move { version_id, .. }) => {
                let keep = self.versions.iter().any(|v| &v.id == version_id);
                if keep {
                    match &old.dialog {
                        Some(CanonicalDialog::Formalize { version_id }) => {
                            Some(CanonicalDialog::Formalize {
                                version_id: version_id.clone(),
                            })
                        }
                        Some(CanonicalDialog::Move {
                            version_id,
                            target_index,
                        }) => Some(CanonicalDialog::Move {
                            version_id: version_id.clone(),
                            target_index: *target_index,
                        }),
                        _ => None,
                    }
                } else {
                    None
                }
            }
            Some(CanonicalDialog::MergePick { consumed_id }) => {
                if self.versions.iter().any(|v| &v.id == consumed_id) {
                    Some(CanonicalDialog::MergePick {
                        consumed_id: consumed_id.clone(),
                    })
                } else {
                    None
                }
            }
            Some(CanonicalDialog::PageMergePick {
                first_id,
                second_id,
            }) => {
                let keep = self.pages.iter().any(|p| &p.id == first_id)
                    && self.pages.iter().any(|p| &p.id == second_id);
                if keep {
                    Some(CanonicalDialog::PageMergePick {
                        first_id: first_id.clone(),
                        second_id: second_id.clone(),
                    })
                } else {
                    None
                }
            }
            Some(CanonicalDialog::EditPage { page_id }) => {
                if self.pages.iter().any(|p| &p.id == page_id) {
                    self.edit_title = old.edit_title.clone();
                    self.edit_desc = old.edit_desc.clone();
                    self.edit_notes = old.edit_notes.clone();
                    self.edit_content_size = old.edit_content_size;
                    Some(CanonicalDialog::EditPage {
                        page_id: page_id.clone(),
                    })
                } else {
                    None
                }
            }
            None => None,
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

    /// Toggle one reference in the click-ordered selection
    /// (§7.1): a re-click removes it; the rest keep order.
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
            selected_refs: Vec::new(),
            selection_group: String::new(),
            new_page_title: String::new(),
            ref_page_id: String::new(),
            new_language: String::new(),
            edit_title: String::new(),
            edit_desc: String::new(),
            edit_notes: String::new(),
            edit_content_size: None,
        };
        if let Some(old) = keep {
            cu.preserve_session_from(old);
        }
        if cu.selected_version.is_none() {
            cu.selected_version = canonical_default_version(&cu.versions);
        }
        self.fill_canonical_pages(&mut cu);
        Ok(cu)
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
        let opens_editor = matches!(act, CanonicalAct::OpenPageEditor { .. });
        let result: Result<Option<String>, String> = (|| {
            match act {
                CanonicalAct::SelectVersion(version_id) => {
                    if let Some(cu) = &mut st.canonical {
                        cu.selected_version = Some(version_id);
                        cu.dialog = None;
                    }
                    Ok(None)
                }
                CanonicalAct::CreateDraft => {
                    self.call_work(
                        "POST",
                        &format!("/v1/modules/{unit_id}/versions"),
                        Some(json!({ "kind": "draft" })),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已新建草稿").to_string()))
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
                } => {
                    self.call_work(
                        "POST",
                        "/v1/module-versions/merge",
                        Some(json!({
                            "subject_version_id": subject_id,
                            "consumed_version_ids": [consumed_id],
                        })),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已合并，被合并版本已消耗").to_string()))
                }
                CanonicalAct::MergePages {
                    winner_id,
                    loser_id,
                } => {
                    self.call_work(
                        "POST",
                        "/v1/module-pages/merge",
                        Some(json!({
                            "winner_id": winner_id,
                            "loser_id": loser_id,
                        })),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已合并页面：被合并页面的引用已全部改指保留页").to_string()))
                }
                CanonicalAct::CopyVersion { source_id } => {
                    self.call_work(
                        "POST",
                        &format!("/v1/modules/{unit_id}/versions/copy"),
                        Some(json!({ "source_version_id": source_id })),
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(Some(tr("已复制为新草稿").to_string()))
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
                        }
                    }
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

    /// Undo/redo against the app-level page-reference history
    /// (§9): the replay runs on the local store directly,
    /// through the history layer's mechanical primitives —
    /// never through the old session undo stack. Returns the
    /// recorded summary of what was reverted / re-applied.
    pub(crate) fn page_ref_history_apply(
        &mut self,
        undo: bool,
    ) -> Result<Option<String>, String> {
        let Some(local) = self.local.clone() else {
            return Err("本地库未打开".to_string());
        };
        let mut history = PAGE_REF_HISTORY.lock().unwrap();
        let summary = if undo {
            history.peek_undo()
        } else {
            history.peek_redo()
        };
        let mut store = local.store.lock().unwrap();
        let done = if undo {
            history.undo(&mut *store)
        } else {
            history.redo(&mut *store)
        }?;
        Ok(if done { summary } else { None })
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
    }

    /// Whether the face in front is a canonical
    /// page-reference face (the key dispatch of line W): the
    /// #31 canonical unit detail, the #30 canonical
    /// module wall, or the #20 canonical index workspace
    /// (line G9 — its entry operations record into the same
    /// history, so the chords belong to the same stack there).
    /// On these faces Ctrl+Z / Ctrl+Y belong to the
    /// app-level history; everywhere else the old
    /// session stacks keep the chords — the two systems
    /// never mix on one face (§9.5).
    pub(crate) fn page_ref_face_active(&self) -> bool {
        if self.page == Page::Index {
            return true;
        }
        match self.content.stack.top() {
            ContentFrame::Unit(st) => {
                st.canonical.as_ref().is_some_and(|cu| cu.found)
            }
            ContentFrame::Wall(_) => true,
            _ => false,
        }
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
        let items = cu
            .selected_refs
            .iter()
            .filter_map(|rid| {
                cu.pages.iter().find(|p| &p.reference_id == rid)
            })
            .map(|p| ClipItem {
                reference_id: p.reference_id.clone(),
                page_id: p.id.clone(),
            })
            .collect();
        Some((items, list))
    }

    /// The canonical #31 face's Delete-chord context:
    /// (unit id, shown rows, selected reference ids in click
    /// order), or None when the chord is not this face's.
    pub(crate) fn canonical_delete_ctx(
        &self,
    ) -> Option<(String, Vec<CanonicalPage>, Vec<String>)> {
        let ContentFrame::Unit(st) = self.content.stack.top() else {
            return None;
        };
        let cu = st.canonical.as_ref().filter(|cu| cu.found)?;
        let ids: Vec<String> = cu
            .selected_refs
            .iter()
            .filter(|rid| {
                cu.pages.iter().any(|p| p.reference_id == **rid)
            })
            .cloned()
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
// The canonical body: version wall, recycle bin, and the
// shown version's language groups + page wall. Draw collects
// CanonicalActs; unit_101_body executes them after the draw.
// ----------------------------------------------------------------

/// The #31 face's section title (line UV, alignment to the
/// old #31 face on the pre-merge main): 16px strong — the
/// size the old face's section heads （页面缩略图 / 版本管理）
/// stood at. The site-wide section_title_text tier (15px)
/// is not this face's caliber; the old face is.
fn canonical_section_title(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).size(16.0).strong()
}

/// The old #31 face's in-card button form (its vh_btn,
/// carried here by line UV): 12px strong text on the hover
/// surface, a 1px field border, the 6px card radius, a 24px
/// minimum height — the compact form the old version cards'
/// head-row buttons stood in. The canonical face's
/// version-card and page-brick action rows take it; buttons
/// outside cards keep their standing forms.
fn canonical_card_btn(ui: &mut egui::Ui, label: impl AsRef<str>) -> egui::Response {
    ui.add(
        egui::Button::new(
            egui::RichText::new(label.as_ref())
                .size(12.0)
                .strong()
                .color(palette_color(TEXT_MAIN)),
        )
        .fill(palette_color(HOVER_BG))
        .stroke(egui::Stroke::new(1.0, palette_color(FIELD_BORDER)))
        .corner_radius(CARD_RADIUS)
        .min_size(egui::vec2(0.0, 24.0)),
    )
}

impl App {
    pub(crate) fn unit_canonical_body(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut UnitState,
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

        // Esc cancels the pending clipboard (spec SS4.2/
        // SS4.5) — including a version cut registered on this
        // very wall. Overlays own Esc while any is open.
        if self.overlays.is_empty()
            && !self.page_ref.clipboard.is_empty()
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.page_ref.clipboard.escape();
            self.say("已取消剪贴板中的待粘贴内容");
        }

        let mut dialog_set: Option<CanonicalDialog> = None;
        let mut dialog_clear = false;

        // ---- version wall ----
        ui.horizontal(|ui| {
            ui.label(canonical_section_title(tr("版本")));
            if ui.button(tr("新建草稿")).clicked() {
                acts.push(CanonicalAct::CreateDraft);
            }
            // Clipboard registration for the SS4.5 unit
            // (module, version): mark versions on their rows,
            // then copy/cut the marked set in mark order.
            let marked = cu.clip_version_selection.len();
            if ui
                .add_enabled(marked > 0, egui::Button::new(tr("复制版本")))
                .clicked()
            {
                acts.push(CanonicalAct::ClipCopyVersions {
                    version_ids: cu.clip_version_selection.clone(),
                });
            }
            if ui
                .add_enabled(marked > 0, egui::Button::new(tr("剪切版本")))
                .clicked()
            {
                acts.push(CanonicalAct::ClipCutVersions {
                    version_ids: cu.clip_version_selection.clone(),
                });
            }
            if marked > 0 {
                ui.label(format!("{} {marked}", tr("已标记")));
            }
        });
        ui.add_space(10.0);
        let order: Vec<String> = cu.versions.iter().map(|v| v.id.clone()).collect();
        let selected_id = cu.selected_version.clone().unwrap_or_default();
        // The module's in-use version, for the card mark
        // (line UD): the same derivation the face's default
        // selection uses — the greatest active formal
        // number, else the first version in wall order.
        let in_use_id = canonical_default_version(&cu.versions);
        // Version cards (line UD): the wall's versions as
        // cards again — the number, the language-group
        // overview with page counts, the review chip and
        // the in-use mark ride the head; clicking the head
        // selects the version (the row's label button, in
        // card form). Every management action keeps the
        // seat order and the act it always had, in the row
        // under the facts. Presentation only: no act, no
        // runner, no route changes here.
        let (_, version_cell_w) = showroom_columns(ui, 280.0);
        let version_card_w = (version_cell_w - 22.0).max(180.0);
        let prev_spacing = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing = egui::vec2(CARD_GRID_GAP, CARD_GRID_GAP);
        ui.horizontal_wrapped(|ui| {
            for (idx, v) in cu.versions.iter().enumerate() {
                let vid = v.id.clone();
                let is_selected = vid == selected_id;
                let is_in_use = in_use_id.as_deref() == Some(vid.as_str());
                let version_card_resp = egui::Frame::NONE
                    .fill(palette_color(PANEL_BG))
                    .stroke(egui::Stroke::new(
                        CARD_STROKE_W,
                        if !v.is_formal() {
                            // Drafts wear the old face's
                            // dashed amber border: the frame
                            // stroke stays transparent at the
                            // same width (identical geometry)
                            // and the dashes are painted over
                            // the frame rect below.
                            egui::Color32::TRANSPARENT
                        } else if is_selected {
                            ACCENT
                        } else {
                            palette_color(LINE_34)
                        },
                    ))
                    .corner_radius(CARD_RADIUS)
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(version_card_w);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                // The old face's card-head row
                                // stood at the tag height
                                // (interact floor 20, its
                                // VH_TAG_H): the label and the
                                // chips share that one height.
                                ui.spacing_mut().interact_size.y = 20.0;
                                let label = if is_selected {
                                    egui::RichText::new(v.label()).strong()
                                } else {
                                    egui::RichText::new(v.label())
                                };
                                if ui.selectable_label(is_selected, label).clicked() {
                                    acts.push(CanonicalAct::SelectVersion(
                                        vid.clone(),
                                    ));
                                }
                                if is_in_use {
                                    chip(
                                        ui,
                                        tr("在用"),
                                        egui::Color32::WHITE,
                                        ACCENT,
                                    );
                                }
                                if let Some(source) = &v.review_mark {
                                    Self::paint_review_chip(ui, source);
                                }
                            });
                            // Language-group overview: one
                            // segment per group — the code
                            // and its page count (the code
                            // alone until the count read
                            // lands).
                            let overview = if v.languages.is_empty() {
                                tr("无语言组").to_string()
                            } else {
                                v.languages
                                    .iter()
                                    .map(|l| {
                                        match v
                                            .page_counts
                                            .iter()
                                            .find(|(lang, _)| {
                                                lang == &l.language
                                            })
                                        {
                                            Some((_, count)) => format!(
                                                "{} {count}{}",
                                                l.language,
                                                tr("页")
                                            ),
                                            None => l.language.clone(),
                                        }
                                    })
                                    .collect::<Vec<_>>()
                                    .join(" · ")
                            };
                            ui.label(
                                egui::RichText::new(overview)
                                    .size(11.0)
                                    .color(palette_color(TEXT_FAINT)),
                            );
                            ui.horizontal(|ui| {
                                // Clipboard mark (line L4):
                                // the number is the version's
                                // place in the payload's
                                // selection order (SS7.1) —
                                // what you mark is what
                                // pastes, in this order.
                                let mark_pos = cu
                                    .clip_version_selection
                                    .iter()
                                    .position(|x| x == &vid);
                                let mark_label = match mark_pos {
                                    Some(pos) => format!("✓{}", pos + 1),
                                    None => "▢".to_string(),
                                };
                                if canonical_card_btn(ui, &mark_label).clicked() {
                                    match mark_pos {
                                        Some(pos) => {
                                            cu.clip_version_selection.remove(pos);
                                        }
                                        None => cu.clip_version_selection
                                            .push(vid.clone()),
                                    }
                                }
                                if !v.is_formal() {
                                    if canonical_card_btn(ui, tr("转正…")).clicked() {
                                        dialog_set =
                                            Some(CanonicalDialog::Formalize {
                                                version_id: vid.clone(),
                                            });
                                    }
                                }
                                if canonical_card_btn(ui, "↑").clicked() && idx > 0 {
                                    let mut ids = order.clone();
                                    ids.swap(idx, idx - 1);
                                    if v.is_formal() {
                                        dialog_set = Some(CanonicalDialog::Move {
                                            version_id: vid.clone(),
                                            target_index: idx - 1,
                                        });
                                    } else {
                                        acts.push(CanonicalAct::MoveVersion {
                                            version_id: vid.clone(),
                                            ordered_ids: ids,
                                            increment: None,
                                        });
                                    }
                                }
                                if canonical_card_btn(ui, "↓").clicked() && idx + 1 < order.len() {
                                    let mut ids = order.clone();
                                    ids.swap(idx, idx + 1);
                                    if v.is_formal() {
                                        dialog_set = Some(CanonicalDialog::Move {
                                            version_id: vid.clone(),
                                            target_index: idx + 1,
                                        });
                                    } else {
                                        acts.push(CanonicalAct::MoveVersion {
                                            version_id: vid.clone(),
                                            ordered_ids: ids,
                                            increment: None,
                                        });
                                    }
                                }
                                if canonical_card_btn(ui, tr("合并到…")).clicked() {
                                    dialog_set = Some(CanonicalDialog::MergePick {
                                        consumed_id: vid.clone(),
                                    });
                                }
                                if canonical_card_btn(ui, tr("复制")).clicked() {
                                    acts.push(CanonicalAct::CopyVersion {
                                        source_id: vid.clone(),
                                    });
                                }
                                if canonical_card_btn(ui, tr("删除")).clicked() {
                                    acts.push(CanonicalAct::TrashVersion(
                                        vid.clone(),
                                    ));
                                }
                            });
                        });
                    });
                if !v.is_formal() {
                    dashed_card_border(
                        ui.painter(),
                        version_card_resp.response.rect,
                        CARD_RADIUS as f32,
                        if is_selected {
                            ACCENT
                        } else {
                            palette_color(CHIP_ORANGE_FG)
                        },
                        CARD_STROKE_W,
                    );
                }
            }
        });
        ui.spacing_mut().item_spacing = prev_spacing;
        if cu.versions.is_empty() {
            ui.label(
                egui::RichText::new(tr("这个模块还没有版本。"))
                    .color(palette_color(TEXT_WEAK)),
            );
        }

        // ---- dialogs (inline panels) ----
        match &cu.dialog {
            Some(CanonicalDialog::Formalize { version_id }) => {
                let vid = version_id.clone();
                ui.add_space(6.0);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.label(panel_title_text(tr("草稿转正：选择版本增量")));
                    ui.horizontal(|ui| {
                        for (label, inc) in [
                            (tr("小修改"), "patch"),
                            (tr("大修改"), "minor"),
                            (tr("新版本"), "major"),
                        ] {
                            if ui.button(label).clicked() {
                                acts.push(CanonicalAct::Formalize {
                                    version_id: vid.clone(),
                                    increment: inc,
                                });
                            }
                        }
                        if ui.button(tr("取消")).clicked() {
                            dialog_clear = true;
                        }
                    });
                });
            }
            Some(CanonicalDialog::Move {
                version_id,
                target_index,
            }) => {
                let (vid, target) = (version_id.clone(), *target_index);
                ui.add_space(6.0);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.label(panel_title_text(tr(
                        "移动正式版本：改号保 ID（移动≠合并）",
                    )));
                    ui.horizontal(|ui| {
                        for (label, inc) in [
                            (tr("小修改"), "patch"),
                            (tr("大修改"), "minor"),
                            (tr("新版本"), "major"),
                        ] {
                            if ui.button(label).clicked() {
                                let mut ids = order.clone();
                                if let Some(pos) =
                                    ids.iter().position(|x| x == &vid)
                                {
                                    ids.remove(pos);
                                    let seat = target.min(ids.len());
                                    ids.insert(seat, vid.clone());
                                    acts.push(CanonicalAct::MoveVersion {
                                        version_id: vid.clone(),
                                        ordered_ids: ids,
                                        increment: Some(inc),
                                    });
                                }
                            }
                        }
                        if ui.button(tr("取消")).clicked() {
                            dialog_clear = true;
                        }
                    });
                });
            }
            Some(CanonicalDialog::MergePick { consumed_id }) => {
                let consumed = consumed_id.clone();
                ui.add_space(6.0);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.label(panel_title_text(tr("合并到（主体保留，被合并版本消耗，不询问增量）")));
                    ui.horizontal(|ui| {
                        for v in cu.versions.iter() {
                            if v.id == consumed {
                                continue;
                            }
                            if ui.button(v.label()).clicked() {
                                acts.push(CanonicalAct::Merge {
                                    subject_id: v.id.clone(),
                                    consumed_id: consumed.clone(),
                                });
                            }
                        }
                        if ui.button(tr("取消")).clicked() {
                            dialog_clear = true;
                        }
                    });
                });
            }
            Some(CanonicalDialog::PageMergePick {
                first_id,
                second_id,
            }) => {
                let (first, second) = (first_id.clone(), second_id.clone());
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
                ui.add_space(6.0);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.label(panel_title_text(tr(
                        "合并页面：选择保留的页面（另一页在各处的引用全部改指到它，另一页实体保留）",
                    )));
                    ui.horizontal(|ui| {
                        if ui
                            .button(format!("{} {}", tr("保留"), title_of(&first)))
                            .clicked()
                        {
                            acts.push(CanonicalAct::MergePages {
                                winner_id: first.clone(),
                                loser_id: second.clone(),
                            });
                        }
                        if ui
                            .button(format!("{} {}", tr("保留"), title_of(&second)))
                            .clicked()
                        {
                            acts.push(CanonicalAct::MergePages {
                                winner_id: second.clone(),
                                loser_id: first.clone(),
                            });
                        }
                        if ui.button(tr("取消")).clicked() {
                            dialog_clear = true;
                        }
                    });
                });
            }
            _ => {}
        }

        // ---- recycle bin ----
        if !cu.trashed.is_empty() {
            ui.add_space(20.0);
            ui.label(canonical_section_title(tr("回收站")));
            for v in cu.trashed.iter() {
                let vid = v.id.clone();
                ui.horizontal(|ui| {
                    ui.label(v.label());
                    if ui.button(tr("恢复")).clicked() {
                        acts.push(CanonicalAct::RestoreVersion(vid.clone()));
                    }
                    let armed = cu.purge_armed.as_deref() == Some(vid.as_str());
                    if ui
                        .button(if armed {
                            tr("确认彻底删除")
                        } else {
                            tr("彻底删除")
                        })
                        .clicked()
                    {
                        if armed {
                            acts.push(CanonicalAct::PurgeVersion(vid.clone()));
                        } else {
                            cu.purge_armed = Some(vid.clone());
                        }
                    }
                });
            }
        }

        // ---- shown version: language groups + pages ----
        let Some(version) = cu.selected().cloned() else {
            if dialog_clear {
                cu.dialog = None;
            } else if let Some(d) = dialog_set {
                cu.dialog = Some(d);
            }
            return;
        };
        ui.add_space(20.0);
        ui.horizontal(|ui| {
            ui.label(canonical_section_title(format!(
                "{} · {}",
                tr("页面"),
                version.label()
            )));
            for (lang, count) in cu.page_counts.clone() {
                let text = format!("{lang} ({count})");
                let rich = if lang == cu.pages_language {
                    egui::RichText::new(text).strong()
                } else {
                    egui::RichText::new(text)
                };
                // Orientation only (line L2): the shown group
                // is the global preference's resolution for this
                // version — switched from the toolbar,
                // never per module instance.
                ui.label(rich);
            }
        });
        if cu.pages_fallback {
            ui.label(
                egui::RichText::new(format!(
                    "{} {}",
                    tr("该版本没有所请求语言，已按基准语言回退显示："),
                    cu.pages_language
                ))
                .size(11.0)
                .color(palette_color(TEXT_FAINT)),
            );
        }
        // View entries for the shown group (line UD, gap
        // G-U7): the views over this version's shown
        // language group, fed by the face's own page rows.
        // Thumbnails and the normal view ride the unified
        // opener's Pages door — the page sequence is the
        // (version id, group slot) shape those doors eat,
        // the tiles resolve through the UA channel and the
        // normal view's stage through the canonical stage
        // leg (local_stage_image); its notes ride read-only
        // there, the Pages door's standing posture. The
        // notes view builds from the same rows with their
        // canonical save bases, so its edits land through
        // PUT /v1/module-pages/{id}. Play / presenter
        // assemble the version's deck through the standing
        // canonical material export and open on bytes (the
        // Pages door's own show legs are legacy-only). The
        // full-screen editor and the #105 light stay
        // unconnected: both eat legacy version payloads
        // (rendition / fragment / edit-lock) with no
        // canonical equivalent — line UD's report carries
        // the per-view verdicts.
        {
            let view_title = format!(
                "{} · {}",
                s(&cu.module, "name"),
                version.label()
            );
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
            let has_pages = !view_pages.is_empty();
            let mut show_mode: Option<DcMode> = None;
            ui.horizontal(|ui| {
                ui.label(tr("视图"));
                let target = BarViewTarget::Pages {
                    title: view_title.clone(),
                    pages: view_pages.clone(),
                };
                if ui
                    .add_enabled(has_pages, egui::Button::new(tr("缩略")))
                    .clicked()
                {
                    self.open_view(ui, ViewKind::Thumbnails, &target);
                }
                if ui
                    .add_enabled(has_pages, egui::Button::new(tr("普通")))
                    .clicked()
                {
                    self.open_view(ui, ViewKind::Normal, &target);
                }
                if ui
                    .add_enabled(has_pages, egui::Button::new(tr("备注")))
                    .clicked()
                {
                    let titles: Vec<String> =
                        cu.pages.iter().map(|p| p.title.clone()).collect();
                    let mut canon_notes: HashMap<
                        (String, usize),
                        CanonNoteRef,
                    > = HashMap::new();
                    for (slot, p) in cu.pages.iter().enumerate() {
                        canon_notes.insert(
                            (version.id.clone(), slot),
                            CanonNoteRef {
                                page_id: p.id.clone(),
                                content_hash: p.content_hash.clone(),
                                title: p.title.clone(),
                                description: p.description.clone(),
                            },
                        );
                    }
                    let st = self.build_canonical_pages_notes(
                        &view_title,
                        &view_pages,
                        titles,
                        canon_notes,
                    );
                    self.install_notes_slot(st);
                }
                if ui
                    .add_enabled(has_pages, egui::Button::new(tr("播放")))
                    .clicked()
                {
                    show_mode = Some(DcMode::Play);
                }
                if ui
                    .add_enabled(has_pages, egui::Button::new(tr("演示者")))
                    .clicked()
                {
                    show_mode = Some(DcMode::Presenter);
                }
            });
            if let Some(mode) = show_mode {
                match self.local.as_ref().and_then(|l| {
                    l.assemble_product_material_deck(
                        "module_version",
                        &version.id,
                    )
                }) {
                    Some(Ok((bytes, count))) => {
                        self.open_deck_views(&view_title, &bytes, count, mode, 0);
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
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut cu.new_language)
                    .desired_width(90.0)
                    .hint_text(tr("语言代码")),
            );
            if ui.button(tr("添加语言组")).clicked() {
                let lang = cu.new_language.trim().to_string();
                if !lang.is_empty() {
                    acts.push(CanonicalAct::AddLanguage {
                        version_id: version.id.clone(),
                        language: lang,
                    });
                    cu.new_language.clear();
                }
            }
            if !cu.pages_language.is_empty() {
                if ui.button(tr("删除当前语言组")).clicked() {
                    acts.push(CanonicalAct::RemoveLanguage {
                        version_id: version.id.clone(),
                        language: cu.pages_language.clone(),
                    });
                }
            }
        });
        if version.languages.is_empty() {
            ui.label(tr("这个版本还没有语言页面组。"));
        } else {
            // Add / reference pages into the shown group.
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut cu.new_page_title)
                        .desired_width(180.0)
                        .hint_text(tr("新页面标题")),
                );
                if ui.button(tr("新建页面")).clicked() {
                    acts.push(CanonicalAct::AddPage {
                        version_id: version.id.clone(),
                        language: cu.pages_language.clone(),
                        title: cu.new_page_title.trim().to_string(),
                    });
                    cu.new_page_title.clear();
                }
                ui.add(
                    egui::TextEdit::singleline(&mut cu.ref_page_id)
                        .desired_width(180.0)
                        .hint_text(tr("已有页面 ID")),
                );
                if ui.button(tr("引用已有页面")).clicked() {
                    let pid = cu.ref_page_id.trim().to_string();
                    if !pid.is_empty() {
                        acts.push(CanonicalAct::ReferencePage {
                            version_id: version.id.clone(),
                            language: cu.pages_language.clone(),
                            page_id: pid,
                        });
                        cu.ref_page_id.clear();
                    }
                }
            });
            // Page-reference wiring toolbar (line W, spec
            // §8.3): selection in click order, the clipboard
            // on the App, the history global. The selection
            // reconciles against the shown group first — a
            // group switch or a vanished row voids the stale
            // half (§2.4: selection never outlives its list).
            {
                let group_id = cu.current_group_id().unwrap_or_default();
                if cu.selection_group != group_id {
                    cu.selected_refs.clear();
                    cu.selection_group = group_id;
                }
                cu.selected_refs.retain(|rid| {
                    cu.pages.iter().any(|p| &p.reference_id == rid)
                });
                let sel_items: Vec<ClipItem> = cu
                    .selected_refs
                    .iter()
                    .filter_map(|rid| {
                        cu.pages.iter().find(|p| &p.reference_id == rid)
                    })
                    .map(|p| ClipItem {
                        reference_id: p.reference_id.clone(),
                        page_id: p.id.clone(),
                    })
                    .collect();
                let list_id = cu.page_list_id();
                let selected = sel_items.len();
                let clip = self.page_ref.clipboard.current().cloned();
                let clip_pages = clip
                    .as_ref()
                    .map(|c| c.page_items().len())
                    .unwrap_or(0);
                let (can_undo, can_redo, undo_tip, redo_tip) = {
                    let h = PAGE_REF_HISTORY.lock().unwrap();
                    (
                        h.can_undo(),
                        h.can_redo(),
                        h.peek_undo(),
                        h.peek_redo(),
                    )
                };
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(selected > 0, egui::Button::new(tr("复制所选")))
                        .clicked()
                    {
                        if let Some(source) = &list_id {
                            ref_acts.push(CanonicalRefAct::CopySelection {
                                items: sel_items.clone(),
                                source: source.clone(),
                            });
                        }
                    }
                    if ui
                        .add_enabled(selected > 0, egui::Button::new(tr("剪切所选")))
                        .clicked()
                    {
                        if let Some(source) = &list_id {
                            ref_acts.push(CanonicalRefAct::CutSelection {
                                items: sel_items.clone(),
                                source: source.clone(),
                            });
                        }
                    }
                    if ui
                        .add_enabled(clip_pages > 0, egui::Button::new(tr("粘贴")))
                        .clicked()
                    {
                        ref_acts.push(CanonicalRefAct::PasteRefs);
                    }
                    if ui
                        .add_enabled(selected > 0, egui::Button::new(tr("删除所选")))
                        .clicked()
                    {
                        ref_acts.push(CanonicalRefAct::DeleteSelection {
                            reference_ids: cu.selected_refs.clone(),
                        });
                    }
                    // Manual page merge (line P5-7, design V2
                    // §2): the gesture arms only when the
                    // selection names exactly two DISTINCT
                    // entities -- the same entity referenced
                    // twice is one page, not a merge pair.
                    let distinct_sel: Vec<String> = {
                        let mut ids: Vec<String> = Vec::new();
                        for item in &sel_items {
                            if !ids.contains(&item.page_id) {
                                ids.push(item.page_id.clone());
                            }
                        }
                        ids
                    };
                    if ui
                        .add_enabled(
                            distinct_sel.len() == 2,
                            egui::Button::new(tr("合并所选两页")),
                        )
                        .clicked()
                    {
                        dialog_set = Some(CanonicalDialog::PageMergePick {
                            first_id: distinct_sel[0].clone(),
                            second_id: distinct_sel[1].clone(),
                        });
                    }
                    if ui
                        .add_enabled(can_undo, egui::Button::new(tr("撤销")))
                        .on_hover_text(undo_tip.clone().unwrap_or_default())
                        .clicked()
                    {
                        ref_acts.push(CanonicalRefAct::UndoHistory);
                    }
                    if ui
                        .add_enabled(can_redo, egui::Button::new(tr("重做")))
                        .on_hover_text(redo_tip.clone().unwrap_or_default())
                        .clicked()
                    {
                        ref_acts.push(CanonicalRefAct::RedoHistory);
                    }
                    if selected > 0 {
                        ui.label(format!("{} {selected}", tr("已选")));
                    }
                    if let Some(clip) = &clip {
                        if clip_pages > 0 {
                            let op = match clip.op {
                                ClipOp::Copy => tr("复制"),
                                ClipOp::Cut => tr("剪切"),
                            };
                            ui.label(format!(
                                "{}：{} {clip_pages}",
                                tr("剪贴板"),
                                op
                            ));
                        }
                    }
                });
            }
            let refs: Vec<String> =
                cu.pages.iter().map(|p| p.reference_id.clone()).collect();
            // Toggle requests from the brick closures land
            // after the loop (the loop borrows the rows, so
            // the selection cannot mutate inside it).
            let mut ref_toggles: Vec<String> = Vec::new();
            // Page bricks (line UD): the shown group's pages
            // as a brick wall again, in the old #31 wall's
            // own caliber — the shared showroom_columns rule
            // at the 280 minimum, the flush-top framed thumb
            // (its image resolves through the UA channel by
            // group order: version id + slot), the frame
            // stroke the only border (accent while the
            // reference stands in the selection). Identity
            // stays the reference's (§2.2/§2.3): the same
            // entity twice in the group is two bricks, each
            // with its own selection place and its own
            // reorder / remove seats — the brick is a skin
            // over the standing gestures, never a second
            // semantics.
            let page_total = cu.pages.len();
            let version_id = version.id.clone();
            let (cols, cell_w) = showroom_columns(ui, 280.0);
            let inner_w = (cell_w - 4.0).max(120.0);
            let prev_spacing = ui.spacing().item_spacing;
            ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
            for row_start in (0..page_total).step_by(cols) {
                let row_end = (row_start + cols).min(page_total);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for slot in row_start..row_end {
                        let page = cu.pages[slot].clone();
                        // Selection toggle (line W): the
                        // number is the reference's place in
                        // the click-ordered selection
                        // (§7.1); the click also activates
                        // the brick as the paste target's
                        // card (§3.2).
                        let sel_pos = cu
                            .selected_refs
                            .iter()
                            .position(|r| r == &page.reference_id);
                        egui::Frame::NONE
                            .fill(palette_color(PANEL_BG))
                            .stroke(egui::Stroke::new(
                                CARD_STROKE_W,
                                if sel_pos.is_some() {
                                    ACCENT
                                } else {
                                    palette_color(LINE_34)
                                },
                            ))
                            .corner_radius(CARD_RADIUS)
                            .inner_margin(egui::Margin::same(0))
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(inner_w);
                                    let title = if page.title.is_empty() {
                                        tr("（无标题）").to_string()
                                    } else {
                                        page.title.clone()
                                    };
                                    let resp = self.thumb_response_art_framed(
                                        ui,
                                        &version_id,
                                        slot,
                                        inner_w,
                                        &format!(
                                            "{} / {}",
                                            slot + 1,
                                            page_total
                                        ),
                                        &title,
                                    );
                                    if resp.clicked() {
                                        ref_toggles
                                            .push(page.reference_id.clone());
                                    }
                                    egui::Frame::NONE
                                        .inner_margin(egui::Margin {
                                            left: 10,
                                            right: 10,
                                            top: 8,
                                            bottom: 10,
                                        })
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                let toggle_label = match sel_pos {
                                                    Some(pos) => {
                                                        format!("✓{}", pos + 1)
                                                    }
                                                    None => "▢".to_string(),
                                                };
                                                if canonical_card_btn(ui, &toggle_label)
                                                    .clicked()
                                                {
                                                    ref_toggles.push(
                                                        page.reference_id.clone(),
                                                    );
                                                }
                                                ui.label(format!("{}.", slot + 1));
                                                ui.add(
                                                    egui::Label::new(title)
                                                        .truncate(),
                                                );
                                            });
                                            if page.reference_count > 1 {
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "{} {} {}",
                                                        tr("共享 · 被引用"),
                                                        page.reference_count,
                                                        tr("处")
                                                    ))
                                                    .size(11.0)
                                                    .color(palette_color(TEXT_FAINT)),
                                                );
                                            }
                                            ui.horizontal(|ui| {
                                                if canonical_card_btn(ui, "↑").clicked()
                                                    && slot > 0
                                                {
                                                    let mut ids = refs.clone();
                                                    ids.swap(slot, slot - 1);
                                                    acts.push(
                                                        CanonicalAct::ReorderPages {
                                                            version_id: version
                                                                .id
                                                                .clone(),
                                                            language: cu
                                                                .pages_language
                                                                .clone(),
                                                            ordered_reference_ids: ids,
                                                        },
                                                    );
                                                }
                                                if canonical_card_btn(ui, "↓").clicked()
                                                    && slot + 1 < refs.len()
                                                {
                                                    let mut ids = refs.clone();
                                                    ids.swap(slot, slot + 1);
                                                    acts.push(
                                                        CanonicalAct::ReorderPages {
                                                            version_id: version
                                                                .id
                                                                .clone(),
                                                            language: cu
                                                                .pages_language
                                                                .clone(),
                                                            ordered_reference_ids: ids,
                                                        },
                                                    );
                                                }
                                                if canonical_card_btn(ui, tr("编辑…")).clicked() {
                                                    acts.push(
                                                        CanonicalAct::OpenPageEditor {
                                                            page_id: page
                                                                .id
                                                                .clone(),
                                                        },
                                                    );
                                                }
                                                if canonical_card_btn(ui, tr("移除引用"))
                                                    .clicked()
                                                {
                                                    acts.push(
                                                        CanonicalAct::RemoveReference(
                                                            page.reference_id
                                                                .clone(),
                                                        ),
                                                    );
                                                }
                                            });
                                        });
                                });
                            });
                    }
                });
            }
            ui.spacing_mut().item_spacing = prev_spacing;
            // Apply the brick toggles (§7.1 order) and the
            // target activation that rides each click (§3.2).
            for rid in ref_toggles {
                cu.toggle_ref_selection(&rid);
                if let Some(list) = cu.page_list_id() {
                    self.page_ref.target.activate_card(list, rid);
                }
            }
            if cu.pages.is_empty() {
                ui.label(
                    egui::RichText::new(tr("这个语言页面组还没有页面。"))
                        .color(palette_color(TEXT_WEAK)),
                );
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
            egui::Frame::group(ui.style()).show(ui, |ui| {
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
        }

        if dialog_clear {
            cu.dialog = None;
        } else if let Some(d) = dialog_set {
            cu.dialog = Some(d);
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
        old.dialog = Some(CanonicalDialog::Formalize {
            version_id: "gone".to_string(),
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
        assert!(rendition_rows(&payload).is_empty());
    }

    // ---- Line W: page-reference wiring -------------------

    #[test]
    fn selection_toggles_keep_click_order() {
        // §7.1: the selection is the payload's order — a
        // re-click removes, the rest never reshuffle.
        let mut cu = CanonicalUnit::not_found(String::new());
        cu.toggle_ref_selection("r2");
        cu.toggle_ref_selection("r1");
        cu.toggle_ref_selection("r3");
        assert_eq!(cu.selected_refs, ["r2", "r1", "r3"]);
        cu.toggle_ref_selection("r1");
        assert_eq!(cu.selected_refs, ["r2", "r3"]);
        cu.toggle_ref_selection("r1");
        assert_eq!(cu.selected_refs, ["r2", "r3", "r1"]);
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
