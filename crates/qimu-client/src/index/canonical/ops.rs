//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    pub(in crate::index) fn canonical_list_id(&self) -> crate::page_ref_state::ListId {
        canonical_list_id_for(
            &self.index.canonical_selected_id.clone().unwrap_or_default(),
            &self.index.canonical_branch,
        )
    }

    /// The language a newly created entry for `version_id`
    /// lands in (spec SS6; line L2 / audit G-11): the version's
    /// ACTUAL display language — the global content-language
    /// preference resolved through the base-language chain by
    /// the pages read. Empty when the preference chain resolves
    /// to no group of this version at all; callers then fall
    /// back to the version's first group as the creation record.
    pub(in crate::index) fn canonical_resolved_landing_language(&mut self, version_id: &str) -> String {
        let pref = self.pref_lang();
        if pref.is_empty() || version_id.is_empty() {
            return String::new();
        }
        let resp = self
            .call_work(
                "GET",
                &format!("/v1/module-versions/{version_id}/pages?language={pref}"),
                None,
            )
            .ok();
        canonical_landing_language(resp.as_ref())
    }

    /// Commit a full stored-entry set through the canonical
    /// commit door. Rows are built from stored entries verbatim
    /// (entry IDs ride along; the core keeps or mints them).
    pub(in crate::index) fn canonical_commit_entries(&mut self, index_id: &str, rows: Vec<Value>, message: &str) -> bool {
        let branch = self.index.canonical_branch.clone();
        let body = json!({ "message": message, "entries": rows });
        match self.call_work(
            "POST",
            &format!("/v1/module-indexes/{index_id}/branches/{branch}/commits"),
            Some(body),
        ) {
            Ok(_) => {
                self.invalidate_refs_cache();
                self.msg = "已提交".to_string();
                true
            }
            Err(e) => {
                self.msg = format!("提交失败：{e}");
                false
            }
        }
    }

    /// The 重选页面 finish (user rulings 2026-12-04
    /// 23:28 / 2026-12-11): commit the seed index's entry
    /// set to EXACTLY the session's final picks, in pick
    /// order (the bar's reorder is the order). A pick
    /// whose slot a current stored entry still holds is
    /// that entry surviving — its row goes back verbatim,
    /// entry_id and policy untouched （未下钻的存活条目
    /// 原样保留）. Every other pick is newly joining (a
    /// wall toggle, or a #31 drill's chosen version) and
    /// lands by the landing rule: the module's latest
    /// formal builds a follow-latest entry, an older
    /// formal pins — so a drill that confirms the latest
    /// version returns to #30 as a latest pick, never a
    /// fixed pin of the newest number. Dropped picks
    /// simply leave the set. The build is whole-order: a
    /// slot collision inside the final set, or a pick
    /// with no formal version / no usable language,
    /// refuses the whole confirm with nothing written
    /// and the session standing for correction.
    pub(in crate::index) fn canonical_reselect_finish(&mut self) -> bool {
        let Some(session) = self.build_index.clone() else {
            return false;
        };
        let Some(seed) = session.reselect.clone() else {
            return false;
        };
        let before = match self.call_work("GET",
            &format!("/v1/module-indexes/{}/branches/{}", seed.index_id, seed.branch), None)
            .and_then(|head| head["stored_entries"].as_array().cloned().ok_or_else(|| "缺少索引原始条目".to_string())) {
            Ok(before) => before,
            Err(e) => {
                self.msg = format!("读取索引失败，草稿已保留：{e}");
                return false;
            }
        };
        if before != seed.entries {
            self.msg = "索引已更新，未覆盖新内容。请先核对分支再重新选页。".into();
            return false;
        }
        let mut used = vec![false; before.len()];
        let mut rows: Vec<Value> = Vec::with_capacity(session.picks.len());
        let mut slots: Vec<(String, String)> = Vec::with_capacity(session.picks.len());
        for pick in &session.picks {
            let slot = canonical_pick_slot(&pick.module_id, pick.version_id.as_deref());
            let surviving = before.iter().enumerate().find(|(i, entry)| {
                // Reselect lists versions. Preserve individual page entries
                // of that version in their original occurrence order.
                !used[*i] && (canonical_stored_entry_slot(entry) == slot
                    || (qimu_core::module_model::entry_single_page(&s(entry, "entry_json")).is_some()
                        && pick.version_id.as_deref() == Some(s(entry, "version_id").as_str())
                        && canonical_entry_module_id(entry) == pick.module_id))
            });
            if let Some((i, entry)) = surviving {
                used[i] = true;
                slots.push(canonical_stored_entry_slot(entry));
                rows.push(canonical_commit_row(entry));
                continue;
            }
            let detail = self
                .call_work("GET", &format!("/v1/modules/{}", pick.module_id), None)
                .ok();
            let versions = detail
                .as_ref()
                .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            let chosen = match &pick.version_id {
                Some(version_id) => Some(version_id.clone()),
                None => canonical_latest_formal(&versions),
            };
            let Some(chosen) = chosen else {
                self.msg = "重选失败：所选模块暂无正式版".to_string();
                return false;
            };
            let mut language = self.canonical_resolved_landing_language(&chosen);
            if language.is_empty() {
                language = self
                    .call_work("GET", &format!("/v1/module-versions/{chosen}"), None)
                    .ok()
                    .and_then(|v| {
                        v.get("languages")
                            .and_then(Value::as_array)
                            .and_then(|ls| ls.first())
                            .map(|l| s(l, "language"))
                    })
                    .unwrap_or_default();
            }
            let Some(row) = canonical_pick_entry(&versions, pick.version_id.as_deref(), &language) else {
                self.msg = "重选失败：所选版本不可用或没有可用语言".to_string();
                return false;
            };
            slots.push(canonical_entry_slot(&pick.module_id, &chosen, &s(&row, "policy_json")));
            rows.push(row);
        }
        if canonical_first_slot_collision(&[], &slots).is_some() {
            self.msg =
                "重选失败：所选条目中有重复的版本槽（同一模块的保持最新、或同一版本，只能选一次）"
                    .to_string();
            return false;
        }
        let count = rows.len();
        if !self.canonical_commit_entries_on(&seed.index_id, &seed.branch, rows, "重选页面") {
            return false;
        }
        let after = self.canonical_stored_entries_on(&seed.index_id, &seed.branch);
        self.canonical_record_entry_history(vec![(
            seed.index_id.clone(),
            seed.branch.clone(),
            before,
            after,
        )]);
        self.msg = format!("已重选页面：索引现有 {count} 条");
        true
    }

    /// THE create-an-index write path (operation-layer
    /// rule: same end effect, one implementation): its
    /// caller is the build session's finish (line XN-1);
    /// the one-step create dialog's confirm ran this same
    /// road until line XN-4 retired that face. The name is the
    /// caller's already-validated draft; `picks` are
    /// prepared one by one BEFORE any write — the module's
    /// versions, then the landing language the pick's
    /// anchor version resolves to (the global preference
    /// through the base-language chain; the version's
    /// first group only when the chain resolves to no
    /// group at all) — and the pure build then validates
    /// the WHOLE selection at once: a slot collision
    /// inside it, or a pick that builds no row, fails the
    /// creation with nothing written anywhere.
    ///
    /// The create itself carries name + folder landing
    /// only — no group, no scope (ruling 2026-12-06
    /// 11:00). The local dispatch answers it in the local
    /// library; with the library closed the seat refuses
    /// it in local words. It never lands on a server.
    ///
    /// Returns true when the index stands created with
    /// its first commit (the caller then retires its own
    /// draft state). A first commit that fails after the
    /// create returns false and the session keeps the
    /// created shell (`pending_shell`): finishing again
    /// reuses that shell — applying any name/folder edits
    /// made since — instead of minting a second empty
    /// index, and recognises a first commit that landed
    /// while the client read a failure.
    pub(in crate::index) fn canonical_perform_create_index(
        &mut self,
        name: &str,
        folder: &str,
        picks: &[CanonicalPick],
    ) -> bool {
        let mut prepared: Vec<(CanonicalPick, Vec<Value>, String)> =
            Vec::with_capacity(picks.len());
        for pick in picks {
            let detail = self
                .call_work("GET", &format!("/v1/modules/{}", pick.module_id), None)
                .ok();
            let versions = detail
                .as_ref()
                .and_then(|d| d.get("versions").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            let anchor = match &pick.version_id {
                Some(version_id) => Some(version_id.clone()),
                None => canonical_latest_formal(&versions),
            };
            let mut language = anchor
                .as_deref()
                .map(|a| self.canonical_resolved_landing_language(a))
                .unwrap_or_default();
            if language.is_empty() {
                if let Some(anchor) = &anchor {
                    language = self
                        .call_work("GET", &format!("/v1/module-versions/{anchor}"), None)
                        .ok()
                        .and_then(|v| {
                            v.get("languages")
                                .and_then(Value::as_array)
                                .and_then(|ls| ls.first())
                                .map(|l| s(l, "language"))
                        })
                        .unwrap_or_default();
                }
            }
            prepared.push((pick.clone(), versions, language));
        }
        let rows = match canonical_create_entries(&prepared) {
            Ok(rows) => rows,
            Err(e) => {
                self.msg = format!("创建失败：{e}");
                return false;
            }
        };
        if let Some(id) = self.build_index.as_ref().and_then(|x| x.pending_shell.clone()) {
            // Name/folder edits made after the shell was
            // created ride the retry through the standing
            // update door, preserving the shell's note —
            // never silently dropped for the first values.
            match self.call_work("GET", &format!("/v1/module-indexes/{id}"), None) {
                Ok(v) => {
                    let record = &v["index"];
                    if s(record, "name") != name || s(record, "folder_id") != folder {
                        let body =
                            canonical_index_update_body(name, folder, &s(record, "note"));
                        if let Err(e) = self.call_work(
                            "PUT",
                            &format!("/v1/module-indexes/{id}"),
                            Some(body),
                        ) {
                            self.msg =
                                format!("索引名称/文件夹更新失败，已保留选择：{e}");
                            return false;
                        }
                    }
                }
                Err(e) => {
                    self.msg = format!("已建索引暂时不可读，已保留选择：{e}");
                    return false;
                }
            }
            let url = format!("/v1/module-indexes/{id}/branches/main");
            match self.call_work("GET", &url, None) {
                Ok(v) if v["head"].is_null() => {
                    self.index.canonical_wall_selected_id = Some(id.clone());
                    self.note_recent("index", &id, name, "");
                    self.index.canonical_selected_id = Some(id.clone());
                    self.index.route_to(IndexPage::Details);
                    self.index.canonical_branch = "main".into();
                    let ok = self.canonical_commit_entries(&id, rows, "重试创建索引");
                    if ok {
                        self.msg = "索引已创建".to_string();
                    }
                    return ok;
                }
                Ok(v) => {
                    // The first commit may have landed while
                    // the client read a failure: the same
                    // entry set (version, language, policy,
                    // in order) already on the head is that
                    // commit, and the finish succeeds
                    // instead of refusing forever.
                    let stored = v["stored_entries"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                    let landed = stored.len() == rows.len()
                        && stored.iter().zip(rows.iter()).all(|(a, b)| {
                            s(a, "version_id") == s(b, "version_id")
                                && s(a, "language") == s(b, "language")
                                && s(a, "policy_json") == s(b, "policy_json")
                        });
                    if landed {
                        self.index.canonical_wall_selected_id = Some(id.clone());
                        self.note_recent("index", &id, name, "");
                        self.index.canonical_selected_id = Some(id.clone());
                        self.index.route_to(IndexPage::Details);
                        self.index.canonical_branch = "main".into();
                        self.msg = "索引已创建".to_string();
                        return true;
                    }
                    self.msg =
                        "索引已变更，已保留选择；请核对该索引，或取消本次新建后在其内继续"
                            .into();
                    return false;
                }
                Err(e) => {
                    self.msg = format!("索引暂时不可读，已保留选择：{e}");
                    return false;
                }
            }
        }
        let body = canonical_create_index_body(name, folder);
        match self.call_work("POST", "/v1/module-indexes", Some(body)) {
            Ok(v) => {
                let id = v.get("index").map(|ix| s(ix, "id")).unwrap_or_default();
                if id.is_empty() {
                    self.msg = "索引已创建".to_string();
                    return true;
                }
                self.index.canonical_wall_selected_id = Some(id.clone());
                self.note_recent("index", &id, name, "");
                self.index.canonical_selected_id = Some(id.clone());
                self.index.route_to(IndexPage::Details);
                // A fresh index has main alone (line YT): it
                // opens on main whatever branch a previous
                // workspace left standing.
                self.index.canonical_branch = "main".to_string();
                self.page_ref.target.leave_workspace();
                if rows.is_empty() {
                    self.msg = "索引已创建".to_string();
                } else if self.canonical_commit_entries(&id, rows, "创建索引") {
                    self.msg = "索引已创建".to_string();
                } else {
                    if let Some(session) = self.build_index.as_mut() {
                        session.pending_shell = Some(id);
                    }
                    self.msg = format!("索引已建，已保留所选条目。再次完成可重试。{}", self.msg);
                    return false;
                }
                true
            }
            Err(e) => {
                self.msg = format!("创建索引失败：{e}");
                false
            }
        }
    }

    /// The stored entries of one branch head, read without
    /// this face's presentation-language shaping (the plain
    /// branch GET the cross-index move's source verification
    /// already uses). After a commit this is the head as it
    /// actually landed — the entry IDs the core minted are in
    /// it — which is what a history record must carry. The
    /// template copy reads a template's main head through
    /// this same door (line YW, index/template.rs).
    pub(in crate::index) fn canonical_stored_entries_on(
        &mut self,
        index_id: &str,
        branch: &str,
    ) -> Vec<Value> {
        let head = self
            .call_work(
                "GET",
                &format!("/v1/module-indexes/{index_id}/branches/{branch}"),
                None,
            )
            .ok();
        head.as_ref()
            .and_then(|h| h.get("stored_entries").and_then(Value::as_array).cloned())
            .unwrap_or_default()
    }

    /// Record one landed entry operation in the app-level
    /// history (line G9): `changes` are (index, branch, before
    /// rows, after rows) in stored-entry shape, the after rows
    /// re-read from the head as committed. One call per user
    /// operation — a cross-index move passes both sets and
    /// becomes ONE history entry on the shared stack, next to
    /// the page-reference records; there is no second history.
    /// A change whose before equals its after is not recorded.
    pub(in crate::index) fn canonical_record_entry_history(
        &self,
        changes: Vec<(String, String, Vec<Value>, Vec<Value>)>,
    ) {
        let sets: Vec<crate::page_history::IndexEntrySetChange> = changes
            .into_iter()
            .map(|(index_id, branch, before, after)| {
                crate::page_history::IndexEntrySetChange {
                    index_id,
                    branch,
                    before: before.iter().map(canonical_history_entry).collect(),
                    after: after.iter().map(canonical_history_entry).collect(),
                }
            })
            .collect();
        if sets.iter().all(|set| set.before == set.after) {
            return;
        }
        crate::page_history::PAGE_REF_HISTORY
            .lock()
            .unwrap()
            .record(crate::page_history::RefOpRecord::Entries { sets });
    }

    /// The wall card facts for one index (line UC): the
    /// cover version — the index's first entry as resolved
    /// for the presentation language — and the entry count.
    /// The derivation reads the same branch head the
    /// working face renders from; the memo in IndexState
    /// keeps it off the per-frame path: the light branches
    /// read names the standing head, and only a head that
    /// has moved past the memoized fact pays the full
    /// resolved read again. The caller owns the memo's
    /// (branch, language) key — this method trusts it.
    pub(super) fn canonical_wall_fact(&mut self, index_id: &str) -> CanonicalWallFact {
        let branch = self.index.canonical_branch.clone();
        let branches = self
            .call_work(
                "GET",
                &format!("/v1/module-indexes/{index_id}/branches"),
                None,
            )
            .ok();
        let head_now = branches
            .as_ref()
            .and_then(|v| v.get("branches").and_then(Value::as_array).cloned())
            .unwrap_or_default()
            .iter()
            .find(|b| b.get(0).and_then(Value::as_str) == Some(branch.as_str()))
            .and_then(|b| b.get(1).and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default();
        if let Some(fact) = self.index.canonical_wall_facts.get(index_id) {
            if fact
                .retry_after
                .is_some_and(|after| std::time::Instant::now() < after)
            {
                return fact.clone();
            }
            if fact.head_commit_id == head_now && fact.retry_after.is_none() {
                return fact.clone();
            }
        }
        let lang = self.pref_lang();
        let mut head_path = format!("/v1/module-indexes/{index_id}/branches/{branch}?wall=1");
        if !lang.is_empty() {
            head_path.push_str(&format!("&language={lang}"));
        }
        let head = self.call_work("GET", &head_path, None).ok();
        let entries = head
            .as_ref()
            .and_then(|h| h.get("entries").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let first = entries.first();
        // The cover slot is validated against the first
        // entry's resolved page count (one pages read, only
        // when the entry carries a custom order and only on
        // the memo-miss path this function already pays).
        let cover_page = first
            .filter(|e| s(e, "entry_json").contains("page_order") || s(e, "entry_json").contains("single_page"))
            .map(|e| {
                let count = head.as_ref().and_then(|v| v["first_page_count"].as_u64())
                    .map(|n| n as usize)
                    .unwrap_or_else(|| self.call_work(
                        "GET",
                        &format!(
                            "/v1/module-versions/{}/pages?language={}",
                            s(e, "version_id"),
                            s(e, "language")
                        ),
                        None,
                    )
                    .ok()
                    .and_then(|v| v.get("pages").and_then(Value::as_array).map(|a| a.len()))
                    .unwrap_or(0));
                qimu_core::module_model::entry_cover_slot(&s(e, "entry_json"), count)
            })
            .unwrap_or(0);
        let fact = CanonicalWallFact {
            head_commit_id: head_now,
            cover_page,
            cover_version_id: first.map(|e| s(e, "version_id")).unwrap_or_default(),
            entry_version_ids: entries
                .iter()
                .map(|e| s(e, "version_id"))
                .filter(|v| !v.is_empty())
                .collect(),
            entry_count: entries.len(),
            page_count: head.as_ref().and_then(|v| v["page_count"].as_i64()),
            fallback_languages: fallback_languages(&entries, &lang),
            // A failed head read caches as a short-lived
            // negative fact: not caching it at all made the
            // wall re-derive (branches probe + head read,
            // synchronous) for every listed index on every
            // frame while the read kept failing.
            retry_after: head.is_none().then(|| {
                std::time::Instant::now() + std::time::Duration::from_secs(5)
            }),
        };
        if head.is_some() {
            self.index.canonical_wall_facts.insert(index_id.to_string(), fact.clone());
        }
        fact
    }
}
