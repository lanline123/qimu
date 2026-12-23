//! Entry-local presentation order. Slots address the source language group,
//! so two references to the same page remain independently movable.
use super::*;

/// A slot is only a display cache. Resolve stable identities again at
/// commit and read time, including when a source page has moved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SinglePageRef {
    pub group_id: String,
    pub reference_id: String,
    pub page_id: String,
    #[serde(default)]
    pub slot: usize,
}

impl SinglePageRef {
    pub fn from_page(page: &Page, slot: usize) -> Self {
        Self {
            group_id: page.group_id.clone(),
            reference_id: page.reference_id.clone(),
            page_id: page.id.clone(),
            slot,
        }
    }

    pub fn matches(&self, page: &Page) -> bool {
        self.reference_id == page.reference_id
            && self.group_id == page.group_id
            && self.page_id == page.id
    }

    fn resolve(&mut self, pages: &[Page]) -> rusqlite::Result<()> {
        self.slot = pages
            .iter()
            .position(|page| self.matches(page))
            .ok_or_else(|| {
                rusqlite::Error::InvalidParameterName(
                    "单页引用已失效，请检查来源版本和页面集".into(),
                )
            })?;
        Ok(())
    }
}

pub fn entry_single_page(json: &str) -> Option<SinglePageRef> {
    #[derive(Deserialize)]
    struct Payload {
        single_page: SinglePageRef,
    }
    serde_json::from_str::<Payload>(json)
        .ok()
        .map(|p| p.single_page)
}

pub(super) fn validate_single_page(
    conn: &Connection,
    version: &str,
    language: &str,
    policy: &str,
    object: &mut serde_json::Map<String, serde_json::Value>,
) -> rusqlite::Result<()> {
    let Some(value) = object.get_mut("single_page") else {
        return Ok(());
    };
    let mut selected: SinglePageRef = serde_json::from_value(value.clone())
        .map_err(|_| rusqlite::Error::InvalidParameterName("单页引用格式错误".into()))?;
    if entry_policy_is_latest(policy) || resolve_version_id(conn, version)? != version {
        return Err(rusqlite::Error::InvalidParameterName(
            "单页引用必须固定来源版本".into(),
        ));
    }
    selected.resolve(&list_pages(conn, version, language)?)?;
    *value = serde_json::json!(selected);
    if object
        .get("page_order")
        .is_some_and(|v| v.as_array().is_none_or(|a| !a.is_empty()))
    {
        return Err(rusqlite::Error::InvalidParameterName(
            "单页引用不能设置整组页序".into(),
        ));
    }
    Ok(())
}

pub fn valid_page_order(order: &[usize], count: usize) -> bool {
    if order.len() != count {
        return false;
    }
    let mut seen = vec![false; count];
    for &slot in order {
        if slot >= count || seen[slot] {
            return false;
        }
        seen[slot] = true;
    }
    true
}

/// A different translation or a later revision can have a different
/// length. In that case show all its pages in their native order.
pub fn entry_page_order(json: &str, count: usize) -> Vec<usize> {
    #[derive(Deserialize)]
    struct Payload {
        page_order: Vec<usize>,
    }
    if let Some(selected) = entry_single_page(json) {
        return (selected.slot < count)
            .then_some(selected.slot)
            .into_iter()
            .collect();
    }
    if let Ok(payload) = serde_json::from_str::<Payload>(json) {
        if valid_page_order(&payload.page_order, count) {
            return payload.page_order;
        }
    }
    (0..count).collect()
}

/// The cover slot an entry's page order presents first,
/// validated against the RESOLVED version's page count: an
/// order authored against a longer group (a later revision
/// or another language landed shorter) is not a permutation
/// of `count`, so the cover falls back to slot 0 instead of
/// naming a page the resolved version does not have.
pub fn entry_cover_slot(json: &str, count: usize) -> usize {
    if let Some(selected) = entry_single_page(json) {
        return selected.slot;
    }
    #[derive(Deserialize)]
    struct Payload {
        page_order: Vec<usize>,
    }
    serde_json::from_str::<Payload>(json)
        .ok()
        .filter(|p| valid_page_order(&p.page_order, count))
        .and_then(|p| p.page_order.first().copied())
        .unwrap_or_default()
}

pub fn ordered_entry_pages(
    conn: &Connection,
    entry: &ModuleIndexEntry,
) -> rusqlite::Result<Vec<Page>> {
    // A trashed or purged source never presents, and one
    // broken single-page entry degrades to missing instead
    // of failing the whole face (H2). The resolved reads
    // strip a degraded single_page before this point, so a
    // whole-group landing on the latest formal still shows;
    // a stored entry read directly shows nothing rather
    // than silently expanding one page into the whole group.
    match get_version(conn, &entry.version_id)? {
        Some(version) if version.trashed_ms.is_none() => {}
        _ => return Ok(Vec::new()),
    }
    let pages = list_pages(conn, &entry.version_id, &entry.language)?;
    if let Some(mut selected) = entry_single_page(&entry.entry_json) {
        if selected.resolve(&pages).is_ok() {
            return Ok(vec![pages[selected.slot].clone()]);
        }
        // revise_language renames the only group in place:
        // the identity (group/reference/page) still names
        // the page under its new language (M1).
        for content in list_languages(conn, &entry.version_id)? {
            if content.page_group_id != selected.group_id {
                continue;
            }
            let renamed = list_pages(conn, &entry.version_id, &content.language)?;
            if selected.resolve(&renamed).is_ok() {
                return Ok(vec![renamed[selected.slot].clone()]);
            }
        }
        return Ok(Vec::new());
    }
    let order = entry_page_order(&entry.entry_json, pages.len());
    if order.iter().copied().eq(0..pages.len()) {
        return Ok(pages);
    }
    // Preserve Page.position: it is the source slot for thumbnails and notes.
    let mut slots: Vec<_> = pages.into_iter().map(Some).collect();
    Ok(order
        .into_iter()
        .map(|i| slots[i].take().expect("validated permutation"))
        .collect())
}

pub(super) fn pin_payloads(
    conn: &Connection,
    commit: &str,
) -> rusqlite::Result<Vec<Option<serde_json::Value>>> {
    let mut stmt = conn.prepare(
        "SELECT entry_json FROM module_index_entries WHERE commit_id=?1 ORDER BY position",
    )?;
    let rows = stmt.query_map([commit], |row| {
        let raw: String = row.get(0)?;
        Ok(serde_json::from_str::<serde_json::Value>(&raw)
            .ok()
            .filter(|obj| obj.get("page_order").is_some() || obj.get("single_page").is_some()))
    })?;
    rows.collect()
}

/// Protect the exact source of every commit some live or
/// restorable holder still presents: branch heads (a trashed
/// index restores with its head, so it counts too), published
/// pins, release tags, and showroom canon_commit_id anchors
/// (H1). A purely historical commit with no holder must not
/// permanently prevent deletion.
pub(crate) fn guard_single_page_sources(
    conn: &Connection,
    version: Option<&str>,
    group: Option<&str>,
    references: &[String],
) -> rusqlite::Result<()> {
    // The showroom table belongs to the store layer and may
    // be absent (or predate canon_commit_id) in a bare
    // module-model database; probe before naming it.
    let showroom_anchor: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('showroom')
                       WHERE name='canon_commit_id')",
        [],
        |r| r.get(0),
    )?;
    let anchor = if showroom_anchor {
        " OR EXISTS (SELECT 1 FROM showroom s WHERE s.canon_commit_id=e.commit_id)"
    } else {
        ""
    };
    let sql = format!(
        "SELECT e.entry_json FROM module_index_entries e
         WHERE (?1 IS NULL OR e.version_id=?1)
           AND instr(e.entry_json,'single_page')>0
           AND (EXISTS (SELECT 1 FROM module_index_branches b WHERE b.head_commit_id=e.commit_id)
                OR EXISTS (SELECT 1 FROM module_index_pins p WHERE p.commit_id=e.commit_id AND p.position=e.position)
                OR EXISTS (SELECT 1 FROM module_index_release_tags t WHERE t.commit_id=e.commit_id)
                {anchor})"
    );
    let mut stmt = conn.prepare(&sql)?;
    for row in stmt.query_map([version], |r| r.get::<_, String>(0))? {
        let Some(page) = entry_single_page(&row?) else {
            continue;
        };
        if group.is_none_or(|id| id == page.group_id)
            && (references.is_empty() || references.contains(&page.reference_id))
        {
            return Err(rusqlite::Error::InvalidParameterName(
                "该页面正被索引单独引用，请先移除引用或更新发布版本".into(),
            ));
        }
    }
    Ok(())
}

/// Read-time verdict for one stored entry (H2/H3): a valid
/// single page stands as itself; a degraded one (source
/// trashed/purged/consumed, page identity gone, malformed
/// payload, or a strategy list naming another version)
/// loses only its single_page marker and falls through the
/// caller's whole-group fixed chain — landing on the latest
/// active formal, or standing as missing — instead of
/// erroring the whole face or presenting a trashed source.
pub(super) enum SelectedResolution {
    NotSingle,
    Valid(ModuleIndexEntry),
    /// Payload with single_page stripped, for the normal chain.
    Degraded(String),
}

/// The language the single page actually stands in: the
/// stored language when it still holds the identity, else
/// the group_id's current language (revise_language renames
/// in place, M1). None when the identity is gone.
fn selected_language(
    conn: &Connection,
    version: &str,
    language: &str,
    selected: &SinglePageRef,
) -> rusqlite::Result<Option<String>> {
    let mut probe = selected.clone();
    if probe.resolve(&list_pages(conn, version, language)?).is_ok() {
        return Ok(Some(language.to_string()));
    }
    for content in list_languages(conn, version)? {
        if content.page_group_id != selected.group_id {
            continue;
        }
        if probe
            .resolve(&list_pages(conn, version, &content.language)?)
            .is_ok()
        {
            return Ok(Some(content.language));
        }
    }
    Ok(None)
}

fn selected_stands(
    conn: &Connection,
    version: &str,
    language: &str,
    policy: &str,
    payload: &mut serde_json::Value,
) -> rusqlite::Result<Option<String>> {
    if entry_policy_is_latest(policy) || resolve_version_id(conn, version)? != version {
        return Ok(None);
    }
    match get_version(conn, version)? {
        Some(v) if v.trashed_ms.is_none() => {}
        _ => return Ok(None),
    }
    let Some(object) = payload.as_object_mut() else {
        return Ok(None);
    };
    let Some(selected) = object
        .get("single_page")
        .and_then(|v| serde_json::from_value::<SinglePageRef>(v.clone()).ok())
    else {
        return Ok(None);
    };
    let Some(actual) = selected_language(conn, version, language, &selected)? else {
        return Ok(None);
    };
    // Re-anchor the slot cache on the standing identity.
    let mut anchored = selected;
    anchored.resolve(&list_pages(conn, version, &actual)?)?;
    object.insert("single_page".into(), serde_json::json!(anchored));
    if object.contains_key("language") {
        object.insert("language".into(), serde_json::json!(actual));
    }
    Ok(Some(actual))
}

pub(super) fn resolve_selected_entry(
    conn: &Connection,
    version: &str,
    language: &str,
    policy: &str,
    raw: &str,
) -> rusqlite::Result<SelectedResolution> {
    if !raw.contains("single_page") {
        return Ok(SelectedResolution::NotSingle);
    }
    let Ok(mut payload) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Ok(SelectedResolution::Degraded(raw.to_string()));
    };
    if payload.get("single_page").is_none() {
        return Ok(SelectedResolution::NotSingle);
    }
    match selected_stands(conn, version, language, policy, &mut payload)? {
        Some(actual) => Ok(SelectedResolution::Valid(ModuleIndexEntry {
            version_id: version.into(),
            language: actual,
            policy_json: policy.into(),
            entry_json: payload.to_string(),
        })),
        None => Ok(SelectedResolution::Degraded(strip_single_page(&payload))),
    }
}

/// The payload as a whole-group entry: single_page removed,
/// everything else (entry identity included) untouched.
pub(super) fn strip_single_page(payload: &serde_json::Value) -> String {
    let mut payload = payload.clone();
    if let Some(object) = payload.as_object_mut() {
        object.remove("single_page");
    }
    payload.to_string()
}

pub(super) fn strip_single_page_raw(raw: &str) -> String {
    serde_json::from_str::<serde_json::Value>(raw)
        .map(|payload| strip_single_page(&payload))
        .unwrap_or_else(|_| raw.to_string())
}

pub(crate) fn index_entry_slot_key(policy: &str, version: &str, payload: &str) -> String {
    match entry_single_page(payload) {
        Some(page) => format!("page:{}", page.reference_id),
        None => entry_slot_key(entry_policy_is_latest(policy), version),
    }
}

pub(super) fn resolve_selected_pin(
    conn: &Connection,
    pin: &ModuleIndexPin,
    commit: &str,
    source: Option<&serde_json::Value>,
) -> rusqlite::Result<SelectedResolution> {
    let Some(mut payload) = source.filter(|p| p.get("single_page").is_some()).cloned() else {
        return Ok(SelectedResolution::NotSingle);
    };
    match selected_stands(conn, &pin.version_id, &pin.language, &pin.policy_json, &mut payload)? {
        Some(actual) => {
            payload["pin_commit_id"] = serde_json::json!(commit);
            payload["pinned_version_id"] = serde_json::json!(pin.version_id);
            Ok(SelectedResolution::Valid(ModuleIndexEntry {
                version_id: pin.version_id.clone(),
                language: actual,
                policy_json: pin.policy_json.clone(),
                entry_json: payload.to_string(),
            }))
        }
        None => Ok(SelectedResolution::Degraded(strip_single_page(&payload))),
    }
}
