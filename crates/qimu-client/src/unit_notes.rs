//! 逐页讲稿与「我的备注」（中性安家，六阶段 R0）：原住
//! content_detail/notes.rs，被 content_light、present、showroom
//! 等多面借用，现整文件迁此；本体逐字不变（find_version /
//! formalize_bump 的可见性由 pub(super) 放宽为 pub(crate)，
//! 与本文件其余条目一致）。

use super::*;

// 逐页讲稿（notes/scripts）与「我的备注」本地存储。

/// Seed the notes view's buffers from the bar version's
/// full scripts array (page_note per slot). Buffers already
/// seeded for this version at this page count are kept: a
/// failed commit leaves them in place, and re-entering the
/// view must show the unsaved text, not the stale array.
pub(crate) fn seed_unit_notes(st: &mut UnitState, order_codes: &[String]) {
    let Some((uv, _)) = resolve_unit_bar_version(st, order_codes) else {
        return;
    };
    let vid = s(&uv.version, "id");
    let page_count = i(&uv.version, "page_count").max(0) as usize;
    if st.scripts_for.as_deref() == Some(vid.as_str()) && st.scripts_edit.len() == page_count {
        return;
    }
    st.scripts_edit = (0..page_count)
        .map(|slot| page_note(&uv.version, slot))
        .collect();
    st.scripts_for = Some(vid);
}

/// The notes view's commit payload: the version's FULL
/// scripts array with the edited slots folded in (the
/// standing in-place save shape — a partial array would
/// blank scripts this view never loaded). None when the
/// buffers match the stored array (nothing to save) or the
/// view is not seeded. The middle element is the unfolded
/// base (the detail's stored array, page-count padded):
/// the phase-2 merged save (content_light's
/// put_scripts_merged) diffs folded-vs-base to learn which
/// slots this view actually edited, so it can lay only
/// those over the library's live array.
pub(crate) fn unit_notes_payload(
    st: &UnitState,
) -> Option<(String, Vec<Value>, Vec<Value>)> {
    let vid = st.scripts_for.clone()?;
    let version = find_version(&st.detail, &vid)?;
    let mut scripts: Vec<Value> = version
        .get("scripts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let page_count = i(version, "page_count").max(0) as usize;
    if scripts.len() < page_count {
        scripts.resize(page_count, Value::String(String::new()));
    }
    let base = scripts.clone();
    let mut changed = false;
    for (slot, text) in st.scripts_edit.iter().enumerate() {
        if slot >= scripts.len() {
            break;
        }
        if scripts[slot].as_str() != Some(text.as_str()) {
            scripts[slot] = Value::String(text.clone());
            changed = true;
        }
    }
    changed.then_some((vid, base, scripts))
}

/// The text one notes-view row's note box displays (the
/// #212 present_row_shown derivation, converged here by
/// the all-notes ruling, user 2026-12-01): in org mode on
/// the mine track, the personal note — the live mine
/// buffer while one exists, else the stored personal
/// note, else the official buffer as its not-yet-saved
/// base; everywhere else the official buffer itself (the
/// buffers are this view's working state; the stored
/// array they fold into lives in the detail payload).
pub(crate) fn unit_note_shown(st: &UnitState, slot: usize, org_on: bool) -> String {
    if org_on {
        if let Some(vid) = st.scripts_for.as_deref() {
            if let Some(t) = st.notes_tracks.get(&(vid.to_string(), slot)) {
                if t.mine {
                    return st
                        .notes_mine_edit
                        .get(&slot)
                        .cloned()
                        .or_else(|| t.my_note.clone())
                        .unwrap_or_else(|| {
                            st.scripts_edit
                                .get(slot)
                                .cloned()
                                .unwrap_or_default()
                        });
                }
            }
        }
    }
    st.scripts_edit.get(slot).cloned().unwrap_or_default()
}

/// Settle one row's personal-track buffer (org dual-track):
/// it files to the local client-settings KV and the row's
/// track state follows. A personal note never rides the
/// official fold (unit_notes_payload folds scripts_edit
/// wholesale), so every commit path settles the mine
/// buffer through here first.
pub(crate) fn settle_unit_mine_edit(st: &mut UnitState, slot: usize) {
    let Some(vid) = st.scripts_for.clone() else {
        return;
    };
    if !st
        .notes_tracks
        .get(&(vid.clone(), slot))
        .is_some_and(|t| t.mine)
    {
        return;
    }
    let text = st
        .notes_mine_edit
        .get(&slot)
        .cloned()
        .unwrap_or_default();
    store_my_note(&vid, slot, &text);
    if let Some(t) = st.notes_tracks.get_mut(&(vid, slot)) {
        t.my_note = if text.is_empty() { None } else { Some(text) };
    }
}

/// The formalize bump for a draft of the detail's unit,
/// shared by both draft forms' formalize paths (drafts
/// are unnumbered since 2026-12-03, so one rule serves
/// both): "major" when the rendition line holding the
/// version carries no numbered (published) version yet —
/// the publish then bases on 0.0.0 and lands at 1.0.0,
/// the receiving-birth precedent — else "minor", the
/// publish dialog's default. (The working form's finder
/// used to read the row's version list for emptiness;
/// with drafts unnumbered, "no published row on the
/// line" is the same statement in the new model.)
pub(crate) fn formalize_bump(detail: &Value, version_id: &str) -> &'static str {
    rendition_rows(detail)
        .iter()
        .find(|r| {
            r.working
                .as_ref()
                .is_some_and(|w| s(w, "id") == version_id)
                || r.versions.iter().any(|v| s(v, "id") == version_id)
        })
        .map(|r| {
            if r.versions.iter().any(|v| s(v, "status") == "normal") {
                "minor"
            } else {
                "major"
            }
        })
        .unwrap_or("minor")
}

/// One version object inside a detail payload, wherever it
/// rides: a rendition's numbered versions, its working
/// draft, or its latest pointer (the same version can ride
/// several of these at once).
pub(crate) fn find_version<'a>(detail: &'a Value, vid: &str) -> Option<&'a Value> {
    let rows = detail.get("renditions")?.as_array()?;
    for row in rows {
        if let Some(versions) = row.get("versions").and_then(Value::as_array) {
            if let Some(v) = versions.iter().find(|v| s(v, "id") == vid) {
                return Some(v);
            }
        }
        for key in ["working", "latest"] {
            if let Some(v) = row.get(key).filter(|w| w.is_object()) {
                if s(v, "id") == vid {
                    return Some(v);
                }
            }
        }
    }
    None
}

/// Write a saved scripts array back into every occurrence
/// of the version in the detail payload, so the detail the
/// user returns to (and a later notes seeding) reads the
/// saved text without a reload.
pub(crate) fn set_version_scripts(detail: &mut Value, vid: &str, scripts: &[Value]) {
    let Some(rows) = detail.get_mut("renditions").and_then(Value::as_array_mut) else {
        return;
    };
    for row in rows.iter_mut() {
        if let Some(versions) = row.get_mut("versions").and_then(Value::as_array_mut) {
            for v in versions.iter_mut() {
                if s(v, "id") == vid {
                    v["scripts"] = Value::Array(scripts.to_vec());
                }
            }
        }
        for key in ["working", "latest"] {
            let hit = row
                .get(key)
                .is_some_and(|v| v.is_object() && s(v, "id") == vid);
            if hit {
                row[key]["scripts"] = Value::Array(scripts.to_vec());
            }
        }
    }
}

/// The client-settings key of one page's personal note
/// (#406 dual-track, user ruling 2026-11-30): personal
/// notes live ONLY in the local client-settings KV — never
/// on the server — keyed by (version, slot).
pub(crate) fn my_note_key(version_id: &str, slot: usize) -> String {
    format!("my_note:{version_id}:{slot}")
}

pub(crate) fn load_my_note(version_id: &str, slot: usize) -> Option<String> {
    client_settings()
        .get(&my_note_key(version_id, slot))
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// Store a personal note; an empty text removes the key
/// (the save_client_settings patch semantics: null deletes),
/// which is the ruling's "saving empty deletes the note".
pub(crate) fn store_my_note(version_id: &str, slot: usize, text: &str) {
    let mut patch = serde_json::Map::new();
    patch.insert(
        my_note_key(version_id, slot),
        if text.is_empty() {
            Value::Null
        } else {
            Value::String(text.to_string())
        },
    );
    save_client_settings(Value::Object(patch));
}

