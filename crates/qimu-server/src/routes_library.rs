use super::*;

// Request-struct field discipline for this file (the full
// note lives at the protocol section in main.rs): every
// non-Option field below is an identity, a payload, or a
// closed vocabulary (e.g. DeleteFolderReq.mode) and stays
// required on purpose — a missing one is a malformed
// request and must fail loudly through the protocol
// layer's {error} envelope, never default into a silent
// wrong value. New fields must be Option<_> or carry an
// honest #[serde(default)].

// ---------------- folders ----------------

/// Attach the per-language name map (lang-names line B) to an
/// object payload: when the object carries names in other
/// languages (`Store::object_names_map` non-empty), the map
/// rides as a `names` key inside the object's own JSON object,
/// next to its base name. An empty map adds no key.
pub(crate) fn payload_with_names(store: &Store, kind: &str, id: &str, mut v: Value) -> Value {
    if let Ok(map) = store.object_names_map(kind, id) {
        if !map.is_empty() {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("names".to_string(), Value::Object(map));
            }
        }
    }
    v
}

/// An entry row's `unit_name` in the face's presented
/// language (lang-names line B): the unit's name in `lang`
/// via `Store::object_name`, falling back to the unit's base
/// name when no name exists for that language. `lang = None`
/// lets core fall back to the first-priority language, then
/// the base column.
pub(crate) fn presented_unit_name(
    store: &Store,
    unit: &Option<UnitRec>,
    lang: Option<&str>,
) -> Option<String> {
    unit.as_ref().map(|u| {
        store
            .object_name("unit", &u.id, lang)
            .ok()
            .flatten()
            .unwrap_or_else(|| u.name.clone())
    })
}

/// Org-structure maintenance gate (relay-model convergence,
/// audit gap G3): on the server store, the folder tree and the
/// titles / notes of organization content are the
/// administrator's console surface (PLAN §2/§6 — keeping the
/// org tree is the admin's job; dept heads review their own
/// dept's applications and manage its members, they do not
/// keep the shared tree). These write doors used to answer any
/// signed-in user; they now take a named gate, narrowed to
/// super. The folder-delete doors' extra dept_admin arm is
/// audit gap G2's separate fix and is deliberately not
/// mirrored here.
pub(crate) fn need_org_maintainer(user: &UserRec) -> Result<(), (StatusCode, Json<Value>)> {
    if user.role == "super" {
        Ok(())
    } else {
        Err(forbidden())
    }
}

/// The products scope's write gate for the shared folder
/// doors (left-sidebar convergence, user ruling 2026-12-05):
/// product folders are per-user property inside the shared
/// table, so their doors answer to the product domain's
/// standing rule — the owner maintains their own folders,
/// the admin catalog (origin 'admin') is super's alone, and
/// a folder that is neither is not reachable through these
/// doors at all. Returns Ok(true) when the target IS a
/// products folder and the caller may write it; Ok(false)
/// when the target is not a products folder (the caller's
/// standing gates apply unchanged); Err when it is one and
/// the caller may not.
fn product_folder_gate(
    store: &Store,
    user: &UserRec,
    id: &str,
) -> Result<bool, (StatusCode, Json<Value>)> {
    match store.folder_scope_owner(id).map_err(bad)? {
        Some((scope, owner, origin)) if scope == "products" => {
            if user.role == "super" || (origin != "admin" && owner == user.id) {
                Ok(true)
            } else {
                Err(forbidden())
            }
        }
        _ => Ok(false),
    }
}

pub(crate) async fn folders(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    // ?scope= limits the list to one sidebar tree (sidebar
    // isolation, user ruling 2026-11-24); without it the full
    // list is served and every row carries its scope.
    let list = match q.get("scope") {
        Some(scope) => store.list_folders_in(scope),
        None => store.list_folders(),
    }
    .map_err(bad)?;
    // Products-scope rows never ride this face (left-sidebar
    // convergence, user ruling 2026-12-05): they are per-user
    // property, served by the owner-filtered product face —
    // serving them here would also hand every member's
    // product folder names to the folder-sync dialog, which
    // reads this list whole.
    let list: Vec<_> = list
        .into_iter()
        .filter(|f| f.scope != "products")
        .collect();
    let folders: Vec<Value> = list
        .iter()
        .map(|f| payload_with_names(&store, "folder", &f.id, json!(f)))
        .collect();
    Ok(Json(json!({ "folders": folders })))
}

#[derive(Deserialize)]
pub(crate) struct FolderReq {
    name: String,
    parent_id: Option<String>,
    scope: Option<String>,
    /// Landing anchor (user ruling 2026-12-02): the row the
    /// new folder sits directly beneath; absent = end of its
    /// sibling group. Forwarded to the same core create the
    /// local dispatch calls, so both faces land identically.
    after_id: Option<String>,
}

pub(crate) async fn create_folder(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<FolderReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    // Products-scope creations answer to the product
    // domain's owner gate, not the org-maintainer gate (see
    // product_folder_gate): the effective scope is the
    // parent's when a parent is named (a child always lives
    // in its parent's tree), the requested scope otherwise.
    let parent_triple = match req.parent_id.as_deref() {
        Some(pid) => store.folder_scope_owner(pid).map_err(bad)?,
        None => None,
    };
    let products_create = match &parent_triple {
        Some((scope, _, _)) => scope == "products",
        None => req.scope.as_deref() == Some("products"),
    };
    if !products_create {
        need_org_maintainer(&user)?;
    }
    let mut f = store
        .create_folder(
            &req.name,
            req.parent_id.as_deref(),
            req.scope.as_deref().unwrap_or("showroom"),
            req.after_id.as_deref(),
        )
        .map_err(bad)?;
    if products_create {
        // Stamp the ownership the product faces filter on:
        // a child inherits its parent's owner and origin, a
        // root is born the creator's personal folder.
        let (owner, origin) = match &parent_triple {
            Some((_, owner, origin)) => (owner.clone(), origin.clone()),
            None => (user.id.clone(), "personal".to_string()),
        };
        store.set_folder_owner(&f.id, &owner, &origin).map_err(bad)?;
    }
    // Relay-model folder scoping (audit G2): a dept_admin's
    // folders are born into their own department — stamp the
    // creator's department when the new folder carries no
    // inherited one, so the delete scope has something to
    // bite on. Super creations stay organisation-level.
    if user.role == "dept_admin" && f.dept_id.is_none() && f.scope != "products" {
        if let Some(dept) = user.dept_id.as_deref() {
            store.set_folder_dept(&f.id, Some(dept)).map_err(bad)?;
            f.dept_id = Some(dept.to_string());
        }
    }
    Ok(Json(payload_with_names(&store, "folder", &f.id, json!(f))))
}

#[derive(Deserialize)]
pub(crate) struct RenameReq {
    name: String,
    #[serde(default)]
    lang: Option<String>,
}

pub(crate) async fn rename_folder(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<RenameReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    if !product_folder_gate(&store, &user, &id)? {
        need_org_maintainer(&user)?;
    }
    store
        .rename_folder(&id, &req.name, req.lang.as_deref())
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct NoteReq {
    note: String,
}

pub(crate) async fn rename_index(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<RenameReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    need_org_maintainer(&user)?;

    let store = st.store.lock().unwrap();
    store
        .rename_index(&id, &req.name, req.lang.as_deref())
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// POST /v1/showroom/:id/rename — retitle a showroom row in
/// place (the std_title's double-click rename on the deck
/// pages). Relay model (user ruling 2026-12-04): in-place
/// management of org-layer content is the admin's seat —
/// the org-maintainer gate above (audit G3) narrows this
/// door to super, which is exactly the role the client's
/// in-place rename branch keys on; an employee's rename
/// runs on their materialized local copy, whose rename
/// addresses the copy's own row through the local face.
pub(crate) async fn rename_showroom(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<RenameReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    need_org_maintainer(&user)?;

    let store = st.store.lock().unwrap();
    store
        .rename_showroom(&id, &req.name, req.lang.as_deref())
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// POST /v1/indexes/:id/note — set the index's note （备注）,
/// edited in place in the index detail page's backbar.
pub(crate) async fn set_index_note(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<NoteReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    need_org_maintainer(&user)?;

    let store = st.store.lock().unwrap();
    store.set_index_note(&id, &req.note).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// POST /v1/folders/:id/note — set the folder's note （备注）,
/// edited in place on the content page's folder-flow header.
pub(crate) async fn set_folder_note(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<NoteReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    if !product_folder_gate(&store, &user, &id)? {
        need_org_maintainer(&user)?;
    }
    store.set_folder_note(&id, &req.note).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct MoveFolderReq {
    parent_id: Option<String>,
    before_id: Option<String>,
}

/// POST /v1/folders/:id/move — sidebar drag-and-drop: reparent
/// the folder and/or insert it in front of `before_id` among its
/// new siblings (before_id null = last). The store refuses moves
/// into the folder's own subtree.
pub(crate) async fn move_folder(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MoveFolderReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    if !product_folder_gate(&store, &user, &id)? {
        need_org_maintainer(&user)?;
    }
    store
        .move_folder(&id, req.parent_id.as_deref(), req.before_id.as_deref())
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct MoveUnitsReq {
    ids: Vec<String>,
    folder_id: Option<String>,
    before_id: Option<String>,
}

/// POST /v1/units/move — content-wall card drag-and-drop:
/// rehome a batch of units into `folder_id` (null = the
/// folder-less tail group) and seat it in front of `before_id`
/// there (null = last). Order persists in the store's
/// units.sort renumber (the folders' caliber).
pub(crate) async fn move_units(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<MoveUnitsReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    need_org_maintainer(&user)?;

    let store = st.store.lock().unwrap();
    store
        .move_units(&req.ids, req.folder_id.as_deref(), req.before_id.as_deref())
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct MergePageReq {
    source_id: String,
}

/// POST /v1/units/:id/merge-page — card drag onto a card:
/// append the source single-page unit's page to this unit's
/// draft (born as a new draft when the working version is
/// published) and dissolve the source unit. The store runs
/// every guard (single split page, entity-backed target,
/// publish-pin) before any write.
pub(crate) async fn merge_unit_page(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MergePageReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let (ver, rebinds) = store
        .merge_unit_page_into(&id, &req.source_id, &user.display_name)
        .map_err(bad)?;
    Ok(Json(json!({ "version": ver, "rebinds": rebinds })))
}

#[derive(Deserialize)]
pub(crate) struct PageMergePreviewReq {
    a_id: String,
    b_id: String,
}

#[derive(Deserialize)]
pub(crate) struct PageMergeReq {
    winner_id: String,
    loser_id: String,
}

#[derive(Deserialize)]
pub(crate) struct PageThumbPhashReq {
    page_id: String,
    phash: String,
}

#[derive(Deserialize)]
pub(crate) struct PageUnmergeReq {
    loser_id: String,
}

/// POST /v1/pages/merge-preview — the page-entity merge
/// confirmation's data (fingerprint dedup phase 2, design
/// §5.5): both sides, the recommended winner and the
/// live-pin guard's verdict. Read-only.
pub(crate) async fn page_merge_preview(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<PageMergePreviewReq>,
) -> Api<Value> {
    let _user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let preview = store
        .page_merge_preview(&req.a_id, &req.b_id)
        .map_err(bad)?;
    Ok(Json(serde_json::to_value(&preview).unwrap_or(Value::Null)))
}

/// POST /v1/pages/merge — merge two page entities into one
/// (design §5): the winner stays canonical, the loser
/// becomes its historical variant behind an alias, and all
/// stored references resolve to the winner without any
/// version row being rewritten. Capability posture mirrors
/// merge-page: "publish" on the group of every unit
/// containing either page. The store runs the remaining
/// guards (same page, live showroom pin) before any write.
pub(crate) async fn page_merge(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<PageMergeReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    {
        let store = st.store.lock().unwrap();
        let mut groups: Vec<String> = Vec::new();
        for pid in [&req.winner_id, &req.loser_id] {
            for g in store.page_container_groups(pid).map_err(bad)? {
                if !groups.contains(&g) {
                    groups.push(g);
                }
            }
        }
        for g in &groups {
            need_cap(&st, &user, g, "publish")?;
        }
    }
    let store = st.store.lock().unwrap();
    let rec = store
        .merge_pages(&req.winner_id, &req.loser_id, &user.display_name)
        .map_err(bad)?;
    Ok(Json(json!({ "page": rec })))
}

/// POST /v1/pages/unmerge — restore a merged-away page as
/// an independent entity (design §5.6, the merge's formal
/// inverse). Same capability posture as the merge.
pub(crate) async fn page_unmerge(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<PageUnmergeReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    {
        let store = st.store.lock().unwrap();
        let mut groups: Vec<String> = Vec::new();
        for g in store.page_container_groups(&req.loser_id).map_err(bad)? {
            if !groups.contains(&g) {
                groups.push(g);
            }
        }
        for g in &groups {
            need_cap(&st, &user, g, "publish")?;
        }
    }
    let store = st.store.lock().unwrap();
    let rec = store.undo_page_merge(&req.loser_id).map_err(bad)?;
    Ok(Json(json!({ "page": rec })))
}

/// GET /v1/pages/suspected-pairs — phase-3 suspected
/// near-duplicates (design §6): different content
/// fingerprints, same aspect ratio, and a shared loose
/// signal (normalized text, canonical content, or near
/// thumbnail perceptual hashes). Hint only; nothing merges
/// from this list without the manual merge's own guards.
pub(crate) async fn page_suspected_pairs(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let _user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let pairs = store.suspected_duplicate_pairs().map_err(bad)?;
    Ok(Json(
        json!({ "pairs": serde_json::to_value(&pairs).unwrap_or(Value::Null) }),
    ))
}

/// POST /v1/pages/thumb-phash — record a page's thumbnail
/// perceptual hash (fingerprint dedup, suspected
/// duplicates). The client computes it from the page's own
/// render during its thumbnail warm-up and reports it; the
/// store keeps the first hash it sees. Signal data only —
/// it can only ever feed the suspected-pairs hint list.
pub(crate) async fn page_thumb_phash(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<PageThumbPhashReq>,
) -> Api<Value> {
    let _user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let filled = store.fill_page_thumb_phash(&req.page_id, &req.phash).map_err(bad)?;
    Ok(Json(json!({ "filled": filled })))
}

/// GET /v1/pages/:id/variants — a page's historical
/// variants (design §5.5): pages merged into it, each
/// restorable via POST /v1/pages/unmerge.
pub(crate) async fn page_variants(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let _user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let winner = store
        .page_alias_target(&id)
        .map_err(bad)?
        .unwrap_or_else(|| id.clone());
    let variants = store.list_page_variants(&id).map_err(bad)?;
    Ok(Json(json!({
        "page_id": winner,
        "variants": serde_json::to_value(&variants).unwrap_or(Value::Null),
    })))
}

/// DELETE /v1/folders/:id — kept for compatibility; equivalent
/// to POST /v1/folders/:id/delete with mode "lift" (only the
/// folder goes away, its contents are lifted to the parent).
pub(crate) async fn delete_folder(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // Products-scope folders delete under the product
    // domain's owner rule (see product_folder_gate), not
    // the admin rule below: the owner's own folder is
    // theirs to delete in the shared tree now.
    {
        let store = st.store.lock().unwrap();
        if product_folder_gate(&store, &user, &id)? {
            store
                .delete_folder(&id, FolderDeleteMode::Lift, &user.id)
                .map_err(bad)?;
            return Ok(Json(json!({ "ok": true })));
        }
    }
    // Deleting a folder through the server removes the ORIGINAL
    // (user ruling 2026-11-25): admins only. Copies already
    // synced into a client's local library are not affected —
    // they live and die by the local face, which has no gate.
    if user.role != "super" && user.role != "dept_admin" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    // Relay-model folder scoping (audit G2): a dept_admin's
    // delete reach is their own department subtree — the
    // same reach as create_dept / rename_dept. The core
    // permit decides here, and the checked delete re-decides
    // inside core, so the narrowing holds on both layers.
    if !store.actor_can_delete_folder(&user, &id).map_err(bad)? {
        return Err(forbidden());
    }
    store
        .delete_folder_as(&user, &id, FolderDeleteMode::Lift)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct DeleteFolderReq {
    mode: String,
}

/// POST /v1/folders/:id/delete — the client's delete dialog
/// (user ruling 2026-11-24) always offers both shapes:
/// mode "lift" deletes only the folder (child folders, units
/// and indexes move up to the folder's parent); mode "trash"
/// deletes the folder subtree and moves every unit, index and
/// showroom item homed in it to the trash.
pub(crate) async fn delete_folder_mode(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<DeleteFolderReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let mode = match req.mode.as_str() {
        "lift" => FolderDeleteMode::Lift,
        "trash" => FolderDeleteMode::Trash,
        other => return Err(bad(format!("unknown delete mode: {other}"))),
    };
    // Products-scope folders delete under the product
    // domain's owner rule in both modes (see
    // product_folder_gate): the dept reach and the trash
    // mode's per-object capability sweep below speak for
    // org content only — a products subtree holds folders
    // and products, and products are unfiled, never trashed.
    {
        let store = st.store.lock().unwrap();
        if product_folder_gate(&store, &user, &id)? {
            store.delete_folder(&id, mode, &user.id).map_err(bad)?;
            return Ok(Json(json!({ "ok": true })));
        }
    }
    // Same original-deletion gate as DELETE /v1/folders/:id
    // (user ruling 2026-11-25): removing a folder on the server
    // is an admin act in both modes; the per-object capability
    // checks below still apply on top for "trash".
    if user.role != "super" && user.role != "dept_admin" {
        return Err(forbidden());
    }
    // Relay-model folder scoping (audit G2), same as the
    // DELETE route: a dept_admin reaches only their own
    // department subtree, in both modes, decided before any
    // per-object capability work below.
    {
        let store = st.store.lock().unwrap();
        if !store.actor_can_delete_folder(&user, &id).map_err(bad)? {
            return Err(forbidden());
        }
    }
    if mode == FolderDeleteMode::Trash {
        // Whole-subtree trash is not a folder operation, it is a
        // bulk delete (audit round-2 N1): the caller must hold,
        // for every object in the subtree, the same right that
        // deleting it one by one would take — `manage` on the
        // object's group for units and indexes (the trash door's
        // own rule), and ownership-or-super for the showroom
        // items homed by those indexes.
        let (groups, item_owners) = {
            let store = st.store.lock().unwrap();
            let all = store.list_folders().map_err(bad)?;
            let mut subtree: Vec<String> = vec![id.clone()];
            let mut grew = true;
            while grew {
                grew = false;
                for f in &all {
                    if let Some(p) = f.parent_id.as_deref() {
                        if subtree.iter().any(|x| x.as_str() == p) && !subtree.contains(&f.id) {
                            subtree.push(f.id.clone());
                            grew = true;
                        }
                    }
                }
            }
            let in_subtree = |fid: &Option<String>| {
                fid.as_deref()
                    .map(|f| subtree.iter().any(|x| x.as_str() == f))
                    .unwrap_or(false)
            };
            let mut groups: Vec<String> = Vec::new();
            let mut index_ids: Vec<String> = Vec::new();
            for u in store.list_units(None).map_err(bad)? {
                if in_subtree(&u.folder_id) && !groups.contains(&u.group_id) {
                    groups.push(u.group_id.clone());
                }
            }
            for x in store.list_indexes(None).map_err(bad)? {
                if in_subtree(&x.folder_id) {
                    index_ids.push(x.id.clone());
                    if !groups.contains(&x.group_id) {
                        groups.push(x.group_id.clone());
                    }
                }
            }
            let mut owners: Vec<String> = Vec::new();
            for item in store.list_showroom(None).map_err(bad)? {
                if item
                    .source_index_id
                    .as_deref()
                    .map(|sid| index_ids.iter().any(|x| x.as_str() == sid))
                    .unwrap_or(false)
                {
                    owners.push(item.submitted_by.clone());
                }
            }
            (groups, owners)
        };
        for gid in &groups {
            need_cap(&st, &user, gid, "manage")?;
        }
        if user.role != "super" && item_owners.iter().any(|o| o != &user.id) {
            return Err(forbidden());
        }
    }
    let store = st.store.lock().unwrap();
    store.delete_folder_as(&user, &id, mode).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct FolderColorReq {
    color: Option<String>,
}

/// POST /v1/folders/:id/color — set or clear (color: null) the
/// folder's sidebar color from the client's preset palette.
pub(crate) async fn set_folder_color(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<FolderColorReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    if !product_folder_gate(&store, &user, &id)? {
        need_org_maintainer(&user)?;
    }
    store
        .set_folder_color(&id, req.color.as_deref())
        .map_err(bad)?;
    let folder = store
        .list_folders()
        .map_err(bad)?
        .into_iter()
        .find(|f| f.id == id);
    let value = match folder {
        Some(f) => payload_with_names(&store, "folder", &f.id, json!(f)),
        None => Value::Null,
    };
    Ok(Json(value))
}

#[derive(Deserialize)]
pub(crate) struct MainIndexReq {
    index_id: Option<String>,
}

/// Designate the folder's main index (主索引, spec §3.10). The index
/// must live in this folder; pass index_id=null to clear.
pub(crate) async fn set_folder_main_index(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MainIndexReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    need_org_maintainer(&user)?;
    let store = st.store.lock().unwrap();
    if let Some(xid) = req.index_id.as_deref() {
        let idx = store.get_index(xid).map_err(bad)?;
        if idx.folder_id.as_deref() != Some(id.as_str()) {
            return Err(bad("主索引必须属于该文件夹".to_string()));
        }
        // The caller must be able to see the index they are
        // designating (audit M2): without this the endpoint is an
        // existence oracle for indexes in invisible groups.
        if !store.can_see_group(&user, &idx.group_id).map_err(bad)? {
            return Err(not_found());
        }
    }
    store
        .set_folder_main_index(&id, req.index_id.as_deref())
        .map_err(bad)?;
    let folder = store
        .list_folders()
        .map_err(bad)?
        .into_iter()
        .find(|f| f.id == id);
    let value = match folder {
        Some(f) => payload_with_names(&store, "folder", &f.id, json!(f)),
        None => Value::Null,
    };
    Ok(Json(value))
}

// ---------------- content library ----------------

pub(crate) fn unit_json(st: &St, unit: &UnitRec, with_versions: bool) -> Value {
    let store = st.store.lock().unwrap();
    let mut rends = Vec::new();
    if let Ok(list) = store.list_renditions(&unit.id) {
        for r in list {
            let (working, versions, line_order) = if with_versions {
                let all = store.list_versions(&r.id).unwrap_or_default();
                // The unnumbered working draft leaves the
                // version list and rides its own field: the
                // history line is numbered versions only.
                let working = all.iter().find(|v| v.status == "working").cloned();
                let line_order: Vec<String> = store
                    .version_line_order(&r.id)
                    .unwrap_or_default()
                    .iter()
                    .map(|v| v.id.clone())
                    .collect();
                let versions: Vec<_> =
                    all.into_iter().filter(|v| v.status != "working").collect();
                (working, versions, line_order)
            } else {
                (None, vec![], vec![])
            };
            let latest = store.latest_version(&r.id).ok().flatten();
            let use_sel = store.get_use_sel(&unit.id, &r.id).ok().flatten();
            rends.push(json!({
                "rendition": r,
                "latest": latest,
                "versions": versions,
                "working": working,
                "line_order": line_order,
                "use_sel": use_sel,
            }));
        }
    }
    // Badges and mounts are detail-page data: computing them
    // per row would tax every list surface, so list rows
    // (with_versions = false) carry empty arrays.
    let status_badges: Vec<Value> = if with_versions {
        store
            .unit_status_badges(&unit.id)
            .unwrap_or_default()
            .into_iter()
            .map(|(kind, text)| json!({ "kind": kind, "text": text }))
            .collect()
    } else {
        vec![]
    };
    let lang_mounts = if with_versions {
        store.list_lang_mounts(&unit.id).unwrap_or_default()
    } else {
        vec![]
    };
    // Bound-language digest (user ruling 2026-12-02): one
    // indexed bindings read per unit, carried on list rows
    // too — the #30 wall card's language labels read their
    // bound set from here (the local face's unit_json parity).
    let bound_langs: serde_json::Map<String, Value> = store
        .bound_langs_by_version(&unit.id)
        .unwrap_or_default()
        .into_iter()
        .map(|(vid, langs)| {
            (
                vid,
                Value::Array(langs.into_iter().map(Value::String).collect()),
            )
        })
        .collect();
    json!({
        "unit": payload_with_names(&store, "unit", &unit.id, json!(unit)),
        "renditions": rends,
        "status_badges": status_badges,
        "lang_mounts": lang_mounts,
        "bound_langs": Value::Object(bound_langs),
    })
}

/// Cut a `unit_json` payload down to one viewer's DERIVED
/// visible set (relay-model convergence G3, DESIGN §1.3).
/// The caller runs this only when the viewer holds no
/// work-face grant on the unit (no group visibility, no
/// share) — what remains is exactly the versions and pages a
/// publication source (live deck pin, tagged index entry,
/// module self-publication) made visible to them. Drafts
/// never appear, `latest` falls to the newest visible
/// version, excerpt-limited versions keep only the derived
/// pages with their per-page scripts pruned in step.
fn prune_unit_json(vis: &DerivedModuleVis, payload: &mut Value) {
    fn prune_version_pages(vis: &DerivedModuleVis, v: &mut Value) {
        let vid = v["id"].as_str().unwrap_or_default().to_string();
        let Some(Some(set)) = vis.pages.get(&vid) else {
            return;
        };
        let pages = v["pages"].as_array().cloned().unwrap_or_default();
        let scripts = v["scripts"].as_array().cloned().unwrap_or_default();
        let mut new_pages: Vec<Value> = Vec::new();
        let mut new_scripts: Vec<Value> = Vec::new();
        for (i, p) in pages.iter().enumerate() {
            let keep = p["id"]
                .as_str()
                .map(|id| set.contains(id))
                .unwrap_or(false);
            if keep {
                new_pages.push(p.clone());
                if let Some(s) = scripts.get(i) {
                    new_scripts.push(s.clone());
                }
            }
        }
        let count = new_pages.len();
        v["pages"] = Value::Array(new_pages);
        if v["scripts"].is_array() {
            v["scripts"] = Value::Array(new_scripts);
        }
        v["page_count"] = json!(count);
    }

    let unit_id = payload["unit"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let visible: std::collections::HashSet<String> =
        vis.versions.get(&unit_id).cloned().unwrap_or_default();
    if let Some(rends) = payload["renditions"].as_array_mut() {
        for r in rends.iter_mut() {
            let mut newest_visible: Option<Value> = None;
            if let Some(versions) = r["versions"].as_array_mut() {
                versions.retain(|v| {
                    v["id"]
                        .as_str()
                        .map(|id| visible.contains(id))
                        .unwrap_or(false)
                });
                for v in versions.iter_mut() {
                    prune_version_pages(vis, v);
                    if newest_visible.is_none() {
                        newest_visible = Some(v.clone());
                    }
                }
            }
            // Drafts are never derived-visible.
            r["working"] = Value::Null;
            if let Some(order) = r["line_order"].as_array_mut() {
                order.retain(|id| {
                    id.as_str().map(|s| visible.contains(s)).unwrap_or(false)
                });
            }
            let latest_ok = r["latest"]["id"]
                .as_str()
                .map(|id| visible.contains(id))
                .unwrap_or(false);
            if latest_ok {
                prune_version_pages(vis, &mut r["latest"]);
            } else {
                r["latest"] = newest_visible.unwrap_or(Value::Null);
            }
            if let Some(sel) = r["use_sel"].as_str() {
                if !visible.contains(sel) {
                    r["use_sel"] = Value::Null;
                }
            }
        }
    }
    if let Some(bound) = payload["bound_langs"].as_object_mut() {
        bound.retain(|vid, _| visible.contains(vid));
    }
    if let Some(mounts) = payload["lang_mounts"].as_array_mut() {
        mounts.retain(|m| {
            m["version_id"]
                .as_str()
                .map(|vid| visible.contains(vid))
                .unwrap_or(true)
        });
    }
}

pub(crate) async fn list_units(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role == "super" {
        let units = {
            let store = st.store.lock().unwrap();
            store.list_units(None).map_err(bad)?
        };
        let out: Vec<Value> = units.iter().map(|u| unit_json(&st, u, false)).collect();
        return Ok(Json(json!({ "units": out })));
    }
    // Members see group-visible units PLUS the units the
    // publication derivation makes visible to them (G3);
    // derived-only units ship pruned to the derived set.
    let (units, vis) = {
        let store = st.store.lock().unwrap();
        let groups = store.visible_groups(&user).map_err(bad)?;
        let vis = store.derived_module_vis(&user).map_err(bad)?;
        let all = store.list_units(None).map_err(bad)?;
        let units: Vec<UnitRec> = all
            .into_iter()
            .filter(|u| {
                groups
                    .as_ref()
                    .map(|g| g.contains(&u.group_id))
                    .unwrap_or(true)
                    || vis
                        .versions
                        .get(&u.id)
                        .map(|s| !s.is_empty())
                        .unwrap_or(false)
            })
            .collect();
        (units, vis)
    };
    let mut out: Vec<Value> = Vec::new();
    for u in &units {
        let mut payload = unit_json(&st, u, false);
        let work = {
            let store = st.store.lock().unwrap();
            store.unit_access(&user, u).map_err(bad)?
        };
        if !work {
            prune_unit_json(&vis, &mut payload);
        }
        out.push(payload);
    }
    Ok(Json(json!({ "units": out })))
}

pub(crate) async fn get_unit(State(st): State<St>, headers: HeaderMap, Path(id): Path<String>) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    let work = {
        let store = st.store.lock().unwrap();
        // Work-face grant (group/share) OR the derived
        // publication grant (G3); a derived-only viewer gets
        // the payload pruned to the derived set below.
        let work = store.unit_access(&user, &unit).map_err(bad)?;
        if !work && !store.unit_access_derived(&user, &unit).map_err(bad)? {
            return Err(not_found());
        }
        work
    };
    let mut payload = unit_json(&st, &unit, true);
    if !work {
        let vis = {
            let store = st.store.lock().unwrap();
            store.derived_module_vis(&user).map_err(bad)?
        };
        prune_unit_json(&vis, &mut payload);
    }
    Ok(Json(payload))
}

#[derive(Deserialize)]
pub(crate) struct UnitReq {
    name: String,
    folder_id: Option<String>,
    group_id: String,
    maintainer: Option<String>,
    lead_lang: Option<String>,
    description: Option<String>,
}

pub(crate) async fn create_unit(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<UnitReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    need_cap(&st, &user, &req.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let u = store
        .create_unit(
            &req.name,
            req.folder_id.as_deref(),
            &req.group_id,
            req.maintainer.as_deref().unwrap_or(&user.display_name),
            req.lead_lang.as_deref().unwrap_or("zh"),
            req.description.as_deref().unwrap_or(""),
        )
        .map_err(bad)?;
    Ok(Json(payload_with_names(&store, "unit", &u.id, json!(u))))
}

#[derive(Deserialize)]
pub(crate) struct PatchUnitReq {
    name: Option<String>,
    folder_id: Option<Option<String>>,
    maintainer: Option<String>,
    description: Option<String>,
    #[serde(default)]
    lang: Option<String>,
}

pub(crate) async fn patch_unit(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<PatchUnitReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let u = store
        .update_unit(
            &id,
            req.name.as_deref(),
            req.folder_id.as_ref().map(|o| o.as_deref()),
            req.maintainer.as_deref(),
            req.description.as_deref(),
            req.lang.as_deref(),
        )
        .map_err(bad)?;
    Ok(Json(payload_with_names(&store, "unit", &u.id, json!(u))))
}

#[derive(Deserialize)]
pub(crate) struct ImportBlock {
    name: String,
    pages: Vec<usize>,
    form: Option<String>,
    lang: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct ImportReq {
    filename: String,
    data_base64: String,
    folder_id: Option<String>,
    group_id: String,
    blocks: Option<Vec<ImportBlock>>,
    /// Deck-level import language (user ruling 2026-12-01:
    /// the import button's right-click「导入为{语言}」); absent
    /// on every default (single-click) import.
    lang: Option<String>,
    /// The index folder the import's auto-built index lands
    /// in (drag-and-drop import, user ruling 2026-12-02);
    /// absent = the standing 未分类 landing.
    index_folder_id: Option<String>,
    /// Folder NAMES the import lived under on the caller's
    /// side (relay-model filing, user ruling 2026-12-04):
    /// with the matching id absent, `folder_name` resolves
    /// against this server's content tree and
    /// `index_folder_name` against its index tree; an
    /// unmatched name leaves the standing 未分类 landing.
    folder_name: Option<String>,
    index_folder_name: Option<String>,
    /// The per-page plan (paste / drop gesture on the page
    /// wall, user ruling 2026-12-02): every page becomes its
    /// own one-page block — no section folding, no same-home
    /// wrapper adoption. Absent = the standing import
    /// behavior the import button runs on.
    per_page: Option<bool>,
}

#[derive(Deserialize)]
pub(crate) struct ProposeReq {
    data_base64: String,
}

/// Propose content blocks for an import (§5.8 step 1). Nothing is
/// stored; the importer confirms or adjusts the proposal.
pub(crate) async fn import_propose(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ProposeReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // Capability gate (audit M8): proposing parses a whole
    // package in memory, so it takes the same publish standing
    // the import itself will — any group the caller may publish
    // to (or an admin role) is enough at this no-target stage.
    if user.role == "member" {
        let store = st.store.lock().unwrap();
        let mut may_publish = false;
        for g in store.list_groups().map_err(bad)? {
            let caps = store.capabilities(&user, &g.id).map_err(bad)?;
            if caps.contains("publish") || caps.contains("manage") {
                may_publish = true;
                break;
            }
        }
        if !may_publish {
            return Err(forbidden());
        }
    }
    let bytes = b64d(&req.data_base64)?;
    let pkg = Package::load(&bytes).map_err(bad)?;
    let report = qimu_core::propose::propose_blocks(&pkg).map_err(bad)?;
    Ok(Json(serde_json::to_value(&report).unwrap_or_default()))
}

/// Import (§5.8 + §3.1): the deck is split, reassembled and verified
/// page-by-page BEFORE anything is committed; a failed check imports
/// nothing. Each block becomes one content unit with one rendition and
/// version 1.0.0; the original whole file is never archived.
pub(crate) async fn import_deck(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ImportReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    need_cap(&st, &user, &req.group_id, "publish")?;
    let bytes = b64d(&req.data_base64)?;
    // The orchestration lives in core (Store::import_blocks) since
    // local-first P1: the desktop client's in-process local library
    // runs the identical split / verify / commit sequence, so it
    // exists exactly once. This handler keeps the auth, capability
    // and transport shape it always had.
    let blocks = req.blocks.map(|bs| {
        bs.into_iter()
            .map(|b| qimu_core::import::ImportBlockSpec {
                name: b.name,
                pages: b.pages,
                form: b.form,
                lang: b.lang,
            })
            .collect()
    });
    let store = st.store.lock().unwrap();
    // Relay-model filing (user ruling 2026-12-04): an id the
    // caller pointed at wins; otherwise a carried folder
    // name resolves against this server's own trees.
    let folder_id = match req.folder_id.as_deref() {
        Some(f) if !f.is_empty() => Some(f.to_string()),
        _ => match req.folder_name.as_deref() {
            Some(n) if !n.trim().is_empty() => {
                store.folder_id_by_name("content", n).map_err(bad)?
            }
            _ => None,
        },
    };
    let index_folder_id = match req.index_folder_id.as_deref() {
        Some(f) if !f.is_empty() => Some(f.to_string()),
        _ => match req.index_folder_name.as_deref() {
            Some(n) if !n.trim().is_empty() => {
                store.folder_id_by_name("index", n).map_err(bad)?
            }
            _ => None,
        },
    };
    let outcome = store
        .import_blocks(
            &req.filename,
            &bytes,
            folder_id.as_deref(),
            &req.group_id,
            &user.display_name,
            blocks,
            req.lang.as_deref(),
            index_folder_id.as_deref(),
            req.per_page.unwrap_or(false),
        )
        .map_err(bad)?;
    Ok(Json(json!({
        "ok": true,
        "slide_count": outcome.slide_count,
        "fingerprints_match": outcome.fingerprints_match,
        "units": outcome.units,
        "lang_marks": outcome.lang_marks,
    })))
}

#[derive(Deserialize)]
pub(crate) struct PublishReq {
    form: Option<String>,
    lang: Option<String>,
    data_base64: String,
    bump: Option<String>, // major | minor | patch
    note: Option<String>,
    status: Option<String>, // normal | draft
    new_revision: Option<bool>,
}

/// Publish a new version of a unit's rendition (clipboard publish and the
/// external-editor loop both land here). The version number is a
/// three-way click increment (§3.5); the new version becomes the latest
/// automatically — there is no manual "set as latest".
pub(crate) async fn publish(
    State(st): State<St>,
    headers: HeaderMap,
    Path(unit_id): Path<String>,
    Json(req): Json<PublishReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&unit_id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let frag = b64d(&req.data_base64)?;
    // sanity: it must be a valid PPTX fragment
    Package::load(&frag).map_err(bad)?;
    let store = st.store.lock().unwrap();
    let basis = if req.new_revision.unwrap_or(false) {
        store.bump_unit_revision(&unit_id).map_err(bad)?
    } else {
        unit.current_revision
    };
    let rend = store
        .get_or_create_rendition(
            &unit_id,
            req.form.as_deref().unwrap_or("标准"),
            req.lang.as_deref().unwrap_or("zh"),
        )
        .map_err(bad)?;
    // The next number bases on the highest NUMBERED row
    // (next_number_base): the line's newest row may be an
    // unnumbered draft (drafts carry no number since
    // 2026-12-03), whose empty semver the old latest-based
    // computation failed to parse.
    let base = store.next_number_base(&rend.id).map_err(bad)?;
    let inc = match req.bump.as_deref() {
        Some("major") => Increment::Major,
        Some("patch") => Increment::Patch,
        _ => Increment::Minor,
    };
    let next = match base {
        Some(v) => SemVer::parse(&v.semver).map_err(bad)?.bumped(inc),
        None => SemVer::new(1, 0, 0),
    };
    // Version status is a closed vocabulary (audit L2).
    let status = req.status.as_deref().unwrap_or("normal");
    if !matches!(status, "normal" | "draft") {
        return Err(bad(format!("未知的版本状态：{status}")));
    }
    let ver = if status == "draft" {
        // A draft birth is UNNUMBERED (user ruling
        // 2026-12-03): the computed next number is not
        // reserved for it; it takes a number only at
        // publish.
        store
            .insert_unnumbered_draft(
                &rend.id,
                basis,
                &user.display_name,
                req.note.as_deref().unwrap_or(""),
                &frag,
            )
            .map_err(bad)?
    } else {
        store
            .insert_version(
                &rend.id,
                next,
                basis,
                &user.display_name,
                req.note.as_deref().unwrap_or(""),
                &frag,
                status,
            )
            .map_err(bad)?
    };
    Ok(Json(json!(ver)))
}

pub(crate) async fn recall_version(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let ver = store.get_version(&id).map_err(|_| not_found())?;
    let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
    let unit = store.get_unit(&rend.unit_id).map_err(bad)?;
    drop(store);
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    store.set_version_status(&id, "recalled").map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct PublishDraftReq {
    note: Option<String>,
    bump: Option<String>,
    // Binding same-number: the binding counterpart whose
    // number this draft takes verbatim at publish.
    match_version_id: Option<String>,
}

/// POST /v1/versions/:id/publish-draft — publish a draft,
/// assigning its number at publish time (drafts are
/// unnumbered since 2026-12-03): the selected segment
/// above the current normal head, or the binding
/// counterpart's number when match_version_id is carried.
pub(crate) async fn publish_draft_version(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<PublishDraftReq>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let ver = store.get_version(&id).map_err(|_| not_found())?;
    if ver.status != "draft" {
        return Err(bad("只有草稿版本可以发布".to_string()));
    }
    let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
    let unit = store.get_unit(&rend.unit_id).map_err(bad)?;
    drop(store);
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let (note, bump, match_version_id) = body
        .map(|Json(req)| (req.note, req.bump, req.match_version_id))
        .unwrap_or((None, None, None));
    let note = note.filter(|n| !n.trim().is_empty());
    let store = st.store.lock().unwrap();
    let ver = store
        .publish_draft(
            &id,
            note.as_deref(),
            &user.display_name,
            bump.as_deref(),
            match_version_id.as_deref(),
        )
        .map_err(bad)?;
    Ok(Json(json!({ "version": ver })))
}

/// Resolve a version's owning unit (for capability checks).
pub(crate) fn version_unit(
    store: &qimu_core::store::Store,
    version_id: &str,
) -> Result<qimu_core::store::UnitRec, (StatusCode, Json<Value>)> {
    let ver = store.get_version(version_id).map_err(|_| not_found())?;
    let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
    store.get_unit(&rend.unit_id).map_err(bad)
}

#[derive(Deserialize)]
pub(crate) struct PublishNoteReq {
    note: Option<String>,
    bump: Option<String>,
    // Binding same-number (user ruling 2026-12-03): the
    // binding counterpart whose number a publish-working
    // formalization takes verbatim, when present.
    match_version_id: Option<String>,
}

/// POST /v1/renditions/:id/seed-working — birth (or fetch) the
/// rendition's unnumbered working draft (publish governance).
pub(crate) async fn seed_working(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        let rend = store.get_rendition(&id).map_err(|_| not_found())?;
        store.get_unit(&rend.unit_id).map_err(bad)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let ver = store
        .seed_working_draft(&id, &user.display_name)
        .map_err(bad)?;
    Ok(Json(json!({ "version": ver })))
}

/// POST /v1/versions/:id/publish-working — publish the
/// unnumbered working draft with the selected version segment.
pub(crate) async fn publish_working(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<PublishNoteReq>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        version_unit(&store, &id)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let (note, bump, match_version_id) = body
        .map(|Json(req)| (req.note, req.bump, req.match_version_id))
        .unwrap_or((None, None, None));
    let note = note.unwrap_or_default();
    let store = st.store.lock().unwrap();
    let ver = store
        .publish_working_draft(
            &id,
            &note,
            &user.display_name,
            bump.as_deref(),
            match_version_id.as_deref(),
        )
        .map_err(bad)?;
    Ok(Json(json!({ "version": ver })))
}

#[derive(Deserialize)]
pub(crate) struct InsertAtReq {
    base_version_id: String,
}

/// POST /v1/versions/:id/insert-at — 定号插入： number the
/// working draft into the line right after the base version,
/// cascade-shifting newer numbers (each shift is ledgered).
pub(crate) async fn insert_working_at(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<InsertAtReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        version_unit(&store, &id)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let (ver, shifts) = store
        .insert_working_at(&id, &req.base_version_id, &user.display_name)
        .map_err(bad)?;
    let shifts: Vec<Value> = shifts
        .iter()
        .map(|(from, to)| json!({ "from": from, "to": to }))
        .collect();
    Ok(Json(json!({ "version": ver, "shifts": shifts })))
}

#[derive(Deserialize)]
pub(crate) struct InsertVersionAtReq {
    base_version_id: Option<String>,
    data_base64: String,
}

/// POST /v1/renditions/:id/insert-version-at — 缝位新建版本
/// (user ruling 2026-12-02): birth a version holding only the
/// pasted fragment's pages, numbered into the line at the
/// seam named by the base version (null = the tail seam
/// behind the oldest version), cascade-shifting newer
/// numbers (each shift is ledgered).
pub(crate) async fn insert_version_at(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<InsertVersionAtReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        let rend = store.get_rendition(&id).map_err(|_| not_found())?;
        store.get_unit(&rend.unit_id).map_err(bad)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let bytes = b64d(&req.data_base64)?;
    let store = st.store.lock().unwrap();
    let (ver, shifts) = store
        .insert_version_at_seam(
            &id,
            req.base_version_id.as_deref(),
            &bytes,
            &user.display_name,
        )
        .map_err(bad)?;
    let shifts: Vec<Value> = shifts
        .iter()
        .map(|(from, to)| json!({ "from": from, "to": to }))
        .collect();
    Ok(Json(json!({ "version": ver, "shifts": shifts })))
}

#[derive(Deserialize)]
pub(crate) struct RenumberReq {
    semver: String,
}

/// POST /v1/versions/:id/renumber — super-admin manual
/// renumber, ledgered （版本身份不变，编号变更留痕）.
pub(crate) async fn renumber_version_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<RenumberReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let semver = SemVer::parse(&req.semver).map_err(bad)?;
    let store = st.store.lock().unwrap();
    store
        .renumber_version_recorded(&id, semver, &user.display_name, "超级管理员手动改号")
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct RejectReq {
    reason: String,
}

/// POST /v1/versions/:id/reject — mark a version not-passed
/// （未通过） with its reason. The state is written by the
/// review flow; #101 only renders it.
pub(crate) async fn reject_version_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<RejectReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        version_unit(&store, &id)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    store
        .reject_version(&id, &req.reason, &user.display_name)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// POST /v1/versions/:id/restore — undo a not-passed mark.
pub(crate) async fn restore_version_h(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        version_unit(&store, &id)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    store.restore_version(&id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct UseSelReq {
    rendition_id: String,
    version_id: Option<String>,
}

/// POST /v1/units/:id/use-sel — set (or clear, with no
/// version_id) the rendition line's version-use marker.
pub(crate) async fn set_use_sel(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UseSelReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    store
        .set_use_sel(&id, &req.rendition_id, req.version_id.as_deref())
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct LangMountReq {
    version_id: String,
    lang: String,
    state: String,
}

/// POST /v1/units/:id/lang-mount — record an explicit history
/// language mount state for one version.
pub(crate) async fn set_lang_mount(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<LangMountReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    store
        .set_lang_mount(&id, &req.version_id, &req.lang, &req.state)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct VersionLanguageReq {
    lang: String,
}

/// POST /v1/versions/:id/language — language marking,
/// per-version form (user ruling 2026-12-03, superseding
/// the 2026-12-01 whole-line form): relabel ONE version's
/// language (core `Store::set_version_language`). Every
/// language derivation in the system reads the version's
/// own field, so the relabel moves exactly that version;
/// a target outside the configured list refuses in core,
/// and there is no same-form collision refusal anymore.
/// Same capability shape as use-sel.
pub(crate) async fn set_version_language(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<VersionLanguageReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        let ver = store.get_version(&id).map_err(|_| not_found())?;
        let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
        store.get_unit(&rend.unit_id).map_err(bad)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let ver = store
        .set_version_language(&id, &req.lang)
        .map_err(bad)?;
    Ok(Json(json!({
        "ok": true,
        "version": serde_json::to_value(&ver).unwrap_or(Value::Null),
    })))
}

#[derive(Deserialize)]
pub(crate) struct MovePagesToLanguageReq {
    from_version_id: String,
    page_ids: Vec<String>,
    lang: String,
}

/// POST /v1/units/:id/move-pages-to-language — language
/// marking, subset form (user ruling 2026-12-01, 16:34):
/// move (draft / working source) or copy (published source)
/// some pages of one version into the unit's target-language
/// line's working draft (core
/// `Store::move_pages_to_language`). Same capability shape
/// as remove-pages.
pub(crate) async fn move_pages_to_language(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MovePagesToLanguageReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let outcome = store
        .move_pages_to_language(
            &id,
            &req.from_version_id,
            &req.page_ids,
            &req.lang,
            &user.display_name,
        )
        .map_err(bad)?;
    Ok(Json(json!({
        "ok": true,
        "rendition_id": outcome.rendition_id,
        "version_id": outcome.version_id,
        "copied": outcome.copied,
        "moved": outcome.moved,
    })))
}

#[derive(Deserialize)]
pub(crate) struct LineOrderReq {
    rendition_id: String,
    version_ids: Vec<String>,
}

/// POST /v1/units/:id/line-order — reorder the rendition line and
/// reassign its version numbers to match the new positions.
pub(crate) async fn set_line_order(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<LineOrderReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let rendition = store.get_rendition(&req.rendition_id).map_err(bad)?;
    if rendition.unit_id != id {
        return Err(bad("版本线不属于当前内容块"));
    }
    let shifts = store
        .reorder_versions_recorded(&req.rendition_id, &req.version_ids, &user.display_name)
        .map_err(bad)?;
    Ok(Json(json!({
        "ok": true,
        "shifts": shifts
            .into_iter()
            .map(|(id, from, to)| json!({ "id": id, "from": from, "to": to }))
            .collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub(crate) struct ReorderPagesReq {
    page_ids: Vec<String>,
}

/// POST /v1/versions/:id/reorder-pages — the #101 wall's drag
/// reorder, governed (core `Store::reorder_version_pages`):
/// drafts and the unnumbered working draft reorder in place;
/// a PUBLISHED version's drag seeds the working draft and
/// lands the order there — published history is never
/// rewritten, the drag's result is a new (unnumbered) version.
/// The response's version is the one that now holds the order.
/// Same capability shape as publish-draft / scripts.
pub(crate) async fn reorder_version_pages(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ReorderPagesReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        version_unit(&store, &id)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let ver = store
        .reorder_version_pages(&id, &req.page_ids, &user.display_name)
        .map_err(bad)?;
    Ok(Json(json!({ "version": ver })))
}

#[derive(Deserialize)]
pub(crate) struct InsertPagesReq {
    at: usize,
    data_base64: String,
}

/// POST /v1/versions/:id/insert-pages — the #101 paste
/// landing (core `Store::insert_version_pages`): the
/// fragment's pages are inserted into the version's page
/// sequence at `at`; drafts and the working draft insert in
/// place, a published version seeds the working draft and
/// lands the pages there — published history is never
/// rewritten. The response's version is the one that now
/// holds the pages. Same capability shape as reorder-pages.
pub(crate) async fn insert_version_pages(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<InsertPagesReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        version_unit(&store, &id)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let bytes = b64d(&req.data_base64)?;
    let store = st.store.lock().unwrap();
    let ver = store
        .insert_version_pages(&id, req.at, &bytes, &user.display_name)
        .map_err(bad)?;
    Ok(Json(json!({ "version": ver })))
}

/// POST /v1/versions/:id/remove-pages — the #31 working-page
/// cut (core `Store::remove_draft_pages`): the named pages
/// leave a DRAFT or WORKING version in place; published
/// versions refuse — their pages leave only through a draft,
/// so published history is never rewritten. The response's
/// version is the draft that now holds the surviving pages.
/// Same capability shape as reorder-pages; the request body
/// is reorder's (the page ids to remove).
pub(crate) async fn remove_version_pages(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ReorderPagesReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        version_unit(&store, &id)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let ver = store
        .remove_draft_pages(&id, &req.page_ids)
        .map_err(bad)?;
    Ok(Json(json!({ "version": ver })))
}

pub(crate) async fn delete_version(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let ver = store.get_version(&id).map_err(|_| not_found())?;
    let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
    let unit = store.get_unit(&rend.unit_id).map_err(bad)?;
    drop(store);
    need_cap(&st, &user, &unit.group_id, "manage")?;
    let store = st.store.lock().unwrap();
    store.delete_version(&id).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn version_fragment(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let auth_res = auth(&st, &headers);
    let (ver, group_id, unit_id) = {
        let store = st.store.lock().unwrap();
        let ver = store.get_version(&id).map_err(|_| not_found())?;
        let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
        let unit = store.get_unit(&rend.unit_id).map_err(bad)?;
        (ver, unit.group_id, unit.id)
    };
    if !version_read_allowed(&st, &headers, &auth_res, &id, &group_id, &unit_id, None)? {
        return Err(match auth_res {
            Ok(_) => not_found(),
            Err(e) => e,
        });
    }
    let store = st.store.lock().unwrap();
    let bytes = store.version_fragment_bytes(&ver).map_err(bad)?;
    Ok(Json(json!({ "version": ver, "data_base64": b64e(&bytes) })))
}

/// DeckCraft rendering is in-process now (qimu-render, the same
/// library functions the client calls): thumbnails via
/// `qimu_render::render_frag_thumbs`, the edit preview and PDF
/// export via the routes_social wrappers over the same crate. The
/// deckcraft-cli subprocess this server used to spawn — and the
/// same-directory deployment requirement that came with it — are
/// gone (user ruling 2026-12-05, following the client's earlier
/// in-process transplant).

/// GET /v1/versions/:id/thumb/:page — DeckCraft PNG, returned as base64.
/// Use a fresh cache namespace because older DeckCraft caches can contain
/// thumbnails produced by the legacy LibreOffice fallback.
pub(crate) async fn version_thumb(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, page)): Path<(String, usize)>,
) -> Api<Value> {
    let auth_res = auth(&st, &headers);
    let (root, ver) = {
        let (ver, group_id, unit_id, page_entity) = {
            let store = st.store.lock().unwrap();
            let ver = store.get_version(&id).map_err(|_| not_found())?;
            let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
            let unit = store.get_unit(&rend.unit_id).map_err(bad)?;
            // The page entity this thumb names, for the
            // derived grant's page granularity (G3): an
            // excerpt-only viewer reaches exactly the derived
            // pages. Pages without an entity id fall back to
            // the whole-version question (None), as before.
            let page_entity = ver
                .pages
                .get(page)
                .map(|p| p.id.clone())
                .filter(|s| !s.is_empty());
            (ver, unit.group_id, unit.id, page_entity)
        };
        if !version_read_allowed(
            &st,
            &headers,
            &auth_res,
            &id,
            &group_id,
            &unit_id,
            page_entity.as_deref(),
        )? {
            return Err(match auth_res {
                Ok(_) => not_found(),
                Err(e) => e,
            });
        }
        let store = st.store.lock().unwrap();
        (store.root().to_path_buf(), ver)
    };
    // Thumbnail cache key (line ⑤, matching the client's
    // local_render): the PAGE ENTITY id, not the version id — one
    // render per page per library, shared by every version that
    // references the page. A page entity is a single-page package,
    // so its cache holds exactly one image (`0.png`, under
    // qimu-render's epoch subdirectory) and a miss
    // renders just that page's package. Versions whose pages
    // carry no entity id keep the version-keyed whole-fragment
    // render below.
    let page_id = ver
        .pages
        .get(page)
        .map(|p| p.id.clone())
        .filter(|s| !s.is_empty());
    let (cache_dir, cache_file, render_bytes) = match page_id {
        Some(pid) => {
            let cache_dir = root.join("thumbs").join("deckcraft-v2").join(&pid);
            let cache_file = qimu_render::epoch_dir(&cache_dir).join("0.png");
            let render_bytes = if cache_file.exists() {
                Vec::new()
            } else {
                let store = st.store.lock().unwrap();
                store
                    .version_page_package(&ver, page)
                    .and_then(|p| p.to_bytes().map_err(|e| e.to_string()))
                    .map_err(|_| not_found())?
            };
            (cache_dir, cache_file, render_bytes)
        }
        None => {
            let cache_dir = root.join("thumbs").join("deckcraft-v2").join(&id);
            let cache_file = qimu_render::epoch_dir(&cache_dir).join(format!("{page}.png"));
            let render_bytes = if cache_file.exists() {
                Vec::new()
            } else {
                let store = st.store.lock().unwrap();
                store.version_fragment_bytes(&ver).map_err(bad)?
            };
            (cache_dir, cache_file, render_bytes)
        }
    };
    if !cache_file.exists() {
        tokio::task::spawn_blocking(move || {
            qimu_render::render_frag_thumbs(&render_bytes, &cache_dir)
        })
            .await
            .map_err(|e| bad(e.to_string()))?
            .map_err(bad)?;
    }
    let bytes = std::fs::read(&cache_file).map_err(|_| not_found())?;
    Ok(Json(json!({ "page": page, "image_base64": b64e(&bytes) })))
}

#[derive(Deserialize)]
pub(crate) struct VerTagReq {
    dim: String,
    value: String,
    strength: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct PageBindingReq {
    from_version_id: String,
    from_slot: i64,
    to_version_id: String,
    to_slot: i64,
    kind: Option<String>,
    /// Cross-unit binds (#105 drawer, plan A) name the target
    /// page entity; its presence routes the request through the
    /// core's controlled cross branch. Absent for same-unit
    /// binds, which keep the original path.
    to_page_id: Option<String>,
    /// #105 binding maintenance fields (user ruling
    /// 2026-12-02): the row's language group （归属） and its
    /// module-internal order. The undo swap's verbatim
    /// restore carries them so a restored row keeps the
    /// group and order it was snapshotted with; ordinary
    /// binds omit both.
    lang: Option<String>,
    sort: Option<i64>,
}

pub(crate) async fn list_page_bindings(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let unit = store.get_unit(&id).map_err(|_| not_found())?;
    if !store.unit_access(&user, &unit).map_err(bad)? {
        return Err(not_found());
    }
    // The related read: rows other units filed against this
    // unit's versions ride along, so the target side of a
    // cross-unit binding shows its labels too. Display only —
    // the core keeps every write scoped to the owning unit.
    let bindings = store.list_related_page_bindings(&id).map_err(bad)?;
    Ok(Json(json!({ "bindings": bindings })))
}

pub(crate) async fn add_page_binding(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<PageBindingReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let mut b = match req.to_page_id.as_deref().filter(|p| !p.is_empty()) {
        // Cross-unit bind (plan A): the core verifies the named
        // page entity sits at the named target slot.
        Some(to_page_id) => store
            .add_cross_page_binding(
                &id,
                &req.from_version_id,
                req.from_slot,
                &req.to_version_id,
                req.to_slot,
                to_page_id,
                &user.display_name,
            )
            .map_err(bad)?,
        None => store
            .add_page_binding(
                &id,
                &req.from_version_id,
                req.from_slot,
                &req.to_version_id,
                req.to_slot,
                req.kind.as_deref().unwrap_or("manual"),
                &user.display_name,
            )
            .map_err(bad)?,
    };
    let mut b = match req.lang.as_deref().filter(|l| !l.is_empty() && *l != b.lang) {
        Some(lang) => store
            .set_page_binding_lang(&id, &b.id, lang)
            .map_err(bad)?,
        None => b,
    };
    if req.lang.is_some() || req.sort.is_some() {
        let landed_id = b.id.clone();
        b = store
            .update_page_binding_meta(
                &id,
                &landed_id,
                req.lang.as_deref(),
                req.sort,
            )
            .map_err(bad)?;
    }
    Ok(Json(json!(b)))
}

#[derive(Deserialize)]
pub(crate) struct PageBindingMetaReq {
    lang: Option<String>,
    sort: Option<i64>,
}

/// #105 binding maintenance (user ruling 2026-12-02):
/// re-bind （换绑 — rewrite the row's language group) and
/// module-internal re-order, in place; absent fields keep
/// their stored values. The page pairing and every page's
/// own language mark stay untouched.
pub(crate) async fn update_page_binding_meta(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, bid)): Path<(String, String)>,
    Json(req): Json<PageBindingMetaReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let b = store
        .update_page_binding_meta(&id, &bid, req.lang.as_deref(), req.sort)
        .map_err(bad)?;
    Ok(Json(json!(b)))
}

pub(crate) async fn delete_page_binding(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, bid)): Path<(String, String)>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    store.delete_page_binding(&id, &bid).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct VersionSetBindReq {
    anchor_version_id: String,
}

/// POST /v1/units/:id/versions/:vid/bind — version-set
/// bind (version-set model, user ruling 2026-12-05
/// 15:56): the named version joins the anchor version's
/// set WHOLE, taking the anchor's number; no page
/// pairing is written. The response is the version as
/// it now stands (its new number on it).
pub(crate) async fn bind_version_into_set(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, vid)): Path<(String, String)>,
    Json(req): Json<VersionSetBindReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let v = store
        .bind_version_into_set(&id, &vid, &req.anchor_version_id)
        .map_err(bad)?;
    Ok(Json(json!({ "version": v })))
}

/// POST /v1/units/:id/versions/:vid/unbind — version-set
/// unbind: the named version leaves its set by taking a
/// fresh module-unique number; the set keeps the old
/// one. The response is the version as it now stands.
pub(crate) async fn unbind_version_from_set(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, vid)): Path<(String, String)>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        store.get_unit(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let v = store
        .unbind_version_from_set(&id, &vid)
        .map_err(bad)?;
    Ok(Json(json!({ "version": v })))
}

/// POST /v1/versions/:id/reorder-member-pages — the
/// #105 rail drag (version-set model): the dragged
/// order persists as the member version's OWN page
/// order (core `Store::reorder_member_pages`), so the
/// set's presentation follows at once. The request body
/// is reorder's (the version's page ids in the new
/// order); the response's version holds the new order.
pub(crate) async fn reorder_member_pages(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ReorderPagesReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        version_unit(&store, &id)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let ver = store
        .reorder_member_pages(&id, &req.page_ids)
        .map_err(bad)?;
    Ok(Json(json!({ "version": ver })))
}

pub(crate) async fn get_version(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let auth_res = auth(&st, &headers);
    let (v, group_id, unit_id) = {
        let store = st.store.lock().unwrap();
        let v = store.get_version(&id).map_err(|_| not_found())?;
        let rend = store.get_rendition(&v.rendition_id).map_err(bad)?;
        let unit = store.get_unit(&rend.unit_id).map_err(bad)?;
        (v, unit.group_id, unit.id)
    };
    if !version_read_allowed(&st, &headers, &auth_res, &id, &group_id, &unit_id, None)? {
        return Err(match auth_res {
            Ok(_) => not_found(),
            Err(e) => e,
        });
    }
    Ok(Json(json!({ "version": v })))
}

#[derive(Deserialize)]
pub(crate) struct ScriptsReq {
    scripts: Vec<String>,
}

/// Edit a version's per-page speaker scripts. Never bumps the version
/// (§3.16); requires publish capability on the unit's group.
pub(crate) async fn put_version_scripts(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ScriptsReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let unit = {
        let store = st.store.lock().unwrap();
        let v = store.get_version(&id).map_err(|_| not_found())?;
        let rend = store.get_rendition(&v.rendition_id).map_err(bad)?;
        store.get_unit(&rend.unit_id).map_err(bad)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    store.set_version_scripts(&id, &req.scripts).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn add_version_tag(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<VerTagReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // Tag writes take publish standing on the version's group
    // (audit M6) — tags steer search and recommendation, they
    // are not free graffiti on other groups' versions.
    let unit = {
        let store = st.store.lock().unwrap();
        let ver = store.get_version(&id).map_err(|_| not_found())?;
        let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
        store.get_unit(&rend.unit_id).map_err(bad)?
    };
    need_cap(&st, &user, &unit.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let t = store
        .add_version_tag(
            &id,
            &req.dim,
            &req.value,
            req.strength.as_deref().unwrap_or("fits"),
            &user.display_name,
        )
        .map_err(bad)?;
    Ok(Json(json!(t)))
}

pub(crate) async fn list_version_tags(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    // Tag reads take visibility of the version's group (audit
    // M6), the same bar as reading the version itself.
    let ver = store.get_version(&id).map_err(|_| not_found())?;
    let rend = store.get_rendition(&ver.rendition_id).map_err(bad)?;
    let unit = store.get_unit(&rend.unit_id).map_err(bad)?;
    if !store.can_see_group(&user, &unit.group_id).map_err(bad)? {
        return Err(not_found());
    }
    Ok(Json(
        json!({ "tags": store.list_version_tags(&id).map_err(bad)? }),
    ))
}

#[derive(Deserialize)]
pub(crate) struct SearchQuery {
    q: String,
}

pub(crate) async fn search(
    State(st): State<St>,
    headers: HeaderMap,
    Query(qp): Query<SearchQuery>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let hits = if user.role == "super" {
        store.search(&qp.q, None).map_err(bad)?
    } else {
        // Search is its own read funnel (DESIGN §1.3): retain
        // by work-face grant (group ∪ share) ∪ the derived
        // version set, so a derived-visible version is
        // findable and nothing beyond either grant leaks.
        let groups = store.visible_groups(&user).map_err(bad)?;
        let vis = store.derived_module_vis(&user).map_err(bad)?;
        let mut all = store.search(&qp.q, None).map_err(bad)?;
        all.retain(|(unit, v)| {
            groups
                .as_ref()
                .map(|g| g.contains(&unit.group_id))
                .unwrap_or(true)
                || store
                    .share_reaches_user(&user, "unit", &unit.id)
                    .unwrap_or(false)
                || vis
                    .versions
                    .get(&unit.id)
                    .map(|s| s.contains(&v.id))
                    .unwrap_or(false)
        });
        all
    };
    let out: Vec<Value> = hits
        .iter()
        .map(|(u, v)| {
            json!({
                "unit": payload_with_names(&store, "unit", &u.id, json!(u)),
                "version": v,
            })
        })
        .collect();
    Ok(Json(json!({ "hits": out })))
}


#[cfg(test)]
mod derived_prune_tests {
    use super::*;

    fn vis_fixture() -> DerivedModuleVis {
        let mut vis = DerivedModuleVis::default();
        vis.versions.insert(
            "u1".to_string(),
            ["v1".to_string(), "v2".to_string()].into_iter().collect(),
        );
        vis.pages.insert("v1".to_string(), None);
        vis.pages.insert(
            "v2".to_string(),
            Some(["pg_b".to_string()].into_iter().collect()),
        );
        vis
    }

    /// G3 payload discipline: a derived-only viewer's unit
    /// payload keeps exactly the derived versions; an
    /// excerpt-limited version keeps only its derived pages
    /// with scripts pruned in step; drafts, the invisible
    /// `latest`/`use_sel`, and bindings naming invisible
    /// versions all fall away.
    #[test]
    fn prune_keeps_only_derived_versions_and_pages() {
        let vis = vis_fixture();
        let mut payload = json!({
            "unit": {"id": "u1"},
            "renditions": [{
                "rendition": {"id": "r1"},
                "versions": [
                    {"id": "v1", "pages": [{"id": "pg_a"}, {"id": "pg_b"}], "scripts": ["s1", "s2"], "page_count": 2},
                    {"id": "v2", "pages": [{"id": "pg_a"}, {"id": "pg_b"}], "scripts": ["s1", "s2"], "page_count": 2},
                    {"id": "v3", "pages": [{"id": "pg_a"}], "scripts": ["s1"], "page_count": 1}
                ],
                "working": {"id": "vdraft"},
                "latest": {"id": "v3", "pages": [{"id": "pg_a"}], "scripts": ["s1"], "page_count": 1},
                "use_sel": "v3",
                "line_order": ["v3", "v2", "v1"]
            }],
            "bound_langs": {"v1": "zh", "v3": "en"},
            "lang_mounts": [{"version_id": "v1"}, {"version_id": "v3"}]
        });
        prune_unit_json(&vis, &mut payload);
        let r = &payload["renditions"][0];
        let ids: Vec<&str> = r["versions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["v1", "v2"]);
        assert_eq!(r["versions"][1]["pages"], json!([{"id": "pg_b"}]));
        assert_eq!(r["versions"][1]["scripts"], json!(["s2"]));
        assert_eq!(r["versions"][1]["page_count"], json!(1));
        assert!(r["working"].is_null());
        assert_eq!(r["latest"]["id"], json!("v1"));
        assert!(r["use_sel"].is_null());
        assert_eq!(r["line_order"], json!(["v2", "v1"]));
        assert_eq!(payload["bound_langs"], json!({"v1": "zh"}));
        assert_eq!(payload["lang_mounts"], json!([{"version_id": "v1"}]));
    }
}
