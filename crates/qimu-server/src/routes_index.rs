use super::*;

// ---------------- indexes ----------------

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

pub(crate) async fn list_indexes(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    // Member consumption follows the org face (G2,
    // DESIGN §1.4): work-face grants still list, and a
    // member with no grant sees an index only once it is
    // tagged and its scope reaches them — the tag is the
    // publish act. Super keeps the unfiltered list.
    let indexes = if user.role == "super" {
        store.list_indexes(None).map_err(bad)?
    } else {
        store
            .list_indexes(None)
            .map_err(bad)?
            .into_iter()
            .filter(|x| store.index_org_visible(&user, x).unwrap_or(false))
            .collect::<Vec<_>>()
    };
    let indexes: Vec<Value> = indexes
        .iter()
        .map(|x| payload_with_names(&store, "index", &x.id, json!(x)))
        .collect();
    Ok(Json(json!({ "indexes": indexes })))
}

#[derive(Deserialize)]
pub(crate) struct EntryReq {
    unit_id: String,
    rendition_id: String,
    /// Entry policy in the model's wire shape
    /// (`"follow_latest"` | `{"locked": {"version_id": …}}`),
    /// with the lock's display number and excerpt slots.
    /// All three are optional: an entry that names no policy
    /// keeps the historical follow-latest default. (This
    /// endpoint used to drop them unconditionally — the
    /// import-pin fix, user ruling 2026-12-02: an index the
    /// import channel builds pins the version each page
    /// resolved to at import time, and the pinned entries
    /// the #20 overview paste sends were silently rewritten
    /// to follow-latest here, exactly as in the client's
    /// local dispatch twin of this endpoint.)
    #[serde(default)]
    policy: Option<serde_json::Value>,
    #[serde(default)]
    locked_semver: Option<String>,
    #[serde(default)]
    excerpt_slots: Option<Vec<String>>,
    /// The entry's language-line stamp, when the caller
    /// carries one; absent entries are stamped at ingestion
    /// from the version they are created against
    /// (`Store::stamp_entry_lang` via create_index /
    /// create_commit).
    #[serde(default)]
    lang: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct IndexReq {
    name: String,
    folder_id: Option<String>,
    group_id: String,
    scope: Option<String>,
    // Protocol field discipline (see the note in main.rs):
    // an index is born valid empty and filled by later
    // commits, so an absent entry list honestly means
    // "no entries yet" and may default. Identity fields
    // (name / group_id) stay required.
    #[serde(default)]
    entries: Vec<EntryReq>,
}

pub(crate) fn entry_req_to_entry(e: &EntryReq) -> IndexEntry {
    let policy = e
        .policy
        .clone()
        .and_then(|p| serde_json::from_value::<EntryPolicy>(p).ok())
        .unwrap_or(EntryPolicy::FollowLatest);
    IndexEntry {
        unit_id: Id(e.unit_id.clone()),
        rendition_id: Id(e.rendition_id.clone()),
        lang: e.lang.clone().unwrap_or_default(),
        policy,
        locked_semver: e.locked_semver.clone(),
        excerpt_slots: e.excerpt_slots.clone(),
        provisional: None,
    }
}

pub(crate) async fn create_index(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<IndexReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    need_cap(&st, &user, &req.group_id, "publish")?;
    let entries: Vec<IndexEntry> = req.entries.iter().map(entry_req_to_entry).collect();
    // Referenced content must be visible to the caller (audit
    // H4): publish standing on the target group does not license
    // embedding another group's private blocks.
    validate_entries_visible(&st, &user, &entries)?;
    let store = st.store.lock().unwrap();
    let idx = store
        .create_index(
            &req.name,
            req.folder_id.as_deref(),
            &req.group_id,
            &user.display_name,
            req.scope.as_deref().unwrap_or("company"),
            entries,
        )
        .map_err(bad)?;
    Ok(Json(payload_with_names(
        &store,
        "index",
        &idx.id,
        json!(idx),
    )))
}

#[derive(Deserialize)]
pub(crate) struct BranchQuery {
    branch: Option<String>,
}

pub(crate) fn resolved_entries(st: &St, commit: &CommitRec) -> Vec<Value> {
    resolved_entries_for(st, &commit.entries)
}

pub(crate) fn resolved_entries_for(st: &St, entries: &[IndexEntry]) -> Vec<Value> {
    resolved_entries_impl(st, entries, None)
}

/// One commit's entries resolved as of the commit's own
/// creation time — the historical snapshot wall's data
/// (snapshot design §1.3/§3). Same JSON shape as
/// `resolved_entries`; only the resolution clock differs.
pub(crate) fn resolved_entries_at(st: &St, commit: &CommitRec) -> Vec<Value> {
    resolved_entries_impl_at(st, &commit.entries, commit.created_ms, None)
}

/// The snapshot face's language presentation (user
/// ruling 2026-12-04 01:01): the as-of rows with each
/// entry's anchor version presented by its block
/// counterpart in `target` — same number, else nearest,
/// else the `top` language's pick (core
/// `snapshot_lang_counterpart` carries the pick; this
/// layer only rewrites the row's presented version,
/// form and language, and flags the row
/// `lang_presented` (`lang_missing` too when the pick
/// fell back to the top language). Presentation only:
/// the commit's
/// stored entries are never rewritten.
pub(crate) fn resolved_entries_at_lang(
    st: &St,
    commit: &CommitRec,
    target: &str,
    top: &str,
) -> Vec<Value> {
    resolved_entries_impl_at(
        st,
        &commit.entries,
        commit.created_ms,
        Some((target, top)),
    )
}

pub(crate) fn resolved_entries_impl_at(
    st: &St,
    entries: &[IndexEntry],
    as_of_ms: i64,
    lang_pick: Option<(&str, &str)>,
) -> Vec<Value> {
    let store = st.store.lock().unwrap();
    entries
        .iter()
        .map(|e| {
            let unit = store.get_unit(&e.unit_id.0).ok();
            let rend = store.get_rendition(&e.rendition_id.0).ok();
            let mut resolved = store.resolve_entry_version_at(e, as_of_ms).ok().flatten();
            let locked_id = match &e.policy {
                EntryPolicy::Locked { version_id } => Some(version_id.0.clone()),
                _ => None,
            };
            let mut substituted = match (&locked_id, &resolved) {
                (Some(lid), Some(v)) => &v.id != lid,
                _ => false,
            };
            let mut form = rend.as_ref().map(|r| r.form.clone());
            let mut lang = rend.as_ref().map(|r| r.lang.clone());
            let mut lang_presented = false;
            let mut lang_missing = false;
            // The pick runs inside the anchor borrow's
            // scope and returns owned data; the rewrite
            // applies after the borrow ends.
            let pick = match (&resolved, lang_pick) {
                (Some(anchor), Some((target, top))) => {
                    store.snapshot_lang_counterpart(&anchor.id, target, top)
                }
                _ => None,
            };
            if let Some((v, f, l, fell_back)) = pick {
                let differs = resolved
                    .as_ref()
                    .map(|a| a.id != v.id)
                    .unwrap_or(false);
                if differs {
                    form = Some(f);
                    lang = Some(l);
                    substituted = false;
                    resolved = Some(v);
                }
                if fell_back {
                    // The block holds nothing in the
                    // target language: what presents is
                    // the first-priority language's
                    // content, and the row says so — the
                    // face marks it with the standing
                    // missing-translation chip (user
                    // correction 2026-12-04 01:09). The
                    // fallback can land on the anchor
                    // itself (it already stands in the
                    // top language); the mark rides
                    // either way.
                    lang_missing = true;
                }
                if fell_back || differs {
                    lang_presented = true;
                }
            }
            // unit_name presentation language: the row's own
            // presented rendition language — the `lang` local
            // after the snapshot language pick rewrote it.
            let unit_name = presented_unit_name(&store, &unit, lang.as_deref());
            // The as-of version line of the presented
            // version's own rendition (the #20.1.6 quick
            // strip's data): the versions that stood as
            // published content at the commit's moment,
            // plus the presented version itself — never
            // the rendition's current line, so a version
            // born after the commit cannot leak into a
            // historical card. Empty when the entry
            // resolves to nothing.
            let line = match &resolved {
                Some(v) => store
                    .version_line_at(&v.rendition_id, as_of_ms, Some(&v.id))
                    .unwrap_or_default(),
                None => Vec::new(),
            };
            let mut row = json!({
                "entry": e,
                "unit_name": unit_name,
                "form": form,
                "lang": lang,
                "resolved": resolved,
                "substituted": substituted,
                "line": line,
            });
            if lang_presented {
                row["lang_presented"] = Value::Bool(true);
            }
            if lang_missing {
                row["lang_missing"] = Value::Bool(true);
            }
            row
        })
        .collect()
}

/// The showroom face of a commit's entries: the item's publish
/// pins win over follow-latest, so what displays is the formal
/// version the push confirmed — never a later drift of the
/// source index's blocks. The index-layer faces keep using
/// `resolved_entries` / `resolved_entries_for` and follow as
/// before.
pub(crate) fn resolved_entries_showroom(st: &St, item: &ShowroomRec, commit: &CommitRec) -> Vec<Value> {
    let pins = {
        let store = st.store.lock().unwrap();
        store.showroom_pins(&item.id).unwrap_or_default()
    };
    resolved_entries_impl(st, &commit.entries, Some(&pins))
}

/// The showroom LIST face's language presentation (wall
/// language-follow fix point 3; user ruling 2026-12-04
/// 09:10): `resolved_entries_showroom` with a presentation
/// language laid over the pinned rows, so wall covers
/// follow the global content-language preference instead
/// of standing frozen on each entry's own language line.
/// The model split mirrors the deck detail face exactly —
/// a live item's rows resolve through the published model
/// (core `lang_switch_resolve_published`: same number,
/// else nearest, else the priority-first language), a
/// not-yet-live item's rows through the working-face
/// resolver (`lang_switch_resolve`). Presentation only,
/// derived at assembly time like the detail faces': the
/// publish pins and the stored entries are never
/// rewritten, and every other caller keeps the unpresented
/// assembly above — the index/guest faces' behavior is
/// unchanged. A row the presentation moved onto another
/// version carries that version as `resolved` (with its
/// rendition's form/lang and the unit name in the
/// presented language, and `substituted` cleared — the
/// presented version is no deletion stand-in); a row whose
/// block holds nothing in the target language keeps its
/// pinned version and gains `lang_fell_back: true`, and a
/// bound row that landed on the priority-first language
/// instead of the target carries the same flag — the wall
/// face marks both with the standing missing-translation
/// mark (user rulings 2026-12-04 01:09 and 09:10: wall
/// fallbacks carry the mark, unified with the detail
/// faces). The flag is sparse: absent means no fallback.
pub(crate) fn resolved_entries_showroom_present(
    st: &St,
    item: &ShowroomRec,
    commit: &CommitRec,
    present: (&str, &str),
) -> Vec<Value> {
    let pins = {
        let store = st.store.lock().unwrap();
        store.showroom_pins(&item.id).unwrap_or_default()
    };
    let mut rows = resolved_entries_impl(st, &commit.entries, Some(&pins));
    present_showroom_rows(st, &commit.entries, &mut rows, present, item.state == "live");
    rows
}

/// The presentation rewrite behind
/// `resolved_entries_showroom_present`: one batch
/// resolution over the commit's entries (the resolvers
/// are batch-shaped, exactly as the detail faces call
/// them), then each outcome rewrites its row in place.
/// Entries whose pinned resolution produced no anchor
/// version, and excerpts that resolve to no page of their
/// anchor, keep their rows untouched — there is nothing
/// to present from.
fn present_showroom_rows(
    st: &St,
    entries: &[IndexEntry],
    rows: &mut [Value],
    present: (&str, &str),
    published: bool,
) {
    let (target, top) = present;
    if target.is_empty() {
        return;
    }
    let store = st.store.lock().unwrap();
    let mut items: Vec<LangSwitchItem> = Vec::new();
    let mut item_rows: Vec<usize> = Vec::new();
    for (pos, e) in entries.iter().enumerate() {
        let Some(anchor_id) = rows
            .get(pos)
            .and_then(|r| r.get("resolved"))
            .and_then(|v| v.get("id"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Ok(anchor) = store.get_version(anchor_id) else {
            continue;
        };
        // The switch item names the entry's pages the same
        // way the detail face's switch source does: an
        // excerpt entry switches by its excerpted pages
        // (tokens resolved against the anchor), a plain
        // entry by the version's full page list.
        let pages = match &e.excerpt_slots {
            Some(tokens) if !tokens.is_empty() => {
                let ids: Vec<String> = excerpt_positions(&anchor, tokens)
                    .iter()
                    .map(|&i| anchor.pages[i].id.clone())
                    .filter(|s| !s.is_empty())
                    .collect();
                if ids.is_empty() {
                    continue;
                }
                Some(ids)
            }
            _ => None,
        };
        items.push(LangSwitchItem {
            version_id: anchor_id.to_string(),
            pages,
            follow_latest: matches!(e.policy, EntryPolicy::FollowLatest),
        });
        item_rows.push(pos);
    }
    if items.is_empty() {
        return;
    }
    let outcome = if published {
        store.lang_switch_resolve_published(&items, target, top)
    } else {
        store.lang_switch_resolve(&items, target)
    };
    for (k, res) in outcome.entries.iter().enumerate() {
        let row = &mut rows[item_rows[k]];
        match res.state.as_str() {
            "bound" => {
                let Some(home) = &res.home else { continue };
                let Ok(v) = store.get_version(&home.version_id) else {
                    continue;
                };
                let rend = store.get_rendition(&v.rendition_id).ok();
                let unit = store.get_unit(&home.unit_id).ok();
                let lang = rend.as_ref().map(|r| r.lang.clone());
                row["unit_name"] = json!(presented_unit_name(&store, &unit, lang.as_deref()));
                row["form"] = json!(rend.as_ref().map(|r| r.form.clone()));
                row["lang"] = json!(lang);
                row["resolved"] = json!(v);
                row["substituted"] = Value::Bool(false);
                // A bound row wearing a language other
                // than the target is the published
                // model's substitute pick — the
                // priority-first language stood in (the
                // detail face marks exactly this case,
                // user ruling 2026-12-04 01:09).
                let landed = res.entry.as_ref().map(|e| e.lang.as_str()).unwrap_or("");
                if !landed.is_empty() && landed != target {
                    row["lang_fell_back"] = Value::Bool(true);
                }
            }
            "missing" => {
                // Nothing in the target language anywhere:
                // the pinned version stands in, marked.
                row["lang_fell_back"] = Value::Bool(true);
            }
            _ => {}
        }
    }
}

pub(crate) fn resolved_entries_impl(st: &St, entries: &[IndexEntry], pins: Option<&[String]>) -> Vec<Value> {
    let store = st.store.lock().unwrap();
    entries
        .iter()
        .enumerate()
        .map(|(pos, e)| {
            let unit = store.get_unit(&e.unit_id.0).ok();
            let rend = store.get_rendition(&e.rendition_id.0).ok();
            let resolved = match pins {
                Some(p) => store
                    .resolve_showroom_entry(e, p.get(pos).map(|s| s.as_str()))
                    .ok()
                    .flatten(),
                None => store.resolve_entry_version(e).ok().flatten(),
            };
            let locked_id = match &e.policy {
                EntryPolicy::Locked { version_id } => Some(version_id.0.clone()),
                _ => None,
            };
            let substituted = match (&locked_id, &resolved) {
                (Some(lid), Some(v)) => &v.id != lid,
                _ => false,
            };
            // unit_name presentation language: the entry's
            // rendition language (`rend.lang`) — the showroom
            // pins above change the resolved version only,
            // never the rendition or its language line.
            let unit_name =
                presented_unit_name(&store, &unit, rend.as_ref().map(|r| r.lang.as_str()));
            json!({
                "entry": e,
                "unit_name": unit_name,
                "form": rend.as_ref().map(|r| r.form.clone()),
                "lang": rend.as_ref().map(|r| r.lang.clone()),
                "resolved": resolved,
                "substituted": substituted,
            })
        })
        .collect()
}

pub(crate) fn showroom_commit(st: &St, item: &ShowroomRec) -> Option<CommitRec> {
    let store = st.store.lock().unwrap();
    let commit_id = match &item.commit_id {
        Some(id) => Some(id.clone()),
        None => item
            .source_index_id
            .as_ref()
            .and_then(|id| store.branch_head(id, "main").ok().flatten()),
    }?;
    store.get_commit(&commit_id).ok()
}

pub(crate) fn latest_published_tag(
    store: &Store,
    index_id: &str,
    branch: &str,
) -> SResult<Option<IndexTagRec>> {
    let mut tags = store
        .list_tags(index_id)?
        .into_iter()
        .filter(|tag| tag.branch == branch)
        .collect::<Vec<_>>();
    tags.sort_by(|a, b| {
        SemVer::parse(&b.name)
            .ok()
            .cmp(&SemVer::parse(&a.name).ok())
    });
    Ok(tags.into_iter().next())
}

pub(crate) async fn get_index(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<BranchQuery>,
) -> Api<Value> {
    let branch = q.branch.unwrap_or_else(|| "main".to_string());
    let (index, branches, tags, head, guest_item) = match auth(&st, &headers) {
        Ok(user) => {
            let store = st.store.lock().unwrap();
            let index = store.get_index(&id).map_err(|_| not_found())?;
            if !store.index_org_visible(&user, &index).map_err(bad)? {
                return Err(not_found());
            }
            let branches = store.list_branches(&id).map_err(bad)?;
            let tags = store.list_tags(&id).map_err(bad)?;
            let head = match store.branch_head(&id, &branch).map_err(bad)? {
                Some(cid) => Some(store.get_commit(&cid).map_err(bad)?),
                None => None,
            };
            (index, branches, tags, head, None)
        }
        Err(e) => {
            // Guest entry funnel (org-model G2): a guest session
            // may resolve an index only as the source chain of a
            // live org_public showroom item, and only at the item's
            // pinned commit — branches, tags and the moving head
            // stay named-session territory. This is what lets
            // anonymous plaza cards resolve covers and pages.
            if !has_guest_session(&st, &headers) {
                return Err(e);
            }
            let store = st.store.lock().unwrap();
            let item = store
                .guest_source_item(&id)
                .map_err(bad)?
                .ok_or_else(|| not_found())?;
            let index = store.get_index(&id).map_err(|_| not_found())?;
            let head = store.guest_item_commit(&item).map_err(bad)?;
            (index, Vec::new(), Vec::new(), head, Some(item))
        }
    };
    // A guest resolves the index only as a showroom item's
    // source chain, so the guest face resolves with the item's
    // publish pins; named sessions keep the index-layer face.
    let entries = match (&head, &guest_item) {
        (Some(c), Some(item)) => Some(resolved_entries_showroom(&st, item, c)),
        (Some(c), None) => Some(resolved_entries(&st, c)),
        _ => None,
    };
    let index_value = {
        let store = st.store.lock().unwrap();
        payload_with_names(&store, "index", &index.id, json!(&index))
    };
    Ok(Json(json!({
        "index": index_value,
        "branches": branches,
        "tags": tags,
        "head": head,
        "resolved_entries": entries,
    })))
}

pub(crate) async fn index_push_preview(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<BranchQuery>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let branch = q.branch.unwrap_or_else(|| "main".to_string());
    if branch != "main" {
        return Err(bad("只能推送主分支的发布版本"));
    }
    let store = st.store.lock().unwrap();
    let index = store.get_index(&id).map_err(|_| not_found())?;
    if !store.can_see_group(&user, &index.group_id).map_err(bad)? {
        return Err(not_found());
    }
    let published = latest_published_tag(&store, &id, &branch).map_err(bad)?;
    let current = published
        .as_ref()
        .and_then(|tag| store.get_commit(&tag.commit_id).ok());
    let previous = store
        .list_showroom(Some("live"))
        .map_err(bad)?
        .into_iter()
        .find(|item| item.source_index_id.as_deref() == Some(id.as_str()));
    drop(store);
    let current_entries = current
        .as_ref()
        .map(|commit| resolved_entries(&st, commit))
        .unwrap_or_default();
    let previous_entries = previous
        .as_ref()
        .and_then(|item| {
            showroom_commit(&st, item).map(|commit| resolved_entries_showroom(&st, item, &commit))
        })
        .unwrap_or_default();
    Ok(Json(json!({
        "published_version": published.as_ref().map(|tag| tag.name.clone()),
        "published_tag_id": published.as_ref().map(|tag| tag.id.clone()),
        "current_entries": current_entries,
        "previous_entries": previous_entries,
    })))
}

pub(crate) async fn list_commits(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<BranchQuery>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let branch = q.branch.unwrap_or_else(|| "main".to_string());
    let store = st.store.lock().unwrap();
    // Commit history takes the same visibility bar as the index
    // itself (audit M5) — entries, authors and messages of an
    // invisible group's index do not leak through this door.
    let index = store.get_index(&id).map_err(|_| not_found())?;
    if !store.can_see_group(&user, &index.group_id).map_err(bad)? {
        return Err(not_found());
    }
    Ok(Json(json!({
        "commits": store.list_commits(&id, &branch).map_err(bad)?
    })))
}

#[derive(Deserialize)]
pub(crate) struct SnapshotQuery {
    commit: String,
    /// Optional language presentation for the snapshot
    /// face (user ruling 2026-12-04 01:01): when present,
    /// each entry's as-of anchor version is presented by
    /// its block counterpart in this language (same
    /// number, else nearest; the block holding no version
    /// in it falls back to the `top` language's pick).
    /// Absent = the historical rows exactly as resolved.
    #[serde(default)]
    lang: Option<String>,
    /// The caller's first-priority language, the
    /// snapshot presentation's fallback pick.
    #[serde(default)]
    top: Option<String>,
}

/// The historical snapshot of one commit (snapshot design
/// §3): the commit record plus its entries resolved as of
/// the commit's own creation time. The same core resolution
/// runs on whichever store holds the index — this handler
/// is only the data-location face for server-held indexes;
/// the client's local dispatch answers the identical shape
/// for local ones. Visibility bar matches list_commits.
pub(crate) async fn index_snapshot(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<SnapshotQuery>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let commit = {
        let store = st.store.lock().unwrap();
        let index = store.get_index(&id).map_err(|_| not_found())?;
        if !store.can_see_group(&user, &index.group_id).map_err(bad)? {
            return Err(not_found());
        }
        let commit = store.get_commit(&q.commit).map_err(|_| not_found())?;
        if commit.index_id != id {
            return Err(not_found());
        }
        commit
    };
    let rows = match q.lang.as_deref().filter(|l| !l.is_empty()) {
        Some(lang) => resolved_entries_at_lang(
            &st,
            &commit,
            lang,
            q.top.as_deref().unwrap_or_default(),
        ),
        None => resolved_entries_at(&st, &commit),
    };
    Ok(Json(json!({
        "commit": commit,
        "resolved_entries": rows,
    })))
}

#[derive(Deserialize)]
pub(crate) struct CommitReq {
    branch: Option<String>,
    // A commit message is auxiliary metadata — an absent
    // one honestly means an empty message (protocol field
    // discipline, main.rs). `entries` is the commit's
    // payload and stays required: defaulting it would turn
    // a malformed request into silently committing an
    // empty index state.
    #[serde(default)]
    message: String,
    entries: Vec<IndexEntry>,
}

pub(crate) async fn post_commit(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<CommitReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let index = {
        let store = st.store.lock().unwrap();
        store.get_index(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &index.group_id, "publish")?;
    // Same reference rule as create_index (audit H4).
    validate_entries_visible(&st, &user, &req.entries)?;
    let store = st.store.lock().unwrap();
    let c = store
        .create_commit(
            &id,
            req.branch.as_deref().unwrap_or("main"),
            &user.display_name,
            &req.message,
            req.entries,
        )
        .map_err(bad)?;
    Ok(Json(json!(c)))
}

#[derive(Deserialize)]
pub(crate) struct BranchReq {
    name: String,
    from: Option<String>,
    from_commit: Option<String>,
}

pub(crate) async fn create_branch(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<BranchReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let index = {
        let store = st.store.lock().unwrap();
        store.get_index(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &index.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    store
        .create_branch_at(
            &id,
            &req.name,
            req.from.as_deref().unwrap_or("main"),
            req.from_commit.as_deref(),
            &user.display_name,
        )
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct MergeReq {
    from: String,
    into: Option<String>,
    resolutions: Option<std::collections::HashMap<String, qimu_core::store::MergeResolution>>,
}

pub(crate) async fn merge_preview(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MergeReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let index = {
        let store = st.store.lock().unwrap();
        store.get_index(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &index.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let p = store
        .preview_merge(&id, &req.from, req.into.as_deref().unwrap_or("main"))
        .map_err(bad)?;
    Ok(Json(json!(p)))
}

pub(crate) async fn merge_execute(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MergeReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let index = {
        let store = st.store.lock().unwrap();
        store.get_index(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &index.group_id, "publish")?;
    let resolutions = req.resolutions.unwrap_or_default();
    let manual_entries: Vec<IndexEntry> = resolutions
        .values()
        .filter_map(|r| match r {
            qimu_core::store::MergeResolution::Entry(entry) => Some(entry.clone()),
            qimu_core::store::MergeResolution::Side(_) => None,
        })
        .collect();
    if !manual_entries.is_empty() {
        validate_entries_visible(&st, &user, &manual_entries)?;
    }
    let store = st.store.lock().unwrap();
    let c = store
        .execute_merge_resolved(
            &id,
            &req.from,
            req.into.as_deref().unwrap_or("main"),
            &user.display_name,
            &resolutions,
        )
        .map_err(bad)?;
    Ok(Json(json!({ "commit": c })))
}

/// Batch merge (§3.3): a queue of source branches merged one after
/// another into `into`, like Git's serial merge queue. `from` is kept
/// in queue order — the order is the semantics, not a set.
#[derive(Deserialize)]
pub(crate) struct MergeBatchReq {
    from: Vec<String>,
    into: Option<String>,
    /// Per-source-branch resolutions: `{ "<branch>": { "<entry key>": res } }`,
    /// so two branches conflicting on the same entry are adjudicated
    /// independently.
    resolutions: Option<
        std::collections::HashMap<
            String,
            std::collections::HashMap<String, qimu_core::store::MergeResolution>,
        >,
    >,
}

pub(crate) async fn merge_batch_preview(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MergeBatchReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let index = {
        let store = st.store.lock().unwrap();
        store.get_index(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &index.group_id, "publish")?;
    if req.from.is_empty() {
        return Err(bad("合并队列为空".to_string()));
    }
    let store = st.store.lock().unwrap();
    let p = store
        .preview_merge_batch(&id, &req.from, req.into.as_deref().unwrap_or("main"))
        .map_err(bad)?;
    Ok(Json(json!(p)))
}

pub(crate) async fn merge_batch_execute(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MergeBatchReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let index = {
        let store = st.store.lock().unwrap();
        store.get_index(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &index.group_id, "publish")?;
    if req.from.is_empty() {
        return Err(bad("合并队列为空".to_string()));
    }
    let resolutions = req.resolutions.unwrap_or_default();
    let manual_entries: Vec<IndexEntry> = resolutions
        .values()
        .flat_map(|m| m.values())
        .filter_map(|r| match r {
            qimu_core::store::MergeResolution::Entry(entry) => Some(entry.clone()),
            qimu_core::store::MergeResolution::Side(_) => None,
        })
        .collect();
    if !manual_entries.is_empty() {
        validate_entries_visible(&st, &user, &manual_entries)?;
    }
    let store = st.store.lock().unwrap();
    let out = store
        .execute_merge_batch(
            &id,
            &req.from,
            req.into.as_deref().unwrap_or("main"),
            &user.display_name,
            &resolutions,
        )
        .map_err(bad)?;
    Ok(Json(json!(out)))
}

#[derive(Deserialize)]
pub(crate) struct TagReq {
    branch: Option<String>,
    name: String,
}pub(crate) async fn create_tag(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<TagReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let index = {
        let store = st.store.lock().unwrap();
        store.get_index(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &index.group_id, "publish")?;
    let store = st.store.lock().unwrap();
    let t = store
        .create_tag(&id, req.branch.as_deref().unwrap_or("main"), &req.name)
        .map_err(bad)?;
    Ok(Json(json!(t)))
}

#[derive(Deserialize)]
pub(crate) struct LifecycleReq {
    lifecycle: String,
}

pub(crate) async fn set_lifecycle(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<LifecycleReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let index = {
        let store = st.store.lock().unwrap();
        store.get_index(&id).map_err(|_| not_found())?
    };
    need_cap(&st, &user, &index.group_id, "manage")?;
    let store = st.store.lock().unwrap();
    store
        .set_index_lifecycle(&id, &req.lifecycle)
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct IndexGraphQuery {
    index_id: Option<String>,
}

pub(crate) async fn index_graphs(
    State(st): State<St>,
    headers: HeaderMap,
    Query(query): Query<IndexGraphQuery>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let visible = visible_set(&st, &user)?;
    let store = st.store.lock().unwrap();
    let mut graphs = std::collections::BTreeMap::new();
    if let Some(id) = query.index_id {
        let index = store.get_index(&id).map_err(|_| not_found())?;
        if !store.can_see_group(&user, &index.group_id).map_err(bad)? {
            return Err(not_found());
        }
        graphs.insert(id.clone(), store.index_graph(&id).map_err(bad)?);
    } else {
        for index in store.list_indexes(visible.as_ref()).map_err(bad)? {
            let graph = store.index_graph(&index.id).map_err(bad)?;
            graphs.insert(index.id, graph);
        }
    }
    Ok(Json(json!({ "graphs": graphs })))
}

#[derive(Deserialize)]
pub(crate) struct MoveIndexReq {
    folder_id: Option<String>,
}

pub(crate) async fn move_index_to_folder(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<MoveIndexReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let index = st
        .store
        .lock()
        .unwrap()
        .get_index(&id)
        .map_err(|_| not_found())?;
    need_cap(&st, &user, &index.group_id, "manage")?;
    st.store
        .lock()
        .unwrap()
        .move_index_to_folder(&id, req.folder_id.as_deref())
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------- export engine ----------------

/// Resolve entries to pages and assemble a deck with an embedded
/// manifest. Returns (deck bytes, manifest, page count).
pub(crate) fn build_export(
    st: &St,
    user: Option<&UserRec>,
    entries: &[IndexEntry],
    source: Option<SourceRef>,
    kind: &str,
    include_notes: bool,
) -> Result<(Vec<u8>, Manifest, i64), (StatusCode, Json<Value>)> {
    build_export_asof(st, user, entries, source, kind, include_notes, None)
}

/// The snapshot wall's export funnel: identical to
/// `build_export`, but every entry resolves as of `as_of_ms`
/// (the source commit's creation time), so the assembled
/// deck is the deck of that moment.
pub(crate) fn build_export_asof(
    st: &St,
    user: Option<&UserRec>,
    entries: &[IndexEntry],
    source: Option<SourceRef>,
    kind: &str,
    include_notes: bool,
    as_of: Option<i64>,
) -> Result<(Vec<u8>, Manifest, i64), (StatusCode, Json<Value>)> {
    // Lock segmentation (server lock audit, 2026-12-03):
    // this funnel used to hold the store lock across the
    // WHOLE build — entry resolution, file-store reads,
    // assembly, derivatives, pruning, personalization,
    // serialization and the structural gate — the longest
    // single hold in the server, with every other request
    // (auth checks included) queued behind it. The build
    // now runs in three segments: a short snapshot lock
    // materializes everything the assembly needs (page
    // packages are clones by construction, the derivative
    // registry resolves into a plan, the personalization
    // profiles are read out), the assembly itself runs
    // with NO lock held, and registration stays where it
    // always was — the callers' own short lock after this
    // returns (file_put + insert_export). The snapshot is
    // the view the old code assembled from: it read the
    // same rows under the same lock at the same moment,
    // so a concurrent edit mid-assembly lands in neither
    // build — the exported deck is the snapshot's deck,
    // exactly as before.
    let (pkgs, bindings, binding_scripts, derivative_plan, company_profile, user_profile) = {
        let store = st.store.lock().unwrap();
        let mut pkgs: Vec<Package> = Vec::new();
        let mut bindings: Vec<Binding> = Vec::new();
        let mut binding_scripts: Vec<Vec<String>> = Vec::new();
        for e in entries {
            let version = (match as_of {
                Some(t) => store.resolve_entry_version_at(e, t),
                None => store.resolve_entry_version(e),
            })
            .map_err(bad)?
            .ok_or_else(|| bad("有条目无法解析到版本（内容块尚无已发布版本）"))?;
            let singles = store.version_page_packages(&version).map_err(bad)?;
            let chosen: Vec<usize> = match &e.excerpt_slots {
                Some(slots) => qimu_core::store::excerpt_positions(&version, slots),
                None => (0..singles.len()).collect(),
            };
            let mut fps = Vec::new();
            let mut scripts = Vec::new();
            for i in &chosen {
                if let Some(p) = version.pages.get(*i) {
                    fps.push(p.fp.clone());
                }
                scripts.push(version.scripts.get(*i).cloned().unwrap_or_default());
                pkgs.push(singles[*i].clone());
            }
            binding_scripts.push(scripts);
            bindings.push(Binding {
                unit_id: e.unit_id.0.clone(),
                rendition_id: e.rendition_id.0.clone(),
                version_id: version.id.clone(),
                version_semver: version.semver.clone(),
                page_fps: fps,
            });
        }
        if pkgs.is_empty() {
            return Err(bad("没有可导出的页面"));
        }
        // The derivative registry, resolved against the
        // snapshotted packages while the store is still
        // held; the swap itself replays from the plan in
        // the assembly segment.
        let derivative_plan = store.media_derivative_plan(&pkgs).map_err(bad)?;
        // The personalization segment's two store reads,
        // folded into the snapshot so the assembly never
        // reaches back for the lock (a mid-assembly profile
        // edit is next export's data, not this one's). The
        // personal profile is read under exactly the
        // condition the assembly consults it: a named
        // exporter on a non-company export.
        let company_profile = store.company_profile().map_err(bad)?;
        let user_profile = match user {
            Some(u) if kind != "company" => store.profile(&u.id).map_err(bad)?,
            _ => Vec::new(),
        };
        (
            pkgs,
            bindings,
            binding_scripts,
            derivative_plan,
            company_profile,
            user_profile,
        )
    };
    finish_export(
        user,
        pkgs,
        bindings,
        binding_scripts,
        derivative_plan,
        company_profile,
        user_profile,
        source,
        kind,
        include_notes,
    )
}

/// The assembly segment every export snapshot feeds (legacy
/// entries and canonical entries alike): assemble the page
/// packages, swap in registered media derivatives, prune
/// unused layouts, write speaker scripts back when asked,
/// resolve personalization, embed the manifest and run the
/// structural export gate. Runs with no store lock held (the
/// snapshot segments materialize everything it needs).
fn finish_export(
    user: Option<&UserRec>,
    pkgs: Vec<Package>,
    bindings: Vec<Binding>,
    binding_scripts: Vec<Vec<String>>,
    derivative_plan: qimu_core::store_media::MediaDerivativePlan,
    company_profile: Vec<(String, String)>,
    user_profile: Vec<(String, String)>,
    source: Option<SourceRef>,
    kind: &str,
    include_notes: bool,
) -> Result<(Vec<u8>, Manifest, i64), (StatusCode, Json<Value>)> {
    let page_count = pkgs.len() as i64;
    let mut assembled = qimu_core::assemble::assemble(&pkgs).map_err(bad)?;
    // Media compression (derivative line): registered
    // derivatives replace their originals in the assembled
    // copy only; the library is untouched, and the export
    // gate below still runs on the result.
    qimu_core::store_media::apply_media_derivative_plan(&mut assembled, &derivative_plan);
    // Layout pruning (user ruling 2026-12-02): only the slide
    // layouts the exported slides actually use stay in the file;
    // the rest of the master family stays in the library.
    qimu_core::assemble::prune_unused_layouts(&mut assembled);
    // Speaker scripts (§3.16): optionally write each version's per-page
    // 讲稿 back into the deck's notes pages.
    if include_notes {
        let mut cursor = 0usize;
        for scripts in &binding_scripts {
            for script in scripts {
                if !script.is_empty() {
                    qimu_core::pptx::set_notes_text(&mut assembled, cursor, script);
                }
                cursor += 1;
            }
        }
    }
    // Personal binding (§3.14): resolve {{placeholders}} per recipient.
    // 个人版 = exporter's own profile + company data; 公用版 = company
    // data only, personal placeholders scrubbed blank. A placeholder with
    // no value blocks the export — never fill with someone else's data.
    {
        use qimu_core::personalize;
        use std::collections::BTreeMap;
        let mut values: BTreeMap<String, String> = BTreeMap::new();
        for (k, v) in company_profile {
            let token = match k.as_str() {
                "phone" => "company_phone",
                "website" => "company_website",
                "address" => "company_address",
                "gongzhonghao" => "company_gongzhonghao",
                _ => continue,
            };
            if !v.is_empty() {
                values.insert(token.to_string(), v);
            }
        }
        // No named exporter (a guest export through the showroom
        // funnel) takes the company path: personal placeholders
        // are scrubbed, never filled from anyone's profile.
        let scrub: &[&str] = if kind == "company" {
            personalize::PERSONAL_FIELDS
        } else if let Some(user) = user {
            values.insert("name".to_string(), user.display_name.clone());
            for (k, v) in user_profile {
                if !v.is_empty() {
                    values.insert(k, v);
                }
            }
            &[]
        } else {
            personalize::PERSONAL_FIELDS
        };
        let missing = personalize::substitute(&mut assembled, &values, scrub);
        if !missing.is_empty() {
            return Err(bad(format!(
                "导出已拦截：以下占位字段没有值（请先在设置里补全资料）：{}",
                missing.join("、")
            )));
        }
    }
    let deck = assembled.to_bytes().map_err(bad)?;
    let manifest = Manifest {
        deck_id: qimu_core::auth::new_id("deck"),
        kind: kind.to_string(),
        source,
        exported_ms: qimu_core::auth::now_ms(),
        bindings,
    };
    let deck = qimu_core::manifest::embed_manifest(&deck, &manifest).map_err(bad)?;
    // Export gate: a structurally broken package is refused here —
    // never registered as an export, never handed to the caller —
    // with the problem list as the error.
    qimu_core::pptx::check_exportable(&deck).map_err(bad)?;
    Ok((deck, manifest, page_count))
}

/// The canonical counterpart of `build_export` (line SR1-c):
/// the snapshot materializes from resolved canonical entries
/// (`Store::canon_export_material` — each entry's resolved
/// version, its landed language's page sequence in reference
/// order, bytes from the canonical content channel), and the
/// assembly segment is the shared `finish_export`, so media
/// derivatives, layout pruning, speaker scripts,
/// personalization and the export gate apply exactly as they
/// do to a legacy deck.
pub(crate) fn build_export_canon(
    st: &St,
    user: Option<&UserRec>,
    entries: &[qimu_core::module_model::ModuleIndexEntry],
    source: Option<SourceRef>,
    kind: &str,
    include_notes: bool,
) -> Result<(Vec<u8>, Manifest, i64), (StatusCode, Json<Value>)> {
    let (pkgs, bindings, binding_scripts, derivative_plan, company_profile, user_profile) = {
        let store = st.store.lock().unwrap();
        let (pkgs, bindings, binding_scripts) =
            store.canon_export_material(entries).map_err(bad)?;
        if pkgs.is_empty() {
            return Err(bad("没有可导出的页面"));
        }
        // The derivative registry and the personalization
        // profiles resolve against the snapshot under the
        // same short lock, exactly as the legacy funnel's
        // snapshot segment reads them.
        let derivative_plan = store.media_derivative_plan(&pkgs).map_err(bad)?;
        let company_profile = store.company_profile().map_err(bad)?;
        let user_profile = match user {
            Some(u) if kind != "company" => store.profile(&u.id).map_err(bad)?,
            _ => Vec::new(),
        };
        (
            pkgs,
            bindings,
            binding_scripts,
            derivative_plan,
            company_profile,
            user_profile,
        )
    };
    finish_export(
        user,
        pkgs,
        bindings,
        binding_scripts,
        derivative_plan,
        company_profile,
        user_profile,
        source,
        kind,
        include_notes,
    )
}

#[derive(Deserialize)]
pub(crate) struct ExportReq {
    branch: Option<String>,
    tag: Option<String>,
    pub(crate) kind: Option<String>,
    pub(crate) include_notes: Option<bool>,
    /// Snapshot export (snapshot design §3): export this
    /// exact commit instead of a tag / branch head; with
    /// `as_of` set, its entries resolve as of the commit's
    /// own creation time （导出当时整稿）.
    pub(crate) commit_id: Option<String>,
    pub(crate) as_of: Option<bool>,
}

pub(crate) async fn export_index(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ExportReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let branch = req.branch.clone().unwrap_or_else(|| "main".to_string());
    let (index, commit) = {
        let store = st.store.lock().unwrap();
        let index = store.get_index(&id).map_err(|_| not_found())?;
        if !store.can_see_group(&user, &index.group_id).map_err(bad)? {
            return Err(not_found());
        }
        let commit = if let Some(commit_id) = &req.commit_id {
            let commit = store.get_commit(commit_id).map_err(|_| not_found())?;
            if commit.index_id != id {
                return Err(not_found());
            }
            commit
        } else if let Some(tag_name) = &req.tag {
            let tags = store.list_tags(&id).map_err(bad)?;
            let tag = tags
                .iter()
                .find(|t| &t.name == tag_name && t.branch == branch)
                .ok_or_else(|| bad("标签不存在"))?;
            store.get_commit(&tag.commit_id).map_err(bad)?
        } else {
            let head = store
                .branch_head(&id, &branch)
                .map_err(bad)?
                .ok_or_else(|| bad("分支尚无提交"))?;
            store.get_commit(&head).map_err(bad)?
        };
        (index, commit)
    };
    let kind = req.kind.as_deref().unwrap_or("personal");
    // A commit-addressed export records the commit's own
    // branch (the request's branch field defaults to main
    // and may not be the branch the commit lives on).
    let branch = if req.commit_id.is_some() {
        commit.branch.clone()
    } else {
        branch
    };
    let source = SourceRef {
        index_id: id.clone(),
        branch: branch.clone(),
        commit_id: commit.id.clone(),
        tag: req.tag.clone(),
    };
    let as_of = if req.as_of == Some(true) {
        Some(commit.created_ms)
    } else {
        None
    };
    let (deck, manifest, page_count) = build_export_asof(
        &st,
        Some(&user),
        &commit.entries,
        Some(source),
        kind,
        req.include_notes.unwrap_or(false),
        as_of,
    )?;
    let export_id = qimu_core::auth::new_id("exp");
    {
        let store = st.store.lock().unwrap();
        let deck_hash = store.file_put(&deck).map_err(bad)?;
        store
            .insert_export(&ExportRec {
                id: export_id.clone(),
                index_id: id.clone(),
                branch: branch.clone(),
                commit_id: commit.id.clone(),
                tag: req.tag.clone(),
                user_id: user.id.clone(),
                created_ms: qimu_core::auth::now_ms(),
                deck_hash,
                page_count,
                kind: kind.to_string(),
                deck_id: manifest.deck_id.clone(),
                manifest_json: serde_json::to_string(&manifest).unwrap_or_default(),
            })
            .map_err(bad)?;
    }
    let _ = index;
    Ok(Json(json!({
        "export_id": export_id,
        "page_count": page_count,
        "manifest": manifest,
        "data_base64": b64e(&deck),
    })))
}

/// Recover a deck's manifest from the export registry when an editor
/// stripped the embedded copies; the caller presents only the deck_id
/// that survived in the file's core keywords. Access: the exporter, or
/// anyone who can see the source index's group.
pub(crate) async fn deck_manifest_by_id(
    State(st): State<St>,
    headers: HeaderMap,
    Path(deck_id): Path<String>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let rec = store
        .export_by_deck_id(&deck_id)
        .map_err(bad)?
        .ok_or_else(|| not_found())?;
    let allowed = rec.user_id == user.id
        || store
            .get_index(&rec.index_id)
            .map(|idx| store.can_see_group(&user, &idx.group_id).unwrap_or(false))
            .unwrap_or(false);
    if !allowed {
        return Err(not_found());
    }
    let manifest: Value =
        serde_json::from_str(&rec.manifest_json).map_err(|e| bad(e.to_string()))?;
    Ok(Json(json!({ "manifest": manifest })))
}

pub(crate) async fn list_exports(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    // The export registry is not a public bulletin (audit M4):
    // a caller sees their own exports plus exports of indexes
    // whose group they can see — the same bar deck_manifest_by_id
    // already applies to a single manifest. Super sees all.
    let mut rows = store
        .list_exports(q.get("index_id").map(|s| s.as_str()))
        .map_err(bad)?;
    if user.role != "super" {
        let visible = store.visible_groups(&user).map_err(bad)?;
        rows.retain(|e| {
            e.user_id == user.id
                || visible
                    .as_ref()
                    .map(|set| {
                        store
                            .get_index(&e.index_id)
                            .map(|idx| set.contains(&idx.group_id))
                            .unwrap_or(false)
                    })
                    .unwrap_or(true)
        });
    }
    Ok(Json(json!({ "exports": rows })))
}

// ---------------- update check (the colleague flow) ----------------

#[derive(Deserialize)]
pub(crate) struct CheckReq {
    manifest: Manifest,
}

pub(crate) fn diff_updates(st: &St, manifest: &Manifest) -> Result<Value, (StatusCode, Json<Value>)> {
    let src = manifest
        .source
        .clone()
        .ok_or_else(|| bad("该文件不是由索引导出的受管文件"))?;
    let store = st.store.lock().unwrap();
    let index = match store.get_index(&src.index_id) {
        Ok(i) => i,
        Err(_) => {
            return Ok(json!({
                "deck_id": manifest.deck_id, "status": "source_gone", "updates": []
            }))
        }
    };
    if index.lifecycle == "void" {
        return Ok(json!({
            "deck_id": manifest.deck_id, "status": "void", "updates": []
        }));
    }
    let head_id = store
        .branch_head(&src.index_id, &src.branch)
        .map_err(bad)?
        .ok_or_else(|| bad("来源分支不存在"))?;
    let head = store.get_commit(&head_id).map_err(bad)?;
    let mut updates: Vec<Value> = Vec::new();

    // recalls are a strong, separate category (§5.3)
    for b in &manifest.bindings {
        if let Ok(v) = store.get_version(&b.version_id) {
            if v.status == "recalled" {
                updates.push(json!({
                    "type": "recalled",
                    "unit_id": b.unit_id,
                    "rendition_id": b.rendition_id,
                    "version": b.version_semver,
                }));
            }
        }
    }

    let binding_by_rend: HashMap<&str, &Binding> = manifest
        .bindings
        .iter()
        .map(|b| (b.rendition_id.as_str(), b))
        .collect();

    for e in &head.entries {
        if matches!(e.policy, EntryPolicy::Locked { .. }) {
            continue; // locked entries are silently skipped (§5.3)
        }
        let resolved = store.resolve_entry_version(e).map_err(bad)?;
        // unit_name presentation language: none is in hand
        // on the update-diff face (the export manifest
        // carries no view language), so None — core falls
        // back to the first-priority language, then the
        // unit's base name.
        let unit_name = match store.get_unit(&e.unit_id.0) {
            Ok(u) => presented_unit_name(&store, &Some(u), None).unwrap_or_default(),
            Err(_) => String::new(),
        };
        match binding_by_rend.get(e.rendition_id.0.as_str()) {
            None => updates.push(json!({
                "type": "added",
                "unit_id": e.unit_id.0,
                "unit_name": unit_name,
                "rendition_id": e.rendition_id.0,
                "to_version": resolved.as_ref().map(|v| v.semver.clone()),
                "to_version_id": resolved.as_ref().map(|v| v.id.clone()),
            })),
            Some(b) => {
                if let Some(v) = &resolved {
                    if v.id != b.version_id {
                        // per-page diff when the shape allows it
                        let slots: Vec<usize> = match &e.excerpt_slots {
                            Some(s) => qimu_core::store::excerpt_positions(&v, s),
                            None => (0..v.pages.len()).collect(),
                        };
                        let mut changed: Vec<usize> = Vec::new();
                        if slots.len() == b.page_fps.len() {
                            for (pos, slot) in slots.iter().enumerate() {
                                let new_fp = v.pages.get(*slot).map(|p| p.fp.as_str());
                                if new_fp != Some(b.page_fps[pos].as_str()) {
                                    changed.push(*slot);
                                }
                            }
                        }
                        updates.push(json!({
                            "type": "content_update",
                            "unit_id": e.unit_id.0,
                            "unit_name": unit_name,
                            "rendition_id": e.rendition_id.0,
                            "from_version": b.version_semver,
                            "to_version": v.semver,
                            "to_version_id": v.id,
                            "changed_pages": changed,
                            "page_count_from": b.page_fps.len(),
                            "page_count_to": slots.len(),
                        }));
                    }
                }
            }
        }
    }
    let head_rends: std::collections::HashSet<&str> = head
        .entries
        .iter()
        .map(|e| e.rendition_id.0.as_str())
        .collect();
    for b in &manifest.bindings {
        if !head_rends.contains(b.rendition_id.as_str()) {
            updates.push(json!({
                "type": "removed",
                "unit_id": b.unit_id,
                "rendition_id": b.rendition_id,
                "version": b.version_semver,
            }));
        }
    }

    Ok(json!({
        "deck_id": manifest.deck_id,
        "status": "ok",
        "index_id": src.index_id,
        "branch": src.branch,
        "exported_commit": src.commit_id,
        "head_commit": head_id,
        "up_to_date": updates.is_empty(),
        "updates": updates,
    }))
}

pub(crate) async fn check_updates(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<CheckReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    check_manifest_source_visible(&st, &user, &req.manifest)?;
    Ok(Json(diff_updates(&st, &req.manifest)?))
}

/// The server half of in-place acceptance: for a manifest, return the new
/// version fragments for every content update / addition. The client (or
/// the PowerPoint COM bridge) performs the surgical in-place replacement
/// with these fragments.
pub(crate) async fn update_package(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<CheckReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    check_manifest_source_visible(&st, &user, &req.manifest)?;
    let diff = diff_updates(&st, &req.manifest)?;
    let store = st.store.lock().unwrap();
    let mut pages: Vec<Value> = Vec::new();
    if let Some(list) = diff.get("updates").and_then(|u| u.as_array()) {
        for u in list {
            let t = u.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if t != "content_update" && t != "added" {
                continue;
            }
            if let Some(vid) = u.get("to_version_id").and_then(|v| v.as_str()) {
                if let Ok(v) = store.get_version(vid) {
                    if let Ok(bytes) = store.version_fragment_bytes(&v) {
                        pages.push(json!({
                            "type": t,
                            "rendition_id": u.get("rendition_id"),
                            "version_id": v.id,
                            "semver": v.semver,
                            "fragment_base64": b64e(&bytes),
                        }));
                    }
                }
            }
        }
    }
    Ok(Json(json!({ "diff": diff, "pages": pages })))
}

// ---------------- LAN update mirror (craft-update local-mirror) ----------------
// The server host doubles as the LAN update mirror: drop release files
// under <data>/update-mirror/ — a releases.json in the GitHub /releases
// list shape, plus one folder per tag holding that release's assets.
// Clients poll it with craft-update's protocol layer and only *prompt*
// (no silent download/install). Read-only and unauthenticated, like a
// static file host; the JSON is inert metadata and assets are installers
// the user still runs manually.

pub(crate) async fn update_releases(State(st): State<St>) -> axum::response::Response {
    use axum::response::IntoResponse;
    let path = st.data_dir.join("update-mirror").join("releases.json");
    let bytes = std::fs::read(&path).unwrap_or_else(|_| b"[]".to_vec());
    (
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        bytes,
    )
        .into_response()
}

pub(crate) async fn update_asset(
    State(st): State<St>,
    Path((tag, name)): Path<(String, String)>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    // Path safety (audit H2): axum percent-decodes captured
    // segments, so a single segment CAN carry '/' after decoding
    // ("%2Fetc%2Fpasswd"), and PathBuf::join with an absolute
    // component silently discards the mirror root. Both segments
    // are therefore required to be plain file names — no
    // separators of either flavor, no traversal spellings, no
    // NUL — and the joined path is verified to stay under the
    // mirror root before anything is read.
    fn plain_segment(s: &str) -> bool {
        !s.is_empty()
            && s != "."
            && s != ".."
            && !s.contains('/')
            && !s.contains('\\')
            && !s.contains('\0')
            && !std::path::Path::new(s).is_absolute()
    }
    if !plain_segment(&tag) || !plain_segment(&name) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let mirror = st.data_dir.join("update-mirror");
    let path = mirror.join(&tag).join(&name);
    if !path.starts_with(&mirror) {
        return StatusCode::NOT_FOUND.into_response();
    }
    match std::fs::read(&path) {
        Ok(bytes) => (
            [(axum::http::header::CONTENT_TYPE, "application/octet-stream")],
            bytes,
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

