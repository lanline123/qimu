//! 索引详情：打开/加载、条目提交、版本切换与导出、详情主体（自 index.rs 纯搬移）。

use super::*;

impl App {
    pub(crate) fn open_index_detail(&mut self, index_id: &str) {
        // The branch carries over from the previously open index,
        // as it did when branch was a page-level field.
        let branch = match self.index.stack.top() {
            IndexFrame::Detail(d) => d.branch.clone(),
            _ => String::new(),
        };
        self.open_index_detail_as(index_id, branch);
    }

    /// Open from the overview wall goes through here with branch
    /// "main": the old overview double-click reset the branch
    /// selector before opening.
    pub(crate) fn open_index_detail_as(&mut self, index_id: &str, branch: String) {
        // Async P1-B (DESIGN §1.4 A class): the detail read
        // rides the TaskManager — the frame is pushed at once
        // over an empty detail (the detail page's own empty
        // state is the loading face) and `on_index_read_landed`
        // completes it. The outcome set is the synchronous
        // open's: success drills in with the payload; failure
        // retires the frame, stays on the overview and reports
        // 打开索引失败 — only the wait moved off the frame
        // thread.
        let mut st = IndexDetailState::new(index_id, branch);
        let b = if st.branch.is_empty() {
            "main".to_string()
        } else {
            st.branch.clone()
        };
        st.open_in_flight = true;
        self.index.stack.pop_to(0);
        self.index.stack.push(IndexFrame::Detail(st));
        self.submit_index_detail_read(
            RemoteKind::IndexOpenDetail,
            index_id,
            &format!("/v1/indexes/{index_id}?branch={}", query_component(&b)),
        );
    }

    /// Submit one index detail GET through the TM, running
    /// a submission-point refusal (backoff gate / no lawful
    /// landing) through the fill-in at once — the refusal is
    /// the read's failure verdict, worded by the gate itself.
    fn submit_index_detail_read(&mut self, kind: RemoteKind, index_id: &str, path: &str) {
        match self.remote_submit_work_get(kind, index_id, path.to_string()) {
            SubmitResult::Flight(_) => {}
            SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                self.on_index_read_landed(RemoteEvent {
                    token: 0,
                    kind,
                    res_key: index_id.to_string(),
                    session_gen: self.session_gen,
                    knocked: false,
                    outcome: Err(fail),
                });
            }
        }
    }

    pub(crate) fn remember_index_tags(&mut self, id: &str, detail: &Value) {
        let tags = detail["tags"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        self.index_search_tags
            .insert(id.into(), tags.iter().map(|tag| s(tag, "name")).collect());
        let latest = tags
            .iter()
            .filter(|tag| tag["branch"] == "main")
            .filter_map(|tag| tag["name"].as_str())
            .max_by_key(|name| semver_key(name));
        if let Some(name) = latest {
            self.index_tags.insert(id.into(), name.into());
        } else {
            self.index_tags.remove(id);
        }
    }

    pub(crate) fn load_index_detail(&mut self) {
        let (id, branch) = match self.index.stack.top() {
            IndexFrame::Detail(d) => (
                d.index_id.clone(),
                if d.branch.is_empty() {
                    "main".to_string()
                } else {
                    d.branch.clone()
                },
            ),
            _ => return,
        };
        // Async P1-B: the standing detail stays on screen
        // while the re-read is in flight; the fill-in swaps
        // the payload and re-runs the related load, exactly
        // the synchronous tail.
        self.submit_index_detail_read(
            RemoteKind::IndexLoadDetail,
            &id,
            &format!("/v1/indexes/{id}?branch={}", query_component(&branch)),
        );
    }

    pub(super) fn change_index_branch(&mut self, branch: String) {
        let IndexFrame::Detail(st) = self.index.stack.top() else {
            return;
        };
        let id = st.index_id.clone();
        // Async P1-B: the switch lands with the read — the
        // frame keeps standing on the old branch until the
        // fill-in applies the pair (branch + detail + the
        // selection clears) atomically, as the synchronous
        // version did on its success arm.
        if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
            st.branch_pending = Some(branch.clone());
        }
        self.submit_index_detail_read(
            RemoteKind::IndexBranchDetail,
            &id,
            &format!("/v1/indexes/{id}?branch={}", query_component(&branch)),
        );
    }

    /// Attachments, per-rendition version prefetch, commits and
    /// exports for the open index (split out of load_index_detail
    /// so open_index_detail can load the detail before drilling in).
    pub(crate) fn load_index_related(&mut self, id: &str) {
        let branch = match self.index.stack.top() {
            IndexFrame::Detail(d) if d.branch.is_empty() => "main".to_string(),
            IndexFrame::Detail(d) => d.branch.clone(),
            _ => "main".to_string(),
        };
        self.load_attachments(id);
        // prefetch version history per rendition for the quick-switch strips
        let detail = match self.index.stack.top() {
            IndexFrame::Detail(d) => d.detail.clone(),
            _ => Value::Null,
        };
        let mut seen_units: Vec<String> = Vec::new();
        if let Some(arr) = detail.get("resolved_entries").and_then(|r| r.as_array()) {
            for re in arr {
                if let Some(e) = re.get("entry") {
                    let uid = s(e, "unit_id");
                    if !uid.is_empty() && !seen_units.contains(&uid) {
                        seen_units.push(uid);
                    }
                }
            }
        }
        // Async P1-B: the prefetch fans out — one TM flight
        // per unit, each fill-in folding its renditions into
        // the frame's maps (the maps are keyed by rendition,
        // so landing order cannot matter). The maps reset
        // here, at load time, as the synchronous version's
        // fresh maps did.
        if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
            d.unit_versions = Default::default();
            d.unit_rendition_lang = Default::default();
        }
        for uid in seen_units {
            let _ = self.remote_submit_work_get(
                RemoteKind::IndexRelatedUnit,
                &format!("{id}:{uid}"),
                format!("/v1/units/{uid}"),
            );
        }
        if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
            d.commits = None;
            d.exports = None;
            d.lineage = None;
            d.commit_graph = None;
            d.tag_snapshots.clear();
        }
        let _ = self.remote_submit_work_get(
            RemoteKind::IndexCommits,
            id,
            format!(
                "/v1/indexes/{id}/commits?branch={}",
                query_component(&branch)
            ),
        );
        let _ = self.remote_submit_work_get(
            RemoteKind::IndexExports,
            id,
            format!("/v1/exports?index_id={id}"),
        );
        // Every detail (re)load funnels through here
        // (open, reload, branch change): re-probe the
        // language switch for the fresh resolution — any
        // switched view dies with the reload it rode in
        // on (langswitch line B) — unless the reload is
        // an insert-class commit's (user ruling
        // 2026-12-04 01:43, 乙): its re-application debt
        // keeps the switch standing through the refresh,
        // and the tail below re-applies it.
        self.refresh_lang_switch();
        // Insert opening (user ruling 2026-12-04 01:43,
        // 乙): consume a standing re-application debt —
        // the fresh detail is in hand now, so re-run the
        // switch application for the language the wall
        // stands in; the new entries present by the same
        // switch rules and the wall never leaves its
        // language. A switch application already in flight
        // discharges the debt by itself (its landing
        // rebuilds the rows from this same fresh detail),
        // and a wall that no longer stands in the debt's
        // language has nothing to re-apply.
        let reapply = match self.index.stack.top_mut() {
            IndexFrame::Detail(d) => match d.lang_reapply.take() {
                Some(target)
                    if d.view_lang.as_deref() == Some(target.as_str())
                        && d.lang_apply_flight.is_none() =>
                {
                    Some(target)
                }
                _ => None,
            },
            _ => None,
        };
        if let Some(target) = reapply {
            self.apply_lang_switch(&target);
        }
    }

    /// The lang-resolve items for the open detail's
    /// current resolution (langswitch line B): one per
    /// resolved entry, in wall order — the entry's
    /// resolved version id plus its excerpt page ids when
    /// it carries an excerpt (the route's contract: pages
    /// omitted = the version's full page order). A row
    /// with no resolved version sends an empty id and
    /// resolves to `unavailable` in the outcome, aligned
    /// like every other row. A follow-latest entry flags
    /// itself (pin-by-number model, user ruling
    /// 2026-12-05 13:51): its presentation in any
    /// language is that language's own line head of the
    /// module, so the resolver must not walk the fed
    /// version's bindings for it.
    fn lang_switch_items(&self) -> Vec<Value> {
        let detail = match self.index.stack.top() {
            IndexFrame::Detail(d) => &d.detail,
            _ => return Vec::new(),
        };
        detail
            .get("resolved_entries")
            .and_then(|r| r.as_array())
            .map(|rows| {
                rows.iter()
                    .map(|row| {
                        let ver = row.get("resolved").cloned().unwrap_or(Value::Null);
                        let mut item = json!({ "version_id": s(&ver, "id") });
                        if row
                            .get("entry")
                            .and_then(|e| e.get("policy"))
                            .and_then(|p| p.as_str())
                            == Some("follow_latest")
                        {
                            item["follow_latest"] = json!(true);
                        }
                        if let Some(slots) = row
                            .get("entry")
                            .and_then(|e| e.get("excerpt_slots"))
                            .and_then(|x| x.as_array())
                            .filter(|a| !a.is_empty())
                        {
                            item["pages"] = Value::Array(slots.clone());
                        }
                        item
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// (Re)probe the open index's switchable languages
    /// and reset any switched view (langswitch line B).
    /// Runs from load_index_related, which every detail
    /// (re)load funnels through — a reload always lands
    /// back on the entries' own language (the switch is
    /// not remembered) and re-reads what can be switched
    /// to — with one ruled exception: an insert-class
    /// commit's reload carries a re-application debt
    /// (user ruling 2026-12-04 01:43, 乙), under which
    /// the switch stands and is re-applied instead. The probe is one local lang-resolve call per
    /// language on the global list: a call only walks the
    /// bindings of entries whose own language differs
    /// from its target, so the union of every call's
    /// available_langs is the full own ∪ bound set (an
    /// empty-target probe would report own languages
    /// only). A failed call marks the probe failed — the
    /// route is local-only, so a failure means the local
    /// library cannot serve the switch and the toolbar
    /// greys the button.
    pub(super) fn refresh_lang_switch(&mut self) {
        if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
            // Async P3: the refresh clears the switched view,
            // so it also voids any application in flight.
            // Insert opening (user ruling 2026-12-04 01:43,
            // 乙): while a re-application debt stands, the
            // switch is NOT cleared — the standing rows stay
            // up and load_index_related's tail re-runs the
            // application against the fresh detail.
            if d.lang_reapply.is_none() {
                d.switch_apply_seq += 1;
                d.lang_apply_flight = None;
                d.view_lang = None;
                d.switched_rows = None;
                d.switch_marks = Vec::new();
            }
            d.lang_auto_pref = false;
            d.switch_probe = None;
        }
        let items = self.lang_switch_items();
        if items.is_empty() {
            if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
                d.switch_probe = Some(Ok(Vec::new()));
            }
            return;
        }
        let items = Value::Array(items);
        // Async P1-B: the per-language probes ride the TM as
        // read-only work queries (the route is a computed
        // view, nothing is written); they land independently
        // into the frame's probe run and `assemble_lang_probe`
        // folds them when the last one arrives — walking the
        // priority order and stopping at the first failure,
        // exactly the synchronous loop's result.
        let codes = self.lang_priority_codes();
        let seq = match self.index.stack.top_mut() {
            IndexFrame::Detail(d) => {
                d.probe_seq += 1;
                d.probe_run = Some(LangProbeRun {
                    results: Default::default(),
                    pending: codes.len(),
                });
                d.probe_seq
            }
            _ => return,
        };
        if codes.is_empty() {
            if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
                d.probe_run = None;
                d.switch_probe = Some(Ok(Vec::new()));
            }
            return;
        }
        for code in &codes {
            let res_key = format!("{seq}:{code}");
            match self.remote_submit_work_query(
                RemoteKind::LangProbe,
                &res_key,
                "/v1/lang-resolve".to_string(),
                json!({ "lang": code, "items": items.clone() }),
            ) {
                SubmitResult::Flight(_) => {}
                SubmitResult::Gated(fail) | SubmitResult::Refused(fail) => {
                    self.on_index_read_landed(RemoteEvent {
                        token: 0,
                        kind: RemoteKind::LangProbe,
                        res_key,
                        session_gen: self.session_gen,
                        knocked: false,
                        outcome: Err(fail),
                    });
                }
            }
        }
    }

    /// Fold one probe run's landed legs into the frame's
    /// `switch_probe` (async P1-B): the synchronous probe
    /// loop's body, replayed over the collected outcomes in
    /// priority order — the union of available_langs and the
    /// per-language coverage counts are computed from the
    /// same payloads, and the first failure in priority
    /// order ends the walk with the probe failed, as the
    /// loop's break did.
    fn assemble_lang_probe(&mut self, run: LangProbeRun) {
        let mut langs: Vec<(String, Option<LangSwitchCounts>)> = Vec::new();
        let mut failure: Option<String> = None;
        for code in self.lang_priority_codes() {
            let out = match run.results.get(&code) {
                Some(Ok(v)) => v,
                Some(Err(e)) => {
                    failure = Some(e.clone());
                    break;
                }
                None => {
                    failure = Some(tr("语言探针未完成").to_string());
                    break;
                }
            };
            if let Some(av) = out.get("available_langs").and_then(|a| a.as_array()) {
                for c in av.iter().filter_map(|c| c.as_str()) {
                    if !langs.iter().any(|(x, _)| x.as_str() == c) {
                        langs.push((c.to_string(), None));
                    }
                }
            }
            // Coverage for THIS language's view, split by
            // outcome so the menu can name each kind on its
            // own: switched (bound), already standing in it
            // (kept — never folded into a covered number, so
            // a kept row whose stamp disagrees with its
            // pages cannot pass as switched), no usable
            // counterpart (missing — its scattered / marked
            // sub-kinds counted with the entry cards' own
            // priority, scattered first, so they partition
            // missing), and source version absent from the
            // local library (unavailable).
            let mut counts = LangSwitchCounts::default();
            if let Some(es) = out.get("entries").and_then(|e| e.as_array()) {
                for e in es {
                    match e.get("state").and_then(|s| s.as_str()).unwrap_or("") {
                        "bound" => counts.bound += 1,
                        "kept" => counts.kept += 1,
                        "unavailable" => counts.unavailable += 1,
                        "missing" => {
                            counts.missing += 1;
                            if e.get("scattered").and_then(|b| b.as_bool()) == Some(true) {
                                counts.scattered += 1;
                            } else if e
                                .get("pairs")
                                .and_then(|p| p.as_array())
                                .map(|ps| {
                                    ps.iter().any(|p| {
                                        p.get("marked_missing").and_then(|b| b.as_bool())
                                            == Some(true)
                                    })
                                })
                                .unwrap_or(false)
                            {
                                counts.marked += 1;
                            }
                        }
                        _ => {}
                    }
                }
            }
            if let Some(slot) = langs
                .iter_mut()
                .find(|(x, _)| x.as_str() == code.as_str())
            {
                slot.1 = Some(counts);
            }
        }
        // Preference-driven first presentation (user ruling
        // 2026-12-04): a freshly probed load whose standing
        // language is not the global preference presents IN
        // the preference language when at least one entry
        // can stand in it (bound or kept in the probe's
        // counts for it) — the same application a manual
        // Swap pick submits, fired once per load: the flag
        // rides the frame and refresh_lang_switch resets it
        // with the rest of the switch state. A load where
        // nothing can stand in the preference stays on the
        // original presentation (every row would only carry
        // a missing mark); the manual menu still offers the
        // language. A manual switch back to the origin
        // promotes the origin in the same pick, so the next
        // load's preference IS the origin and this never
        // fights the user.
        let pref = self.lang_priority_codes().into_iter().next();
        let origin = self.idx_origin_lang();
        let mut auto_pick: Option<String> = None;
        if failure.is_none() {
            if let Some(p) = &pref {
                if *p != origin {
                    if let Some((_, Some(c))) =
                        langs.iter().find(|(code, _)| code == p)
                    {
                        if c.bound + c.kept > 0 {
                            auto_pick = Some(p.clone());
                        }
                    }
                }
            }
        }
        if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
            if auto_pick.is_some() {
                d.lang_auto_pref = true;
            }
            d.switch_probe = Some(match failure {
                Some(e) => Err(e),
                None => Ok(langs),
            });
        }
        if let Some(p) = auto_pick {
            self.apply_lang_switch(&p);
        }
    }

    /// The index surfaces' TM fill-in (async P1-B): every
    /// index first-read kind lands here. Each arm re-checks
    /// that the frame it was submitted for is still the one
    /// standing (same index, still in the state the read was
    /// feeding) before applying — a read whose page has
    /// closed or moved on is dropped, never applied to a
    /// different page.
    pub(crate) fn on_index_read_landed(&mut self, ev: RemoteEvent) {
        match ev.kind {
            RemoteKind::IndexOpenDetail => {
                let id = ev.res_key.clone();
                match ev.outcome {
                    Ok(v) => {
                        let mut landed = false;
                        if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
                            if d.index_id == id && d.open_in_flight {
                                d.detail = v.clone();
                                d.open_in_flight = false;
                                landed = true;
                            }
                        }
                        if landed {
                            let idx = v.get("index").cloned().unwrap_or(json!({}));
                            self.remember_index_tags(&id, &v);
                            self.load_index_related(&id);
                            self.note_recent("index", &id, &s(&idx, "name"), "");
                        }
                    }
                    Err(e) => {
                        let mut retired = false;
                        if matches!(self.index.stack.top(), IndexFrame::Detail(d) if d.index_id == id && d.open_in_flight)
                        {
                            self.index.stack.pop();
                            retired = true;
                        } else {
                            for frame in self.index.stack.iter_mut() {
                                if let IndexFrame::Detail(d) = frame {
                                    if d.index_id == id && d.open_in_flight {
                                        d.open_in_flight = false;
                                        retired = true;
                                    }
                                }
                            }
                        }
                        if retired {
                            self.msg = format!("打开索引失败：{}", e.into_string());
                        }
                    }
                }
            }
            RemoteKind::IndexLoadDetail => {
                let id = ev.res_key.clone();
                let standing = matches!(self.index.stack.top(), IndexFrame::Detail(d) if d.index_id == id);
                if !standing {
                    return;
                }
                match ev.outcome {
                    Ok(v) => {
                        if let IndexFrame::Overview(overview) = self.index.stack.root_mut() {
                            overview.graphs = None;
                        }
                        self.remember_index_tags(&id, &v);
                        if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
                            d.detail = v;
                        }
                        self.load_index_related(&id);
                    }
                    Err(e) => self.msg = format!("打开索引失败：{}", e.into_string()),
                }
            }
            RemoteKind::IndexBranchDetail => {
                let id = ev.res_key.clone();
                let standing = matches!(self.index.stack.top(), IndexFrame::Detail(d) if d.index_id == id && d.branch_pending.is_some());
                if !standing {
                    return;
                }
                match ev.outcome {
                    Ok(detail) => {
                        if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                            if let Some(branch) = st.branch_pending.take() {
                                st.branch = branch;
                            }
                            st.detail = detail;
                            st.selected_commit = None;
                            st.selected_tag = None;
                            st.tag_snapshots.clear();
                            st.snapshot = None;
                            st.compare = None;
                            st.compare_pick = None;
                            st.merge_dialog = None;
                        }
                        self.load_index_related(&id);
                    }
                    Err(e) => {
                        if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                            st.branch_pending = None;
                        }
                        self.msg = format!("切换分支失败：{}", e.into_string());
                    }
                }
            }
            RemoteKind::IndexRelatedUnit => {
                let Some((id, _uid)) = ev.res_key.split_once(':') else {
                    return;
                };
                let id = id.to_string();
                if let Ok(u) = ev.outcome {
                    if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
                        if d.index_id != id {
                            return;
                        }
                        if let Some(rends) = u.get("renditions").and_then(|r| r.as_array()) {
                            for r in rends {
                                let rid = r
                                    .get("rendition")
                                    .map(|x| s(x, "id"))
                                    .unwrap_or_default();
                                let birth_lang = r
                                    .get("rendition")
                                    .map(|x| s(x, "lang"))
                                    .unwrap_or_default();
                                d.unit_rendition_lang.insert(rid.clone(), birth_lang);
                                let mut vs: Vec<Value> = r
                                    .get("versions")
                                    .and_then(|v| v.as_array())
                                    .cloned()
                                    .unwrap_or_default()
                                    .into_iter()
                                    .filter(|v| {
                                        let st = s(v, "status");
                                        st.is_empty() || st == "normal"
                                    })
                                    .collect();
                                vs.sort_by(|a, b| {
                                    semver_key(&s(b, "semver")).cmp(&semver_key(&s(a, "semver")))
                                });
                                d.unit_versions.insert(rid, vs);
                            }
                        }
                    }
                }
            }
            RemoteKind::IndexCommits => {
                let id = ev.res_key.clone();
                if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
                    if d.index_id == id {
                        d.commits = ev.outcome.ok();
                    }
                }
            }
            RemoteKind::IndexExports => {
                let id = ev.res_key.clone();
                if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
                    if d.index_id == id {
                        d.exports = ev.outcome.ok();
                    }
                }
            }
            RemoteKind::LangProbe => {
                let Some((seq_s, code)) = ev.res_key.split_once(':') else {
                    return;
                };
                let Ok(seq) = seq_s.parse::<u64>() else {
                    return;
                };
                let code = code.to_string();
                let mut assembled: Option<LangProbeRun> = None;
                if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
                    if d.probe_seq != seq {
                        return;
                    }
                    let Some(run) = d.probe_run.as_mut() else {
                        return;
                    };
                    run.results.insert(
                        code,
                        ev.outcome.map_err(|e| e.into_string()),
                    );
                    run.pending = run.pending.saturating_sub(1);
                    if run.pending == 0 {
                        assembled = d.probe_run.take();
                    }
                }
                if let Some(run) = assembled {
                    self.assemble_lang_probe(run);
                }
            }
            _ => {}
        }
    }

    /// Whether the open index detail currently stands in
    /// a switched language view (langswitch line B): the
    /// read-only gate every index write path checks.
    pub(crate) fn idx_view_switched(&self) -> bool {
        matches!(self.index.stack.top(), IndexFrame::Detail(d) if d.view_lang.is_some())
    }

    /// The language the open detail's wall stands in
    /// before any switch (langswitch line B): the first
    /// entry's own line language under the #20.1.1 anchor
    /// caliber — its creation stamp when it carries one,
    /// else the language of the version it resolves to.
    /// The toolbar checks this language in the switch
    /// menu while unswitched.
    pub(crate) fn idx_origin_lang(&self) -> String {
        let detail = match self.index.stack.top() {
            IndexFrame::Detail(d) => &d.detail,
            _ => return "zh".to_string(),
        };
        if let Some(row) = detail
            .get("resolved_entries")
            .and_then(|r| r.as_array())
            .and_then(|rows| rows.first())
        {
            let entry = row.get("entry").cloned().unwrap_or(json!({}));
            let stamp = lang_code_client(&s(&entry, "lang"));
            if !stamp.is_empty() {
                return stamp;
            }
            let ver = row.get("resolved").cloned().unwrap_or(Value::Null);
            let birth = row.get("lang").and_then(|x| x.as_str()).unwrap_or("");
            return version_line_lang(&ver, birth);
        }
        "zh".to_string()
    }

    /// Switch the open detail's wall to `target`'s
    /// counterparts (langswitch line B): one local
    /// lang-resolve call, then the wall's rows are
    /// rebuilt — bound entries land on the counterpart's
    /// home version (fetched whole from its unit payload,
    /// the same shape the wall already renders), missing
    /// / kept / unavailable entries keep their original
    /// rows. Nothing is written anywhere: the detail
    /// payload itself is untouched, only the view rows
    /// and marks on the frame change. Interaction state
    /// that addressed the original rows (selection, drag,
    /// an armed removal, a name edit) is retired with the
    /// switch; the insert seams are not — they address
    /// the language-neutral entry sequence itself, whose
    /// positions the switch never changes, so a pinned
    /// seam and an armed strip choice stand across
    /// switches (user ruling 2026-12-04 01:43, 乙).
    pub(crate) fn apply_lang_switch(&mut self, target: &str) {
        // Async P3: the resolve + the bound rows' home-unit
        // GETs run as ONE TM pipeline (the whole batch is the
        // unit of presentation — the wall rebuilds atomically
        // when the pipeline lands, in
        // `on_lang_apply_index_landed`). The submission bumps
        // the frame's apply sequence and parks the flight
        // token on the frame; a superseded landing (another
        // switch, a clear, a probe refresh) recognizes itself
        // by the token and never lands (DESIGN §5.2).
        let items = self.lang_switch_items();
        let index_id = match self.index.stack.top_mut() {
            IndexFrame::Detail(d) => {
                d.switch_apply_seq += 1;
                d.index_id.clone()
            }
            _ => return,
        };
        match self.remote_submit_chain(
            RemoteKind::LangApplyIndex,
            &index_id,
            CallReq::LangApply {
                target: target.to_string(),
                items: Value::Array(items),
                published: false,
                priority_lang: String::new(),
            },
        ) {
            SubmitResult::Flight(token) => {
                if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
                    if d.index_id == index_id {
                        d.lang_apply_flight = Some((token, target.to_string()));
                    }
                }
            }
            SubmitResult::Refused(e) | SubmitResult::Gated(e) => {
                self.msg = format!("语言切换失败：{}", e.into_string());
            }
        }
    }

    /// The language-switch application's landing (async P3):
    /// the synchronous seat's post-resolve assembly, verbatim
    /// — the rows and marks are built purely from the landed
    /// resolve report and the frame's current detail, then
    /// applied to the frame in one write, exactly as the
    /// blocking chain applied them after its last GET.
    pub(crate) fn on_lang_apply_index_landed(&mut self, ev: RemoteEvent) {
        let (index_id, target) = match self.index.stack.top() {
            IndexFrame::Detail(d) => match &d.lang_apply_flight {
                Some((token, target)) if *token == ev.token => {
                    (d.index_id.clone(), target.clone())
                }
                _ => return,
            },
            _ => return,
        };
        if ev.res_key != index_id {
            return;
        }
        if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
            d.lang_apply_flight = None;
        }
        let (out, units) = match ev.outcome {
            Ok(report) => (
                report
                    .get("resolve")
                    .cloned()
                    .unwrap_or(Value::Null),
                report
                    .get("units")
                    .cloned()
                    .unwrap_or(Value::Null),
            ),
            Err(e) => {
                self.msg = format!("语言切换失败：{}", e.into_string());
                return;
            }
        };
        let detail = match self.index.stack.top() {
            IndexFrame::Detail(d) => d.detail.clone(),
            _ => return,
        };
        let orig_rows = detail
            .get("resolved_entries")
            .and_then(|r| r.as_array())
            .cloned()
            .unwrap_or_default();
        let results = out
            .get("entries")
            .and_then(|e| e.as_array())
            .cloned()
            .unwrap_or_default();
        let mut rows: Vec<Value> = Vec::new();
        let mut marks: Vec<LangSwitchMark> = Vec::new();
        for (pos, orig) in orig_rows.iter().enumerate() {
            let res = results.get(pos).cloned().unwrap_or(Value::Null);
            match res.get("state").and_then(|x| x.as_str()).unwrap_or("") {
                "bound" => {
                    let home = res.get("home").cloned().unwrap_or(Value::Null);
                    let hu = s(&home, "unit_id");
                    let hv = s(&home, "version_id");
                    // The pipeline fetched each distinct
                    // bound home unit once; an absent entry is
                    // a failed GET, which the synchronous seat
                    // read as a Null payload.
                    let payload = units.get(&hu).cloned().unwrap_or(Value::Null);
                    // The home version's whole object out
                    // of the unit payload (renditions →
                    // versions), plus its rendition's form.
                    let mut ver_found: Option<Value> = None;
                    let mut form = String::new();
                    if let Some(rends) = payload.get("renditions").and_then(|r| r.as_array()) {
                        for r in rends {
                            if let Some(vs) = r.get("versions").and_then(|v| v.as_array()) {
                                if let Some(v) = vs.iter().find(|v| s(v, "id") == hv) {
                                    ver_found = Some(v.clone());
                                    form = r
                                        .get("rendition")
                                        .map(|x| s(x, "form"))
                                        .unwrap_or_default();
                                    break;
                                }
                            }
                        }
                    }
                    match ver_found {
                        Some(ver) => {
                            let backtracked = res
                                .get("pairs")
                                .and_then(|p| p.as_array())
                                .map(|ps| {
                                    ps.iter().any(|p| {
                                        p.get("backtracked").and_then(|b| b.as_bool())
                                            == Some(true)
                                    })
                                })
                                .unwrap_or(false);
                            rows.push(json!({
                                "entry": res.get("entry").cloned().unwrap_or(json!({})),
                                "unit_name": self.unit_name(&hu),
                                "form": form,
                                "lang": target.as_str(),
                                "resolved": ver,
                                "substituted": false,
                            }));
                            marks.push(LangSwitchMark::Bound { backtracked });
                        }
                        // The core resolved the home from
                        // this same library, so a miss here
                        // is defensive only: keep the
                        // original row and mark it missing
                        // rather than dropping the entry.
                        None => {
                            rows.push(orig.clone());
                            marks.push(LangSwitchMark::Missing {
                                scattered: false,
                                marked: false,
                            });
                        }
                    }
                }
                "missing" => {
                    // Base-version fallback (user ruling
                    // 2026-12-05 01:37): when the binding
                    // set holds no member in the target
                    // language, core names the set's BASE
                    // version as the result's home — the row
                    // then presents the base version's
                    // content (fetched like a bound home)
                    // under a 缺译 mark. A missing result
                    // with no home keeps the standing shape:
                    // the original row under its mark.
                    let home = res.get("home").cloned().unwrap_or(Value::Null);
                    let hu = s(&home, "unit_id");
                    let hv = s(&home, "version_id");
                    let mut presented = false;
                    if !hu.is_empty() {
                        let payload = units.get(&hu).cloned().unwrap_or(Value::Null);
                        let mut ver_found: Option<Value> = None;
                        let mut form = String::new();
                        if let Some(rends) =
                            payload.get("renditions").and_then(|r| r.as_array())
                        {
                            for r in rends {
                                if let Some(vs) =
                                    r.get("versions").and_then(|v| v.as_array())
                                {
                                    if let Some(v) = vs.iter().find(|v| s(v, "id") == hv) {
                                        ver_found = Some(v.clone());
                                        form = r
                                            .get("rendition")
                                            .map(|x| s(x, "form"))
                                            .unwrap_or_default();
                                        break;
                                    }
                                }
                            }
                        }
                        if let Some(ver) = ver_found {
                            let entry_json =
                                res.get("entry").cloned().unwrap_or(json!({}));
                            let base_lang = s(&entry_json, "lang");
                            rows.push(json!({
                                "entry": entry_json,
                                "unit_name": self.unit_name(&hu),
                                "form": form,
                                "lang": if base_lang.is_empty() { target.as_str() } else { base_lang.as_str() },
                                "resolved": ver,
                                "substituted": false,
                            }));
                            marks.push(LangSwitchMark::Missing {
                                scattered: false,
                                marked: true,
                            });
                            presented = true;
                        }
                    }
                    if !presented {
                        rows.push(orig.clone());
                        let marked = res
                            .get("pairs")
                            .and_then(|p| p.as_array())
                            .map(|ps| {
                                ps.iter().any(|p| {
                                    p.get("marked_missing").and_then(|b| b.as_bool())
                                        == Some(true)
                                })
                            })
                            .unwrap_or(false);
                        marks.push(LangSwitchMark::Missing {
                            scattered: res
                                .get("scattered")
                                .and_then(|b| b.as_bool())
                                .unwrap_or(false),
                            marked,
                        });
                    }
                }
                "unavailable" => {
                    // The entry's source version is not in
                    // the local library, so the resolve
                    // never reached the counterpart question.
                    // It gets its own mark: landing here in
                    // the kept arm (the old shape) left the
                    // row silently in its own language under
                    // a fully switched-looking face
                    // (chipdiag 2026-12-03, cause 1).
                    rows.push(orig.clone());
                    marks.push(LangSwitchMark::Unavailable);
                }
                _ => {
                    rows.push(orig.clone());
                    marks.push(LangSwitchMark::Kept);
                }
            }
        }
        if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
            d.view_lang = Some(target.to_string());
            d.switched_rows = Some(rows);
            d.switch_marks = marks;
            d.entry_anchor = None;
            d.entry_sel.clear();
            d.entry_press = None;
            d.entry_drag = None;
            d.confirm_remove_entry = None;
            d.idx_edit = None;
        }
        // An open snapshot follows the switch that just
        // landed (user ruling 2026-12-04 01:01): its
        // entries present in the same language.
        self.ensure_snapshot_lang();
    }

    /// Leave the switched view (langswitch line B): the
    /// wall falls back to the detail's own resolution;
    /// the interaction retirements match the switch's.
    pub(crate) fn clear_lang_switch(&mut self) {
        if let IndexFrame::Detail(d) = self.index.stack.top_mut() {
            // Async P3: leaving the switched view voids any
            // application still in flight for it.
            d.switch_apply_seq += 1;
            d.lang_apply_flight = None;
            d.view_lang = None;
            d.switched_rows = None;
            d.switch_marks = Vec::new();
            d.entry_anchor = None;
            d.entry_sel.clear();
            d.entry_press = None;
            d.entry_drag = None;
            d.confirm_remove_entry = None;
        }
        // The open snapshot's language presentation
        // retires with the switch.
        self.ensure_snapshot_lang();
    }

    /// The switched view's display pages as an explicit
    /// entry set (langswitch follow-up, user ruling
    /// 2026-12-03): what an export of the open detail must
    /// assemble while a switched view stands — per switched
    /// row, the pages the wall shows from the row's
    /// resolved version (a bound row's outcome entry names
    /// the counterpart pages of its home version as its
    /// excerpt; kept / missing rows ride their original
    /// entries), in wall order. None when no switched view
    /// stands. Selection caliber: a standing multi-selection
    /// (entry_sel — the deliberate pick set; the switch
    /// retired the set it found, so anything standing was
    /// picked in this view, addressing these rows) narrows
    /// the set to those rows in ascending order; the
    /// single-click anchor is a navigation cursor, not a
    /// selection, and never narrows an export.
    pub(crate) fn idx_switched_export_pages(
        &self,
    ) -> Option<Vec<crate::local_dispatch::EntrySetPage>> {
        let d = match self.index.stack.top() {
            IndexFrame::Detail(d) if d.view_lang.is_some() => d,
            _ => return None,
        };
        let rows = d.switched_rows.as_ref()?;
        let positions: Vec<usize> = if d.entry_sel.is_empty() {
            (0..rows.len()).collect()
        } else {
            let mut sel = d.entry_sel.clone();
            sel.sort_unstable();
            sel.dedup();
            sel.retain(|p| *p < rows.len());
            sel
        };
        let mut pages = Vec::new();
        for pos in positions {
            let Some(row) = rows.get(pos) else { continue };
            let ver = row.get("resolved").cloned().unwrap_or(Value::Null);
            let version_id = s(&ver, "id");
            if version_id.is_empty() {
                continue;
            }
            let unit_id = row
                .get("entry")
                .map(|e| s(e, "unit_id"))
                .unwrap_or_default();
            let total = i(&ver, "page_count").max(0) as usize;
            // The row's displayed positions in its version:
            // the excerpt's tokens resolved against the
            // version's page ids (page entity ids in order,
            // legacy numeric tokens positionally, repeats
            // collapsed — showroom's excerpt_positions_json
            // compat read, mirrored here), else every page.
            let slots: Vec<usize> = match row
                .get("entry")
                .and_then(|e| e.get("excerpt_slots"))
                .and_then(|x| x.as_array())
                .filter(|a| !a.is_empty())
            {
                Some(tokens) => {
                    let ver_pages = ver.get("pages").and_then(|p| p.as_array());
                    let mut out: Vec<usize> = Vec::new();
                    for tok in tokens {
                        let Some(tok) = tok.as_str() else { continue };
                        if tok.starts_with("pg_") {
                            if let Some(vp) = ver_pages {
                                for (at, p) in vp.iter().enumerate() {
                                    if p.get("id").and_then(|x| x.as_str()) == Some(tok)
                                        && at < total
                                        && !out.contains(&at)
                                    {
                                        out.push(at);
                                    }
                                }
                            }
                        } else if let Ok(n) = tok.parse::<usize>() {
                            if n < total && !out.contains(&n) {
                                out.push(n);
                            }
                        }
                    }
                    out
                }
                None => (0..total).collect(),
            };
            pages.extend(slots.into_iter().map(|page_idx| {
                crate::local_dispatch::EntrySetPage {
                    unit_id: unit_id.clone(),
                    version_id: version_id.clone(),
                    page_idx,
                }
            }));
        }
        Some(pages)
    }

    pub(super) fn commit_entries(&mut self, entries: Vec<Value>, message: &str) {
        self.commit_entries_gated(entries, message, false);
    }

    /// Insert-class entry commits (user ruling
    /// 2026-12-04 01:43, 乙): the one opening in the
    /// switched view's read-only discipline. Inserting
    /// addresses the language-neutral entry sequence
    /// itself — no existing entry is touched — so the
    /// pick / paste / PPT-insert landings commit while
    /// switched; on success the frame owes a switch
    /// re-application (see `lang_reapply`), which the
    /// triggered reload's tail runs, so the wall stays
    /// in its language on the new entry set.
    pub(super) fn commit_entries_insert(
        &mut self,
        entries: Vec<Value>,
        message: &str,
    ) {
        self.commit_entries_gated(entries, message, true);
    }

    /// Re-pick commits (user ruling 2026-12-04 02:16):
    /// the second named opening in the switched view's
    /// read-only discipline. A re-pick rewrites the one
    /// anchored entry's row in the same language-neutral
    /// entry sequence, so its confirm commits while
    /// switched; on success it owes the same switch
    /// re-application the insert class owes (see
    /// `lang_reapply`), so the wall stays in its language
    /// on the new entry set.
    pub(super) fn commit_entries_repick(
        &mut self,
        entries: Vec<Value>,
        message: &str,
    ) {
        self.commit_entries_gated(entries, message, true);
    }

    /// Entry-op commits (user ruling 2026-12-05 12:43):
    /// the third standing opening in the switched view —
    /// 保持最新 / 版本锁定 / 删除 / 模块更换 / 更换版本 (含版本快捷条)
    /// act on the language-neutral entry sequence itself,
    /// so they commit while switched, and on success they
    /// owe the same switch re-application the insert and
    /// re-pick classes owe (see `lang_reapply`), so the
    /// wall stays in its language on the new entry set.
    /// Every caller builds its entry set from the
    /// ORIGINAL entries (`current_entries`, the wall's
    /// commit base), so the write lands on the base rows,
    /// never on a switched row's presentation entry.
    pub(super) fn commit_entries_entry_op(
        &mut self,
        entries: Vec<Value>,
        message: &str,
    ) {
        self.commit_entries_gated(entries, message, true);
    }

    fn commit_entries_gated(
        &mut self,
        entries: Vec<Value>,
        message: &str,
        pass_switched: bool,
    ) {
        // The switched language view's commit gate
        // (langswitch line B): a plain entry commit —
        // from whichever surface produced it — stands
        // down until the user switches back to the
        // original. Three commit classes are ruled
        // exceptions (they pass while switched): the
        // insert class (user ruling 2026-12-04 01:43, 乙),
        // the re-pick (user ruling 2026-12-04 02:16) and
        // the entry ops (user ruling 2026-12-05 12:43 —
        // 保持最新 / 删除 / 模块更换 / 更换版本, all built
        // over the original entries).
        if !pass_switched && self.idx_view_switched() {
            self.say("语言切换查看中：请先切回原文再修改");
            return;
        }
        let (id, branch) = match self.index.stack.top() {
            IndexFrame::Detail(d) => (
                d.index_id.clone(),
                if d.branch.is_empty() {
                    "main".to_string()
                } else {
                    d.branch.clone()
                },
            ),
            _ => return,
        };
        let r = self.call_work(
            "POST",
            &format!("/v1/indexes/{id}/commits"),
            Some(json!({ "branch": branch, "message": message, "entries": entries })),
        );
        match r {
            Ok(_) => {
                self.msg = "已提交".into();
                // An armed insert-strip choice refers to
                // pre-commit positions; any entry commit
                // retires it (paste plan §2.3). The pinned
                // seam is a pre-commit position in the same
                // way; the same commit retires it (B line).
                if let IndexFrame::Detail(st) = self.index.stack.top_mut() {
                    st.insert_choice = None;
                    st.pinned_seam = None;
                    // A commit of a class ruled to pass
                    // while switched (insert: user ruling
                    // 2026-12-04 01:43, 乙; re-pick: user
                    // ruling 2026-12-04 02:16; entry ops:
                    // user ruling 2026-12-05 12:43) that landed
                    // while switched owes the wall a switch
                    // re-application on the reloaded detail
                    // (consumed at the tail of
                    // load_index_related).
                    if pass_switched {
                        if let Some(target) = st.view_lang.clone() {
                            st.lang_reapply = Some(target);
                        }
                    }
                }
                self.load_index_detail();
            }
            Err(e) => self.msg = format!("提交失败：{e}"),
        }
    }

    pub(crate) fn current_entries(&self) -> Vec<Value> {
        let detail = match self.index.stack.top() {
            IndexFrame::Detail(d) => &d.detail,
            _ => return Vec::new(),
        };
        detail
            .get("resolved_entries")
            .and_then(|r| r.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|re| re.get("entry").cloned())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn current_index_name(&self) -> String {
        let id = match self.index.stack.top() {
            IndexFrame::Detail(d) => d.index_id.clone(),
            _ => String::new(),
        };
        self.indexes
            .iter()
            .find(|x| s(x, "id") == id)
            .map(|x| s(x, "name"))
            .unwrap_or_default()
    }

    /// Switch one index entry to a specific version: picking the latest
    /// restores follow-latest; a historical pick locks the entry.
    pub(crate) fn switch_entry_version(
        &mut self,
        pos: usize,
        version_id: &str,
        semver: &str,
        is_latest: bool,
    ) {
        let mut es = self.current_entries();
        if pos >= es.len() {
            return;
        }
        if is_latest {
            es[pos]["policy"] = json!("follow_latest");
            es[pos]["locked_semver"] = Value::Null;
        } else {
            es[pos]["policy"] = json!({ "locked": { "version_id": version_id } });
            es[pos]["locked_semver"] = json!(semver);
        }
        // An entry op (user ruling 2026-12-05 12:43): the
        // base is `current_entries` — the original rows —
        // in both views, and the commit passes while
        // switched. A switched strip pick pins the NUMBER
        // the picked version stands in (user ruling
        // 2026-12-05 13:51): the write names the picked
        // row itself, and resolution reads the pin by
        // identity into the number's binding set, so a
        // presented line's historical version lands
        // exactly like an own-line one; the #31 swap
        // session only ever names the entry's own line.
        self.commit_entries_entry_op(es, "切换版本");
    }

    /// Export the open index to a user-chosen file. kind: personal|company
    /// (§3.14 — the server resolves or blocks on personal placeholders).
    pub(crate) fn export_index_file(&mut self, index: &Value, kind: &str) {
        let (id, branch, include_notes) = match self.index.stack.top() {
            IndexFrame::Detail(d) => (d.index_id.clone(), d.branch.clone(), d.include_notes),
            _ => return,
        };
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{}.pptx", s(index, "name")))
            .save_file()
        else {
            return;
        };
        // Async P3: the export leg rides a TM production
        // flight; the landing writes the file, speaks the
        // page-count line and reloads the detail (this
        // seat's tail, verbatim — produce.rs, IndexFile).
        match self.submit_produce(
            RemoteKind::ProduceIndexFile,
            &format!("index-file:{id}"),
            ProduceJob::IndexBytes {
                index_id: id.clone(),
                branch,
                kind: kind.to_string(),
                include_notes,
            },
            ProduceCtx::IndexFile {
                index_id: id.clone(),
                kind: kind.to_string(),
                path,
            },
        ) {
            Ok(()) => {}
            Err(f) => self.msg = format!("导出失败：{}", f.into_string()),
        }
    }

    /// Open the #406 light over one version of an entry's
    /// module at one page (the entry card's tile
    /// double-clicks, in the cover column and in the
    /// version quick strip): any standing light retires,
    /// and the opened version's bind data rides along
    /// (language module phase 1, PLAN §2.6).
    fn open_entry_light(&mut self, entry: &Value, version: &Value, slot: usize) {
        let (bindings, targets, cur_lang) =
            self.light_bind_data(&s(entry, "unit_id"), &s(version, "id"));
        self.overlays.retain(|o| !matches!(o, Overlay::Light(_)));
        self.overlays.push(Overlay::Light(LightState {
            unit_id: s(entry, "unit_id"),
            version: version.clone(),
            slot,
            pages: light_pages_of(version),
            index: slot,
            ctx: LightCtx::Plain,
            bindings,
            targets,
            target_index: 0,
            note_edit: None,
            note_edit_focus: false,
            note_mine: false,
            my_note: None,
            my_note_key: None,
            variants: None,
            variants_for: None,
            cur_lang,
            main_lang: None,
            rail_press: None,
            module_sel: None,
            plus_pending: None,
            bind_cut: None,
            lang_menu_open: false,
            lang_input: String::new(),
        }));
    }

    /// One entry card, rendered for both faces that show
    /// index entries (user ruling 2026-12-04 01:42: ONE
    /// implementation, two callers — the snapshot wall's
    /// hand-kept copy of this card is deleted): the
    /// #20.1.1 entry wall feeds its live rows plus its
    /// wiring (`live`), the #20.1.6 snapshot wall feeds
    /// its as-of rows and no wiring. What a row shows is
    /// decided by the feed (EntryCardRow); this body only
    /// paints it: the frame, the cover tiles, the title
    /// row, the status row, the row's meta / note lines
    /// (snapshot-fed, diagnosis R1/R2) — and, live only,
    /// the title row's action buttons and the remove
    /// confirmation. The quick strip paints for both:
    /// live it switches the entry (and previews on
    /// double-click); on the snapshot it only switches
    /// the card's own presentation over the row's as-of
    /// line, reported back through the outcome. The
    /// wall-level layers (insert seams, selection / drag
    /// arbitration, the missing-counterpart frame) stay
    /// with the wall.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn entry_card(
        &mut self,
        ui: &mut egui::Ui,
        row: EntryCardRow,
        card_inner_width: f32,
        cover_width: f32,
        column_gap: f32,
        thumb_gap: f32,
        live: Option<EntryCardLive<'_>>,
        st: &mut IndexDetailState,
        action: &mut Option<IndexDetailAction>,
    ) -> EntryCardOutcome {
        let EntryCardRow {
            pos,
            entry,
            ver,
            unit_name,
            tile_pages,
            eff_pages,
            locked,
            lock_semver,
            follow_label: follow_chip_label,
            missing_chip,
            substituted,
            marks,
            no_version_label,
            meta,
            note,
            line,
        } = row;
        let live = live.as_ref();

        let mut blocked_rects: Vec<egui::Rect> = Vec::new();
        // The 删除 button's rect, captured in the chip row
        // below: the armed remove-confirmation pop hangs
        // from it (drawn after the frame, at the bottom of
        // this function).
        let mut delete_anchor: Option<egui::Rect> = None;
        let mut strip_pick: Option<String> = None;
        let frame_resp = card_frame_square()
            .inner_margin(egui::Margin {
                left: 12,
                right: 12,
                top: 9,
                bottom: 9,
            })
            .show(ui, |ui| {
            // 用户 2026-11-30：内容占满卡内宽，左缩略图贴左内缘。
            ui.set_min_width(card_inner_width);
            ui.set_min_height(220.0);
            // 用户裁定 2026-12-01：条目标题改左对齐。
            // vertical_centered 的横轴是 Center，会把卡身
            // 横轴往中间带；换成普通 vertical（横轴 Min =
            // 左），纵轴 main_align 两者同为 Center，卡内
            // 竖向居中不变，封面列排版不受影响。
            ui.vertical(|ui| {
            ui.set_width(card_inner_width);
            ui.horizontal(|ui| {
                // LEFT — the current version's page
                // tiles wrap inside the cover column, as in
                // the prototype, instead of being squeezed
                // into one unreadable row.
                ui.vertical(|ui| {
                    ui.set_width(cover_width);
                    if ver.is_object() {
                        let vid = s(&ver, "id");
                        let n = tile_pages.len();
                        let columns = if n <= 1 {
                            1
                        } else {
                            ((cover_width + thumb_gap) / 190.0)
                                .floor()
                                .max(1.0) as usize
                        };
                        let tile_w = if columns == 1 {
                            cover_width
                        } else {
                            (cover_width - thumb_gap * (columns - 1) as f32)
                                / columns as f32
                        };
                        for (row_start, chunk) in
                            tile_pages.chunks(columns.max(1)).enumerate()
                        {
                            if row_start > 0 {
                                ui.add_space(thumb_gap);
                            }
                            ui.horizontal(|ui| {
                                for &page in chunk {
                                    // User ruling 2026-11-30: on
                                    // the live wall a left tile
                                    // double-click opens #406 at
                                    // that page of the resolved
                                    // version, and the tile rect
                                    // joins blocked_rects so the
                                    // card-level click does not
                                    // also fire; a single click
                                    // gains no behavior. The
                                    // snapshot wall renders the
                                    // same tiles inert.
                                    let tile_resp = self.thumb_response(
                                        ui, &vid, page, tile_w, false,
                                    );
                                    if live.is_some() {
                                        blocked_rects.push(tile_resp.rect);
                                        if tile_resp.double_clicked() {
                                            self.open_entry_light(&entry, &ver, page);
                                        }
                                    }
                                }
                            });
                        }
                    } else {
                        ui.label(no_version_label);
                    }
                });
                ui.add_space(column_gap);
                ui.vertical(|ui| {
                    // 用户 2026-11-30：右列吃满剩余宽度，右缘贴卡
                    // 右内缘，与左侧同为 12px，左右对称。
                    ui.set_width((card_inner_width - cover_width - column_gap).max(0.0));
                    // 用户裁定 2026-11-30：保持最新按钮只写
                    // 「保持最新」四字，不再拼接最新版本号
                    // （版本号只出现在左侧版本锁定标签上）。
                    let follow_label = "保持最新".to_string();
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        chip(
                            ui,
                            &format!("{}", pos + 1),
                            palette_color(ACCENT_DEEP),
                            CHIP_BLUE_BG,
                        );
                        // Missing-translation marks ride
                        // directly behind the page number
                        // (user ruling 2026-12-03): a row
                        // standing in for a missing
                        // counterpart must catch the eye
                        // at a glance — solid bright red,
                        // white text — instead of
                        // blending into the status row
                        // below. The wall feeds the mark
                        // from its switch disposition, the
                        // snapshot from its fallback
                        // presentation (user correction
                        // 2026-12-04 01:09); only the
                        // 缺译 family rides here, the
                        // scattered counterpart keeps its
                        // chip in the row below.
                        match missing_chip {
                            Some(true) => {
                                chip(ui, tr("已标缺译"), egui::Color32::WHITE, CHIP_RED_BG);
                            }
                            Some(false) => {
                                chip(ui, tr("缺译"), egui::Color32::WHITE, CHIP_RED_BG);
                            }
                            None => {}
                        }
                        let title_w = (ui.available_width() - 150.0).clamp(72.0, 220.0);
                        // 标题显式左对齐（用户裁定 2026-12-01）：
                        // 不随外层布局的对齐口径漂移。容器不能用
                        // add_sized：它内部写死 centered_and_justified
                        // 布局，文字比盒窄时被整体居中，Label 的 halign
                        // 管不到这一层（bf2b7108 的外层 vertical 与
                        // halign 两处旧改因此全部落空）；这里用左对齐
                        // 布局的定宽容器承 Label，盒宽预算不变。
                        ui.allocate_ui_with_layout(
                            egui::vec2(title_w, 20.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(
                                            unit_name.as_str(),
                                        )
                                        .strong()
                                        .size(13.5)
                                        .color(palette_color(TEXT_MAIN)),
                                    )
                                    .truncate()
                                    .halign(egui::Align::LEFT),
                                );
                            },
                        );
                        if locked {
                            // The lock chip's version is
                            // resolved by the caller (the
                            // wall: the entry's stored
                            // locked_semver, the resolved
                            // version as fallback — the
                            // entry_policy_view rule, user
                            // ruling 2026-11-30; the
                            // snapshot: the presented
                            // version's number). Empty on
                            // both sides -> the bare
                            // 版本锁定, no empty tail.
                            let lock_label = if lock_semver.is_empty() {
                                "版本锁定".to_string()
                            } else {
                                format!("版本锁定 v{lock_semver}")
                            };
                            chip(
                                ui,
                                &lock_label,
                                palette_color(CHIP_ORANGE_FG),
                                CHIP_ORANGE_BG,
                            );
                        } else {
                            chip(
                                ui,
                                follow_chip_label,
                                palette_color(CHIP_GREEN_FG),
                                CHIP_GREEN_BG,
                            );
                        }
                        if eff_pages > 0 {
                            chip(
                                ui,
                                &format!("{eff_pages} 页"),
                                palette_color(CHIP_GRAY_FG),
                                CHIP_GRAY_BG,
                            );
                        }
                        if let Some(live) = live {
                            let read_only = live.read_only;
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    let delete_resp = ui
                                        .add_enabled(
                                            !read_only,
                                            egui::Button::new(
                                                egui::RichText::new("删除")
                                                    .size(11.5)
                                                    .color(palette_color(ROSE)),
                                            ),
                                        )
                                        .on_hover_text("从这个索引移除这个条目（模块保留）");
                                    blocked_rects.push(delete_resp.rect);
                                    delete_anchor = Some(delete_resp.rect);
                                    if delete_resp.clicked() {
                                        st.confirm_remove_entry = Some(pos);
                                    }
                                    let uid = s(&entry, "unit_id");
                                    // 模块更换 (user ruling
                                    // 2026-12-04 23:24): the
                                    // button formerly named
                                    // 页面维护 — its plain jump
                                    // into the module's #31 is
                                    // abolished with the name.
                                    // The click enters the #30
                                    // pick in single-select swap
                                    // mode for this entry. It
                                    // writes the entry — on the
                                    // base row, in both views
                                    // (user ruling 2026-12-05
                                    // 12:43: the swap handlers
                                    // read the detail's own
                                    // resolved rows, never the
                                    // switched presentation).
                                    let maint_resp = ui
                                        .add_enabled(
                                            !read_only && !uid.is_empty(),
                                            egui::Button::new(
                                                egui::RichText::new(tr("模块更换")).size(11.5),
                                            ),
                                        )
                                        .on_hover_text("到选页页为这个条目更换引用的模块");
                                    blocked_rects.push(maint_resp.rect);
                                    if maint_resp.clicked() {
                                        *action = Some(IndexDetailAction::SwapModule(pos));
                                        return;
                                    }
                                    if locked {
                                        let follow_resp = ui.add_enabled(
                                            !read_only,
                                            egui::Button::new(
                                                egui::RichText::new(&follow_label).size(11.5),
                                            ),
                                        );
                                        blocked_rects.push(follow_resp.rect);
                                        if follow_resp.clicked() {
                                            // The commit set is
                                            // built from the
                                            // ORIGINAL entries
                                            // in both views
                                            // (user ruling
                                            // 2026-12-05 12:43):
                                            // `live.entries` is
                                            // the wall's base
                                            // set, never a
                                            // switched row's
                                            // presentation entry.
                                            if let Some(es) =
                                                entry_follow_latest(live.entries, pos)
                                            {
                                                *action = Some(IndexDetailAction::Commit(
                                                    es, "保持最新",
                                                ));
                                            }
                                            return;
                                        }
                                    } else {
                                        // Follow-latest stands
                                        // ACTIVE — and the pill
                                        // is the toggle's other
                                        // half (user report
                                        // 2026-12-05): clicking
                                        // it locks the version
                                        // in use right now —
                                        // the version this card
                                        // presents (`ver`: the
                                        // row's own resolution
                                        // on the base view; the
                                        // presented counterpart
                                        // / that language's
                                        // line head / the
                                        // fallback home while
                                        // switched). The commit
                                        // set is built from the
                                        // ORIGINAL entries —
                                        // the same discipline
                                        // as the 保持最新 click
                                        // above — and pinning
                                        // the presented row
                                        // pins its number (user
                                        // ruling 2026-12-05
                                        // 13:51), exactly the
                                        // quick strip's
                                        // switched-pick
                                        // semantics.
                                        let cur_id = s(&ver, "id");
                                        let cur_semver = s(&ver, "semver");
                                        let follow_resp = ui
                                            .add_enabled(
                                                !read_only && !cur_id.is_empty(),
                                                egui::Button::new(
                                                    egui::RichText::new(&follow_label)
                                                        .size(11.5)
                                                        .color(egui::Color32::WHITE),
                                                )
                                                .fill(ACCENT)
                                                .corner_radius(5),
                                            )
                                            .on_hover_text("锁定当前版本");
                                        blocked_rects.push(follow_resp.rect);
                                        if follow_resp.clicked() {
                                            if let Some(es) = entry_lock_current(
                                                live.entries,
                                                pos,
                                                &cur_id,
                                                &cur_semver,
                                            ) {
                                                *action = Some(IndexDetailAction::Commit(
                                                    es, "版本锁定",
                                                ));
                                            }
                                            return;
                                        }
                                    }
                                    let version_resp = ui
                                        .add_enabled(
                                            !read_only,
                                            egui::Button::new(
                                                egui::RichText::new(tr("更换版本"))
                                                    .size(11.5)
                                                    .color(palette_color(ACCENT_DEEP)),
                                            ),
                                        )
                                        .on_hover_text(tr("打开版本管理，切换这个条目引用的版本"));
                                    blocked_rects.push(version_resp.rect);
                                    if version_resp.clicked() {
                                        *action = Some(IndexDetailAction::SwapVersion(pos));
                                        return;
                                    }
                                },
                            );
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        // 用户裁定 2026-12-01：「摘录 N 页」标签
                        // 完全移除，不再渲染。excerpt_slots 数据
                        // 照常写入、照常决定条目播放哪些页，
                        // 只是界面上不再打这个标签。
                        if substituted {
                            chip(ui, tr("原版已删 · 已替代"), palette_color(CHIP_ORANGE_FG), CHIP_ORANGE_BG);
                        }
                        // The caller's remaining marks,
                        // in the caller's order (see
                        // EntryCardMark): the wall feeds
                        // its provisional wait and its
                        // language-switch dispositions —
                        // a scattered counterpart （对偶
                        // 散居）, a backtracked one （旧版
                        // 对偶）, an entry whose source
                        // version is not in the local
                        // library （不在本地库）; the
                        // snapshot feeds its recalled
                        // as-of version; both feed the
                        // presented version's review
                        // mark. The 缺译 family
                        // never renders here: it rides
                        // behind the page number in solid
                        // bright red (user ruling
                        // 2026-12-03, see the title row).
                        for mark in &marks {
                            match mark {
                                EntryCardMark::Draft => {
                                    chip(ui, tr("草稿"), palette_color(CHIP_ORANGE_FG), CHIP_ORANGE_BG);
                                }
                                EntryCardMark::Scattered => {
                                    chip(ui, tr("对偶散居"), palette_color(CHIP_GRAY_FG), CHIP_GRAY_BG);
                                }
                                EntryCardMark::Backtracked => {
                                    chip(ui, tr("旧版对偶"), palette_color(CHIP_GRAY_FG), CHIP_GRAY_BG);
                                }
                                EntryCardMark::Unavailable => {
                                    chip(ui, tr("不在本地库"), palette_color(CHIP_GRAY_FG), CHIP_GRAY_BG);
                                }
                                EntryCardMark::Recalled => {
                                    chip(ui, "已撤回", palette_color(ROSE), ROSE_SOFT_BG);
                                }
                                // The review mark rides
                                // here too (user ruling
                                // 2026-12-04 22:37): the
                                // version-level reminder,
                                // propagated up to the
                                // entry that references
                                // it — the shared violet
                                // painting, never a state
                                // color.
                                EntryCardMark::ReviewMachine => {
                                    Self::paint_review_chip(ui, "machine");
                                }
                                EntryCardMark::ReviewManual => {
                                    Self::paint_review_chip(ui, "manual");
                                }
                            }
                        }
                    });
                    // The row's meta line and disclosure
                    // note (snapshot-fed; the wall feeds
                    // None and paints neither): the
                    // pre-refactor snapshot card's own
                    // lines under its status chips,
                    // restored (diagnosis R1/R2) — form ·
                    // lang · the presented version, then
                    // the substitution's long form or the
                    // placeholder note.
                    if let Some(meta) = &meta {
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(meta.as_str())
                                .size(12.0)
                                .color(palette_color(TEXT_WEAK)),
                        );
                    }
                    if let Some(note) = &note {
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(note.as_str())
                                .size(12.0)
                                .color(palette_color(TEXT_WEAK)),
                        );
                    }
                    // Version quick strip (prototype
                    // .entry-quick): one small card per
                    // version of the entry's line, new
                    // to old — thumbnail + version
                    // number; the current one carries
                    // the accent frame; overflow goes
                    // to the 更多 version manager. Two
                    // feeds paint it: the wall's live
                    // versions (a click switches the
                    // entry, a double-click previews in
                    // #406), and the snapshot's as-of
                    // line (diagnosis R4, user ruling
                    // 2026-12-04 09:01: the strip is
                    // restored there too) — there a click
                    // only switches this card's own
                    // presentation, reported back
                    // through the outcome; the face is
                    // read-only, the strip writes
                    // nothing, and the 更多 seat stays
                    // off (it is a door into the version
                    // manager, an edit seat).
                    let strip: Option<(&[Value], bool)> = match live {
                        Some(l) => Some((l.versions, false)),
                        None if !line.is_empty() => Some((line.as_slice(), true)),
                        _ => None,
                    };
                    if let Some((versions, present_only)) = strip {
                        let read_only = live.map(|l| l.read_only).unwrap_or(true);
                        if !versions.is_empty() {
                            let cur_id = if ver.is_object() {
                                s(&ver, "id")
                            } else {
                                String::new()
                            };
                            let latest_id = s(&versions[0], "id");
                            // 用户 2026-11-30：速览缩略图再放大到
                            // 160（此前 118），每格占位 168（160+8 间距）。
                            let max_quick = ((ui.available_width() + 8.0) / 168.0)
                                .floor()
                                .clamp(1.0, 6.0) as usize;
                            let shown = max_quick.min(versions.len());
                            ui.horizontal_wrapped(|ui| {
                                for v in versions.iter().take(shown) {
                                    let vid = s(v, "id");
                                    let is_cur = vid == cur_id;
                                    ui.vertical(|ui| {
                                        let thumb_resp =
                                            // 用户 2026-11-30：速览缩略图 118 -> 160。
                                            self.thumb_response(ui, &vid, 0, 160.0, is_cur);
                                        blocked_rects.push(thumb_resp.rect);
                                        if present_only {
                                            // Presentation only:
                                            // the pick rides the
                                            // outcome back to the
                                            // snapshot wall, which
                                            // re-presents this
                                            // card over the picked
                                            // version. A double
                                            // click lands here too
                                            // (it contains a click)
                                            // and does no more —
                                            // the snapshot's
                                            // tiles open no
                                            // preview.
                                            if thumb_resp.clicked() {
                                                strip_pick = Some(vid.clone());
                                            }
                                        } else if thumb_resp.double_clicked() {
                                            // User ruling 2026-11-30: a
                                            // double-click previews this
                                            // version in #406 and does NOT
                                            // switch (egui reports
                                            // double_clicked and clicked in
                                            // the same frame — the branch
                                            // order is the arbitration); a
                                            // single click keeps switching.
                                            // Bind data rides along
                                            // (language module phase 1,
                                            // PLAN §2.6): read directly
                                            // for the entry's unit.
                                            self.open_entry_light(&entry, v, 0);
                                        } else if thumb_resp.clicked() && !read_only {
                                            let is_latest = vid == latest_id;
                                            *action = Some(IndexDetailAction::SwitchVersion(
                                                pos, vid, s(v, "semver"), is_latest,
                                            ));
                                        }
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "v{}",
                                                s(v, "semver")
                                            ))
                                            .size(10.5)
                                            .color(palette_color(if is_cur {
                                                ACCENT_DEEP
                                            } else {
                                                TEXT_WEAK
                                            })),
                                        );
                                    });
                                }
                                if shown < versions.len() && !present_only {
                                    let more_resp = ui.button(craft_i18n::fmt(
                                        tr("更多 · +{n}"),
                                        &[(
                                            "n",
                                            (versions.len() - shown).to_string().as_str(),
                                        )],
                                    ));
                                    blocked_rects.push(more_resp.rect);
                                    if more_resp.clicked() && !read_only {
                                        *action = Some(IndexDetailAction::SwapVersion(pos));
                                        return;
                                    }
                                }
                            });
                        }
                    }
                });
            });
            });
        });
        // Entry-remove confirmation (prototype .del-pop,
        // modernized 2026-12-04): the shared confirm_pop
        // floats under the card's 删除 button instead of
        // the old in-flow block, so arming it no longer
        // grows the card. Presentation only — the armed
        // state, the cancel path and the commit are the
        // pre-modernization ones, verbatim.
        if st.confirm_remove_entry == Some(pos) {
            if let (Some(l), Some(anchor)) = (live, delete_anchor) {
                let pop = confirm_pop(
                    ui.ctx(),
                    egui::Id::new(("entry_del_pop", pos)),
                    anchor,
                    &craft_i18n::fmt(
                        tr("删除条目「{name}」？"),
                        &[("name", &unit_name)],
                    ),
                    tr("只从这个索引里移除这一个条目，内容库里的模块不受影响；删除会生成一条提交，可在下方提交图 / 历史版本里找回。"),
                    tr("确认删除"),
                );
                blocked_rects.push(pop.rect);
                st.remove_pop_rect = Some(pop.rect);
                if pop.cancelled {
                    st.confirm_remove_entry = None;
                }
                if pop.confirmed {
                    // The base-row removal, over the
                    // original entries in both views (user
                    // ruling 2026-12-05 12:43 — see
                    // entry_follow_latest's note).
                    if let Some(es) = entry_removed(l.entries, pos) {
                        *action = Some(IndexDetailAction::Commit(es, "删除条目"));
                    }
                    st.confirm_remove_entry = None;
                }
            }
        }
        EntryCardOutcome {
            rect: frame_resp.response.rect,
            blocked: blocked_rects,
            strip_pick,
        }
    }


    pub(super) fn index_detail(
        &mut self,
        ui: &mut egui::Ui,
        st: &mut IndexDetailState,
        action: &mut Option<IndexDetailAction>,
    ) {
        let detail = st.detail.clone();
        let index = detail.get("index").cloned().unwrap_or(json!({}));
        // Language switch (langswitch line B): while a
        // switched view stands, the wall renders the
        // synthetic rows apply_lang_switch built — the
        // detail payload itself is never touched. The
        // entry-level writes are LIVE in the switched
        // view (user ruling 2026-12-05 12:43, superseding
        // this wall's switched read-only discipline):
        // 保持最新 / 模块更换 / 删除 / 更换版本 (and the
        // version quick strip) act on the language-neutral
        // entry sequence itself — every commit base below
        // is the ORIGINAL entry set (see `entries`), never
        // a switched row's presentation entry, and a landed
        // commit re-applies the switch (see
        // commit_entries_entry_op). The insert strips and
        // 重选页面 keep their standing openings (user
        // rulings 2026-12-04 01:43 乙 / 02:16). What stays
        // read-only while switched is the drag reorder:
        // its press never arms (below), so no reorder
        // commit can be produced in this view. `read_only`
        // now names only that remaining discipline — the
        // switched row source and the drag gate.
        let read_only = st.view_lang.is_some();
        let resolved = if read_only {
            st.switched_rows.clone().unwrap_or_else(|| {
                detail
                    .get("resolved_entries")
                    .and_then(|r| r.as_array())
                    .cloned()
                    .unwrap_or_default()
            })
        } else {
            detail
                .get("resolved_entries")
                .and_then(|r| r.as_array())
                .cloned()
                .unwrap_or_default()
        };
        // (The folder-coordinate / scope / branch-fork precompute
        // that used to sit here served only the coordbar and
        // lineagebar below; both bars were removed in the
        // 2026-11-27 prototype-render audit — their prototype
        // renderers are dead code that never paints.)

        // The title row's A segment (the std_title
        // definition's 20px top): the shared mount gives
        // this page a 12px top, so the detail adds 8 of its
        // own and the title sits at the standard 20 like
        // every other detail page — the overview sharing
        // the mount keeps its 12 (user ruling 2026-12-05).
        ui.add_space(8.0);

        // ── 1. idx-backbar：索引名称 | flex:1 | 5标签切换 ──────────
        // 对应原型 HTML line 1729–1733，backbar 里不放分支/发布控件，这些在全局工具栏
        let mut edit_commit = false;
        let mut edit_cancel = false;
        // The title row rides the page's right line (its tab
        // cluster and the repick button are laid out
        // right-to-left against the full width): hand the
        // detail mount's 10pt scroll reserve back — the
        // content wall pick bar's compensation form (user
        // ruling 2026-11-30) — so the row's right edge stays
        // on the 22px line under the narrowed mount.
        egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        // 索引名称（双击就地编辑，用户口径
                        // 2026-11-27，与页面文件夹流的 flow_edit 同
                        // 一套：双击进入、Enter/失焦提交、Esc 取消、
                        // 文字垂直居中）。标题栏不再带备注（用户
                        // 2026-12-01 裁定：备注从标题栏删掉——只动
                        // 本栏呈现，备注数据与端点一概不动）。
                        if matches!(st.idx_edit, Some((IdxEditKind::Name, _))) {
                            let (c, x) = self.idx_edit_field(ui, st);
                            edit_commit = c;
                            edit_cancel = x;
                        } else {
                            // The name at the std_title caliber
                            // (user ruling 2026-12-05: the four
                            // detail pages' titles are the one
                            // std_title form — 18px strong on
                            // the page's left line, no framed
                            // bar): a plain Label in the
                            // component's own shape, its
                            // double-click opening the same
                            // idx_edit editor as before. The
                            // rename channel is unchanged, and
                            // so is its switched-view exception
                            // (names-by-language, user ruling
                            // 2026-12-04): a name edited while
                            // switched writes only that
                            // language's slot (idx_edit_commit
                            // carries st.view_lang); the entry
                            // writes below are live in both
                            // views (user ruling 2026-12-05
                            // 12:43 — see the wall's head note).
                            let name = self.obj_name(&index, "name", st.view_lang.as_deref());
                            let resp = ui
                                .add(
                                    egui::Label::new(std_title_text(&name))
                                        .sense(egui::Sense::click()),
                                )
                                .on_hover_text("双击重命名");
                            if resp.double_clicked() {
                                st.idx_edit = Some((IdxEditKind::Name, name));
                                st.idx_edit_focus = true;
                            }
                        }
                        ui.add_space(8.0);
                        // flex:1 — 把右边的标签推到最右
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            // 「重选页面」（原型 #idxRePickBtn，渲染于
                            // 标签行之后 = 本簇最右）：恒可点（用户
                            // 2026-12-04 02:16 亲述口径——原型
                            // updateBarAvail 的「选中一条才启用」门
                            // 与切换态置灰一并作废）。操作对象是
                            // 用户点选/锚定的条目（锚点即最后点过
                            // 的卡）；从未点过任何条目时落第一条，
                            // 空索引点击只报话不开选页。点击经
                            // PickState::Insert 的 replace 通道为
                            // 该条目重选页面（进入时全索引条目
                            // 解析到的模块一并回显为激活态——
                            // 2026-12-04 用户实测修正，此前只回
                            // 显出发条目一张；替换目标仍只是该
                            // 条目，confirm_insert_pick 替换
                            // 语义，取消则原样不变）；切换态同样
                            // 放行，提交走 commit_entries_repick、
                            // 落地后对新条目集重跑切换应用（与
                            // 插入缝同一机制）。
                            let entry_n = st.entry_count();
                            let repick = st
                                .entry_anchor
                                .filter(|p| *p < entry_n)
                                .or_else(|| st.entry_targets().first().copied())
                                .or(if entry_n > 0 { Some(0) } else { None });
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("重选页面").size(12.5),
                                    )
                                    .corner_radius(5)
                                    .min_size(egui::vec2(0.0, 26.0)),
                                )
                                .clicked()
                            {
                                match repick {
                                    Some(pos) => {
                                        *action = Some(IndexDetailAction::RePick(pos));
                                        return;
                                    }
                                    None => self.say("暂无条目可重选"),
                                }
                            }
                            // 5 标签切换（inline，不另起一行）
                            // 注意：这里只渲染标签按钮行，不调用 index_detail_tabs
                            // 以便与 backbar 在同一行内水平排列
                            let tabs = [
                                (IndexDetailView::Wall,     "条目图墙"),
                                (IndexDetailView::Commits,  "提交图"),
                                (IndexDetailView::Versions, "历史版本"),
                                (IndexDetailView::Exports,  "导出记录"),
                                (IndexDetailView::Lineage,  "派生关系"),
                            ];
                            // 右→左渲染，所以逆序
                            for (view, label) in tabs.iter().rev() {
                                let active = st.view == *view;
                                let btn = egui::Button::new(
                                    egui::RichText::new(*label)
                                        .size(12.5)
                                        .color(if active {
                                            egui::Color32::WHITE
                                        } else {
                                            palette_color(TEXT_WEAK)
                                        }),
                                )
                                .fill(if active { ACCENT } else { egui::Color32::TRANSPARENT })
                                .corner_radius(5)
                                .min_size(egui::vec2(0.0, 26.0));
                                if ui.add(btn).clicked() {
                                    st.view = *view;
                                }
                            }
                        });
                    });
            });
        if edit_cancel {
            st.idx_edit = None;
        }
        if edit_commit && self.idx_edit_commit(st) {
            *action = Some(IndexDetailAction::Reload);
        }
        // #20.1.5 lifetime (interact audit C1): the
        // lineage face's positioning pin and compare arm
        // live in this state and die with the face — any
        // frame that does not render the lineage face
        // (another tab's face, or a snapshot/compare face
        // standing over it) retires both, so an arm can
        // never survive a round trip to another face and
        // pair with a later pick.
        if st.view != IndexDetailView::Lineage
            || st.snapshot.is_some()
            || st.compare.is_some()
        {
            st.lineage_pos = None;
            st.lineage_cmp_pick = None;
        }
        // Snapshot / compare faces (snapshot design §2):
        // while either is open it replaces the tabbed faces
        // below wholesale — the prototype's showOldPage hides
        // every other section. The backbar above stays; the
        // face's own 返回当前版 is the way back.
        if st.snapshot.is_some() || st.compare.is_some() {
            ui.add_space(15.0);
            self.index_snapshot_ui(ui, st, action);
            return;
        }
        // (The backbar's trailing spacers are merged into the
        // single add_space(15) below — top-height unification,
        // user ruling 2026-11-28.)

        // (Removed 2026-11-27, prototype-render audit: the
        // coordbar, the lineagebar and the secondary action bar
        // that used to sit between the backbar and the wall have
        // no counterpart in the rendered prototype — the
        // prototype's renderIdxCoord / renderIdxLineage are dead
        // code whose target elements are never created, and its
        // editor body carries no export / branch row. Exports
        // live in the deck bar and the exports tab; branch
        // creation lives in the commit detail. st.include_notes
        // stays — the export path still consumes it.)

        // ── 5. 标签页内容区（标签按钮已内联在 backbar 中，这里只渲染内容）───────────────
        ui.add_space(15.0);
        if st.view != IndexDetailView::Wall {
            self.index_history_view(ui, st, action);
            return;
        }
        // entry tile wall: horizontal cards, one per row.
        // The commit base for every entry write is the
        // ORIGINAL entry set, in both views (user ruling
        // 2026-12-05 12:43): a switched row's `entry` is a
        // presentation shape — a bound row's names its
        // counterpart (locked to the counterpart version,
        // the counterpart's pages as its excerpt) — and
        // committing it would re-point the entry at the
        // presentation. Positions are 1:1 between the
        // original and switched views (the switch never
        // reorders), so the original entries address the
        // same rows the wall paints; `current_entries` is
        // the same read the pick settles commit over.
        let entries: Vec<Value> = self.current_entries();
        if let Some(p) = st.confirm_remove_entry {
            if p >= entries.len() {
                st.confirm_remove_entry = None;
            }
        }
        // Insert strip: the circular + is the page-library
        // picker; the surrounding strip is a paste landing
        // activation only. Keeping the hit targets separate is
        // important: clicking a seam must never accidentally
        // launch page selection (or vice versa).
        // Pinned seam (B line, user ruling 2026-12-02): the
        // strip stays lit and position-less paste lands here
        // until a commit or explicit retirement.
        let insert_bar = |ui: &mut egui::Ui,
                          at: usize,
                          action: &mut Option<IndexDetailAction>,
                          choice: Option<usize>,
                          pinned: bool|
         -> egui::Rect {
            let width = ui.available_width();
            if choice == Some(at) {
                let (rect, _) = ui
                    .allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::hover());
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(rect),
                    |ui| {
                        ui.horizontal_centered(|ui| {
                            ui.label("插入条目：");
                            if ui.button("从页面库选").clicked() {
                                *action =
                                    Some(IndexDetailAction::Insert(at));
                            }
                            if ui.button("粘贴剪贴板页到此位").clicked() {
                                *action =
                                    Some(IndexDetailAction::PasteAt(at));
                            }
                            if ui.button(tr("插入 PPT 文件…")).clicked() {
                                *action =
                                    Some(IndexDetailAction::InsertPptxAt(at));
                            }
                            if ui.button("取消").clicked() {
                                *action = Some(
                                    IndexDetailAction::ArmInsertChoice(None),
                                );
                            }
                        });
                    },
                );
                return rect;
            }
            let (rect, resp) =
                ui.allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::click());
            paint_insert_affordance(ui, rect, resp.hovered() || pinned);
            // The circular + is a distinct hit target. It alone
            // enters #30 page-pick mode; the surrounding strip
            // only activates this seam for paste / other landing
            // operations (user's #20.1.1 interaction ruling).
            let plus_center = egui::pos2(rect.center().x, rect.center().y);
            let plus_rect = egui::Rect::from_center_size(
                plus_center,
                egui::vec2(24.0, 24.0),
            );
            let plus = ui.interact(
                plus_rect,
                ui.id().with(("index-insert-plus", at)),
                egui::Sense::click(),
            );
            if plus.clicked() {
                *action = Some(IndexDetailAction::Insert(at));
            } else if resp.clicked() {
                *action = Some(IndexDetailAction::ActivateSeam(at));
            }
            plus.on_hover_text("从页面库选择并插入");
            resp.on_hover_text("激活插入位置；可粘贴到此处");
            rect
        };
        // Card rects of this frame (display order) and every
        // content rect (cards + insert bars): the drag and
        // blank-click resolution after the loop reads them, the
        // way the content wall reads its card rects.
        let mut card_rects: Vec<(usize, egui::Rect)> = Vec::new();
        let mut insert_rects: Vec<(usize, egui::Rect)> = Vec::new();
        let mut content_rects: Vec<egui::Rect> = Vec::new();
        // The entry cards' right edge rides on the same line
        // as the title bar's (user ruling 2026-11-30): the bar
        // is laid out against THIS ui's width, so the card
        // width derives from that same width — not from the
        // scroll area's interior — and the formula subtracts
        // the card frame's whole horizontal footprint (24 of
        // inner margins + the 2×1.5 stroke ring egui's Frame
        // paints around the content rect), so the PAINTED
        // card, not just its content, lands exactly on the
        // content box's right edge.
        // body_w is read against the reserve-compensated
        // width: the mount hands 10 of the right line to the
        // scroll area's reserve below and the backbar's
        // compensation frame hands it back, so the width the
        // title bar and these cards are laid out against is
        // the available width minus the reserve — every card
        // number below is unchanged, and the painted card
        // still lands exactly on the content box's right
        // edge (now the interior edge, 12 mount + 10
        // reserve in from the column's right).
        let body_w = ui.available_width() - 10.0;
        egui::ScrollArea::vertical()
            .id_salt(&st.index_id)
            // Right reserve (the content wall's form, user
            // ruling 2026-11-30, extended to this wall
            // 2026-12-02 with the detail face): parks the
            // floating scroll bar in the gap the detail
            // mount's narrowed frame margin leaves (12 + 10
            // = the page's 22px right line).
            .content_margin(egui::Margin {
                left: 0,
                right: 10,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
            let card_inner_width = (body_w - 24.0 - 3.0).max(0.0);
            let column_gap = 16.0;
            // 用户 2026-11-30 真机反馈：卡内内容改占满内宽（原先钉死在
            // columns_width 并居中，宽屏时左右各空出上百 px），故不再
            // 计算 columns_width，set_min_width/set_width 直接用
            // card_inner_width。
            let thumb_gap = ui.spacing().item_spacing.x;
            // Insert strips render in BOTH views (user
            // ruling 2026-12-04 01:43, 乙): a seam addresses
            // the entry sequence itself, which no language
            // switch changes — positions are 1:1 between
            // the original and switched views.
            let first_insert =
                insert_bar(ui, 0, action, st.insert_choice, st.pinned_seam == Some(0));
            insert_rects.push((0, first_insert));
            content_rects.push(first_insert);
            // The armed entry-remove pop re-registers its
            // rect as its card renders (entry_card, below);
            // start each pass clear so a disarmed pop
            // leaves nothing behind.
            st.remove_pop_rect = None;
            for (pos, re) in resolved.iter().enumerate() {
                let entry = re.get("entry").cloned().unwrap_or(json!({}));
                // This row's switch disposition (langswitch
                // line B), copied out before the card body
                // starts borrowing the frame mutably.
                let switch_mark = st.switch_marks.get(pos).copied();
                let ver = re.get("resolved").cloned().unwrap_or(Value::Null);
                // The card's policy state — its lock
                // chip — reads the ORIGINAL entry, never
                // this row's presentation entry (the read
                // side of the 2026-12-05 12:43 discipline,
                // completed 2026-12-05): core's switch
                // resolution synthesizes Locked{presented}
                // for every landing, so the state read off
                // a switched row would paint a follow-
                // latest entry as locked forever (its
                // 保持最新 click lands, the repaint restores
                // the false lock), and a locked entry's
                // chip would quote the presented number
                // instead of its own. The shared
                // entry_policy_view feed (content/meta)
                // therefore gets the base entry and the
                // base row's own resolution — positions
                // are 1:1 between the views, so they
                // address the row this card paints.
                let base_entry = entries.get(pos).cloned().unwrap_or(json!({}));
                let own_resolved = detail
                    .get("resolved_entries")
                    .and_then(|r| r.as_array())
                    .and_then(|arr| arr.get(pos))
                    .and_then(|re| re.get("resolved"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let (locked, lock_semver) = match entry_policy_view(&base_entry, &own_resolved) {
                    EntryPolicyView::Locked { semver } => (true, semver),
                    EntryPolicyView::FollowLatest => (false, String::new()),
                };
                let eff_pages = index_controls::entry_effective_pages(&entry, &ver);
                let rid = s(&entry, "rendition_id");
                // #20.1.1 language narrowing (user ruling
                // 2026-12-03): the quick strip offers only
                // the entry's own language line.
                let versions = narrow_versions_to_line(
                    st.unit_versions.get(&rid).map(|v| &v[..]).unwrap_or(&[]),
                    &ver,
                    st.unit_rendition_lang
                        .get(&rid)
                        .map(|x| x.as_str())
                        .unwrap_or(""),
                    &s(&entry, "lang"),
                );
                // The card itself is the shared rendering
                // (entry_card): this wall feeds its live
                // row — the resolved version's first pages
                // as the tile span, the stored lock label,
                // the switch marks — and keeps the
                // wall-level layers (the insert seams, the
                // selection / drag arbitration below) here.
                // The tile span is the presented version's
                // WHOLE page list (version-set model, user
                // ruling 2026-12-05 15:56): while a switch
                // stands, `ver` IS the presentation
                // language's set member, so its pages are
                // that language's list in full and in its
                // own order — 1 page or 3, every one is a
                // full member. (The retired assembly capped
                // the span at 8 and split the card into a
                // big left page plus right thumbnails read
                // off the counterpart version.)
                let tile_pages: Vec<usize> = if ver.is_object() {
                    let total = i(&ver, "page_count").max(0) as usize;
                    if total == 0 {
                        vec![0]
                    } else {
                        (0..total).collect()
                    }
                } else {
                    Vec::new()
                };
                // The cover column's width adapts to the
                // list's length: three pages spread to
                // three tile columns, and the right column
                // keeps its floor. A version with exactly
                // ONE page keeps the pre-adaptive cover
                // width (user ruling 2026-12-05 17:58):
                // the adaptive span was only ever asked
                // for multi-page lists, so a single tile
                // takes half the card's inner width as it
                // did before fec4cd69. The zero-page
                // placeholder (tile_pages == [0] on an
                // empty version) keeps the adaptive width.
                let row_cover_width = if tile_pages.len() == 1
                    && i(&ver, "page_count") == 1
                {
                    ((card_inner_width - column_gap) / 2.0).clamp(240.0, 480.0)
                } else {
                    let n = tile_pages.len().max(1);
                    let cols = n.min(3) as f32;
                    let want = cols * 188.0 + (cols - 1.0) * thumb_gap;
                    let max_w = (card_inner_width - column_gap - 240.0).max(240.0);
                    want.clamp(240.0, max_w)
                };

                let mut marks: Vec<EntryCardMark> = Vec::new();
                // 草稿 badge (merge model, user ruling
                // 2026-12-05 01:29): the version this card
                // presents stands as a draft — read from
                // the resolved version's CURRENT status,
                // never stored on the entry, so the badge
                // disappears by itself when the version
                // formalizes. (The retired provisional
                // mark's seat: entries pin the draft
                // itself now, so the draft IS what
                // resolves here.)
                if s(&ver, "status") == "draft" {
                    marks.push(EntryCardMark::Draft);
                }
                match switch_mark {
                    Some(LangSwitchMark::Missing {
                        scattered: true,
                        ..
                    }) => marks.push(EntryCardMark::Scattered),
                    Some(LangSwitchMark::Bound { backtracked: true }) => {
                        marks.push(EntryCardMark::Backtracked)
                    }
                    Some(LangSwitchMark::Unavailable) => {
                        marks.push(EntryCardMark::Unavailable)
                    }
                    _ => {}
                }
                // Review mark (user ruling 2026-12-04
                // 22:37): the chip follows the version
                // the card actually presents — `ver` at
                // this point IS that version (the
                // payload's resolution on the plain wall,
                // the switched row's counterpart while a
                // switched view stands), so its mark is
                // read by that id, the 缺译 marks'
                // own rule. A version this library does
                // not hold reads no mark and the card
                // simply carries no chip.
                match self.review_mark_source(&s(&ver, "id")).as_deref() {
                    Some("machine") => marks.push(EntryCardMark::ReviewMachine),
                    Some(_) => marks.push(EntryCardMark::ReviewManual),
                    None => {}
                }
                let outcome = self.entry_card(
                    ui,
                    EntryCardRow {
                        pos,
                        entry,
                        ver,
                        unit_name: re
                            .get("unit_name")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string(),
                        tile_pages,
                        eff_pages: eff_pages.max(0) as usize,
                        locked,
                        lock_semver,
                        follow_label: "跟随最新",
                        missing_chip: match switch_mark {
                            Some(LangSwitchMark::Missing {
                                scattered: false,
                                marked,
                            }) => Some(marked),
                            _ => None,
                        },
                        substituted: re
                            .get("substituted")
                            .and_then(|x| x.as_bool())
                            == Some(true),
                        marks,
                        no_version_label: "无版本",
                        // The wall never carried the
                        // as-of meta / note lines, and its
                        // quick strip rides the live
                        // wiring, not the row's line.
                        meta: None,
                        note: None,
                        line: Vec::new(),
                    },
                    card_inner_width,
                    row_cover_width,
                    column_gap,
                    thumb_gap,
                    Some(EntryCardLive {
                        // Entry writes are live in both
                        // views (user ruling 2026-12-05
                        // 12:43): the buttons speak, the
                        // strip speaks, and their commits
                        // land on the original entries
                        // above. A strip pick while
                        // switched pins the picked
                        // version's NUMBER (user ruling
                        // 2026-12-05 13:51) — every
                        // visible version may be picked,
                        // no pick is refused.
                        read_only: false,
                        versions: &versions,
                        entries: &entries,
                    }),
                    st,
                    action,
                );
                let card_rect = outcome.rect;
                let blocked_rects = outcome.blocked;
                card_rects.push((pos, card_rect));
                content_rects.push(card_rect);
                if st
                    .entry_drag
                    .as_ref()
                    .is_some_and(|moving| moving.contains(&pos))
                {
                    ui.painter().rect_filled(
                        card_rect,
                        6.0,
                        palette_color(APP_BG).gamma_multiply(0.55),
                    );
                }
                // Missing-counterpart rows in the switched
                // view (user ruling 2026-12-03): orange
                // frame (CHIP_ORANGE_FG), 1.5px, color only —
                // no outer ring, no geometry change (border
                // ruling 2026-11-27). The predicate is the
                // chip row's own classification
                // (LangSwitchMark::lacks_counterpart):
                // missing and marked-missing rows warn;
                // bound, backtracked, scattered and kept
                // rows do not. Painted BEFORE the selection
                // stroke below, so a selected card shows the
                // accent frame, which covers this one
                // exactly (same rect, width and kind).
                if switch_mark.is_some_and(|m| m.lacks_counterpart()) {
                    ui.painter().rect_stroke(
                        card_rect,
                        6.0,
                        egui::Stroke::new(1.5, palette_color(CHIP_ORANGE_FG)),
                        egui::StrokeKind::Inside,
                    );
                }
                // Selected state: accent frame, 1.5px, color
                // only — no outer ring, no geometry change
                // (border ruling 2026-11-27).
                if st.entry_is_selected(pos) {
                    ui.painter().rect_stroke(
                        card_rect,
                        6.0,
                        egui::Stroke::new(1.5, ACCENT),
                        egui::StrokeKind::Inside,
                    );
                }
                // Click selection — the content wall's exact
                // semantics (2026-11-26 ruling): plain click =
                // fresh single selection (multi cleared, anchor
                // moves), Ctrl/⌘ toggles in the multi set,
                // Shift selects the anchor-to-target range
                // (Ctrl+Shift appends it), anchor stays on
                // Shift. A release that ends an armed drag is
                // suppressed — the drag already spoke for it.
                let interact_pos = ui.input(|i| i.pointer.interact_pos());
                let over_child = interact_pos.is_some_and(|p| {
                    blocked_rects.iter().any(|rect| rect.contains(p))
                        || st.remove_pop_rect.is_some_and(|rect| rect.contains(p))
                });
                if !over_child {
                    let resp = ui.interact(
                        card_rect,
                        ui.scope_id().with(("idx_entry", pos)),
                        egui::Sense::click(),
                    );
                    if resp.clicked() && !st.entry_suppress_click {
                        let mods = ui.input(|i| i.modifiers);
                        let multi_key = mods.command || mods.ctrl;
                        if mods.shift {
                            match st.entry_anchor.filter(|a| *a < entries.len()) {
                                Some(anchor) => {
                                    let (lo, hi) = if anchor <= pos {
                                        (anchor, pos)
                                    } else {
                                        (pos, anchor)
                                    };
                                    if multi_key {
                                        for p in lo..=hi {
                                            if !st.entry_sel.contains(&p) {
                                                st.entry_sel.push(p);
                                            }
                                        }
                                    } else {
                                        st.entry_sel = (lo..=hi).collect();
                                    }
                                }
                                None => {
                                    st.entry_sel.clear();
                                    st.entry_anchor = Some(pos);
                                }
                            }
                        } else if multi_key {
                            // Seed the set with the anchor's
                            // implicit membership before
                            // toggling: a plain click leaves
                            // the selection in the anchor alone
                            // (set empty), and toggling against
                            // the bare set dropped that entry
                            // from the effective selection —
                            // a Ctrl+click read as a plain
                            // click (user report 2026-12-01;
                            // same fix as select.rs).
                            if st.entry_sel.is_empty() {
                                if let Some(a) =
                                    st.entry_anchor.filter(|a| *a < entries.len())
                                {
                                    st.entry_sel.push(a);
                                }
                            }
                            if let Some(ix) = st.entry_sel.iter().position(|p| *p == pos) {
                                st.entry_sel.remove(ix);
                            } else {
                                st.entry_sel.push(pos);
                            }
                            // Toggling the last selected entry
                            // off empties the selection — the
                            // anchor goes too, or the
                            // entry_targets fallback would
                            // resurrect it.
                            st.entry_anchor = if st.entry_sel.is_empty() {
                                None
                            } else {
                                Some(pos)
                            };
                        } else {
                            st.entry_sel.clear();
                            st.entry_anchor = Some(pos);
                        }
                    }
                }
                ui.add_space(4.0);
                let next_insert = insert_bar(
                    ui,
                    pos + 1,
                    action,
                    st.insert_choice,
                    st.pinned_seam == Some(pos + 1),
                );
                insert_rects.push((pos + 1, next_insert));
                content_rects.push(next_insert);
                ui.add_space(4.0);
            }
            // ── Drag (long-press) + blank-click resolution ──
            // Same gate numbers as the card drag on the content
            // wall: a press arms after 250 ms held within a
            // 10 pt tolerance; earlier movement past the
            // tolerance reads as a scroll and drops the
            // candidate. Esc cancels an armed drag.
            let now = ui.input(|i| i.time);
            let primary_down = ui.input(|i| i.pointer.primary_down());
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                st.entry_drag = None;
                st.entry_press = None;
                // The pinned seam retires with the same press
                // (B line — the #30 wall's rule for its pin);
                // the app-level back key stands down while a
                // pin stands (esc_interaction_active). A
                // focused field keeps its Esc, as there.
                if ui.ctx().memory(|m| m.focused().is_none()) {
                    st.pinned_seam = None;
                }
            }
            // Blank click (press + release inside the viewport,
            // neither on any card or insert bar, ≤ 6 pt of
            // travel, no drag armed): clear anchor + multi
            // together (2026-11-26 ruling).
            if ui.input(|i| i.pointer.primary_released())
                && st.entry_drag.is_none()
                && !st.entry_suppress_click
            {
                let origin = ui.input(|i| i.pointer.press_origin());
                let release = ui.input(|i| i.pointer.interact_pos());
                if let (Some(o), Some(r)) = (origin, release) {
                    let viewport = ui.clip_rect();
                    // A click on the armed remove pop is a
                    // click on content, never a blank click.
                    let on_pop = st
                        .remove_pop_rect
                        .is_some_and(|rect| rect.contains(o) || rect.contains(r));
                    let on_content = on_pop
                        || content_rects.iter().any(|rect| rect.contains(o))
                        || content_rects.iter().any(|rect| rect.contains(r));
                    if viewport.contains(o)
                        && viewport.contains(r)
                        && !on_content
                        && o.distance(r) <= 6.0
                    {
                        st.entry_anchor = None;
                        st.entry_sel.clear();
                        // The pin retires with the selection
                        // (B line — the #30 wall's blank-click
                        // rule for its pinned seam).
                        st.pinned_seam = None;
                    }
                }
            }
            if let Some(moving) = st.entry_drag.clone() {
                if primary_down {
                    if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
                        let mut target = entries.len();
                        for (cp, rect) in &card_rects {
                            if p.y < rect.center().y {
                                target = *cp;
                                break;
                            }
                        }
                        st.entry_drop = target;
                    }
                    // The active seam is the insert affordance
                    // itself, so dragging and clicking share one
                    // exact insertion line.
                    if let Some((_, rect)) = insert_rects
                        .iter()
                        .find(|(at, _)| *at == st.entry_drop)
                    {
                        paint_insert_affordance(ui, *rect, true);
                    }
                    if let Some(press) = &st.entry_press {
                        if press.gate.armed {
                            if let Some(pos) = ui.input(|i| {
                                i.pointer.interact_pos().or_else(|| i.pointer.hover_pos())
                            }) {
                                let clip = ui.clip_rect();
                                let mut top_left = pos - press.grab;
                                top_left.x = top_left.x.clamp(
                                    clip.left(),
                                    (clip.right() - press.size.x).max(clip.left()),
                                );
                                top_left.y = top_left.y.clamp(
                                    clip.top(),
                                    (clip.bottom() - press.size.y).max(clip.top()),
                                );
                                let ghost =
                                    egui::Rect::from_min_size(top_left, press.size);
                                paint_drag_ghost(ui, ghost, &press.title, moving.len());
                            }
                        }
                    }
                } else {
                    // Release: commit the reorder (prototype
                    // drop semantics: the moving block lands at
                    // the seam; a commit records it).
                    st.entry_drag = None;
                    st.entry_press = None;
                    let target = st.entry_drop.min(entries.len());
                    let removed: Vec<Value> = moving
                        .iter()
                        .filter_map(|p| entries.get(*p).cloned())
                        .collect();
                    if !removed.is_empty() {
                        let rest: Vec<Value> = entries
                            .iter()
                            .enumerate()
                            .filter(|(ix, _)| !moving.contains(ix))
                            .map(|(_, e)| e.clone())
                            .collect();
                        let below = moving.iter().filter(|p| **p < target).count();
                        let insert_at = target.saturating_sub(below).min(rest.len());
                        let mut es = rest;
                        for (off, e) in removed.iter().enumerate() {
                            es.insert(insert_at + off, e.clone());
                        }
                        if es != entries {
                            if removed.len() == 1 {
                                st.entry_anchor = Some(insert_at);
                                st.entry_sel.clear();
                            } else {
                                st.entry_sel =
                                    (insert_at..insert_at + removed.len()).collect();
                                st.entry_anchor = Some(insert_at);
                            }
                            *action =
                                Some(IndexDetailAction::Commit(es, "排序变更"));
                        }
                    }
                }
            } else {
                let mut cancel = false;
                let mut arm = None;
                if let Some(press) = &mut st.entry_press {
                    match press.gate.update(ui.ctx()) {
                        LongPressStep::Keep => {}
                        LongPressStep::Cancel => cancel = true,
                        LongPressStep::Arm => arm = Some(press.pos),
                    }
                }
                if cancel {
                    st.entry_press = None;
                }
                if let Some(press_pos) = arm {
                    let targets = st.entry_targets();
                    let moving = if targets.len() > 1 && targets.contains(&press_pos) {
                        targets
                    } else {
                        vec![press_pos]
                    };
                    st.entry_drop = press_pos;
                    // The drag's own seam takes over the
                    // gesture: the pin stands down (B line —
                    // the #30 wall's rule).
                    st.pinned_seam = None;
                    st.entry_drag = Some(moving);
                    st.entry_suppress_click = true;
                }
                // The switched view arms no drag
                // (langswitch line B read-only): with no
                // press candidate the armed-drag branch
                // above stays unreachable — the switch also
                // retired any standing press / drag when
                // the view changed (apply_lang_switch).
                if !read_only
                    && st.entry_press.is_none()
                    && ui.input(|i| i.pointer.primary_pressed())
                {
                    if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
                        // A press that starts on the armed
                        // remove pop belongs to the pop, not
                        // to the card it floats over.
                        let mut hit = card_rects
                            .iter()
                            .find(|(_, r)| r.contains(origin))
                            .copied();
                        if st
                            .remove_pop_rect
                            .is_some_and(|rect| rect.contains(origin))
                        {
                            hit = None;
                        }
                        if let Some((cp, rect)) = hit {
                            let title = resolved
                                .get(cp)
                                .and_then(|r| r.get("unit_name"))
                                .and_then(|v| v.as_str())
                                .unwrap_or_default()
                                .to_string();
                            st.entry_press = Some(EntryPress {
                                pos: cp,
                                title,
                                gate: LongPressGate::start(now, origin),
                                grab: origin - rect.min,
                                size: rect.size(),
                            });
                        }
                    }
                }
            }
            if !primary_down && st.entry_drag.is_none() {
                st.entry_suppress_click = false;
            }
        });
    }
}
