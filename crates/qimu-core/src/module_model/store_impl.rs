//! Split from `module_model.rs` (converge batch 5, pure move):
//! the `Store` facade over the canonical model, which sat
//! after the test module in the original file.

use super::*;

impl crate::store::Store {
    /// Total and cover-entry page counts for already resolved versions and languages.
    /// Keep duplicate references. A custom page order only permutes the source pages.
    pub fn index_wall_counts(&self, entries: &[ModuleIndexEntry]) -> Result<(i64, i64), String> {
        let keys: Vec<_> = entries.iter()
            .map(|e| (&e.version_id, e.language.trim().to_ascii_lowercase(),
                entry_single_page(&e.entry_json).map(|p| p.reference_id)))
            .collect();
        let keys = serde_json::to_string(&keys).map_err(|e| e.to_string())?;
        self.conn.query_row(
            "SELECT COUNT(*), COUNT(CASE WHEN e.key=0 THEN 1 END)
             FROM json_each(?1) e
             JOIN module_language_contents l
               ON l.version_id=json_extract(e.value,'$[0]') AND l.language=json_extract(e.value,'$[1]')
             JOIN module_page_groups g ON g.language_content_id=l.id
             JOIN module_page_references r ON r.group_id=g.id
             JOIN module_pages p ON p.id=r.page_id
             WHERE json_extract(e.value,'$[2]') IS NULL OR r.id=json_extract(e.value,'$[2]')",
            [keys],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).map_err(|e| e.to_string())
    }

    pub fn create_ordered_copy_index(
        &mut self, title: &str, author: &str, group_id: &str, blocks: &[ImportAutoIndexBlock],
    ) -> Result<String, String> {
        create_import_auto_index(&mut self.conn, title, title, author, group_id, "", blocks)
            .map_err(|e| e.to_string())?.ok_or_else(|| "没有可保存的页面".into())
    }

    pub fn create_module_record(&self, name: &str, description: &str) -> Result<Module, String> {
        create_module(&self.conn, name, description).map_err(|e| e.to_string())
    }

    pub fn create_module_in_group(
        &self,
        name: &str,
        description: &str,
        group_id: &str,
        folder_id: &str,
    ) -> Result<Module, String> {
        create_module_in_group(&self.conn, name, description, group_id, folder_id)
            .map_err(|e| e.to_string())
    }

    pub fn get_module_record(&self, module_id: &str) -> Result<Option<Module>, String> {
        get_module(&self.conn, module_id).map_err(|e| e.to_string())
    }

    pub fn list_module_records(&self) -> Result<Vec<Module>, String> {
        list_modules(&self.conn).map_err(|e| e.to_string())
    }

    pub fn create_module_version(
        &self,
        module_id: &str,
        kind: VersionKind,
        number: Option<&str>,
    ) -> Result<ModuleVersion, String> {
        create_version(&self.conn, module_id, kind, number).map_err(|e| e.to_string())
    }

    pub fn list_module_versions(&self, module_id: &str) -> Result<Vec<ModuleVersion>, String> {
        list_versions(&self.conn, module_id).map_err(|e| e.to_string())
    }

    pub fn formalize_module_version(
        &mut self,
        version_id: &str,
        increment: Increment,
    ) -> Result<ModuleVersion, String> {
        formalize_version(&mut self.conn, version_id, increment).map_err(|e| e.to_string())
    }

    pub fn edit_module_number(&mut self, module: &str, id: &str, expected: &NumberOrder, edit: &NumberEdit) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        paste_module::guard_cached_target(&tx, module).map_err(|e| e.to_string())?;
        let versions = list_versions(&tx, module).map_err(|e| e.to_string())?;
        if !versions.iter().any(|v| v.id == id) || numbering::labels(&versions) != *expected {
            return Err("版本列表已变化，请刷新后重试".into());
        }
        numbering::revise(&tx, module, id, expected, edit).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn reorder_module_versions(
        &mut self,
        module_id: &str,
        moved_version_id: &str,
        ordered_version_ids: &[String],
        increment: Option<Increment>,
    ) -> Result<ModuleVersion, String> {
        // Cache identity (line C): reordering renumbers —
        // a cache version's number is the server version's.
        self.ensure_version_not_org_cache(moved_version_id, None)?;
        reorder_versions(&mut self.conn, module_id, moved_version_id, ordered_version_ids, increment)
            .map_err(|e| e.to_string())
    }

    pub fn append_module_page(
        &mut self, version_id: &str, language: &str, content_hash: &str, title: &str, description: &str
    ) -> Result<Page, String> {
        self.ensure_version_not_org_cache(version_id, Some(language))?;
        append_page(&mut self.conn, version_id, language, content_hash, title, description).map_err(|e| e.to_string())
    }

    pub fn reference_module_page(&mut self, version_id: &str, language: &str, page_id: &str) -> Result<Page, String> {
        self.ensure_version_not_org_cache(version_id, Some(language))?;
        reference_page(&mut self.conn, version_id, language, page_id).map_err(|e| e.to_string())
    }

    /// Canonical page content, write entry (audit S5, line C): store
    /// the content bytes through the shared content-addressed file
    /// store primitive and create a page entity whose content record
    /// the canonical model itself owns. No legacy page row is created;
    /// the returned entity's content is served by
    /// `get_module_page_content` without touching the legacy store.
    pub fn append_module_page_content(&mut self, version_id: &str, language: &str, bytes: &[u8], fingerprint: &str, title: &str, description: &str) -> Result<Page, String> {
        self.ensure_version_not_org_cache(version_id, Some(language))?;
        let hash = self.put_pptx(bytes)?;
        let text_fp = crate::store::page_text_fp(bytes);
        let loose_fp = crate::store::page_loose_fp(bytes);
        append_page_with_content_full(&mut self.conn, version_id, language, &hash, fingerprint, &text_fp, &loose_fp, title, description, "").map_err(|e| e.to_string())
    }

    /// Canonical page content, write entry with speaker notes
    /// (line N1): like `append_module_page_content`, and the
    /// slide's speaker notes (讲稿) are recorded on the new
    /// entity's canonical content record in the same transaction.
    pub fn append_module_page_content_with_notes(&mut self, version_id: &str, language: &str, bytes: &[u8], fingerprint: &str, title: &str, description: &str, notes_text: &str) -> Result<Page, String> {
        self.ensure_version_not_org_cache(version_id, Some(language))?;
        let hash = self.put_pptx(bytes)?;
        let text_fp = crate::store::page_text_fp(bytes);
        let loose_fp = crate::store::page_loose_fp(bytes);
        append_page_with_content_full(&mut self.conn, version_id, language, &hash, fingerprint, &text_fp, &loose_fp, title, description, notes_text).map_err(|e| e.to_string())
    }

    /// Speaker notes (讲稿) on a page entity's canonical content
    /// record; None when the entity has no canonical record
    /// (record-less stock).
    pub fn get_module_page_notes_text(&self, page_id: &str) -> Result<Option<String>, String> {
        page_notes_text(&self.conn, page_id).map_err(|e| e.to_string())
    }

    /// Replace the speaker notes (讲稿) on a page entity's
    /// canonical content record (design V2 §1.4: the notes are
    /// part of the page's content identity -- the fingerprint
    /// hashes the notesSlide relationship target). The edit
    /// therefore rebuilds the stored content package with the
    /// new notes and recomputes all three fingerprints from
    /// the rebuilt bytes; the entity row's content pointer,
    /// the content record and the notes column move together.
    /// When the stored bytes cannot be rebuilt into a package
    /// carrying the new notes (unparseable stock, or a package
    /// shape the notes writer cannot extend), the notes are
    /// still recorded, but the fingerprints are blanked --
    /// marked pending recompute, and thereby excluded from
    /// exact fingerprint reuse -- instead of silently
    /// describing the old notes (§1.4's second option).
    /// Record-less entities keep having no record; the
    /// returned bool reports whether a record was updated.
    pub fn set_module_page_notes_text(&mut self, page_id: &str, notes_text: &str) -> Result<bool, String> {
        self.ensure_page_not_org_cache(page_id)?;
        let Some(hash) = page_content_hash(&self.conn, page_id).map_err(|e| e.to_string())? else {
            return Ok(false);
        };
        let bytes = self.file_get(&hash)?;
        // The rebuild attempt: parse the stored package, and
        // when its slide does not already carry these notes,
        // write them in (creating the notes page when the
        // slide has none). Anything that does not survive this
        // round trip falls back to the pending mark below.
        enum Rebuilt {
            Unchanged,
            Package(Vec<u8>, String),
            Failed,
        }
        let rebuilt = (|| {
            let mut package = match crate::pptx::Package::load(&bytes) {
                Ok(p) => p,
                Err(_) => return Rebuilt::Failed,
            };
            let slides = match crate::pptx::slides(&package) {
                Ok(s) => s,
                Err(_) => return Rebuilt::Failed,
            };
            if slides.len() != 1 {
                return Rebuilt::Failed;
            }
            if crate::text::notes_text(&package, &slides[0].part) == notes_text {
                return Rebuilt::Unchanged;
            }
            if !crate::pptx::set_notes_text_or_create(&mut package, 0, notes_text) {
                return Rebuilt::Failed;
            }
            let new_slides = match crate::pptx::slides(&package) {
                Ok(s) => s,
                Err(_) => return Rebuilt::Failed,
            };
            if new_slides.len() != 1 {
                return Rebuilt::Failed;
            }
            let fingerprint = new_slides[0].fingerprint.clone();
            match package.to_bytes() {
                Ok(new_bytes) => Rebuilt::Package(new_bytes, fingerprint),
                Err(_) => Rebuilt::Failed,
            }
        })();
        match rebuilt {
            Rebuilt::Package(new_bytes, fingerprint) => {
                let text_fp = crate::store::page_text_fp(&new_bytes);
                let loose_fp = crate::store::page_loose_fp(&new_bytes);
                let new_hash = self.put_pptx(&new_bytes)?;
                replace_page_notes(
                    &mut self.conn, page_id, &new_hash, &fingerprint, &text_fp, &loose_fp, notes_text,
                ).map_err(|e| e.to_string())?;
            }
            Rebuilt::Unchanged => {
                // The package already carries these notes, so
                // its recorded fingerprint already describes
                // them; only the recorded column can be behind.
                set_page_notes_text(&self.conn, page_id, notes_text).map_err(|e| e.to_string())?;
            }
            Rebuilt::Failed => {
                mark_page_fingerprint_pending(&self.conn, page_id, notes_text)
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(true)
    }

    /// Canonical page content, edit entry: replace the shared
    /// entity's content bytes. The entity keeps its identity and every
    /// referencing version observes the new content (handover §6.3);
    /// after this call the entity's content is canonical-owned even
    /// when it was born through the retired legacy bridge. Returns
    /// the new content hash.
    ///
    /// The fingerprint is NEVER taken from the caller
    /// (fingerprint freshness, design V2 §1.3 + review item
    /// 1-2): the constraint lives here, on the
    /// replace_page_content chain, because `set_page_content`
    /// is the content record's sole writer and sits on this
    /// very chain -- what must not happen is a content change
    /// flowing through with a stale or empty fingerprint, and
    /// this entry is where that is decided. All three
    /// fingerprints are recomputed from the very bytes being
    /// stored (the `fingerprint` parameter remains in the
    /// signature for wire compatibility and is ignored), and
    /// the recorded speaker notes re-project from the new
    /// package in the same edit, so the notes column cannot
    /// keep describing the previous package. Bytes that do not
    /// parse as a single-slide package are rejected: their
    /// fingerprint cannot be recomputed, and silently keeping
    /// the old one is exactly the divergence the rule forbids.
    pub fn update_module_page_content(&mut self, page_id: &str, bytes: &[u8], fingerprint: &str, title: &str, description: &str) -> Result<String, String> {
        let _ = fingerprint;
        // The standing entry is the scoped edit at its
        // default scope (line B1): update every reference,
        // exactly the pre-B1 behaviour. A route-level notes
        // field, when also sent, is applied afterwards by
        // set_module_page_notes_text and wins over the
        // package's own notes projection.
        let outcome = self.update_module_page_content_with_scope(
            page_id,
            None,
            PageEditScope::UpdateAll,
            bytes,
            title,
            description,
            None,
        )?;
        Ok(outcome.revision.snapshot.content_hash)
    }

    /// The scoped content edit (line B1): the same
    /// fingerprint-freshness discipline as
    /// `update_module_page_content` — all three fingerprints
    /// recomputed from the bytes being stored, single-slide
    /// packages only — landed under the caller's scope
    /// choice. The bytes are stored through the
    /// content-addressed file store under every scope, so a
    /// pending revision's content is already resolvable
    /// when a publish action applies it, and a forked
    /// entity's content reads through the standing channel.
    /// `notes_override` replaces the package's own notes
    /// projection inside the edit's snapshot: under the
    /// non-default scopes the notes must ride the snapshot,
    /// never a follow-up write to the original entity.
    pub fn update_module_page_content_with_scope(
        &mut self,
        page_id: &str,
        reference_id: Option<&str>,
        scope: PageEditScope,
        bytes: &[u8],
        title: &str,
        description: &str,
        notes_override: Option<&str>,
    ) -> Result<PageEditOutcome, String> {
        self.ensure_page_edit_not_org_cache(page_id, reference_id, scope)?;
        let package = crate::pptx::Package::load(bytes).map_err(|e| e.to_string())?;
        let slides = crate::pptx::slides(&package).map_err(|e| e.to_string())?;
        if slides.len() != 1 {
            return Err(format!(
                "页面内容包必须恰好包含一页（实际 {} 页），拒绝写入",
                slides.len()
            ));
        }
        let snapshot = PageContentSnapshot {
            content_hash: self.put_pptx(bytes)?,
            fingerprint: slides[0].fingerprint.clone(),
            text_fp: crate::store::page_text_fp(bytes),
            loose_fp: crate::store::page_loose_fp(bytes),
            title: title.to_string(),
            description: description.to_string(),
            notes_text: notes_override
                .map(str::to_string)
                .unwrap_or_else(|| crate::text::notes_text(&package, &slides[0].part)),
            has_content_record: true,
        };
        let source = match scope {
            PageEditScope::UpdateAll => "edit",
            PageEditScope::CurrentPositionOnly => "fork",
            PageEditScope::PendingPublish => "pending",
        };
        edit_page_with_scope(
            &mut self.conn,
            page_id,
            reference_id,
            scope,
            &snapshot,
            source,
        )
        .map_err(|e| e.to_string())
    }

    /// The scoped metadata edit (line B1): title /
    /// description / speaker notes under a scope choice,
    /// the content state otherwise standing. The snapshot
    /// is the entity's current state with the metadata
    /// replaced, so a pending metadata edit publishes
    /// exactly the metadata and a fork carries the same
    /// content bytes under its new entity.
    pub fn edit_module_page_meta_with_scope(
        &mut self,
        page_id: &str,
        reference_id: Option<&str>,
        scope: PageEditScope,
        title: &str,
        description: &str,
        notes_text: &str,
    ) -> Result<PageEditOutcome, String> {
        self.ensure_page_edit_not_org_cache(page_id, reference_id, scope)?;
        let mut snapshot =
            page_content_snapshot(&self.conn, page_id).map_err(|e| e.to_string())?;
        snapshot.title = title.to_string();
        snapshot.description = description.to_string();
        snapshot.notes_text = notes_text.to_string();
        let source = match scope {
            PageEditScope::UpdateAll => "metadata",
            PageEditScope::CurrentPositionOnly => "fork",
            PageEditScope::PendingPublish => "pending",
        };
        edit_page_with_scope(
            &mut self.conn,
            page_id,
            reference_id,
            scope,
            &snapshot,
            source,
        )
        .map_err(|e| e.to_string())
    }

    /// Every revision of one page, newest first (line B1).
    /// See `list_page_revisions`.
    pub fn list_module_page_revisions(
        &self,
        page_id: &str,
    ) -> Result<Vec<PageRevision>, String> {
        list_page_revisions(&self.conn, page_id).map_err(|e| e.to_string())
    }

    /// Restore one revision as a new current revision
    /// (line B1). See `restore_page_revision`.
    pub fn restore_module_page_revision(
        &mut self,
        page_id: &str,
        revision_id: &str,
    ) -> Result<PageRevision, String> {
        self.ensure_page_not_org_cache(page_id)?;
        restore_page_revision(&mut self.conn, page_id, revision_id, "restore")
            .map_err(|e| e.to_string())
    }

    /// Apply one version's pages' pending revisions as an
    /// explicit publish seat (line B1). Formalize and the
    /// index pin freeze already run this inside their own
    /// transactions; this entry serves publish actions
    /// that are neither.
    pub fn publish_module_pending_page_revisions(
        &mut self,
        version_id: &str,
    ) -> Result<usize, String> {
        self.ensure_version_not_org_cache(version_id, None)?;
        publish_pending_page_revisions_for_version(&mut self.conn, version_id)
            .map_err(|e| e.to_string())
    }

    /// Canonical whole-deck editor save (#106 canonical trio,
    /// line VN): land one full editor deck back onto ONE
    /// language group of a DRAFT module version, in one
    /// transaction. This is the whole-deck counterpart of
    /// `update_module_page_content` — the editor's changes are
    /// deck-shaped (slides added, deleted, reordered, edited
    /// anywhere), so the landing reconciles the edited deck
    /// against the group the session opened on:
    ///
    /// - `base` is that opening stamp: the group's
    ///   (reference_id, page_id, content_hash) sequence as the
    ///   editor loaded it. The group's current sequence must
    ///   still equal it, or the save refuses — the stamp gate,
    ///   the same protection the legacy editor's overwrite
    ///   landing runs, here enforced in core so no caller can
    ///   skip it.
    /// - A slide whose exact fingerprint matches a base page
    ///   (in order, duplicates included) keeps that page
    ///   entity untouched — content AND notes are unchanged
    ///   by construction, the fingerprint hashing the
    ///   notesSlide with the slide (design V2 §1.4).
    /// - A changed slide pairs with the still-unmatched base
    ///   page AT THE SAME POSITION and replaces that entity's
    ///   content in place (handover §6.3: the entity keeps its
    ///   identity, every referencing version observes the new
    ///   content — the single-page content replace's own
    ///   semantics). Pairing never crosses positions: a slide
    ///   whose position shifted is NOT guessed onto a
    ///   different entity; it lands as a new entity and the
    ///   shifted base references are removed, so a shared
    ///   entity elsewhere can never silently receive another
    ///   slide's content.
    /// - Copy-on-write fork (line A2): the in-place replace
    ///   above must never contradict the submitted deck or
    ///   rewrite a formal version through a shared entity.
    ///   When the paired entity is ALSO claimed by a kept
    ///   slide in this same deck (the A,A deck edited to
    ///   A,B), or by another changed slide carrying different
    ///   content (A,A edited to B1,B2), or is referenced by
    ///   any formal version, the changed slide instead forks:
    ///   a new entity is born with the new content and THIS
    ///   reference alone is repointed at it, leaving the
    ///   original entity — and every other reference to it —
    ///   untouched. Without the fork, A,A -> A,B landed as
    ///   B,B (the kept claim was silently overwritten by its
    ///   own duplicate), and a draft sharing a page with a
    ///   formal version rewrote the formal version's content
    ///   despite the formal-refusal gate below. A changed
    ///   slide shared only with other drafts keeps the §6.3
    ///   in-place semantics. No page revision history is
    ///   created: the fork is an ordinary new entity.
    /// - Remaining edited slides are born as new page
    ///   entities (the import landing's title/description
    ///   extraction); remaining base references are deleted —
    ///   references only, never the entities (§2.6).
    ///
    /// Every content write recomputes all three fingerprints
    /// from the very bytes being stored and re-projects the
    /// recorded notes from the stored package, through the
    /// same primitives `update_module_page_content` uses —
    /// the fingerprint freshness rule (design V2 §1.3) holds
    /// for deck saves exactly as for single-page edits.
    /// Formal versions refuse: editing one is save-as-new-
    /// draft at the client, never an in-place rewrite.
    pub fn save_module_version_editor_deck(
        &mut self,
        version_id: &str,
        language: &str,
        deck_bytes: &[u8],
        base: &[(String, String, String)],
    ) -> Result<EditorDeckSaveOutcome, String> {
        let version = self
            .get_module_version(version_id)?
            .ok_or_else(|| "版本不存在".to_string())?;
        self.ensure_version_not_org_cache(version_id, Some(language))?;
        if version.kind != VersionKind::Draft {
            return Err("正式版本不能整稿覆盖保存".to_string());
        }
        let language = language.trim().to_ascii_lowercase();
        if language.is_empty() {
            return Err("language 参数不能为空".to_string());
        }
        // The edited deck, split into the single-page packages
        // the canonical content channel stores.
        let deck = crate::pptx::Package::load(deck_bytes).map_err(|e| e.to_string())?;
        let deck_slides = crate::pptx::slides(&deck).map_err(|e| e.to_string())?;
        if deck_slides.is_empty() {
            return Err("编辑器交回了空稿，拒绝保存".to_string());
        }
        let singles = crate::pptx::split(&deck).map_err(|e| e.to_string())?;
        if singles.len() != deck_slides.len() {
            return Err("编辑器交回的稿件拆页数不一致，拒绝保存".to_string());
        }
        // Per-slide write payloads, computed from the singles
        // themselves (the fingerprint is the single's own, as
        // `update_module_page_content` computes it).
        struct SlideWrite {
            bytes: Vec<u8>,
            fingerprint: String,
            text_fp: String,
            loose_fp: String,
            notes: String,
            title: String,
            description: String,
        }
        let mut writes: Vec<SlideWrite> = Vec::with_capacity(singles.len());
        for single in &singles {
            let bytes = single.to_bytes().map_err(|e| e.to_string())?;
            let slides = crate::pptx::slides(single).map_err(|e| e.to_string())?;
            let slide = slides
                .first()
                .ok_or_else(|| "拆页结果缺页，拒绝保存".to_string())?;
            let xml = single.get_text(&slide.part).map_err(|e| e.to_string())?;
            writes.push(SlideWrite {
                text_fp: crate::store::page_text_fp(&bytes),
                loose_fp: crate::store::page_loose_fp(&bytes),
                notes: crate::text::notes_text(single, &slide.part),
                title: crate::text::slide_title(&xml),
                description: crate::text::slide_desc(&xml),
                fingerprint: slide.fingerprint.clone(),
                bytes,
            });
        }
        // The stamp gate: the group as it stands must still be
        // the group the editor opened on.
        let current = self.list_module_pages(version_id, &language)?;
        let stamp_ok = current.len() == base.len()
            && current.iter().zip(base.iter()).all(|(page, stamp)| {
                page.reference_id == stamp.0
                    && page.id == stamp.1
                    && page.content_hash == stamp.2
            });
        if !stamp_ok {
            return Err(
                "这一版本在你编辑期间已被其他窗口修改，覆盖保存已拒绝；请另存为新草稿"
                    .to_string(),
            );
        }
        // Reconciliation plan (pure): fingerprint pass first,
        // then same-position pairing of what is left.
        let mut base_used = vec![false; current.len()];
        let mut assignment: Vec<Option<usize>> = vec![None; writes.len()];
        let mut kept = 0usize;
        {
            let mut by_fp: std::collections::HashMap<
                &str,
                std::collections::VecDeque<usize>,
            > = std::collections::HashMap::new();
            for (j, page) in current.iter().enumerate() {
                if !page.fingerprint.is_empty() {
                    by_fp.entry(page.fingerprint.as_str()).or_default().push_back(j);
                }
            }
            for (i, w) in writes.iter().enumerate() {
                if w.fingerprint.is_empty() {
                    continue;
                }
                if let Some(queue) = by_fp.get_mut(w.fingerprint.as_str()) {
                    if let Some(j) = queue.pop_front() {
                        assignment[i] = Some(j);
                        base_used[j] = true;
                        kept += 1;
                    }
                }
            }
        }
        // Same-position pairing for what the fingerprint pass
        // left: a slide pairs with the base page at its own
        // index ONLY when their fingerprints differ (a changed
        // slide). An equal-fingerprint slide the pass did not
        // claim is a surplus copy (the user duplicated a
        // slide): it must land as a new entity, never as a
        // rewrite of the page that happens to stand at its
        // index. An empty fingerprint on either side (the
        // pending-recompute stock) counts as differing — the
        // pairing heals it, the write recomputing all three
        // fingerprints from the stored bytes.
        let mut modified = 0usize;
        for i in 0..writes.len() {
            if assignment[i].is_none()
                && i < current.len()
                && !base_used[i]
                && writes[i].fingerprint != current[i].fingerprint
            {
                assignment[i] = Some(i);
                base_used[i] = true;
                modified += 1;
            }
        }
        let added = assignment.iter().filter(|a| a.is_none()).count();
        let removed = base_used.iter().filter(|u| !**u).count();
        // Which slides the fingerprint pass claimed (their
        // content stands; nothing is written for them).
        let kept_slide: Vec<bool> = writes
            .iter()
            .enumerate()
            .map(|(i, w)| {
                assignment[i].is_some_and(|j| {
                    !w.fingerprint.is_empty() && current[j].fingerprint == w.fingerprint
                })
            })
            .collect();
        // Copy-on-write fork plan (line A2), the intra-deck
        // half: a changed slide forks instead of replacing in
        // place when its paired entity is claimed elsewhere
        // in THIS deck — by a kept slide (A,A -> A,B: the
        // kept occurrence must stay A) or by another changed
        // slide with different content (A,A -> B1,B2: one
        // entity cannot hold both, and sequential in-place
        // writes would land B2,B2). Identical changed
        // duplicates (A,A -> B,B) still replace in place
        // once per occurrence with the same content, keeping
        // the shared identity. The formal-reference half of
        // the fork decision is taken inside the landing
        // transaction below, against live reference rows.
        let mut fork_slide = vec![false; writes.len()];
        for i in 0..writes.len() {
            if kept_slide[i] {
                continue;
            }
            let Some(j) = assignment[i] else {
                continue;
            };
            let page_id = &current[j].id;
            fork_slide[i] = writes.iter().enumerate().any(|(k, w)| {
                k != i
                    && assignment[k].is_some_and(|jk| &current[jk].id == page_id)
                    && (kept_slide[k]
                        || w.fingerprint != writes[i].fingerprint
                        // An empty fingerprint proves nothing
                        // about equality, so changed duplicates
                        // carrying one fork rather than risk
                        // the last in-place write winning.
                        || w.fingerprint.is_empty())
            });
        }
        // Content-addressed writes land before the transaction
        // opens (the import landing's order): a failed save
        // leaves at worst orphaned blobs for the storage GC,
        // never a half-written group.
        let mut hashes: Vec<String> = Vec::with_capacity(writes.len());
        for (i, w) in writes.iter().enumerate() {
            if kept_slide[i] {
                hashes.push(String::new());
            } else {
                hashes.push(self.put_pptx(&w.bytes)?);
            }
        }
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        let (_, group) = ensure_language_group(&tx, version_id, &language)
            .map_err(|e| e.to_string())?;
        let mut final_refs: Vec<String> = Vec::with_capacity(writes.len());
        for (i, w) in writes.iter().enumerate() {
            match assignment[i] {
                Some(j) if kept_slide[i] => {
                    // Kept: entity and reference stand untouched.
                    final_refs.push(current[j].reference_id.clone());
                }
                Some(j) => {
                    let page = &current[j];
                    // Revision ledger (line B1): the paired
                    // entity's standing state enters its
                    // history before this save either forks
                    // away from it or writes through it.
                    ensure_page_revision_baseline(&tx, &page.id)
                        .map_err(|e| e.to_string())?;
                    // Formal-reference half of the fork plan
                    // (line A2): this save lands on a draft,
                    // so any formal version referencing the
                    // paired entity is another version whose
                    // content this draft save must not
                    // rewrite — the formal-refusal gate at
                    // the top of this op would be bypassed
                    // through the shared entity. Trashed and
                    // consumed formals count too: a restore
                    // or a merge survivor must not resurrect
                    // content a draft silently changed.
                    let formal_referenced: bool = tx
                        .query_row(
                            "SELECT EXISTS(
                                 SELECT 1 FROM module_page_references r
                                 JOIN module_page_groups g
                                   ON g.id = r.group_id
                                 JOIN module_language_contents l
                                   ON l.id = g.language_content_id
                                 JOIN module_versions v
                                   ON v.id = l.version_id
                                 WHERE r.page_id = ?1
                                   AND v.kind = 'formal')",
                            rusqlite::params![page.id],
                            |row| row.get(0),
                        )
                        .map_err(|e| e.to_string())?;
                    if fork_slide[i] || formal_referenced {
                        // Fork: a new entity carries the new
                        // content (keeping the paired
                        // entity's recorded titles, as the
                        // in-place path does) and this
                        // reference alone is repointed at
                        // it. The original entity and every
                        // other reference to it — the kept
                        // duplicate in this deck, the formal
                        // version sharing the page — stand
                        // untouched.
                        let new_page_id = crate::auth::new_id("page");
                        let now = crate::auth::now_ms();
                        tx.execute(
                            "INSERT INTO module_pages(
                                 id, content_hash, title, description,
                                 created_ms, updated_ms)
                             VALUES(?1, ?2, ?3, ?4, ?5, ?5)",
                            rusqlite::params![
                                new_page_id,
                                hashes[i],
                                page.title,
                                page.description,
                                now
                            ],
                        )
                        .map_err(|e| e.to_string())?;
                        tx.execute(
                            "INSERT INTO module_page_contents(
                                 page_id, content_hash, fingerprint,
                                 text_fp, loose_fp, notes_text,
                                 updated_ms)
                             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                            rusqlite::params![
                                new_page_id,
                                hashes[i],
                                w.fingerprint,
                                w.text_fp,
                                w.loose_fp,
                                w.notes,
                                now
                            ],
                        )
                        .map_err(|e| e.to_string())?;
                        guard_single_page_sources(&tx, Some(version_id), None, std::slice::from_ref(&page.reference_id))
                            .map_err(|e| e.to_string())?;
                        tx.execute(
                            "UPDATE module_page_references
                             SET page_id = ?2 WHERE id = ?1",
                            rusqlite::params![page.reference_id, new_page_id],
                        )
                        .map_err(|e| e.to_string())?;
                        // Revision ledger (line B1): the
                        // forked entity's first state is its
                        // revision 1, sourced to this save.
                        seed_page_revision_baseline(&tx, &new_page_id, "editor_deck")
                            .map_err(|e| e.to_string())?;
                        final_refs.push(page.reference_id.clone());
                    } else {
                        // Modified in place: the entity keeps
                        // its identity and its recorded titles
                        // (the editor edits content, not the
                        // entity's metadata); content,
                        // fingerprints and the notes
                        // projection move together, exactly
                        // as `update_module_page_content`
                        // moves them.
                        update_page(&tx, &page.id, &hashes[i], &page.title, &page.description)
                            .map_err(|e| e.to_string())?;
                        set_page_content_full(
                            &tx,
                            &page.id,
                            &hashes[i],
                            &w.fingerprint,
                            &w.text_fp,
                            &w.loose_fp,
                        )
                        .map_err(|e| e.to_string())?;
                        set_page_notes_text(&tx, &page.id, &w.notes)
                            .map_err(|e| e.to_string())?;
                        record_page_revision_after_edit(&tx, &page.id, "editor_deck")
                            .map_err(|e| e.to_string())?;
                        final_refs.push(page.reference_id.clone());
                    }
                }
                None => {
                    let page = append_page_with_content_tx(
                        &tx,
                        version_id,
                        &language,
                        &hashes[i],
                        &w.fingerprint,
                        &w.text_fp,
                        &w.loose_fp,
                        &w.title,
                        &w.description,
                        &w.notes,
                    )
                    .map_err(|e| e.to_string())?;
                    final_refs.push(page.reference_id);
                }
            }
        }
        for (j, page) in current.iter().enumerate() {
            if !base_used[j] {
                guard_single_page_sources(&tx, Some(version_id), None, std::slice::from_ref(&page.reference_id))
                    .map_err(|e| e.to_string())?;
                tx.execute(
                    "DELETE FROM module_page_references WHERE id=?1",
                    rusqlite::params![page.reference_id],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        // Final order = the edited deck's order (the same
        // two-phase offset rewrite `reorder_pages` performs,
        // on this transaction).
        let offset = final_refs.len() as i64 + 1;
        tx.execute(
            "UPDATE module_page_references SET position=position+?2 WHERE group_id=?1",
            rusqlite::params![group.id, offset],
        )
        .map_err(|e| e.to_string())?;
        for (position, reference_id) in final_refs.iter().enumerate() {
            tx.execute(
                "UPDATE module_page_references SET position=?2 WHERE id=?1 AND group_id=?3",
                rusqlite::params![reference_id, position as i64, group.id],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        let pages = self.list_module_pages(version_id, &language)?;
        Ok(EditorDeckSaveOutcome {
            version_id: version_id.to_string(),
            language,
            page_count: pages.len(),
            kept,
            modified,
            added,
            removed,
            pages,
        })
    }

    /// Canonical page content, read entry: bytes come from the
    /// entity's canonical content record, and from nowhere else.
    /// An entity without a record has no readable content through
    /// this entry. Stock entities born through the retired legacy
    /// bridge kept their content in a legacy `pages` row under the
    /// same id and were served by a read fallback here; the bridge
    /// was demolished in phase 6 (line R13, ruling D8: the bridged
    /// stock is abandoned, not materialized), so no fallback
    /// remains. An edit through `update_module_page_content`
    /// gives such an entity a canonical record, after which it
    /// reads normally.
    pub fn get_module_page_content(&self, page_id: &str) -> Result<Option<Vec<u8>>, String> {
        match page_content_hash(&self.conn, page_id).map_err(|e| e.to_string())? {
            Some(hash) => Ok(Some(self.file_get(&hash)?)),
            None => Ok(None),
        }
    }

    /// The blob hash in a page entity's canonical content
    /// record — the one byte-source caliber every export /
    /// direct-show capture reads through (fix-forward audit:
    /// the entity row's own `content_hash` column is not
    /// that source and the two can diverge). None when the
    /// entity carries no content record; such a page has no
    /// readable content, exactly as `get_module_page_content`
    /// reports it.
    pub fn module_page_content_hash(
        &self,
        page_id: &str,
    ) -> Result<Option<String>, String> {
        page_content_hash(&self.conn, page_id).map_err(|e| e.to_string())
    }

    pub fn independent_version_copy(&mut self, source: &str, target: &str) -> Result<ModuleVersion,String> {
        super::versions::copy_version_mode(&mut self.conn, source, target, VersionKind::Draft, None, true).map_err(|e| e.to_string())
    }

    pub fn copy_module_version(&mut self, source_version_id: &str, target_module_id: &str, kind: VersionKind, number: Option<&str>) -> Result<ModuleVersion, String> {
        copy_version(&mut self.conn, source_version_id, target_module_id, kind, number).map_err(|e| e.to_string())
    }

    /// Republish an active formal version under a new
    /// formal number in the same module (ruling
    /// 2026-12-21, 历史版本右键「重新发布为新版本」):
    /// shared page entities, source version kept, exact
    /// caller-chosen number. See `republish_version`
    /// for the guards and the number caliber. An
    /// organization-cache version is read-only stock and
    /// refuses here like every other mutation door.
    pub fn republish_module_version(
        &mut self,
        source_version_id: &str,
        number: &str,
    ) -> Result<ModuleVersion, String> {
        self.ensure_version_not_org_cache(source_version_id, None)?;
        republish_version(&mut self.conn, source_version_id, number)
            .map_err(|e| e.to_string())
    }

    /// What a republish of this module would move:
    /// (follow-latest indexes, fixed indexes, associated
    /// showrooms of each) -- the confirm dialog's impact
    /// line. Caliber and its showroom approximation are
    /// stated on `module_reference_counts`.
    pub fn module_latest_reference_counts(
        &self,
        module_id: &str,
    ) -> Result<(i64, i64, i64, i64), String> {
        module_reference_counts(&self.conn, module_id)
            .map_err(|e| e.to_string())
    }

    /// Whole-module duplicate (line S3): every active version
    /// travels, page entities shared. See `duplicate_module`.
    pub fn duplicate_module(&mut self, source_module_id: &str, folder_id: Option<&str>) -> Result<Module, String> {
        duplicate_module(&mut self.conn, source_module_id, folder_id).map_err(|e| e.to_string())
    }

    pub fn transfer_module_versions(&mut self, target: &str, request: &VersionTransferBatch) -> Result<bool, String> {
        for id in &request.version_ids {
            self.ensure_version_not_org_cache(id, None)?;
        }
        transfer_versions(&mut self.conn, target, request).map_err(|e| e.to_string())
    }

    pub fn transfer_module_version(&mut self, version_id: &str, target_module_id: &str) -> Result<ModuleVersion, String> {
        self.ensure_version_not_org_cache(version_id, None)?;
        transfer_version(&mut self.conn, version_id, target_module_id).map_err(|e| e.to_string())
    }

    /// Index structure duplicate (line S3): every branch head's
    /// entries verbatim, references only. See `duplicate_index`.
    pub fn duplicate_module_index(&mut self, source_index_id: &str, folder_id: Option<&str>, author: &str) -> Result<ModuleIndex, String> {
        duplicate_index(&mut self.conn, source_index_id, folder_id, author).map_err(|e| e.to_string())
    }

    pub fn reorder_module_pages(
        &mut self,
        version_id: &str,
        language: &str,
        ordered_reference_ids: &[String],
    ) -> Result<(), String> {
        self.ensure_version_not_org_cache(version_id, Some(language))?;
        reorder_pages(&mut self.conn, version_id, language, ordered_reference_ids)
            .map_err(|e| e.to_string())
    }

    pub fn merge_module_versions(
        &mut self,
        request: &VersionMergeRequest,
    ) -> Result<VersionMergeOutcome, String> {
        // Subject cache is gated in core per bound language
        // (D15); consumed versions stay blanket-refused here.
        for consumed in &request.consumed_version_ids {
            self.ensure_version_not_org_cache(consumed, None)?;
        }
        merge_versions(&mut self.conn, request).map_err(|e| e.to_string())
    }

    pub fn merge_module(
        &mut self,
        request: &ModuleMergeRequest,
    ) -> Result<ModuleMergeOutcome, String> {
        if !self.list_org_cache_versions(&request.source_module_id)?.is_empty() {
            return Err(crate::store_org_cache::ORG_CACHE_READONLY.to_string());
        }
        merge_modules(&mut self.conn, request).map_err(|e| e.to_string())
    }

    /// Read-only simple-bind probe (line YO): the #30 drop's
    /// eligibility check — writes nothing.
    pub fn paste_cut_module(&mut self, request: &ModulePasteRequest) -> Result<ModulePasteOutcome, String> {
        if !self.list_org_cache_versions(&request.source_module_id)?.is_empty() {
            return Err(crate::store_org_cache::ORG_CACHE_READONLY.to_string());
        }
        paste_cut_module(&mut self.conn, request).map_err(|e| e.to_string())
    }

    pub fn module_merge_preview(&self, source: &str, target: &str) -> Result<serde_json::Value, String> {
        self.merge_preview_rows(source, target, None)
    }

    /// The simple-bind result preview: the source formal is
    /// consumed into the anchor, so the remaining cards
    /// re-seat without it — a different order/numbering
    /// than the plain all-versions merge preview.
    pub fn module_simple_bind_preview(&self, source: &str, target: &str) -> Result<serde_json::Value, String> {
        let probe = self.simple_bind_check(source, target)?;
        let exclude = probe.source_formal_version_id.as_deref();
        self.merge_preview_rows(source, target, exclude)
    }

    fn merge_preview_rows(&self, source: &str, target: &str, exclude: Option<&str>) -> Result<serde_json::Value, String> {
        let (before, after) = numbering::merge_plan_excluding(&self.conn, target, source, exclude)
            .map_err(|e| e.to_string())?;
        let incoming: std::collections::HashSet<_> = self.list_module_versions(source)?
            .into_iter().map(|v| v.id).collect();
        Ok(serde_json::Value::Array(before.into_iter().zip(after).map(|((id, old), (_, new))| {
            serde_json::json!({"id": id, "incoming": incoming.contains(&id), "old": old, "new": new})
        }).collect()))
    }

    /// Whether the number-undo seat can fire right now
    /// (snapshot present and the wall still matches it).
    pub fn module_number_undo_available(&self, module: &str) -> Result<bool, String> {
        numbering::undo_available(&self.conn, module).map_err(|e| e.to_string())
    }

    pub fn simple_bind_check(
        &self,
        source_module_id: &str,
        target_module_id: &str,
    ) -> Result<SimpleBindProbe, String> {
        simple_bind_probe(&self.conn, source_module_id, target_module_id).map_err(|e| e.to_string())
    }

    pub fn merge_module_simple_bind(
        &mut self,
        request: &ModuleMergeRequest,
    ) -> Result<SimpleBindOutcome, String> {
        if !self.list_org_cache_versions(&request.source_module_id)?.is_empty() {
            return Err(crate::store_org_cache::ORG_CACHE_READONLY.to_string());
        }
        merge_modules_simple_bind(&mut self.conn, request).map_err(|e| e.to_string())
    }
    pub fn create_module_index(&mut self, name: &str) -> Result<String, String> {
        create_index(&mut self.conn, name).map_err(|e| e.to_string())
    }

    pub fn create_module_index_in_group(&mut self, name: &str, group_id: &str, folder_id: &str) -> Result<ModuleIndex, String> {
        create_index_in_group(&mut self.conn, name, group_id, folder_id).map_err(|e| e.to_string())
    }

    pub fn get_module_index(&self, index_id: &str) -> Result<Option<ModuleIndex>, String> {
        get_index(&self.conn, index_id).map_err(|e| e.to_string())
    }

    pub fn list_module_indexes(&self) -> Result<Vec<ModuleIndex>, String> {
        list_indexes(&self.conn).map_err(|e| e.to_string())
    }

    /// Append one canonical export to the index's ledger
    /// (line YQ): called by the export seat only after the
    /// file has actually been written.
    pub fn record_module_index_export(
        &self,
        index_id: &str,
        kind: &str,
        file_name: &str,
        byte_count: i64,
    ) -> Result<ModuleIndexExport, String> {
        record_index_export(&self.conn, index_id, kind, file_name, byte_count)
            .map_err(|e| e.to_string())
    }

    /// Store the version list captured during assembly, even when rendering
    /// finishes after a branch switch. Old records have no snapshot.
    pub fn record_index_export_snapshot(
        &mut self,
        index_id: &str,
        kind: &str,
        file_name: &str,
        byte_count: i64,
        snapshot: &serde_json::Value,
    ) -> Result<ModuleIndexExport, String> {
        // D14: snapshots are bounded, structured data, never
        // an arbitrary blob: object/array shape, 1 MiB cap,
        // and an embedded index identity must be this index.
        let encoded = snapshot.to_string();
        if encoded.len() > 1024 * 1024 {
            return Err("导出快照过大，未记录".to_string());
        }
        match snapshot {
            serde_json::Value::Object(map) => {
                if let Some(owner) = map.get("index_id").and_then(|v| v.as_str()) {
                    if owner != index_id {
                        return Err("导出快照与索引不一致，未记录".to_string());
                    }
                }
                for key in ["version_ids", "versions", "entries"] {
                    if let Some(list) = map.get(key) {
                        let list = list.as_array()
                            .ok_or_else(|| "导出快照结构无效，未记录".to_string())?;
                        if list.len() > 10_000 {
                            return Err("导出快照过大，未记录".to_string());
                        }
                    }
                }
            }
            serde_json::Value::Array(list) if list.len() <= 10_000 => {}
            _ => return Err("导出快照结构无效，未记录".to_string()),
        }
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS module_index_export_snapshots (
                export_id TEXT PRIMARY KEY REFERENCES module_index_exports(id) ON DELETE CASCADE,
                snapshot_json TEXT NOT NULL
            );",
        ).map_err(|e| e.to_string())?;
        let row = record_index_export(&tx, index_id, kind, file_name, byte_count)
            .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO module_index_export_snapshots(export_id,snapshot_json) VALUES(?1,?2)",
            rusqlite::params![row.id, snapshot.to_string()],
        ).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(row)
    }

    pub fn index_export_snapshots(
        &self,
        index_id: &str,
    ) -> Result<std::collections::HashMap<String, serde_json::Value>, String> {
        let mut snapshots = std::collections::HashMap::new();
        let exists: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table'
                AND name='module_index_export_snapshots')",
            [], |r| r.get(0),
        ).map_err(|e| e.to_string())?;
        if exists {
            let mut stmt = self.conn.prepare(
                "SELECT s.export_id,s.snapshot_json FROM module_index_export_snapshots s
                 JOIN module_index_exports e ON e.id=s.export_id WHERE e.index_id=?1",
            ).map_err(|e| e.to_string())?;
            let rows = stmt.query_map([index_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            }).map_err(|e| e.to_string())?;
            for row in rows {
                let (id, data) = row.map_err(|e| e.to_string())?;
                if let Ok(snapshot) = serde_json::from_str(&data) {
                    snapshots.insert(id, snapshot);
                }
            }
        }
        Ok(snapshots)
    }

    pub fn list_module_index_exports(
        &self,
        index_id: &str,
    ) -> Result<Vec<ModuleIndexExport>, String> {
        list_index_exports(&self.conn, index_id).map_err(|e| e.to_string())
    }

    /// Create a lightweight assembly (line ZC) from page
    /// entities in the given order.
    pub fn create_module_assembly(
        &mut self,
        name: &str,
        page_ids: &[String],
    ) -> Result<ModuleAssembly, String> {
        create_assembly(&mut self.conn, name, page_ids).map_err(|e| e.to_string())
    }

    pub fn list_module_assemblies(&self) -> Result<Vec<ModuleAssembly>, String> {
        list_assemblies(&self.conn).map_err(|e| e.to_string())
    }

    pub fn get_module_assembly(
        &self,
        assembly_id: &str,
    ) -> Result<Option<ModuleAssemblyDetail>, String> {
        get_assembly(&self.conn, assembly_id).map_err(|e| e.to_string())
    }

    pub fn rename_module_version(
        &self,
        version_id: &str,
        name: &str,
    ) -> Result<ModuleVersion, String> {
        rename_version(&self.conn, version_id, name).map_err(|e| e.to_string())
    }

    pub fn rename_module_assembly(
        &self,
        assembly_id: &str,
        name: &str,
    ) -> Result<ModuleAssembly, String> {
        rename_assembly(&self.conn, assembly_id, name).map_err(|e| e.to_string())
    }

    pub fn reorder_module_assembly(
        &mut self,
        assembly_id: &str,
        ordered_page_ids: &[String],
    ) -> Result<ModuleAssemblyDetail, String> {
        reorder_assembly(&mut self.conn, assembly_id, ordered_page_ids)
            .map_err(|e| e.to_string())
    }

    pub fn delete_module_assembly(&self, assembly_id: &str) -> Result<(), String> {
        delete_assembly(&self.conn, assembly_id).map_err(|e| e.to_string())
    }

    /// The assembly as one deck (line ZC): each reference's
    /// page package in reference order through the standing
    /// assembly engine — the same material caliber the
    /// canonical export seats spend (one single-page package
    /// per page, notes riding each page's own package). A
    /// reference whose content is gone fails the whole
    /// export, as an unresolvable entry fails an index
    /// materialization.
    pub fn module_assembly_deck_bytes(&self, assembly_id: &str) -> Result<Vec<u8>, String> {
        let detail = self
            .get_module_assembly(assembly_id)?
            .ok_or_else(|| "拼装不存在".to_string())?;
        if detail.pages.is_empty() {
            return Err("拼装里没有页面".to_string());
        }
        let mut pkgs = Vec::with_capacity(detail.pages.len());
        for page in &detail.pages {
            let bytes = self
                .get_module_page_content(&page.page_id)?
                .ok_or_else(|| format!("页面内容不存在：{}", page.page_id))?;
            pkgs.push(crate::pptx::Package::load(&bytes).map_err(|e| e.to_string())?);
        }
        let assembled = crate::assemble::assemble(&pkgs).map_err(|e| e.to_string())?;
        assembled.to_bytes().map_err(|e| e.to_string())
    }

    /// The index's lineage in both directions (line YQ).
    pub fn module_index_lineage(
        &self,
        index_id: &str,
    ) -> Result<ModuleIndexLineage, String> {
        index_lineage(&self.conn, index_id).map_err(|e| e.to_string())
    }

    /// Record that `index_id` was derived from another
    /// index of this library (line YW: the create-from-
    /// template finish writes kind "template" through
    /// here; the frozen-copy landing writes its own kind
    /// inside its landing transaction). The source's name
    /// is recorded verbatim, so the provenance survives
    /// the source's rename or deletion.
    pub fn record_module_index_lineage(
        &self,
        index_id: &str,
        source_index_id: &str,
        source_index_name: &str,
        kind: &str,
    ) -> Result<(), String> {
        record_index_lineage(
            &self.conn,
            index_id,
            source_index_id,
            source_index_name,
            kind,
        )
        .map_err(|e| e.to_string())
    }

    /// The canonical search (line VL): modules, indexes
    /// and page entities of the canonical model as
    /// first-class hits. The base-language order is the
    /// persisted one — the same store the settings card
    /// writes — and only resolves module covers.
    pub fn search_module_model(
        &self,
        query: &str,
        requested_language: &str,
    ) -> Result<Vec<ModuleSearchHit>, String> {
        let order = self.base_lang_order();
        search_module_model(&self.conn, query, requested_language, &order)
            .map_err(|e| e.to_string())
    }

    pub fn update_module_index(&self, index_id: &str, name: &str, folder_id: &str, note: &str) -> Result<(), String> {
        update_index(&self.conn, index_id, name, folder_id, note).map_err(|e| e.to_string())
    }

    pub fn reseat_module_indexes(&mut self, ordered_ids: &[String]) -> Result<(), String> {
        reseat_indexes(&mut self.conn, ordered_ids).map_err(|e| e.to_string())
    }

    /// Delete an index into the recycle bin (user ruling
    /// 2026-12-21): the reference guard runs whole first;
    /// the index row, history and pin board stay until
    /// `purge_module_index`.
    pub fn delete_module_index(&mut self, index_id: &str) -> Result<(), String> {
        delete_index(&mut self.conn, index_id).map_err(|e| e.to_string())
    }

    /// The indexes currently in the recycle bin, most
    /// recently binned first (the bin's 索引 folder).
    pub fn list_trashed_module_indexes(&self) -> Result<Vec<TrashedModuleIndex>, String> {
        list_trashed_indexes(&self.conn).map_err(|e| e.to_string())
    }

    /// Restore a binned index exactly as it left.
    pub fn restore_module_index(&mut self, index_id: &str) -> Result<(), String> {
        restore_index(&mut self.conn, index_id).map_err(|e| e.to_string())
    }

    /// Purge a binned index for good (physical cascade,
    /// reference guard re-checked).
    pub fn purge_module_index(&mut self, index_id: &str) -> Result<(), String> {
        purge_index(&mut self.conn, index_id).map_err(|e| e.to_string())
    }


    pub fn update_module_record(&self, module_id: &str, name: &str, description: &str) -> Result<(), String> {
        update_module(&self.conn, module_id, name, description).map_err(|e| e.to_string())
    }

    pub fn update_module_folder(&self, module_id: &str, folder_id: &str) -> Result<(), String> {
        set_module_folder(&self.conn, module_id, folder_id).map_err(|e| e.to_string())
    }

    pub fn reseat_modules(&self, ids: &[String], before_id: Option<&str>) -> Result<(), String> {
        reseat_modules(&self.conn, ids, before_id).map_err(|e| e.to_string())
    }

    /// Return only an active version. Consumed identities are historical
    /// aliases and must not be exposed as editable module versions.
    pub fn get_module_version(&self, version_id: &str) -> Result<Option<ModuleVersion>, String> {
        let resolved = resolve_version_id(&self.conn, version_id).map_err(|e| e.to_string())?;
        if resolved != version_id {
            return Ok(None);
        }
        get_version(&self.conn, version_id).map_err(|e| e.to_string())
    }

    pub fn get_resolved_module_version(&self, version_id: &str) -> Result<Option<ModuleVersion>, String> {
        get_resolved_version(&self.conn, version_id).map_err(|e| e.to_string())
    }

    pub fn list_module_pages(&self, version_id: &str, language: &str) -> Result<Vec<Page>, String> {
        list_pages(&self.conn, version_id, language).map_err(|e| e.to_string())
    }

    pub fn list_module_languages(&self, version_id: &str) -> Result<Vec<LanguageContent>, String> {
        list_languages(&self.conn, version_id).map_err(|e| e.to_string())
    }

    /// Declare `target_page_id` a translation of
    /// `source_page_id` (line C, optional cross-language
    /// association; see `translation_links`). Idempotent
    /// per pair; language resolution never reads links.
    pub fn link_module_page_translation(
        &self,
        source_page_id: &str,
        target_page_id: &str,
    ) -> Result<PageTranslationLink, String> {
        link_page_translation(&self.conn, source_page_id, target_page_id)
            .map_err(|e| e.to_string())
    }

    /// Remove one declared translation association by id.
    pub fn unlink_module_page_translation(&self, link_id: &str) -> Result<bool, String> {
        unlink_page_translation(&self.conn, link_id).map_err(|e| e.to_string())
    }

    /// Every translation link touching one page, both
    /// directions, stale state derived at read time.
    pub fn list_module_page_translation_links(
        &self,
        page_id: &str,
    ) -> Result<Vec<PageTranslationLink>, String> {
        list_page_translation_links(&self.conn, page_id).map_err(|e| e.to_string())
    }

    /// Review one link: re-stamp it to the source's
    /// current content, clearing the target's stale mark.
    pub fn review_module_page_translation_link(
        &self,
        link_id: &str,
    ) -> Result<Option<PageTranslationLink>, String> {
        review_translation_link(&self.conn, link_id).map_err(|e| e.to_string())
    }

    /// Review every incoming link of one page at once
    /// (the page card's mark-reviewed seat).
    pub fn review_module_page_translation_links(
        &self,
        target_page_id: &str,
    ) -> Result<usize, String> {
        review_page_translation_links(&self.conn, target_page_id).map_err(|e| e.to_string())
    }

    /// Per-page (link count, stale) facts for a page-wall
    /// read; unlinked pages are absent from the map.
    pub fn module_page_translation_facts(
        &self,
        page_ids: &[String],
    ) -> Result<std::collections::HashMap<String, (i64, bool)>, String> {
        page_translation_facts(&self.conn, page_ids).map_err(|e| e.to_string())
    }

    /// One page entity's plain text for cross-language
    /// checks: the slide's visible text plus its speaker
    /// notes (讲稿 numbers count too). `None` when the
    /// entity or its content bytes do not stand; a package
    /// that does not parse reads as its notes alone, never
    /// as a fabricated slide text.
    pub fn module_page_plain_text(&self, page_id: &str) -> Result<Option<String>, String> {
        let Some(bytes) = self.get_module_page_content(page_id)? else {
            return Ok(None);
        };
        let mut text = String::new();
        if let Ok(pkg) = crate::pptx::Package::load(&bytes) {
            if let Ok(slides) = crate::pptx::slides(&pkg) {
                if let Some(first) = slides.first() {
                    if let Ok(xml) = pkg.get_text(&first.part) {
                        text = crate::text::slide_full_text(&xml);
                    }
                }
            }
        }
        if let Some(notes) = self.get_module_page_notes_text(page_id)? {
            if !notes.trim().is_empty() {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&notes);
            }
        }
        Ok(Some(text))
    }

    /// Numeric consistency of one declared translation
    /// link (line C): model / price / power / dimension /
    /// voltage / date / quantity facts of the source page
    /// against its translation, report-only — neither page
    /// is edited, and the link's stale state is untouched
    /// (checking numbers is not the review that clears
    /// 待更新). `None` when the link does not stand.
    pub fn check_module_page_translation_numbers(
        &self,
        link_id: &str,
    ) -> Result<Option<(PageTranslationLink, crate::numcheck::NumCheckReport)>, String> {
        let Some(link) =
            translation_link_by_id(&self.conn, link_id).map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        let source_text = self
            .module_page_plain_text(&link.source_page_id)?
            .unwrap_or_default();
        let target_text = self
            .module_page_plain_text(&link.target_page_id)?
            .unwrap_or_default();
        let report = crate::numcheck::compare_texts(&source_text, &target_text);
        Ok(Some((link, report)))
    }

    /// Every language present as canonical content (see
    /// `list_content_languages`): the settings base card's
    /// not-yet-ranked source. A read failure reads as no
    /// content languages — the card simply shows no
    /// not-yet-ranked section.
    pub fn module_content_languages(&self) -> Vec<String> {
        list_content_languages(&self.conn).unwrap_or_default()
    }

    pub fn resolve_module_language(
        &self,
        version_id: &str,
        requested_language: &str,
        base_languages: &[String],
    ) -> Result<Option<LanguageContent>, String> {
        resolve_language(&self.conn, version_id, requested_language, base_languages)
            .map_err(|e| e.to_string())
    }

    /// Unified display-language resolution for canonical page reads
    /// (handover §3.3): the requested language wins when the version
    /// has it; otherwise the global base-language order is walked in
    /// order — the caller's explicit `base_languages` when supplied,
    /// else the persisted `base_languages` setting (the same store
    /// the settings card writes, read through `base_lang_order`, so
    /// the canonical model and the settings UI share one ranking).
    /// Only when neither yields a language the version actually has
    /// is the result None (missing). Read-only: resolution never
    /// creates language content or page groups.
    pub fn resolve_module_language_with_fallback(
        &self,
        version_id: &str,
        requested_language: &str,
        base_languages: Option<&[String]>,
    ) -> Result<Option<LanguageContent>, String> {
        match base_languages {
            Some(order) => {
                self.resolve_module_language(version_id, requested_language, order)
            }
            None => {
                let order = self.base_lang_order();
                self.resolve_module_language(version_id, requested_language, &order)
            }
        }
    }

    pub fn ensure_module_language(&self, version_id: &str, language: &str) -> Result<(LanguageContent, PageGroup), String> {
        ensure_language_group(&self.conn, version_id, language).map_err(|e| e.to_string())
    }

    pub fn get_module_version_for_page(&self, page_id: &str) -> Result<Option<ModuleVersion>, String> {
        get_module_version_for_page(&self.conn, page_id).map_err(|e| e.to_string())
    }
    pub fn get_module_versions_for_page(&self, page_id: &str) -> Result<Vec<ModuleVersion>, String> {
        get_module_versions_for_page(&self.conn, page_id).map_err(|e| e.to_string())
    }
    pub fn get_module_version_for_page_reference(&self, reference_id: &str) -> Result<Option<ModuleVersion>, String> {
        get_module_version_for_reference(&self.conn, reference_id).map_err(|e| e.to_string())
    }

    pub fn update_module_page(
        &self,
        page_id: &str,
        content_hash: &str,
        title: &str,
        description: &str,
    ) -> Result<(), String> {
        self.ensure_page_not_org_cache(page_id)?;
        // Metadata edit entry (fingerprint freshness, line
        // P5-1): the caller asserts the entity's content
        // pointer without sending bytes. When the entity owns
        // a canonical content record, the asserted hash must
        // be the record's own -- anything else would fork the
        // entity row from its content record (their hashes
        // would diverge with no fingerprint able to say which
        // is current). Moving the pointer at new bytes is the
        // content-edit chain's job (update_module_page_content),
        // never this entry's. Entities without a record
        // (record-less stock) carry no second hash to
        // diverge from and pass unchecked.
        if let Some(recorded) = page_content_hash(&self.conn, page_id).map_err(|e| e.to_string())? {
            if recorded != content_hash {
                return Err(
                    "内容哈希与页面现有内容记录不一致：更换内容请走内容编辑入口".to_string(),
                );
            }
        }
        // Revision ledger (line B1): a metadata edit is a
        // content state too — baseline before, record after.
        ensure_page_revision_baseline(&self.conn, page_id).map_err(|e| e.to_string())?;
        update_page(&self.conn, page_id, content_hash, title, description)
            .map_err(|e| e.to_string())?;
        record_page_revision_after_edit(&self.conn, page_id, "metadata")
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_module_page_reference(&mut self, reference_id: &str) -> Result<(), String> {
        self.ensure_reference_not_org_cache(reference_id)?;
        delete_page(&mut self.conn, reference_id).map_err(|e| e.to_string())
    }

    /// Capture one page reference (identity, group, position and
    /// entity fields) for operation accounting / undo snapshots.
    pub fn snapshot_module_page_reference(&self,reference_id:&str)->Result<Option<PageReferenceSnapshot>,String>{
        snapshot_page_reference(&self.conn,reference_id).map_err(|e|e.to_string())
    }

    /// The (version, language group, position) address one
    /// page reference stands at; None when it no longer
    /// exists (see `page_reference_address`).
    pub fn page_reference_address(
        &self,
        reference_id: &str,
    ) -> Result<Option<(String, String, i64)>, String> {
        page_reference_address(&self.conn, reference_id).map_err(|e| e.to_string())
    }

    /// Restore page references captured earlier, with their original
    /// IDs, groups and positions, in one transaction (history
    /// undo/redo primitive). See `restore_page_references`.
    pub fn restore_module_page_references(&mut self,snapshots:&[PageReferenceSnapshot])->Result<(),String>{
        for snapshot in snapshots {
            self.ensure_group_not_org_cache(&snapshot.group_id)?;
            // Undo past the byte grace: the entity may be
            // resurrectable from the snapshot while its
            // content blob is already reclaimed. Fail
            // explicitly instead of reviving a hollow page
            // that only errors when opened. A snapshot
            // whose entity still stands needs no blob
            // check — its row marks the hash.
            let entity_stands: bool = self.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM module_pages WHERE id=?1)",
                rusqlite::params![snapshot.page_id], |r| r.get(0),
            ).map_err(|e| e.to_string())?;
            // The content package may live as a PPTX
            // recipe (parts, no whole-file blob) rather
            // than a standalone blob; either standing
            // form counts as recoverable.
            let recipe_stands: bool = self.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM pptx_file_recipes WHERE file_hash=?1)",
                rusqlite::params![snapshot.content_hash], |r| r.get(0),
            ).map_err(|e| e.to_string())?;
            if !entity_stands
                && !snapshot.content_hash.is_empty()
                && !recipe_stands
                && !self.blob().exists(&snapshot.content_hash)?
            {
                return Err(format!(
                    "撤销失败：页面「{}」的内容已在无引用宽限期后被回收，无法恢复",
                    snapshot.title
                ));
            }
        }
        restore_page_references(&mut self.conn,snapshots).map_err(|e|e.to_string())
    }

    pub fn delete_module_language(&mut self, version_id: &str, language: &str) -> Result<(), String> {
        self.ensure_version_not_org_cache(version_id, Some(language))?;
        delete_language(&mut self.conn, version_id, language).map_err(|e| e.to_string())
    }

    /// Revise the language of a module's only page group
    /// (user ruling 2026-12-06 23:35). See `revise_language`.
    pub fn revise_module_language(
        &mut self,
        version_id: &str,
        new_language: &str,
    ) -> Result<LanguageContent, String> {
        self.ensure_version_not_org_cache(version_id, None)?;
        revise_language(&mut self.conn, version_id, new_language).map_err(|e| e.to_string())
    }



    pub fn delete_module_version(&mut self, version_id: &str) -> Result<(), String> {
        delete_version(&mut self.conn, version_id).map_err(|e| e.to_string())
    }

    /// Move selected versions into the recycle bin atomically after
    /// validating all invariants (deletion is a state change, not
    /// physical removal).
    pub fn delete_module_versions(&mut self, version_ids: &[String]) -> Result<(), String> {
        delete_versions(&mut self.conn, version_ids).map_err(|e| e.to_string())
    }

    pub fn list_trashed_module_versions(&self, module_id: &str) -> Result<Vec<ModuleVersion>, String> {
        list_trashed_versions(&self.conn, module_id).map_err(|e| e.to_string())
    }

    pub fn restore_module_version(&mut self, version_id: &str) -> Result<VersionRestoreOutcome, String> {
        restore_version(&mut self.conn, version_id).map_err(|e| e.to_string())
    }

    pub fn purge_module_version(&mut self, version_id: &str) -> Result<(), String> {
        purge_version(&mut self.conn, version_id).map_err(|e| e.to_string())?;
        self.forget_org_cache_version(version_id)
    }

    pub fn purge_module_versions(&mut self, version_ids: &[String]) -> Result<(), String> {
        purge_versions(&mut self.conn, version_ids).map_err(|e| e.to_string())?;
        for version_id in version_ids {
            self.forget_org_cache_version(version_id)?;
        }
        Ok(())
    }

    /// Move a whole module into the recycle bin atomically:
    /// every active version goes into the version bin under
    /// one batch stamp, exempt from the last-formal-version
    /// invariant that constrains version deletion inside a
    /// living module (line XT-1, gap G5). See `delete_module`.
    pub fn delete_module_record(&mut self, module_id: &str) -> Result<(), String> {
        delete_module(&mut self.conn, module_id).map_err(|e| e.to_string())
    }

    /// List the modules currently in the recycle bin, most
    /// recently trashed first.
    pub fn list_trashed_module_records(&self) -> Result<Vec<TrashedModule>, String> {
        list_trashed_modules(&self.conn).map_err(|e| e.to_string())
    }

    /// Restore a whole module from the recycle bin: exactly
    /// the versions its trash batch carried in come back.
    pub fn restore_module_record(&mut self, module_id: &str) -> Result<ModuleRestoreOutcome, String> {
        restore_module(&mut self.conn, module_id).map_err(|e| e.to_string())
    }

    /// Permanently remove a module in the recycle bin, with
    /// all its versions, groups and references; page entities
    /// left without any reference anywhere are collected.
    pub fn purge_module_record(&mut self, module_id: &str) -> Result<(), String> {
        purge_module(&mut self.conn, module_id).map_err(|e| e.to_string())
    }

    /// Build new modules out of existing page references
    /// (line XT-2, gaps G1/G2): PerPage builds one
    /// single-page module per reference, Group builds one
    /// module holding every selected page in its own source
    /// language's group. Built versions follow their source
    /// versions' kind. See `create_modules_from_refs`.
    pub fn create_modules_from_refs(
        &mut self,
        reference_ids: &[String],
        mode: RefsModuleMode,
        group_id: &str,
        folder_id: &str,
    ) -> Result<CreateModulesFromRefsOutcome, String> {
        create_modules_from_refs(&mut self.conn, reference_ids, mode, group_id, folder_id)
            .map_err(|e| e.to_string())
    }

    /// Combine whole modules into one new module, sources
    /// preserved (line XT-2, gap G3). See
    /// `combine_modules_into_new` — the opposite of
    /// `merge_modules`, never a substitute for it.
    pub fn combine_modules_into_new(
        &mut self,
        source_module_ids: &[String],
    ) -> Result<CombineModulesOutcome, String> {
        combine_modules_into_new(&mut self.conn, source_module_ids).map_err(|e| e.to_string())
    }

    /// Storage-layer orphan reclamation (page reference spec §2.6):
    /// collect page entities that no longer have any reference
    /// anywhere. Reference deletion itself never collects entities.
    /// Explicit entry, immediate; automatic reclamation with the
    /// 30-second grace is `sweep_orphaned_module_pages_at`.
    pub fn collect_orphaned_module_pages(&mut self) -> Result<usize, String> {
        collect_orphaned_pages(&mut self.conn).map_err(|e| e.to_string())
    }

    /// Automatic orphan-page sweep at an explicit clock
    /// (ruling 2026-12-21): delete page entities that have
    /// stood unreferenced for `ORPHAN_PAGE_GRACE_MS`
    /// (30 seconds), stamp newly observed orphans, rescue
    /// re-referenced candidates. `Store::open` runs one
    /// pass; while the app stays open the client patrol
    /// calls this periodically — deletion lands at the
    /// first sweep at or after orphaned_since + 30s, so
    /// the patrol interval adds directly to the grace.
    pub fn sweep_orphaned_module_pages_at(
        &mut self,
        now: i64,
    ) -> Result<OrphanPageGcReport, String> {
        sweep_orphaned_pages_at(&mut self.conn, now).map_err(|e| e.to_string())
    }

    /// The modules a manual page merge touches: every module
    /// with a version referencing the winner or the loser
    /// (design V2 §2.3). The server route checks publish on
    /// each of these before calling `merge_module_pages`; the
    /// local dispatch is the operator's own library and calls
    /// the merge directly (main-chat amendment note 2 on V2
    /// §2.3: one decision logic, permission evaluated where
    /// an identity exists).
    pub fn page_merge_affected_module_ids(&self, winner_id: &str, loser_id: &str) -> Result<Vec<String>, String> {
        page_merge_affected_module_ids(&self.conn, winner_id, loser_id).map_err(|e| e.to_string())
    }

    /// Manually merge one page entity into another (design V2
    /// §2): references repoint, a merge record is written,
    /// the loser entity is kept. See `merge_pages`.
    pub fn merge_module_pages(&mut self, winner_id: &str, loser_id: &str, author: &str) -> Result<PageMergeOutcome, String> {
        let order = self.base_lang_order();
        merge_pages(&mut self.conn, winner_id, loser_id, author, &order).map_err(|e| e.to_string())
    }

    /// Undo one recorded page merge (design V2 §2.5). See
    /// `unmerge_pages`.
    pub fn unmerge_module_pages(&mut self, merge_id: &str) -> Result<PageUnmergeOutcome, String> {
        unmerge_pages(&mut self.conn, merge_id).map_err(|e| e.to_string())
    }

    /// Read one recorded page merge by its record ID.
    pub fn get_module_page_merge(&self, merge_id: &str) -> Result<Option<PageMergeRecord>, String> {
        get_page_merge(&self.conn, merge_id).map_err(|e| e.to_string())
    }

    /// The canonical page-merge confirmation's data for two
    /// page entities (line VI): both sides resolved through
    /// the merge chain, the recommended winner, and the
    /// published-pin verdict. See `module_page_merge_preview`.
    pub fn module_page_merge_preview(
        &self,
        a_id: &str,
        b_id: &str,
    ) -> Result<ModulePageMergePreview, String> {
        let order = self.base_lang_order();
        module_page_merge_preview(&self.conn, a_id, b_id, &order).map_err(|e| e.to_string())
    }

    /// Suspected same-page pairs over canonical page
    /// entities (line VI): different content fingerprints
    /// sharing a loose signal. Hint only. See
    /// `suspected_module_page_pairs`.
    pub fn suspected_module_page_pairs(&self) -> Result<Vec<ModuleSuspectedPair>, String> {
        suspected_module_page_pairs(&self.conn).map_err(|e| e.to_string())
    }

    /// Confirm one smart group (B/C line C): the human's
    /// per-group confirmation builds standard references
    /// through the existing page-merge path. Opening the
    /// session and rejecting groups are in-memory only
    /// (`SmartConfirmSession`), so nothing changes before
    /// this is called. See `smart_confirm`.
    pub fn confirm_smart_group(
        &mut self,
        session: &mut SmartConfirmSession,
        group_id: &str,
        author: &str,
    ) -> Result<SmartConfirmOutcome, String> {
        let order = self.base_lang_order();
        session
            .confirm(&mut self.conn, group_id, author, &order)
            .map_err(|e| e.to_string())
    }

    /// Confirm one smart group onto a member the human
    /// picked as the standard page instead of the
    /// recommended one. See `confirm_smart_group`.
    pub fn confirm_smart_group_as(
        &mut self,
        session: &mut SmartConfirmSession,
        group_id: &str,
        standard_page_id: &str,
        author: &str,
    ) -> Result<SmartConfirmOutcome, String> {
        let order = self.base_lang_order();
        session
            .confirm_as(&mut self.conn, group_id, standard_page_id, author, &order)
            .map_err(|e| e.to_string())
    }

    /// Undo one confirmed smart group through the existing
    /// unmerge path (recorded references restored, later
    /// repoints refuse the whole undo, standard-page edits
    /// spared). See `SmartConfirmSession::undo`.
    pub fn undo_smart_group(
        &mut self,
        session: &mut SmartConfirmSession,
        group_id: &str,
    ) -> Result<SmartConfirmUndoOutcome, String> {
        session.undo(&mut self.conn, group_id).map_err(|e| e.to_string())
    }

    /// The smart-organize report (line C): four read-only
    /// groupings over live page entities — exact twins,
    /// numbers-only variants, loose-signal similars and
    /// same-module candidates. `scope_module_ids` empty
    /// reads the whole library; non-empty keeps only groups
    /// touching the scope (the after-import seat). Hint
    /// only: confirming a group is a separate human flow,
    /// nothing here writes. See `organize_report`.
    pub fn organize_report(
        &self,
        scope_module_ids: &[String],
    ) -> Result<OrganizeReport, String> {
        organize_report(&self.conn, scope_module_ids).map_err(|e| e.to_string())
    }

    pub fn create_module_index_branch(
        &self,
        index_id: &str,
        branch: &str,
        from_branch: Option<&str>,
    ) -> Result<(), String> {
        create_index_branch(&self.conn, index_id, branch, from_branch).map_err(|e| e.to_string())
    }

    pub fn fork_module_index_commit(&self, index_id: &str, branch: &str, commit_id: &str) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let source = self.get_module_index_commit(commit_id)?
            .filter(|c| c.index_id == index_id)
            .ok_or_else(|| "起点提交不存在或不属于此索引".to_string())?;
        create_index_branch(&tx, index_id, branch, None).map_err(|e| e.to_string())?;
        tx.execute("UPDATE module_index_branches SET head_commit_id=?1 WHERE index_id=?2 AND name=?3",
            rusqlite::params![source.id,index_id,branch.trim()]).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn read_module_index_entries(&self, commit_id: &str) -> Result<Vec<ModuleIndexEntry>, String> {
        read_index_entries(&self.conn, commit_id).map_err(|e| e.to_string())
    }

    pub fn read_module_index_entries_resolved(&self, commit_id: &str) -> Result<Vec<ModuleIndexEntry>, String> {
        self.read_module_index_entries_resolved_for_language(commit_id, None)
    }

    /// Resolved index read for one display language (ruling
    /// 2026-12-06 00:09): follow-latest entries pick the latest
    /// formal version per language, falling back through the
    /// persisted global base-language order — `base_lang_order`, the
    /// same setting the settings card writes and the unified page
    /// read (`resolve_module_language_with_fallback`) reads.
    pub fn read_module_index_entries_resolved_for_language(
        &self,
        commit_id: &str,
        requested_language: Option<&str>,
    ) -> Result<Vec<ModuleIndexEntry>, String> {
        let order = self.base_lang_order();
        read_index_entries_resolved_for_language(&self.conn, commit_id, requested_language, &order)
            .map_err(|e| e.to_string())
    }

    /// Strategy-honouring entry read for one presenting face
    /// （演示 / 产品引用 / 分享， line B2c); see
    /// `read_index_entries_resolved_for_surface`. The working
    /// face keeps `read_module_index_entries_resolved_for_language`.
    pub fn read_module_index_entries_resolved_for_surface(
        &self,
        index_id: &str,
        commit_id: &str,
        surface: StrategySurface,
        requested_language: Option<&str>,
    ) -> Result<Vec<ModuleIndexEntry>, String> {
        let order = self.base_lang_order();
        read_index_entries_resolved_for_surface(
            &self.conn,
            index_id,
            commit_id,
            surface,
            requested_language,
            &order,
        )
        .map_err(|e| e.to_string())
    }

    pub fn latest_active_formal_module_version(&self, module_id: &str) -> Result<Option<ModuleVersion>, String> {
        latest_active_formal_version(&self.conn, module_id).map_err(|e| e.to_string())
    }

    /// Pin a formal version as the module's in-use version
    /// (line YC); see `set_module_in_use_pin`.
    pub fn set_module_in_use_pin(
        &mut self,
        module_id: &str,
        version_id: &str,
    ) -> Result<Module, String> {
        set_module_in_use_pin(&mut self.conn, module_id, version_id).map_err(|e| e.to_string())
    }

    /// Clear the module's in-use pin, back to the automatic
    /// 保持最新 derivation (line YC); see
    /// `clear_module_in_use_pin`.
    pub fn clear_module_in_use_pin(&mut self, module_id: &str) -> Result<Module, String> {
        clear_module_in_use_pin(&mut self.conn, module_id).map_err(|e| e.to_string())
    }

    pub fn latest_active_formal_module_version_for_language(
        &self,
        module_id: &str,
        requested_language: &str,
    ) -> Result<Option<LanguageLatestResolution>, String> {
        let order = self.base_lang_order();
        latest_active_formal_version_for_language(&self.conn, module_id, requested_language, &order)
            .map_err(|e| e.to_string())
    }

    pub fn get_module_index_branch_head(&self, index_id: &str, branch: &str) -> Result<Option<String>, String> {
        get_index_branch_head(&self.conn, index_id, branch).map_err(|e| e.to_string())
    }

    pub fn get_module_index_commit(&self, commit_id: &str) -> Result<Option<ModuleIndexCommit>, String> {
        get_index_commit(&self.conn, commit_id).map_err(|e| e.to_string())
    }

    pub fn module_index_commit_graph(&self, index_id: &str) -> Result<serde_json::Value, String> {
        // Tags are per (branch, commit): a commit created on
        // main and tagged from dev carries a dev tag only.
        // Joining on the commit's own branch hid that tag
        // everywhere (history face read it as untagged and
        // the tag picker offered the commit again), so each
        // row carries every branch's tag for the commit and
        // the client picks the branch it is standing on.
        // The plain `tag` field stays for branch-blind
        // readers: the commit's own branch first, then any
        // other branch in name order.
        let mut tag_stmt = self.conn.prepare(
            "SELECT commit_id,branch,tag,major,minor,patch,id FROM module_index_release_tags
             WHERE index_id=?1 ORDER BY branch,tag",
        ).map_err(|e| e.to_string())?;
        let mut tags_by_commit: std::collections::HashMap<String, Vec<(String,String,[i64;3],String)>> =
            std::collections::HashMap::new();
        for row in tag_stmt.query_map([index_id], |r| Ok((
            r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,[r.get(3)?,r.get(4)?,r.get(5)?],r.get(6)?,
        ))).map_err(|e| e.to_string())? {
            let (commit_id, branch, tag, number, release) = row.map_err(|e| e.to_string())?;
            tags_by_commit.entry(commit_id).or_default().push((branch,tag,number,release));
        }
        drop(tag_stmt);
        let mut stmt = self.conn.prepare(
            "SELECT c.id,c.branch,c.parent_commit_id,m.source_commit_id,c.author,c.message,c.created_ms,
                    (SELECT COUNT(*) FROM module_index_entries e WHERE e.commit_id=c.id),
                    (SELECT COUNT(*) FROM module_index_entries e WHERE e.commit_id=c.parent_commit_id)
             FROM module_index_commits c LEFT JOIN module_index_merge_parents m ON m.commit_id=c.id
             WHERE c.index_id=?1 AND EXISTS (SELECT 1 FROM module_indexes i WHERE i.id=c.index_id) ORDER BY c.created_ms DESC,c.rowid DESC LIMIT 5000"
        ).map_err(|e| e.to_string())?;
        let commits = stmt.query_map([index_id], |r| Ok((
            r.get::<_, String>(0)?, r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?,
            r.get::<_, String>(4)?, r.get::<_, String>(5)?,
            r.get::<_, i64>(6)?, r.get::<_, i64>(7)?, r.get::<_, i64>(8)?,
        ))).map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
            .into_iter().map(|(id, branch, parent, merge_parent, author, message, created_ms, entry_count, previous_count)| {
                let tags = tags_by_commit.get(&id).cloned().unwrap_or_default();
                let tag = tags.iter().find(|(b, ..)| *b == branch)
                    .or_else(|| tags.first()).map(|(_, t,..)| t.clone());
                serde_json::json!({
                    "id": id, "branch": branch,
                    "parent_commit_id": parent,
                    "merge_parent_id": merge_parent,
                    "author": author, "message": message,
                    "created_ms": created_ms, "tag": tag,
                    "tags": tags.iter().map(|(b,t,n,r)| serde_json::json!({"branch":b,"tag":t,"number":n,"release_id":r})).collect::<Vec<_>>(),
                    "entry_count": entry_count, "previous_count": previous_count,
                })
            }).collect::<Vec<_>>();
        let total: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM module_index_commits WHERE index_id=?1 AND EXISTS (SELECT 1 FROM module_indexes WHERE id=?1)",
            [index_id], |r| r.get(0),
        ).map_err(|e| e.to_string())?;
        Ok(serde_json::json!({
            "branches": self.list_module_index_branches(index_id)?,
            "commits": commits,
            "commit_actions": true,
            "truncated": total > 5000,
            "published": self.list_module_index_pins(index_id)?.map(|pins| pins.commit_id),
        }))
    }

    pub fn list_module_index_commits(&self, index_id: &str, branch: &str) -> Result<Vec<ModuleIndexCommit>, String> {
        list_index_commits(&self.conn, index_id, branch).map_err(|e| e.to_string())
    }

    /// The read-only two-commit comparison behind the
    /// history face's 对比 view (line YV); see
    /// `diff_index_commits`.
    pub fn diff_module_index_commits(&self, from_commit_id: &str, to_commit_id: &str) -> Result<IndexCommitDiff, String> {
        diff_index_commits(&self.conn, from_commit_id, to_commit_id).map_err(|e| e.to_string())
    }

    pub fn list_module_index_branches(&self, index_id: &str) -> Result<Vec<(String, Option<String>)>, String> {
        list_index_branches(&self.conn, index_id).map_err(|e| e.to_string())
    }

    /// One-transaction entry move between two index heads;
    /// see the free `move_index_entries_atomic` in commits.
    pub fn move_index_entries_atomic(&mut self, req: &IndexMoveRequest, author: &str) -> Result<(), String> {
        super::move_index_entries_atomic(&mut self.conn, req, author)
            .map_err(|e| e.to_string())
    }

    pub fn commit_module_index_entries(
        &mut self,
        index_id: &str,
        branch: &str,
        author: &str,
        message: &str,
        entries: &[ModuleIndexEntry],
    ) -> Result<String, String> {
        commit_index_entries(&mut self.conn, index_id, branch, author, message, entries)
            .map_err(|e| e.to_string())
    }

    /// Plan a branch merge without writing (line YU): see
    /// `plan_index_branch_merge`.
    pub fn plan_module_index_branch_merge(
        &self,
        index_id: &str,
        target_branch: &str,
        source_branch: &str,
    ) -> Result<IndexBranchMergePlan, String> {
        plan_index_branch_merge(&self.conn, index_id, target_branch, source_branch)
            .map_err(|e| e.to_string())
    }

    /// Merge one branch into another at entry granularity
    /// (line YU): see `merge_index_branches`. All-or-nothing:
    /// an unresolved conflict or a refused commit leaves
    /// both heads untouched.
    pub fn merge_module_index_branches_checked(
        &mut self,
        index_id: &str,
        target_branch: &str,
        source_branch: &str,
        author: &str,
        message: &str,
        resolutions: &[IndexMergeResolution],
        expected_heads: Option<[Option<String>; 2]>,
    ) -> Result<IndexBranchMergeOutcome, String> {
        super::branch_merge::merge_index_branches_checked(&mut self.conn, index_id, target_branch,
            source_branch, author, message, resolutions, expected_heads).map_err(|e| e.to_string())
    }

    pub fn merge_module_index_branches(
        &mut self,
        index_id: &str,
        target_branch: &str,
        source_branch: &str,
        author: &str,
        message: &str,
        resolutions: &[IndexMergeResolution],
    ) -> Result<IndexBranchMergeOutcome, String> {
        merge_index_branches(&mut self.conn, index_id, target_branch, source_branch, author, message, resolutions)
            .map_err(|e| e.to_string())
    }

    /// History restore of index entry sets (line G9): see
    /// `restore_index_entry_sets`. All sets land in one
    /// transaction, with their recorded entry IDs honoured.
    pub fn restore_module_index_entry_sets(
        &mut self,
        author: &str,
        message: &str,
        sets: &[IndexEntrySetRestore],
    ) -> Result<Vec<String>, String> {
        restore_index_entry_sets(&mut self.conn, author, message, sets)
            .map_err(|e| e.to_string())
    }

    /// Whole-deck duplicate check for an import (design V2
    /// §3): pure query, writes nothing. See
    /// `find_duplicate_index_for_deck`.
    pub fn find_duplicate_index_for_deck(
        &self,
        deck_pages: &[DeckSequencePage],
    ) -> Result<DeckDuplicateReport, String> {
        find_duplicate_index_for_deck(&self.conn, deck_pages).map_err(|e| e.to_string())
    }

    /// Freeze a commit's resolved versions as the index's pin
    /// board (publish). See `set_index_pins`.
    ///
    /// The same publish freeze also captures the complete-
    /// freeze manifest (line B2b, `frozen_manifest`): the
    /// actual displayed list the board presents at this
    /// moment, page content/notes by hash reference. The
    /// capture changes no published-face semantics — that
    /// face keeps resolving through the pin board chain —
    /// it only makes the frozen list exist from publish
    /// time for the strategy that routes to it. A capture
    /// failure fails the publish: a freeze that silently
    /// left a stale or hollow manifest behind would
    /// present the wrong deck as frozen.
    pub fn set_module_index_pins(&mut self, index_id: &str, commit_id: &str) -> Result<ModuleIndexPinSet, String> {
        self.set_module_index_pins_with_strategy(index_id, commit_id, None)
    }

    pub fn list_module_index_pins(&self, index_id: &str) -> Result<Option<ModuleIndexPinSet>, String> {
        list_index_pins(&self.conn, index_id).map_err(|e| e.to_string())
    }

    /// Unpublish: the pin board and the complete-freeze
    /// manifest clear together — neither half of the
    /// publish freeze outlives the other.
    pub fn clear_module_index_pins(&mut self, index_id: &str) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(|e| e.to_string())?;
        clear_index_pins(&tx, index_id).map_err(|e| e.to_string())?;
        crate::frozen_manifest::clear_frozen_manifest(&tx, index_id).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    /// One index's publish strategy (line B2): the tier its
    /// last publish chose, or the default （始终最新） when it
    /// never named one. See `PublishStrategy`.
    pub fn get_module_index_publish_strategy(
        &self,
        index_id: &str,
    ) -> Result<PublishStrategy, String> {
        get_index_publish_strategy(&self.conn, index_id).map_err(|e| e.to_string())
    }

    /// Record one index's publish strategy without touching
    /// its pin board (line B2) — the publish doors write the
    /// choice through `set_module_index_pins_with_strategy`
    /// or the submission landing; this seat stands for a
    /// caller that only re-names the tier.
    pub fn set_module_index_publish_strategy(
        &mut self,
        index_id: &str,
        strategy: PublishStrategy,
    ) -> Result<(), String> {
        set_index_publish_strategy(&self.conn, index_id, strategy)
            .map_err(|e| e.to_string())
    }

    /// Publish a commit to the pin board carrying the
    /// publisher's strategy choice (line B2): `Some` records
    /// the tier beside the freeze; `None` — every pre-B2
    /// caller — leaves the stored policy exactly as it
    /// stands (absent = the default tier, the standing
    /// behaviour). The freeze itself is `set_module_index_pins`,
    /// unchanged.
    pub fn set_module_index_pins_with_strategy(
        &mut self,
        index_id: &str,
        commit_id: &str,
        strategy: Option<PublishStrategy>,
    ) -> Result<ModuleIndexPinSet, String> {
        self.publish_index_commit(index_id, commit_id, strategy, None)
    }

    pub fn publish_index_commit(
        &mut self,
        index_id: &str,
        commit_id: &str,
        strategy: Option<PublishStrategy>,
        tag: Option<&str>,
    ) -> Result<ModuleIndexPinSet, String> {
        // Validate the tag's format before any write: a
        // malformed tag must not be discovered after the pin
        // board has been rewritten inside the transaction.
        let tag = match tag {
            Some(raw) => {
                let tag = raw.trim();
                if tag.is_empty() || tag.chars().count() > 32 || tag.chars().any(char::is_control) {
                    return Err("标签须为 1 至 32 个字符，不能包含控制字符".into());
                }
                Some(tag)
            }
            None => None,
        };
        // A tag is immutable and only survives a successful publication.
        let tx = self.conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let order = self.base_lang_order();
        let versions: Vec<_> = self.read_module_index_entries_resolved(commit_id)?
            .into_iter().map(|entry| entry.version_id).collect();
        publish_pending_page_revisions_for_versions_tx(&tx, &versions)
            .map_err(|e| e.to_string())?;
        set_index_pins_tx(&tx, index_id, commit_id, &order).map_err(|e| e.to_string())?;
        if let Some(tag) = tag {
            let commit = self.get_module_index_commit(commit_id)?
                .filter(|c| c.index_id == index_id).ok_or("提交不属于该索引")?;
            releases::add_tag(&tx, index_id, &commit.branch, commit_id, Some(tag))
                .map_err(|e| match e {
                    releases::AddTagError::Friendly(m) => m,
                    releases::AddTagError::Db(rusqlite::Error::SqliteFailure(ref err, _))
                        if err.extended_code == 2067 =>
                    {
                        "此提交已有标签，或标签名已被使用".to_string()
                    }
                    releases::AddTagError::Db(e) => e.to_string(),
                })?;
        }
        if let Some(strategy) = strategy {
            set_index_publish_strategy(&tx, index_id, strategy).map_err(|e| e.to_string())?;
        }
        let pin_set = self.list_module_index_pins(index_id)?
            .ok_or_else(|| "索引为空，无法发布".to_string())?;
        let presentation = self.read_canon_presentation_standing(index_id, Some(commit_id), None)?;
        self.capture_frozen_manifest_in_tx(&presentation)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(pin_set)
    }

    /// The pin board read through the unified resolution chain,
    /// for the published face; the board itself is never
    /// rewritten by reads.
    pub fn read_module_index_pins_resolved_for_language(
        &self,
        index_id: &str,
        requested_language: Option<&str>,
    ) -> Result<Vec<ModuleIndexEntry>, String> {
        let order = self.base_lang_order();
        read_index_pins_resolved_for_language(&self.conn, index_id, requested_language, &order)
            .map_err(|e| e.to_string())
    }

    /// Strategy-honouring pin-board read for one presenting
    /// face (line B2c); see
    /// `read_index_pins_resolved_for_surface`.
    pub fn read_module_index_pins_resolved_for_surface(
        &self,
        index_id: &str,
        surface: StrategySurface,
        requested_language: Option<&str>,
    ) -> Result<Vec<ModuleIndexEntry>, String> {
        if let Some(rows) = self.frozen_presentation_entries(index_id)? {
            return Ok(rows);
        }
        let order = self.base_lang_order();
        read_index_pins_resolved_for_surface(
            &self.conn,
            index_id,
            surface,
            requested_language,
            &order,
        )
        .map_err(|e| e.to_string())
    }

    /// The canonical presentation of a showroom item anchored
    /// on a module index (line SR1-a): the index's pin board
    /// read through the unified resolution chain — literally
    /// the same read the #20.1.3 published face serves
    /// (`read_module_index_pins_resolved_for_language`), so a
    /// published deck and the published index face can never
    /// disagree. When the index carries no pin board (an
    /// anchor written without a publish freeze), the anchored
    /// commit's resolved read stands in — the same chain, one
    /// rung down — and with neither board nor commit the
    /// presentation is empty.
    pub fn read_showroom_canon_entries(
        &self,
        index_id: &str,
        commit_id: Option<&str>,
        requested_language: Option<&str>,
    ) -> Result<Vec<ModuleIndexEntry>, String> {
        if let Some(rows) = self.frozen_presentation_entries(index_id)? {
            return Ok(rows);
        }
        self.playable_entries(self.standing_showroom_entries(index_id, commit_id, requested_language)?)
            .map(|(entries, _)| entries)
    }

    /// The same read as `read_showroom_canon_entries`, but the
    /// missing-module names ride along instead of being
    /// dropped. Presentation/export faces may skip a missing
    /// module after the user confirms; doors that materialize
    /// a copy or a bundle (copy presentation, submission
    /// packaging) must refuse the whole operation instead of
    /// silently producing a partial result, so they read
    /// through here and check the second element. A frozen
    /// manifest owns its captured list, so it reports no
    /// missing modules even after the source is deleted.
    pub(crate) fn read_showroom_canon_entries_with_missing(
        &self,
        index_id: &str,
        commit_id: Option<&str>,
        requested_language: Option<&str>,
    ) -> Result<(Vec<ModuleIndexEntry>, Vec<String>), String> {
        if let Some(rows) = self.frozen_presentation_entries(index_id)? {
            return Ok((rows, Vec::new()));
        }
        self.playable_entries(
            self.standing_showroom_entries(index_id, commit_id, requested_language)?,
        )
    }

    fn frozen_presentation_entries(&self, index_id: &str) -> Result<Option<Vec<ModuleIndexEntry>>, String> {
        if self.get_module_index_publish_strategy(index_id)? != PublishStrategy::Frozen {
            return Ok(None);
        }
        Ok(self.read_module_index_frozen_manifest(index_id)?.map(|manifest| {
            manifest.entries.into_iter().map(|entry| ModuleIndexEntry {
                version_id: entry.version_id,
                language: entry.language,
                policy_json: entry.policy_json,
                entry_json: entry.entry_json,
            }).collect()
        }))
    }

    pub(crate) fn standing_showroom_entries(
        &self,
        index_id: &str,
        commit_id: Option<&str>,
        requested_language: Option<&str>,
    ) -> Result<Vec<ModuleIndexEntry>, String> {
        // Line B2c: the showroom face honours the publish
        // strategy — Latest is the standing chain, Reviewed
        // presents the reviewed list, Frozen the captured
        // list verbatim.
        if self.list_module_index_pins(index_id)?.is_some() {
            let order = self.base_lang_order();
            return read_index_pins_resolved_for_surface(
                &self.conn,
                index_id,
                StrategySurface::Showroom,
                requested_language,
                &order,
            )
            .map_err(|e| e.to_string());
        }
        match commit_id {
            Some(commit_id) => self.read_module_index_entries_resolved_for_surface(
                index_id,
                commit_id,
                StrategySurface::Showroom,
                requested_language,
            ),
            None => Ok(Vec::new()),
        }
    }

    /// Materialize resolved canonical entries for export
    /// assembly (line SR1-c): the snapshot segment the export
    /// funnels consume, in exactly the shape the legacy
    /// funnel's snapshot produces from old entries — one
    /// single-page package per page, one manifest binding per
    /// entry, one speaker-script list per entry. Each entry
    /// contributes the pages of its resolved version's group
    /// in the entry's landed language, in reference order —
    /// the very sequence the presentation reads — with the
    /// page bytes taken from the canonical content channel
    /// (`get_module_page_content`, line C's ownership), never
    /// from a legacy version fragment. The binding names the
    /// canonical identities in the legacy binding's fields
    /// (module in both id slots, the resolved version and its
    /// formal number), so an exported deck's manifest stays
    /// traceable to the versions it was assembled from.
    ///
    /// An entry whose version carries no group in its landed
    /// language contributes no pages (its binding still
    /// records the entry, with an empty page list — the same
    /// shape a pageless legacy version produces). A version
    /// identity that no longer resolves at all fails the
    /// whole materialization, as the legacy funnel fails on
    /// an unresolvable entry.
    pub fn canon_export_material(
        &self,
        entries: &[ModuleIndexEntry],
    ) -> Result<
        (
            Vec<crate::pptx::Package>,
            Vec<crate::manifest::Binding>,
            Vec<Vec<String>>,
        ),
        String,
    > {
        self.canon_material_with(entries, |_, hash| {
            crate::pptx::Package::load(&self.file_get(hash)?)
        })
    }

    /// Keep version resolution, page order and scripts identical for export
    /// and playback. Playback captures readers without unpacking the pages.
    /// The hash handed to `capture` is the page's canonical
    /// content-record hash — the same byte source
    /// `canon_export_material` has always read through
    /// `get_module_page_content` — never the entity row's
    /// own `content_hash` column (fix-forward audit: the
    /// direct-construction and deck captures used to take
    /// bytes by the entity hash while every other export
    /// seat took the content record, so the seats could
    /// assemble different bytes for one page). A page with
    /// no content record fails the whole materialization,
    /// the standing export caliber.
    pub fn canon_material_with<T>(
        &self,
        entries: &[ModuleIndexEntry],
        mut capture: impl FnMut(&str, &str) -> Result<T, String>,
    ) -> Result<crate::frozen_manifest::IndexMaterial<T>, String> {
        let mut pkgs = Vec::new();
        let mut bindings: Vec<crate::manifest::Binding> = Vec::new();
        let mut binding_scripts: Vec<Vec<String>> = Vec::new();
        for entry in entries {
            let version = get_resolved_version(&self.conn, &entry.version_id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "有条目无法解析到版本（内容块尚无已发布版本）".to_string())?;
            let resolved = ModuleIndexEntry { version_id: version.id.clone(), ..entry.clone() };
            let pages = ordered_entry_pages(&self.conn, &resolved).map_err(|e| e.to_string())?;
            let mut fps = Vec::with_capacity(pages.len());
            let mut scripts = Vec::with_capacity(pages.len());
            for (position, page) in pages.iter().enumerate() {
                let context = || format!(
                    "模块 {}、版本 {}、{} 页面集第 {} 页（{}）",
                    version.module_id,
                    version.number.as_deref().unwrap_or(&version.id),
                    entry.language,
                    position + 1,
                    page.id,
                );
                let hash = self.module_page_content_hash(&page.id)?
                    .filter(|h| !h.is_empty())
                    .ok_or_else(|| format!(
                        "{}的图片或页面资源无法读取：页面内容不存在",
                        context()
                    ))?;
                pkgs.push(capture(&page.id, &hash)
                    .map_err(|error| format!("{}的图片或页面资源无法读取：{error}", context()))?);
                fps.push(page.fingerprint.clone());
                scripts.push(page.notes_text.clone());
            }
            binding_scripts.push(scripts);
            bindings.push(crate::manifest::Binding {
                unit_id: version.module_id.clone(),
                rendition_id: version.module_id.clone(),
                version_id: version.id.clone(),
                version_semver: version.number.clone().unwrap_or_default(),
                page_fps: fps,
            });
        }
        Ok((pkgs, bindings, binding_scripts))
    }
}
