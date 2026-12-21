//! Split from the parent file (converge batch 5, pure move).

use super::*;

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
pub(super) fn group_of_list(list: &ListId) -> Option<&str> {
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
    /// Move shown references into another language group
    /// of the active version (line VB, user ruling
    /// 2026-12-06 23:08 — the page card's 标记语言 menu).
    /// The runner lands it through the unified service's
    /// standing move route; `create_group` first walks the
    /// standing language-group creation seat when the
    /// active version has no group for the language yet.
    MoveRefToLanguage {
        reference_ids: Vec<String>,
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
        reference_ids: Vec<String>,
        target_version_id: String,
    },
    UndoHistory,
    RedoHistory,
}
