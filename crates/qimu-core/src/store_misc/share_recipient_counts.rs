//! Share recipient counting (line C1b): how many distinct
//! people a shared item — and, through the items that
//! currently present it, one canonical page entity — is
//! shared to.
//!
//! The data path this reads, end to end:
//!
//! - Identity shares live in `shares` (`item_kind` /
//!   `item_id` naming the shared object, `target_kind` /
//!   `target_id` naming a user, a department subtree, or a
//!   custom group). The server only creates the kinds
//!   `showroom`, `module_index`, and `product`; there is
//!   no share row that names a page or a module version
//!   directly, so a page is reached only through an item
//!   whose current presentation contains it.
//! - Link shares live in `link_shares`. A link has no
//!   target: the token is the credential, so its holders
//!   are unknowable. The only named recipients are the
//!   recorded claimers in `link_share_claims`, and only
//!   when the row carries a follow source
//!   (`source_kind` / `source_id`, recorded server-side
//!   for the same three kinds above) can a link be tied
//!   back to an item at all. `link_share_count` therefore
//!   rides beside the recipient count: it is the part of
//!   the audience no identity count can see.
//! - Recipient expansion is NOT reimplemented here. The
//!   identity set of one share is `share_recipients`
//!   (sharing.rs) verbatim — target user / department
//!   subtree members / group members, plus code claimers
//!   (`share_claims`) and library savers
//!   (`library_entries.share_id`), minus the sender and
//!   minus anyone who dismissed their record
//!   (`share_dismissals`). This module only unions those
//!   sets across shares and items and adds link claimers,
//!   so the count can never disagree with the
//!   update-notification fan-out about who a share
//!   reaches. Two inherited calibers to know: a
//!   password-gated share still counts its recipients
//!   (they hold the record; the content stays shut until
//!   unlock), and `share_recipients` filters disabled
//!   accounts only on the department arm, not for a
//!   directly targeted user or a group member.
//! - Expiry is applied here, before expansion: an
//!   expired share (`share_expired`) and an expired link
//!   row contribute neither recipients nor share counts,
//!   matching every read path that treats them as
//!   closed. `share_recipients` itself does not check
//!   expiry, so callers must not skip this module and
//!   expand raw rows when a live count is wanted.
//!
//! Page membership caliber: CURRENT PRESENTATION, the
//! same chain the share snapshot / fingerprint seats
//! read (`share_snapshot_bytes` /
//! `share_source_fingerprint`, both at the default
//! language resolution) —
//! `module_index`: main-branch head entries resolved at
//! no requested language, each resolved version's page
//! group in its landed language; `showroom`:
//! `canon_presented_versions` (pin board first, anchored
//! commit as fallback, active formal versions only);
//! `product`: every canonical ppt material's
//! `product_material_pages` at no requested language.
//! Consequences, stated plainly: a page that only a
//! non-default language group presents is not counted
//! for that item; a share whose server snapshot still
//! stands after its source moved or was deleted keeps
//! delivering the frozen pages, but no page-id manifest
//! of a snapshot is stored (only its fingerprint), so
//! such a share counts only while the source still
//! presents the page; legacy product materials
//! (`deck` / `index` reference forms) present no
//! canonical pages and never contribute. Closing any of
//! those needs a stored snapshot page manifest or an
//! any-language presentation read — neither exists yet,
//! and neither is invented here.

use crate::auth::now_ms;
use crate::store::*;
use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// Distinct-recipient counts for one shared item, or for
/// one page through every item presenting it. All counts
/// are over LIVE shares only (expired rows excluded).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ShareRecipientCounts {
    /// Distinct people across both channels: identity
    /// recipients union link claimers. Anonymous link
    /// holders are not in here and cannot be; see
    /// `link_share_count`.
    pub recipient_count: usize,
    /// Distinct identity recipients: the union of
    /// `share_recipients` over the live identity shares.
    pub identity_recipient_count: usize,
    /// Distinct recorded link claimers over the live
    /// link shares carrying this item as follow source,
    /// sender excluded.
    pub link_claimer_count: usize,
    /// Live identity shares (`shares` rows) in scope.
    /// A share every recipient dismissed still counts
    /// here; it simply contributes no recipients.
    pub share_count: usize,
    /// Live link shares (`link_shares` rows) in scope,
    /// including links nobody has claimed yet — the
    /// uncountable-audience signal.
    pub link_share_count: usize,
}

/// One page entity's counts, as `page_share_recipient_counts`
/// returns them (input order, duplicates repeated).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PageShareRecipientCount {
    pub page_id: String,
    pub counts: ShareRecipientCounts,
}

/// The accumulating recipient sets behind one item (or,
/// in the page batch, behind one page). Sets, not
/// counters, because the same person reached through a
/// department share, a group share, and a link claim is
/// one recipient.
#[derive(Default)]
struct RecipientAgg {
    identity: HashSet<String>,
    link_claimers: HashSet<String>,
    share_count: usize,
    link_share_count: usize,
}

impl RecipientAgg {
    fn counts(&self) -> ShareRecipientCounts {
        ShareRecipientCounts {
            recipient_count: self.identity.union(&self.link_claimers).count(),
            identity_recipient_count: self.identity.len(),
            link_claimer_count: self.link_claimers.len(),
            share_count: self.share_count,
            link_share_count: self.link_share_count,
        }
    }

    fn absorb(&mut self, other: &RecipientAgg) {
        self.identity.extend(other.identity.iter().cloned());
        self.link_claimers
            .extend(other.link_claimers.iter().cloned());
        self.share_count += other.share_count;
        self.link_share_count += other.link_share_count;
    }
}

impl Store {
    /// Live-share recipient counts for exactly one item
    /// (`item_kind`, `item_id`) — the item-level seat the
    /// page batch is built on. Any kind counts exactly
    /// what its rows say; kinds the server never creates
    /// (and legacy stock kinds) simply find whatever rows
    /// name them. An item with no live shares counts
    /// zero, never an error.
    pub fn share_recipient_counts_for_item(
        &self,
        item_kind: &str,
        item_id: &str,
    ) -> SResult<ShareRecipientCounts> {
        let aggs = self.share_item_aggs(Some((item_kind, item_id)))?;
        Ok(aggs
            .get(&(item_kind.to_string(), item_id.to_string()))
            .map(RecipientAgg::counts)
            .unwrap_or_default())
    }

    /// Live-share recipient counts for one canonical
    /// page entity: every live share / link share whose
    /// item currently presents the page (module header
    /// states the caliber), recipients unioned across
    /// items so a person reached through two items
    /// counts once.
    pub fn page_share_recipient_count(
        &self,
        page_id: &str,
    ) -> SResult<PageShareRecipientCount> {
        let mut out = self.page_share_recipient_counts(&[page_id.to_string()])?;
        Ok(out.pop().unwrap_or_default())
    }

    /// The batch form: one pass over the live shares,
    /// each shared item's recipient set and presented
    /// page set computed once, then intersected with the
    /// wanted pages. Output preserves input order and
    /// repeats duplicate ids; an empty id counts zero.
    /// Cost is O(live shares + shared items x their
    /// presentation) regardless of batch size — there is
    /// no reverse page-to-item index to prune with yet,
    /// so a wall-sized batch is the intended call shape,
    /// not one call per card.
    pub fn page_share_recipient_counts(
        &self,
        page_ids: &[String],
    ) -> SResult<Vec<PageShareRecipientCount>> {
        let wanted: HashSet<&str> = page_ids
            .iter()
            .map(String::as_str)
            .filter(|id| !id.is_empty())
            .collect();
        let mut by_page: HashMap<String, RecipientAgg> = HashMap::new();
        if !wanted.is_empty() {
            for ((item_kind, item_id), agg) in self.share_item_aggs(None)? {
                // Only the three kinds the server shares
                // present canonical pages; any other row
                // (legacy stock) has no page membership
                // this module can state.
                if !matches!(
                    item_kind.as_str(),
                    "showroom" | "module_index" | "product"
                ) {
                    continue;
                }
                for page_id in self.presented_page_ids(&item_kind, &item_id)? {
                    if wanted.contains(page_id.as_str()) {
                        by_page.entry(page_id).or_default().absorb(&agg);
                    }
                }
            }
        }
        Ok(page_ids
            .iter()
            .map(|page_id| PageShareRecipientCount {
                counts: by_page
                    .get(page_id)
                    .map(RecipientAgg::counts)
                    .unwrap_or_default(),
                page_id: page_id.clone(),
            })
            .collect())
    }

    /// Recipient aggregates per shared item over every
    /// live identity share and live sourced link share,
    /// or only the one named item when `only` is set.
    /// Identity expansion delegates to `share_recipients`
    /// per share; link claimers come from one join.
    fn share_item_aggs(
        &self,
        only: Option<(&str, &str)>,
    ) -> SResult<HashMap<(String, String), RecipientAgg>> {
        let wanted = |kind: &str, id: &str| match only {
            Some((k, i)) => kind == k && id == i,
            None => true,
        };
        let mut aggs: HashMap<(String, String), RecipientAgg> = HashMap::new();
        for share in self.list_shares()? {
            let kind = share["item_kind"].as_str().unwrap_or("");
            let id = share["item_id"].as_str().unwrap_or("");
            if kind.is_empty() || id.is_empty() || !wanted(kind, id) {
                continue;
            }
            if share_expired(&share) {
                continue;
            }
            let agg = aggs
                .entry((kind.to_string(), id.to_string()))
                .or_default();
            agg.share_count += 1;
            for uid in self.share_recipients(&share)? {
                agg.identity.insert(uid);
            }
        }
        let now = now_ms();
        // Live link rows in scope: the count signal,
        // claimed or not. Rows without a follow source
        // name no item and cannot be attributed.
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT source_kind, source_id, expires_ms FROM link_shares \
                     WHERE source_kind<>'' AND source_id<>''",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            for (kind, id, expires_ms) in rows {
                if !wanted(&kind, &id) || (expires_ms > 0 && expires_ms <= now) {
                    continue;
                }
                aggs.entry((kind, id)).or_default().link_share_count += 1;
            }
        }
        // Recorded claimers of those live links, sender
        // excluded — the named part of a link audience.
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT ls.source_kind, ls.source_id, ls.from_user, \
                            ls.expires_ms, c.user_id \
                     FROM link_shares ls \
                     JOIN link_share_claims c ON c.token_hash = ls.token_hash \
                     WHERE ls.source_kind<>'' AND ls.source_id<>''",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            for (kind, id, from_user, expires_ms, user_id) in rows {
                if !wanted(&kind, &id)
                    || (expires_ms > 0 && expires_ms <= now)
                    || user_id.is_empty()
                    || user_id == from_user
                {
                    continue;
                }
                aggs.entry((kind, id))
                    .or_default()
                    .link_claimers
                    .insert(user_id);
            }
        }
        Ok(aggs)
    }

    /// The canonical page entities one shareable item
    /// currently presents at the default language
    /// resolution — the module header states the caliber
    /// and its limits. A vanished item presents nothing
    /// (its standing snapshot, if any, has no stored
    /// page manifest to count from); a presentation read
    /// error propagates rather than silently undercount.
    fn presented_page_ids(
        &self,
        item_kind: &str,
        item_id: &str,
    ) -> SResult<HashSet<String>> {
        let mut out = HashSet::new();
        match item_kind {
            "module_index" => {
                if let Some(head) = self.get_module_index_branch_head(item_id, "main")? {
                    let entries =
                        self.read_module_index_entries_resolved_for_language(&head, None)?;
                    for entry in &entries {
                        for page in self.list_module_pages(&entry.version_id, &entry.language)? {
                            out.insert(page.id);
                        }
                    }
                }
            }
            "showroom" => {
                if let Some(item) = self.get_showroom(item_id)? {
                    for (_version, _language, pages) in self.canon_presented_versions(&item) {
                        out.extend(pages);
                    }
                }
            }
            "product" => {
                for material in self.list_product_materials(item_id)? {
                    if let Some(pages) = self.product_material_pages(&material, None)? {
                        out.extend(pages.into_iter().map(|page| page.page_id));
                    }
                }
            }
            _ => {}
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(tag: &str) -> (std::path::PathBuf, Store) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "qimu-src-{tag}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::open(&root).unwrap();
        (root, store)
    }

    /// One module / formal version / zh group holding
    /// pages p1+p2, one index fixing that version, one
    /// showroom anchored on the index, one product whose
    /// ppt material pins the version — plus the people
    /// and targets the shares below name. Rows are
    /// inserted directly: the counting seats read
    /// presentation and share rows, never page bytes.
    fn fixture(tag: &str) -> (std::path::PathBuf, Store) {
        let (root, store) = temp_store(tag);
        store
            .conn
            .execute_batch(
                "INSERT INTO departments(id, name, parent_id) VALUES
                   ('dept-parent', '研发部', NULL),
                   ('dept-child', '前端组', 'dept-parent');
                 INSERT INTO users(id, username, display_name, password_hash, role) VALUES
                   ('alice', 'alice', 'alice', 'x', 'member'),
                   ('bob', 'bob', 'bob', 'x', 'member'),
                   ('carol', 'carol', 'carol', 'x', 'member'),
                   ('dave', 'dave', 'dave', 'x', 'member'),
                   ('erin', 'erin', 'erin', 'x', 'member'),
                   ('frank', 'frank', 'frank', 'x', 'member'),
                   ('grace', 'grace', 'grace', 'x', 'member');
                 INSERT INTO user_depts(user_id, dept_id) VALUES ('bob', 'dept-child');
                 INSERT INTO custom_groups(id, name, owner_id, created_ms)
                   VALUES ('g1', '项目组', 'alice', 1);
                 INSERT INTO custom_group_members(group_id, user_id) VALUES
                   ('g1', 'alice'), ('g1', 'carol');
                 INSERT INTO modules(id, name, created_ms) VALUES ('mod1', '模块甲', 1);
                 INSERT INTO module_versions(id, module_id, kind, number, created_ms)
                   VALUES ('ver1', 'mod1', 'formal', '1.0.0', 1);
                 INSERT INTO module_language_contents(id, version_id, language)
                   VALUES ('lc1', 'ver1', 'zh');
                 INSERT INTO module_page_groups(id, language_content_id)
                   VALUES ('pg1', 'lc1');
                 INSERT INTO module_pages(id) VALUES ('p1'), ('p2'), ('p-other');
                 INSERT INTO module_page_references(id, group_id, page_id, position) VALUES
                   ('ref1', 'pg1', 'p1', 0), ('ref2', 'pg1', 'p2', 1);
                 INSERT INTO module_indexes(id, name, created_ms)
                   VALUES ('idx1', '分享索引', 1);
                 INSERT INTO module_index_commits
                   (id, index_id, branch, author, message, created_ms)
                   VALUES ('commit1', 'idx1', 'main', 'alice', 'c1', 1);
                 INSERT INTO module_index_branches
                   (index_id, name, head_commit_id, created_ms)
                   VALUES ('idx1', 'main', 'commit1', 1);
                 INSERT INTO module_index_entries
                   (commit_id, position, module_id, version_id, language,
                    policy_json, entry_json)
                   VALUES ('commit1', 0, 'mod1', 'ver1', 'zh',
                           '{\"mode\":\"fixed\"}', '{}');
                 INSERT INTO showroom
                   (id, title, submitted_by, state, created_ms, scope,
                    canon_index_id, canon_commit_id)
                   VALUES ('show1', '分享演示', 'alice', 'live', 1, 'private',
                           'idx1', 'commit1');
                 INSERT INTO products(id, name, created_ms)
                   VALUES ('prod1', '产品甲', 1);
                 INSERT INTO product_materials
                   (id, product_id, kind, ref_kind, ref_id)
                   VALUES ('mat1', 'prod1', 'ppt', 'module_version', 'ver1');",
            )
            .unwrap();
        (root, store)
    }

    #[test]
    fn page_counts_union_identity_and_link_recipients() {
        let (root, store) = fixture("union");
        // Department share: bob, through the child dept.
        store
            .create_share("module_index", "idx1", "分享索引", "alice", "dept", "dept-parent", "")
            .unwrap();
        // Group share: carol; alice the sender is a
        // member too and must not count herself.
        store
            .create_share("module_index", "idx1", "分享索引", "alice", "group", "g1", "")
            .unwrap();
        // Direct share to bob again (dedup), claimed by
        // dave through its code.
        let direct = store
            .create_share("module_index", "idx1", "分享索引", "alice", "user", "bob", "")
            .unwrap();
        store.claim_share(&direct, "dave").unwrap();
        // A live share erin dismissed: counts as a share,
        // contributes no recipient.
        let dismissed = store
            .create_share("module_index", "idx1", "分享索引", "alice", "user", "erin", "")
            .unwrap();
        assert!(store.dismiss_share(&dismissed, "erin").unwrap());
        // An expired share to erin: closed, counts for
        // nothing at all.
        store
            .create_share_coded(
                "module_index", "idx1", "分享索引", "alice", "user", "erin", "", 1,
            )
            .unwrap();
        // A live sourced link claimed by bob (already an
        // identity recipient) and erin (link-only), and
        // an expired link claimed by frank alone.
        store
            .create_link_share("hash-live", "分享索引", "module_index", "", "alice", "fh", "a.pptx", 1, 0)
            .unwrap();
        store
            .set_link_share_options("hash-live", "", "module_index", "idx1", "")
            .unwrap();
        // T6 per-device claim: "" is the no-install-id
        // empty-device bucket; "fh" is the delivered
        // package hash, the link's file_hash above.
        store.claim_link_share_record("hash-live", "bob", "", "fh").unwrap();
        store.claim_link_share_record("hash-live", "erin", "", "fh").unwrap();
        store
            .create_link_share("hash-dead", "分享索引", "module_index", "", "alice", "fh", "a.pptx", 1, 1)
            .unwrap();
        store
            .set_link_share_options("hash-dead", "", "module_index", "idx1", "")
            .unwrap();
        store.claim_link_share_record("hash-dead", "frank", "", "fh").unwrap();

        // Item seat: identity {bob, carol, dave}, link
        // claimers {bob, erin}, union of four.
        let item = store
            .share_recipient_counts_for_item("module_index", "idx1")
            .unwrap();
        assert_eq!(item.identity_recipient_count, 3);
        assert_eq!(item.link_claimer_count, 2);
        assert_eq!(item.recipient_count, 4);
        assert_eq!(item.share_count, 4, "expired share excluded");
        assert_eq!(item.link_share_count, 1, "expired link excluded");

        // The same counts land on both presented pages;
        // an unpresented page and an empty id count zero;
        // order and duplicates are preserved.
        let pages = store
            .page_share_recipient_counts(&[
                "p1".to_string(),
                "p-other".to_string(),
                "p2".to_string(),
                "p1".to_string(),
                String::new(),
            ])
            .unwrap();
        assert_eq!(pages[0].counts, item);
        assert_eq!(pages[1].counts, ShareRecipientCounts::default());
        assert_eq!(pages[2].counts, item);
        assert_eq!(pages[3], pages[0]);
        assert_eq!(pages[4].counts, ShareRecipientCounts::default());
        assert_eq!(store.page_share_recipient_count("p1").unwrap().counts, item);

        // Showroom and product items presenting the same
        // page union in: frank via the showroom, grace
        // via the product, two more live shares.
        store
            .create_share("showroom", "show1", "分享演示", "alice", "user", "frank", "")
            .unwrap();
        store
            .create_share("product", "prod1", "产品甲", "alice", "user", "grace", "")
            .unwrap();
        let page = store.page_share_recipient_count("p1").unwrap();
        assert_eq!(page.counts.identity_recipient_count, 5);
        assert_eq!(page.counts.link_claimer_count, 2);
        assert_eq!(page.counts.recipient_count, 6);
        assert_eq!(page.counts.share_count, 6);
        assert_eq!(page.counts.link_share_count, 1);

        // An unshared item counts zero, never an error.
        assert_eq!(
            store
                .share_recipient_counts_for_item("module_index", "no-such")
                .unwrap(),
            ShareRecipientCounts::default()
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
