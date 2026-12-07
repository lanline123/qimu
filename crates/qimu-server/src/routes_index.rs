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
pub(crate) struct BranchQuery {
    branch: Option<String>,
}

pub(crate) fn resolved_entries(st: &St, commit: &CommitRec) -> Vec<Value> {
    resolved_entries_for(st, &commit.entries)
}

pub(crate) fn resolved_entries_for(st: &St, entries: &[IndexEntry]) -> Vec<Value> {
    resolved_entries_impl(st, entries)
}

pub(crate) fn resolved_entries_impl(st: &St, entries: &[IndexEntry]) -> Vec<Value> {
    let store = st.store.lock().unwrap();
    entries
        .iter()
        .map(|e| {
            let unit = store.get_unit(&e.unit_id.0).ok();
            let rend = store.get_rendition(&e.rendition_id.0).ok();
            let resolved = store.resolve_entry_version(e).ok().flatten();
            let locked_id = match &e.policy {
                EntryPolicy::Locked { version_id } => Some(version_id.0.clone()),
                _ => None,
            };
            let substituted = match (&locked_id, &resolved) {
                (Some(lid), Some(v)) => &v.id != lid,
                _ => false,
            };
            // unit_name presentation language: the entry's
            // rendition language (`rend.lang`).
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
    let (index, branches, tags, head, _guest_item) = match auth(&st, &headers) {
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
    // source chain, at the item's frozen commit; named
    // sessions keep the index-layer face. Both resolve the
    // entries by their own policy (the publish-pin layer was
    // retired with the legacy showroom anchor, line R6).
    let entries = match &head {
        Some(c) => Some(resolved_entries(&st, c)),
        None => None,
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
    // The managed-file manifest rides inside the product (line
    // ZD rebuilt the family on the canonical model); the gate
    // below runs on the final, embedded bytes.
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
    let st_blk = st.clone();
    let user_blk = user.clone();
    let entries_blk = commit.entries.clone();
    let source_blk = source;
    let kind_blk = kind.to_string();
    let include_notes = req.include_notes.unwrap_or(false);
    let (deck, manifest, page_count) = tokio::task::spawn_blocking(move || {
        build_export_asof(
            &st_blk,
            Some(&user_blk),
            &entries_blk,
            Some(source_blk),
            &kind_blk,
            include_notes,
            as_of,
        )
    })
    .await
    .map_err(|e| bad(e.to_string()))??;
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

