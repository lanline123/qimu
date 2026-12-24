//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    /// Full snapshot load: module + versions, the recycle
    /// bin, every version's language groups, and the shown
    /// version's pages (per-language counts included). `keep`
    /// is the previous snapshot whose session fields and
    /// still-valid selections carry over.
    pub(crate) fn load_canonical_snapshot(
        &mut self,
        unit_id: &str,
        keep: Option<&CanonicalUnit>,
    ) -> Result<CanonicalUnit, String> {
        // Face-level bin interception (line XT-6, gap G5):
        // the core's module read stays a raw loader (line
        // XT-1 left it so deliberately), so a module
        // standing in the module bin still answers the
        // detail read below — but its versions all sit in
        // the version bin, and the snapshot would present
        // an empty shell as if it were live stock. The
        // face refuses it here instead: an open lands the
        // not-found face with the bin named, and a reload
        // keeps the standing snapshot under the standing
        // failed-load discipline.
        if self
            .call_work("GET", "/v1/modules/trashed", None)
            .ok()
            .and_then(|v| {
                v.get("modules").and_then(Value::as_array).cloned()
            })
            .is_some_and(|rows| rows.iter().any(|m| s(m, "id") == unit_id))
        {
            return Err(tr("该模块已在回收站").to_string());
        }
        let resp = self
            .call_work("GET", &format!("/v1/modules/{unit_id}"), None)
            .map_err(|e| e.to_string())?;
        let module = resp.get("module").cloned().unwrap_or(Value::Null);
        if module.is_null() {
            return Err(tr("模块不存在").to_string());
        }
        let mut versions = canonical_versions_from(&resp);
        // Language groups per version (one bounded read per
        // version; a module's version count is small).
        for v in &mut versions {
            let vid = v.id.clone();
            if let Ok(lresp) = self.call_work(
                "GET",
                &format!("/v1/module-versions/{vid}"),
                None,
            ) {
                v.languages = canonical_languages_from(&lresp);
                // The version cards' presentation facts ride
                // the same read (line UD).
                v.page_counts = canonical_page_counts_from(&lresp);
                v.review_mark = canonical_review_mark_from(&lresp);
            }
        }
        let trashed = self
            .call_work(
                "GET",
                &format!("/v1/modules/{unit_id}/trashed-versions"),
                None,
            )
            .map(|r| canonical_versions_from(&r))
            .unwrap_or_default();
        // Import ledger + reference counts (ruling
        // 2026-12-21): the detail panel's data. A failed
        // read leaves None and the face renders without
        // the numbers — never blocked by them.
        let import_stats = self
            .call_work(
                "GET",
                &format!("/v1/modules/{unit_id}/import-stats"),
                None,
            )
            .ok()
            .map(|r| canonical_import_stats_from(&r));
        let mut cu = CanonicalUnit {
            found: true,
            load_error: String::new(),
            module,
            versions,
            number_undo_available: resp
                .get("number_undo_available")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            trashed,
            selected_version: None,
            pages: Vec::new(),
            pages_language: String::new(),
            pages_fallback: false,
            page_counts: Vec::new(),
            import_stats,
            dialog: None,
            purge_armed: None,
            clip_version_selection: Vec::new(),
            page_merge_pick: None,
            group_input: None,
            republish_prompt: None,
            edit_scope_pick: None,
            version_drag: None,
            number_prompt: None,
            version_move_pick: None,
            page_drag: None,
            selected_refs: Vec::new(),
            selection_group: String::new(),
            new_page_title: String::new(),
            ref_page_id: String::new(),
            new_language: String::new(),
            assembly_name: String::new(),
            version_name: String::new(),
            edit_title: String::new(),
            edit_desc: String::new(),
            edit_notes: String::new(),
            edit_content_size: None,
            edit_panel_scroll_pending: false,
            version_card_rects: HashMap::new(),
            translation_panel: None,
        };
        // The previous snapshot's selected version carries
        // FIRST, on its own: the pages fill below reads the
        // selection, so the pick must stand before it runs.
        if let Some(old) = keep {
            if let Some(id) = &old.selected_version {
                if cu.versions.iter().any(|v| &v.id == id) {
                    cu.selected_version = Some(id.clone());
                }
            }
        }
        if cu.selected_version.is_none() {
            // The default landing is the module's in-use
            // version (line VB, carried to the dual mode by
            // line YC): the pinned version while a pin
            // stands, the derived greatest formal otherwise.
            cu.selected_version =
                canonical_in_use_version(&cu.versions, canonical_pinned_in_use(&cu.module));
        }
        self.fill_canonical_pages(&mut cu);
        // The rest of the session carries only AFTER the
        // fill: `preserve_session_from` judges the page
        // editor dialog and the merge pick against the
        // fresh snapshot's pages, and before this line
        // those pages are still empty — carrying earlier
        // dropped the editor on every act reload, however
        // it was opened (line YA: the page cards' double
        // click fired, the act set the dialog, and this
        // same reload discarded it, so the panel never
        // rendered and the drill read as dead).
        if let Some(old) = keep {
            cu.preserve_session_from(old);
        }
        Ok(cu)
    }

    /// A snapshot pinned to one seat version (line WC):
    /// the #30 wall's view and export seats present the
    /// version the wall card resolves (the latest
    /// resolution, or the draft cover), which is not
    /// always the snapshot's default selection — load,
    /// then re-point the selection at the seat version
    /// and refill its pages through the same read the
    /// default selection spends. A seat version the
    /// module no longer holds leaves the default
    /// selection standing.
    pub(crate) fn canonical_snapshot_for_seat(
        &mut self,
        module_id: &str,
        version_id: &str,
    ) -> Option<CanonicalUnit> {
        let mut cu = self.load_canonical_snapshot(module_id, None).ok()?;
        if cu.selected_version.as_deref() != Some(version_id)
            && cu.versions.iter().any(|v| v.id == version_id)
        {
            cu.selected_version = Some(version_id.to_string());
            self.fill_canonical_pages(&mut cu);
        }
        Some(cu)
    }

    /// (Re)read the shown version's pages: counts for every
    /// language group of the version, rows for the shown one.
    /// The read asks for the global content-language preference
    /// (line L2 / spec SS2.2 — this face keeps no language
    /// of its own) and the route resolves it along the
    /// base-language chain; the version's first group remains
    /// only as the last resort when no preference is known.
    pub(super) fn fill_canonical_pages(&mut self, cu: &mut CanonicalUnit) {
        let Some(version) = cu.selected().cloned() else {
            cu.pages.clear();
            cu.page_counts.clear();
            return;
        };
        let requested = {
            let pref = self.pref_lang();
            if !pref.is_empty() {
                pref
            } else {
                version
                    .languages
                    .first()
                    .map(|g| g.language.clone())
                    .unwrap_or_default()
            }
        };
        cu.page_counts.clear();
        cu.pages.clear();
        cu.pages_language.clear();
        cu.pages_fallback = false;
        for group in &version.languages {
            let path = format!(
                "/v1/module-versions/{}/pages?language={}",
                version.id, group.language
            );
            match self.call_work("GET", &path, None) {
                Ok(resp) => {
                    let (resolved, fallback, pages) = canonical_pages_from(&resp);
                    cu.page_counts.push((group.language.clone(), pages.len()));
                    if group.language == requested && resolved == group.language {
                        cu.pages = pages;
                        cu.pages_language = resolved;
                        cu.pages_fallback = fallback;
                    }
                }
                Err(_) => {
                    cu.page_counts.push((group.language.clone(), 0));
                }
            }
        }
        // The requested language may not be a group of this
        // version at all: one resolved read names what the
        // base-language chain lands on (§3.3).
        if cu.pages_language.is_empty() && !requested.is_empty() {
            let path = format!(
                "/v1/module-versions/{}/pages?language={}",
                version.id, requested
            );
            if let Ok(resp) = self.call_work("GET", &path, None) {
                let (resolved, fallback, pages) = canonical_pages_from(&resp);
                cu.pages = pages;
                cu.pages_language = resolved;
                cu.pages_fallback = fallback;
            }
        }
    }

    /// Reload the canonical snapshot into the unit's frame
    /// (the reload_unit_detail canonical branch and the act
    /// runner both land here).
    pub(crate) fn reload_canonical_frame(&mut self, unit_id: &str) {
        let old_snapshot = match self.content.stack.top_mut() {
            ContentFrame::Unit(st) if st.unit_id == unit_id => st.canonical.take(),
            _ => None,
        };
        let loaded = self.load_canonical_snapshot(unit_id, old_snapshot.as_ref());
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.unit_id == unit_id {
                match loaded {
                    Ok(cu) => {
                        st.detail = canonical_detail_payload(&cu);
                        st.canonical = Some(cu);
                    }
                    Err(e) => {
                        // Keep the previous snapshot rather than
                        // blanking the face on a transient read
                        // failure.
                        match old_snapshot {
                            Some(old) => {
                                st.canonical = Some(old);
                            }
                            None => {
                                st.canonical = Some(CanonicalUnit::not_found(e));
                            }
                        }
                    }
                }
            }
        }
    }

    /// Reload the canonical snapshot of the unit frame
    /// named `unit_id`, wherever it stands in the content
    /// stack (line L3's language rebuild walks suspended
    /// frames too, not just the top one
    /// `reload_canonical_frame` serves). The landing
    /// discipline is the standing one's: the previous
    /// snapshot's session fields carry over through the
    /// load (the rebuild clears them first, so the cleared
    /// state is what carries), and a failed load puts the
    /// previous snapshot back rather than blanking the
    /// face — only a frame that never held a snapshot
    /// lands the not-found face.
    pub(crate) fn reload_canonical_frame_by_id(&mut self, unit_id: &str) {
        let mut taken: Option<CanonicalUnit> = None;
        for frame in self.content.stack.iter_mut() {
            if let ContentFrame::Unit(st) = frame {
                if st.unit_id == unit_id {
                    taken = st.canonical.take();
                    break;
                }
            }
        }
        let Some(old) = taken else {
            return;
        };
        match self.load_canonical_snapshot(unit_id, Some(&old)) {
            Ok(cu) => {
                let payload = canonical_detail_payload(&cu);
                for frame in self.content.stack.iter_mut() {
                    if let ContentFrame::Unit(st) = frame {
                        if st.unit_id == unit_id {
                            st.detail = payload.clone();
                            st.canonical = Some(cu);
                            break;
                        }
                    }
                }
            }
            Err(_) => {
                for frame in self.content.stack.iter_mut() {
                    if let ContentFrame::Unit(st) = frame {
                        if st.unit_id == unit_id {
                            st.canonical = Some(old);
                            break;
                        }
                    }
                }
            }
        }
    }

    /// Execute one deferred canonical act: the route call,
    /// its toast, and the snapshot reload that follows every
    /// successful write. Session-only acts mutate the drawn
    /// frame's snapshot directly (`st` — during the draw the
    /// frame is out of the stack, the standing reload
    /// discipline carries the rest).
    ///
    /// SEAM (page-reference spec 2026-12-06 §8.3/§12/§13.14):
    /// this runner is the ONE dispatch point for the
    /// canonical face's page-reference mutations
    /// (ReferencePage / RemoveReference / ReorderPages /
    /// AddPage). The unified Page Reference Operation
    /// Service has landed (line W): RemoveReference and
    /// ReorderPages run through it (and record history);
    /// ReferencePage / AddPage stay on their creation
    /// routes — creating a page or a first reference is not
    /// a clipboard operation. Copy / cut / paste / delete /
    /// undo / redo gestures funnel through the sibling
    /// runner `run_canonical_ref_act`, which never touches
    /// this face's dialog state.
    /// Merge `consumed_id` into `subject_id` (the subject
    /// survives, the consumed version is spent) — the one
    /// POST behind the version card's 合并到 menu, the
    /// card drag, and the toolbar's 发起合并 seat (toolbar
    /// fix 2026-12-12). Returns the receipt line; the
    /// caller reloads its face.
    pub(crate) fn merge_version_into(
        &mut self,
        subject_id: &str,
        consumed_id: &str,
    ) -> Result<String, String> {
        self.call_work(
            "POST",
            "/v1/module-versions/merge",
            Some(json!({
                "subject_version_id": subject_id,
                "consumed_version_ids": [consumed_id],
            })),
        )
        .map_err(|e| e.to_string())?;
        Ok(tr("已合并，被合并版本已消耗").to_string())
    }
}
