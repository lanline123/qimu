use super::*;

impl Store {
    /// The governed page-reorder entry (the #101 wall drag):
    /// a draft or working version reorders in place; a
    /// PUBLISHED version's drag first seeds the unnumbered
    /// working draft from it and lands the new order there —
    /// published history is never rewritten (user ruling
    /// 2026-11-25: drag on any version, the result is a new
    /// version — here, the unnumbered draft awaiting its
    /// number). Returns the version that now holds the order.
    pub fn reorder_version_pages(
        &self,
        version_id: &str,
        page_ids: &[String],
        author: &str,
    ) -> SResult<VersionRec> {
        let ver = self.get_version(version_id)?;
        match ver.status.as_str() {
            "draft" | "working" => self.reorder_draft_pages(version_id, page_ids),
            "normal" => {
                let w = self.seed_working_draft(&ver.rendition_id, author)?;
                self.reorder_draft_pages(&w.id, page_ids)
            }
            _ => Err("该版本不可调整页序".into()),
        }
    }

    /// Reorder a version-set MEMBER version's pages in
    /// place (the #105 rail drag, version-set model,
    /// user ruling 2026-12-05 15:56): the rail shows the
    /// member version's page list, and dragging sorts
    /// THAT list — the new order persists as the
    /// version's own page order, so the set's
    /// presentation follows at once. This differs from
    /// the governed entry above (the #101 wall, where a
    /// published version's drag seeds a working draft):
    /// the rail drag is a list-ordering act on the set,
    /// not a content edit, so it lands on the member
    /// version itself, published or not. The write is
    /// the draft path's own machinery
    /// (`reorder_pages_in_place`) without its
    /// draft-only gate.
    pub fn reorder_member_pages(
        &self,
        version_id: &str,
        page_ids: &[String],
    ) -> SResult<VersionRec> {
        let ver = self.get_version(version_id)?;
        match ver.status.as_str() {
            "draft" | "working" | "normal" => {
                self.reorder_pages_in_place(&ver, page_ids)
            }
            _ => Err("该版本不可调整页序".into()),
        }
    }

    /// Insert the pages of `fragment` into a DRAFT version's
    /// page sequence at `at` (clamped to the sequence; the
    /// paste channel's landing, phase 1 of the paste/insert
    /// plan). The draft is the working copy, so — like
    /// `reorder_draft_pages` — the edit lands on the version
    /// row itself and never bumps a version; published history
    /// goes through the governed entry below. The incoming
    /// pages are entity-ized exactly the way an insert builds
    /// them (split + `register_page`, unchanged pages
    /// re-registering to their existing entities), the stored
    /// fragment is rebuilt from the page packages in the new
    /// order through `pptx::reassemble`, and binding slots at
    /// or after the insertion point shift by the inserted
    /// count. Everything is built BEFORE the row is touched,
    /// so any failure leaves the draft untouched.
    pub fn insert_draft_pages(
        &self,
        version_id: &str,
        at: usize,
        fragment: &[u8],
    ) -> SResult<VersionRec> {
        let ver = self.get_version(version_id)?;
        if ver.status != "draft" && ver.status != "working" {
            return Err("只有草稿版本可以插入页面".into());
        }
        if ver.pages.iter().any(|p| p.id.is_empty()) {
            return Err("该草稿的页面尚未实体化，无法插入页面".into());
        }
        let pkg = Package::load(fragment)?;
        let slide_refs = crate::pptx::slides(&pkg)?;
        if slide_refs.is_empty() {
            return Err("片段里没有页面".into());
        }
        let singles = crate::pptx::split(&pkg)?;
        if singles.len() != slide_refs.len() {
            return Err("片段拆页数量不一致，无法插入".into());
        }
        // Entity-ize the incoming pages: same discipline as
        // insert_version — a partial registration failure keeps
        // the insert (the failed pages stay id-less and read
        // through the fragment) but is reported; total failure
        // refuses, because the inserted stretch would be
        // unaddressable.
        let mut new_pages: Vec<PageInfo> = Vec::with_capacity(slide_refs.len());
        let mut new_scripts: Vec<String> = Vec::with_capacity(slide_refs.len());
        let mut entity_failures = 0usize;
        for (i, s) in slide_refs.iter().enumerate() {
            let xml = pkg.get_text(&s.part)?;
            let mut page = PageInfo {
                id: String::new(),
                fp: s.fingerprint.clone(),
                title: slide_title(&xml),
                desc: slide_desc(&xml),
            };
            match singles[i]
                .to_bytes()
                .and_then(|b| self.register_page(&page.fp, &page.title, &page.desc, &b))
            {
                Ok(rec) => page.id = rec.id,
                Err(_) => entity_failures += 1,
            }
            new_scripts.push(crate::text::notes_text(&pkg, &s.part));
            new_pages.push(page);
        }
        if entity_failures == new_pages.len() {
            return Err("页面实体登记全部失败，草稿未改动".into());
        }
        if entity_failures > 0 {
            eprintln!(
                "insert_draft_pages: {entity_failures}/{} pages failed entity registration (version {version_id})",
                new_pages.len()
            );
        }
        let at = at.min(ver.pages.len());
        let inserted = new_pages.len();
        // Rebuild the fragment in the spliced order BEFORE
        // touching the row (the reorder path's discipline).
        let cur_singles = self.version_page_packages(&ver)?;
        if cur_singles.len() != ver.pages.len() {
            return Err("草稿页面组包数量不一致，无法插入页面".into());
        }
        let mut ordered: Vec<Package> = Vec::with_capacity(cur_singles.len() + inserted);
        ordered.extend(cur_singles[..at].iter().cloned());
        ordered.extend(singles.iter().cloned());
        ordered.extend(cur_singles[at..].iter().cloned());
        let frag = crate::pptx::reassemble(&ordered)?;
        let hash = self.file_put(&frag.to_bytes()?)?;
        let mut pages: Vec<PageInfo> = Vec::with_capacity(ver.pages.len() + inserted);
        pages.extend(ver.pages[..at].iter().cloned());
        pages.extend(new_pages);
        pages.extend(ver.pages[at..].iter().cloned());
        let mut scripts: Vec<String> = Vec::with_capacity(ver.scripts.len() + inserted);
        scripts.extend(
            ver.scripts[..at.min(ver.scripts.len())]
                .iter()
                .cloned(),
        );
        scripts.extend(new_scripts);
        scripts.extend(
            ver.scripts[at.min(ver.scripts.len())..]
                .iter()
                .cloned(),
        );
        // text_all rebuilt like the reorder path: only when
        // every page re-reads cleanly, else the stored
        // concatenation stays (search is order-insensitive).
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
                        "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4, text_all=?5, page_count=?6 WHERE id=?1",
                        params![version_id, pages_json, scripts_json, hash, text_all, pages.len() as i64],
                    )
                    .map_err(db_err)?;
            }
            None => {
                self.conn
                    .execute(
                        "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4, page_count=?5 WHERE id=?1",
                        params![version_id, pages_json, scripts_json, hash, pages.len() as i64],
                    )
                    .map_err(db_err)?;
            }
        }
        // Binding slots addressing pages at or after the
        // insertion point follow the splice (their page-id
        // columns already name the pages and do not change);
        // a missing mark's to_slot = -1 addresses no page and
        // never satisfies the >= at test.
        let rend = self.get_rendition(&ver.rendition_id)?;
        let shift = inserted as i64;
        let at_i = at as i64;
        for b in self.list_page_bindings(&rend.unit_id)? {
            let from_slot = if b.from_version_id == version_id && b.from_slot >= at_i {
                b.from_slot + shift
            } else {
                b.from_slot
            };
            let to_slot = if b.to_version_id == version_id && b.to_slot >= at_i {
                b.to_slot + shift
            } else {
                b.to_slot
            };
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

    /// The governed page-insert entry (the #101 paste
    /// landing): a draft or working version inserts in place;
    /// a PUBLISHED version's insert first seeds the unnumbered
    /// working draft from it and lands the pages there —
    /// published history is never rewritten (the reorder
    /// entry's rule, user ruling 2026-11-25, carried to
    /// inserts). Returns the version that now holds the pages.
    pub fn insert_version_pages(
        &self,
        version_id: &str,
        at: usize,
        fragment: &[u8],
        author: &str,
    ) -> SResult<VersionRec> {
        let ver = self.get_version(version_id)?;
        match ver.status.as_str() {
            "draft" | "working" => self.insert_draft_pages(version_id, at, fragment),
            "normal" => {
                let w = self.seed_working_draft(&ver.rendition_id, author)?;
                self.insert_draft_pages(&w.id, at, fragment)
            }
            _ => Err("该版本不可插入页面".into()),
        }
    }

    // ---------- version tags (collaborative tagging, spec §3.6) ----------

    pub fn add_version_tag(
        &self,
        version_id: &str,
        dim: &str,
        value: &str,
        strength: &str,
        author: &str,
    ) -> SResult<VerTagRec> {
        let id = new_id("vtg");
        self.conn
            .execute(
                "INSERT INTO version_tags(id, version_id, dim, value, strength, author) VALUES(?1,?2,?3,?4,?5,?6)",
                params![id, version_id, dim, value, strength, author],
            )
            .map_err(db_err)?;
        Ok(VerTagRec {
            id,
            version_id: version_id.into(),
            dim: dim.into(),
            value: value.into(),
            strength: strength.into(),
            author: author.into(),
        })
    }

    pub fn list_version_tags(&self, version_id: &str) -> SResult<Vec<VerTagRec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, version_id, dim, value, strength, author FROM version_tags WHERE version_id=?1")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![version_id], |r| {
                Ok(VerTagRec {
                    id: r.get(0)?,
                    version_id: r.get(1)?,
                    dim: r.get(2)?,
                    value: r.get(3)?,
                    strength: r.get(4)?,
                    author: r.get(5)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    // ---------- page bindings (§3.12 language binding) ----------
}
