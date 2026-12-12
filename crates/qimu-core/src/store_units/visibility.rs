//! Module visibility derivation (relay-model convergence
//! DESIGN §1, gaps G1/G2/G3; canonical anchor rebuild,
//! retire batch 3): what a named user may consume of the
//! module library is DERIVED at read time from source
//! facts — never stored as a mark on modules or versions.
//!
//! The source facts are exactly two:
//!   (b) live showroom items (decks) — legacy-anchored items
//!       contribute the versions their pinned commit
//!       resolution names; canon-anchored items contribute
//!       the canonical formal versions their presentation
//!       (pin board first, anchored commit as fallback)
//!       resolves to, with exactly the presented language
//!       groups' pages; both at the item's scope;
//!   (c) legacy index tags — the versions the tagged
//!       commit's entries resolve to, at the index's scope.
//! (The former (a) source — `unit_publications` rows, a
//! module published on its own — was retired in batch 3:
//! no production path ever wrote the table, and a canonical
//! module reaches an audience through a published
//! presentation, the one standing publish road. A canonical
//! index's pin board alone names no audience — it carries
//! no scope fact — so it contributes only through the live
//! showroom item that publishes it, at that item's scope.)
//! A source contributes only when its scope reaches the
//! viewer (`scope_reaches_user`, anchored on the owner's
//! departments), and only the exact versions — and, for
//! excerpt entries and canonical presentations, the exact
//! pages — the source names. Retracting a source (deck
//! leaves `live`, tag deleted) removes its contribution
//! from the next derivation with no reverse write anywhere.
//! Multiple sources union.
//!
//! The invariant that keeps this honest: the cascade set is
//! computed with the containers' own viewing resolution
//! (legacy decks and tagged indexes: the standing entry
//! resolver; canonical decks: `canon_presented_versions`,
//! the presentation read itself) — never a parallel
//! approximation.

use super::*;
use std::collections::HashSet;

/// Map an index scope onto the §7.8 tier vocabulary the scope
/// machinery speaks (gap G5): the index scope value set is
/// `company | parent_org | dept_sub | dept | private`, and
/// `company` is the only word that differs — it is the
/// org-public tier. Everything else already shares the tier
/// spelling, so the mapping is this one word, applied at every
/// boundary where an index scope meets `scope_reaches_user`.
pub(crate) fn index_scope_as_tier(scope: &str) -> &str {
    if scope == "company" {
        SCOPE_ORG_PUBLIC
    } else {
        scope
    }
}

/// The excerpt tokens of one entry as a set of page entity ids
/// of the resolved version (`excerpt_positions` is the standing
/// token→position resolver the language faces already use).
fn excerpt_page_ids(version: &VersionRec, tokens: &[String]) -> HashSet<String> {
    excerpt_positions(version, tokens)
        .into_iter()
        .filter_map(|i| version.pages.get(i))
        .map(|p| p.id.clone())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Fold one resolved version into the derived set. Only
/// formally published (`normal`) versions ever enter: a
/// resolution landing on a draft, a working copy or a recalled
/// version publishes nothing (the guest funnel's standing rule,
/// org-model G2).
fn vis_add(
    vis: &mut DerivedModuleVis,
    unit_id: &str,
    version: &VersionRec,
    pages: Option<HashSet<String>>,
) {
    if version.status != "normal" {
        return;
    }
    vis.versions
        .entry(unit_id.to_string())
        .or_default()
        .insert(version.id.clone());
    match vis.pages.get_mut(&version.id) {
        None => {
            vis.pages.insert(version.id.clone(), pages);
        }
        Some(cur) => match (&mut *cur, pages) {
            (None, _) => {}
            (slot, None) => *slot = None,
            (Some(a), Some(b)) => a.extend(b),
        },
    }
}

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

        // (b) Live decks: their entries' own resolution, at
        // their scope. The submitter always reaches their own
        // live item; everyone else is reached by its scope.
        // (The publish-pin layer that once froze each entry's
        // version at push time was retired with the legacy
        // showroom anchor, line R6 — entries resolve by their
        // own policy here, as the tagged-index source below
        // has always done.)
        for item in self.list_showroom(Some("live"))? {
            let reachable = super_user
                || item.submitted_by == user.id
                || self.scope_reaches_user(user, &item.scope, &item.submitted_by)?;
            if !reachable {
                continue;
            }
            // Canonical anchor: the presentation's resolved
            // formal versions enter the canonical arm of the
            // derived set, page-restricted to the presented
            // language groups. The reachability rule above is
            // the legacy arm's own (super / submitter / scope)
            // — the canonical arm widens nothing beyond what a
            // legacy deck at the same scope already granted.
            if item.canon_index_id.is_some() {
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
                continue;
            }
            // The legacy deck's published commit: the one
            // pinned at submit time, else the source index's
            // current main head. (This resolution was the
            // guest funnel's `guest_item_commit`; that funnel
            // retired with the old index/version routes in
            // retire batch 4, but the derived-visibility
            // source fact it also fed — a live legacy deck
            // contributes its resolved versions, batch 3 —
            // stands, so the resolution inlines here.)
            let commit = match &item.commit_id {
                Some(cid) => self.get_commit(cid).ok(),
                None => match &item.source_index_id {
                    Some(idx) => match self.branch_head(idx, "main")? {
                        Some(head) => self.get_commit(&head).ok(),
                        None => None,
                    },
                    None => None,
                },
            };
            let Some(commit) = commit else {
                continue;
            };
            for entry in &commit.entries {
                let Some(version) = self.resolve_entry_version(entry)? else {
                    continue;
                };
                let rend = self.get_rendition(&version.rendition_id)?;
                let pages = entry
                    .excerpt_slots
                    .as_ref()
                    .map(|t| excerpt_page_ids(&version, t));
                vis_add(&mut vis, &rend.unit_id, &version, pages);
            }
        }

        // (c) Tagged indexes: the tagged commits' entries,
        // resolved with the standing entry resolver (DESIGN
        // §1.2: a FollowLatest entry's cascade set is what the
        // index itself resolves today), at the index's scope.
        // An index with no tag publishes nothing.
        for index in self.list_indexes(None)? {
            if index.lifecycle == "void" {
                continue;
            }
            let tags = self.list_tags(&index.id)?;
            if tags.is_empty() {
                continue;
            }
            let reachable = super_user
                || index.maintainer == user.id
                || self.scope_reaches_user(
                    user,
                    index_scope_as_tier(&index.scope),
                    &index.maintainer,
                )?;
            if !reachable {
                continue;
            }
            for tag in &tags {
                let Ok(commit) = self.get_commit(&tag.commit_id) else {
                    continue;
                };
                for entry in &commit.entries {
                    let Some(version) = self.resolve_entry_version(entry)? else {
                        continue;
                    };
                    let rend = self.get_rendition(&version.rendition_id)?;
                    let pages = entry
                        .excerpt_slots
                        .as_ref()
                        .map(|t| excerpt_page_ids(&version, t));
                    vis_add(&mut vis, &rend.unit_id, &version, pages);
                }
            }
        }

        Ok(vis)
    }

    /// The derived extension of `unit_access` (DESIGN §1.3):
    /// the work-face grant (`unit_access`: group visibility or
    /// a live share) OR any derived-visible page of the unit.
    /// Consumption funnels ask this; pure work funnels keep
    /// asking `unit_access` — the two are never interchangeable
    /// (DESIGN §1.5).
    pub fn unit_access_derived(&self, user: &UserRec, unit: &UnitRec) -> SResult<bool> {
        if user.role == "super" {
            return Ok(true);
        }
        if self.unit_access(user, unit)? {
            return Ok(true);
        }
        let vis = self.derived_module_vis(user)?;
        Ok(vis
            .versions
            .get(&unit.id)
            .map(|s| !s.is_empty())
            .unwrap_or(false))
    }

    /// Version/page-level derived access for the read funnels
    /// (fragment / thumb / page package): the work-face grant
    /// covers the whole version; a derived-only grant covers
    /// exactly the derived pages — a whole-version request
    /// (`page: None`) against an excerpt-only grant fails, and
    /// a page request succeeds only for a derived page.
    pub fn version_access_derived(
        &self,
        user: &UserRec,
        version_id: &str,
        page: Option<&str>,
    ) -> SResult<bool> {
        if user.role == "super" {
            return Ok(true);
        }
        let Ok(version) = self.get_version(version_id) else {
            return Ok(false);
        };
        let rend = self.get_rendition(&version.rendition_id)?;
        let unit = self.get_unit(&rend.unit_id)?;
        if self.unit_access(user, &unit)? {
            return Ok(true);
        }
        let vis = self.derived_module_vis(user)?;
        Ok(match vis.pages.get(version_id) {
            None => false,
            Some(None) => true,
            Some(Some(set)) => match page {
                Some(p) => set.contains(p),
                None => false,
            },
        })
    }

    /// The canonical twin of `unit_access_derived`: whether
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

    // ---------- G2: index consumption visibility ----------

    /// Whether a named user may see an index on the
    /// organization face (DESIGN §1.5, gap G2). Three grants,
    /// in order:
    ///   - work face: the super, the index's maintainer, or a
    ///     member of its group holding publish standing there —
    ///     they see every index of their groups, tagged or not
    ///     (seeing the unpublished is a work permission);
    ///   - a live share of the index reaching the user (the
    ///     standing share-as-grant rule, orthogonal to
    ///     publication);
    ///   - consumption: the index carries at least one tag
    ///     (it is published) and its scope reaches the user.
    /// A plain group member without publish standing no longer
    /// consumes untagged indexes — "indexes show only when
    /// tagged" is the relay model's rule.
    pub fn index_org_visible(&self, user: &UserRec, index: &IndexRec) -> SResult<bool> {
        if user.role == "super" {
            return Ok(true);
        }
        if self.share_reaches_user(user, "index", &index.id)? {
            return Ok(true);
        }
        if index.maintainer == user.id {
            return Ok(true);
        }
        if self.can_see_group(user, &index.group_id)? {
            let caps = self.capabilities(user, &index.group_id)?;
            if caps.contains("publish") || caps.contains("manage") {
                return Ok(true);
            }
        }
        if self.list_tags(&index.id)?.is_empty() {
            return Ok(false);
        }
        self.scope_reaches_user(user, index_scope_as_tier(&index.scope), &index.maintainer)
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

    fn mk_unit(o: &Org, name: &str, maintainer: &str) -> UnitRec {
        o.store
            .create_unit(name, None, "grp1", maintainer, "zh", "")
            .unwrap()
    }

    fn mk_version(o: &Org, unit_id: &str, semver: &str, pages: &[&str]) -> VersionRec {
        let rend = o
            .store
            .get_or_create_rendition(unit_id, "标准", "zh")
            .unwrap();
        let id = new_id("ver");
        let pages_json = serde_json::to_string(
            &pages
                .iter()
                .map(|p| {
                    serde_json::json!({
                        "id": p,
                        "fp": format!("fp-{p}"),
                        "title": format!("页 {p}"),
                        "desc": "",
                    })
                })
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let mut parts = semver.split('.').map(|p| p.parse::<i64>().unwrap_or(0));
        let (major, minor, patch) = (
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
        );
        o.store
            .conn
            .execute(
                "INSERT INTO versions(id, rendition_id, semver, major, minor, patch, basis_revision, author, note, created_ms, fragment_hash, page_count, pages_json, status, scripts_json) VALUES(?1,?2,?3,?4,?5,?6,1,'tester','',1,'frag',?7,?8,'normal','[]')",
                params![
                    id,
                    rend.id,
                    semver,
                    major,
                    minor,
                    patch,
                    pages.len() as i64,
                    pages_json
                ],
            )
            .unwrap();
        o.store.get_version(&id).unwrap()
    }

    fn locked_entry(
        unit: &UnitRec,
        version: &VersionRec,
        excerpt: Option<Vec<String>>,
    ) -> crate::model::IndexEntry {
        crate::model::IndexEntry {
            unit_id: crate::model::Id(unit.id.clone()),
            rendition_id: crate::model::Id(version.rendition_id.clone()),
            lang: String::new(),
            policy: crate::model::EntryPolicy::Locked {
                version_id: crate::model::Id(version.id.clone()),
            },
            locked_semver: Some(version.semver.clone()),
            excerpt_slots: excerpt,
            provisional: None,
        }
    }

    /// A showroom item over a fresh source index holding
    /// `entries` — the deck source fact.
    fn mk_deck(
        o: &Org,
        submitter: &UserRec,
        scope: &str,
        state: &str,
        entries: Vec<crate::model::IndexEntry>,
    ) -> ShowroomRec {
        let idx = o
            .store
            .create_index("源索引", None, "grp1", &submitter.id, "company", entries)
            .unwrap();
        let head = o.store.branch_head(&idx.id, "main").unwrap().unwrap();
        let item = o
            .store
            .insert_showroom(
                "演示",
                "",
                Some(&idx.id),
                Some(&head),
                &submitter.id,
                state,
                None,
                scope,
            )
            .unwrap();
        item
    }

    fn sees(o: &Org, user: &UserRec, version_id: &str) -> bool {
        o.store
            .version_access_derived(user, version_id, None)
            .unwrap()
    }

    fn sees_page(o: &Org, user: &UserRec, version_id: &str, page: &str) -> bool {
        o.store
            .version_access_derived(user, version_id, Some(page))
            .unwrap()
    }

    fn sees_unit(o: &Org, user: &UserRec, unit: &UnitRec) -> bool {
        o.store.unit_access_derived(user, unit).unwrap()
    }

    /// V2 + V6: a dept-scoped live deck cascades exactly its
    /// locked version — the module's other versions (older and
    /// newer alike) never leak through the container.
    #[test]
    fn v2_deck_cascade_pinned_version_only() {
        let o = org("v2");
        let m = mk_unit(&o, "M2", &o.lead.id);
        let v1 = mk_version(&o, &m.id, "1.0.0", &["pg_a"]);
        let v2 = mk_version(&o, &m.id, "2.0.0", &["pg_a"]);
        let v3 = mk_version(&o, &m.id, "3.0.0", &["pg_a"]);
        mk_deck(
            &o,
            &o.alice,
            "dept",
            "live",
            vec![locked_entry(&m, &v2, None)],
        );
        assert!(sees(&o, &o.alice, &v2.id));
        assert!(!sees(&o, &o.alice, &v1.id));
        assert!(!sees(&o, &o.alice, &v3.id));
        // Cross-department: nothing at all.
        assert!(!sees(&o, &o.bob, &v2.id));
        assert!(!sees_unit(&o, &o.bob, &m));
    }

    /// V3: an org_public live deck's locked version reaches
    /// every member of the organization.
    #[test]
    fn v3_deck_cascade_org_public() {
        let o = org("v3");
        let m = mk_unit(&o, "M3", &o.lead.id);
        let v1 = mk_version(&o, &m.id, "1.0.0", &["pg_a"]);
        mk_deck(
            &o,
            &o.alice,
            "org_public",
            "live",
            vec![locked_entry(&m, &v1, None)],
        );
        assert!(sees(&o, &o.bob, &v1.id));
        assert!(sees(&o, &o.a1m, &v1.id));
    }

    /// V4 + V11: a deck that is not live — still pending,
    /// however its content landed — cascades nothing, not even
    /// inside the submitter's own department.
    #[test]
    fn v4_pending_deck_cascades_nothing() {
        let o = org("v4");
        let m = mk_unit(&o, "M4", &o.lead.id);
        let v1 = mk_version(&o, &m.id, "1.0.0", &["pg_a"]);
        mk_deck(
            &o,
            &o.alice,
            "org_public",
            "pending",
            vec![locked_entry(&m, &v1, None)],
        );
        assert!(!sees(&o, &o.bob, &v1.id));
        assert!(!sees(&o, &o.a1m, &v1.id));
        assert!(!sees_unit(&o, &o.bob, &m));
    }

    /// V5: retracting the container (deck leaves `live`) or
    /// withdrawing the publication removes the derived
    /// visibility at the next read — no reverse writes.
    #[test]
    fn v5_retraction_removes_cascade() {
        let o = org("v5");
        let m = mk_unit(&o, "M5", &o.lead.id);
        let v1 = mk_version(&o, &m.id, "1.0.0", &["pg_a"]);
        let item = mk_deck(
            &o,
            &o.alice,
            "org_public",
            "live",
            vec![locked_entry(&m, &v1, None)],
        );
        assert!(sees(&o, &o.bob, &v1.id));
        o.store.set_showroom_state(&item.id, "rejected").unwrap();
        assert!(!sees(&o, &o.bob, &v1.id));

    }

    /// V7: an excerpt entry cascades only the excerpted pages
    /// of the locked version — sibling pages of the same
    /// version stay unreachable, and a whole-version request
    /// against an excerpt-only grant fails.
    #[test]
    fn v7_excerpt_pages_only() {
        let o = org("v7");
        let m = mk_unit(&o, "M7", &o.lead.id);
        let v1 = mk_version(&o, &m.id, "1.0.0", &["pg_a", "pg_b", "pg_c"]);
        mk_deck(
            &o,
            &o.alice,
            "org_public",
            "live",
            vec![locked_entry(&m, &v1, Some(vec!["pg_b".to_string()]))],
        );
        assert!(sees_page(&o, &o.bob, &v1.id, "pg_b"));
        assert!(!sees_page(&o, &o.bob, &v1.id, "pg_a"));
        assert!(!sees_page(&o, &o.bob, &v1.id, "pg_c"));
        assert!(!sees(&o, &o.bob, &v1.id));
        assert!(sees_unit(&o, &o.bob, &m));
    }

    /// V8: a tagged index cascades its locked versions and is
    /// itself consumption-visible; deleting the tag removes
    /// both in the same read. The index scope word `company`
    /// must reach the org tier (gap G5's mapping).
    #[test]
    fn v8_tagged_index_cascade_and_untag() {
        let o = org("v8");
        let m = mk_unit(&o, "M8", &o.lead.id);
        let v1 = mk_version(&o, &m.id, "1.0.0", &["pg_a"]);
        let idx = o
            .store
            .create_index(
                "编目",
                None,
                "grp1",
                &o.alice.id,
                "company",
                vec![locked_entry(&m, &v1, None)],
            )
            .unwrap();
        // Untagged: no cascade, and the index itself is not
        // consumption-visible to a plain member of B.
        assert!(!sees(&o, &o.bob, &v1.id));
        let idx_rec = o.store.get_index(&idx.id).unwrap();
        assert!(!o.store.index_org_visible(&o.bob, &idx_rec).unwrap());
        o.store.create_tag(&idx.id, "main", "V1").unwrap();
        assert!(sees(&o, &o.bob, &v1.id));
        assert!(o.store.index_org_visible(&o.bob, &idx_rec).unwrap());
        // Delete the tag: both visibilities vanish together.
        o.store
            .conn
            .execute("DELETE FROM index_tags WHERE index_id=?1", params![idx.id])
            .unwrap();
        assert!(!sees(&o, &o.bob, &v1.id));
        assert!(!o.store.index_org_visible(&o.bob, &idx_rec).unwrap());
    }

    /// V9: an untagged index is hidden from plain members but
    /// stays on the work face — its maintainer and a group
    /// member holding publish standing still see it.
    #[test]
    fn v9_untagged_index_work_face_only() {
        let o = org("v9");
        o.store
            .conn
            .execute_batch("INSERT INTO groups_tbl(id, name) VALUES('grp-work','工作组');")
            .unwrap();
        o.store
            .conn
            .execute(
                "INSERT INTO group_grants(id, group_id, subject_type, subject_id, capability) VALUES('g1','grp-work','user',?1,'publish')",
                params![o.bob.id],
            )
            .unwrap();
        let idx = o
            .store
            .create_index(
                "未发布编目",
                None,
                "grp-work",
                &o.lead.id,
                "company",
                vec![],
            )
            .unwrap();
        let idx_rec = o.store.get_index(&idx.id).unwrap();
        // bob holds publish standing in the group: work face.
        assert!(o.store.index_org_visible(&o.bob, &idx_rec).unwrap());
        // alice: no standing, no tag — consumption says no.
        assert!(!o.store.index_org_visible(&o.alice, &idx_rec).unwrap());
        // The maintainer keeps their own index regardless.
        assert!(o.store.index_org_visible(&o.lead, &idx_rec).unwrap());
    }

    /// V10 (D3, PLAN §8.5 default): a module of department A
    /// referenced by an approved org-wide deck becomes
    /// org-visible — sources union across scopes.
    #[test]
    fn v10_cross_scope_reference_unions() {
        let o = org("v10");
        let m = mk_unit(&o, "M10", &o.alice.id);
        let v1 = mk_version(&o, &m.id, "1.0.0", &["pg_a"]);
        mk_deck(
            &o,
            &o.bob,
            "org_public",
            "live",
            vec![locked_entry(&m, &v1, None)],
        );
        assert!(sees(&o, &o.alice, &v1.id));
        assert!(sees(&o, &o.a1m, &v1.id));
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
