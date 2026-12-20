use super::*;
use qimu_core::store_org::OrgRole;

// ---------------- auth & profile ----------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LoginReq {
    username: String,
    password: String,
    /// Install-statistics carry (contract §4.2, carry point 1):
    /// optional — clients that omit the fields log in exactly
    /// as before and are simply not recorded.
    #[serde(default)]
    install_id: Option<String>,
    #[serde(default)]
    app_version: Option<String>,
    #[serde(default)]
    os: Option<String>,
    /// Business device id (user ruling 2026-12-20):
    /// distinguishes one account's machines for
    /// per-device share-claim cursors. Separate from
    /// the statistics installId above; optional —
    /// older clients omit it and keep the legacy
    /// shared-bucket behaviour.
    #[serde(default)]
    device_id: Option<String>,
}

pub(crate) async fn login(State(st): State<St>, headers: HeaderMap, Json(req): Json<LoginReq>) -> Api<Value> {
    let ip = peer_ip_str(&headers).unwrap_or_default();
    let guard_key = format!("{ip}|{}", req.username);
    // Failure throttle (audit M7): 10 consecutive failures lock
    // the (ip, username) pair for 5 minutes — online brute force
    // against a LAN host stops being free.
    {
        let now = qimu_core::auth::now_ms();
        let mut guard = st.login_guard.lock().unwrap();
        if guard.len() > 4096 {
            guard.retain(|_, (_, last_ms)| now - *last_ms < 3600 * 1000);
        }
        if let Some((fails, last_ms)) = guard.get(&guard_key) {
            if *fails >= 10 && now - last_ms < 5 * 60 * 1000 {
                return Err(err(
                    StatusCode::TOO_MANY_REQUESTS,
                    "登录失败次数过多，请 5 分钟后再试",
                ));
            }
        }
    }
    let carry = if req.install_id.as_deref().is_some_and(|s| !s.is_empty())
        || req.device_id.as_deref().is_some_and(|s| !s.is_empty())
    {
        Some(InstallCarry {
            install_id: req.install_id.as_deref().unwrap_or(""),
            app_version: req.app_version.as_deref().unwrap_or(""),
            os: req.os.as_deref().unwrap_or(""),
            device_id: req.device_id.as_deref().unwrap_or(""),
        })
    } else {
        None
    };
    let result = {
        let store = st.store.lock().unwrap();
        store.login_with_ip_carry(
            &req.username,
            &req.password,
            peer_ip_str(&headers).as_deref(),
            carry,
        )
    };
    match result {
        Ok((token, user)) => {
            st.login_guard.lock().unwrap().remove(&guard_key);
            // must_change_password rides both at the top level
            // and inside the user record (audit H6 contract):
            // while true, the client must force the change
            // dialog before anything else.
            Ok(Json(json!({
                "token": token,
                "must_change_password": user.must_change_password,
                "user": user,
            })))
        }
        Err(e) => {
            let mut guard = st.login_guard.lock().unwrap();
            let entry = guard.entry(guard_key).or_insert((0, 0));
            entry.0 += 1;
            entry.1 = qimu_core::auth::now_ms();
            Err(bad(e))
        }
    }
}

/// Guest session issuance is closed (user ruling 2026-12-20
/// 01:38, revoking the 01:25 guest-browsing ruling): guests
/// cannot access the server or see any content, so no new
/// guest token is ever minted. The route stays registered
/// and always refuses with the standing {error} envelope, so
/// an old client still holding the anonymous-entry path gets
/// a clear, parseable refusal instead of a bare 404 it would
/// report as "server unreachable". Stock guest tokens issued
/// before the revocation open nothing: every content door
/// refuses them (auth / auth_opt), and logout below still
/// lets a client drop one cleanly.
pub(crate) async fn guest_auth() -> Api<Value> {
    Err(err(
        StatusCode::UNAUTHORIZED,
        "游客无法访问服务器，请实名登录",
    ))
}

pub(crate) async fn logout(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    // Any live session may end itself — named, or a stock
    // guest session from before the revocation (dropping it
    // is how an old anonymous client disconnects cleanly).
    let token = bearer_token(&headers).ok_or_else(|| err(StatusCode::UNAUTHORIZED, "未登录"))?;
    let store = st.store.lock().unwrap();
    match store.session_by_token(&token) {
        Ok(Some(_)) => {}
        _ => return Err(err(StatusCode::UNAUTHORIZED, "未登录")),
    }
    store.logout(&token).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn me(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    // `me` stays open to a must-change session (audit H6): the
    // client reads the flag from here to raise the forced-change
    // dialog.
    let user = auth_allow_pending(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let profile: HashMap<String, String> =
        store.profile(&user.id).map_err(bad)?.into_iter().collect();
    Ok(Json(json!({ "user": user, "profile": profile })))
}

#[derive(Deserialize)]
pub(crate) struct ChangePasswordReq {
    current_password: String,
    new_password: String,
}

/// POST /v1/me/password — the one write door open to a
/// must-change-password session (audit H6 contract): the client
/// forces this dialog on login while the flag is set. Success
/// clears the flag, keeps the calling session, and revokes the
/// user's other sessions.
pub(crate) async fn change_password(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ChangePasswordReq>,
) -> Api<Value> {
    let user = auth_allow_pending(&st, &headers)?;
    let store = st.store.lock().unwrap();
    store
        .change_password(&user.id, &req.current_password, &req.new_password)
        .map_err(bad)?;
    if user.username == "admin" && user.must_change_password {
        let _ = std::fs::remove_file(st.data_dir.join("initial-admin.txt"));
    }
    if let Some(token) = bearer_token(&headers) {
        store
            .delete_other_sessions(&user.id, &token)
            .map_err(bad)?;
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct ProfileReq {
    // Profile writes upsert per key, so an absent map
    // honestly means "update nothing" (protocol field
    // discipline, main.rs).
    #[serde(default)]
    fields: HashMap<String, String>,
}

pub(crate) async fn put_profile(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ProfileReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    // Personal fields may not impersonate company placeholders
    // (audit L3): build_export fills company tokens from the
    // company profile first and personal fields second, so a
    // personal key named like a company token would overwrite
    // the company's value in the exporter's own decks. Company
    // keys are reserved; key/value sizes are capped.
    for (k, v) in &req.fields {
        if k.starts_with("company_")
            || qimu_core::personalize::COMPANY_FIELDS.contains(&k.as_str())
        {
            return Err(bad(format!("「{k}」是公司资料字段，不能写入个人资料")));
        }
        if k.chars().count() > 64 || v.chars().count() > 2000 {
            return Err(bad("资料字段过长"));
        }
    }
    let store = st.store.lock().unwrap();
    for (k, v) in &req.fields {
        store.set_profile_field(&user.id, k, v).map_err(bad)?;
    }
    Ok(Json(json!({ "ok": true })))
}

// ---------------- org / groups / settings ----------------

pub(crate) async fn org(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let departments = store.list_departments().map_err(bad)?;
    // Roster scope is enforced here, not left to the client
    // (identity model, user ruling 2026-12-20 — an
    // administrator sees and manages their own level and
    // below): a member gets no roster at all, a dept_admin
    // only the members at or below their levels, a super
    // the whole company. The coverage question is core's
    // `actor_admin_covers_user`, the same department set
    // every other level gate reads. (The department tree
    // itself stays readable by every named member: it is
    // the organisation's structure, needed to aim a
    // publication or a share, and carries no roster.)
    let users = match OrgRole::parse(&user.role) {
        OrgRole::Member => Value::Array(vec![]),
        OrgRole::Super => json!(store.list_users().map_err(bad)?),
        OrgRole::DeptAdmin => {
            let mut kept = Vec::new();
            for u in store.list_users().map_err(bad)? {
                if store.actor_admin_covers_user(&user, &u.id).map_err(bad)? {
                    kept.push(u);
                }
            }
            json!(kept)
        }
    };
    Ok(Json(json!({ "departments": departments, "users": users })))
}

/// GET /v1/org/audit — the organisation-management audit
/// trail (super only). Newest first, capped.
pub(crate) async fn org_audit(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if !OrgRole::parse(&user.role).is_super() {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    let rows = store.list_org_audit(200).map_err(bad)?;
    Ok(Json(json!({ "audit": rows })))
}

pub(crate) fn contact_rows(
    role: &str,
    departments: &[DeptRec],
    mut users: Vec<UserRec>,
    query: &str,
) -> Vec<Value> {
    if role == "member" {
        return Vec::new();
    }
    users.retain(|user| {
        !user.disabled
            && (query.is_empty()
                || user.display_name.to_lowercase().contains(query)
                || user.username.to_lowercase().contains(query))
    });
    users.truncate(50);
    users
        .into_iter()
        .map(|user| {
            let dept_name = user
                .dept_id
                .as_deref()
                .and_then(|id| departments.iter().find(|dept| dept.id == id))
                .map(|dept| dept.name.clone())
                .unwrap_or_default();
            json!({
                "id": user.id,
                "display_name": user.display_name,
                "username": user.username,
                "dept_id": user.dept_id,
                "dept_name": dept_name,
            })
        })
        .collect()
}

/// The contact list's level scope (identity model, user
/// ruling 2026-12-20): the picker is an administrator
/// surface (a member gets no roster at all), so it answers
/// to the administrator identity's scope — a super sees
/// the whole organisation, a dept_admin only the members
/// at or below their levels, never a peer subtree or a
/// level above their own. Filtering happens BEFORE
/// `contact_rows` truncates, so an out-of-scope name can
/// neither ride along nor crowd out an in-scope one.
pub(crate) fn scoped_contact_users(
    store: &Store,
    user: &UserRec,
    users: Vec<UserRec>,
) -> Result<Vec<UserRec>, (StatusCode, Json<Value>)> {
    match OrgRole::parse(&user.role) {
        OrgRole::Member => Ok(Vec::new()),
        OrgRole::Super => Ok(users),
        OrgRole::DeptAdmin => {
            let mut kept = Vec::new();
            for u in users {
                if store.actor_admin_covers_user(user, &u.id).map_err(bad)? {
                    kept.push(u);
                }
            }
            Ok(kept)
        }
    }
}

pub(crate) async fn org_contacts(
    State(st): State<St>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let departments = store.list_departments().map_err(bad)?;
    let query = q
        .get("q")
        .map(|q| q.trim().to_lowercase())
        .unwrap_or_default();
    let scoped = scoped_contact_users(
        &store,
        &user,
        store.list_users().map_err(bad)?,
    )?;
    let users = contact_rows(&user.role, &departments, scoped, &query);
    Ok(Json(json!({ "users": users })))
}

#[derive(Deserialize)]
pub(crate) struct DeptReq {
    name: String,
    parent_id: Option<String>,
}

pub(crate) async fn create_dept(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<DeptReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if !OrgRole::parse(&user.role).can_manage_org() {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    if let Some(pid) = req.parent_id.as_deref() {
        // Department scope (audit H1, same root as create_user;
        // identity model 2026-12-20): a dept_admin grows the
        // tree only at or below their own level — never at
        // the root, never under a peer or parent department.
        // The scope question itself is core's
        // `actor_can_manage_dept`, asked BEFORE existence:
        // a parent id outside the caller's scope and a
        // parent id that does not exist answer alike, so
        // the door is no existence oracle for other
        // departments. A super passes the scope question
        // everywhere and still gets the named cause below.
        if !store.actor_can_manage_dept(&user, pid).map_err(bad)? {
            return Err(forbidden());
        }
        if !store.list_departments().map_err(bad)?.iter().any(|d| d.id == pid) {
            return Err(bad("父部门不存在"));
        }
    } else if !OrgRole::parse(&user.role).is_super() {
        return Err(forbidden());
    }
    let d = store
        .audited_org_mutation(&user, "dept.create", || {
            let d = store.create_department(&req.name, req.parent_id.as_deref())?;
            let target = d.id.clone();
            Ok((d, target, req.name.clone()))
        })
        .map_err(bad)?;
    Ok(Json(json!(d)))
}

#[derive(Deserialize)]
pub(crate) struct CreateUserReq {
    username: String,
    display_name: String,
    password: String,
    dept_id: Option<String>,
    role: Option<String>,
}

pub(crate) async fn create_user(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<CreateUserReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let actor_role = OrgRole::parse(&user.role);
    if !actor_role.can_manage_org() {
        return Err(forbidden());
    }
    // Role ceiling (audit H1): the requested role is validated
    // as an enum and clamped by the caller's own role — only a
    // super may mint another super or a dept_admin; a dept_admin
    // mints members only, and only into their own department
    // subtree. The whole permit question — role ceiling and
    // department scope together — is core's
    // `actor_can_add_member` (relay-model foundation); core
    // create_user re-validates the role enum as the last line.
    let role = req.role.as_deref().unwrap_or("member");
    if !matches!(role, "member" | "dept_admin" | "super") {
        return Err(bad(format!("未知角色：{role}")));
    }
    let store = st.store.lock().unwrap();
    // A dept_admin's adds always land inside their own
    // department: a missing department in the request means
    // their own, never "no department".
    let dept_owned: Option<String> = match (req.dept_id.as_deref(), actor_role) {
        (None, OrgRole::DeptAdmin) => user.dept_id.clone(),
        (d, _) => d.map(str::to_string),
    };
    if !store
        .actor_can_add_member(&user, dept_owned.as_deref(), OrgRole::parse(role))
        .map_err(bad)?
    {
        return Err(forbidden());
    }
    let u = store
        .audited_org_mutation(&user, "user.create", || {
            let u = store.create_user(
                &req.username,
                &req.display_name,
                &req.password,
                dept_owned.as_deref(),
                role,
            )?;
            let target = u.id.clone();
            let detail = format!(
                "{} · {} · {}",
                u.username,
                role,
                dept_owned.as_deref().unwrap_or("")
            );
            Ok((u, target, detail))
        })
        .map_err(bad)?;
    Ok(Json(json!(u)))
}

#[derive(Deserialize)]
pub(crate) struct DisableReq {
    disabled: bool,
}

pub(crate) async fn disable_user(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<DisableReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    if OrgRole::parse(&user.role).is_super() {
        if id == user.id && req.disabled {
            return Err(bad("不能停用当前登录的超级管理员账号"));
        }
    } else {
        // Dept-admin path (audit G5, user ruling 2026-12-04):
        // a dept_admin disables/re-enables plain members of
        // their own subtree only — the permit question is
        // core's `actor_can_set_member_disabled`. A target
        // that does not exist reads as forbidden, not as an
        // existence leak.
        let target = store.user_by_id(&id).map_err(|_| forbidden())?;
        if !store
            .actor_can_set_member_disabled(&user, &target)
            .map_err(bad)?
        {
            return Err(forbidden());
        }
    }
    store
        .audited_org_mutation(
            &user,
            if req.disabled {
                "user.disable"
            } else {
                "user.enable"
            },
            || {
                store.set_user_disabled(&id, req.disabled)?;
                Ok(((), id.clone(), String::new()))
            },
        )
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct RenameDeptReq {
    name: String,
}

pub(crate) async fn rename_dept(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<RenameDeptReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if !OrgRole::parse(&user.role).can_manage_org() {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    if !store.actor_can_manage_dept(&user, &id).map_err(bad)? {
        return Err(forbidden());
    }
    store
        .audited_org_mutation(&user, "dept.rename", || {
            store.rename_department(&id, &req.name)?;
            Ok(((), id.clone(), req.name.clone()))
        })
        .map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct UpdateUserOrgReq {
    dept_id: Option<String>,
    role: String,
}

pub(crate) async fn update_user_org(
    State(st): State<St>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdateUserOrgReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if !OrgRole::parse(&user.role).is_super() {
        return Err(forbidden());
    }
    if id == user.id && req.role != "super" {
        return Err(bad("不能降级当前正在操作的超级管理员自身角色"));
    }
    let dept_opt = req
        .dept_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let store = st.store.lock().unwrap();
    let updated = store
        .audited_org_mutation(&user, "user.update_org", || {
            let updated = store.update_user_org(&id, dept_opt, &req.role)?;
            let detail = format!(
                "{} · {}",
                updated.role,
                updated.dept_id.as_deref().unwrap_or("")
            );
            Ok((updated, id.clone(), detail))
        })
        .map_err(bad)?;
    Ok(Json(json!(updated)))
}

pub(crate) async fn groups(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let visible = store.visible_groups(&user).map_err(bad)?;
    let all = store.list_groups().map_err(bad)?;
    let list: Vec<GroupRec> = match visible {
        None => all,
        Some(set) => all.into_iter().filter(|g| set.contains(&g.id)).collect(),
    };
    Ok(Json(json!({ "groups": list })))
}

#[derive(Deserialize)]
pub(crate) struct GroupReq {
    name: String,
}

pub(crate) async fn create_group(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<GroupReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    Ok(Json(json!(store.create_group(&req.name).map_err(bad)?)))
}

/// The grant list's level scope (identity model, user
/// ruling 2026-12-20): writing grants is super-only
/// (below), and reading them answers to the same
/// administrator scope as the roster — a super sees every
/// grant, a dept_admin only grants whose subject sits at
/// or below their levels (a department subject inside
/// their subtree, a user subject they cover), a member
/// none. Another subtree's capability map is that
/// level's business, not a peer administrator's.
pub(crate) fn scoped_grants(
    store: &Store,
    user: &UserRec,
    grants: Vec<GrantRec>,
) -> Result<Vec<GrantRec>, (StatusCode, Json<Value>)> {
    match OrgRole::parse(&user.role) {
        OrgRole::Member => Ok(Vec::new()),
        OrgRole::Super => Ok(grants),
        OrgRole::DeptAdmin => {
            let mut kept = Vec::new();
            for g in grants {
                let in_scope = match g.subject_type.as_str() {
                    "dept" => store
                        .actor_can_manage_dept(user, &g.subject_id)
                        .map_err(bad)?,
                    "user" => store
                        .actor_admin_covers_user(user, &g.subject_id)
                        .map_err(bad)?,
                    _ => false,
                };
                if in_scope {
                    kept.push(g);
                }
            }
            Ok(kept)
        }
    }
}

pub(crate) async fn grants(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role == "member" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    let grants = scoped_grants(&store, &user, store.list_grants().map_err(bad)?)?;
    Ok(Json(json!({ "grants": grants })))
}

#[derive(Deserialize)]
pub(crate) struct GrantReq {
    group_id: String,
    subject_type: String,
    subject_id: String,
    capability: String,
}

pub(crate) async fn add_grant(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<GrantReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    let g = store
        .add_grant(
            &req.group_id,
            &req.subject_type,
            &req.subject_id,
            &req.capability,
        )
        .map_err(bad)?;
    Ok(Json(json!(g)))
}

pub(crate) async fn company_profile(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let fields: HashMap<String, String> =
        store.company_profile().map_err(bad)?.into_iter().collect();
    Ok(Json(json!({ "fields": fields })))
}

pub(crate) async fn put_company_profile(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ProfileReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    for (k, v) in &req.fields {
        store.set_company_field(k, v).map_err(bad)?;
    }
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn languages(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let raw = store.get_setting("languages").map_err(bad)?;
    let langs: Value = raw
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!(["中文", "英语", "日语"]));
    // The languages with content in this library (language
    // priority, user ruling 2026-12-02): the settings
    // language manager refuses to delete these.
    let mut used_codes: Vec<String> = Vec::new();
    for raw_lang in store.languages_in_use().map_err(bad)? {
        let code = lang_code_of(&raw_lang);
        if !code.is_empty() && !used_codes.contains(&code) {
            used_codes.push(code);
        }
    }
    Ok(Json(json!({
        "languages": langs,
        "codes": load_language_codes(&store),
        "used_codes": used_codes,
        // The stored content-language preference rides
        // along (line L1), as on the local dispatcher's
        // own languages read.
        "content_language": store.content_language_preference(),
    })))
}

#[derive(Deserialize)]
pub(crate) struct LanguagesReq {
    languages: Vec<String>,
}

pub(crate) async fn put_languages(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<LanguagesReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    let mut languages: Vec<String> = Vec::with_capacity(req.languages.len());
    for raw_name in &req.languages {
        let name = raw_name.trim();
        if name.is_empty() {
            return Err(bad("语言名称不能为空"));
        }
        if !languages.iter().any(|existing| existing == name) {
            languages.push(name.to_string());
        }
    }
    if languages.is_empty() {
        return Err(bad("请至少保留一种内容语言"));
    }
    let store = st.store.lock().unwrap();
    if user.role != "super" {
        // Language module D1 (user ruling 2026-12-01): adding a
        // language from #105 is open to every signed-in user —
        // a write whose list still contains every existing
        // name is accepted from any role. Removals stay
        // super-only, as does the settings page's full edit.
        let raw = store.get_setting("languages").map_err(bad)?;
        let old: Vec<String> = raw
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_else(|| vec!["中文".into(), "英语".into(), "日语".into()]);
        if !old.iter().all(|name| languages.contains(name)) {
            return Err(forbidden());
        }
    }
    store
        .set_setting("languages", &json!(languages).to_string())
        .map_err(bad)?;
    // Base-language table (user ruling 2026-12-05 01:37):
    // a language that just entered the content list is
    // appended to the END of the base order; the response
    // names the appended codes so the caller can raise
    // the one merged light notice.
    let base_appended = store.sync_base_languages().map_err(bad)?;
    Ok(Json(json!({ "ok": true, "base_appended": base_appended })))
}

/// The base-language order (user ruling 2026-12-05
/// 01:37): a settings ordering SEPARATE from the
/// content-language priority — it governs only which
/// member of a binding set is the set's base version
/// (and the fallback presentation when the shown
/// language has no member). Codes are the wire form;
/// `names` carries each code's display name from the
/// content-language list for the settings card.
pub(crate) async fn base_languages(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    // Side-effect-free read (G-15, line L1), the local
    // dispatcher's own rule mirrored: this read persists
    // NOTHING — the completion it presents is computed in
    // memory by base_lang_order, and the stored table is
    // written at the write points (Store::open's baseline
    // build, put_languages above), never by a read.
    let raw = store.get_setting("languages").map_err(bad)?;
    let names: Vec<String> = raw
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| vec!["中文".into(), "英语".into(), "日语".into()]);
    let codes = store.base_lang_order();
    let disp: Vec<String> = codes
        .iter()
        .map(|c| {
            names
                .iter()
                .find(|n| lang_code_of(n) == *c)
                .cloned()
                .unwrap_or_else(|| c.clone())
        })
        .collect();
    // Canonical-only languages (line P): the local
    // dispatcher's own addition, mirrored so the settings
    // card behaves the same against the server's copy —
    // languages born in module page groups ride along as
    // not-yet-ranked, never auto-persisted by this read.
    let unsorted: Vec<String> = store
        .module_content_languages()
        .into_iter()
        .filter(|c| !codes.contains(c))
        .collect();
    let unsorted_disp: Vec<String> = unsorted
        .iter()
        .map(|c| {
            names
                .iter()
                .find(|n| lang_code_of(n) == *c)
                .cloned()
                .unwrap_or_else(|| c.clone())
        })
        .collect();
    Ok(Json(json!({
        "codes": codes,
        "names": disp,
        "unsorted_codes": unsorted,
        "unsorted_names": unsorted_disp,
    })))
}

#[derive(Deserialize)]
pub(crate) struct BaseLanguagesReq {
    codes: Vec<String>,
}

pub(crate) async fn put_base_languages(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<BaseLanguagesReq>,
) -> Api<Value> {
    let user = auth(&st, &headers)?;
    if user.role != "super" {
        return Err(forbidden());
    }
    let store = st.store.lock().unwrap();
    store.set_base_lang_order(&req.codes).map_err(bad)?;
    let codes = store.base_lang_order();
    Ok(Json(json!({ "ok": true, "codes": codes })))
}

/// The content-language preference (language spec
/// 2026-12-06 §二.2, line L1): a single-value setting of
/// its own — the toolbar Swap pick's only write, here on
/// the organization's copy while a session stands (the
/// local dispatcher serves the local library's own copy
/// otherwise; one preference per store, exactly like the
/// language list). The read reports the stored pick
/// (null before the first pick) beside the effective
/// value (the stored pick, or the content list's head
/// before the first pick — the pick's initial value).
pub(crate) async fn content_language(State(st): State<St>, headers: HeaderMap) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    Ok(Json(json!({
        "content_language": store.content_language_preference(),
        "effective": store.content_language(),
    })))
}

#[derive(Deserialize)]
pub(crate) struct ContentLanguageReq {
    code: String,
}

pub(crate) async fn put_content_language(
    State(st): State<St>,
    headers: HeaderMap,
    Json(req): Json<ContentLanguageReq>,
) -> Api<Value> {
    let _ = auth(&st, &headers)?;
    let store = st.store.lock().unwrap();
    let stored = store.set_content_language(&req.code).map_err(bad)?;
    Ok(Json(json!({ "ok": true, "content_language": stored })))
}
