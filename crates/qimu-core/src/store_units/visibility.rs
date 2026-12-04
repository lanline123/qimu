//! Module visibility derivation (relay-model convergence
//! DESIGN §1, gaps G1/G2/G3): what a named user may consume of
//! the module library is DERIVED at read time from source
//! facts — never stored as a mark on units or versions.
//!
//! The source facts are exactly three:
//!   (a) `unit_publications` rows — a module / version / page
//!       published on its own and approved at a tier;
//!   (b) live showroom items (decks) — the versions their
//!       pinned commit resolution names, at the item's scope;
//!   (c) index tags — the versions the tagged commit's entries
//!       resolve to, at the index's scope.
//! A source contributes only when its scope reaches the viewer
//! (`scope_reaches_user`, anchored on the owner's departments),
//! and only the exact versions — and, for excerpt entries, the
//! exact pages — the source names. Retracting a source (deck
//! leaves `live`, tag deleted, publication withdrawn) removes
//! its contribution from the next derivation with no reverse
//! write anywhere. Multiple sources union.
//!
//! The invariant that keeps this honest: the cascade set is
//! computed with the containers' own viewing resolution
//! (decks: pins materialized onto entries, then the standing
//! entry resolver; indexes: the tagged commit's entries through
//! the same resolver) — never a parallel approximation.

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
    // ---------- unit_publications: the (a) source record ----------

    /// Record a module publication decision (DESIGN §1.3):
    /// `version_id` empty publishes the whole module (every
    /// published version), a `page_id` on top of a version
    /// publishes exactly that page. The scope is validated with
    /// the same rules a showroom submission faces (tier
    /// vocabulary, group membership, department presence), so a
    /// publication can never name a range its owner does not
    /// have. The row is born `live`; the review chain (L4)
    /// writes it at its approval gate, an administrator's direct
    /// publish writes the same row.
    pub fn record_unit_publication(
        &self,
        unit_id: &str,
        version_id: &str,
        page_id: &str,
        scope: &str,
        owner_id: &str,
        decided_by: &str,
    ) -> SResult<UnitPublicationRec> {
        self.get_unit(unit_id)?;
        let scope = self.validate_showroom_scope(scope, owner_id)?;
        if !version_id.is_empty() {
            let version = self.get_version(version_id)?;
            let rend = self.get_rendition(&version.rendition_id)?;
            if rend.unit_id != unit_id {
                return Err("版本不属于该模块".into());
            }
            if !page_id.is_empty() && !version.pages.iter().any(|p| p.id == page_id) {
                return Err("页不存在于该版本".into());
            }
        } else if !page_id.is_empty() {
            return Err("单页发布必须指定版本".into());
        }
        let rec = UnitPublicationRec {
            id: new_id("upub"),
            unit_id: unit_id.to_string(),
            version_id: version_id.to_string(),
            page_id: page_id.to_string(),
            scope,
            owner_id: owner_id.to_string(),
            decided_by: decided_by.to_string(),
            decided_ms: now_ms(),
            state: "live".to_string(),
        };
        self.conn
            .execute(
                "INSERT INTO unit_publications(id, unit_id, version_id, page_id, scope, owner_id, decided_by, decided_ms, state) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![
                    rec.id,
                    rec.unit_id,
                    rec.version_id,
                    rec.page_id,
                    rec.scope,
                    rec.owner_id,
                    rec.decided_by,
                    rec.decided_ms,
                    rec.state
                ],
            )
            .map_err(db_err)?;
        Ok(rec)
    }

    /// Retract a publication: the row stays for the record with
    /// state `withdrawn`, and the derivation skips it from the
    /// next read on — the cascade it fed disappears with no
    /// other write.
    pub fn withdraw_unit_publication(&self, id: &str) -> SResult<()> {
        let n = self
            .conn
            .execute(
                "UPDATE unit_publications SET state='withdrawn' WHERE id=?1",
                params![id],
            )
            .map_err(db_err)?;
        if n == 0 {
            return Err("发布记录不存在".into());
        }
        Ok(())
    }

    pub fn list_unit_publications(&self, unit_id: &str) -> SResult<Vec<UnitPublicationRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, unit_id, version_id, page_id, scope, owner_id, decided_by, decided_ms, state FROM unit_publications WHERE unit_id=?1 ORDER BY decided_ms, id")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![unit_id], |r| {
                Ok(UnitPublicationRec {
                    id: r.get(0)?,
                    unit_id: r.get(1)?,
                    version_id: r.get(2)?,
                    page_id: r.get(3)?,
                    scope: r.get(4)?,
                    owner_id: r.get(5)?,
                    decided_by: r.get(6)?,
                    decided_ms: r.get(7)?,
                    state: r.get(8)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    fn live_unit_publications(&self) -> SResult<Vec<UnitPublicationRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, unit_id, version_id, page_id, scope, owner_id, decided_by, decided_ms, state FROM unit_publications WHERE state='live'")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(UnitPublicationRec {
                    id: r.get(0)?,
                    unit_id: r.get(1)?,
                    version_id: r.get(2)?,
                    page_id: r.get(3)?,
                    scope: r.get(4)?,
                    owner_id: r.get(5)?,
                    decided_by: r.get(6)?,
                    decided_ms: r.get(7)?,
                    state: r.get(8)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    // ---------- the derivation ----------

    /// One pass over every source fact, filtered to this
    /// viewer (DESIGN §1.3). Runs inside the caller's store
    /// lock; at organization scale (hundreds of containers)
    /// this is the same order of work `list_showroom` already
    /// does per request, so v1 carries no cache (DESIGN §1.4).
    pub fn derived_module_vis(&self, user: &UserRec) -> SResult<DerivedModuleVis> {
        let mut vis = DerivedModuleVis::default();
        let super_user = user.role == "super";

        // (b) Live decks: their pinned resolution, at their
        // scope. The submitter always reaches their own live
        // item; everyone else is reached by its scope.
        for item in self.list_showroom(Some("live"))? {
            let reachable = super_user
                || item.submitted_by == user.id
                || self.scope_reaches_user(user, &item.scope, &item.submitted_by)?;
            if !reachable {
                continue;
            }
            let Some(commit) = self.guest_item_commit(&item)? else {
                continue;
            };
            // A pin set desynced from the item's commit
            // publishes nothing through this item (the guest
            // funnel's caution, kept): never guess a version
            // set at a visibility boundary.
            let Ok(entries) = self.pinned_commit_entries(&item, &commit) else {
                continue;
            };
            for entry in &entries {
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

        // (a) Modules published on their own: the recorded
        // decisions, at their recorded scope.
        for pub_rec in self.live_unit_publications()? {
            let reachable = super_user
                || pub_rec.owner_id == user.id
                || self.scope_reaches_user(user, &pub_rec.scope, &pub_rec.owner_id)?;
            if !reachable {
                continue;
            }
            if pub_rec.version_id.is_empty() {
                // Whole module: every published version of
                // every rendition line.
                for rend in self.list_renditions(&pub_rec.unit_id)? {
                    for version in self.list_versions(&rend.id)? {
                        vis_add(&mut vis, &pub_rec.unit_id, &version, None);
                    }
                }
            } else {
                let Ok(version) = self.get_version(&pub_rec.version_id) else {
                    continue;
                };
                let rend = self.get_rendition(&version.rendition_id)?;
                if rend.unit_id != pub_rec.unit_id {
                    continue;
                }
                let pages = if pub_rec.page_id.is_empty() {
                    None
                } else {
                    Some(
                        [pub_rec.page_id.clone()]
                            .into_iter()
                            .collect::<HashSet<String>>(),
                    )
                };
                vis_add(&mut vis, &pub_rec.unit_id, &version, pages);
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
    /// `entries`, with `pins` applied — the deck source fact.
    fn mk_deck(
        o: &Org,
        submitter: &UserRec,
        scope: &str,
        state: &str,
        entries: Vec<crate::model::IndexEntry>,
        pins: Vec<String>,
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
        o.store.set_showroom_pins(&item.id, &head, &pins).unwrap();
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

    /// V1: a module published on its own at department tier
    /// (anchored on A) reaches A and its sub-department A1,
    /// never B. Written with `dept_sub`: the DESIGN's D2
    /// recommendation maps 「部门内」 to the subtree tier —
    /// the strict `dept` tier is pinned separately below.
    #[test]
    fn v1_own_publication_department_scope() {
        let o = org("v1");
        let m = mk_unit(&o, "M1", &o.alice.id);
        let v1 = mk_version(&o, &m.id, "1.0.0", &["pg_a"]);
        o.store
            .record_unit_publication(&m.id, "", "", "dept_sub", &o.alice.id, &o.lead.id)
            .unwrap();
        assert!(sees(&o, &o.alice, &v1.id));
        assert!(sees(&o, &o.a1m, &v1.id));
        assert!(!sees(&o, &o.bob, &v1.id));
        assert!(!sees_unit(&o, &o.bob, &m));
        assert!(sees(&o, &o.root_user, &v1.id));

        // The strict `dept` tier reaches direct members only:
        // A1 is NOT in range — the two tiers are not synonyms.
        let m2 = mk_unit(&o, "M1b", &o.alice.id);
        let w1 = mk_version(&o, &m2.id, "1.0.0", &["pg_a"]);
        o.store
            .record_unit_publication(&m2.id, "", "", "dept", &o.alice.id, &o.lead.id)
            .unwrap();
        assert!(sees(&o, &o.alice, &w1.id));
        assert!(!sees(&o, &o.a1m, &w1.id));
    }

    /// V2 + V6: a dept-scoped live deck cascades exactly its
    /// pinned version — the module's other versions (older and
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
            vec![v2.id.clone()],
        );
        assert!(sees(&o, &o.alice, &v2.id));
        assert!(!sees(&o, &o.alice, &v1.id));
        assert!(!sees(&o, &o.alice, &v3.id));
        // Cross-department: nothing at all.
        assert!(!sees(&o, &o.bob, &v2.id));
        assert!(!sees_unit(&o, &o.bob, &m));
    }

    /// V3: an org_public live deck's pinned version reaches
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
            vec![v1.id.clone()],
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
            vec![v1.id.clone()],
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
            vec![v1.id.clone()],
        );
        assert!(sees(&o, &o.bob, &v1.id));
        o.store.set_showroom_state(&item.id, "rejected").unwrap();
        assert!(!sees(&o, &o.bob, &v1.id));

        let m2 = mk_unit(&o, "M5b", &o.alice.id);
        let w1 = mk_version(&o, &m2.id, "1.0.0", &["pg_a"]);
        let rec = o
            .store
            .record_unit_publication(&m2.id, "", "", "org_public", &o.alice.id, &o.root_user.id)
            .unwrap();
        assert!(sees(&o, &o.bob, &w1.id));
        o.store.withdraw_unit_publication(&rec.id).unwrap();
        assert!(!sees(&o, &o.bob, &w1.id));
    }

    /// V7: an excerpt entry cascades only the excerpted pages
    /// of the pinned version — sibling pages of the same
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
            vec![v1.id.clone()],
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
            vec![v1.id.clone()],
        );
        assert!(sees(&o, &o.alice, &v1.id));
        assert!(sees(&o, &o.a1m, &v1.id));
    }

    /// V12: a single-page publication exposes exactly that
    /// page — not its sibling pages, not the whole version,
    /// not the module's other versions.
    #[test]
    fn v12_single_page_publication() {
        let o = org("v12");
        let m = mk_unit(&o, "M12", &o.alice.id);
        let v1 = mk_version(&o, &m.id, "1.0.0", &["pg_a", "pg_b", "pg_c"]);
        let v2 = mk_version(&o, &m.id, "2.0.0", &["pg_a"]);
        o.store
            .record_unit_publication(
                &m.id,
                &v1.id,
                "pg_c",
                "org_public",
                &o.alice.id,
                &o.root_user.id,
            )
            .unwrap();
        assert!(sees_page(&o, &o.bob, &v1.id, "pg_c"));
        assert!(!sees_page(&o, &o.bob, &v1.id, "pg_a"));
        assert!(!sees(&o, &o.bob, &v1.id));
        assert!(!sees(&o, &o.bob, &v2.id));
    }

    /// V13: two sources over one module union per viewer, and
    /// withdrawing one source leaves the other standing.
    #[test]
    fn v13_union_and_partial_withdrawal() {
        let o = org("v13");
        let m = mk_unit(&o, "M13", &o.alice.id);
        let v1 = mk_version(&o, &m.id, "1.0.0", &["pg_a"]);
        let v2 = mk_version(&o, &m.id, "2.0.0", &["pg_a"]);
        o.store
            .record_unit_publication(&m.id, &v1.id, "", "dept_sub", &o.alice.id, &o.lead.id)
            .unwrap();
        let org_rec = o
            .store
            .record_unit_publication(
                &m.id,
                &v2.id,
                "",
                "org_public",
                &o.alice.id,
                &o.root_user.id,
            )
            .unwrap();
        assert!(sees(&o, &o.alice, &v1.id));
        assert!(sees(&o, &o.alice, &v2.id));
        assert!(!sees(&o, &o.bob, &v1.id));
        assert!(sees(&o, &o.bob, &v2.id));
        o.store.withdraw_unit_publication(&org_rec.id).unwrap();
        assert!(!sees(&o, &o.bob, &v2.id));
        assert!(sees(&o, &o.alice, &v1.id));
    }

    /// V14 (derivation side): a publication decided at the
    /// department gate (decided_by = the dept_admin) with a
    /// department scope is visible inside the department with
    /// no administrator involvement in the record.
    #[test]
    fn v14_department_gate_publication() {
        let o = org("v14");
        let m = mk_unit(&o, "M14", &o.alice.id);
        let v1 = mk_version(&o, &m.id, "1.0.0", &["pg_a"]);
        let rec = o
            .store
            .record_unit_publication(&m.id, "", "", "dept_sub", &o.alice.id, &o.lead.id)
            .unwrap();
        assert_eq!(rec.decided_by, o.lead.id);
        assert!(sees(&o, &o.a1m, &v1.id));
        assert!(!sees(&o, &o.bob, &v1.id));
    }
}
