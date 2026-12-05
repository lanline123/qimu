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

    /// Remove pages from a DRAFT / WORKING version in place
    /// (the #31 working-page cut): the surviving pages keep
    /// their order, the fragment is rebuilt from their
    /// packages BEFORE the row is touched (the reorder path's
    /// discipline), and binding slots that address this
    /// version's pages follow the survivors — a slot whose
    /// page was removed lands on the survivor that followed
    /// it (its page-id column still names the removed page).
    /// Published history is closed to this entry — a draft is
    /// the only editable face — and a version never empties:
    /// the last page stays.
    pub fn remove_draft_pages(
        &self,
        version_id: &str,
        page_ids: &[String],
    ) -> SResult<VersionRec> {
        let ver = self.get_version(version_id)?;
        if ver.status != "draft" && ver.status != "working" {
            return Err("只有草稿版本可以移除页面".into());
        }
        let cur: Vec<String> = ver.pages.iter().map(|p| p.id.clone()).collect();
        if cur.iter().any(|id| id.is_empty()) {
            return Err("该草稿的页面尚未实体化，无法移除页面".into());
        }
        // Occurrence-stable resolution of the removal set,
        // the reorder path's discipline: an id the draft does
        // not hold refuses the whole removal, untouched.
        let mut used = vec![false; cur.len()];
        let mut removed: Vec<usize> = Vec::with_capacity(page_ids.len());
        for id in page_ids {
            match cur.iter().enumerate().find(|(i, c)| !used[*i] && *c == id) {
                Some((i, _)) => {
                    used[i] = true;
                    removed.push(i);
                }
                None => return Err("页序与草稿页面不一致，请刷新后重试".into()),
            }
        }
        if removed.is_empty() {
            return Ok(ver);
        }
        if removed.len() >= cur.len() {
            return Err("不能移除全部页面（至少保留一页）".into());
        }
        removed.sort_unstable();
        let keep: Vec<usize> = (0..cur.len()).filter(|i| !removed.contains(i)).collect();
        // Rebuild the fragment in the surviving order BEFORE
        // touching the row: any failure here leaves the draft
        // exactly as it was.
        let singles = self.version_page_packages(&ver)?;
        if singles.len() != cur.len() {
            return Err("草稿页面组包数量不一致，无法移除页面".into());
        }
        let ordered: Vec<Package> = keep.iter().map(|&old| singles[old].clone()).collect();
        let frag = crate::pptx::reassemble(&ordered)?;
        let hash = self.file_put(&frag.to_bytes()?)?;
        let pages: Vec<PageInfo> = keep.iter().map(|&old| ver.pages[old].clone()).collect();
        let scripts: Vec<String> = keep
            .iter()
            .map(|&old| ver.scripts.get(old).cloned().unwrap_or_default())
            .collect();
        // text_all rebuilt like the reorder path: only when
        // every surviving page re-reads cleanly.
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
        // Binding slots that address this version's pages
        // follow the survivors (the reorder path's remap
        // discipline); a removed page's slot lands on the
        // survivor that followed it — the last survivor when
        // the removed page was last.
        let rend = self.get_rendition(&ver.rendition_id)?;
        let new_pos_of = |old: usize| -> i64 {
            if removed.contains(&old) {
                let before = keep.iter().filter(|&&k| k < old).count();
                before.min(keep.len() - 1) as i64
            } else {
                keep.iter().position(|&k| k == old).unwrap_or(0) as i64
            }
        };
        for b in self.list_page_bindings(&rend.unit_id)? {
            let remap = |slot: i64, hit: bool| -> i64 {
                if hit && slot >= 0 && (slot as usize) < cur.len() {
                    new_pos_of(slot as usize)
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

    /// Atomically move pages between two versions of this
    /// library (deferred cut, stage 1): the pages named by
    /// entity id leave the source version's reference sequence
    /// and land in the target version's sequence at `dst_pos`
    /// (None = append), in the order `page_ids` names them —
    /// the caller passes them in source order. Both endpoints
    /// must be editable surfaces (draft / working): published
    /// history is never rewritten (user ruling 2026-11-25 —
    /// the governed reorder / insert entries seed a working
    /// draft instead of touching a published row), and the two
    /// renditions must speak the same language, language lines
    /// being separate homes by design. Moving within one
    /// version is the same math over one row; `dst_pos` then
    /// addresses the sequence after the moved pages lift out.
    ///
    /// Everything is built BEFORE the write transaction opens
    /// (both fragments reassembled from per-page packages,
    /// both search texts re-read, the binding remap planned),
    /// so a build failure changes nothing. The writes then run
    /// in ONE transaction whose every statement's affected-row
    /// count is checked; any failure rolls the whole move
    /// back, source and target byte-identical.
    ///
    /// Bindings follow page ENTITIES (their page-id columns,
    /// the addressing of record, never change): a binding side
    /// that addresses a moved page has its (version, slot)
    /// mirror re-pointed at the page's new home; sides
    /// addressing unmoved pages have their slots recomputed
    /// against the new sequences — occurrence-stable, the
    /// reorder path's permutation discipline. Affected rows
    /// are found by version reference, not by owning unit, so
    /// cross-unit rows whose target side names either version
    /// are maintained too (a superset of the per-unit scans
    /// the draft paths perform). Negative slots (missing
    /// marks) address no page and are left alone, as are stale
    /// slots outside a sequence's range.
    pub fn move_version_pages(
        &self,
        src_version_id: &str,
        dst_version_id: &str,
        page_ids: &[String],
        dst_pos: Option<usize>,
    ) -> SResult<MoveReport> {
        let src = self.get_version(src_version_id)?;
        let dst = self.get_version(dst_version_id)?;
        let same_version = src_version_id == dst_version_id;
        if src.status != "draft" && src.status != "working" {
            return Err("只有草稿版本可以移出页面（已发布版本不可改写）".into());
        }
        if dst.status != "draft" && dst.status != "working" {
            return Err("只有草稿版本可以移入页面（已发布版本不可改写）".into());
        }
        // The language gate speaks the per-version model's
        // caliber — each version's OWN effective language
        // (binding_lang_of: the version's stamp, its
        // rendition's birth language only as the empty-stamp
        // fallback) — not the renditions' langs. A version's
        // stamp may legitimately differ from its rendition's
        // (a merge-born draft restamped with its source
        // line's language lives in the target's lead
        // rendition): gating on renditions refused
        // same-language moves between such versions and,
        // inversely, waved cross-language pages through the
        // plain-move channel whenever both drafts happened
        // to share one rendition.
        let src_lang = self.binding_lang_of(src_version_id);
        let dst_lang = self.binding_lang_of(dst_version_id);
        if src_lang != dst_lang {
            return Err(format!(
                "源版本与目标版本语言不一致（{} → {}），不能迁移页面",
                crate::store::badge_lang_name(&src_lang),
                crate::store::badge_lang_name(&dst_lang)
            ));
        }
        if page_ids.is_empty() {
            return Err("未选择页面".into());
        }
        // Entity addressing is the move's coordinate system:
        // a version still carrying id-less pages cannot take
        // part (the draft paths' standing refusal).
        if src.pages.iter().any(|p| p.id.is_empty()) || dst.pages.iter().any(|p| p.id.is_empty()) {
            return Err("版本页面尚未实体化，无法迁移页面".into());
        }
        // Occurrence-stable resolution of the moved set (the
        // remove path's discipline), kept in caller order:
        // `page_ids` IS the landing order of the moved block.
        let cur: Vec<String> = src.pages.iter().map(|p| p.id.clone()).collect();
        let mut used = vec![false; cur.len()];
        let mut picked: Vec<usize> = Vec::with_capacity(page_ids.len());
        for id in page_ids {
            match cur.iter().enumerate().find(|(i, c)| !used[*i] && *c == id) {
                Some((i, _)) => {
                    used[i] = true;
                    picked.push(i);
                }
                None => return Err("待迁移页面不全在源版本中，请刷新后重试".into()),
            }
        }
        if !same_version && picked.len() >= cur.len() {
            return Err("不能移出全部页面（源版本至少保留一页）".into());
        }
        // Landing position: cross-version it addresses the
        // target's current sequence; same-version it addresses
        // the sequence after the moved pages lift out.
        let dst_len = if same_version {
            cur.len() - picked.len()
        } else {
            dst.pages.len()
        };
        let pos = dst_pos.unwrap_or(dst_len);
        if pos > dst_len {
            return Err("插入位置越界".into());
        }
        // ---- build phase: no row is touched in this phase ----
        let src_singles = self.version_page_packages(&src)?;
        if src_singles.len() != cur.len() {
            return Err("源版本页面组包数量不一致，无法迁移".into());
        }
        let keep: Vec<usize> = (0..cur.len()).filter(|i| !used[*i]).collect();
        let pick = |pages: &[PageInfo]| -> Vec<PageInfo> {
            picked.iter().map(|&o| pages[o].clone()).collect()
        };
        let survivors = |pages: &[PageInfo]| -> Vec<PageInfo> {
            keep.iter().map(|&o| pages[o].clone()).collect()
        };
        let pick_s = |scripts: &[String]| -> Vec<String> {
            picked
                .iter()
                .map(|&o| scripts.get(o).cloned().unwrap_or_default())
                .collect()
        };
        let survivors_s = |scripts: &[String]| -> Vec<String> {
            keep.iter()
                .map(|&o| scripts.get(o).cloned().unwrap_or_default())
                .collect()
        };
        let moved_pages = pick(&src.pages);
        let moved_scripts = pick_s(&src.scripts);
        let moved_pkgs: Vec<Package> = picked.iter().map(|&o| src_singles[o].clone()).collect();
        let src_pages = survivors(&src.pages);
        let src_scripts = survivors_s(&src.scripts);
        let src_pkgs: Vec<Package> = keep.iter().map(|&o| src_singles[o].clone()).collect();
        // The target's new sequence: its own pages with the
        // moved block spliced in at `pos` (same-version: the
        // survivors with the block spliced back in).
        let (dst_pages, dst_scripts, dst_pkgs) = if same_version {
            let mut pages: Vec<PageInfo> = Vec::with_capacity(cur.len());
            pages.extend(src_pages[..pos].iter().cloned());
            pages.extend(moved_pages.iter().cloned());
            pages.extend(src_pages[pos..].iter().cloned());
            let mut scripts: Vec<String> = Vec::with_capacity(cur.len());
            scripts.extend(src_scripts[..pos].iter().cloned());
            scripts.extend(moved_scripts.iter().cloned());
            scripts.extend(src_scripts[pos..].iter().cloned());
            let mut pkgs: Vec<Package> = Vec::with_capacity(cur.len());
            pkgs.extend(src_pkgs[..pos].iter().cloned());
            pkgs.extend(moved_pkgs.iter().cloned());
            pkgs.extend(src_pkgs[pos..].iter().cloned());
            (pages, scripts, pkgs)
        } else {
            let dst_singles = self.version_page_packages(&dst)?;
            if dst_singles.len() != dst.pages.len() {
                return Err("目标版本页面组包数量不一致，无法迁移".into());
            }
            let mut pages: Vec<PageInfo> = Vec::with_capacity(dst.pages.len() + picked.len());
            pages.extend(dst.pages[..pos].iter().cloned());
            pages.extend(moved_pages.iter().cloned());
            pages.extend(dst.pages[pos..].iter().cloned());
            let mut scripts: Vec<String> = Vec::with_capacity(dst.pages.len() + picked.len());
            scripts.extend(dst.scripts[..pos.min(dst.scripts.len())].iter().cloned());
            scripts.extend(moved_scripts.iter().cloned());
            scripts.extend(dst.scripts[pos.min(dst.scripts.len())..].iter().cloned());
            let mut pkgs: Vec<Package> = Vec::with_capacity(dst_singles.len() + picked.len());
            pkgs.extend(dst_singles[..pos].iter().cloned());
            pkgs.extend(moved_pkgs.iter().cloned());
            pkgs.extend(dst_singles[pos..].iter().cloned());
            (pages, scripts, pkgs)
        };
        // Rebuild a version's fragment + search text from its
        // new package sequence (the reorder path's text
        // discipline: the text is rebuilt only when every page
        // re-reads cleanly, else the stored concatenation
        // stays). file_put is content-addressed file storage,
        // outside the database transaction by design.
        let rebuild = |pkgs: &[Package]| -> SResult<(String, Option<String>)> {
            let frag = crate::pptx::reassemble(pkgs)?;
            let hash = self.file_put(&frag.to_bytes()?)?;
            let text_all = pkgs
                .iter()
                .map(|pkg| -> Option<String> {
                    let slide = crate::pptx::slides(pkg).ok()?.into_iter().next()?;
                    let xml = pkg.get_text(&slide.part).ok()?;
                    Some(crate::text::slide_full_text(&xml))
                })
                .collect::<Option<Vec<_>>>()
                .map(|texts| texts.join("\n"));
            Ok((hash, text_all))
        };
        let (dst_hash, dst_text) = rebuild(&dst_pkgs)?;
        let (src_hash, src_text) = if same_version {
            (String::new(), None)
        } else {
            rebuild(&src_pkgs)?
        };
        // ---- binding remap plan ----
        // Per old slot of the source: its (version, new slot)
        // home after the move. Survivors stay; moved pages
        // re-home to the target at their landing slots.
        let mut src_slot_map: Vec<(String, i64)> = vec![(String::new(), -1); cur.len()];
        for (r, &o) in keep.iter().enumerate() {
            let ni = if same_version && r >= pos {
                r + picked.len()
            } else {
                r
            };
            src_slot_map[o] = (src_version_id.to_string(), ni as i64);
        }
        for (k, &o) in picked.iter().enumerate() {
            src_slot_map[o] = (dst_version_id.to_string(), (pos + k) as i64);
        }
        let dst_slot_map: Vec<i64> = (0..dst.pages.len())
            .map(|j| (j + if j >= pos { picked.len() } else { 0 }) as i64)
            .collect();
        let affected: Vec<PageBindingRec> = {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, unit_id, from_version_id, from_slot, to_version_id, to_slot, kind, author, created_ms, from_page_id, to_page_id, lang, sort FROM page_bindings WHERE from_version_id=?1 OR from_version_id=?2 OR to_version_id=?1 OR to_version_id=?2",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![src_version_id, dst_version_id], |r| {
                    Ok(PageBindingRec {
                        id: r.get(0)?,
                        unit_id: r.get(1)?,
                        from_version_id: r.get(2)?,
                        from_slot: r.get(3)?,
                        to_version_id: r.get(4)?,
                        to_slot: r.get(5)?,
                        kind: r.get(6)?,
                        author: r.get(7)?,
                        created_ms: r.get(8)?,
                        from_page_id: r.get(9)?,
                        to_page_id: r.get(10)?,
                        lang: r.get(11)?,
                        sort: r.get(12)?,
                    })
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            rows
        };
        struct BindingMove {
            id: String,
            from_version_id: String,
            from_slot: i64,
            to_version_id: String,
            to_slot: i64,
        }
        let mut binding_moves: Vec<BindingMove> = Vec::new();
        for b in &affected {
            let remap_side = |ver: &str, slot: i64| -> (String, i64) {
                if slot < 0 {
                    return (ver.to_string(), slot);
                }
                if ver == src_version_id {
                    match src_slot_map.get(slot as usize) {
                        Some(m) => m.clone(),
                        None => (ver.to_string(), slot),
                    }
                } else if ver == dst_version_id && !same_version {
                    match dst_slot_map.get(slot as usize) {
                        Some(&n) => (ver.to_string(), n),
                        None => (ver.to_string(), slot),
                    }
                } else {
                    (ver.to_string(), slot)
                }
            };
            let (fv, fs) = remap_side(&b.from_version_id, b.from_slot);
            let (tv, ts) = remap_side(&b.to_version_id, b.to_slot);
            if fv != b.from_version_id
                || fs != b.from_slot
                || tv != b.to_version_id
                || ts != b.to_slot
            {
                binding_moves.push(BindingMove {
                    id: b.id.clone(),
                    from_version_id: fv,
                    from_slot: fs,
                    to_version_id: tv,
                    to_slot: ts,
                });
            }
        }
        // ---- write phase: ONE transaction, row counts checked ----
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        {
            let write_version = |version_id: &str,
                                 pages: &[PageInfo],
                                 scripts: &[String],
                                 hash: &str,
                                 text_all: &Option<String>|
             -> SResult<()> {
                let pages_json = serde_json::to_string(pages).unwrap_or_default();
                let scripts_json = serde_json::to_string(scripts).unwrap_or_default();
                let n = match text_all {
                    Some(text) => tx
                        .execute(
                            "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4, text_all=?5, page_count=?6 WHERE id=?1",
                            params![version_id, pages_json, scripts_json, hash, text, pages.len() as i64],
                        )
                        .map_err(db_err)?,
                    None => tx
                        .execute(
                            "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4, page_count=?5 WHERE id=?1",
                            params![version_id, pages_json, scripts_json, hash, pages.len() as i64],
                        )
                        .map_err(db_err)?,
                };
                if n != 1 {
                    return Err("版本写入未生效，迁移已回滚".into());
                }
                Ok(())
            };
            if same_version {
                write_version(
                    src_version_id,
                    &dst_pages,
                    &dst_scripts,
                    &dst_hash,
                    &dst_text,
                )?;
            } else {
                write_version(
                    src_version_id,
                    &src_pages,
                    &src_scripts,
                    &src_hash,
                    &src_text,
                )?;
                write_version(
                    dst_version_id,
                    &dst_pages,
                    &dst_scripts,
                    &dst_hash,
                    &dst_text,
                )?;
            }
        }
        for u in &binding_moves {
            let n = tx
                .execute(
                    "UPDATE page_bindings SET from_version_id=?2, from_slot=?3, to_version_id=?4, to_slot=?5 WHERE id=?1",
                    params![
                        u.id,
                        u.from_version_id,
                        u.from_slot,
                        u.to_version_id,
                        u.to_slot
                    ],
                )
                .map_err(db_err)?;
            if n != 1 {
                return Err("绑定写入未生效，迁移已回滚".into());
            }
        }
        tx.commit().map_err(db_err)?;
        Ok(MoveReport {
            moved: picked.len(),
            src_version: src_version_id.to_string(),
            dst_version: dst_version_id.to_string(),
        })
    }

    /// Batched split move (deferred cut, the wall landing's
    /// per-page form): move ONE page each out of a source
    /// version into several EMPTY draft / working versions —
    /// the freshly-ensured receiving drafts of blocks the
    /// gesture just created — in ONE transaction. This is
    /// `move_version_pages` specialized to the shape that
    /// landing produces (every destination empty, every leg
    /// a single page landing at slot 0), so the source is
    /// disassembled and rewritten exactly once however many
    /// legs the gesture carries; the per-leg loop it
    /// replaces re-split and re-wrote the source for every
    /// page. Each destination's fragment is its page's own
    /// single package reassembled alone — the exact package
    /// list a per-leg move into an empty version builds —
    /// and the binding remap is the sequential composition
    /// of the per-leg remaps stated in one pass: a
    /// survivor's final slot is its rank among survivors, a
    /// moved page's home is (its leg's version, 0), and a
    /// destination's own pre-existing slots cannot exist
    /// (it was empty), so no destination-side map is
    /// needed. All-or-nothing: any validation or write
    /// failure rolls the whole batch back, source and
    /// destinations byte-identical. The report's
    /// `dst_version` is empty — the move has many
    /// destinations; `moved` counts the pages.
    pub fn move_version_pages_split(
        &self,
        src_version_id: &str,
        legs: &[(String, String)],
    ) -> SResult<MoveReport> {
        if legs.is_empty() {
            return Err("未选择页面".into());
        }
        let src = self.get_version(src_version_id)?;
        if src.status != "draft" && src.status != "working" {
            return Err("只有草稿版本可以移出页面（已发布版本不可改写）".into());
        }
        if src.pages.iter().any(|p| p.id.is_empty()) {
            return Err("版本页面尚未实体化，无法迁移页面".into());
        }
        // The language gate speaks the per-version model's
        // caliber (each version's OWN effective language,
        // binding_lang_of) — see move_version_pages for why
        // the renditions' langs are the wrong yardstick.
        let src_lang = self.binding_lang_of(src_version_id);
        // Every destination must exist, be an editable
        // surface of the source's language line, be EMPTY
        // (a fresh receiving draft), and be distinct from
        // the source and from one another.
        let mut dsts: Vec<VersionRec> = Vec::with_capacity(legs.len());
        for (dst_id, _) in legs {
            if dst_id == src_version_id {
                return Err("目标版本不能是源版本".into());
            }
            if dsts.iter().any(|d| &d.id == dst_id) {
                return Err("目标版本重复".into());
            }
            let dst = self.get_version(dst_id)?;
            if dst.status != "draft" && dst.status != "working" {
                return Err("只有草稿版本可以移入页面（已发布版本不可改写）".into());
            }
            if !dst.pages.is_empty() {
                return Err("目标版本不是空版本，不能批量移入".into());
            }
            let dst_lang = self.binding_lang_of(dst_id);
            if src_lang != dst_lang {
                return Err(format!(
                    "源版本与目标版本语言不一致（{} → {}），不能迁移页面",
                    crate::store::badge_lang_name(&src_lang),
                    crate::store::badge_lang_name(&dst_lang)
                ));
            }
            dsts.push(dst);
        }
        // Occurrence-stable resolution of the moved set
        // against the source, in caller order (the move
        // primitive's discipline): each leg names one page.
        let cur: Vec<String> = src.pages.iter().map(|p| p.id.clone()).collect();
        let mut used = vec![false; cur.len()];
        let mut picked: Vec<usize> = Vec::with_capacity(legs.len());
        for (_, page_id) in legs {
            match cur.iter().enumerate().find(|(i, c)| !used[*i] && *c == page_id) {
                Some((i, _)) => {
                    used[i] = true;
                    picked.push(i);
                }
                None => return Err("待迁移页面不全在源版本中，请刷新后重试".into()),
            }
        }
        if picked.len() >= cur.len() {
            return Err("不能移出全部页面（源版本至少保留一页）".into());
        }
        let keep: Vec<usize> = (0..cur.len()).filter(|i| !used[*i]).collect();
        // ---- build phase: the source is split ONCE ----
        let src_singles = self.version_page_packages(&src)?;
        if src_singles.len() != cur.len() {
            return Err("源版本页面组包数量不一致，无法迁移".into());
        }
        // The move primitive's rebuild discipline, verbatim:
        // fragment reassembled from the package sequence,
        // search text rebuilt only when every page re-reads
        // cleanly.
        let rebuild = |pkgs: &[Package]| -> SResult<(String, Option<String>)> {
            let frag = crate::pptx::reassemble(pkgs)?;
            let hash = self.file_put(&frag.to_bytes()?)?;
            let text_all = pkgs
                .iter()
                .map(|pkg| -> Option<String> {
                    let slide = crate::pptx::slides(pkg).ok()?.into_iter().next()?;
                    let xml = pkg.get_text(&slide.part).ok()?;
                    Some(crate::text::slide_full_text(&xml))
                })
                .collect::<Option<Vec<_>>>()
                .map(|texts| texts.join("\n"));
            Ok((hash, text_all))
        };
        let src_pkgs: Vec<Package> = keep.iter().map(|&o| src_singles[o].clone()).collect();
        let (src_hash, src_text) = rebuild(&src_pkgs)?;
        let src_pages: Vec<PageInfo> = keep.iter().map(|&o| src.pages[o].clone()).collect();
        let src_scripts: Vec<String> = keep
            .iter()
            .map(|&o| src.scripts.get(o).cloned().unwrap_or_default())
            .collect();
        let mut dst_built: Vec<(String, Option<String>)> = Vec::with_capacity(legs.len());
        for &o in &picked {
            dst_built.push(rebuild(&src_singles[o..o + 1])?);
        }
        // ---- binding remap plan (composed) ----
        // Per old slot of the source: its (version, new
        // slot) home after the whole batch. Only bindings
        // addressing the source can be affected — the
        // destinations did not exist when any binding was
        // written, and an empty destination's slot map is
        // the identity, exactly as in the per-leg remap.
        let mut src_slot_map: Vec<(String, i64)> = vec![(String::new(), -1); cur.len()];
        for (r, &o) in keep.iter().enumerate() {
            src_slot_map[o] = (src_version_id.to_string(), r as i64);
        }
        for (k, &o) in picked.iter().enumerate() {
            src_slot_map[o] = (legs[k].0.clone(), 0);
        }
        let affected: Vec<PageBindingRec> = {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, unit_id, from_version_id, from_slot, to_version_id, to_slot, kind, author, created_ms, from_page_id, to_page_id, lang, sort FROM page_bindings WHERE from_version_id=?1 OR to_version_id=?1",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![src_version_id], |r| {
                    Ok(PageBindingRec {
                        id: r.get(0)?,
                        unit_id: r.get(1)?,
                        from_version_id: r.get(2)?,
                        from_slot: r.get(3)?,
                        to_version_id: r.get(4)?,
                        to_slot: r.get(5)?,
                        kind: r.get(6)?,
                        author: r.get(7)?,
                        created_ms: r.get(8)?,
                        from_page_id: r.get(9)?,
                        to_page_id: r.get(10)?,
                        lang: r.get(11)?,
                        sort: r.get(12)?,
                    })
                })
                .map_err(db_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(db_err)?;
            rows
        };
        struct BindingMove {
            id: String,
            from_version_id: String,
            from_slot: i64,
            to_version_id: String,
            to_slot: i64,
        }
        let mut binding_moves: Vec<BindingMove> = Vec::new();
        for b in &affected {
            let remap_side = |ver: &str, slot: i64| -> (String, i64) {
                if slot < 0 {
                    return (ver.to_string(), slot);
                }
                if ver == src_version_id {
                    match src_slot_map.get(slot as usize) {
                        Some(m) => m.clone(),
                        None => (ver.to_string(), slot),
                    }
                } else {
                    (ver.to_string(), slot)
                }
            };
            let (fv, fs) = remap_side(&b.from_version_id, b.from_slot);
            let (tv, ts) = remap_side(&b.to_version_id, b.to_slot);
            if fv != b.from_version_id
                || fs != b.from_slot
                || tv != b.to_version_id
                || ts != b.to_slot
            {
                binding_moves.push(BindingMove {
                    id: b.id.clone(),
                    from_version_id: fv,
                    from_slot: fs,
                    to_version_id: tv,
                    to_slot: ts,
                });
            }
        }
        // ---- write phase: ONE transaction, row counts checked ----
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        {
            let write_version = |version_id: &str,
                                 pages: &[PageInfo],
                                 scripts: &[String],
                                 hash: &str,
                                 text_all: &Option<String>|
             -> SResult<()> {
                let pages_json = serde_json::to_string(pages).unwrap_or_default();
                let scripts_json = serde_json::to_string(scripts).unwrap_or_default();
                let n = match text_all {
                    Some(text) => tx
                        .execute(
                            "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4, text_all=?5, page_count=?6 WHERE id=?1",
                            params![version_id, pages_json, scripts_json, hash, text, pages.len() as i64],
                        )
                        .map_err(db_err)?,
                    None => tx
                        .execute(
                            "UPDATE versions SET pages_json=?2, scripts_json=?3, fragment_hash=?4, page_count=?5 WHERE id=?1",
                            params![version_id, pages_json, scripts_json, hash, pages.len() as i64],
                        )
                        .map_err(db_err)?,
                };
                if n != 1 {
                    return Err("版本写入未生效，迁移已回滚".into());
                }
                Ok(())
            };
            write_version(src_version_id, &src_pages, &src_scripts, &src_hash, &src_text)?;
            for (k, dst) in dsts.iter().enumerate() {
                let o = picked[k];
                let pages = vec![src.pages[o].clone()];
                let scripts = vec![src
                    .scripts
                    .get(o)
                    .cloned()
                    .unwrap_or_default()];
                let (hash, text) = &dst_built[k];
                write_version(&dst.id, &pages, &scripts, hash, text)?;
            }
        }
        for u in &binding_moves {
            let n = tx
                .execute(
                    "UPDATE page_bindings SET from_version_id=?2, from_slot=?3, to_version_id=?4, to_slot=?5 WHERE id=?1",
                    params![
                        u.id,
                        u.from_version_id,
                        u.from_slot,
                        u.to_version_id,
                        u.to_slot
                    ],
                )
                .map_err(db_err)?;
            if n != 1 {
                return Err("绑定写入未生效，迁移已回滚".into());
            }
        }
        tx.commit().map_err(db_err)?;
        Ok(MoveReport {
            moved: picked.len(),
            src_version: src_version_id.to_string(),
            dst_version: String::new(),
        })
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
