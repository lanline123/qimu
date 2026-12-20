//! The member-side distribution channel for published
//! canonical presentations (line VP, the P0 prerequisite of
//! plan VG): list the approved (live) canonical presentations
//! a caller may reach, read one presentation's resolved
//! entry/page sequence, and fetch one presentation's
//! object-level bundle for landing.
//!
//! The publish side that once produced these rows
//! (POST /v1/showroom, the two-gate review) is retired
//! (line XM2): the live canon rows this channel serves
//! are now produced solely by approved submission
//! landings. This file is read-only and serves only
//! canon-anchored items. Every read runs under the item
//! access rule the showroom list already enforces
//! (`showroom_item_access`; guests and tokenless requests
//! are refused at auth_opt before any read — ruling
//! 2026-12-20 01:38 — and the guest-visible None arm below
//! is retained narrowing, unreachable through the gate),
//! and a presentation that fails any
//! gate answers 404, never a partial object: the channel
//! must not widen access beyond the item's own audience.
//! The presentation object itself is core's
//! `CanonPresentation` — the pin-board-first unified
//! resolution read, entry for entry the #20.1.3 published
//! face's read — so the wall, the detail faces and a landed
//! copy can never disagree about what a presentation is.

use super::*;

/// The `scope` query bucket → the publication tiers it
/// names. The tiers are the §7.8 set the submission
/// froze at landing time; the bucket is only a read filter
/// over them (the walls' zones: org / dept / group / plaza).
fn scope_bucket_matches(scope: &str, bucket: Option<&str>) -> Result<bool, (StatusCode, Json<Value>)> {
    match bucket {
        None => Ok(true),
        Some("org") => Ok(matches!(scope, "org_public" | "parent_org")),
        Some("dept") => Ok(matches!(scope, "dept" | "dept_sub")),
        Some("group") => Ok(scope.starts_with("group:")),
        Some("public") => Ok(scope == "org_public"),
        Some("private") => Ok(scope == "private"),
        Some(other) => Err(bad(format!("未知的范围筛选：{other}"))),
    }
}

/// The one read gate of this channel: the item must exist,
/// be canon-anchored and be reachable by the caller under
/// the standing item access rule. (The None arm — the old
/// guest set — is retained narrowing from 527e4f6e;
/// auth_opt never yields None since guest browsing was
/// revoked, ruling 2026-12-20 01:38.) Anything else is a
/// 404 — an item outside the caller's audience is
/// indistinguishable from no item.
fn presentation_item_for_read(
    st: &St,
    user: &Option<UserRec>,
    id: &str,
) -> Result<qimu_core::store::ShowroomRec, (StatusCode, Json<Value>)> {
    let store = st.store.lock().unwrap();
    let item = store
        .get_showroom_any(id)
        .map_err(bad)?
        .ok_or_else(not_found)?;
    if item.canon_index_id.is_none() {
        return Err(not_found());
    }
    let allowed = match user {
        None => store.guest_item_visible(&item),
        Some(u) => store.showroom_item_access(u, &item).map_err(bad)?,
    };
    if !allowed {
        return Err(not_found());
    }
    Ok(item)
}

/// The wire presentation of one item, mirroring the
/// showroom list's: the record, its per-language names, and
/// the submitter rendered as display name with the stable
/// id alongside.
fn presentation_item_value(
    names: Option<&serde_json::Map<String, Value>>,
    item: &qimu_core::store::ShowroomRec,
    submitter_names: &std::collections::HashMap<String, String>,
    guest: bool,
) -> Value {
    let mut value = serde_json::to_value(item).unwrap_or(Value::Null);
    if let Some(map) = names.filter(|map| !map.is_empty()) {
        value["names"] = Value::Object(map.clone());
    }
    if guest {
        // Retained narrowing from 527e4f6e: a guest wire
        // would carry the public face only — no review
        // stamps, no internal anchors, no user ids (the
        // submitter's display name below stays — it is the
        // published attribution). Unreachable since the
        // revocation; kept so no future caller can widen
        // the payload by passing a guest through.
        if let Some(obj) = value.as_object_mut() {
            for key in [
                "review_note",
                "reviewed_by",
                "reviewed_ms",
                "source_index_id",
                "commit_id",
                "folder_id",
            ] {
                obj.remove(key);
            }
        }
    } else {
        value["submitted_by_id"] = json!(item.submitted_by.clone());
    }
    if let Some(name) = submitter_names.get(&item.submitted_by) {
        value["submitted_by"] = json!(name);
    }
    if let Some(name) = submitter_names.get(&item.reviewed_by) {
        value["reviewed_by"] = json!(name);
    }
    value
}

/// Explicit pagination parameters for the presentation
/// list (fix-forward 310cc53b A-D6): an absent `offset` is
/// 0 and an absent `limit` is the complete list (older
/// clients), but a present parameter must mean what it
/// says — `limit` in 1..=500, `offset` a non-negative
/// integer. Anything else (`limit=0`, `limit=-5`,
/// `limit=abc`, `offset=abc`) is a caller error (400),
/// never silently corrected to a different page.
fn presentation_pagination(
    q: &HashMap<String, String>,
) -> Result<(usize, Option<usize>), (StatusCode, Json<Value>)> {
    let offset = match q.get("offset") {
        None => 0,
        Some(raw) => raw
            .parse::<usize>()
            .map_err(|_| bad(format!("分页参数 offset 不合法：{raw}")))?,
    };
    let limit = match q.get("limit") {
        None => None,
        Some(raw) => {
            let n = raw
                .parse::<usize>()
                .map_err(|_| bad(format!("分页参数 limit 不合法：{raw}")))?;
            if !(1..=500).contains(&n) {
                return Err(bad(format!(
                    "分页参数 limit 须在 1 到 500 之间：{raw}"
                )));
            }
            Some(n)
        }
    };
    Ok((offset, limit))
}

/// GET /v1/presentations — the approved canonical
/// presentations the caller may reach, optionally narrowed
/// to one scope bucket (`scope=org|dept|group|public|
/// private`). Each row is the item plus its presentation
/// summary (entry count, page count, landed languages,
/// cover page) read through the unified resolution chain
/// in the caller's presented language (`lang`, optional),
/// and the `canon_entries` payload the showroom list
/// attaches to the same records (line VX: the walls'
/// cover / language machinery reads it).
/// A row whose anchor no longer resolves presents a zero
/// summary rather than failing the whole list — the same
/// posture the showroom list takes toward broken rows.
pub(crate) async fn list_presentations(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = auth_opt(&st, &headers)?;
    let bucket = q.get("scope").map(|s| s.as_str()).filter(|s| !s.is_empty());
    // Validate the bucket before any row is read: an unknown
    // bucket is a caller error, not an empty list.
    scope_bucket_matches("", bucket)?;
    let lang = q
        .get("lang")
        .map(|s| s.as_str())
        .filter(|s| !s.is_empty());
    // Validate pagination before any row is read, like the
    // scope bucket above: a malformed page request is a
    // caller error, not a silently different page.
    let (offset, limit) = presentation_pagination(&q)?;
    // Resolve each distinct anchor once, then serialize outside the lock.
    let (kept, summaries, submitter_names, total, names) = {
        let store = st.store.lock().unwrap();
        let mut items = store.list_showroom(Some("live")).map_err(bad)?;
        items.retain(|item| item.canon_index_id.is_some());
        match &user {
            None => items.retain(|item| store.guest_item_visible(item)),
            Some(u) => {
                items.retain(|item| store.showroom_item_access(u, item).unwrap_or(false))
            }
        }
        let mut kept = Vec::new();
        for item in items {
            if scope_bucket_matches(&item.scope, bucket)? {
                kept.push(item);
            }
        }
        // Paginate only after access and scope filtering. Older clients
        // omit limit and still receive the complete list.
        // The order is total — newest first, id as the
        // tiebreak — so same-millisecond rows cannot repeat
        // or vanish across pages (fix-forward A-D6); the
        // store list's created_ms order alone is not total.
        kept.sort_by(|a, b| {
            b.created_ms
                .cmp(&a.created_ms)
                .then_with(|| a.id.cmp(&b.id))
        });
        let total = kept.len();
        let limit = limit.unwrap_or(kept.len());
        let kept: Vec<_> = kept.into_iter().skip(offset).take(limit).collect();
        let mut cache = std::collections::HashMap::new();
        let mut summaries = Vec::with_capacity(kept.len());
        for item in &kept {
            let key = (item.canon_index_id.clone(), item.canon_commit_id.clone());
            let summary = cache.entry(key).or_insert_with(|| {
                let index_id =
                    item.canon_index_id.as_deref().unwrap_or_default();
                match store.read_canon_presentation(
                    index_id,
                    item.canon_commit_id.as_deref(),
                    lang,
                ) {
                    Ok(presentation) => {
                        let cover = presentation.entries.iter().find_map(|e| {
                            e.pages.first().map(|p| p.page_id.clone())
                        });
                        (
                            presentation.entries.len(),
                            presentation.page_count(),
                            presentation.languages(),
                            cover,
                            presentation.resolved_entries(),
                        )
                    }
                    // Broken anchor (fix-forward A-D5): the
                    // summary degrades to zero, but
                    // `canon_entries` still gets its own
                    // per-row resolution attempt — the
                    // pre-310cc53b behaviour — so a row
                    // whose full presentation no longer
                    // resolves keeps whatever entries the
                    // standing chain can still name (the
                    // wall's cover/language machinery reads
                    // them) instead of blanking the card.
                    Err(_) => (
                        0,
                        0,
                        Vec::new(),
                        None,
                        store
                            .read_showroom_canon_entries(
                                index_id,
                                item.canon_commit_id.as_deref(),
                                lang,
                            )
                            .unwrap_or_default(),
                    ),
                }
            }).clone();
            summaries.push(summary);
        }
        let submitter_names: std::collections::HashMap<String, String> = store
            .list_users()
            .map(|us| us.into_iter().map(|u| (u.id, u.display_name)).collect())
            .unwrap_or_default();
        let ids = kept.iter().map(|item| item.id.clone()).collect::<Vec<_>>();
        let names = store.object_names_maps("showroom", &ids).unwrap_or_default();
        (kept, summaries, submitter_names, total, names)
    };
    let mut rows = Vec::with_capacity(kept.len());
    for (item, (entry_count, page_count, languages, cover_page_id, canon_entries)) in
        kept.iter().zip(summaries)
    {
        let mut value = presentation_item_value(names.get(&item.id), item, &submitter_names, user.is_none());
        value["entry_count"] = json!(entry_count);
        value["page_count"] = json!(page_count);
        value["languages"] = json!(languages);
        value["cover_page_id"] = json!(cover_page_id);
        // The wall presentation rides the same payload the
        // showroom list attaches to the same records (line
        // VX): `canon_entries` — the pin board read through
        // the unified resolution chain in the caller's
        // presented language — is what the walls' cover /
        // language machinery consumes, and the retired
        // legacy resolution leaves `resolved_entries`
        // empty, exactly as the showroom list presents it.
        value["resolved_entries"] = json!([]);
        value["canon_entries"] = json!(canon_entries);
        rows.push(value);
    }
    Ok(Json(json!({ "items": rows, "total": total })))
}

/// GET /v1/presentations/:id — one presentation's full
/// object: the item plus its resolved entry/page sequence
/// (`presentation`, core's `CanonPresentation` with its
/// page count alongside).
pub(crate) async fn get_presentation(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = auth_opt(&st, &headers)?;
    let item = presentation_item_for_read(&st, &user, &id)?;
    let lang = q
        .get("lang")
        .map(|s| s.as_str())
        .filter(|s| !s.is_empty());
    // The read and the name map run under the lock; the
    // item's wire presentation (which locks again) is built
    // after it drops.
    let (presentation, submitter_names) = {
        let store = st.store.lock().unwrap();
        let presentation = store
            .read_canon_presentation(
                item.canon_index_id.as_deref().unwrap_or_default(),
                item.canon_commit_id.as_deref(),
                lang,
            )
            .map_err(bad)?;
        let submitter_names: std::collections::HashMap<String, String> = store
            .list_users()
            .map(|us| us.into_iter().map(|u| (u.id, u.display_name)).collect())
            .unwrap_or_default();
        (presentation, submitter_names)
    };
    let names = st.store.lock().unwrap().object_names_map("showroom", &item.id).ok();
    let mut presentation_value =
        serde_json::to_value(&presentation).unwrap_or(Value::Null);
    presentation_value["page_count"] = json!(presentation.page_count());
    Ok(Json(json!({
        "item": presentation_item_value(names.as_ref(), &item, &submitter_names, user.is_none()),
        "presentation": presentation_value,
    })))
}

/// GET /v1/presentations/:id/fetch — the object-level
/// bundle a landing consumes: the presentation as a
/// format-2 canonical manifest (modules / formal versions
/// with their presented language groups / entries as
/// resolved) plus every page's single-page package bytes,
/// keyed by the content hash the manifest declares. The
/// landing verifies each file against its declared hash
/// before anything is written. Named sessions only (user
/// ruling 2026-12-20 01:38: guests get zero server
/// content): the bundle is the source material a landing
/// writes into a library — never downloadable without a
/// named login.
pub(crate) async fn fetch_presentation(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = Some(auth(&st, &headers)?);
    let item = presentation_item_for_read(&st, &user, &id)?;
    let lang = q
        .get("lang")
        .map(|s| s.as_str())
        .filter(|s| !s.is_empty());
    let store = st.store.lock().unwrap();
    let (manifest, files) = store
        .build_canon_presentation_fetch(
            item.canon_index_id.as_deref().unwrap_or_default(),
            item.canon_commit_id.as_deref(),
            lang,
        )
        .map_err(bad)?;
    let files: Vec<Value> = files
        .into_iter()
        .map(|(content_hash, bytes)| {
            json!({ "content_hash": content_hash, "data_base64": b64e(&bytes) })
        })
        .collect();
    let bundle = json!({
        "item_id": item.id,
        "manifest": manifest,
        "files": files,
    });
    // 组织下发与分享共用分片通路（旧尾 T5）：客户端声明
    // transfer=1 且整包大于一片时，bundle 序列化后分片
    // 下发（逐片校验/断点续传），响应只带描述符；否则
    // 保持既有整包形状。描述符只在上面的访问闸过后才发。
    if q.get("transfer").map(|v| v == "1").unwrap_or(false) {
        let payload = serde_json::to_vec(&bundle).unwrap_or_default();
        if payload.len() as u64 > qimu_core::transfer::TRANSFER_THRESHOLD {
            let owner = user.as_ref().map(|u| u.id.clone()).unwrap_or_default();
            match materialize_transfer(
                &st,
                &owner,
                "org_fetch",
                "showroom",
                &item.id,
                &payload,
            ) {
                Ok(desc) => {
                    return Ok(Json(json!({
                        "item_id": item.id,
                        "transfer": desc,
                    })));
                }
                Err(e) => {
                    eprintln!("[qimu-server] org transfer materialize failed: {e}");
                }
            }
        }
    }
    Ok(Json(bundle))
}

/// GET /v1/presentations/:id/thumb/:page — one page of
/// the presentation as a thumbnail PNG (base64 in JSON,
/// the wire shape of every thumbnail door in this
/// codebase). The server twin of the client's canonical
/// thumbnail channel (line UA's local arm; this route is
/// its phase two, line WU): `page` indexes the
/// presentation's flattened page sequence — the same
/// sequence the detail door serves — resolved through the
/// unified chain in the caller's presented language
/// (`lang`, optional), and the page renders from its
/// canonical single-page package through the standing
/// render + disk-cache machinery (`qimu_render::
/// render_frag_thumbs`). The cache key is
/// `presentation-v3-{version_id}-{language}-{page_id}-{content_hash}`
/// under `<root>/thumbs/deckcraft-v2/` — deliberately NOT
/// the client's `mvthumb-` key (310cc53b renamed it when
/// the render bytes switched to a by-hash file-store read,
/// so no pre-rename render is served for the new read;
/// the old `mvthumb-*` cache directories are orphaned by
/// that rename and only disk cleanup reclaims them). A
/// content edit moves the hash and re-renders under a
/// fresh key. The gate is this channel's one read gate: an
/// item outside the caller's audience has no thumbnail
/// either, and answers 404 like every other read here.
pub(crate) async fn presentation_thumb(
    State(st): State<St>,
    headers: HeaderMap,
    Path((id, page)): Path<(String, usize)>,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = auth_opt(&st, &headers)?;
    let item = presentation_item_for_read(&st, &user, &id)?;
    let lang = q
        .get("lang")
        .map(|s| s.as_str())
        .filter(|s| !s.is_empty());
    // Resolution, the cache coordinates and the render
    // bytes are settled under the lock; the render itself
    // runs after it drops (version_thumb's pattern).
    let (cache_dir, cache_file, render_bytes) = {
        let store = st.store.lock().unwrap();
        let presentation = store
            .read_canon_presentation(
                item.canon_index_id.as_deref().unwrap_or_default(),
                item.canon_commit_id.as_deref(),
                lang,
            )
            .map_err(bad)?;
        let sequence = presentation.page_sequence();
        let (entry_pos, pg) = sequence.get(page).ok_or_else(not_found)?;
        let entry = &presentation.entries[*entry_pos];
        // The v3 thumb key (see the door comment above;
        // components are kept free of path separators).
        let key = format!(
            "presentation-v3-{}-{}-{}-{}",
            entry.version_id, entry.language, pg.page_id, pg.content_hash
        )
        .replace('/', "_")
        .replace('\\', "_");
        let cache_dir = store
            .root()
            .join("thumbs")
            .join("deckcraft-v2")
            .join(&key);
        let cache_file = qimu_render::epoch_dir(&cache_dir).join("0.png");
        // A page with no content record has an empty hash:
        // that is the old read's 404, not a file-store
        // error on "" (fix-forward A-D7).
        if pg.content_hash.is_empty() {
            return Err(not_found());
        }
        let render_bytes = if cache_file.exists() {
            Vec::new()
        } else {
            store.file_get(&pg.content_hash).map_err(|e| {
                bad(format!(
                    "演示页面内容不存在（页 {}）：{e}",
                    pg.page_id
                ))
            })?
        };
        (cache_dir, cache_file, render_bytes)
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
    Ok(Json(json!({
        "item_id": id,
        "page": page,
        "image_base64": b64e(&bytes),
    })))
}

#[cfg(test)]
mod presentation_channel_tests {
    //! Line VP's end-to-end evidence for the member-side
    //! channel: a canonical item waiting at the dept gate
    //! is invisible to the channel, and only once it stands
    //! live — and only inside its scope — does the channel
    //! list it, read its page sequence and hand over its
    //! fetch bundle. Outside its scope, all three doors
    //! answer as if it were not there. The fixture follows
    //! the SR3-c publish-scope fixture's cast and builds
    //! its content through the core's own model doors;
    //! approval below is a direct store state flip — the
    //! publish review door it once used retired with the
    //! publish chain (line XM2).
    use super::*;
    use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
    use qimu_core::semver::Increment;
    use qimu_core::store::Store;

    struct Cast {
        st: St,
        super_tok: String,
        head_tok: String,
        peer_tok: String,
        outsider_tok: String,
        item_id: String,
    }

    fn fixture(tag: &str) -> Cast {
        let root = std::env::temp_dir().join(format!(
            "qimu-server-presentations-{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let mut store = Store::open(&root).unwrap();
        let group = store.create_group("工作组").unwrap();
        let dept_a = store.create_department("A部", None).unwrap();
        let dept_b = store.create_department("B部", None).unwrap();
        store
            .create_user("root", "Root", "test-password", None, "super")
            .unwrap();
        store
            .create_user(
                "heada",
                "HeadA",
                "test-password",
                Some(&dept_a.id),
                "dept_admin",
            )
            .unwrap();
        store
            .create_user(
                "membera",
                "MemberA",
                "test-password",
                Some(&dept_a.id),
                "member",
            )
            .unwrap();
        store
            .create_user(
                "peera",
                "PeerA",
                "test-password",
                Some(&dept_a.id),
                "member",
            )
            .unwrap();
        store
            .create_user(
                "memberb",
                "MemberB",
                "test-password",
                Some(&dept_b.id),
                "member",
            )
            .unwrap();
        let (_, member_a) = store.login("membera", "test-password").unwrap();
        store
            .add_grant(&group.id, "user", &member_a.id, "publish")
            .unwrap();

        // One module, one formal version, two zh pages with
        // distinct bytes (so the fetch bundle carries two
        // files), one latest entry.
        let module = store.create_module_record("模块甲", "").unwrap();
        let draft = store
            .create_module_version(&module.id, VersionKind::Draft, None)
            .unwrap();
        store
            .append_module_page_content_with_notes(
                &draft.id,
                "zh",
                b"vp-fixture-page-one",
                "fp-vp-1",
                "页一",
                "",
                "讲稿一",
            )
            .unwrap();
        store
            .append_module_page_content_with_notes(
                &draft.id,
                "zh",
                b"vp-fixture-page-two",
                "fp-vp-2",
                "页二",
                "",
                "",
            )
            .unwrap();
        let formal = store
            .formalize_module_version(&draft.id, Increment::Patch)
            .unwrap();
        let index = store
            .create_module_index_in_group("发布索引", &group.id, "")
            .unwrap();
        let entry = ModuleIndexEntry {
            version_id: formal.id.clone(),
            language: "zh".to_string(),
            policy_json: "{\"mode\":\"latest\"}".to_string(),
            entry_json: serde_json::json!({
                "entry_id": "e-a",
                "module_id": module.id,
                "version_id": formal.id,
            })
            .to_string(),
        };
        let commit_id = store
            .commit_module_index_entries(&index.id, "main", "membera", "c1", &[entry])
            .unwrap();
        // Seed at the dept tier through the store writes
        // the retired submit door performed: the item waits
        // at the dept gate, and the freeze sets the pin
        // board.
        let item = store
            .insert_showroom_canonical(
                "发布演示",
                "",
                &index.id,
                &commit_id,
                &member_a.id,
                "pending_dept",
                None,
                "dept",
            )
            .unwrap();
        store
            .set_module_index_pins(&index.id, &commit_id)
            .unwrap();
        let item_id = item.id.clone();

        let (super_tok, _) = store.login("root", "test-password").unwrap();
        let (head_tok, _) = store.login("heada", "test-password").unwrap();
        let (peer_tok, _) = store.login("peera", "test-password").unwrap();
        let (outsider_tok, _) = store.login("memberb", "test-password").unwrap();
        let (shutdown_tx, _rx) = tokio::sync::watch::channel(false);
        let st: St = std::sync::Arc::new(AppState {
            store: crate::lock_timing::TimedMutex::new(store, "store"),
            data_dir: root,
            standalone: false,
            login_guard: std::sync::Mutex::new(std::collections::HashMap::new()),
            shutdown: shutdown_tx,
            migration: MigHub {
                sessions: std::sync::Mutex::new(std::collections::HashMap::new()),
                notify: tokio::sync::Notify::new(),
            },
            stats_last: std::sync::Mutex::new(None),
            storage_apply_error: std::sync::Mutex::new(None),
            storage_migration: std::sync::Mutex::new(None),
            http_port: std::sync::atomic::AtomicU16::new(8730),
        });

        Cast {
            st,
            super_tok,
            head_tok,
            peer_tok,
            outsider_tok,
            item_id,
        }
    }

    fn headers(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        headers
    }

    fn query(pairs: &[(&str, &str)]) -> Query<HashMap<String, String>> {
        Query(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        )
    }

    async fn list_ids(cast: &Cast, token: Option<&str>) -> Vec<String> {
        let hdrs = token.map(headers).unwrap_or_default();
        let Json(value) = list_presentations(State(cast.st.clone()), hdrs, query(&[]))
            .await
            .unwrap();
        value["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|it| it["id"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    /// Fix-forward 310cc53b A-D6: pagination parameters
    /// mean what they say — absent is the old complete
    /// list, present-but-invalid is an error, never a
    /// silently corrected page.
    #[test]
    fn presentation_pagination_rejects_silently_corrected_values() {
        let q = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect::<HashMap<String, String>>()
        };
        assert_eq!(presentation_pagination(&q(&[])).unwrap(), (0, None));
        assert_eq!(
            presentation_pagination(&q(&[("offset", "2"), ("limit", "500")]))
                .unwrap(),
            (2, Some(500))
        );
        for pairs in [
            vec![("limit", "0")],
            vec![("limit", "-5")],
            vec![("limit", "501")],
            vec![("limit", "abc")],
            vec![("offset", "-1")],
            vec![("offset", "abc")],
        ] {
            assert!(
                presentation_pagination(&q(&pairs)).is_err(),
                "{pairs:?} must be refused, not corrected"
            );
        }
    }

    #[tokio::test]
    async fn channel_opens_only_after_approval_and_only_inside_the_scope() {
        let cast = fixture("dept");
        let id = cast.item_id.clone();
        assert!(!id.is_empty());

        // Waiting at the dept gate: the channel does not
        // list it for the scope's own members, and the
        // detail door answers 404 for them.
        assert!(!list_ids(&cast, Some(&cast.peer_tok)).await.contains(&id));
        assert!(get_presentation(
            State(cast.st.clone()),
            headers(&cast.peer_tok),
            Path(id.clone()),
            query(&[]),
        )
        .await
        .is_err());

        // Approval lands (the row stands live) — the
        // channel opens, inside the scope only.
        {
            let store = cast.st.store.lock().unwrap();
            store.set_showroom_state(&id, "live").unwrap();
        }

        let Json(list) = list_presentations(
            State(cast.st.clone()),
            headers(&cast.peer_tok),
            query(&[]),
        )
        .await
        .unwrap();
        let row = list["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|it| it["id"].as_str() == Some(id.as_str()))
            .expect("approved in-scope presentation is listed")
            .clone();
        assert_eq!(row["page_count"], 2);
        assert_eq!(row["entry_count"], 1);
        assert_eq!(row["languages"], json!(["zh"]));
        assert!(row["cover_page_id"].as_str().is_some_and(|s| !s.is_empty()));
        // The dept bucket holds it; the public bucket does not.
        let Json(dept_list) = list_presentations(
            State(cast.st.clone()),
            headers(&cast.peer_tok),
            query(&[("scope", "dept")]),
        )
        .await
        .unwrap();
        assert_eq!(dept_list["items"].as_array().unwrap().len(), 1);
        let Json(public_list) = list_presentations(
            State(cast.st.clone()),
            headers(&cast.peer_tok),
            query(&[("scope", "public")]),
        )
        .await
        .unwrap();
        assert!(public_list["items"].as_array().unwrap().is_empty());

        // Detail: the resolved page sequence, notes included.
        let Json(detail) = get_presentation(
            State(cast.st.clone()),
            headers(&cast.peer_tok),
            Path(id.clone()),
            query(&[]),
        )
        .await
        .unwrap();
        assert_eq!(detail["presentation"]["page_count"], 2);
        let pages = &detail["presentation"]["entries"][0]["pages"];
        assert_eq!(pages.as_array().unwrap().len(), 2);
        assert_eq!(pages[0]["title"], "页一");
        assert_eq!(pages[0]["notes_text"], "讲稿一");
        assert_eq!(
            detail["presentation"]["entries"][0]["follow_latest"],
            json!(true)
        );

        // Fetch: one version, one group, two files.
        let Json(bundle) = fetch_presentation(
            State(cast.st.clone()),
            headers(&cast.peer_tok),
            Path(id.clone()),
            query(&[]),
        )
        .await
        .unwrap();
        assert_eq!(bundle["manifest"]["format"], 2);
        assert_eq!(bundle["manifest"]["versions"].as_array().unwrap().len(), 1);
        assert_eq!(
            bundle["manifest"]["versions"][0]["groups"][0]["pages"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(bundle["files"].as_array().unwrap().len(), 2);

        // Outside the scope, the item is not there: not
        // listed, detail and fetch both 404.
        assert!(!list_ids(&cast, Some(&cast.outsider_tok)).await.contains(&id));
        // Tokenless gets zero server content (ruling
        // 2026-12-20 01:38): the list door refuses outright.
        assert!(list_presentations(State(cast.st.clone()), HeaderMap::new(), query(&[]))
            .await
            .is_err());
        assert!(get_presentation(
            State(cast.st.clone()),
            headers(&cast.outsider_tok),
            Path(id.clone()),
            query(&[]),
        )
        .await
        .is_err());
        assert!(fetch_presentation(
            State(cast.st.clone()),
            headers(&cast.outsider_tok),
            Path(id.clone()),
            query(&[]),
        )
        .await
        .is_err());
        // A super admin reaches it regardless of scope.
        assert!(list_ids(&cast, Some(&cast.super_tok)).await.contains(&id));
    }

    /// Guest boundary (user ruling 2026-12-20 01:38,
    /// revoking the 01:25 guest-browsing ruling): guests
    /// cannot access the server or see any content. A stock
    /// guest token (minted here directly in the store, as
    /// one issued before the revocation would stand) and a
    /// tokenless request are refused at every content door —
    /// presentations list/detail/thumb/fetch, showroom list,
    /// module-page content, cache-policy, enterprise status
    /// — even for a live org_public item, and the guest
    /// issuance endpoint itself always refuses. Named
    /// in-scope reads stay open (the sibling tests cover
    /// them), so the refusal is the guest arm, not the item.
    #[tokio::test]
    async fn guest_session_reads_nothing_and_never_fetches() {
        let cast = fixture("guest");
        let dept_id = cast.item_id.clone();
        let (guest_tok, public_id) = {
            let store = cast.st.store.lock().unwrap();
            store.set_showroom_state(&dept_id, "live").unwrap();
            let item = store.get_showroom_any(&dept_id).unwrap().unwrap();
            let member = store.user_by_username("membera").unwrap();
            let public = store
                .insert_showroom_canonical(
                    "公开演示",
                    "",
                    item.canon_index_id.as_deref().unwrap(),
                    item.canon_commit_id.as_deref().unwrap(),
                    &member.id,
                    "live",
                    None,
                    "org_public",
                )
                .unwrap();
            (store.create_guest_session(None).unwrap(), public.id)
        };
        // Issuance is closed: no new guest token is minted.
        let (status, _) = guest_auth().await.unwrap_err();
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        // Every content door refuses the stock guest token —
        // list and detail included, public item included.
        for hdrs in [headers(&guest_tok), HeaderMap::new()] {
            let (status, _) =
                list_presentations(State(cast.st.clone()), hdrs.clone(), query(&[]))
                    .await
                    .unwrap_err();
            assert_eq!(status, StatusCode::UNAUTHORIZED);
            assert!(get_presentation(
                State(cast.st.clone()),
                hdrs.clone(),
                Path(public_id.clone()),
                query(&[]),
            )
            .await
            .is_err());
            assert!(presentation_thumb(
                State(cast.st.clone()),
                hdrs.clone(),
                Path((public_id.clone(), 0)),
                query(&[]),
            )
            .await
            .is_err());
            assert!(fetch_presentation(
                State(cast.st.clone()),
                hdrs.clone(),
                Path(public_id.clone()),
                query(&[]),
            )
            .await
            .is_err());
            assert!(list_showroom(State(cast.st.clone()), hdrs.clone(), query(&[]))
                .await
                .is_err());
            // The page-content gate fires before any page
            // lookup: refusal leaks no existence either way.
            assert!(get_module_page_content_v2(
                State(cast.st.clone()),
                hdrs.clone(),
                Path("any-page".to_string()),
            )
            .await
            .is_err());
            assert!(get_cache_policy(State(cast.st.clone()), hdrs.clone())
                .await
                .is_err());
            assert!(get_enterprise_status(State(cast.st.clone()), hdrs)
                .await
                .is_err());
        }
        // The dept item is no more reachable than the public
        // one (the refusal is identity, not scope).
        assert!(get_presentation(
            State(cast.st.clone()),
            headers(&guest_tok),
            Path(dept_id),
            query(&[]),
        )
        .await
        .is_err());
    }

    /// A cast whose presentation carries real renderable
    /// pages (line WU): the deck is built in code — the
    /// core test suite's minimal zip/PPTX builder, trimmed
    /// to text-only slides — and imported through the
    /// model's own import doors, so every page owns a
    /// canonical single-page package the thumb channel can
    /// render (the VP fixture's hand-written content bytes
    /// cannot render, by design of that fixture).
    fn thumb_fixture(tag: &str) -> Cast {
        let root = std::env::temp_dir().join(format!(
            "qimu-server-presentations-{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let mut store = Store::open(&root).unwrap();
        let group = store.create_group("工作组").unwrap();
        let dept_a = store.create_department("A部", None).unwrap();
        let dept_b = store.create_department("B部", None).unwrap();
        store
            .create_user("root", "Root", "test-password", None, "super")
            .unwrap();
        store
            .create_user(
                "heada",
                "HeadA",
                "test-password",
                Some(&dept_a.id),
                "dept_admin",
            )
            .unwrap();
        store
            .create_user(
                "membera",
                "MemberA",
                "test-password",
                Some(&dept_a.id),
                "member",
            )
            .unwrap();
        store
            .create_user(
                "peera",
                "PeerA",
                "test-password",
                Some(&dept_a.id),
                "member",
            )
            .unwrap();
        store
            .create_user(
                "memberb",
                "MemberB",
                "test-password",
                Some(&dept_b.id),
                "member",
            )
            .unwrap();
        let (_, member_a) = store.login("membera", "test-password").unwrap();
        store
            .add_grant(&group.id, "user", &member_a.id, "publish")
            .unwrap();

        // One module whose two zh pages arrive by a real
        // import, one latest entry.
        let deck = deck_bytes(&["页一", "页二"]);
        let module = store.create_module_record("模块甲", "").unwrap();
        let opened = store
            .open_module_import(&deck, Some("zh"), "deck")
            .unwrap();
        let (formal, _) = store
            .commit_module_import(&module.id, &opened, &deck)
            .unwrap();
        assert_eq!(formal.kind, VersionKind::Formal);
        let index = store
            .create_module_index_in_group("发布索引", &group.id, "")
            .unwrap();
        let entry = ModuleIndexEntry {
            version_id: formal.id.clone(),
            language: "zh".to_string(),
            policy_json: "{\"mode\":\"latest\"}".to_string(),
            entry_json: serde_json::json!({
                "entry_id": "e-a",
                "module_id": module.id,
                "version_id": formal.id,
            })
            .to_string(),
        };
        let commit_id = store
            .commit_module_index_entries(&index.id, "main", "membera", "c1", &[entry])
            .unwrap();
        let item = store
            .insert_showroom_canonical(
                "发布演示",
                "",
                &index.id,
                &commit_id,
                &member_a.id,
                "pending_dept",
                None,
                "dept",
            )
            .unwrap();
        store
            .set_module_index_pins(&index.id, &commit_id)
            .unwrap();
        let item_id = item.id.clone();

        let (super_tok, _) = store.login("root", "test-password").unwrap();
        let (head_tok, _) = store.login("heada", "test-password").unwrap();
        let (peer_tok, _) = store.login("peera", "test-password").unwrap();
        let (outsider_tok, _) = store.login("memberb", "test-password").unwrap();
        let (shutdown_tx, _rx) = tokio::sync::watch::channel(false);
        let st: St = std::sync::Arc::new(AppState {
            store: crate::lock_timing::TimedMutex::new(store, "store"),
            data_dir: root,
            standalone: false,
            login_guard: std::sync::Mutex::new(std::collections::HashMap::new()),
            shutdown: shutdown_tx,
            migration: MigHub {
                sessions: std::sync::Mutex::new(std::collections::HashMap::new()),
                notify: tokio::sync::Notify::new(),
            },
            stats_last: std::sync::Mutex::new(None),
            storage_apply_error: std::sync::Mutex::new(None),
            storage_migration: std::sync::Mutex::new(None),
            http_port: std::sync::atomic::AtomicU16::new(8730),
        });

        Cast {
            st,
            super_tok,
            head_tok,
            peer_tok,
            outsider_tok,
            item_id,
        }
    }

    #[tokio::test]
    async fn thumb_channel_renders_the_cover_and_honours_the_gate() {
        let cast = thumb_fixture("thumb");
        let id = cast.item_id.clone();

        // Waiting at the dept gate, the cover is not there
        // for the scope's own members.
        assert!(presentation_thumb(
            State(cast.st.clone()),
            headers(&cast.peer_tok),
            Path((id.clone(), 0)),
            query(&[]),
        )
        .await
        .is_err());

        // Approval lands — the channel opens.
        {
            let store = cast.st.store.lock().unwrap();
            store.set_showroom_state(&id, "live").unwrap();
        }

        // The cover renders: a real PNG, and a second read
        // serves the same bytes (the disk cache's hit).
        let Json(cover) = presentation_thumb(
            State(cast.st.clone()),
            headers(&cast.peer_tok),
            Path((id.clone(), 0)),
            query(&[]),
        )
        .await
        .unwrap();
        let png = b64d(cover["image_base64"].as_str().unwrap())
            .expect("the thumb payload is base64");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"), "the thumb is a PNG");
        let Json(cover_again) = presentation_thumb(
            State(cast.st.clone()),
            headers(&cast.peer_tok),
            Path((id.clone(), 0)),
            query(&[]),
        )
        .await
        .unwrap();
        assert_eq!(cover_again["image_base64"], cover["image_base64"]);

        // The second page renders too, and differs from
        // the cover.
        let Json(second) = presentation_thumb(
            State(cast.st.clone()),
            headers(&cast.peer_tok),
            Path((id.clone(), 1)),
            query(&[]),
        )
        .await
        .unwrap();
        assert_ne!(second["image_base64"], cover["image_base64"]);

        // Past the end of the sequence there is no page.
        assert!(presentation_thumb(
            State(cast.st.clone()),
            headers(&cast.peer_tok),
            Path((id.clone(), 2)),
            query(&[]),
        )
        .await
        .is_err());

        // Outside the scope the thumb is a 404 like every
        // other read in this channel; tokenless is refused
        // at the gate (zero logged-out access).
        assert!(presentation_thumb(
            State(cast.st.clone()),
            headers(&cast.outsider_tok),
            Path((id.clone(), 0)),
            query(&[]),
        )
        .await
        .is_err());
        assert!(presentation_thumb(
            State(cast.st.clone()),
            HeaderMap::new(),
            Path((id.clone(), 0)),
            query(&[]),
        )
        .await
        .is_err());
    }

    // The minimal PPTX builder (the core test suite's,
    // trimmed to text-only slides): one slide per text.
    // Each slide's textbox carries real geometry and a
    // per-slide fill, so the slides render differently.
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn build_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        let mut central: Vec<u8> = Vec::new();
        for (name, data) in entries {
            let crc = crc32(data);
            let size = data.len() as u32;
            let offset = out.len() as u32;
            let name = name.as_bytes();
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0x21u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name);
            out.extend_from_slice(data);
            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0x21u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name);
        }
        let cd_start = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_start.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    const RELS_NS: &str =
        "http://schemas.openxmlformats.org/package/2006/relationships";
    const REL_T: &str =
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

    fn rels_xml(rels: &[(&str, &str, &str)]) -> String {
        let mut s = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"{RELS_NS}\">"
        );
        for (id, ty, target) in rels {
            s.push_str(&format!(
                "<Relationship Id=\"{id}\" Type=\"{REL_T}/{ty}\" Target=\"{target}\"/>"
            ));
        }
        s.push_str("</Relationships>");
        s
    }

    fn deck_bytes(slides: &[&str]) -> Vec<u8> {
        let n = slides.len();
        let mut ct = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
             <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
             <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
             <Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>",
        );
        for i in 1..=n {
            ct.push_str(&format!(
                "<Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
            ));
        }
        ct.push_str(
            "<Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>\
             <Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>\
             <Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>\
             </Types>",
        );
        let mut sld_ids = String::new();
        let mut pres_rels: Vec<(String, String, String)> = vec![(
            "rId1".into(),
            "slideMaster".into(),
            "slideMasters/slideMaster1.xml".into(),
        )];
        for i in 1..=n {
            sld_ids.push_str(&format!(
                "<p:sldId id=\"{}\" r:id=\"rId{}\"/>",
                255 + i,
                i + 1
            ));
            pres_rels.push((
                format!("rId{}", i + 1),
                "slide".into(),
                format!("slides/slide{i}.xml"),
            ));
        }
        let pres = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
             xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
             <p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
             <p:sldIdLst>{sld_ids}</p:sldIdLst>\
             <p:sldSz cx=\"9144000\" cy=\"5143500\"/></p:presentation>"
        );
        let pres_rels_refs: Vec<(&str, &str, &str)> = pres_rels
            .iter()
            .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
            .collect();
        let mut parts: Vec<(String, Vec<u8>)> = vec![
            ("[Content_Types].xml".into(), ct.into_bytes()),
            (
                "_rels/.rels".into(),
                rels_xml(&[("rId1", "officeDocument", "ppt/presentation.xml")])
                    .into_bytes(),
            ),
            ("ppt/presentation.xml".into(), pres.into_bytes()),
            (
                "ppt/_rels/presentation.xml.rels".into(),
                rels_xml(&pres_rels_refs).into_bytes(),
            ),
        ];
        for (i, text) in slides.iter().enumerate() {
            let idx = i + 1;
            // Real geometry + a per-slide fill: the pre-XQ shape
            // carried no <p:spPr> at all, so the renderer had
            // nowhere to place the text and every slide rendered
            // the same blank image (the thumb test's assert_ne
            // could never hold). Position and fill differ per
            // slide on top of the text, so two slides render
            // differently even where a font lacks the glyphs.
            let (off_y, fill) = match idx {
                1 => (914400, "D32F2F"),
                2 => (3657600, "1976D2"),
                _ => (914400 + (idx as i64 - 1) * 1828800, "388E3C"),
            };
            let slide = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                 <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
                 xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
                 <p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"TextBox\"/><p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr>\
                 <p:spPr><a:xfrm><a:off x=\"914400\" y=\"{off_y}\"/><a:ext cx=\"7315200\" cy=\"1828800\"/></a:xfrm>\
                 <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>\
                 <a:solidFill><a:srgbClr val=\"{fill}\"/></a:solidFill></p:spPr>\
                 <p:txBody><a:bodyPr wrap=\"square\"/><a:lstStyle/><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>\
                 </p:spTree></p:cSld></p:sld>"
            );
            parts.push((format!("ppt/slides/slide{idx}.xml"), slide.into_bytes()));
            parts.push((
                format!("ppt/slides/_rels/slide{idx}.xml.rels"),
                rels_xml(&[(
                    "rId1",
                    "slideLayout",
                    "../slideLayouts/slideLayout1.xml",
                )])
                .into_bytes(),
            ));
        }
        parts.push((
            "ppt/slideLayouts/slideLayout1.xml".into(),
            "<p:sldLayout xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>"
                .as_bytes()
                .to_vec(),
        ));
        parts.push((
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(),
            rels_xml(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")])
                .into_bytes(),
        ));
        parts.push((
            "ppt/slideMasters/slideMaster1.xml".into(),
            "<p:sldMaster xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>"
                .as_bytes()
                .to_vec(),
        ));
        parts.push((
            "ppt/slideMasters/_rels/slideMaster1.xml.rels".into(),
            rels_xml(&[("rId1", "theme", "../theme/theme1.xml")]).into_bytes(),
        ));
        parts.push((
            "ppt/theme/theme1.xml".into(),
            "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"/>"
                .as_bytes()
                .to_vec(),
        ));
        build_zip(&parts)
    }
}
