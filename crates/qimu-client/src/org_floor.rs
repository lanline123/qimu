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

/// Which of the floor's source reads have landed complete
/// at least once in this identity session (audit fix,
/// pagination round): the share inbox and my teams are
/// single GETs, so landing is completeness; the group
/// bucket is cursor-paginated, so only its final page
/// counts. `persist_org_floor` overwrites a face only
/// when its inputs are complete — an incomplete face
/// (never landed, or a pagination sequence that failed
/// mid-way) keeps the value already on disk instead of
/// letting a partial or not-yet-derived list become the
/// floor. Reset with the rest of the account state in
/// `clear_account_state`, beside the floor's own forget.
#[derive(Clone, Copy, Default)]
pub(super) struct OrgFloorCompleteness {
    pub(super) inbox: bool,
    pub(super) group_bucket: bool,
    pub(super) my_teams: bool,
}

/// The three lists one persist writes: the current
/// in-memory list for each face whose inputs landed
/// complete, the previously persisted list for each face
/// that has not. The group-spaces face derives from the
/// group bucket grouped under my teams, so it is complete
/// only when both inputs are. A face with no previous
/// value writes empty — nothing complete was ever known.
fn org_floor_merge(
    old: Option<(Vec<Value>, Vec<Value>, Vec<Value>)>,
    complete: OrgFloorCompleteness,
    inbox: &[Value],
    group_spaces: &[Value],
    my_teams: &[Value],
) -> (Vec<Value>, Vec<Value>, Vec<Value>) {
    let (old_inbox, old_spaces, old_teams) = old.unwrap_or_default();
    (
        if complete.inbox { inbox.to_vec() } else { old_inbox },
        if complete.group_bucket && complete.my_teams {
            group_spaces.to_vec()
        } else {
            old_spaces
        },
        if complete.my_teams { my_teams.to_vec() } else { old_teams },
    )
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
    /// Legacy guest records own no floor: the three faces
    /// are identity-bound and an unlogged client has none.
    fn org_floor_owner(&self) -> Option<(String, String)> {
        let c = self.active.and_then(|i| self.conns.get(i))?;
        if c.username.trim().is_empty() {
            return None;
        }
        Some((c.url.clone(), c.username.clone()))
    }

    /// Persist the three faces' lists as this owner's
    /// floor. Called from each of the three sweep landing
    /// arms right after a successful assignment. A face
    /// writes its in-memory list only once its inputs have
    /// landed complete this session
    /// (`OrgFloorCompleteness`); a face that has not — the
    /// group bucket still paginating or failed mid-way,
    /// teams not yet landed under it, the inbox not yet
    /// read — keeps the value already on disk, so one
    /// face's landing can never persist another face's
    /// partial result over its last complete floor.
    pub(super) fn persist_org_floor(&self) {
        let Some((server, account)) = self.org_floor_owner() else {
            return;
        };
        let old = std::fs::read_to_string(org_floor_path())
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|body| org_floor_pick(&body, &server, &account));
        let (inbox, group_spaces, my_teams) = org_floor_merge(
            old,
            self.org_floor_complete,
            &self.inbox,
            &self.group_spaces,
            &self.my_teams,
        );
        let body = org_floor_body(
            &server,
            &account,
            org_floor_now_ms(),
            &inbox,
            &group_spaces,
            &my_teams,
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
    fn merge_keeps_old_faces_until_their_inputs_complete() {
        let old = (
            vec![json!({ "id": "old-inbox" })],
            vec![json!({ "id": "old-spaces" })],
            vec![json!({ "id": "old-teams" })],
        );
        let current = [json!({ "id": "new" })];
        // Nothing complete: a landing on any one face must
        // not persist the others' partial lists.
        let merged = org_floor_merge(
            Some(old.clone()),
            OrgFloorCompleteness::default(),
            &current,
            &current,
            &current,
        );
        assert_eq!(merged, old);
        // Group bucket complete but teams not: the derived
        // spaces still keep the old floor.
        let merged = org_floor_merge(
            Some(old.clone()),
            OrgFloorCompleteness {
                inbox: true,
                group_bucket: true,
                my_teams: false,
            },
            &current,
            &current,
            &current,
        );
        assert_eq!(merged.0, current);
        assert_eq!(merged.1, old.1);
        assert_eq!(merged.2, old.2);
        // All complete: current lists win, empty included.
        let merged = org_floor_merge(
            Some(old),
            OrgFloorCompleteness {
                inbox: true,
                group_bucket: true,
                my_teams: true,
            },
            &[],
            &current,
            &current,
        );
        assert!(merged.0.is_empty());
        assert_eq!(merged.1, current);
        assert_eq!(merged.2, current);
        // No old floor and nothing complete: empty, never
        // the partial current lists.
        let merged = org_floor_merge(
            None,
            OrgFloorCompleteness::default(),
            &current,
            &current,
            &current,
        );
        assert!(merged.0.is_empty() && merged.1.is_empty() && merged.2.is_empty());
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
