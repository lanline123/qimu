use super::*;

impl Store {
    /// Rewrite a DRAFT version's page order in place (the #101
    /// draft wall's drag reorder, user ruling 2026-11-25). The
    /// draft is the working copy, so — like `set_version_scripts`
    /// — the edit lands on the version row itself and never bumps
    /// a version; published (normal / recalled) versions are
    /// immutable history and are refused at this door.
    /// `page_ids` must be exactly the draft's current page
    /// references in the new order (same multiset; duplicates
    /// matched by occurrence). Pages and their aligned scripts
    /// move together, and the stored fragment is rebuilt from
    /// the page packages in the new order through the birth
    /// path's own `pptx::reassemble`, so fragment-order
    /// consumers (fragment download, the page editor's base
    /// package, legacy id-less thumbs) can never diverge from
    /// the reference sequence. Bindings keep addressing the same
    /// pages: their page-id columns already name them, and their
    /// slot columns are rewritten through the same permutation
    /// (a missing mark's to_slot = -1 addresses no page and
    /// stays). An identity order is a no-op success — no write.
    pub fn reorder_draft_pages(
        &self,
        version_id: &str,
        page_ids: &[String],
    ) -> SResult<VersionRec> {
        let ver = self.get_version(version_id)?;
        // Numbered drafts and the unnumbered working draft are
        // both editable working copies; published / recalled /
        // rejected versions are closed history.
        if ver.status != "draft" && ver.status != "working" {
            return Err("只有草稿版本可以调整页序".into());
        }
        self.reorder_pages_in_place(&ver, page_ids)
    }

    /// The in-place page reorder itself: the stored
    /// fragment is rebuilt from the page packages in the
    /// new order, pages and their aligned scripts move
    /// together, and binding slots addressing this
    /// version's pages are remapped through the same
    /// permutation. Shared by the draft door above and
    /// the version-set member door
    /// (`reorder_member_pages`), which differ only in
    /// the statuses they admit — the write is identical.
    pub(crate) fn reorder_pages_in_place(
        &self,
        ver: &VersionRec,
        page_ids: &[String],
    ) -> SResult<VersionRec> {
        let version_id = ver.id.as_str();
        let cur: Vec<String> = ver.pages.iter().map(|p| p.id.clone()).collect();
        if cur.iter().any(|id| id.is_empty()) {
            return Err("该草稿的页面尚未实体化，无法调整页序".into());
        }
        if page_ids.len() != cur.len() {
            return Err("页序与草稿页面不一致，请刷新后重试".into());
        }
        // perm[new_pos] = old_pos, occurrence-stable so a page
        // referenced twice keeps its two slots distinguishable.
        let mut used = vec![false; cur.len()];
        let mut perm: Vec<usize> = Vec::with_capacity(cur.len());
        for id in page_ids {
            match cur.iter().enumerate().find(|(i, c)| !used[*i] && *c == id) {
                Some((i, _)) => {
                    used[i] = true;
                    perm.push(i);
                }
                None => return Err("页序与草稿页面不一致，请刷新后重试".into()),
            }
        }
        if perm.iter().enumerate().all(|(new, old)| new == *old) {
            return Ok(ver.clone());
        }
        // Rebuild the fragment in the new order BEFORE touching
        // the row: any failure here leaves the draft untouched.
        let singles = self.version_page_packages(&ver)?;
        if singles.len() != cur.len() {
            return Err("草稿页面组包数量不一致，无法调整页序".into());
        }
        let ordered: Vec<Package> = perm.iter().map(|&old| singles[old].clone()).collect();
        let frag = crate::pptx::reassemble(&ordered)?;
        let hash = self.file_put(&frag.to_bytes()?)?;
        let pages: Vec<PageInfo> = perm.iter().map(|&old| ver.pages[old].clone()).collect();
        let scripts: Vec<String> = perm
            .iter()
            .map(|&old| ver.scripts.get(old).cloned().unwrap_or_default())
            .collect();
        // text_all is the pages' search concatenation: rebuild
        // it in the new order when every page's text re-reads
        // cleanly; a page that cannot be re-read keeps the
        // stored concatenation (search matching is
        // order-insensitive) rather than failing the reorder.
        let text_all = ordered
            .iter()
            .map(|pkg| -> Option<String> {
                let slide = crate::pptx::slides(pkg).ok()?.into_iter().next()?;
                let xml = pkg.get_text(&slide.part).ok()?;
                Some(crate::text::slide_full_text(&xml))
            })
            .collect::<Option<Vec<_>>>()
            .map(|texts| texts.join("\n"));
        let pages_json = serde_json::to_string(&pages).unwrap_or_default();
        let scripts_json = serde_json::to_string(&scripts).unwrap_or_default();
        match text_all {
            Some(text_all) => {
                self.conn
                    .execute(
                        "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4, text_all=?5 WHERE id=?1",
                        params![version_id, pages_json, scripts_json, hash, text_all],
                    )
                    .map_err(db_err)?;
            }
            None => {
                self.conn
                    .execute(
                        "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4 WHERE id=?1",
                        params![version_id, pages_json, scripts_json, hash],
                    )
                    .map_err(db_err)?;
            }
        }
        // Binding slots that address this draft's pages follow
        // the same permutation; their page-id columns already
        // name the pages and do not change. Stale slots outside
        // the draft's range are left as they lie.
        let rend = self.get_rendition(&ver.rendition_id)?;
        let mut new_pos_of = vec![0usize; perm.len()];
        for (new, old) in perm.iter().enumerate() {
            new_pos_of[*old] = new;
        }
        for b in self.list_page_bindings(&rend.unit_id)? {
            let remap = |slot: i64, hit: bool| -> i64 {
                if hit && slot >= 0 && (slot as usize) < new_pos_of.len() {
                    new_pos_of[slot as usize] as i64
                } else {
                    slot
                }
            };
            let from_slot = remap(b.from_slot, b.from_version_id == version_id);
            let to_slot = remap(b.to_slot, b.to_version_id == version_id);
            if from_slot != b.from_slot || to_slot != b.to_slot {
                self.conn
                    .execute(
                        "UPDATE page_bindings SET from_slot=?2, to_slot=?3 WHERE id=?1",
                        params![b.id, from_slot, to_slot],
                    )
                    .map_err(db_err)?;
            }
        }
        self.get_version(version_id)
    }


    /// Replace a draft / working version's WHOLE content in
    /// place with a new fragment (the normal view's overwrite
    /// save, publish governance): the row keeps its identity,
    /// semver and status; its page sequence, scripts, search
    /// text and fragment are rebuilt from the fragment exactly
    /// as an insert builds them (split + page-entity
    /// registration, unchanged pages re-registering to their
    /// existing entities). Numbered drafts and the unnumbered
    /// working draft are both editable working copies;
    /// published / recalled / rejected versions are closed
    /// history and refuse — the same posture
    /// reorder_draft_pages takes. Everything is built BEFORE
    /// the row is touched, so any failure leaves the draft
    /// exactly as it was.
    pub fn replace_draft_content(
        &self,
        version_id: &str,
        fragment: &[u8],
    ) -> SResult<VersionRec> {
        let ver = self.get_version(version_id)?;
        if ver.status != "draft" && ver.status != "working" {
            return Err("只有草稿版本可以覆盖内容".into());
        }
        let pkg = Package::load(fragment)?;
        let slide_refs = crate::pptx::slides(&pkg)?;
        let mut pages = Vec::new();
        let mut texts = Vec::new();
        let mut scripts = Vec::new();
        for s in &slide_refs {
            let xml = pkg.get_text(&s.part)?;
            pages.push(PageInfo {
                id: String::new(),
                fp: s.fingerprint.clone(),
                title: slide_title(&xml),
                desc: slide_desc(&xml),
            });
            texts.push(slide_full_text(&xml));
            scripts.push(crate::text::notes_text(&pkg, &s.part));
        }
        // Page entity-ization, the insert path's discipline:
        // a partial registration failure keeps the draft (its
        // id-less pages read through the fragment fallback) but
        // is reported; total failure on a content overwrite
        // would leave the row pointing at pages nothing can
        // address, so it refuses before the row moves.
        let mut entity_failures = 0usize;
        match crate::pptx::split(&pkg) {
            Ok(singles) if singles.len() == pages.len() => {
                for (i, page) in pages.iter_mut().enumerate() {
                    match singles[i]
                        .to_bytes()
                        .and_then(|b| self.register_page(&page.fp, &page.title, &page.desc, &b))
                    {
                        Ok(rec) => page.id = rec.id,
                        Err(_) => entity_failures += 1,
                    }
                }
            }
            _ => entity_failures = pages.len(),
        }
        if entity_failures > 0 {
            eprintln!(
                "replace_draft_content: {entity_failures}/{} pages failed entity registration (version {version_id})",
                pages.len()
            );
            if entity_failures == pages.len() && !pages.is_empty() {
                return Err("页面实体登记全部失败，草稿内容未改动".into());
            }
        }
        let hash = self.file_put(fragment)?;
        let pages_json = serde_json::to_string(&pages).unwrap_or_default();
        let scripts_json = serde_json::to_string(&scripts).unwrap_or_default();
        let text_all = texts.join("\n");
        self.conn
            .execute(
                "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4, text_all=?5, page_count=?6 WHERE id=?1",
                params![
                    version_id,
                    pages_json,
                    scripts_json,
                    hash,
                    text_all,
                    pages.len() as i64
                ],
            )
            .map_err(db_err)?;
        // Binding slots that address this draft's pages follow
        // pages that kept their entity id (occurrence-stable,
        // the reorder remap's matching); a slot whose page
        // vanished keeps its number, as a stale slot does
        // there.
        let rend = self.get_rendition(&ver.rendition_id)?;
        let mut used = vec![false; pages.len()];
        let mut new_pos_of: Vec<Option<usize>> = Vec::with_capacity(ver.pages.len());
        for old in &ver.pages {
            let hit = if old.id.is_empty() {
                None
            } else {
                pages
                    .iter()
                    .enumerate()
                    .find(|(i, p)| !used[*i] && p.id == old.id)
                    .map(|(i, _)| {
                        used[i] = true;
                        i
                    })
            };
            new_pos_of.push(hit);
        }
        for b in self.list_page_bindings(&rend.unit_id)? {
            let remap = |slot: i64, hit: bool| -> i64 {
                if hit && slot >= 0 && (slot as usize) < new_pos_of.len() {
                    match new_pos_of[slot as usize] {
                        Some(n) => n as i64,
                        None => slot,
                    }
                } else {
                    slot
                }
            };
            let from_slot = remap(b.from_slot, b.from_version_id == version_id);
            let to_slot = remap(b.to_slot, b.to_version_id == version_id);
            if from_slot != b.from_slot || to_slot != b.to_slot {
                self.conn
                    .execute(
                        "UPDATE page_bindings SET from_slot=?2, to_slot=?3 WHERE id=?1",
                        params![b.id, from_slot, to_slot],
                    )
                    .map_err(db_err)?;
            }
        }
        self.get_version(version_id)
    }
}
