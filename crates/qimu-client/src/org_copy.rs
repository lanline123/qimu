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
//! 2026-12-15, fifth item finalized): the submitter, an
//! admin of the corresponding level or above, or the
//! group owner takes the deck down for the whole
//! organization (the server's takedown door); everyone
//! else's delete is a local list removal — shadow it
//! (`org_remove_local`), server original untouched, and
//! an already-cached copy stands unaffected (deleting
//! the cached copy itself is a 我的库 action into the
//! trash). Uncached, it is simply gone from the list.

use super::*;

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
        if self.local_showroom.iter().any(|x| s(x, "id") == item_id) {
            return true;
        }
        match &self.local {
            Some(local) => local.has_local_showroom(item_id),
            None => false,
        }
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
        self.rebuild_group_spaces();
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
                return;
            };
            match local.copy_canonical_presentation(&item_id) {
                Ok(copy) => {
                    self.refresh_local();
                    self.msg = format!(
                        "已复制为新演示「{}」，在演示厅「我的」· 本地演示",
                        s(&copy, "title")
                    );
                }
                Err(e) => self.msg = format!("复制失败：{e}"),
            }
            return;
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
            },
        ) {
            Ok(()) => {}
            Err(f) => self.msg = format!("复制失败：{}", f.into_string()),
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
