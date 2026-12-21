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

/// Org-structure maintenance gate (relay-model convergence,
/// audit gap G3; identity model, user ruling 2026-12-20):
/// on the server store, the folder tree and the titles /
/// notes of organization content are the administrator
/// identity's console surface, and that identity manages
/// its own level and below. A super (whose level is the
/// whole organisation) keeps the whole tree; a dept_admin
/// keeps the folders stamped at or below their levels —
/// the same scope the folder-delete doors have answered
/// to since audit G2, now the one scope for the whole
/// maintenance surface (create under, rename, note, move,
/// color, main index, delete). An unstamped folder is
/// organisation-level and super-only; a member holds no
/// administrator identity and keeps nothing here. The
/// permit question itself is core's
/// `actor_can_manage_folder`.
pub(crate) fn need_folder_maintainer(
    store: &Store,
    user: &UserRec,
    folder_id: &str,
) -> Result<(), (StatusCode, Json<Value>)> {
    if store.actor_can_manage_folder(user, folder_id).map_err(bad)? {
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
    if products_create {
        // A child of a products folder answers to the
        // product domain's owner gate on its parent: the
        // child inherits the parent's owner and origin, so
        // creating under another member's folder — or
        // inside the admin catalog — is that owner's (or
        // super's) act, never any signed-in user's.
        if let Some(pid) = req.parent_id.as_deref() {
            if !product_folder_gate(&store, &user, pid)? {
                return Err(forbidden());
            }
        }
    } else {
        // Identity model (2026-12-20): a super creates
        // anywhere; a dept_admin creates under a folder
        // stamped at or below their level, or at the root
        // of their own level's tree (the new folder is
        // stamped with their department below) — never
        // under an organisation-level or peer-subtree
        // folder, which reads the same as a missing parent.
        // A member, and a dept_admin with no department
        // anchor at all, hold no level to create at.
        match req.parent_id.as_deref() {
            Some(pid) => need_folder_maintainer(&store, &user, pid)?,
            None => {
                let anchored = user.role == "super"
                    || (user.role == "dept_admin"
                        && !store.actor_dept_ids(&user).map_err(bad)?.is_empty());
                if !anchored {
                    return Err(forbidden());
                }
            }
        }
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
    // inherited one, so the level scope has something to
    // bite on. Super creations stay organisation-level.
    if user.role == "dept_admin" && f.dept_id.is_none() && f.scope != "products" {
        let dept = match user.dept_id.as_deref() {
            Some(d) if !d.is_empty() => Some(d.to_string()),
            _ => store
                .actor_dept_ids(&user)
                .map_err(bad)?
                .into_iter()
                .next(),
        };
        if let Some(dept) = dept {
            store.set_folder_dept(&f.id, Some(&dept)).map_err(bad)?;
            f.dept_id = Some(dept);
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
        need_folder_maintainer(&store, &user, &id)?;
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

/// POST /v1/showroom/:id/rename — retitle a showroom row in
/// place (the std_title's double-click rename on the deck
/// pages). Relay model (user ruling 2026-12-04): in-place
/// management of org-layer content is the administrator
/// identity's seat, scoped to its own level and below
/// (identity model, user ruling 2026-12-20); an
/// employee's rename runs on their materialized local
/// copy, whose rename addresses the copy's own row
/// through the local face.
pub(crate) async fn rename_showroom(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<RenameReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    // In-place management scope (line ZG, user ruling
    // 2026-12-07; identity model 2026-12-20): a super
    // anywhere; a dept_admin only at or below their own
    // level — for an approved publication, the level it
    // was published to (an org_public row is the super's
    // alone, however close the dept_admin stands to the
    // submitter). The level check is core's
    // can_manage_showroom_in_place. A missing row and an
    // out-of-scope row answer alike (403), so the door
    // leaks no existence.
    if !store
        .can_manage_showroom_in_place(&user, &id)
        .map_err(bad)?
    {
        return Err(forbidden());
    }
    // In-place admin writes leave an audit row, atomically
    // with the write itself.
    store
        .audited_org_mutation(&user, "showroom.rename", || {
            store.rename_showroom(&id, &req.name, req.lang.as_deref())?;
            Ok(((), id.clone(), req.name.clone()))
        })
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// POST /v1/showroom/:id/takedown — take a published
/// deck down for the whole organization (user ruling
/// 2026-12-15, fifth item refined): an approved
/// publication belongs to the administrator standing
/// at its level (identity model 2026-12-20; core's
/// `can_takedown_showroom` — org_public:
/// super only; parent_org: a dept_admin strictly above
/// the submitter; dept tiers: a covering dept_admin;
/// group scope: the group owner / covering dept_admin /
/// super), and the publisher's own delete no longer
/// takes the approved copy down. Everyone else is
/// refused here and their client falls back to the
/// local list removal; already-cached copies stand.
pub(crate) async fn takedown_showroom(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    if !store.can_takedown_showroom(&user, &id).map_err(bad)? {
        return Err(forbidden());
    }
    store
        .audited_org_mutation(&user, "showroom.takedown", || {
            store.takedown_showroom(&id)?;
            Ok(((), id.clone(), String::new()))
        })
        .map_err(bad)?;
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
        need_folder_maintainer(&store, &user, &id)?;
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
        need_folder_maintainer(&store, &user, &id)?;
        // The destination answers to the same level scope
        // (identity model 2026-12-20): a dept_admin may
        // reparent their level's folder only under another
        // folder at or below their level (or to the root of
        // their own tree, where its department stamp keeps
        // it theirs) — never into an organisation-level or
        // peer-subtree folder, which would hand the folder
        // to another level's tree. A super moves anywhere.
        if user.role == "dept_admin" {
            if let Some(pid) = req.parent_id.as_deref() {
                need_folder_maintainer(&store, &user, pid)?;
            }
        }
    }
    store
        .move_folder(&id, req.parent_id.as_deref(), req.before_id.as_deref())
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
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
/// mode "lift" deletes only the folder (child folders and
/// contents move up to the folder's parent); mode "trash"
/// deletes the folder subtree and moves its contents to the
/// trash. The trash mode's permission sweep below reads the
/// canonical contents (modules / module-indexes), and core's
/// `delete_folder` mechanics take the subtree's contents
/// (retire batch 5: modules into the module bin, products
/// behind the trash overlay; an index homed in the subtree
/// refuses the Trash delete whole — kept whole by user
/// ruling 2026-12-21 even now that indexes have their own
/// bin) — sweep and deletion name the same set.
/// Already-binned
/// modules are in neither: the sweep's list excludes them
/// and the delete leaves them binned as they were.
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
        // object's group for canonical modules and module-indexes
        // (the trash door's own rule; an ungrouped canonical row
        // fails closed for a non-super caller, as every other
        // canonical cap check on an empty group does), and
        // ownership-or-super for the showroom items anchored on
        // those module-indexes.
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
            // Canonical folder_id is a plain string (empty =
            // unfiled, never a subtree member).
            let in_subtree = |fid: &str| subtree.iter().any(|x| x.as_str() == fid);
            let mut groups: Vec<String> = Vec::new();
            let mut index_ids: Vec<String> = Vec::new();
            for m in store.list_module_records().map_err(bad)? {
                if in_subtree(&m.folder_id) && !groups.contains(&m.group_id) {
                    groups.push(m.group_id.clone());
                }
            }
            for x in store.list_module_indexes().map_err(bad)? {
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
                    .canon_index_id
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
        need_folder_maintainer(&store, &user, &id)?;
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
    let store = st.store.lock().unwrap();
    need_folder_maintainer(&store, &user, &id)?;
    if let Some(xid) = req.index_id.as_deref() {
        // Canonical indexes only (retire batch 4): a legacy
        // index id no longer resolves here and answers 404,
        // exactly like an unknown id.
        let idx = store
            .get_module_index(xid)
            .map_err(bad)?
            .ok_or_else(not_found)?;
        if idx.folder_id.as_str() != id.as_str() {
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
