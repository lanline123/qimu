//! Smart-group manual confirmation (B/C split, line C):
//! the human confirm/reject flow over the four-category
//! grouping report (line B). This module owns ONLY the
//! confirmation flow; it does not compute groups. Until
//! line B's grouping lands, the flow docks on the expected
//! grouping structure below ([`SmartPageGroup`]): a group
//! id, one of the four categories, the recommended
//! standard page (winner), the member page entities and
//! the grouping reason. When line B lands, its report
//! maps onto this structure field by field; nothing here
//! needs to know how the groups were derived.
//!
//! Standing rules of the flow:
//! - Before a human confirms a group, NOTHING in the
//!   library changes. The session is pure in-memory state:
//!   constructing it and rejecting a group take no
//!   connection at all, so there is no write path to take.
//! - Confirming a group builds standard references
//!   through the existing page-merge path ([`merge_pages`]):
//!   every non-standard member is merged into the standard
//!   page, its references repoint (reference ids and
//!   positions do not move) and a merge record is written
//!   per member. No second reference-building mechanism.
//! - A group confirms whole or not at all: every member
//!   is preflighted (exists, not already consumed, not on
//!   a published pin board) before the first merge runs,
//!   and a mid-group failure undoes the merges already
//!   done in this confirmation before reporting.
//! - Undo follows the existing caliber ([`unmerge_pages`]):
//!   recorded references still pointing at the standard
//!   page are restored, a reference a later operation
//!   repointed refuses the whole undo, deleted references
//!   stay deleted, and edits to the standard page after
//!   the confirmation are never rolled back.

use super::*;

/// The four categories of the grouping report (line B).
/// The category is report metadata for the confirmation
/// UI (how strong the same-page signal is); it never
/// gates confirmation — fingerprint is a hint, never a
/// gate (design V2 §2.1), so every category confirms
/// through the same manual path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmartGroupCategory {
    /// Identical content fingerprint.
    ExactDuplicate,
    /// Same normalized text, different content.
    SameText,
    /// Same loose fingerprint (re-save drift).
    SameLoose,
    /// Weaker suspected-same-page signal.
    SuspectedSimilar,
}

/// One group of the expected grouping structure: page
/// entities the report believes are the same page, with
/// the recommended standard page the others should
/// reference after confirmation. `member_page_ids`
/// includes the standard page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartPageGroup {
    pub group_id: String,
    pub category: SmartGroupCategory,
    /// Recommended standard page; must be a member. The
    /// human may confirm onto a different member instead
    /// ([`SmartConfirmSession::confirm_as`]).
    pub standard_page_id: String,
    pub member_page_ids: Vec<String>,
    /// Why the report grouped these pages (shown to the
    /// human; never parsed).
    pub reason: String,
}

/// Where one group stands in the confirmation flow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum SmartGroupDecision {
    /// Not yet decided; the library is untouched.
    Pending,
    /// Confirmed: the merge records this confirmation
    /// wrote, in member order. The undo handle.
    Confirmed { merge_ids: Vec<String> },
    /// Rejected by the human; the library is untouched
    /// and the group cannot be confirmed afterwards.
    Rejected,
}

/// One group plus its decision, as the confirmation UI
/// lists them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartConfirmEntry {
    pub group: SmartPageGroup,
    pub decision: SmartGroupDecision,
}

/// The result of confirming one group: the standard page
/// every member now references, the merge records
/// written, and the union of modules the merges touched
/// (the set a caller's publish-permission check must
/// cover, same caliber as [`PageMergeOutcome`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartConfirmOutcome {
    pub group_id: String,
    pub standard_page_id: String,
    pub merge_ids: Vec<String>,
    pub affected_module_ids: Vec<String>,
}

/// The result of undoing one confirmed group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartConfirmUndoOutcome {
    pub group_id: String,
    pub restored_reference_ids: Vec<String>,
}

fn invalid(message: String) -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName(message)
}

/// A manual-confirmation session over one grouping
/// report. Pure in-memory state: building the session,
/// listing it and rejecting groups never touch the
/// library. Only [`Self::confirm`] / [`Self::confirm_as`]
/// and [`Self::undo`] take a connection, and they write
/// exclusively through the existing merge/unmerge path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartConfirmSession {
    entries: Vec<SmartConfirmEntry>,
}

impl SmartConfirmSession {
    /// Open a session over a grouping report. Validates
    /// the expected structure only — no library access:
    /// group ids are unique and non-empty, every group
    /// has at least two distinct members including its
    /// standard page, and no page sits in two groups (a
    /// page confirmed into one standard page cannot also
    /// be pending in another group). Duplicate members
    /// inside one group are folded.
    pub fn new(groups: Vec<SmartPageGroup>) -> Result<Self, String> {
        let mut group_ids: Vec<String> = Vec::new();
        let mut seen_pages: Vec<String> = Vec::new();
        let mut entries = Vec::new();
        for mut group in groups {
            if group.group_id.is_empty() {
                return Err("smart group id must not be empty".to_string());
            }
            if group_ids.contains(&group.group_id) {
                return Err(format!("duplicate smart group id {}", group.group_id));
            }
            group_ids.push(group.group_id.clone());
            let mut members: Vec<String> = Vec::new();
            for page_id in group.member_page_ids.drain(..) {
                if page_id.is_empty() {
                    return Err(format!("smart group {} has an empty member page id", group.group_id));
                }
                if !members.contains(&page_id) {
                    members.push(page_id);
                }
            }
            if members.len() < 2 {
                return Err(format!(
                    "smart group {} needs at least two distinct member pages",
                    group.group_id
                ));
            }
            if !members.contains(&group.standard_page_id) {
                return Err(format!(
                    "smart group {} standard page {} is not one of its members",
                    group.group_id, group.standard_page_id
                ));
            }
            for page_id in &members {
                if seen_pages.contains(page_id) {
                    return Err(format!(
                        "page {page_id} sits in more than one smart group"
                    ));
                }
                seen_pages.push(page_id.clone());
            }
            group.member_page_ids = members;
            entries.push(SmartConfirmEntry {
                group,
                decision: SmartGroupDecision::Pending,
            });
        }
        Ok(Self { entries })
    }

    /// Every group with its decision, in report order.
    pub fn entries(&self) -> &[SmartConfirmEntry] {
        &self.entries
    }

    /// Groups still awaiting a human decision.
    pub fn pending_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| e.decision == SmartGroupDecision::Pending)
            .count()
    }

    fn entry_mut(&mut self, group_id: &str) -> Result<&mut SmartConfirmEntry, String> {
        self.entries
            .iter_mut()
            .find(|e| e.group.group_id == group_id)
            .ok_or_else(|| format!("no smart group {group_id} in this session"))
    }

    /// Reject one pending group. In-memory only: the
    /// library is untouched, and a rejected group can no
    /// longer be confirmed in this session.
    pub fn reject(&mut self, group_id: &str) -> Result<(), String> {
        let entry = self.entry_mut(group_id)?;
        match entry.decision {
            SmartGroupDecision::Pending => {
                entry.decision = SmartGroupDecision::Rejected;
                Ok(())
            }
            SmartGroupDecision::Confirmed { .. } => Err(format!(
                "smart group {group_id} is already confirmed; undo it instead of rejecting"
            )),
            SmartGroupDecision::Rejected => {
                Err(format!("smart group {group_id} is already rejected"))
            }
        }
    }

    /// Confirm one pending group onto its recommended
    /// standard page. See [`Self::confirm_as`].
    pub fn confirm(
        &mut self,
        conn: &mut Connection,
        group_id: &str,
        author: &str,
        base_languages: &[String],
    ) -> rusqlite::Result<SmartConfirmOutcome> {
        let standard = self
            .entries
            .iter()
            .find(|e| e.group.group_id == group_id)
            .map(|e| e.group.standard_page_id.clone())
            .ok_or_else(|| {
                invalid(format!("no smart group {group_id} in this session"))
            })?;
        self.confirm_as(conn, group_id, &standard, author, base_languages)
    }

    /// Confirm one pending group onto `standard_page_id`
    /// (a member the human picked; the recommended one
    /// unless they chose otherwise): every other member
    /// is merged into the standard page through
    /// [`merge_pages`], so their references become
    /// standard references to it and each merge is
    /// recorded and undoable. The whole group is
    /// preflighted before the first write — a member
    /// that is missing, already consumed by an earlier
    /// merge, or on a published pin board refuses the
    /// confirmation with nothing changed and the group
    /// still pending. A failure mid-group (a race the
    /// preflight could not see) undoes this confirmation's
    /// earlier merges before the error is reported.
    pub fn confirm_as(
        &mut self,
        conn: &mut Connection,
        group_id: &str,
        standard_page_id: &str,
        author: &str,
        base_languages: &[String],
    ) -> rusqlite::Result<SmartConfirmOutcome> {
        let entry = self
            .entries
            .iter()
            .find(|e| e.group.group_id == group_id)
            .ok_or_else(|| invalid(format!("no smart group {group_id} in this session")))?;
        match &entry.decision {
            SmartGroupDecision::Pending => {}
            SmartGroupDecision::Confirmed { .. } => {
                return Err(invalid(format!(
                    "smart group {group_id} is already confirmed"
                )));
            }
            SmartGroupDecision::Rejected => {
                return Err(invalid(format!(
                    "smart group {group_id} was rejected and cannot be confirmed"
                )));
            }
        }
        let members = entry.group.member_page_ids.clone();
        if !members.iter().any(|m| m.as_str() == standard_page_id) {
            return Err(invalid(format!(
                "standard page {standard_page_id} is not a member of smart group {group_id}"
            )));
        }
        let losers: Vec<String> = members
            .iter()
            .filter(|m| m.as_str() != standard_page_id)
            .cloned()
            .collect();

        // Preflight the whole group before any write, so
        // a refused confirmation changes nothing. The
        // checks mirror merge_pages' admission rules; the
        // merge itself re-checks them and stays the
        // authority.
        let winner = resolve_page_merge_winner(conn, standard_page_id)?;
        if losers.contains(&winner) {
            return Err(invalid(
                "the standard page already resolves to a group member through an earlier merge"
                    .to_string(),
            ));
        }
        let pinned = pinned_page_ids(conn, base_languages)?;
        for page_id in std::iter::once(&winner).chain(losers.iter()) {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM module_pages WHERE id=?1)",
                params![page_id],
                |r| r.get(0),
            )?;
            if !exists {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
            if pinned.contains(page_id) {
                return Err(invalid(
                    "a page on a published pin board cannot be merged".to_string(),
                ));
            }
        }
        for loser in &losers {
            let consumed: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM module_page_merges WHERE loser_id=?1)",
                params![loser],
                |r| r.get(0),
            )?;
            if consumed {
                return Err(invalid(format!(
                    "page {loser} has already been merged; undo that merge before merging it again"
                )));
            }
        }

        let mut merge_ids: Vec<String> = Vec::new();
        let mut affected: Vec<String> = Vec::new();
        for loser in &losers {
            match merge_pages(conn, &winner, loser, author, base_languages) {
                Ok(outcome) => {
                    merge_ids.push(outcome.record.id);
                    for module_id in outcome.affected_module_ids {
                        if !affected.contains(&module_id) {
                            affected.push(module_id);
                        }
                    }
                }
                Err(err) => {
                    // Compensation: undo this confirmation's
                    // earlier merges so the group never lands
                    // half-confirmed. Best effort — the
                    // original error is the one reported.
                    for merge_id in merge_ids.iter().rev() {
                        let _ = unmerge_pages(conn, merge_id);
                    }
                    return Err(err);
                }
            }
        }
        affected.sort();
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.group.group_id == group_id)
            .expect("group checked above");
        entry.decision = SmartGroupDecision::Confirmed {
            merge_ids: merge_ids.clone(),
        };
        Ok(SmartConfirmOutcome {
            group_id: group_id.to_string(),
            standard_page_id: winner,
            merge_ids,
            affected_module_ids: affected,
        })
    }

    /// Undo one confirmed group through [`unmerge_pages`]
    /// (existing caliber): every recorded reference still
    /// pointing at the standard page is restored to its
    /// member, a reference a later operation repointed
    /// refuses the whole undo before anything is restored,
    /// deleted references stay deleted, and post-confirm
    /// edits to the standard page are not rolled back.
    /// The group returns to pending so the human can
    /// decide again.
    pub fn undo(
        &mut self,
        conn: &mut Connection,
        group_id: &str,
    ) -> rusqlite::Result<SmartConfirmUndoOutcome> {
        let entry = self
            .entries
            .iter()
            .find(|e| e.group.group_id == group_id)
            .ok_or_else(|| invalid(format!("no smart group {group_id} in this session")))?;
        let merge_ids = match &entry.decision {
            SmartGroupDecision::Confirmed { merge_ids } => merge_ids.clone(),
            SmartGroupDecision::Pending => {
                return Err(invalid(format!(
                    "smart group {group_id} is not confirmed; nothing to undo"
                )));
            }
            SmartGroupDecision::Rejected => {
                return Err(invalid(format!(
                    "smart group {group_id} was rejected; nothing to undo"
                )));
            }
        };
        // Preflight every record before restoring any, so
        // a conflict refuses the whole group undo with
        // nothing partially restored (unmerge_pages' own
        // per-merge refusal, lifted to the group).
        for merge_id in &merge_ids {
            let record = get_page_merge(conn, merge_id)?
                .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
            for reference_id in &record.reference_ids {
                let current: Option<String> = conn
                    .query_row(
                        "SELECT page_id FROM module_page_references WHERE id=?1",
                        params![reference_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(page_id) = current {
                    if page_id != record.winner_id {
                        return Err(invalid(format!(
                            "undo merge conflicts: recorded reference {reference_id} no longer points at the winner"
                        )));
                    }
                }
            }
        }
        let mut restored: Vec<String> = Vec::new();
        for merge_id in merge_ids.iter().rev() {
            let outcome = unmerge_pages(conn, merge_id)?;
            restored.extend(outcome.restored_reference_ids);
        }
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.group.group_id == group_id)
            .expect("group checked above");
        entry.decision = SmartGroupDecision::Pending;
        Ok(SmartConfirmUndoOutcome {
            group_id: group_id.to_string(),
            restored_reference_ids: restored,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(id: &str, standard: &str, members: &[&str]) -> SmartPageGroup {
        SmartPageGroup {
            group_id: id.to_string(),
            category: SmartGroupCategory::SameLoose,
            standard_page_id: standard.to_string(),
            member_page_ids: members.iter().map(|m| m.to_string()).collect(),
            reason: "test".to_string(),
        }
    }

    /// A library with three same-page entities spread over
    /// two modules, plus one unrelated page. Returns the
    /// connection, both version ids and the page ids
    /// (standard, member B, member C, unrelated).
    fn library() -> (Connection, String, String, String, String, String, String) {
        let mut conn = Connection::open_in_memory().unwrap();
        install(&conn).unwrap();
        let m1 = create_module(&conn, "M1", "").unwrap();
        let m2 = create_module(&conn, "M2", "").unwrap();
        let v1 = create_version(&conn, &m1.id, VersionKind::Draft, None).unwrap();
        let v2 = create_version(&conn, &m2.id, VersionKind::Draft, None).unwrap();
        let a = append_page(&mut conn, &v1.id, "zh", "hash-a", "A", "").unwrap();
        let b = append_page(&mut conn, &v1.id, "zh", "hash-b", "B", "").unwrap();
        let c = append_page(&mut conn, &v2.id, "zh", "hash-c", "C", "").unwrap();
        let x = append_page(&mut conn, &v1.id, "zh", "hash-x", "X", "").unwrap();
        (conn, v1.id, v2.id, a.id, b.id, c.id, x.id)
    }

    fn snapshot(conn: &Connection) -> Vec<(String, String, i64)> {
        let mut stmt = conn
            .prepare(
                "SELECT id, page_id, position FROM module_page_references ORDER BY id",
            )
            .unwrap();
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .unwrap();
        rows.collect::<Result<Vec<_>, _>>().unwrap()
    }

    fn merge_count(conn: &Connection) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM module_page_merges", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn session_validation_rejects_malformed_groups() {
        // Standard page outside the members.
        assert!(SmartConfirmSession::new(vec![group("g", "z", &["a", "b"])]).is_err());
        // Fewer than two distinct members (duplicates fold).
        assert!(SmartConfirmSession::new(vec![group("g", "a", &["a", "a"])]).is_err());
        // Duplicate group id.
        assert!(SmartConfirmSession::new(vec![
            group("g", "a", &["a", "b"]),
            group("g", "c", &["c", "d"]),
        ])
        .is_err());
        // One page in two groups.
        assert!(SmartConfirmSession::new(vec![
            group("g1", "a", &["a", "b"]),
            group("g2", "b", &["b", "c"]),
        ])
        .is_err());
        // Well-formed report opens fully pending.
        let session = SmartConfirmSession::new(vec![
            group("g1", "a", &["a", "b"]),
            group("g2", "c", &["c", "d", "d"]),
        ])
        .unwrap();
        assert_eq!(session.pending_count(), 2);
        assert_eq!(session.entries()[1].group.member_page_ids.len(), 2);
    }

    #[test]
    fn nothing_changes_before_confirmation_and_reject_is_final() {
        let (conn, _v1, _v2, a, b, c, x) = library();
        let before = snapshot(&conn);
        let _ = &x;
        let mut session =
            SmartConfirmSession::new(vec![group("g1", &a, &[&a, &b, &c])]).unwrap();
        // Opening and listing the session wrote nothing.
        assert_eq!(snapshot(&conn), before);
        assert_eq!(merge_count(&conn), 0);
        session.reject("g1").unwrap();
        assert_eq!(session.pending_count(), 0);
        // Rejecting wrote nothing either.
        assert_eq!(snapshot(&conn), before);
        assert_eq!(merge_count(&conn), 0);
        // A rejected group cannot be confirmed or re-rejected.
        let mut conn = conn;
        assert!(session.confirm(&mut conn, "g1", "tester", &[]).is_err());
        assert!(session.reject("g1").is_err());
        assert_eq!(snapshot(&conn), before);
        assert_eq!(merge_count(&conn), 0);
    }

    #[test]
    fn confirm_builds_standard_references_through_page_merge() {
        let (mut conn, v1, v2, a, b, c, x) = library();
        let before = snapshot(&conn);
        let mut session =
            SmartConfirmSession::new(vec![group("g1", &a, &[&a, &b, &c])]).unwrap();
        let outcome = session.confirm(&mut conn, "g1", "tester", &[]).unwrap();
        assert_eq!(outcome.standard_page_id, a);
        assert_eq!(outcome.merge_ids.len(), 2);
        assert_eq!(outcome.affected_module_ids.len(), 2);
        // Every member reference now points at the standard
        // page; reference ids and positions did not move,
        // and the unrelated page is untouched.
        let after = snapshot(&conn);
        assert_eq!(after.len(), before.len());
        for ((id, page, pos), (bid, _bpage, bpos)) in after.iter().zip(before.iter()) {
            assert_eq!(id, bid);
            assert_eq!(pos, bpos);
            assert!(page == &a || page == &x, "reference {id} points at {page}");
        }
        let v1_pages = list_pages(&conn, &v1, "zh").unwrap();
        assert_eq!(
            v1_pages.iter().map(|p| p.id.clone()).collect::<Vec<_>>(),
            vec![a.clone(), a.clone(), x.clone()]
        );
        let v2_pages = list_pages(&conn, &v2, "zh").unwrap();
        assert_eq!(v2_pages[0].id, a);
        // The merges are recorded (the undo handle) and the
        // group no longer decides twice.
        assert_eq!(merge_count(&conn), 2);
        assert_eq!(session.pending_count(), 0);
        assert!(session.confirm(&mut conn, "g1", "tester", &[]).is_err());
        assert!(session.reject("g1").is_err());
    }

    #[test]
    fn confirm_as_lets_the_human_pick_another_standard_page() {
        let (mut conn, _v1, _v2, a, b, c, _x) = library();
        let mut session =
            SmartConfirmSession::new(vec![group("g1", &a, &[&a, &b, &c])]).unwrap();
        // A non-member standard page is refused, zero change.
        let before = snapshot(&conn);
        assert!(session
            .confirm_as(&mut conn, "g1", "no-such-page", "tester", &[])
            .is_err());
        assert_eq!(snapshot(&conn), before);
        assert_eq!(session.pending_count(), 1);
        let outcome = session
            .confirm_as(&mut conn, "g1", &b, "tester", &[])
            .unwrap();
        assert_eq!(outcome.standard_page_id, b);
        for (_id, page, _pos) in snapshot(&conn) {
            assert!(&page == &b || &page == &_x);
        }
    }

    #[test]
    fn refused_confirmation_changes_nothing_and_stays_pending() {
        let (mut conn, v1, _v2, a, b, c, _x) = library();
        // Consume member C through an earlier manual merge:
        // the group confirmation must refuse whole, without
        // merging B first.
        merge_pages(&mut conn, &a, &c, "tester", &[]).unwrap();
        let before = snapshot(&conn);
        let mut session =
            SmartConfirmSession::new(vec![group("g1", &a, &[&a, &b, &c])]).unwrap();
        assert!(session.confirm(&mut conn, "g1", "tester", &[]).is_err());
        assert_eq!(snapshot(&conn), before);
        assert_eq!(merge_count(&conn), 1);
        assert_eq!(session.pending_count(), 1);
        // B still stands on its own reference.
        let pages = list_pages(&conn, &v1, "zh").unwrap();
        assert!(pages.iter().any(|p| p.id == b));
    }

    #[test]
    fn undo_restores_members_and_spares_standard_page_edits() {
        let (mut conn, v1, v2, a, b, c, _x) = library();
        let before = snapshot(&conn);
        let mut session =
            SmartConfirmSession::new(vec![group("g1", &a, &[&a, &b, &c])]).unwrap();
        // Undo before confirmation is refused.
        assert!(session.undo(&mut conn, "g1").is_err());
        session.confirm(&mut conn, "g1", "tester", &[]).unwrap();
        // The standard page is edited after confirmation;
        // the undo must not roll that back (existing
        // unmerge caliber).
        update_page(&conn, &a, "hash-a2", "A edited", "").unwrap();
        let undone = session.undo(&mut conn, "g1").unwrap();
        assert_eq!(undone.restored_reference_ids.len(), 2);
        assert_eq!(snapshot(&conn), before);
        assert_eq!(merge_count(&conn), 0);
        assert_eq!(session.pending_count(), 1);
        let pages = list_pages(&conn, &v1, "zh").unwrap();
        assert_eq!(pages[0].title, "A edited");
        assert!(pages.iter().any(|p| p.id == b));
        assert_eq!(list_pages(&conn, &v2, "zh").unwrap()[0].id, c);
        // The group can be decided again after undo.
        session.reject("g1").unwrap();
        assert_eq!(session.pending_count(), 0);
    }

    #[test]
    fn undo_conflict_refuses_the_whole_group() {
        let (mut conn, v1, _v2, a, b, c, x) = library();
        let mut session =
            SmartConfirmSession::new(vec![group("g1", &a, &[&a, &b, &c])]).unwrap();
        session.confirm(&mut conn, "g1", "tester", &[]).unwrap();
        // A later operation repoints B's recorded reference
        // at the unrelated page: the group undo must refuse
        // whole, restoring neither B nor C.
        conn.execute(
            "UPDATE module_page_references SET page_id=?1
             WHERE page_id=?2 AND group_id IN
               (SELECT g.id FROM module_page_groups g
                JOIN module_language_contents l ON l.id=g.language_content_id
                WHERE l.version_id=?3)",
            params![x, a, v1],
        )
        .unwrap();
        let before = snapshot(&conn);
        assert!(session.undo(&mut conn, "g1").is_err());
        assert_eq!(snapshot(&conn), before);
        assert_eq!(merge_count(&conn), 2);
        assert_eq!(session.pending_count(), 0);
    }
}
