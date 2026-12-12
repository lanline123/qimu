//! Module visibility derivation (relay-model convergence
//! DESIGN §1, gaps G1/G2/G3; canonical anchor rebuild,
//! retire batch 3; legacy arms retired batch 5): what a
//! named user may consume of the module library is DERIVED
//! at read time from source facts — never stored as a mark
//! on modules or versions.
//!
//! The source fact is exactly one: live showroom items
//! (decks) anchored on a canonical module index contribute
//! the canonical formal versions their presentation (pin
//! board first, anchored commit as fallback) resolves to,
//! with exactly the presented language groups' pages, at
//! the item's scope. A source contributes only when its
//! scope reaches the viewer (`scope_reaches_user`, anchored
//! on the owner's departments), and only the exact versions
//! and pages the source names. Retracting a source (deck
//! leaves `live`) removes its contribution from the next
//! derivation with no reverse write anywhere. Multiple
//! sources union.
//!
//! The former sources retired with the old model: legacy
//! decks' pinned-commit resolution and tagged legacy indexes
//! (batch 5), and before them `unit_publications` (batch 3).
//! A canonical index's pin board alone names no audience —
//! it carries no scope fact — so it contributes only through
//! the live showroom item that publishes it, at that item's
//! scope.
//!
//! The invariant that keeps this honest: the cascade set is
//! computed with the container's own viewing resolution
//! (`canon_presented_versions`, the presentation read itself)
//! — never a parallel approximation.

use super::*;

impl Store {
    // ---------- the derivation ----------

    /// One pass over every source fact, filtered to this
    /// viewer (DESIGN §1.3). Runs inside the caller's store
    /// lock; at organization scale (hundreds of containers)
    /// this is the same order of work `list_showroom` already
    /// does per request, so v1 carries no cache (DESIGN §1.4).
    pub fn derived_module_vis(&self, user: &UserRec) -> SResult<DerivedModuleVis> {
        let mut vis = DerivedModuleVis::default();
        let super_user = user.role == "super";

        // Live decks: their presentation's resolved formal
        // versions, at their scope. The submitter always
        // reaches their own live item; everyone else is
        // reached by its scope. A legacy-anchored item
        // presents nothing here (`canon_presented_versions`
        // is empty for it) — its cascade retired with the
        // old model (batch 5).
        for item in self.list_showroom(Some("live"))? {
            let reachable = super_user
                || item.submitted_by == user.id
                || self.scope_reaches_user(user, &item.scope, &item.submitted_by)?;
            if !reachable {
                continue;
            }
            for (version, language, pages) in self.canon_presented_versions(&item) {
                vis.canon_modules
                    .entry(version.module_id.clone())
                    .or_default()
                    .insert(version.id.clone());
                vis.canon_pages
                    .entry(version.id.clone())
                    .or_default()
                    .extend(pages);
                vis.canon_languages
                    .entry(version.id.clone())
                    .or_default()
                    .insert(language);
            }
        }

        Ok(vis)
    }

    /// Whether
    /// any live canon-anchored presentation makes a version
    /// of this canonical module derived-visible to the user.
    /// Consumption funnels ask this; the work face (group
    /// visibility) stays `can_see_group` — a derived grant
    /// never becomes a work grant.
    pub fn canon_module_access_derived(
        &self,
        user: &UserRec,
        module_id: &str,
    ) -> SResult<bool> {
        if user.role == "super" {
            return Ok(true);
        }
        let vis = self.derived_module_vis(user)?;
        Ok(vis
            .canon_modules
            .get(module_id)
            .map(|s| !s.is_empty())
            .unwrap_or(false))
    }

    /// Version/page-level derived access on the canonical
    /// arm, for the canonical read funnels (version, language
    /// list, page list, page content): a whole-version
    /// request (`page: None`) succeeds when the version is
    /// presented at all — the payload discipline (only the
    /// presented language groups and pages) is the caller's
    /// prune, exactly as the legacy unit payload prune works;
    /// a page request succeeds only for a presented page.
    pub fn canon_version_access_derived(
        &self,
        user: &UserRec,
        version_id: &str,
        page: Option<&str>,
    ) -> SResult<bool> {
        if user.role == "super" {
            return Ok(true);
        }
        let vis = self.derived_module_vis(user)?;
        Ok(match page {
            None => vis.canon_pages.contains_key(version_id),
            Some(pg) => vis
                .canon_pages
                .get(version_id)
                .map(|set| set.contains(pg))
                .unwrap_or(false),
        })
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_store(tag: &str) -> (Store, PathBuf) {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("qimu-vis-{tag}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        (Store::open(&root).unwrap(), root)
    }

    /// Departments A (with child A1) and B; alice in A, a1m in
    /// A1, bob in B, lead = A's dept_admin, root = super. All
    /// content sits in the grantless group `grp1`, so no
    /// work-face grant (group / share) can mask the derived
    /// set: every positive below comes from a source fact.
    struct Org {
        store: Store,
        alice: UserRec,
        a1m: UserRec,
        bob: UserRec,
        lead: UserRec,
        root_user: UserRec,
    }

    fn org(tag: &str) -> Org {
        let (store, _root) = temp_store(tag);
        let dept_a = store.create_department("A部", None).unwrap();
        let dept_a1 = store.create_department("A1组", Some(&dept_a.id)).unwrap();
        let dept_b = store.create_department("B部", None).unwrap();
        let alice = store
            .create_user(
                "alice",
                "Alice",
                "test-password",
                Some(&dept_a.id),
                "member",
            )
            .unwrap();
        let a1m = store
            .create_user("a1m", "A1m", "test-password", Some(&dept_a1.id), "member")
            .unwrap();
        let bob = store
            .create_user("bob", "Bob", "test-password", Some(&dept_b.id), "member")
            .unwrap();
        let lead = store
            .create_user(
                "lead",
                "Lead",
                "test-password",
                Some(&dept_a.id),
                "dept_admin",
            )
            .unwrap();
        let root_user = store
            .create_user("root", "Root", "test-password", None, "super")
            .unwrap();
        Org {
            store,
            alice,
            a1m,
            bob,
            lead,
            root_user,
        }
    }

    // ---------- canonical arm (retire batch 3) ----------

    /// A canonical module in the grantless group with one
    /// formal version holding zh pages `zh_pages` and en
    /// pages `en_pages`; returns (module_id, version_id,
    /// zh page ids, en page ids).
    fn mk_canon_module(
        o: &mut Org,
        name: &str,
        zh_pages: usize,
        en_pages: usize,
    ) -> (String, String, Vec<String>, Vec<String>) {
        let module = o
            .store
            .create_module_in_group(name, "", "grp1", "")
            .unwrap();
        let draft = o
            .store
            .create_module_version(
                &module.id,
                crate::module_model::VersionKind::Draft,
                None,
            )
            .unwrap();
        let mut zh = Vec::new();
        for i in 0..zh_pages {
            let pg = o
                .store
                .append_module_page(&draft.id, "zh", &format!("h-zh-{i}"), "页", "")
                .unwrap();
            zh.push(pg.id);
        }
        let mut en = Vec::new();
        for i in 0..en_pages {
            let pg = o
                .store
                .append_module_page(&draft.id, "en", &format!("h-en-{i}"), "Page", "")
                .unwrap();
            en.push(pg.id);
        }
        let formal = o
            .store
            .formalize_module_version(&draft.id, crate::semver::Increment::Patch)
            .unwrap();
        (module.id, formal.id, zh, en)
    }

    /// A canon-anchored showroom item publishing `version_id`
    /// (fixed entry, zh) through a fresh canonical index with
    /// its pin board frozen — the standing publish shape.
    fn mk_canon_deck(
        o: &mut Org,
        submitter: &UserRec,
        scope: &str,
        state: &str,
        module_id: &str,
        version_id: &str,
    ) -> ShowroomRec {
        let index = o
            .store
            .create_module_index_in_group("演示索引", "grp1", "")
            .unwrap();
        let entry = crate::module_model::ModuleIndexEntry {
            version_id: version_id.to_string(),
            language: "zh".to_string(),
            policy_json: "{\"mode\":\"fixed\"}".to_string(),
            entry_json: serde_json::json!({
                "entry_id": "e1",
                "module_id": module_id,
                "version_id": version_id,
            })
            .to_string(),
        };
        let commit = o
            .store
            .commit_module_index_entries(&index.id, "main", &submitter.id, "c1", &[entry])
            .unwrap();
        o.store.set_module_index_pins(&index.id, &commit).unwrap();
        o.store
            .insert_showroom_canonical(
                "演示",
                "",
                &index.id,
                &commit,
                &submitter.id,
                state,
                None,
                scope,
            )
            .unwrap()
    }

    fn canon_sees(o: &Org, user: &UserRec, version_id: &str) -> bool {
        o.store
            .canon_version_access_derived(user, version_id, None)
            .unwrap()
    }

    fn canon_sees_page(o: &Org, user: &UserRec, version_id: &str, page: &str) -> bool {
        o.store
            .canon_version_access_derived(user, version_id, Some(page))
            .unwrap()
    }

    /// C1: a dept_sub canon-anchored live deck cascades
    /// exactly its presented formal version and presented
    /// (zh) pages to the submitter's department subtree —
    /// never across departments, never the same version's
    /// unpresented en pages, never the module's other
    /// versions. This is the batch-3 少给 fix: before it, a
    /// canonical presentation contributed nothing here.
    #[test]
    fn c1_canon_deck_department_scope() {
        let mut o = org("c1");
        let (module_id, v1, zh, en) = mk_canon_module(&mut o, "CM1", 2, 1);
        // A second formal version of the same module, not
        // presented by the deck.
        let draft2 = o
            .store
            .create_module_version(
                &module_id,
                crate::module_model::VersionKind::Draft,
                None,
            )
            .unwrap();
        o.store
            .append_module_page(&draft2.id, "zh", "h-v2", "页", "")
            .unwrap();
        let v2 = o
            .store
            .formalize_module_version(&draft2.id, crate::semver::Increment::Patch)
            .unwrap();
        let alice = o.alice.clone();
        mk_canon_deck(&mut o, &alice, "dept_sub", "live", &module_id, &v1);
        assert!(canon_sees(&o, &o.alice, &v1));
        assert!(canon_sees(&o, &o.a1m, &v1));
        assert!(!canon_sees(&o, &o.bob, &v1));
        assert!(canon_sees_page(&o, &o.a1m, &v1, &zh[0]));
        assert!(canon_sees_page(&o, &o.a1m, &v1, &zh[1]));
        // The unpresented language group stays unreachable.
        assert!(!canon_sees_page(&o, &o.a1m, &v1, &en[0]));
        // The unpresented version stays unreachable.
        assert!(!canon_sees(&o, &o.a1m, &v2.id));
        assert!(o
            .store
            .canon_module_access_derived(&o.a1m, &module_id)
            .unwrap());
        assert!(!o
            .store
            .canon_module_access_derived(&o.bob, &module_id)
            .unwrap());
    }

    /// C2: an org_public canon deck reaches every member and
    /// the guest funnel — version and presented pages only.
    #[test]
    fn c2_canon_deck_org_public_and_guest() {
        let mut o = org("c2");
        let (module_id, v1, zh, en) = mk_canon_module(&mut o, "CM2", 1, 1);
        let alice = o.alice.clone();
        mk_canon_deck(&mut o, &alice, "org_public", "live", &module_id, &v1);
        assert!(canon_sees(&o, &o.bob, &v1));
        assert!(o.store.guest_canon_published_version(&v1).unwrap());
        assert!(o.store.guest_canon_published_page(&zh[0]).unwrap());
        assert!(!o.store.guest_canon_published_page(&en[0]).unwrap());
    }

    /// C3: a canon deck that is not live cascades nothing —
    /// not to members, not to guests.
    #[test]
    fn c3_pending_canon_deck_cascades_nothing() {
        let mut o = org("c3");
        let (module_id, v1, zh, _en) = mk_canon_module(&mut o, "CM3", 1, 0);
        let alice = o.alice.clone();
        mk_canon_deck(&mut o, &alice, "org_public", "pending", &module_id, &v1);
        assert!(!canon_sees(&o, &o.bob, &v1));
        assert!(!canon_sees(&o, &o.a1m, &v1));
        assert!(!o.store.guest_canon_published_version(&v1).unwrap());
        assert!(!o.store.guest_canon_published_page(&zh[0]).unwrap());
    }

    /// C4: retracting the canon deck (leaves `live`) removes
    /// the derived visibility at the next read.
    #[test]
    fn c4_canon_retraction_removes_cascade() {
        let mut o = org("c4");
        let (module_id, v1, _zh, _en) = mk_canon_module(&mut o, "CM4", 1, 0);
        let alice = o.alice.clone();
        let item = mk_canon_deck(&mut o, &alice, "org_public", "live", &module_id, &v1);
        assert!(canon_sees(&o, &o.bob, &v1));
        o.store.set_showroom_state(&item.id, "rejected").unwrap();
        assert!(!canon_sees(&o, &o.bob, &v1));
        assert!(!o.store.guest_canon_published_version(&v1).unwrap());
    }

    /// C5: a private-scope canon deck grants the submitter
    /// only — scope caliber is the legacy arm's own, the
    /// canonical arm widens nothing.
    #[test]
    fn c5_private_canon_deck_submitter_only() {
        let mut o = org("c5");
        let (module_id, v1, _zh, _en) = mk_canon_module(&mut o, "CM5", 1, 0);
        let alice = o.alice.clone();
        mk_canon_deck(&mut o, &alice, "private", "live", &module_id, &v1);
        assert!(canon_sees(&o, &o.alice, &v1));
        assert!(!canon_sees(&o, &o.a1m, &v1));
        assert!(!canon_sees(&o, &o.bob, &v1));
        assert!(!o.store.guest_canon_published_version(&v1).unwrap());
    }
}
