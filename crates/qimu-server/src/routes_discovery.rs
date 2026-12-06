use super::*;

// ---------------- LAN discovery (§4: clients auto-find servers) -------

/// UDP port answering discovery broadcasts; the HTTP port stays 8730.
pub(crate) const DISCOVERY_PORT: u16 = 8731;
pub(crate) const DISCOVERY_MAGIC: &[u8] = b"QIMU_DISCOVER_V1";

pub(crate) fn machine_name() -> String {
    std::env::var("QIMU_SERVER_NAME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string())
        .or_else(|| {
            std::env::var("HOSTNAME")
                .or_else(|_| std::env::var("COMPUTERNAME"))
                .ok()
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_else(|| "启幕服务器".to_string())
}

/// The discovery protocol core: a `QIMU_DISCOVER_V1` datagram earns a
/// JSON hello naming this server and its HTTP port; anything else earns
/// silence. Pure, so the protocol is unit-testable without a network.
pub(crate) fn discovery_reply(payload: &[u8], http_port: u16) -> Option<String> {
    if payload != DISCOVERY_MAGIC {
        return None;
    }
    Some(
        json!({
            "app": "qimu",
            "name": machine_name(),
            "port": http_port,
            "version": env!("CARGO_PKG_VERSION"),
            "apiVersion": API_VERSION,
            "caps": server_caps(),
        })
        .to_string(),
    )
}

/// Answer discovery broadcasts with a unicast JSON hello so clients on
/// the LAN can list this server without knowing its address.
/// Best-effort: any failure is logged and never affects the HTTP service.
/// Hourly beat for the pending-submission retention sweep
/// (the startup pass runs inline in main). One hour is far
/// below the day-granularity of the retention window, so the
/// effective expiry lag stays within an hour of the deadline.
pub(crate) async fn submission_ttl_task(st: St) {
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
    tick.tick().await; // the immediate first tick stands in for the startup pass
    loop {
        tick.tick().await;
        let (swept, orphans) = {
            let store = st.store.lock().unwrap();
            (
                store.sweep_expired_submissions(qimu_core::auth::now_ms()),
                // Orphan staging sweep (audit F10): the
                // expiry sweep above is row-driven and can
                // never see staging whose row never existed
                // or is already terminal. The startup pass
                // for this runs inside Store::open's
                // best-effort tier; this hourly beat is the
                // long-running counterpart. Best-effort by
                // contract — it logs removals itself and
                // never fails.
                store.sweep_orphan_submission_staging(qimu_core::auth::now_ms()),
            )
        };
        match swept {
            Ok(ids) if !ids.is_empty() => {
                println!(
                    "投稿过期清扫：{} 份待审投稿已过期，暂存已清理",
                    ids.len()
                );
            }
            Ok(_) => {}
            Err(e) => eprintln!("投稿过期清扫失败：{e}"),
        }
        if !orphans.is_empty() {
            println!(
                "投稿暂存孤儿清扫：{} 个无主暂存目录已删除",
                orphans.len()
            );
        }
    }
}

pub(crate) async fn discovery_task(http_port: u16) {
    let sock = match tokio::net::UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT)).await {
        Ok(s) => s,
        Err(e) => {
            eprintln!("discovery: cannot bind UDP {DISCOVERY_PORT}: {e}");
            return;
        }
    };
    println!("qimu-server discovery on udp://0.0.0.0:{DISCOVERY_PORT}");
    let mut buf = [0u8; 512];
    loop {
        match sock.recv_from(&mut buf).await {
            Ok((n, src)) => {
                if let Some(hello) = discovery_reply(&buf[..n], http_port) {
                    let _ = sock.send_to(hello.as_bytes(), src).await;
                }
            }
            Err(e) => {
                eprintln!("discovery: recv error: {e}");
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
        }
    }
}

#[cfg(test)]
mod discovery_tests {
    use super::*;

    #[test]
    fn magic_gets_a_hello() {
        let hello = discovery_reply(DISCOVERY_MAGIC, 8730).expect("reply");
        let v: Value = serde_json::from_str(&hello).unwrap();
        assert_eq!(v["app"], "qimu");
        assert_eq!(v["port"], 8730);
        assert!(v["name"].as_str().is_some_and(|n| !n.is_empty()));
        assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn anything_else_gets_silence() {
        assert!(discovery_reply(b"QIMU_DISCOVER_V2", 8730).is_none());
        assert!(discovery_reply(b"", 8730).is_none());
        assert!(discovery_reply(b" QIMU_DISCOVER_V1", 8730).is_none());
    }
}

#[cfg(test)]
mod collaboration_tests {
    use super::*;

    fn user(id: &str, name: &str, role: &str, disabled: bool) -> UserRec {
        UserRec {
            id: id.into(),
            username: name.into(),
            display_name: name.into(),
            dept_id: Some("dept".into()),
            role: role.into(),
            disabled,
            must_change_password: false,
        }
    }

    /// The group-targeted share channel's current landing
    /// (line VX): the group-space read model behind the
    /// retired /v1/group-space endpoint (`group_space_items`)
    /// was deleted with that endpoint — the group zone now
    /// presents group-SCOPE publications, and group shares
    /// land in the inbox instead. `list_inbox`'s group arm
    /// composes exactly these live predicates: the share is
    /// not the user's own, it targets a custom group the
    /// user belongs to, it is unexpired, and its item is
    /// still valid. The group-share tests below assert reach
    /// through that composition rather than the retired
    /// space-shaped aggregation, which has no successor.
    fn group_shares_landing(store: &Store, user: &UserRec) -> Vec<Value> {
        store
            .list_shares()
            .unwrap()
            .into_iter()
            .filter(|s| {
                s["from_user"] != user.id
                    && s["target_kind"] == "group"
                    && store
                        .custom_group_members(s["target_id"].as_str().unwrap_or(""))
                        .unwrap()
                        .iter()
                        .any(|m| m == &user.id)
                    && !share_expired(s)
                    && share_item_still_valid(store, user, s).unwrap()
            })
            .collect()
    }

    #[test]
    fn members_cannot_enumerate_org_contacts() {
        let departments = vec![DeptRec {
            id: "dept".into(),
            name: "技术部".into(),
            parent_id: None,
        }];
        let users = vec![user("u1", "alice", "member", false)];
        assert!(contact_rows("member", &departments, users, "").is_empty());
    }

    #[test]
    fn admins_get_filtered_enabled_contacts() {
        let departments = vec![DeptRec {
            id: "dept".into(),
            name: "技术部".into(),
            parent_id: None,
        }];
        let users = vec![
            user("u1", "alice", "member", false),
            user("u2", "bob", "member", true),
        ];
        let rows = contact_rows("dept_admin", &departments, users, "ali");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], "u1");
        assert_eq!(rows[0]["dept_name"], "技术部");
    }

    struct TestDir(std::path::PathBuf);

    impl TestDir {
        fn new() -> Self {
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            Self(
                std::env::temp_dir()
                    .join(format!("qimu-server-test-{}-{nonce}", std::process::id())),
            )
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn group_share_requires_membership_and_reaches_only_members() {
        let dir = TestDir::new();
        let store = Store::open(&dir.0).unwrap();
        store.ensure_seed("test-password").unwrap();
        let alice = store
            .create_user("alice", "Alice", "test-password", None, "member")
            .unwrap();
        let bob = store
            .create_user("bob", "Bob", "test-password", None, "member")
            .unwrap();
        let outsider = store
            .create_user("outsider", "Outsider", "test-password", None, "member")
            .unwrap();
        let group_id = store.create_custom_group(&alice.id, "项目组").unwrap();
        store.add_custom_group_member(&group_id, &bob.id).unwrap();

        assert!(validate_share_target(&store, &alice, "group", &group_id).is_ok());
        assert!(validate_share_target(&store, &bob, "group", &group_id).is_ok());
        let denied = validate_share_target(&store, &outsider, "group", &group_id).unwrap_err();
        assert_eq!(denied.0, StatusCode::FORBIDDEN);

        let item = store
            .insert_showroom(
                "演示稿",
                "",
                None,
                None,
                "Alice",
                "live",
                None,
                qimu_core::store::SCOPE_ORG_PUBLIC,
            )
            .unwrap();
        store
            .create_share(
                "showroom",
                &item.id,
                &item.title,
                &alice.id,
                "group",
                &group_id,
                "请查收",
            )
            .unwrap();

        let bob_landing = group_shares_landing(&store, &bob);
        assert_eq!(bob_landing.len(), 1);
        assert_eq!(bob_landing[0]["item_id"], item.id);
        assert_eq!(bob_landing[0]["note"], "请查收");
        assert!(group_shares_landing(&store, &outsider).is_empty());
    }

    #[test]
    fn unit_and_index_group_shares_reach_members_and_validate() {
        let dir = TestDir::new();
        let store = Store::open(&dir.0).unwrap();
        store.ensure_seed("test-password").unwrap();
        let alice = store
            .create_user("alice", "Alice", "test-password", None, "member")
            .unwrap();
        let bob = store
            .create_user("bob", "Bob", "test-password", None, "member")
            .unwrap();
        let outsider = store
            .create_user("outsider", "Outsider", "test-password", None, "member")
            .unwrap();
        let team = store.create_custom_group(&alice.id, "项目组").unwrap();
        store.add_custom_group_member(&team, &bob.id).unwrap();

        // The content group is visible to none of them through
        // capabilities, so only a share can grant access.
        let content = store.create_group("内容组").unwrap();
        let unit = store
            .create_unit("内容块", None, &content.id, "Alice", "zh", "")
            .unwrap();
        let index = store
            .create_index("索引", None, &content.id, "Alice", "private", Vec::new())
            .unwrap();
        assert!(!store.unit_access(&bob, &unit).unwrap());
        assert!(!store.index_access(&bob, &index).unwrap());

        store
            .create_share(
                "unit",
                &unit.id,
                &unit.name,
                &alice.id,
                "group",
                &team,
                "",
            )
            .unwrap();
        store
            .create_share(
                "index",
                &index.id,
                &index.name,
                &alice.id,
                "group",
                &team,
                "",
            )
            .unwrap();

        // Both kinds land for the member; the share itself
        // grants him read access; the outsider gets neither.
        let bob_landing = group_shares_landing(&store, &bob);
        assert_eq!(bob_landing.len(), 2);
        let kinds: Vec<&str> = bob_landing
            .iter()
            .map(|i| i["item_kind"].as_str().unwrap())
            .collect();
        assert!(kinds.contains(&"unit") && kinds.contains(&"index"));
        assert!(store.unit_access(&bob, &unit).unwrap());
        assert!(store.index_access(&bob, &index).unwrap());
        assert!(group_shares_landing(&store, &outsider).is_empty());
        assert!(!store.unit_access(&outsider, &unit).unwrap());

        // Once the unit is trashed, its share stops validating
        // and no longer lands; the index share is unaffected.
        store
            .trash_add("unit", &unit.id, &unit.name, "", &alice.id)
            .unwrap();
        let bob_landing = group_shares_landing(&store, &bob);
        let remaining: Vec<&str> = bob_landing
            .iter()
            .map(|i| i["item_kind"].as_str().unwrap())
            .collect();
        assert_eq!(remaining, vec!["index"]);
    }

    #[test]
    fn group_share_expiry_closes_and_code_claims_reach() {
        let dir = TestDir::new();
        let store = Store::open(&dir.0).unwrap();
        store.ensure_seed("test-password").unwrap();
        let alice = store
            .create_user("alice", "Alice", "test-password", None, "member")
            .unwrap();
        let bob = store
            .create_user("bob", "Bob", "test-password", None, "member")
            .unwrap();
        let outsider = store
            .create_user("outsider", "Outsider", "test-password", None, "member")
            .unwrap();
        let group_id = store.create_custom_group(&alice.id, "项目组").unwrap();
        store.add_custom_group_member(&group_id, &bob.id).unwrap();
        let item = store
            .insert_showroom(
                "演示稿",
                "",
                None,
                None,
                "Alice",
                "live",
                None,
                "private",
            )
            .unwrap();
        let now = qimu_core::auth::now_ms();

        // A live coded group share reaches members and carries
        // an 8-char unambiguous code.
        let (live_id, live_code) = store
            .create_share_coded(
                "showroom",
                &item.id,
                &item.title,
                &alice.id,
                "group",
                &group_id,
                "",
                now + 60_000,
            )
            .unwrap();
        assert_eq!(live_code.len(), 8);
        assert!(live_code
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()));
        assert!(!live_code.chars().any(|c| "0O1IL".contains(c)));
        let bob_landing = group_shares_landing(&store, &bob);
        assert_eq!(bob_landing.len(), 1);
        assert_eq!(bob_landing[0]["code"], live_code);

        // An already-expired share is closed from birth:
        // it never lands and grants no access — a code claim
        // on it changes nothing.
        let (dead_id, dead_code) = store
            .create_share_coded(
                "showroom",
                &item.id,
                &item.title,
                &alice.id,
                "group",
                &group_id,
                "",
                now - 1_000,
            )
            .unwrap();
        assert_ne!(live_code, dead_code);
        assert_eq!(group_shares_landing(&store, &bob).len(), 1);
        let shares = store.list_shares().unwrap();
        let dead = shares.iter().find(|s| s["id"] == dead_id).unwrap();
        assert!(share_expired(dead));
        let live = shares.iter().find(|s| s["id"] == live_id).unwrap();
        assert!(!share_expired(live));
        store.claim_share(&dead_id, &outsider.id).unwrap();
        assert!(!store.showroom_item_access(&outsider, &item).unwrap());

        // Claiming the live share by code makes it reach the
        // claimer like a targeted recipient.
        store.claim_share(&live_id, &outsider.id).unwrap();
        assert!(store.showroom_item_access(&outsider, &item).unwrap());
    }

    #[test]
    fn showroom_rejects_tags_from_non_main_branches() {
        let dir = TestDir::new();
        let store = Store::open(&dir.0).unwrap();
        let group = store.create_group("技术").unwrap();
        let index = store
            .create_index("索引", None, &group.id, "admin", "private", Vec::new())
            .unwrap();
        let main_tag = store.create_tag(&index.id, "main", "1.0.0").unwrap();
        store.create_branch(&index.id, "draft", "main", "admin").unwrap();
        let draft_tag = store.create_tag(&index.id, "draft", "1.0.0").unwrap();

        assert_eq!(
            showroom_source_commit(&store, &index.id, Some(&main_tag.id)).unwrap(),
            main_tag.commit_id
        );
        assert_eq!(
            showroom_source_commit(&store, &index.id, None).unwrap(),
            main_tag.commit_id
        );
        assert_eq!(
            showroom_source_commit(&store, &index.id, Some(&draft_tag.id)),
            Err("只能推送主分支的发布版本".into())
        );
    }
}

