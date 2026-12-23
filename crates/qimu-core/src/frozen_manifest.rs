//! Complete-freeze manifest （完全冻结清单， line B2b）: the
//! actual displayed list of a presentation, captured at
//! publish/freeze time, so a fully frozen face keeps
//! presenting exactly what was frozen while every source
//! behind it moves on.
//!
//! The standing publish freeze (the pin board,
//! `module_model::set_index_pins`) freezes version
//! IDENTITIES only: reading it back runs each identity
//! through the unified resolution chain, and the pages
//! behind a pinned version are the shared page entities'
//! CURRENT content — an in-place edit of a formal
//! version's page, a notes rewrite, a reorder, a trash
//! landing on the latest formal all drift the published
//! face (by ruling, for the follow/pin strategies). The
//! complete freeze is the other end of that spectrum: at
//! freeze time it captures the presentation AS DISPLAYED —
//! entry order, each entry's landed (actual) language,
//! and for every page in display order its content hash,
//! title/description/fingerprint and speaker-notes hash —
//! and frozen resolution/export afterwards read ONLY
//! this manifest, never the source modules, versions,
//! groups or page entities.
//!
//! No whole deck is copied. A page's content hash is the
//! file store's content address of its single-page
//! package, exactly as the canonical model registers it;
//! the manifest merely REFERENCES that blob, and the
//! orphan sweep's mark set counts the reference
//! (`store_gc`), so the frozen bytes stand while the
//! manifest stands even after the source entity moves to
//! new bytes. Speaker notes are the one displayed fact
//! that lives in a mutable database column instead of a
//! blob, so capture puts the notes text itself through
//! `Store::file_put` and the manifest carries the
//! resulting hash — the same content-addressed reuse,
//! deduplicated across pages and freezes.
//!
//! Adapter shape (the strategy model is a sibling line):
//! this module owns no strategy field and decides nothing
//! about WHEN a face is fully frozen. It offers the
//! mechanism — capture from the presentation a freeze
//! resolved (`capture_frozen_manifest`), frozen
//! resolution back into the same `CanonPresentation`
//! shape every face already consumes
//! (`read_frozen_presentation`), and frozen export
//! material in the same tuple `canon_export_material`
//! produces (`frozen_export_material`) — and the standing
//! publish freeze already captures a manifest alongside
//! the pin board (`set_module_index_pins`), so the list
//! exists from publish time for whichever strategy the
//! strategy model routes here. The existing published
//! face is untouched: it keeps resolving through the pin
//! board chain until a strategy says otherwise.

use crate::canon_presentation::{
    CanonPresentation, CanonPresentationEntry, CanonPresentationPage,
};
use crate::store::Store;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// One entry of a frozen manifest: the entry as the
/// freeze presented it — resolved version identity and
/// number, landed language, and the entry payload/policy
/// verbatim (carried, never interpreted here: policy is
/// the strategy model's field, not this module's).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrozenManifestEntry {
    pub position: i64,
    pub entry_id: String,
    pub module_id: String,
    pub module_name: String,
    pub version_id: String,
    pub version_number: Option<String>,
    /// The language the entry actually landed in at
    /// freeze time (after the resolution chain's
    /// fallback), not the language that was requested.
    pub language: String,
    pub policy_json: String,
    pub entry_json: String,
}

/// One page of a frozen manifest, in whole-deck display
/// order (`sequence`). `content_hash` references the
/// single-page package in the file store; `notes_hash`
/// references the speaker-notes text capture put there.
/// Identity fields name the source objects as trace only
/// — frozen reads never resolve through them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrozenManifestPage {
    pub sequence: i64,
    pub entry_position: i64,
    pub page_position: i64,
    pub page_id: String,
    pub reference_id: String,
    /// The actual language this page was displayed in
    /// (its entry's landed language at freeze time).
    pub language: String,
    pub title: String,
    pub description: String,
    pub fingerprint: String,
    pub content_hash: String,
    pub notes_hash: String,
}

/// A complete-freeze manifest: one index's displayed
/// list as captured at freeze time. One manifest per
/// index; re-freezing (re-publishing) replaces it whole,
/// unpublishing clears it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrozenManifest {
    pub index_id: String,
    pub index_name: String,
    pub commit_id: Option<String>,
    /// The language the freeze was asked to display;
    /// each entry/page records the language it actually
    /// landed in, which may differ by fallback.
    pub requested_language: Option<String>,
    pub created_ms: i64,
    pub entries: Vec<FrozenManifestEntry>,
    pub pages: Vec<FrozenManifestPage>,
}

impl FrozenManifest {
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }
}

/// The speaker-notes hash capture registers: SHA-256 of
/// the notes text's UTF-8 bytes — the same address
/// `Store::file_put` mints for those bytes, so the hash
/// is both the manifest's record and the blob's key.
pub fn notes_hash(notes_text: &str) -> String {
    let mut h = Sha256::new();
    h.update(notes_text.as_bytes());
    format!("{:x}", h.finalize())
}

/// Build the manifest a presentation freezes into: pure
/// projection of the displayed list (entry order, landed
/// languages, page order, hashes), no store access. The
/// notes blobs themselves are put by the capture entry
/// points before the manifest is written.
pub fn manifest_from_presentation(
    presentation: &CanonPresentation,
    created_ms: i64,
) -> FrozenManifest {
    let mut entries = Vec::with_capacity(presentation.entries.len());
    let mut pages = Vec::with_capacity(presentation.page_count());
    let mut sequence: i64 = 0;
    for (entry_position, entry) in presentation.entries.iter().enumerate() {
        entries.push(FrozenManifestEntry {
            position: entry_position as i64,
            entry_id: entry.entry_id.clone(),
            module_id: entry.module_id.clone(),
            module_name: entry.module_name.clone(),
            version_id: entry.version_id.clone(),
            version_number: entry.version_number.clone(),
            language: entry.language.clone(),
            policy_json: entry.policy_json.clone(),
            entry_json: entry.entry_json.clone(),
        });
        for (page_position, page) in entry.pages.iter().enumerate() {
            pages.push(FrozenManifestPage {
                sequence,
                entry_position: entry_position as i64,
                page_position: page_position as i64,
                page_id: page.page_id.clone(),
                reference_id: page.reference_id.clone(),
                language: entry.language.clone(),
                title: page.title.clone(),
                description: page.description.clone(),
                fingerprint: page.fingerprint.clone(),
                content_hash: page.content_hash.clone(),
                notes_hash: notes_hash(&page.notes_text),
            });
            sequence += 1;
        }
    }
    FrozenManifest {
        index_id: presentation.index_id.clone(),
        index_name: presentation.index_name.clone(),
        commit_id: presentation.commit_id.clone(),
        requested_language: presentation.requested_language.clone(),
        created_ms,
        entries,
        pages,
    }
}

/// Replace the index's frozen manifest whole, on the
/// caller's connection/transaction (the submission
/// landing captures inside its own transaction; the
/// standalone capture wraps this in one). The notes
/// blobs the manifest references must already stand in
/// the file store — capture puts them first.
pub(crate) fn write_frozen_manifest(
    conn: &Connection,
    manifest: &FrozenManifest,
) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM module_index_frozen_pages WHERE index_id=?1",
        params![manifest.index_id],
    )?;
    conn.execute(
        "DELETE FROM module_index_frozen_entries WHERE index_id=?1",
        params![manifest.index_id],
    )?;
    conn.execute(
        "INSERT INTO module_index_frozen_manifests(index_id,index_name,commit_id,requested_language,created_ms)
         VALUES(?1,?2,?3,?4,?5)
         ON CONFLICT(index_id) DO UPDATE SET index_name=excluded.index_name,
             commit_id=excluded.commit_id,
             requested_language=excluded.requested_language,
             created_ms=excluded.created_ms",
        params![
            manifest.index_id,
            manifest.index_name,
            manifest.commit_id,
            manifest.requested_language,
            manifest.created_ms
        ],
    )?;
    for entry in &manifest.entries {
        conn.execute(
            "INSERT INTO module_index_frozen_entries(index_id,position,entry_id,module_id,module_name,version_id,version_number,language,policy_json,entry_json)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![
                manifest.index_id,
                entry.position,
                entry.entry_id,
                entry.module_id,
                entry.module_name,
                entry.version_id,
                entry.version_number,
                entry.language,
                entry.policy_json,
                entry.entry_json
            ],
        )?;
    }
    for page in &manifest.pages {
        conn.execute(
            "INSERT INTO module_index_frozen_pages(index_id,sequence,entry_position,page_position,page_id,reference_id,language,title,description,fingerprint,content_hash,notes_hash)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                manifest.index_id,
                page.sequence,
                page.entry_position,
                page.page_position,
                page.page_id,
                page.reference_id,
                page.language,
                page.title,
                page.description,
                page.fingerprint,
                page.content_hash,
                page.notes_hash
            ],
        )?;
    }
    Ok(())
}

/// The index's frozen manifest as captured, or None when
/// the index was never frozen (or was unpublished).
pub(crate) fn read_frozen_manifest(
    conn: &Connection,
    index_id: &str,
) -> rusqlite::Result<Option<FrozenManifest>> {
    let header = conn
        .query_row(
            "SELECT index_name,commit_id,requested_language,created_ms
             FROM module_index_frozen_manifests WHERE index_id=?1",
            params![index_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((index_name, commit_id, requested_language, created_ms)) = header else {
        return Ok(None);
    };
    let mut stmt = conn.prepare(
        "SELECT position,entry_id,module_id,module_name,version_id,version_number,language,policy_json,entry_json
         FROM module_index_frozen_entries WHERE index_id=?1 ORDER BY position",
    )?;
    let entries = stmt
        .query_map(params![index_id], |r| {
            Ok(FrozenManifestEntry {
                position: r.get(0)?,
                entry_id: r.get(1)?,
                module_id: r.get(2)?,
                module_name: r.get(3)?,
                version_id: r.get(4)?,
                version_number: r.get(5)?,
                language: r.get(6)?,
                policy_json: r.get(7)?,
                entry_json: r.get(8)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let mut stmt = conn.prepare(
        "SELECT sequence,entry_position,page_position,page_id,reference_id,language,title,description,fingerprint,content_hash,notes_hash
         FROM module_index_frozen_pages WHERE index_id=?1 ORDER BY sequence",
    )?;
    let pages = stmt
        .query_map(params![index_id], |r| {
            Ok(FrozenManifestPage {
                sequence: r.get(0)?,
                entry_position: r.get(1)?,
                page_position: r.get(2)?,
                page_id: r.get(3)?,
                reference_id: r.get(4)?,
                language: r.get(5)?,
                title: r.get(6)?,
                description: r.get(7)?,
                fingerprint: r.get(8)?,
                content_hash: r.get(9)?,
                notes_hash: r.get(10)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Some(FrozenManifest {
        index_id: index_id.to_string(),
        index_name,
        commit_id,
        requested_language,
        created_ms,
        entries,
        pages,
    }))
}

/// Remove the index's frozen manifest (unpublish). The
/// blobs it referenced become ordinary orphan-sweep
/// candidates once nothing else references them.
pub(crate) fn clear_frozen_manifest(
    conn: &Connection,
    index_id: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM module_index_frozen_pages WHERE index_id=?1",
        params![index_id],
    )?;
    conn.execute(
        "DELETE FROM module_index_frozen_entries WHERE index_id=?1",
        params![index_id],
    )?;
    conn.execute(
        "DELETE FROM module_index_frozen_manifests WHERE index_id=?1",
        params![index_id],
    )?;
    Ok(())
}

/// The material one export assembles from, decided
/// explicitly instead of re-derived at assembly
/// time (fix-forward 310cc53b A-D4). The decision
/// is made once, under the same store lock that
/// resolved the entries (`decide_export_material`):
/// a frozen index carries its manifest material
/// captured in that lock, so assembly never
/// re-checks the strategy under a second lock —
/// an index that turns frozen between entry
/// resolution and assembly no longer swaps the
/// resolved entries for the manifest, and one
/// that unfreezes in between still exports the
/// material that stood frozen at decision time.
/// Every other tier carries the resolved entry
/// snapshot, materialized through the standing
/// funnel at assembly.
pub enum ExportMaterial {
    Frozen(ExportMaterialTuple),
    Entries(Vec<crate::module_model::ModuleIndexEntry>),
}

/// (page packages, manifest bindings, per-entry
/// speaker scripts) — the tuple both export
/// funnels produce.
pub type ExportMaterialTuple = IndexMaterial<crate::pptx::Package>;

pub type IndexMaterial<T> = (
    Vec<T>,
    Vec<crate::manifest::Binding>,
    Vec<Vec<String>>,
);

impl Store {
    /// Put every distinct speaker-notes text of a
    /// presentation into the file store, so the manifest
    /// written from it references blobs that stand. The
    /// returned manifest is the projection capture
    /// writes; its notes hashes are the addresses these
    /// puts minted (verified, not assumed).
    fn stage_frozen_notes(
        &self,
        presentation: &CanonPresentation,
    ) -> Result<FrozenManifest, String> {
        if !presentation.missing_modules.is_empty() {
            return Err("请先修复缺失模块，再冻结发布版本".into());
        }
        let manifest = manifest_from_presentation(presentation, crate::auth::now_ms());
        let mut staged: Vec<String> = Vec::new();
        for entry in &presentation.entries {
            for page in &entry.pages {
                let hash = notes_hash(&page.notes_text);
                if staged.contains(&hash) {
                    continue;
                }
                let put = self.file_put(page.notes_text.as_bytes())?;
                if put != hash {
                    return Err(format!(
                        "讲稿哈希不一致：清单记录 {hash}，文件存储返回 {put}"
                    ));
                }
                staged.push(hash);
            }
        }
        Ok(manifest)
    }

    /// Capture a presentation's displayed list as its
    /// index's complete-freeze manifest, replacing any
    /// previous freeze whole. This is the adapter seat:
    /// whichever resolution a freeze decided to present
    /// (pin board, commit, a strategy model's own read)
    /// is captured exactly as displayed, and frozen
    /// reads afterwards answer from the manifest alone.
    pub fn capture_frozen_manifest(
        &mut self,
        presentation: &CanonPresentation,
    ) -> Result<FrozenManifest, String> {
        self.ensure_canon_index_active(&presentation.index_id)?;
        let manifest = self.stage_frozen_notes(presentation)?;
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        write_frozen_manifest(&tx, &manifest).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(manifest)
    }

    /// Capture inside a caller's open transaction (the
    /// submission landing): same staging and projection,
    /// only the BEGIN/COMMIT shell belongs to the caller.
    pub(crate) fn capture_frozen_manifest_in_tx(
        &self,
        presentation: &CanonPresentation,
    ) -> Result<FrozenManifest, String> {
        self.ensure_canon_index_active(&presentation.index_id)?;
        let manifest = self.stage_frozen_notes(presentation)?;
        write_frozen_manifest(&self.conn, &manifest).map_err(|e| e.to_string())?;
        Ok(manifest)
    }

    /// Freeze an index's actual displayed list now: the
    /// standing presentation resolution (pin board first,
    /// anchored commit behind it) for the requested
    /// language, captured whole. Source changes after
    /// this call — page edits, notes rewrites, reorders,
    /// new formals, trashes, renames — do not move the
    /// frozen face; only a re-freeze replaces it.
    pub fn freeze_module_index_manifest(
        &mut self,
        index_id: &str,
        commit_id: Option<&str>,
        requested_language: Option<&str>,
    ) -> Result<FrozenManifest, String> {
        let presentation = self.read_canon_presentation_standing(
            index_id,
            commit_id,
            requested_language,
        )?;
        self.capture_frozen_manifest(&presentation)
    }

    /// The index's frozen manifest as captured (hashes,
    /// order, actual languages), or None when never
    /// frozen / unpublished.
    pub fn read_module_index_frozen_manifest(
        &self,
        index_id: &str,
    ) -> Result<Option<FrozenManifest>, String> {
        read_frozen_manifest(&self.conn, index_id).map_err(|e| e.to_string())
    }

    /// Remove the index's frozen manifest (unpublish
    /// clears it alongside the pin board).
    pub fn clear_module_index_frozen_manifest(
        &mut self,
        index_id: &str,
    ) -> Result<(), String> {
        self.ensure_canon_index_active(index_id)?;
        clear_frozen_manifest(&self.conn, index_id).map_err(|e| e.to_string())
    }

    /// A binned index takes no freeze writes (user ruling
    /// 2026-12-21); its manifest rides the bin untouched
    /// until restore or purge.
    fn ensure_canon_index_active(&self, index_id: &str) -> Result<(), String> {
        if crate::module_model::is_index_trashed(&self.conn, index_id)
            .map_err(|e| e.to_string())?
        {
            return Err("索引已在回收站，请先恢复后再操作".into());
        }
        Ok(())
    }

    /// Frozen resolution: the presentation exactly as
    /// frozen, rebuilt from the manifest alone — entry
    /// and page order, landed languages, titles and
    /// speaker notes (read back from the file store by
    /// hash and verified against it) are the freeze-time
    /// facts, whatever the sources did since. None when
    /// the index carries no manifest.
    pub fn read_frozen_presentation(
        &self,
        index_id: &str,
    ) -> Result<Option<CanonPresentation>, String> {
        let Some(manifest) = self.read_module_index_frozen_manifest(index_id)? else {
            return Ok(None);
        };
        let mut entries = Vec::with_capacity(manifest.entries.len());
        for entry in &manifest.entries {
            let mut pages = Vec::new();
            for page in manifest
                .pages
                .iter()
                .filter(|p| p.entry_position == entry.position)
            {
                let notes_bytes = self.file_get(&page.notes_hash).map_err(|e| {
                    format!("冻结清单讲稿不存在（页 {}）：{e}", page.page_id)
                })?;
                let notes_text = String::from_utf8(notes_bytes).map_err(|_| {
                    format!("冻结清单讲稿不是文本（页 {}）", page.page_id)
                })?;
                if notes_hash(&notes_text) != page.notes_hash {
                    return Err(format!(
                        "冻结清单讲稿哈希不一致（页 {}）",
                        page.page_id
                    ));
                }
                pages.push(CanonPresentationPage {
                    page_id: page.page_id.clone(),
                    reference_id: page.reference_id.clone(),
                    position: page.page_position,
                    title: page.title.clone(),
                    description: page.description.clone(),
                    notes_text,
                    fingerprint: page.fingerprint.clone(),
                    content_hash: page.content_hash.clone(),
                });
            }
            entries.push(CanonPresentationEntry {
                entry_id: entry.entry_id.clone(),
                module_id: entry.module_id.clone(),
                module_name: entry.module_name.clone(),
                version_id: entry.version_id.clone(),
                version_number: entry.version_number.clone(),
                language: entry.language.clone(),
                policy_json: entry.policy_json.clone(),
                follow_latest: crate::module_model::entry_policy_is_latest(
                    &entry.policy_json,
                ),
                entry_json: entry.entry_json.clone(),
                pages,
            });
        }
        Ok(Some(CanonPresentation {
            missing_modules: Vec::new(),
            index_id: manifest.index_id,
            index_name: manifest.index_name,
            commit_id: manifest.commit_id,
            requested_language: manifest.requested_language,
            entries,
        }))
    }

    /// Frozen export material: the same (page packages,
    /// manifest bindings, per-entry speaker scripts)
    /// tuple `canon_export_material` produces, assembled
    /// from the frozen manifest alone — page bytes by
    /// the captured content hash, scripts by the
    /// captured notes hash, bindings naming the frozen
    /// module/version/number. An entry frozen with no
    /// pages still records its binding with an empty
    /// page list, the standing export shape. None when
    /// the index carries no manifest; a referenced blob
    /// that no longer stands fails the whole
    /// materialization, as the live funnel fails on a
    /// missing page.
    pub fn frozen_export_material(
        &self,
        index_id: &str,
    ) -> Result<
        Option<(
            Vec<crate::pptx::Package>,
            Vec<crate::manifest::Binding>,
            Vec<Vec<String>>,
        )>,
        String,
    > {
        self.frozen_material_with(index_id, |_, hash| {
            crate::pptx::Package::load(&self.file_get(hash)?)
        })
    }

    /// Always capture from the published hash, even if the live page changed.
    pub fn frozen_material_with<T>(
        &self,
        index_id: &str,
        mut capture: impl FnMut(&str, &str) -> Result<T, String>,
    ) -> Result<Option<IndexMaterial<T>>, String> {
        let Some(manifest) = self.read_module_index_frozen_manifest(index_id)? else {
            return Ok(None);
        };
        let mut pkgs = Vec::new();
        let mut bindings: Vec<crate::manifest::Binding> = Vec::new();
        let mut binding_scripts: Vec<Vec<String>> = Vec::new();
        for entry in &manifest.entries {
            let mut fps = Vec::new();
            let mut scripts = Vec::new();
            for page in manifest
                .pages
                .iter()
                .filter(|p| p.entry_position == entry.position)
            {
                if page.content_hash.is_empty() {
                    return Err(format!("冻结清单页面内容哈希为空：{}", page.page_id));
                }
                pkgs.push(capture(&page.page_id, &page.content_hash).map_err(|e| {
                    format!("冻结清单页面内容无法读取（页 {}）：{e}", page.page_id)
                })?);
                let notes_bytes = self.file_get(&page.notes_hash).map_err(|e| {
                    format!("冻结清单讲稿不存在（页 {}）：{e}", page.page_id)
                })?;
                scripts.push(String::from_utf8(notes_bytes).map_err(|_| {
                    format!("冻结清单讲稿不是文本（页 {}）", page.page_id)
                })?);
                fps.push(page.fingerprint.clone());
            }
            binding_scripts.push(scripts);
            bindings.push(crate::manifest::Binding {
                unit_id: entry.module_id.clone(),
                rendition_id: entry.module_id.clone(),
                version_id: entry.version_id.clone(),
                version_semver: entry.version_number.clone().unwrap_or_default(),
                page_fps: fps,
            });
        }
        Ok(Some((pkgs, bindings, binding_scripts)))
    }

    /// Export material honouring the index's publish
    /// strategy (lines B2/B2b/B2c): a frozen index exports
    /// from its captured manifest alone (source page edits
    /// after the freeze do not enter the export); every
    /// other tier — and a frozen index with no manifest —
    /// materializes the caller's resolved entries through
    /// the standing funnel.
    pub fn strategy_export_material(
        &self,
        index_id: &str,
        entries: &[crate::module_model::ModuleIndexEntry],
    ) -> Result<ExportMaterialTuple, String> {
        let material = self.decide_export_material(index_id, entries.to_vec())?;
        self.materialize_export_material(material)
    }

    /// Decide one export's material under the
    /// caller's store lock — the same lock that
    /// resolved `entries`. Frozen with a manifest:
    /// the manifest material is captured here, in
    /// this lock, and rides along in the variant.
    /// Every other tier (and frozen with no
    /// manifest): the entry snapshot stands.
    /// Assembly consumes the variant as decided
    /// and never re-checks the strategy, so no
    /// strategy flip between resolution and
    /// assembly can swap what gets exported.
    pub fn decide_export_material(
        &self,
        index_id: &str,
        entries: Vec<crate::module_model::ModuleIndexEntry>,
    ) -> Result<ExportMaterial, String> {
        if self.get_module_index_publish_strategy(index_id)?
            == crate::module_model::PublishStrategy::Frozen
        {
            if let Some(material) = self.frozen_export_material(index_id)? {
                return Ok(ExportMaterial::Frozen(material));
            }
        }
        Ok(ExportMaterial::Entries(entries))
    }

    /// Materialize a decided export: frozen
    /// material as captured at decision time,
    /// entry snapshots through the standing
    /// funnel. No strategy is consulted here.
    pub fn materialize_export_material(
        &self,
        material: ExportMaterial,
    ) -> Result<ExportMaterialTuple, String> {
        match material {
            ExportMaterial::Frozen(material) => Ok(material),
            ExportMaterial::Entries(entries) => self.canon_export_material(&entries),
        }
    }

    /// True when this index stands fully frozen with a
    /// captured manifest to present from.
    pub fn index_is_frozen_with_manifest(
        &self,
        index_id: &str,
    ) -> Result<bool, String> {
        Ok(self.get_module_index_publish_strategy(index_id)?
            == crate::module_model::PublishStrategy::Frozen
            && self.read_module_index_frozen_manifest(index_id)?.is_some())
    }
}
