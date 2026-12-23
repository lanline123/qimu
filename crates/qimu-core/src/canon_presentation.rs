//! Canonical presentations: the member-side object of a
//! published showroom item (line VP, the P0 prerequisite of
//! plan VG).
//!
//! A published presentation is a showroom item anchored on a
//! canonical module index (line SR1-a). The publish side has
//! been canonical since SR1; what was missing is the
//! browse/receive side: one typed object that resolves the
//! anchor through the SAME unified resolution chain the
//! #20.1.3 published face serves (`read_showroom_canon_entries`
//! — pin board first, anchored commit behind it), expanded
//! entry by entry into the page sequence the presentation
//! actually shows, plus the two transports built on that read:
//!
//! - the fetch bundle (`build_canon_presentation_fetch`): the
//!   presentation in the format-2 canonical vocabulary
//!   (`CanonSubmissionManifest` + page bytes keyed by content
//!   hash) — the exact shape the submission landing consumes,
//!   so a fetched presentation and a reviewed submission speak
//!   one language;
//! - the submission bundle
//!   (`build_module_index_submission_package`): an index as
//!   SUBMITTED for review (line XM0) — the same manifest
//!   vocabulary, but each resolved version travels whole,
//!   with every language group it owns;
//! - the landing (`land_canon_presentation`): the relay
//!   model's core act for received content — copy the bundle
//!   into THIS store as fresh local canonical objects (new
//!   modules, formal versions carrying the exact numbers the
//!   presentation resolved, a new index committing the
//!   entries as carried), page entities reused by fingerprint
//!   through the import kernel's per-page step. The copy is
//!   local stock from birth: later edits happen on it, never
//!   back into the source (there is no write-back road).
//!
//! The presentation a fetch carries is the presentation AS
//! PRESENTED: one language group per (resolved version,
//! landed language) pair its entries present — never the
//! source versions' unpresented groups, which were no part
//! of what was published and approved.

use crate::module_model::{ModuleIndexEntry, VersionKind};
use crate::store::{CanonSubmissionManifest, Store};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

/// One page of a canonical presentation, in presentation
/// order within its entry. Identity fields name the SOURCE
/// store's objects; a landed copy re-mints its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonPresentationPage {
    pub page_id: String,
    pub reference_id: String,
    pub position: i64,
    pub title: String,
    /// The page entity's description: part of the notes
    /// save base the detail faces write back with a notes
    /// edit (line VY — the canonical notes channel's PUT
    /// carries the page's standing meta, so the object
    /// carries it too).
    pub description: String,
    pub notes_text: String,
    /// The page entity's exact content fingerprint (the
    /// import reuse key); empty for record-less stock.
    pub fingerprint: String,
    /// The canonical content record's content hash (the
    /// file-store key of the single-page package bytes).
    pub content_hash: String,
}

/// One entry of a canonical presentation: the stored entry
/// read through the unified resolution chain, so
/// `version_id` is the version the presentation lands on
/// NOW and `language` the language it lands in — the same
/// facts the #20.1.3 published face renders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonPresentationEntry {
    pub entry_id: String,
    pub module_id: String,
    pub module_name: String,
    /// The resolved version's identity and formal number
    /// (a resolved entry always lands on a formal version;
    /// the number is None only for stock that broke that
    /// invariant).
    pub version_id: String,
    pub version_number: Option<String>,
    pub language: String,
    pub policy_json: String,
    pub follow_latest: bool,
    /// The resolved entry payload, verbatim (its embedded
    /// identity fields already rewritten by the chain).
    pub entry_json: String,
    pub pages: Vec<CanonPresentationPage>,
}

/// A published canonical presentation: one showroom item's
/// anchor resolved into its entry/page sequence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonPresentation {
    pub index_id: String,
    pub index_name: String,
    /// The commit the anchor froze at publish time (the pin
    /// board, when one exists, is the read's first source;
    /// this is its fallback rung).
    pub commit_id: Option<String>,
    pub requested_language: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_modules: Vec<String>,
    pub entries: Vec<CanonPresentationEntry>,
}

impl CanonPresentation {
    pub fn resolved_entries(&self) -> Vec<ModuleIndexEntry> {
        self.entries.iter().map(|entry| ModuleIndexEntry {
            version_id: entry.version_id.clone(),
            language: entry.language.clone(),
            policy_json: entry.policy_json.clone(),
            entry_json: entry.entry_json.clone(),
        }).collect()
    }

    pub fn page_count(&self) -> usize {
        self.entries.iter().map(|e| e.pages.len()).sum()
    }

    /// The flattened page sequence of the whole
    /// presentation, in presentation order: (entry position,
    /// page) pairs — the sequence detail faces and players
    /// consume.
    pub fn page_sequence(&self) -> Vec<(usize, &CanonPresentationPage)> {
        let mut out = Vec::with_capacity(self.page_count());
        for (pos, entry) in self.entries.iter().enumerate() {
            for page in &entry.pages {
                out.push((pos, page));
            }
        }
        out
    }

    /// The distinct languages this read landed in, in entry
    /// order (the wall summary's language set).
    pub fn languages(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for entry in &self.entries {
            if !entry.language.is_empty() && !out.contains(&entry.language) {
                out.push(entry.language.clone());
            }
        }
        out
    }
}

/// What a landing minted: the new local index and commit,
/// plus the source→landed identity maps for modules and
/// versions (the caller's receipt; the landed objects are
/// ordinary local stock afterwards).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonLanding {
    pub index_id: String,
    pub commit_id: String,
    pub module_ids: Vec<(String, String)>,
    pub version_ids: Vec<(String, String)>,
}

fn entry_payload_str(entry_json: &str, key: &str) -> String {
    serde_json::from_str::<serde_json::Value>(entry_json)
        .ok()
        .and_then(|v| {
            v.get(key)
                .and_then(|x| x.as_str())
                .map(|x| x.to_string())
        })
        .unwrap_or_default()
}

/// Drop the pin-board provenance keys a pins-resolved entry
/// payload carries (`pinned_version_id` / `pin_commit_id`):
/// they name THIS store's board and its frozen commit, so a
/// bundle leaving the store must not carry them — the
/// receiving side freezes its own board (the same drop
/// `copy_canon_presentation` performs). Payloads without the
/// keys (and non-object payloads) ride verbatim.
fn entry_json_without_pin_provenance(entry_json: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(entry_json) {
        Ok(mut payload) if payload.is_object() => {
            let object = payload.as_object_mut().expect("payload checked as object");
            let dropped = object.remove("pinned_version_id").is_some()
                | object.remove("pin_commit_id").is_some();
            if dropped {
                payload.to_string()
            } else {
                entry_json.to_string()
            }
        }
        _ => entry_json.to_string(),
    }
}

impl Store {
    /// Cross-library landing mints all three identities again. Verify the
    /// transported page before anchoring the recipient's index to it.
    pub(crate) fn remap_single_page_entry(
        &self, manifest: &CanonSubmissionManifest, entry: &ModuleIndexEntry,
        landed_version_id: &str, language: &str,
    ) -> Result<String, String> {
        let mut entry_json = entry.entry_json.clone();
        if let Some(selected) = crate::module_model::entry_single_page(&entry_json) {
            let source = manifest.versions.iter().find(|v| v.id == entry.version_id)
                .and_then(|v| v.groups.iter().find(|g| g.language.eq_ignore_ascii_case(language)))
                .and_then(|g| g.pages.get(selected.slot))
                .filter(|pg| pg.source_page_id == selected.page_id)
                .ok_or("演示包中单页引用与来源页面不符")?;
            let pages = self.list_module_pages(landed_version_id, language)?;
            let page = pages.get(selected.slot).filter(|p| p.fingerprint == source.fingerprint)
                .ok_or("演示包单页引用落地失败")?;
            let mut payload: serde_json::Value = serde_json::from_str(&entry_json).map_err(|e| e.to_string())?;
            payload["single_page"] = serde_json::json!(crate::module_model::SinglePageRef::from_page(page, selected.slot));
            entry_json = payload.to_string();
        }
        Ok(entry_json)
    }

    /// Resolve one canonical anchor (index + frozen commit)
    /// into its presentation object: the pin-board-first
    /// unified resolution read, expanded with each resolved
    /// version's pages in the entry's landed language. This
    /// is the read every member-side consumer shares, so a
    /// published deck, the published face and a landed copy
    /// can never disagree about what the presentation is.
    pub fn read_canon_presentation(
        &self,
        index_id: &str,
        commit_id: Option<&str>,
        requested_language: Option<&str>,
    ) -> Result<CanonPresentation, String> {
        // Complete freeze (lines B2/B2b): a frozen index
        // presents the captured displayed list alone —
        // page edits, reorders, trashes and renames behind
        // it do not move this face. No manifest (never
        // frozen through a publish door) falls back to the
        // standing read rather than presenting nothing.
        if self.get_module_index_publish_strategy(index_id)?
            == crate::module_model::PublishStrategy::Frozen
        {
            if let Some(frozen) = self.read_frozen_presentation(index_id)? {
                return Ok(frozen);
            }
        }
        self.read_canon_presentation_standing(index_id, commit_id, requested_language)
    }

    /// The standing presentation read, strategy-blind:
    /// capture seats (publish freeze, submission landing)
    /// resolve through here so re-freezing captures what
    /// stands NOW, never the previous frozen manifest.
    pub(crate) fn read_canon_presentation_standing(
        &self,
        index_id: &str,
        commit_id: Option<&str>,
        requested_language: Option<&str>,
    ) -> Result<CanonPresentation, String> {
        let release_title = self.local_release_title(index_id, commit_id)?;
        let index_name = match &release_title {
            Some(title) => title.clone(),
            None => self.get_module_index(index_id)?.ok_or("演示锚定的索引不存在")?.name,
        };
        let resolved = self.standing_showroom_entries(
            index_id,
            commit_id,
            requested_language,
        )?;
        let (resolved, missing_modules) = self.playable_entries(resolved)?;
        let mut entries = Vec::with_capacity(resolved.len());
        for entry in &resolved {
            let version = self
                .get_module_version(&entry.version_id)?
                .ok_or_else(|| "演示条目无法解析到版本".to_string())?;
            let module_id = {
                let from_payload = entry_payload_str(&entry.entry_json, "module_id");
                if from_payload.is_empty() {
                    version.module_id.clone()
                } else {
                    from_payload
                }
            };
            let module_name = self
                .get_module_record(&module_id)?
                .map(|m| m.name)
                .unwrap_or_default();
            let pages = crate::module_model::ordered_entry_pages(&self.conn, entry)
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|p| CanonPresentationPage {
                    page_id: p.id,
                    reference_id: p.reference_id,
                    position: p.position,
                    title: p.title,
                    description: p.description,
                    notes_text: p.notes_text,
                    fingerprint: p.fingerprint,
                    content_hash: p.content_hash,
                })
                .collect();
            entries.push(CanonPresentationEntry {
                entry_id: entry_payload_str(&entry.entry_json, "entry_id"),
                module_id,
                module_name,
                version_id: entry.version_id.clone(),
                version_number: version.number.clone(),
                language: entry.language.clone(),
                policy_json: entry.policy_json.clone(),
                follow_latest: crate::module_model::entry_policy_is_latest(
                    &entry.policy_json,
                ),
                entry_json: entry.entry_json.clone(),
                pages,
            });
        }
        Ok(CanonPresentation {
            missing_modules,
            index_id: index_id.to_string(),
            index_name,
            commit_id: commit_id.map(|c| c.to_string()),
            requested_language: requested_language.map(|l| l.to_string()),
            entries,
        })
    }

    /// Copy a canonical presentation into a NEW index in the
    /// same store (line VZ, VG item 11): the source anchor's
    /// entry sequence — read through the same unified
    /// resolution chain `read_canon_presentation` serves, so
    /// the copy presents exactly what the source presents —
    /// is committed verbatim into a fresh index. The copy is
    /// references only: it names the same modules, versions
    /// and page entities (nothing is duplicated), each entry
    /// keeps its policy (follow-latest stays follow-latest,
    /// fixed stays fixed on the version it resolves to today)
    /// and receives a fresh entry ID from the commit itself
    /// (an incoming ID is honoured only against the new
    /// index's own parent head, which is empty). Pin-board
    /// provenance keys in a copied payload are dropped — the
    /// copy is a working index, not a pin board. The commit's
    /// standing validation is the gate: an entry whose fixed
    /// target can no longer be committed (consumed, trashed
    /// or demoted since the source was written) fails the
    /// whole copy with that reason, and the just-created
    /// index is deleted again — a failed copy leaves nothing
    /// behind (the create and the commit each run in their
    /// own transaction, so the delete is the rollback).
    pub fn copy_canon_presentation(
        &mut self,
        source_index_id: &str,
        source_commit_id: Option<&str>,
        new_name: &str,
        group_id: &str,
        author: &str,
    ) -> Result<(String, String), String> {
        let (resolved, missing_modules) = self
            .read_showroom_canon_entries_with_missing(
                source_index_id,
                source_commit_id,
                None,
            )?;
        if !missing_modules.is_empty() {
            return Err(format!(
                "存在缺失模块，不能复制演示：{}。请先修复缺失模块",
                missing_modules.join("、")
            ));
        }
        if resolved.is_empty() {
            return Err("这份演示没有可复制的条目".to_string());
        }
        let mut entries = Vec::with_capacity(resolved.len());
        for mut entry in resolved {
            if let Ok(mut payload) =
                serde_json::from_str::<serde_json::Value>(&entry.entry_json)
            {
                if let Some(object) = payload.as_object_mut() {
                    object.remove("pinned_version_id");
                    object.remove("pin_commit_id");
                    entry.entry_json = payload.to_string();
                }
            }
            entries.push(entry);
        }
        let index =
            self.create_module_index_in_group(new_name, group_id, "")?;
        let commit = self.commit_module_index_entries(
            &index.id,
            "main",
            author,
            "复制演示",
            &entries,
        );
        match commit {
            Ok(commit_id) => Ok((index.id, commit_id)),
            Err(e) => {
                // The shell was created moments ago by this
                // copy and never carried user content: the
                // rollback is the physical cascade, never
                // the bin (a failed copy leaves nothing
                // behind, not even a recycle-bin entry).
                let _ = crate::module_model::delete_index_rows(&mut self.conn, &index.id);
                Err(e)
            }
        }
    }

    /// Build the fetch bundle of one canonical presentation:
    /// the presentation as a format-2 canonical manifest plus
    /// the page bytes it names, keyed by the SHA-256 of each
    /// single-page package. Versions travel with exactly the
    /// language groups the presentation presents (see the
    /// module doc); a page whose entity carries no canonical
    /// content record cannot travel and fails the whole
    /// fetch — a partial bundle would land a presentation
    /// that is not the one that was published.
    pub fn build_canon_presentation_fetch(
        &self,
        index_id: &str,
        commit_id: Option<&str>,
        requested_language: Option<&str>,
    ) -> Result<(CanonSubmissionManifest, Vec<(String, Vec<u8>)>), String> {
        let presentation =
            self.read_canon_presentation(index_id, commit_id, requested_language)?;
        if !presentation.missing_modules.is_empty() {
            return Err(format!(
                "存在缺失模块，不能取用完整演示：{}。请先修复缺失模块",
                presentation.missing_modules.join("、")
            ));
        }
        let mut modules: Vec<crate::store::CanonSubmissionModule> = Vec::new();
        let mut versions: Vec<crate::store::CanonSubmissionVersion> = Vec::new();
        let mut entries: Vec<crate::store::CanonSubmissionEntry> = Vec::new();
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        let mut file_seen: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        // A shared presentation may use several individual pages of the
        // same version. Transport their union, never unrelated source pages.
        let mut groups = std::collections::HashMap::<_, std::collections::BTreeMap<usize, &CanonPresentationPage>>::new();
        for entry in &presentation.entries {
            let group = groups.entry((&entry.version_id, &entry.language)).or_default();
            if let Some(selected) = crate::module_model::entry_single_page(&entry.entry_json) {
                let page = entry.pages.first().filter(|p| p.page_id == selected.page_id)
                    .ok_or("演示单页引用已失效")?;
                group.insert(selected.slot, page);
            } else {
                let order = crate::module_model::entry_page_order(&entry.entry_json, entry.pages.len());
                group.extend(order.into_iter().zip(&entry.pages));
            }
        }
        let mut group_built = std::collections::HashSet::new();
        let snapshot = if self.get_module_index_publish_strategy(index_id)?
            == crate::module_model::PublishStrategy::Frozen {
            self.read_module_index_frozen_manifest(index_id)?
        } else { None };
        for entry in &presentation.entries {
            // A frozen package owns its bytes and identities even after source deletion.
            let number = entry.version_number.clone()
                .ok_or_else(|| "演示条目不是正式版，不能取用".to_string())?;
            let created_ms = if let Some(frozen) = &snapshot {
                frozen.created_ms
            } else {
                let version = self.get_module_version(&entry.version_id)?
                    .ok_or_else(|| "演示条目无法解析到版本".to_string())?;
                if version.kind != VersionKind::Formal {
                    return Err("演示条目不是正式版，不能取用".into());
                }
                version.created_ms
            };
            if !modules.iter().any(|m| m.id == entry.module_id) {
                let description = if snapshot.is_some() {
                    String::new()
                } else {
                    self.get_module_record(&entry.module_id)?
                        .ok_or_else(|| "演示条目引用的模块不存在".to_string())?.description
                };
                modules.push(crate::store::CanonSubmissionModule {
                    id: entry.module_id.clone(), name: entry.module_name.clone(), description,
                });
            }
            let vpos = match versions.iter().position(|v| v.id == entry.version_id) {
                Some(p) => p,
                None => {
                    versions.push(crate::store::CanonSubmissionVersion {
                        id: entry.version_id.clone(),
                        module_id: entry.module_id.clone(),
                        number,
                        created_ms,
                        groups: Vec::new(),
                    });
                    versions.len() - 1
                }
            };
            let key = (&entry.version_id, &entry.language);
            let native = &groups[&key];
            let mut entry_json = entry.entry_json.clone();
            if let Some(selected) = crate::module_model::entry_single_page(&entry_json) {
                let mut payload: serde_json::Value = serde_json::from_str(&entry_json).map_err(|e| e.to_string())?;
                payload["single_page"]["slot"] = serde_json::json!(native.keys().position(|&slot| slot == selected.slot)
                    .ok_or("取用时无法定位单页引用")?);
                entry_json = payload.to_string();
            }
            if group_built.insert(key) {
                let mut pages = Vec::with_capacity(native.len());
                for page in native.values() {
                    if page.fingerprint.is_empty() {
                        return Err(format!(
                            "演示页面缺少内容指纹，不能取用：{}",
                            page.page_id
                        ));
                    }
                    if page.content_hash.is_empty() {
                        return Err(format!(
                            "演示页面缺少内容哈希，不能取用：{}",
                            page.page_id
                        ));
                    }
                    let bytes = self.file_get(&page.content_hash).map_err(|e| {
                        format!("演示页面内容不存在（页 {}）：{e}", page.page_id)
                    })?;
                    let mut h = Sha256::new();
                    h.update(&bytes);
                    let content_hash = format!("{:x}", h.finalize());
                    if file_seen.insert(content_hash.clone()) {
                        files.push((content_hash.clone(), bytes));
                    }
                    pages.push(crate::store::CanonSubmissionPage {
                        source_page_id: page.page_id.clone(),
                        fingerprint: page.fingerprint.clone(),
                        content_hash,
                        notes_text: page.notes_text.clone(),
                    });
                }
                versions[vpos]
                    .groups
                    .push(crate::store::CanonSubmissionGroup {
                        language: entry.language.clone(),
                        pages,
                    });
            }
            entries.push(crate::store::CanonSubmissionEntry {
                entry: ModuleIndexEntry {
                    version_id: entry.version_id.clone(),
                    language: entry.language.clone(),
                    policy_json: entry.policy_json.clone(),
                    entry_json,
                },
            });
        }
        let manifest = CanonSubmissionManifest {
            format: 2,
            index_name: presentation.index_name.clone(),
            commit: crate::store::CanonSubmissionCommit {
                branch: "main".to_string(),
                message: String::new(),
                entries,
            },
            modules,
            versions,
        };
        Ok((manifest, files))
    }

    /// Build the submission package of one canonical index
    /// (line XM0): the index as SUBMITTED for review, in the
    /// same format-2 vocabulary the fetch bundle speaks — the
    /// exact body `POST /v1/submissions` stages and
    /// `land_submission` consumes.
    ///
    /// The pin board wins (user ruling 2026-12-21): the
    /// pinned set is the index's formal release, so once a
    /// board stands the package is always the pinned set —
    /// an explicit working or historical commit never
    /// overrides it (re-pin first, then publish the pinned
    /// set). Only with no board does an explicit commit
    /// choose the set, and with neither, the main head.
    /// One deliberate difference from the fetch bundle: a
    /// submission carries each resolved version WHOLE —
    /// every language group the version owns, in full —
    /// because the landed index is re-resolved in whatever
    /// language each later viewer asks for; the fetch
    /// bundle's presented-language-only groups would strand
    /// the landed copy in a single language. An empty group
    /// (a language content with no pages left) carries
    /// nothing and is skipped; a version left with no group
    /// at all fails the packaging, as the landing would
    /// refuse it.
    ///
    /// Entries ride as the chain resolved them — policy
    /// verbatim, so a follow-latest entry stays follow-latest
    /// and a fixed entry stays fixed on its resolved version
    /// (the landing's drift check and commit-path slot
    /// validation consume exactly this shape) — except the
    /// pin-board provenance keys, which name this store's
    /// board and are dropped (see
    /// `entry_json_without_pin_provenance`).
    ///
    /// The package is landing-shaped by construction: format
    /// 2, entries non-empty, every manifest version with at
    /// least one non-empty language group and no repeated
    /// language, every page declared by fingerprint + the
    /// SHA-256 of its bytes, and the file list covering
    /// precisely the hashes the manifest names. A page with
    /// no fingerprint or no canonical content record fails
    /// the whole packaging — a partial package would land an
    /// index that is not the one the submitter sees.
    pub fn build_module_index_submission_package(
        &self,
        index_id: &str,
        commit_id: Option<&str>,
    ) -> Result<(CanonSubmissionManifest, Vec<(String, Vec<u8>)>), String> {
        let release_title = self.local_release_title(index_id, commit_id)?;
        let index_name = match &release_title {
            Some(title) => title.clone(),
            None => self.get_module_index(index_id)?.ok_or("投稿的索引不存在")?.name,
        };
        // A named commit must still belong to this index,
        // even though a standing pin board overrides it:
        // a foreign commit is a caller bug, not a choice
        // the board silently absorbs.
        if let Some(id) = commit_id {
            self.get_module_index_commit(id)?
                .filter(|c| c.index_id == index_id || release_title.is_some())
                .ok_or_else(|| "投稿的提交不存在或不属于该索引".to_string())?;
        }
        let (frozen_commit_id, resolved) = match self.list_module_index_pins(index_id)? {
            Some(set) => {
                if self.index_is_frozen_with_manifest(index_id)? {
                    let (mut manifest, files) = self.build_canon_presentation_fetch(
                        index_id, Some(&set.commit_id), None)?;
                    if let Some(commit) = self.get_module_index_commit(&set.commit_id)? {
                        manifest.commit.branch = commit.branch;
                        manifest.commit.message = commit.message;
                    }
                    if manifest.commit.entries.is_empty() {
                        return Err("投稿的索引没有任何条目".into());
                    }
                    return Ok((manifest, files));
                }
                let id = Some(set.commit_id);
                let (rows, missing_modules) =
                    self.read_showroom_canon_entries_with_missing(index_id, id.as_deref(), None)?;
                if !missing_modules.is_empty() {
                    return Err(format!(
                        "存在缺失模块，不能投稿：{}。请先修复缺失模块",
                        missing_modules.join("、")
                    ));
                }
                (id, rows)
            }
            None => match commit_id {
                Some(id) => (
                    Some(id.to_string()),
                    self.read_module_index_entries_resolved(id)?,
                ),
                None => {
                    let id = self.get_module_index_branch_head(index_id, "main")?;
                    let (rows, missing_modules) = self
                        .read_showroom_canon_entries_with_missing(index_id, id.as_deref(), None)?;
                    if !missing_modules.is_empty() {
                        return Err(format!(
                            "存在缺失模块，不能投稿：{}。请先修复缺失模块",
                            missing_modules.join("、")
                        ));
                    }
                    (id, rows)
                }
            },
        };
        let frozen_commit = match &frozen_commit_id {
            Some(id) => self.get_module_index_commit(id)?,
            None => None,
        };
        // The explicit-commit branch above resolves without the
        // playable filter, so a missing module would otherwise
        // reach the packaging loop as a bare version lookup
        // failure (or, for a trashed version, package content
        // the presentation face already skips). Refuse the
        // whole submission by name, like the other branches.
        let (resolved, missing_modules) = self.playable_entries(resolved)?;
        if !missing_modules.is_empty() {
            return Err(format!(
                "存在缺失模块，不能投稿：{}。请先修复缺失模块",
                missing_modules.join("、")
            ));
        }
        if resolved.is_empty() {
            return Err("投稿的索引没有任何条目".into());
        }
        let mut modules: Vec<crate::store::CanonSubmissionModule> = Vec::new();
        let mut versions: Vec<crate::store::CanonSubmissionVersion> = Vec::new();
        let mut entries: Vec<crate::store::CanonSubmissionEntry> = Vec::new();
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        let mut file_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut version_built: std::collections::HashSet<String> = std::collections::HashSet::new();
        for entry in &resolved {
            let version = self
                .get_module_version(&entry.version_id)?
                .ok_or_else(|| "投稿条目无法解析到版本".to_string())?;
            if version.kind != VersionKind::Formal {
                return Err("投稿条目解析到的版本不是正式版，不能投稿".into());
            }
            let number = version
                .number
                .clone()
                .ok_or_else(|| "投稿条目解析到的正式版没有版本号".to_string())?;
            if !modules.iter().any(|m| m.id == version.module_id) {
                let module = self
                    .get_module_record(&version.module_id)?
                    .ok_or_else(|| "投稿条目引用的模块不存在".to_string())?;
                modules.push(crate::store::CanonSubmissionModule {
                    id: module.id.clone(),
                    name: module.name.clone(),
                    description: module.description.clone(),
                });
            }
            let vpos = match versions.iter().position(|v| v.id == entry.version_id) {
                Some(p) => p,
                None => {
                    versions.push(crate::store::CanonSubmissionVersion {
                        id: entry.version_id.clone(),
                        module_id: version.module_id.clone(),
                        number,
                        created_ms: version.created_ms,
                        groups: Vec::new(),
                    });
                    versions.len() - 1
                }
            };
            if version_built.insert(entry.version_id.clone()) {
                versions[vpos].groups = self.collect_submission_version(
                    &version,
                    None,
                    &mut files,
                    &mut file_seen,
                )?;
            }
            entries.push(crate::store::CanonSubmissionEntry {
                entry: ModuleIndexEntry {
                    version_id: entry.version_id.clone(),
                    language: entry.language.clone(),
                    policy_json: entry.policy_json.clone(),
                    entry_json: entry_json_without_pin_provenance(&entry.entry_json),
                },
            });
        }
        let manifest = CanonSubmissionManifest {
            format: 2,
            index_name,
            commit: crate::store::CanonSubmissionCommit {
                branch: frozen_commit
                    .as_ref()
                    .map(|c| c.branch.clone())
                    .unwrap_or_else(|| "main".to_string()),
                message: frozen_commit
                    .as_ref()
                    .map(|c| c.message.clone())
                    .unwrap_or_default(),
                entries,
            },
            modules,
            versions,
        };
        Ok((manifest, files))
    }

    /// Collect one version WHOLE for a submission package
    /// (shared by the index packager and the module
    /// packager, line YH): every language group the version
    /// owns, each in reference order — never only the group
    /// a read landed in — with each page's bytes appended to
    /// `files` under their SHA-256 (deduped through
    /// `file_seen`). An empty group (a language content with
    /// no pages left) carries nothing and is skipped; a
    /// version left with no group at all fails, as the
    /// landing would refuse it. A page with no fingerprint
    /// or no canonical content record fails the whole
    /// collection — a partial package would land content
    /// that is not what the submitter sees.
    fn collect_submission_version(
        &self,
        version: &crate::module_model::ModuleVersion,
        only_language: Option<&str>,
        files: &mut Vec<(String, Vec<u8>)>,
        file_seen: &mut std::collections::HashSet<String>,
    ) -> Result<Vec<crate::store::CanonSubmissionGroup>, String> {
        let mut groups = Vec::new();
        for content in self.list_module_languages(&version.id)? {
            // Single page-set form (line C): only the named
            // language group travels; the version's other
            // groups stay local and unsubmitted.
            if let Some(only) = only_language {
                if !content.language.eq_ignore_ascii_case(only) {
                    continue;
                }
            }
            let pages = self.list_module_pages(&version.id, &content.language)?;
            if pages.is_empty() {
                continue;
            }
            let mut group_pages = Vec::with_capacity(pages.len());
            for page in &pages {
                if page.fingerprint.is_empty() {
                    return Err(format!("投稿页面缺少内容指纹，不能投稿：{}", page.id));
                }
                let bytes = self
                    .get_module_page_content(&page.id)?
                    .ok_or_else(|| format!("投稿页面内容不存在：{}", page.id))?;
                let mut h = Sha256::new();
                h.update(&bytes);
                let content_hash = format!("{:x}", h.finalize());
                if file_seen.insert(content_hash.clone()) {
                    files.push((content_hash.clone(), bytes));
                }
                group_pages.push(crate::store::CanonSubmissionPage {
                    source_page_id: page.id.clone(),
                    fingerprint: page.fingerprint.clone(),
                    content_hash,
                    notes_text: page.notes_text.clone(),
                });
            }
            groups.push(crate::store::CanonSubmissionGroup {
                language: content.language.clone(),
                pages: group_pages,
            });
        }
        if groups.is_empty() {
            if let Some(only) = only_language {
                return Err(format!(
                    "投稿的版本没有 {only} 页面集（语言组），不能只上传该页面集"
                ));
            }
            return Err(format!(
                "投稿条目解析到的版本没有任何页面，不能投稿：{}",
                version.id
            ));
        }
        Ok(groups)
    }

    /// Build the submission package of ONE canonical module
    /// (line YH): the 投稿 object of the module wall (#30)
    /// and of the version face (#31) — one formal version of
    /// the module, carried WHOLE (every language group, in
    /// full) in the same format-2 vocabulary the index
    /// package speaks, as a one-entry package whose single
    /// entry is FROZEN on the carried version (policy
    /// locked): a module submission names a version, never a
    /// moving target, so what the reviewer approves is
    /// exactly what lands. The landing is the standing
    /// submission landing, unchanged — the landed index
    /// (named after the module) presents in the organization
    /// zone as a presentation.
    ///
    /// `version_id` names the version explicitly (the #31
    /// face's selected version); it must belong to the
    /// module and be a formal, numbered, active version —
    /// drafts, trashed versions and other modules' versions
    /// are refused. Without one (the #30 wall's seat), the
    /// target is the module's standing resolution under no
    /// specific language request — the base-order walk the
    /// read chain runs
    /// (`latest_active_formal_version_for_language` with an
    /// empty request): the pinned in-use version stands in
    /// front when one stands, else the greatest-numbered
    /// active formal carrying each language in base order.
    /// The entry's language is that resolution's landing
    /// language; an explicit version's entry language is the
    /// first language it carries in base order (else its
    /// first carried language — the reporting rule the pin
    /// branch of the same resolution uses). Either way the
    /// version itself travels with every group it owns, and
    /// the landed index re-resolves other languages through
    /// the standing fallback chain.
    ///
    /// The manifest's index name is the module's name; the
    /// commit rides branch "main" with an empty message —
    /// no source index commit stands behind a module
    /// package, and the landing commits onto the landed
    /// index's own main branch regardless.
    pub fn build_module_submission_package(
        &self,
        module_id: &str,
        version_id: Option<&str>,
    ) -> Result<(CanonSubmissionManifest, Vec<(String, Vec<u8>)>), String> {
        self.build_module_submission_package_language(module_id, version_id, None)
    }

    /// The single page-set form (line C, user model
    /// 2026-12-20: 可只上传某一个页面集): the same
    /// one-entry frozen package, but the carried version
    /// travels with ONLY the named language group. The
    /// landing needs no new shape — a manifest version
    /// with one group is already landing-legal, and the
    /// landed version then presents that language while
    /// other languages keep resolving through the standing
    /// per-language fallback to older versions. The entry
    /// language is the named group. `language: None` is
    /// the whole-version form above. A named group the
    /// version does not carry (or carries empty) refuses
    /// by name instead of packaging an empty submission.
    /// Language groups the version a module package
    /// would carry owns (the dialog's single page-set
    /// selector reads this once at arm time). Mirrors
    /// the package resolution: the named version, else
    /// the standing latest formal version.
    pub fn submission_page_set_languages(
        &self,
        module_id: &str,
        version_id: Option<&str>,
    ) -> Result<Vec<String>, String> {
        let version = match version_id {
            Some(id) => self
                .get_module_version(id)?
                .ok_or_else(|| "投稿的版本不存在".to_string())?,
            None => {
                let base_order = self.base_lang_order();
                crate::module_model::latest_active_formal_version_for_language(
                    &self.conn,
                    module_id,
                    "",
                    &base_order,
                )
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "模块没有可投稿的正式版".to_string())?
                .version
            }
        };
        Ok(self
            .list_module_languages(&version.id)?
            .into_iter()
            .map(|c| c.language)
            .collect())
    }

    pub fn build_module_submission_package_language(
        &self,
        module_id: &str,
        version_id: Option<&str>,
        language: Option<&str>,
    ) -> Result<(CanonSubmissionManifest, Vec<(String, Vec<u8>)>), String> {
        let only_language = language
            .map(|l| l.trim().to_ascii_lowercase())
            .filter(|l| !l.is_empty());
        let module = self
            .get_module_record(module_id)?
            .ok_or_else(|| "投稿的模块不存在".to_string())?;
        let (version, language) = match version_id {
            Some(id) => {
                let version = self
                    .get_module_version(id)?
                    .ok_or_else(|| "投稿的版本不存在".to_string())?;
                if version.module_id != module_id {
                    return Err("投稿的版本不属于该模块".into());
                }
                if version.kind != VersionKind::Formal {
                    return Err("草稿不能投稿，请先转正".into());
                }
                if version.trashed_ms.is_some() {
                    return Err("回收站中的版本不能投稿".into());
                }
                let base_order = self.base_lang_order();
                let languages = self.list_module_languages(&version.id)?;
                let language = base_order
                    .iter()
                    .find(|lang| languages.iter().any(|c| &c.language == *lang))
                    .cloned()
                    .or_else(|| languages.first().map(|c| c.language.clone()))
                    .ok_or_else(|| "投稿的版本没有任何页面，不能投稿".to_string())?;
                (version, language)
            }
            None => {
                let base_order = self.base_lang_order();
                let resolution =
                    crate::module_model::latest_active_formal_version_for_language(
                        &self.conn,
                        module_id,
                        "",
                        &base_order,
                    )
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| "模块没有可投稿的正式版".to_string())?;
                (resolution.version, resolution.language)
            }
        };
        let number = version
            .number
            .clone()
            .ok_or_else(|| "投稿的正式版没有版本号".to_string())?;
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        let mut file_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let groups = self.collect_submission_version(
            &version,
            only_language.as_deref(),
            &mut files,
            &mut file_seen,
        )?;
        if let Some(only) = &only_language {
            if !groups
                .iter()
                .any(|g| g.language.eq_ignore_ascii_case(only))
            {
                return Err(format!(
                    "投稿的版本没有 {only} 页面集（语言组），不能只上传该页面集"
                ));
            }
        }
        let language = only_language.clone().unwrap_or(language);
        let entry = ModuleIndexEntry {
            version_id: version.id.clone(),
            language,
            policy_json: "{\"mode\":\"locked\"}".to_string(),
            entry_json: serde_json::json!({
                "module_id": module_id,
                "version_id": version.id,
            })
            .to_string(),
        };
        let manifest = CanonSubmissionManifest {
            format: 2,
            index_name: module.name.clone(),
            commit: crate::store::CanonSubmissionCommit {
                branch: "main".to_string(),
                message: String::new(),
                entries: vec![crate::store::CanonSubmissionEntry { entry }],
            },
            modules: vec![crate::store::CanonSubmissionModule {
                id: module.id.clone(),
                name: module.name.clone(),
                description: module.description.clone(),
            }],
            versions: vec![crate::store::CanonSubmissionVersion {
                id: version.id.clone(),
                module_id: module.id.clone(),
                number,
                created_ms: version.created_ms,
                groups,
            }],
        };
        Ok((manifest, files))
    }

    /// Land a fetched presentation bundle into THIS store as
    /// fresh local canonical objects (the relay model's
    /// landing for received presentations): one module per
    /// bundle module, one formal version per bundle version
    /// carrying the exact number the presentation resolved —
    /// formalized through the standing exact-number door the
    /// submission landing uses — pages landed one by one
    /// through the import kernel's per-page step (entities
    /// reused by fingerprint), and a new index in `group_id`
    /// committing the entries as carried through the standing
    /// commit path, so every commit-time validation (version
    /// slots, fixed purity, stable entry IDs) applies to a
    /// landing exactly as it does to an editor's commit. A
    /// follow-latest entry must present, in its own language,
    /// exactly the version the bundle carried — the drift
    /// check the submission landing runs — anything else
    /// fails the whole landing and writes nothing.
    pub fn land_canon_presentation(
        &self,
        manifest: &CanonSubmissionManifest,
        files: &HashMap<String, Vec<u8>>,
        group_id: &str,
        author: &str,
    ) -> Result<CanonLanding, String> {
        if manifest.format != 2 {
            return Err(format!(
                "不支持的演示包格式：{}（需要 format 2）",
                manifest.format
            ));
        }
        let mut version_ids: std::collections::HashSet<&str> =
            std::collections::HashSet::new();
        for v in &manifest.versions {
            version_ids.insert(v.id.as_str());
            if v.number.trim().is_empty() {
                return Err("演示包清单不一致：版本缺少正式版本号".into());
            }
            for g in &v.groups {
                for pg in &g.pages {
                    if pg.fingerprint.is_empty() || pg.content_hash.is_empty() {
                        return Err(format!(
                            "演示包清单不一致：版本 {} 的语言组 {} 有页面缺少指纹或内容哈希",
                            v.id, g.language
                        ));
                    }
                    let bytes = files.get(&pg.content_hash).ok_or_else(|| {
                        format!("演示包缺少页面内容：{}", pg.content_hash)
                    })?;
                    let mut h = Sha256::new();
                    h.update(bytes);
                    if format!("{:x}", h.finalize()) != pg.content_hash {
                        return Err(format!(
                            "演示包页面内容哈希不符：{}",
                            pg.content_hash
                        ));
                    }
                }
            }
        }
        for e in &manifest.commit.entries {
            if !version_ids.contains(e.entry.version_id.as_str()) {
                return Err("演示包清单不一致：索引条目引用了未声明的版本".into());
            }
        }

        self.conn
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(|e| e.to_string())?;
        let attempt = || -> Result<CanonLanding, String> {
            let mut module_map: HashMap<String, String> = HashMap::new();
            for m in &manifest.modules {
                let module = crate::module_model::create_module_in_group(
                    &self.conn,
                    &m.name,
                    &m.description,
                    group_id,
                    "",
                )
                .map_err(|e| e.to_string())?;
                module_map.insert(m.id.clone(), module.id);
            }
            let mut version_map: HashMap<String, String> = HashMap::new();
            for v in &manifest.versions {
                let module_id = module_map[v.module_id.as_str()].clone();
                let draft = crate::module_model::create_version(
                    &self.conn,
                    &module_id,
                    VersionKind::Draft,
                    None,
                )
                .map_err(|e| e.to_string())?;
                for g in &v.groups {
                    let language = g.language.trim().to_ascii_lowercase();
                    for pg in &g.pages {
                        let bytes = &files[&pg.content_hash];
                        self.land_page_package_into_version(
                            &draft.id,
                            &language,
                            bytes,
                            &pg.fingerprint,
                            &pg.notes_text,
                        )?;
                    }
                }
                crate::module_model::formalize_version_with_number(
                    &self.conn,
                    &draft.id,
                    &v.number,
                )
                .map_err(|e| e.to_string())?;
                self.conn
                    .execute(
                        "UPDATE module_versions SET created_ms=?2 WHERE id=?1",
                        rusqlite::params![draft.id, v.created_ms],
                    )
                    .map_err(|e| e.to_string())?;
                version_map.insert(v.id.clone(), draft.id);
            }
            let base_order = self.base_lang_order();
            let mut entries: Vec<ModuleIndexEntry> = Vec::new();
            for e in &manifest.commit.entries {
                let landed_version_id =
                    version_map[e.entry.version_id.as_str()].clone();
                let language = e.entry.language.trim().to_ascii_lowercase();
                if crate::module_model::entry_policy_is_latest(&e.entry.policy_json)
                {
                    let landed_version = crate::module_model::get_version(
                        &self.conn,
                        &landed_version_id,
                    )
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| "演示包落地版本不存在".to_string())?;
                    let resolved =
                        crate::module_model::latest_active_formal_version_for_language(
                            &self.conn,
                            &landed_version.module_id,
                            &language,
                            &base_order,
                        )
                        .map_err(|e| e.to_string())?;
                    match resolved {
                        Some(res) if res.version.id == landed_version_id => {}
                        _ => {
                            return Err(format!(
                                "演示包清单不一致：跟随最新条目落地后将展示与取用时不一致的版本（条目解析版本 {}）",
                                e.entry.version_id
                            ));
                        }
                    }
                }
                let entry_json = self.remap_single_page_entry(manifest, &e.entry, &landed_version_id, &language)?;
                entries.push(ModuleIndexEntry {
                    version_id: landed_version_id,
                    language,
                    policy_json: e.entry.policy_json.clone(),
                    entry_json,
                });
            }
            let index_id = crate::auth::new_id("idx");
            let now = crate::auth::now_ms();
            self.conn
                .execute(
                    "INSERT INTO module_indexes(id, name, group_id, folder_id, created_ms) VALUES(?1,?2,?3,?4,?5)",
                    rusqlite::params![
                        index_id,
                        manifest.index_name,
                        group_id,
                        "",
                        now
                    ],
                )
                .map_err(|e| e.to_string())?;
            self.conn
                .execute(
                    "INSERT INTO module_index_branches(index_id, name, head_commit_id, created_ms) VALUES(?1,'main',NULL,?2)",
                    rusqlite::params![index_id, now],
                )
                .map_err(|e| e.to_string())?;
            let message = if manifest.commit.message.trim().is_empty() {
                "演示落地"
            } else {
                manifest.commit.message.as_str()
            };
            let commit_id = crate::module_model::commit_index_entries_tx(
                &self.conn,
                &index_id,
                "main",
                author,
                message,
                &entries,
            )
            .map_err(|e| e.to_string())?;
            Ok(CanonLanding {
                index_id,
                commit_id,
                module_ids: module_map.into_iter().collect(),
                version_ids: version_map.into_iter().collect(),
            })
        };
        match attempt() {
            Ok(landing) => {
                self.conn
                    .execute_batch("COMMIT")
                    .map_err(|e| e.to_string())?;
                Ok(landing)
            }
            Err(err) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    /// Freeze one canonical index into a NEW local index of
    /// frozen entries (line YH — the local-fix road, the
    /// 固定 button's engine): the index is packaged by the
    /// standing submission packager, so the frozen set is
    /// the pin board when one exists, else the caller's
    /// commit, else the main head — the index exactly as it
    /// currently resolves. Every follow-latest entry's
    /// policy is then rewritten to the frozen form
    /// (`{"mode":"locked"}`): the resolved entry already
    /// names the version it resolves to today, so locking
    /// its policy pins exactly that version, while
    /// already-fixed entries ride verbatim. One collapse: a
    /// follow-latest entry resolving to a version an
    /// existing fixed entry already pins would, once locked,
    /// collide with that entry's fixed slot (slot uniqueness
    /// is per (module, version), language-independent) — it
    /// is dropped instead, as the fixed entry already
    /// presents that very version and the frozen copy must
    /// stay a legal index; the presentation loses nothing,
    /// since both entries named the same version.
    ///
    /// The rewritten package lands back into THIS store
    /// through the standing landing, minting fresh local
    /// stock (new module/version/index ids) in `group_id`;
    /// the source index is never written. Purely local by
    /// construction: no server round-trip exists anywhere on
    /// this road. The product is an ordinary local index;
    /// the caller files it as a local presentation (「我的」)
    /// through the standing showroom composition.
    pub fn land_module_index_frozen_copy(
        &self,
        index_id: &str,
        commit_id: Option<&str>,
        group_id: &str,
        author: &str,
    ) -> Result<CanonLanding, String> {
        let (mut manifest, files) =
            self.build_module_index_submission_package(index_id, commit_id)?;
        let mut fixed_versions: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        for entry in &manifest.commit.entries {
            if !crate::module_model::entry_policy_is_latest(&entry.entry.policy_json)
                && crate::module_model::entry_single_page(&entry.entry.entry_json).is_none() {
                fixed_versions.insert(entry.entry.version_id.clone());
            }
        }
        manifest.commit.entries.retain(|entry| {
            if crate::module_model::entry_policy_is_latest(&entry.entry.policy_json) {
                !fixed_versions.contains(&entry.entry.version_id)
            } else {
                true
            }
        });
        for entry in &mut manifest.commit.entries {
            if crate::module_model::entry_policy_is_latest(&entry.entry.policy_json) {
                entry.entry.policy_json = "{\"mode\":\"locked\"}".to_string();
            }
        }
        let files: HashMap<String, Vec<u8>> = files.into_iter().collect();
        let landing = self.land_canon_presentation(&manifest, &files, group_id, author)?;
        // The lineage write point (line YQ): the frozen
        // copy is a NEW canonical index derived from the
        // source index in the same library — record the
        // derivation so the source's 派生关系 tab and the
        // copy's own tab both read it. The source's name is
        // recorded as it stands now; the read resolves the
        // live name while the source still exists.
        let source_name = crate::module_model::get_index(&self.conn, index_id)
            .ok()
            .flatten()
            .map(|index| index.name)
            .unwrap_or_else(|| manifest.index_name.clone());
        crate::module_model::record_index_lineage(
            &self.conn,
            &landing.index_id,
            index_id,
            &source_name,
            "frozen",
        )
        .map_err(|e| e.to_string())?;
        Ok(landing)
    }
}
