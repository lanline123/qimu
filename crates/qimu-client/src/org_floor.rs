//! 组织三面垫底：分享给我的 / 群组空间 / 我的团队的「最后成功
//! 列表」落盘（用户裁定 2026-12-04，与演示墙缓存垫底同界）。
//!
//! The three organization faces (share inbox, group spaces, my
//! teams) are pure in-memory sweep results: a client restart —
//! or a logout — used to zero them, so with the server down the
//! faces were indistinguishable from "never connected". This
//! module persists the last successfully landed lists to one
//! small JSON file beside client-settings.json and fills any
//! still-empty face back from it (startup, the refresh sweep's
//! local-fallback arms, failed landings).
//!
//! The floor is a *presentation cache only*: the rows keep
//! their organization ownership, nothing here writes them into
//! the local library, and a successful sweep landing always
//! overwrites the floor with the live lists. The file holds a
//! single (server, account) owner's lists — the identity the
//! client is currently in — and `clear_account_state` (the one
//! funnel every login / logout / connection switch passes
//! through) forgets it, so no account ever inherits another's
//! floor. Staleness boundary, same as the showroom cache: while
//! offline the client cannot learn of a withdrawn share or a
//! dissolved group; filled rows carry no per-row stale mark.

use super::*;

fn org_floor_path() -> std::path::PathBuf {
    qimu_home().join("org-lists-floor.json")
}

/// Forget the persisted floor. Called from
/// `clear_account_state`, beside the in-memory clears of the
/// same three faces.
pub(super) fn org_floor_forget() {
    let _ = std::fs::remove_file(org_floor_path());
}

fn org_floor_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Serialize one owner's three lists into the floor body.
fn org_floor_body(
    server: &str,
    account: &str,
    saved_ms: u64,
    inbox: &[Value],
    group_spaces: &[Value],
    my_teams: &[Value],
) -> Value {
    json!({
        "server": server,
        "account": account,
        "saved_ms": saved_ms,
        "inbox": inbox,
        "group_spaces": group_spaces,
        "my_teams": my_teams,
    })
}

/// Read the three lists out of a floor body, but only for the
/// exact (server, account) owner asking — a body left by any
/// other identity yields nothing.
fn org_floor_pick(
    body: &Value,
    server: &str,
    account: &str,
) -> Option<(Vec<Value>, Vec<Value>, Vec<Value>)> {
    if body.get("server").and_then(Value::as_str) != Some(server)
        || body.get("account").and_then(Value::as_str) != Some(account)
    {
        return None;
    }
    let arr = |key: &str| {
        body.get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    Some((arr("inbox"), arr("group_spaces"), arr("my_teams")))
}

impl App {
    /// The (server, account) identity the floor belongs to:
    /// the active connection's persisted login name. Available
    /// in every state the floor is consulted in — including a
    /// restart whose validation failed (the connection record
    /// keeps its username even when the server never answered).
    /// Anonymous connections own no floor: the three faces are
    /// identity-bound and a guest session has none of them.
    fn org_floor_owner(&self) -> Option<(String, String)> {
        let c = self.active.and_then(|i| self.conns.get(i))?;
        if c.anon || c.username.trim().is_empty() {
            return None;
        }
        Some((c.url.clone(), c.username.clone()))
    }

    /// Persist the three faces' current in-memory lists as
    /// this owner's floor. Called from each of the three sweep
    /// landing arms right after a successful assignment: the
    /// in-memory lists are the session's best knowledge (fresh
    /// values where landed, floor values where filled), so
    /// writing all three mirrors them faithfully.
    pub(super) fn persist_org_floor(&self) {
        let Some((server, account)) = self.org_floor_owner() else {
            return;
        };
        let body = org_floor_body(
            &server,
            &account,
            org_floor_now_ms(),
            &self.inbox,
            &self.group_spaces,
            &self.my_teams,
        );
        let dir = qimu_home();
        let _ = std::fs::create_dir_all(&dir);
        let _ = craft_atomic::atomic_write(
            &org_floor_path(),
            serde_json::to_string(&body).unwrap_or_default().as_bytes(),
        );
    }

    /// Fill any of the three faces that is currently empty
    /// from the persisted floor. Fill-if-empty, the same rule
    /// as `backfill_showroom_from_cache`: a face holding live
    /// (or same-session) data is never overwritten by the older
    /// disk copy.
    pub(super) fn backfill_org_lists_floor(&mut self) {
        if !self.inbox.is_empty()
            && !self.group_spaces.is_empty()
            && !self.my_teams.is_empty()
        {
            return;
        }
        let Some((server, account)) = self.org_floor_owner() else {
            return;
        };
        let Ok(text) = std::fs::read_to_string(org_floor_path()) else {
            return;
        };
        let Ok(body) = serde_json::from_str::<Value>(&text) else {
            return;
        };
        let Some((inbox, group_spaces, my_teams)) =
            org_floor_pick(&body, &server, &account)
        else {
            return;
        };
        if self.inbox.is_empty() {
            self.inbox = inbox;
        }
        if self.group_spaces.is_empty() {
            self.group_spaces = group_spaces;
        }
        if self.my_teams.is_empty() {
            self.my_teams = my_teams;
        }
    }
}

#[cfg(test)]
mod org_floor_tests {
    use super::*;

    fn sample_body() -> Value {
        org_floor_body(
            "http://192.168.1.10:8730",
            "alice",
            42,
            &[json!({ "id": "s1" })],
            &[json!({ "id": "g1" })],
            &[json!({ "id": "t1" })],
        )
    }

    #[test]
    fn pick_round_trips_for_the_owner() {
        let body = sample_body();
        let (inbox, spaces, teams) =
            org_floor_pick(&body, "http://192.168.1.10:8730", "alice")
                .expect("owner pick");
        assert_eq!(inbox.len(), 1);
        assert_eq!(spaces.len(), 1);
        assert_eq!(teams.len(), 1);
        assert_eq!(inbox[0]["id"], json!("s1"));
    }

    #[test]
    fn pick_refuses_any_other_identity() {
        let body = sample_body();
        assert!(org_floor_pick(&body, "http://192.168.1.10:8730", "bob").is_none());
        assert!(org_floor_pick(&body, "http://other:8730", "alice").is_none());
        assert!(org_floor_pick(&json!({}), "http://192.168.1.10:8730", "alice").is_none());
    }

    #[test]
    fn pick_tolerates_missing_faces_as_empty() {
        let body = json!({
            "server": "http://h:8730",
            "account": "alice",
            "inbox": [{ "id": "s1" }],
        });
        let (inbox, spaces, teams) =
            org_floor_pick(&body, "http://h:8730", "alice").expect("owner pick");
        assert_eq!(inbox.len(), 1);
        assert!(spaces.is_empty());
        assert!(teams.is_empty());
    }
}
