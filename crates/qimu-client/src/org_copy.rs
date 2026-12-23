//! 服务器（组织）演示稿的本地侧域：删除遮蔽、落地/复制、管理员就地谓词
//! （impl App 自 org_copy.rs）。
//!
//! Organization content is never written back to the server
//! original by a member: to modify an organization deck, the
//! member lands it into the local library first
//! (`land_presentation` / `copy_presentation`) and edits the
//! local stock. The one in-place exception is an admin
//! account (`org_admin_in_place`), whose deck rename rides
//! the server's admin channel.
//!
//! DELETION splits by permission (user ruling
//! 2026-12-15, fifth item refined): an approved
//! publication belongs to the admin of its level or
//! above (org_public: super only; parent_org: a
//! dept_admin strictly above the submitter; dept tiers:
//! a covering dept_admin; group scope: the group owner /
//! covering dept_admin / super) and that admin's delete
//! takes it down for the whole organization (the
//! server's takedown door); the publisher's own delete
//! of the approved copy, and everyone else's, is a local
//! list removal — shadow it (`org_remove_local`), server
//! original untouched, and an already-cached copy stands
//! unaffected (deleting the cached copy itself is a
//! 我的库 action into the trash). Uncached, it is simply
//! gone from the list. The ONE client verdict every face
//! reads is `can_takedown_showroom_item` below, mirroring
//! core's `can_takedown_showroom`; the server stays the
//! word when the two disagree (a refusal lands as the
//! local removal).

use super::*;

/// A presentation copy's synchronous verdict (tail line
/// B): landed now (local), submitted (organization flight
/// in the air — success speaks at the landing), or failed
/// on the spot (the failure line already stands).
pub(super) enum CopyPresentationOutcome {
    Landed(String),
    Submitted,
    Failed,
}

impl App {
    /// Drop the locally shadowed server items from a freshly
    /// read live list (the refresh paths' assignment filter):
    /// a deck the user deleted through the local-removal path
    /// must not resurface when the server list is re-fetched.
    pub(super) fn org_unshadowed(&self, items: Vec<Value>) -> Vec<Value> {
        if self.org_shadowed.is_empty() {
            return items;
        }
        items
            .into_iter()
            .filter(|it| !self.org_shadowed.contains(&s(it, "id")))
            .collect()
    }

    /// Shadow a server item locally after its local removal:
    /// the wall lists drop it at once here, and the refresh
    /// paths' `org_unshadowed` filter keeps later fetches
    /// from bringing it back. The server original is
    /// untouched.
    pub(super) fn org_shadow_add(&mut self, item_id: &str) {
        if self.org_shadowed.insert(item_id.to_string()) {
            self.persist_org_shadowed();
        }
        self.showroom_live.retain(|it| s(it, "id") != item_id);
        self.showroom_pending.retain(|it| s(it, "id") != item_id);
        // The group walls derive from the group bucket
        // rows, not the live list: re-derive them under
        // the shadow, or a deleted group card stands.
        self.rebuild_group_spaces();
    }

    /// Lift a server item's local shadow (the local
    /// removal's undo): the item rejoins the live lists at
    /// the next refresh — nothing is fetched or restored
    /// here.
    pub(super) fn org_shadow_remove(&mut self, item_id: &str) {
        if self.org_shadowed.remove(item_id) {
            self.persist_org_shadowed();
        }
        // The group derivation reads the shadow set:
        // lifting it re-seats the group card at once.
        self.rebuild_group_spaces();
    }

    fn persist_org_shadowed(&self) {
        let arr: Vec<Value> = self
            .org_shadowed
            .iter()
            .map(|id| Value::String(id.clone()))
            .collect();
        save_client_settings(json!({ "org_shadowed_items": arr }));
    }

    /// The one locality criterion for showroom decks: a deck
    /// is LOCAL when this library's showroom table holds its
    /// row. The in-memory list is the fast path; behind a
    /// stale list the store itself is asked, so the verdict
    /// is the same fact the local dispatcher's ownership arms
    /// read (Store::get_showroom) — the funnel and the
    /// dispatcher can never disagree about which side owns a
    /// deck, and a deck the list merely forgot is never
    /// mistaken for a server deck. Every locality judgment in
    /// the client (the trash funnel's gates, the rename gate)
    /// goes through here.
    pub(super) fn showroom_is_local(&self, item_id: &str) -> bool {
        // A composite `show@release` id (a history row or a
        // wall shortcut) is judged by its BASE show: the
        // composite itself is never a showroom row, so
        // judging it verbatim read a local history version
        // as an organization deck and lit the landing /
        // favorite seats on a pseudo id. The base is the
        // locality fact; whether the named release still
        // belongs to it is the release reads' own verdict.
        let base = item_id.split('@').next().unwrap_or(item_id);
        if self.local_showroom.iter().any(|x| s(x, "id") == base) {
            return true;
        }
        match &self.local {
            Some(local) => local.has_local_showroom(base),
            None => false,
        }
    }

    /// Whether an item value is a history-row reference
    /// (`show@release` without the wall shortcut flag):
    /// seats that act on a deck as an organization object
    /// (land / favorite) exclude it explicitly, and the
    /// clipboard refuses to register it at all.
    pub(super) fn is_history_ref(item: &Value) -> bool {
        s(item, "id").contains('@')
            && item["release_shortcut"].as_bool() != Some(true)
    }

    /// Remove a server deck from this machine's lists
    /// (user ruling 2026-12-15): shadow it so no refresh
    /// resurrects it. The server original is untouched,
    /// nothing is sent anywhere, and an already-cached
    /// copy is NOT dropped — it stands in 我的库 until
    /// deleted there (into the trash). The removal works
    /// offline and cannot fail. The callers (the trash
    /// funnel) record the undo (lifting the shadow) and
    /// word the result; this is only the state change.
    pub(super) fn org_remove_local(&mut self, item_id: &str) {
        self.org_shadow_add(item_id);
    }

    /// Drop a taken-down deck from the live lists at once
    /// (no shadow: if it is ever re-published it must
    /// return; the server list no longer carries it).
    pub(super) fn org_drop_from_lists(&mut self, item_id: &str) {
        self.showroom_live.retain(|it| s(it, "id") != item_id);
        self.showroom_pending.retain(|it| s(it, "id") != item_id);
        // The group walls derive from the group bucket
        // rows under the shadow filter alone: a taken-down
        // group deck must leave the bucket rows themselves,
        // or its card stands until the next refresh.
        self.canon_group_rows
            .retain(|it| s(it, "id") != item_id);
        self.rebuild_group_spaces();
    }

    /// My department ids as this client knows them: the
    /// session user's own `dept_id` plus the org user
    /// list's row for me (either may be the fresher).
    fn my_dept_ids(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        if let Some(u) = &self.user {
            let d = s(u, "dept_id");
            if !d.is_empty() {
                out.push(d);
            }
        }
        if let Some(users) = self.org.get("users").and_then(|u| u.as_array()) {
            for u in users.iter().filter(|u| s(u, "id") == self.my_id) {
                let d = s(u, "dept_id");
                if !d.is_empty() && !out.contains(&d) {
                    out.push(d);
                }
            }
        }
        out
    }

    /// One user's department as the org user list knows
    /// it (empty when the list has not landed — the
    /// verdict then fails closed to local removal and the
    /// server's refusal arm agrees).
    fn dept_of_user(&self, user_id: &str) -> String {
        if user_id == self.my_id {
            return self.my_dept_ids().into_iter().next().unwrap_or_default();
        }
        self.org
            .get("users")
            .and_then(|u| u.as_array())
            .and_then(|users| {
                users
                    .iter()
                    .find(|u| s(u, "id") == user_id)
                    .map(|u| s(u, "dept_id"))
            })
            .unwrap_or_default()
    }

    /// Is `dept_id` the `ancestor_id` department or inside
    /// its subtree (the client mirror of core's
    /// `dept_within`, over `org["departments"]`)? Unknown
    /// structure reads as equality only.
    fn dept_within_client(&self, dept_id: &str, ancestor_id: &str) -> bool {
        if dept_id.is_empty() || ancestor_id.is_empty() {
            return false;
        }
        let depts = self
            .org
            .get("departments")
            .and_then(|d| d.as_array())
            .cloned()
            .unwrap_or_default();
        let mut cur = dept_id.to_string();
        for _ in 0..=depts.len() {
            if cur == ancestor_id {
                return true;
            }
            match depts
                .iter()
                .find(|d| s(d, "id") == cur)
                .and_then(|d| d["parent_id"].as_str())
            {
                Some(p) if !p.is_empty() => cur = p.to_string(),
                _ => return false,
            }
        }
        false
    }

    /// The client mirror of core's
    /// `dept_admin_covers_user`: am I a dept_admin whose
    /// department covers `user_id`'s department (strictly
    /// above it when `strict_ancestor_only` — the
    /// `parent_org` level)?
    pub(super) fn dept_admin_covers_user(
        &self,
        user_id: &str,
        strict_ancestor_only: bool,
    ) -> bool {
        if self.role() != "dept_admin" {
            return false;
        }
        let theirs = self.dept_of_user(user_id);
        if theirs.is_empty() {
            return false;
        }
        self.my_dept_ids().iter().any(|mine| {
            (!strict_ancestor_only || mine != &theirs)
                && self.dept_within_client(&theirs, mine)
        })
    }

    /// THE takedown verdict every organization/group face
    /// reads (card menu label + offline grey, the trash
    /// funnel's offline landing): may I take this server
    /// deck down for the whole organization, or is my
    /// delete the local list removal? Mirrors core's
    /// `can_takedown_showroom` level for level over the
    /// row's own `scope` / `state` / `submitted_by_id`;
    /// the server remains the word (its refusal lands as
    /// the local removal in the funnel).
    pub(super) fn can_takedown_showroom_item(&self, item: &Value) -> bool {
        if self.user.is_none() {
            return false;
        }
        if self.role() == "super" {
            return true;
        }
        let scope = s(item, "scope");
        let state = s(item, "state");
        let submitter = s(item, "submitted_by_id");
        let approved = state == "live" && !scope.is_empty() && scope != "private";
        if !approved {
            return (!submitter.is_empty() && submitter == self.my_id)
                || self.dept_admin_covers_user(&submitter, false);
        }
        if let Some(gid) = scope.strip_prefix("group:") {
            let owner = self.my_teams.iter().any(|g| {
                s(g, "id") == gid && s(g, "owner_id") == self.my_id
            });
            return owner || self.dept_admin_covers_user(&submitter, false);
        }
        match scope.as_str() {
            "dept" | "dept_sub" => {
                self.dept_admin_covers_user(&submitter, false)
            }
            "parent_org" => self.dept_admin_covers_user(&submitter, true),
            _ => false,
        }
    }

    /// The share-withdraw verdict (mirror of core's
    /// `withdraw_share`): the sender withdraws their own
    /// share; a super withdraws any; a group share also
    /// answers to the group owner and to a dept_admin
    /// covering the sender. Everyone else's delete is the
    /// recipient record dismissal.
    pub(super) fn can_withdraw_share_item(&self, item: &Value) -> bool {
        if self.user.is_none() {
            return false;
        }
        let from = s(item, "from_user");
        if from == self.my_id || self.role() == "super" {
            return true;
        }
        s(item, "target_kind") == "group"
            && (self.my_teams.iter().any(|g| {
                s(g, "id") == s(item, "target_id")
                    && s(g, "owner_id") == self.my_id
            }) || self.dept_admin_covers_user(&from, false))
    }

    /// The admin-product takedown verdict (mirror of
    /// core's `can_takedown_admin_product`): the
    /// dispatched catalog belongs to the super level; an
    /// admin delete is the shelf-off takedown, everyone
    /// else's is their own list / cached copy.
    pub(super) fn can_takedown_admin_product(&self) -> bool {
        self.user.is_some() && self.role() == "super"
    }

    /// Land an organization presentation into this library
    /// (line VZ, VG item 12): the member-side channel VP
    /// built, driven end to end — the fetch bundle rides one
    /// TM production flight (produce.rs's CanonLand job: the
    /// fetch GET, the wire decode, core's single-transaction
    /// landing, the local item minted over the landed
    /// index); the finish speaks and refreshes. The source
    /// is never written back: the landed copy is local stock
    /// from birth, edited and re-published from here. The
    /// detail face's 落地到本地库 seat calls this.
    pub(super) fn land_presentation(&mut self, item: &Value) {
        let item_id = s(item, "id");
        let title = s(item, "title");
        let title = if title.is_empty() {
            "演示稿".to_string()
        } else {
            title
        };
        match self.submit_produce(
            RemoteKind::ProduceCanonLand,
            &format!("canon-land:{item_id}"),
            ProduceJob::CanonLand {
                item_id: item_id.clone(),
                title: title.clone(),
            },
            ProduceCtx::CanonLand {
                title,
                copy: false,
                folder: None,
                seat: None,
            },
        ) {
            Ok(()) => {}
            Err(f) => self.msg = format!("落地失败：{}", f.into_string()),
        }
    }

    /// Copy a presentation into a NEW local presentation
    /// (line VZ, VG item 11): the entry sequence is copied
    /// BY REFERENCE on the canonical presentation object —
    /// no module, version or page entity is duplicated. A
    /// deck this library holds copies in-process through
    /// core (`LocalStore::copy_canonical_presentation`); an
    /// organization deck's copy IS its landing (the landing
    /// mints fresh local stock presenting the same sequence,
    /// which is an independent local presentation by
    /// construction), flown as the same CanonLand production
    /// with the copy's name. The detail face's 复制为新演示
    /// seat calls this.
    pub(super) fn copy_presentation(&mut self, item: &Value) {
        self.copy_presentation_to_folder(item, None, None);
    }

    /// Copy a presentation landing filed into a library
    /// folder (the paste seam's folder, line A of batch 2):
    /// a local copy files synchronously and returns the new
    /// deck's id; an organization copy files at the landing
    /// finish (ProduceCtx carries the folder and, tail line
    /// B, the paste seam's seat) and returns Submitted —
    /// the deck does not exist until the flight lands, and
    /// a submission refusal is Failed, never a silent
    /// success the caller counts.
    pub(super) fn copy_presentation_to_folder(
        &mut self,
        item: &Value,
        folder: Option<&str>,
        seat: Option<crate::reorder::CanonLandSeat>,
    ) -> CopyPresentationOutcome {
        let item_id = s(item, "id");
        let title = s(item, "title");
        let title = if title.is_empty() {
            "演示稿".to_string()
        } else {
            title
        };
        if self.showroom_is_local(&item_id) {
            let Some(local) = self.local.clone() else {
                self.msg = "复制失败：本地库未打开".into();
                return CopyPresentationOutcome::Failed;
            };
            match local.copy_canonical_presentation(&item_id) {
                Ok(copy) => {
                    let new_id = s(&copy, "id");
                    if let Some(folder) = folder {
                        self.set_library_item_folder(&new_id, folder);
                    }
                    self.refresh_local();
                    self.msg = format!(
                        "已复制为新演示「{}」，在演示厅「我的」· 本地演示",
                        s(&copy, "title")
                    );
                    return CopyPresentationOutcome::Landed(new_id);
                }
                Err(e) => self.msg = format!("复制失败：{e}"),
            }
            return CopyPresentationOutcome::Failed;
        }
        let copy_title = format!("{title} 副本");
        match self.submit_produce(
            RemoteKind::ProduceCanonLand,
            &format!("canon-land:{item_id}"),
            ProduceJob::CanonLand {
                item_id: item_id.clone(),
                title: copy_title.clone(),
            },
            ProduceCtx::CanonLand {
                title: copy_title,
                copy: true,
                folder: folder.map(str::to_string),
                seat,
            },
        ) {
            Ok(()) => CopyPresentationOutcome::Submitted,
            Err(f) => {
                self.msg = format!("复制失败：{}", f.into_string());
                CopyPresentationOutcome::Failed
            }
        }
    }

    /// Relay-model role split (user ruling 2026-12-04;
    /// retired by line VZ / VG item 13 on 2026-12-06 and
    /// restored by line ZG, user ruling 2026-12-07): an
    /// admin account manages org-layer content IN PLACE;
    /// a member modifies organization content only after
    /// landing it into the local library. Every admin
    /// branch keys on this one predicate (the deck rename
    /// in cards.rs).
    /// The predicate keys the CLIENT branch only; scope is
    /// the server's word — the rename route admits a super
    /// anywhere and a dept_admin only over rows whose
    /// submitter sits inside their department subtree
    /// (core's `can_manage_showroom_in_place`), and the
    /// version/unit write routes answer to the group
    /// capability gate (a super holds every capability; a
    /// dept_admin the ones their department is granted).
    /// An out-of-scope in-place write is refused by the
    /// server and surfaces as the save's own failure.
    /// Member paths keep their exact standing behavior.
    pub(super) fn org_admin_in_place(&self) -> bool {
        self.user.is_some()
            && matches!(self.role().as_str(), "super" | "dept_admin")
    }
}
