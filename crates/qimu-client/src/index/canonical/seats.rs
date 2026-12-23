//! Split from the parent file (converge batch 5, pure move).

use super::*;

impl App {
    pub(in crate::index) fn canonical_head_entries(&self, index_id: &str) -> (Vec<Value>, Vec<Value>) {
        self.canonical_read_head(index_id).unwrap_or_default()
    }

    pub(super) fn canonical_detail_rows(
        &self, ui: &mut egui::Ui, path: &str, field: &str, title: &str,
    ) -> Option<Vec<Value>> {
        match self.call_work("GET", path, None) {
            Ok(mut v) if v[field].is_array() => {
                let Value::Array(rows) = v[field].take() else { return None };
                Some(rows)
            }
            Ok(_) => {
                index_notice(ui, title, "未收到完整的数据，请稍后重试。");
                None
            }
            Err(e) => {
                index_notice(ui, title, &e);
                None
            }
        }
    }

    pub(super) fn canonical_read_head(&self, index_id: &str) -> Result<(Vec<Value>, Vec<Value>), String> {
        let branch = if self.index.canonical_selected_id.as_deref() == Some(index_id) {
            self.index.canonical_branch.as_str()
        } else {
            "main"
        };
        let lang = self.pref_lang();
        let mut path = format!("/v1/module-indexes/{index_id}/branches/{branch}");
        if !lang.is_empty() {
            path.push_str(&format!("?language={lang}"));
        }
        let head = self.call_work("GET", &path, None)?;
        let stored = head["stored_entries"].as_array().ok_or("缺少原始条目")?;
        let resolved = head["entries"].as_array().ok_or("缺少解析条目")?;
        Ok((stored.clone(), resolved.clone()))
    }

    // Preview, playback and both export formats must use the same sequence.
    // A failed snapshot read must never silently substitute the main branch.
    fn canonical_view_entries(&self, index_id: &str) -> Result<Vec<Value>, String> {
        let detail = self.index.canonical_selected_id.as_deref() == Some(index_id);
        let mut path = if detail && self.index.viewing_pins() {
            format!("/v1/module-indexes/{index_id}/pins")
        } else if detail && self.index.history().is_some() {
            let commit = self.index.history().map(String::as_str).unwrap_or_default();
            if commit.is_empty() || self.index.canonical_compare.is_some() {
                return Err("请先打开一个历史版本".to_string());
            }
            format!("/v1/module-indexes/{index_id}/commits/{commit}")
        } else {
            return self.canonical_read_head(index_id).map(|(_, entries)| entries);
        };
        let lang = self.pref_lang();
        if !lang.is_empty() {
            path.push_str(&format!("?language={lang}"));
        }
        self.call_work("GET", &path, None)?["entries"]
            .as_array().cloned().ok_or_else(|| "未能读取索引条目".to_string())
    }

    pub(crate) fn canonical_index_deck_with_snapshot(
        &self, index_id: &str,
    ) -> Result<(Vec<u8>, i64, Value), String> {
        // Audit B1: an organization index this library does
        // not hold exports/plays through the server export
        // leg (same branch/commit/pin/language selection),
        // never a local-only "找不到此索引的提交".
        let held_locally = self.local.as_ref().is_some_and(|local| {
            local.store.lock().unwrap()
                .get_module_index(index_id).ok().flatten().is_some()
        });
        if !held_locally {
            return self.canonical_index_deck_from_server(index_id);
        }
        let local = self.local.as_ref().ok_or("本地库未打开")?;
        Self::local_index_deck(
            local,
            index_id,
            &self.canonical_index_export_selection(index_id)?,
            &|| false,
        )
    }

    pub(crate) fn local_index_deck(
        local: &crate::local_store::LocalStore,
        index_id: &str,
        selection: &Value,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Vec<u8>, i64, Value), String> {
        let (packages, scripts, snapshot) = Self::local_index_material(
            local, index_id, selection, cancelled,
            |store, _, hash| qimu_core::pptx::Package::load(&store.file_get(hash)?),
        )?;
        let bytes = Self::assemble_index_pages(&packages, &scripts, cancelled)?;
        Ok((bytes, packages.len() as i64, snapshot))
    }

    pub(crate) fn assemble_index_pages(
        packages: &[qimu_core::pptx::Package],
        scripts: &[String],
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>, String> {
        let mut deck = qimu_core::assemble::assemble(packages)?;
        if cancelled() {
            return Err(crate::tr("放映已取消").into());
        }
        for (slot, script) in scripts.iter().enumerate() {
            if !script.is_empty() {
                qimu_core::pptx::set_notes_text(&mut deck, slot, script);
            }
        }
        deck.to_bytes()
    }

    pub(crate) fn local_index_show_spec(
        local: &crate::local_store::LocalStore,
        index_id: &str,
        selection: &Value,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(crate::direct_show::ShowDeckSpec, Value), String> {
        let (pages, scripts, snapshot) = Self::local_index_material(
            local, index_id, selection, cancelled,
            |store, id, hash| Ok(crate::direct_show::SpecPage::new(
                id.to_owned(), hash.to_owned(), store.file_reader(hash)?,
            )),
        )?;
        let spec = crate::direct_show::ShowDeckSpec { pages, scripts, personalize: None };
        Ok((spec, snapshot))
    }

    fn local_index_material<T>(
        local: &crate::local_store::LocalStore,
        index_id: &str,
        selection: &Value,
        cancelled: &dyn Fn() -> bool,
        capture: impl Fn(&qimu_core::store::Store, &str, &str) -> Result<T, String>,
    ) -> Result<(Vec<T>, Vec<String>, Value), String> {
        // A cancelled show preparation must not run the whole
        // assembly anyway: Esc-then-retry would otherwise stack
        // full-deck workers behind the store lock.
        if cancelled() {
            return Err(crate::tr("放映已取消").into());
        }
        let requested = selection["language"].as_str();
        let pins = selection["pins"].as_bool().unwrap_or(false);
        let history = selection["commit_id"].as_str();
        // Read the commit and its material together. A later branch change while
        // the user picks a file must not change the export ledger's attribution.
        let (packages, scripts, snapshot) = {
            let store = local.lock_timed("canonical_index_deck");
            let branch = selection["branch"].as_str().unwrap_or("main");
            let commit_id = if pins {
                store.list_module_index_pins(index_id)?.ok_or("尚未发布到钉板")?.commit_id
            } else if let Some(id) = history {
                id.to_owned()
            } else {
                store.get_module_index_branch_head(index_id, branch)?.ok_or("当前分支还没有提交")?
            };
            let commit = store.get_module_index_commit(&commit_id)?
                .filter(|c| c.index_id == index_id).ok_or("找不到此索引的提交")?;
            let entries = if pins {
                store.read_module_index_pins_resolved_for_surface(
                    index_id, qimu_core::module_model::StrategySurface::Showroom, requested,
                )?
            } else {
                store.read_module_index_entries_resolved_for_language(&commit_id, requested)?
            };
            let (entries, missing_modules) = store.playable_index_entries(index_id, pins, entries)?;
            let read = |id: &str, hash: &str| {
                if cancelled() { return Err(crate::tr("放映已取消").into()); }
                capture(&store, id, hash)
            };
            let frozen = pins && store.get_module_index_publish_strategy(index_id)?
                == qimu_core::module_model::PublishStrategy::Frozen;
            let material = if frozen { store.frozen_material_with(index_id, read)? } else { None };
            let (packages, bindings, scripts) = match material {
                Some(material) => material,
                None => store.canon_material_with(&entries, read)?,
            };
            let rows: Vec<_> = bindings.iter().enumerate().map(|(i, binding)| json!({
                "entry_id": entries.get(i)
                    .and_then(|e| serde_json::from_str::<Value>(&e.entry_json).ok())
                    .and_then(|v| v.get("entry_id").and_then(Value::as_str).map(str::to_owned))
                    .unwrap_or_default(),
                "module_id": binding.unit_id,
                "module_name": store.get_module_record(&binding.unit_id)
                    .ok().flatten().map(|m| m.name).unwrap_or_default(),
                "version_id": binding.version_id,
                "number": binding.version_semver,
                "language": entries.get(i).map(|e| e.language.as_str()).unwrap_or_default(),
                "page_count": binding.page_fps.len(),
            })).collect();
            let snapshot = json!({
                "branch": if pins || history.is_some() {
                    commit.branch.as_str()
                } else { branch },
                "commit_id": commit_id,
                "entries": rows, "missing_modules": missing_modules,
            });
            (packages, scripts, snapshot)
        };
        if cancelled() {
            return Err(crate::tr("放映已取消").into());
        }
        if packages.is_empty() {
            return Err(if snapshot["missing_modules"].as_array().is_some_and(|v| !v.is_empty()) {
                tr("没有可用页面，请恢复或替换缺失模块").to_string()
            } else { tr("没有可导出的页面").to_string() });
        }
        Ok((packages, scripts.into_iter().flatten().collect(), snapshot))
    }

    /// Server leg of the index deck (audit B1): the export
    /// route assembles the same selection the local leg
    /// would — pin board, opened history commit, or the
    /// standing branch head — and returns the deck plus the
    /// version snapshot for the export ledger.
    pub(crate) fn canonical_index_export_selection(&self, index_id: &str) -> Result<Value, String> {
        let detail = self.index.canonical_selected_id.as_deref() == Some(index_id);
        let pins = detail && self.index.viewing_pins();
        let commit_id = if detail && !pins && self.index.history().is_some() {
            let id = self.index.history().cloned().unwrap_or_default();
            if id.is_empty() || self.index.canonical_compare.is_some() {
                return Err("请先打开一个历史版本".to_string());
            }
            Some(id)
        } else {
            None
        };
        let branch = if detail { self.index.canonical_branch.clone() } else { "main".to_string() };
        let lang = self.pref_lang();
        Ok(json!({
            "branch": branch,
            "commit_id": commit_id,
            "pins": pins,
            "language": (!lang.is_empty()).then_some(lang.as_str()),
        }))
    }

    fn canonical_index_deck_from_server(
        &self, index_id: &str,
    ) -> Result<(Vec<u8>, i64, Value), String> {
        let response = self.call(
            "POST", &format!("/v1/module-indexes/{index_id}/export"),
            Some(self.canonical_index_export_selection(index_id)?),
        )?;
        let bytes = crate::share_bytes::server_export_bytes(
            &response, "服务端导出未返回文件内容",
        )?;
        let count = response.get("page_count").and_then(Value::as_i64)
            .filter(|n| *n > 0)
            .ok_or("服务端导出未返回页数")?;
        let snapshot = response.get("snapshot").cloned()
            .filter(Value::is_object)
            .ok_or("服务端导出未返回版本快照")?;
        Ok((bytes, count, snapshot))
    }

    /// The bottom bar's view target over one index (line
    /// WC): the index's whole presented page sequence —
    /// every head entry's resolved version contributing
    /// its presented-language group in entry order, the
    /// views-unification construction (rulings 2026-11-30:
    /// an index views as the deck its entries resolve to).
    /// Mirrors the work face's own per-entry read: the
    /// presentation language is the global preference, the
    /// landed group is whatever the chain resolves. Also
    /// returns the notes construction's parts (page titles
    /// and the note references keyed by (version, slot),
    /// collision-free across entries). `None` when the
    /// index presents no page at all.
    pub(crate) fn canonical_index_view_parts(
        &mut self,
        index_id: &str,
    ) -> Option<(
        String,
        Vec<crate::ShowroomPage>,
        Vec<String>,
        std::collections::HashMap<(String, usize), crate::CanonNoteRef>,
    )> {
        let indexes = self
            .call_work("GET", "/v1/module-indexes", None)
            .ok()
            .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let name = indexes
            .iter()
            .find(|ix| s(ix, "id") == index_id)
            .map(|ix| s(ix, "name"))
            .unwrap_or_default();
        if name.is_empty() {
            return None;
        }
        let resolved = self.canonical_view_entries(index_id).ok()?;
        let mut pages: Vec<crate::ShowroomPage> = Vec::new();
        let mut titles: Vec<String> = Vec::new();
        let mut canon_notes: std::collections::HashMap<
            (String, usize),
            crate::CanonNoteRef,
        > = std::collections::HashMap::new();
        // Audit B2: one unreadable entry is skipped with a
        // summary note, never the whole preview.
        let mut failed_entries = 0usize;
        let refs = self.reference_snapshot().ok();
        let frozen_board = self.index.canonical_selected_id.as_deref() == Some(index_id)
            && self.index.viewing_pins() && self.local.as_ref().is_some_and(|local| {
                let store = local.lock_timed("index_preview");
                store.get_module_index_publish_strategy(index_id).ok()
                    == Some(qimu_core::module_model::PublishStrategy::Frozen)
                    && store.read_module_index_frozen_manifest(index_id).ok().flatten().is_some()
            });
        for resolved_entry in resolved {
            if !frozen_board && refs.as_ref().is_some_and(|r|
                r.missing.contains_key(&canonical_entry_module_id(&resolved_entry))) {
                continue;
            }
            let version_id = s(&resolved_entry, "version_id");
            if version_id.is_empty() {
                continue;
            }
            let presentation = s(&resolved_entry, "language");
            let resp = match self.call_work(
                "GET",
                &format!("/v1/module-versions/{version_id}/pages?language={presentation}"),
                None,
            ) {
                Ok(resp) => resp,
                Err(_) => {
                    failed_entries += 1;
                    continue;
                }
            };
            let (resolved_lang, _, entry_pages) =
                crate::content_detail::canonical_pages_from(&resp);
            let payload = s(&resolved_entry, "entry_json");
            let slots = if let Some(selected) = qimu_core::module_model::entry_single_page(&payload) {
                let Some(slot) = entry_pages.iter().position(|p| p.id == selected.page_id
                    && p.group_id == selected.group_id && p.reference_id == selected.reference_id) else {
                    failed_entries += 1;
                    continue;
                };
                vec![slot]
            } else {
                qimu_core::module_model::entry_page_order(&payload, entry_pages.len())
            };
            for slot in slots {
                let p = &entry_pages[slot];
                pages.push(crate::ShowroomPage {
                    version_id: version_id.clone(),
                    slot,
                    note: p.notes_text.clone(),
                    lang: resolved_lang.clone(),
                });
                titles.push(p.title.clone());
                canon_notes.insert(
                    (version_id.clone(), slot),
                    crate::CanonNoteRef {
                        page_id: p.id.clone(),
                        reference_id: p.reference_id.clone(),
                        content_hash: p.content_hash.clone(),
                        title: p.title.clone(),
                        description: p.description.clone(),
                    },
                );
            }
        }
        if failed_entries > 0 {
            self.msg = format!(
                "{failed_entries} 个条目读取失败，已跳过，其余条目照常预览"
            );
        }
        if pages.is_empty() {
            return None;
        }
        Some((name, pages, titles, canon_notes))
    }

    /// Whether the index presents at least one page (line
    /// WC): the bottom bar's view and export seats light
    /// on this — the head read's resolved half naming a
    /// version is the cheap form; the click constructions
    /// re-verify against the real page reads.
    pub(crate) fn canonical_index_has_pages(&self, index_id: &str) -> bool {
        let resolved = self.canonical_view_entries(index_id).unwrap_or_default();
        resolved.iter().any(|e| !s(e, "version_id").is_empty())
    }

    /// The bottom bar's 播放 / 演示者 over one index
    /// (line WC): the index's pages assembled into deck
    /// bytes through the local material channel (the
    /// module_index assembly the share seat's byte source
    /// also spends) and fed to the hosted show — the
    /// views-unification construction, an index plays as
    /// the deck its entries resolve to.
    pub(crate) fn open_canonical_index_show(&mut self, index_id: &str, mode: DcMode) {
        let local_index = self.local.as_ref().and_then(|local| {
            local.lock_timed("index_show").get_module_index(index_id).ok().flatten()
        });
        if let Some(index) = local_index {
            match self.canonical_index_export_selection(index_id) {
                Ok(selection) => self.queue_index_show(index.name, index_id.to_owned(), selection, mode),
                Err(e) => self.say(craft_i18n::fmt(tr("演示失败：{e}"), &[("e", &e)])),
            }
            return;
        }
        let indexes = self
            .call_work("GET", "/v1/module-indexes", None)
            .ok()
            .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let name = indexes
            .iter()
            .find(|ix| s(ix, "id") == index_id)
            .map(|ix| s(ix, "name"))
            .unwrap_or_default();
        match self.canonical_index_deck_from_server(index_id) {
            Ok((bytes, count, snapshot)) => {
                if let Some(from) = self.index_show_start(&snapshot, count.max(0) as usize) {
                    self.open_deck_views(&name, &bytes, count, mode, from);
                }
            }
            Err(e) => self.say(craft_i18n::fmt(tr("演示失败：{e}"), &[("e", &e)])),
        }
    }

    pub(crate) fn index_show_start(&mut self, snapshot: &Value, count: usize) -> Option<usize> {
        let missing: Vec<String> = snapshot["missing_modules"].as_array().into_iter()
            .flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
        if !self.confirm_skip(&missing, count) { return None; }
        // A live view's current page wins, then the first page of the
        // active entry. Missing entries contribute no pages.
        Some(self.slot_selected_page().unwrap_or_else(|| {
            let Some(active) = self.canonical_active_entry_id() else { return 0 };
            let mut offset = 0usize;
            for row in snapshot["entries"].as_array().into_iter().flatten() {
                if s(row, "entry_id") == active {
                    return offset;
                }
                offset += row["page_count"].as_i64().unwrap_or(0).max(0) as usize;
            }
            0
        }))
    }

    /// Open the publish-to-organization dialog for one
    /// index (line XM1): the toolbar 发布到组织 seat's
    /// landing — the dialog is face-level state on this
    /// face, so arming it here opens it over the wall or
    /// the workspace alike. The record read is the same
    /// list read the face's own arming spends. The commit
    /// choice follows the pin board (user ruling
    /// 2026-12-21): the pinned set is the index's formal
    /// release, so while a board stands it is the ONLY
    /// source offered — a working or historical commit is
    /// published by re-pinning it first, never by picking
    /// it here over the board. With no board, the caller's
    /// named commit (showroom/picker anchor, detail head,
    /// opened history) is the default and head / history
    /// stay selectable; a caller naming no commit defaults
    /// to the head. A failed source read is
    /// recorded in `submission_source_error` and blocks
    /// confirmation instead of silently changing the
    /// default (audit B1/B5).
    pub(crate) fn canonical_open_submission(
        &mut self,
        index_id: &str,
        commit_id: Option<String>,
    ) {
        let indexes = self
            .call_work("GET", "/v1/module-indexes", None)
            .ok()
            .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let title = indexes
            .iter()
            .find(|ix| s(ix, "id") == index_id)
            .map(|x| s(x, "name"))
            .filter(|name| !name.is_empty())
            .or_else(|| {
                // A detached release anchor names no index
                // row: its show's title is the dialog title,
                // never a blank the confirm then refuses.
                self.local.as_ref().and_then(|local| {
                    local
                        .lock_timed("submission_release_title")
                        .local_release_title(index_id, commit_id.as_deref())
                        .ok()
                        .flatten()
                })
            })
            .unwrap_or_default();
        let mut sources = Vec::new();
        let mut source_errors: Vec<String> = Vec::new();
        let mut commit_id = commit_id;
        if let Some(local) = &self.local {
            let store = local.lock_timed("submission_sources");
            let detail = self.index.canonical_selected_id.as_deref() == Some(index_id);
            let branch = if detail { self.index.canonical_branch.as_str() } else { "main" };
            // Some(true) = published board stands, Some(false)
            // = none, None = the read failed (not "no board").
            // The board is read first: while it stands it is
            // the only source, and the working-face reads
            // below are not spent at all.
            let board_read = match store.list_module_index_pins(index_id) {
                Ok(Some(board)) => {
                    sources.push((None, format!("已发布版本 · {}", board.commit_id)));
                    Some(true)
                }
                Ok(None) => Some(false),
                Err(e) => {
                    source_errors.push(format!("已发布版本（钉板）读取失败：{e}"));
                    None
                }
            };
            let head = if board_read == Some(true) {
                None
            } else {
                match store.get_module_index_branch_head(index_id, branch) {
                    Ok(head) => head,
                    Err(e) => {
                        source_errors.push(format!("当前已保存版本读取失败：{e}"));
                        None
                    }
                }
            };
            if board_read != Some(true) {
                if let Some(id) = &head {
                    sources.push((Some(id.clone()), format!("当前已保存版本 · {branch} · {id}")));
                }
                match store.list_module_index_commits(index_id, branch) {
                    Ok(commits) => {
                        for commit in commits {
                            if head.as_ref() != Some(&commit.id) {
                                sources.push((Some(commit.id.clone()), format!("历史版本 · {} · {}", commit.message, commit.id)));
                            }
                        }
                    }
                    Err(e) => {
                        source_errors.push(format!("历史版本读取失败：{e}"));
                    }
                }
            }
            commit_id = submission_default_commit(commit_id, board_read, head.clone());
            // An anchored commit outside this branch's
            // history still stands as a selectable source
            // (never over a standing board: the default is
            // the board there, so nothing inserts).
            if let Some(id) = &commit_id {
                if !sources.iter().any(|(choice, _)| choice == &commit_id) {
                    sources.insert(0, (Some(id.clone()), format!("选定版本 · {id}")));
                }
            }
        } else {
            source_errors.push("本地库未打开".to_string());
        }
        self.index.submission_sources = sources;
        self.index.submission_source_error = source_errors.join("；");
        self.index.submission_check.clear();
        let supersedes_options = self.submission_supersedes_options(Some(index_id));
        self.index.submission_preview = None;
        self.index.canonical_submission = Some(CanonicalSubmission {
            target: CanonicalSubmissionTarget::Index {
                index_id: index_id.to_string(),
                commit_id,
            },
            title,
            folder_id: String::new(),
            scope: qimu_core::store::SCOPE_ORG_PUBLIC.to_string(),
            publish_strategy:
                qimu_core::module_model::PublishStrategy::Reviewed.as_str().to_string(),
            intro: String::new(),
            note: String::new(),
            supersedes: String::new(),
            supersedes_options,
            page_set_language: String::new(),
            page_set_options: Vec::new(),
        });
    }

    /// Arm the submission dialog on a MODULE target (line
    /// YH — the #30 wall's 提交新版本 seat): the package will
    /// carry the module's standing resolution, frozen. The
    /// dialog title is the module's own name, read through
    /// the same modules list read the faces spend.
    pub(crate) fn canonical_open_submission_module(&mut self, module_id: &str) {
        let modules = self
            .call_work("GET", "/v1/modules", None)
            .ok()
            .and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let title = modules
            .iter()
            .find(|m| s(m, "id") == module_id)
            .map(|m| s(m, "name"))
            .unwrap_or_default();
        let supersedes_options = self.submission_supersedes_options(None);
        self.index.submission_sources.clear();
        self.index.submission_source_error.clear();
        self.index.submission_check.clear();
        self.index.submission_preview = None;
        self.index.canonical_submission = Some(CanonicalSubmission {
            target: CanonicalSubmissionTarget::Module {
                module_id: module_id.to_string(),
            },
            title,
            folder_id: String::new(),
            scope: qimu_core::store::SCOPE_ORG_PUBLIC.to_string(),
            publish_strategy:
                qimu_core::module_model::PublishStrategy::Reviewed.as_str().to_string(),
            intro: String::new(),
            note: String::new(),
            supersedes: String::new(),
            supersedes_options,
            page_set_language: String::new(),
            page_set_options: self.submission_page_set_options(module_id, None),
        });
    }

    /// Arm the submission dialog on a VERSION target (line
    /// YH — the #31 face's 提交新版本 seat): the package will
    /// carry exactly the named version, frozen. The caller
    /// (the toolbar seat) builds the dialog title from the
    /// face's own snapshot — module name and version number
    /// are both already on that face, so no extra read
    /// stands behind this seat.
    pub(crate) fn canonical_open_submission_version(
        &mut self,
        module_id: &str,
        version_id: &str,
        title: String,
    ) {
        let supersedes_options = self.submission_supersedes_options(None);
        self.index.submission_sources.clear();
        self.index.submission_source_error.clear();
        self.index.submission_check.clear();
        self.index.submission_preview = None;
        self.index.canonical_submission = Some(CanonicalSubmission {
            target: CanonicalSubmissionTarget::Version {
                module_id: module_id.to_string(),
                version_id: version_id.to_string(),
            },
            title,
            folder_id: String::new(),
            scope: qimu_core::store::SCOPE_ORG_PUBLIC.to_string(),
            publish_strategy:
                qimu_core::module_model::PublishStrategy::Reviewed.as_str().to_string(),
            intro: String::new(),
            note: String::new(),
            supersedes: String::new(),
            supersedes_options,
            page_set_language: String::new(),
            page_set_options: self
                .submission_page_set_options(module_id, Some(version_id)),
        });
    }

    /// Language groups the carried version owns, for
    /// the single page-set selector (user model
    /// 2026-12-20). A failed read offers no selector —
    /// the whole-version road never depends on it.
    fn submission_page_set_options(
        &self,
        module_id: &str,
        version_id: Option<&str>,
    ) -> Vec<String> {
        self.local
            .as_ref()
            .and_then(|l| l.submission_page_set_languages(module_id, version_id).ok())
            .unwrap_or_default()
    }

    /// My rejected/expired submissions the dialog's
    /// supersedes selector may offer (line T7), read once
    /// at arm time from the same ledger the submissions
    /// face reads. A failed read offers nothing — the
    /// fresh-submission road never depends on it.
    fn submission_supersedes_options(
        &mut self,
        source_index_id: Option<&str>,
    ) -> Vec<(String, String)> {
        let items = self
            .call("GET", "/v1/submissions?mine=1", None)
            .ok()
            .and_then(|v| v.get("items").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        canonical_supersedes_options(&items, source_index_id)
    }

    /// Open the submission create picker (line T7): the
    /// entry for starting a submission with no face
    /// selection naming the object — the toolbar seat
    /// with nothing selected, and the submissions face's
    /// create button. The org gates stand at the entry,
    /// in the toolbar seat's posture: they speak through
    /// msg and only a gated-through click opens the
    /// picker, so the pick never ends at a dead confirm.
    pub(crate) fn canonical_open_submission_pick(&mut self) {
        if self.require_org_online("发布到组织") && self.need_identity("发布到组织") {
            let indexes = self
                .call_work("GET", "/v1/module-indexes", None)
                .ok()
                .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            let local = self.local.clone();
            let rows =
                canonical_submission_pick_rows(&indexes, &self.local_showroom, &|id| {
                    local
                        .as_ref()
                        .map(|l| l.holds_module_index(id))
                        .unwrap_or(false)
                });
            self.index.canonical_submission_pick = Some(CanonicalSubmissionPick {
                rows,
                ..Default::default()
            });
        }
    }

    /// The create picker itself (line T7): local indexes
    /// and local presentations, one selection session —
    /// click selects, double-click or 选择并发布 arms the
    /// standing submission dialog on the pick (the same
    /// dialog, the same package road, the same review
    /// chain; this face only chooses the object). The
    /// search narrows by name in place.
    pub(crate) fn canonical_submission_pick_panel(&mut self, ctx: &egui::Context) {
        let Some(mut pick) = self.index.canonical_submission_pick.take() else {
            return;
        };
        let rows = pick.rows.clone();
        let term = pick.search.trim().to_lowercase();
        let mut chosen: Option<CanonicalSubmissionPickRow> = None;
        let mut cancel = false;
        let dialog = crate::modal_kit::show(
            ctx,
            crate::modal_kit::ModalSpec::new(
                egui::Id::new("canonical-submission-pick"),
                "发布到组织",
                ChromeIcon::Bell,
            )
            .no_icon()
            .width(420.0),
            |ui| {
                ui.label("选择要发布到组织的索引或演示，提交后进入审批，审核通过后由管理员上架。");
                ui.add_space(6.0);
                ui.add(
                    egui::TextEdit::singleline(&mut pick.search)
                        .hint_text("按名称搜索")
                        .desired_width(360.0),
                );
                ui.add_space(6.0);
                let visible: Vec<&CanonicalSubmissionPickRow> = rows
                    .iter()
                    .filter(|row| {
                        term.is_empty() || row.label.to_lowercase().contains(&term)
                    })
                    .collect();
                if visible.is_empty() {
                    ui.label("本地库里没有可发布到组织的索引或演示。");
                } else {
                    egui::ScrollArea::vertical()
                        .max_height(320.0)
                        .show(ui, |ui| {
                            for row in visible {
                                let key = (
                                    row.presentation,
                                    row.index_id.clone(),
                                    row.commit_id.clone(),
                                );
                                let kind = if row.presentation { "演示" } else { "索引" };
                                let resp = ui.selectable_label(
                                    pick.selected.as_ref() == Some(&key),
                                    format!("{kind} · {}", row.label),
                                );
                                if resp.clicked() {
                                    pick.selected = Some(key.clone());
                                }
                                if resp.double_clicked() {
                                    chosen = Some(row.clone());
                                }
                            }
                        });
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let picked = rows.iter().find(|row| {
                        pick.selected.as_ref()
                            == Some(&(
                                row.presentation,
                                row.index_id.clone(),
                                row.commit_id.clone(),
                            ))
                    });
                    if ui
                        .add_enabled(picked.is_some(), egui::Button::new("选择并发布"))
                        .clicked()
                    {
                        chosen = picked.cloned();
                    }
                    if ui.button("取消").clicked() {
                        cancel = true;
                    }
                });
            },
        );
        if dialog.should_close() && chosen.is_none() {
            cancel = true;
        }
        if let Some(row) = chosen {
            // The dialog arms on the pick through the
            // standing index seat: a presentation row's
            // anchored commit rides and stays the dialog
            // default; an index row names no commit, so
            // the source list defaults it (published
            // board if any, else the head).
            self.canonical_open_submission(&row.index_id, row.commit_id.clone());
        } else if !cancel {
            self.index.canonical_submission_pick = Some(pick);
        }
    }

    /// Render the armed submission dialog on a face OTHER
    /// than the index face (line YH): the dialog state lives
    /// on the index face's state, but the toolbar's
    /// 发布到组织 / 提交新版本 seat now arms it from
    /// the showroom, #30 and #31 as
    /// well — the shell calls this after the page body on
    /// every non-index page, and the same panel (its own
    /// title rides inside) renders in a window so the dialog
    /// stands over whatever face armed it. The actions drain
    /// through the same apply path the index face spends;
    /// the confirm/cancel arms never read the index/module
    /// lists, so empty lists are honest here. On the index
    /// page the face itself renders the panel — this seat
    /// stands down there.
    pub(crate) fn canonical_submission_overlay_ui(&mut self, ctx: &egui::Context) {
        // The create picker (line T7) is a modal on every
        // face, the index page included — it arms the
        // dialog, which then renders by the rule below.
        self.canonical_submission_pick_panel(ctx);
        if self.page == Page::Index || self.index.canonical_submission.is_none() {
            return;
        }
        let mut actions: Vec<CanonicalAction> = Vec::new();
        // Converge batch 3: the bare popup-frame Window
        // is the standard modal's no-header form (the
        // panel carries its own title, as it does on
        // the index face); backdrop and Esc land on
        // the panel's own cancel action.
        let dialog = crate::modal_kit::show(
            ctx,
            crate::modal_kit::ModalSpec::new(
                egui::Id::new("canonical-submission-overlay"),
                "",
                ChromeIcon::Bell,
            )
            .no_header()
            .width(420.0),
            |ui| {
                self.canonical_submission_panel(ui, &mut actions);
            },
        );
        if dialog.should_close()
            && !actions
                .iter()
                .any(|a| matches!(a, CanonicalAction::ConfirmSubmission))
        {
            actions.push(CanonicalAction::CancelSubmission);
        }
        if !actions.is_empty() {
            self.canonical_apply_actions(actions, &[], &[]);
        }
    }

    /// Arm the face's own index-management dialog on its
    /// Delete kind for one index (line WC): the bottom
    /// bar's delete seat on this face spends the in-face
    /// 删除索引 landing — the standard confirm the manage
    /// panel renders, whose confirm runs the delete route
    /// with its full cleanup. The record read is the same
    /// list read the face's own arming spends.
    pub(crate) fn canonical_arm_delete_indexes(
        &mut self,
        index_ids: &[String],
    ) -> Vec<String> {
        let indexes = self
            .call_work("GET", "/v1/module-indexes", None)
            .ok()
            .and_then(|v| v.get("indexes").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let found: Vec<&Value> = index_ids
            .iter()
            .filter_map(|id| indexes.iter().find(|ix| &s(ix, "id") == id))
            .collect();
        let missing: Vec<String> = index_ids
            .iter()
            .filter(|id| !found.iter().any(|ix| &s(ix, "id") == *id))
            .cloned()
            .collect();
        if let Some(record) = found.first() {
            self.index.canonical_index_manage = Some(CanonicalIndexManage {
                index_id: s(record, "id"),
                kind: CanonicalIndexManageKind::Delete,
                name: s(record, "name"),
                folder_id: s(record, "folder_id"),
                note: s(record, "note"),
                delete_ids: found.iter().map(|ix| s(ix, "id")).collect(),
            });
        }
        missing
    }

    /// Render + answer the armed index-delete confirm
    /// outside the index face (old-tail T2: the search
    /// page's index hits arm the same confirm through the
    /// one delete resolver, and it must answer on the page
    /// that armed it, not wait for the next visit to #20).
    /// Delete kind only — the other manage kinds stay the
    /// index face's own panels. Same panel, same actions,
    /// same execution as on the face.
    pub(crate) fn canonical_index_delete_confirm_ui(
        &mut self,
        ui: &mut egui::Ui,
    ) {
        if !matches!(
            self.index
                .canonical_index_manage
                .as_ref()
                .map(|m| m.kind),
            Some(CanonicalIndexManageKind::Delete)
        ) {
            return;
        }
        let mut actions: Vec<CanonicalAction> = Vec::new();
        self.canonical_index_manage_panel(ui, &mut actions);
        if !actions.is_empty() {
            self.canonical_apply_actions(actions, &[], &[]);
        }
    }

    /// The entry card currently active on the open index's
    /// wall, if any — the activation read both toolbar
    /// seats and the review ladder key on.
    pub(crate) fn canonical_active_entry_id(&self) -> Option<String> {
        // The delete resolver's "index_entry" read spends
        // the same gate as the clipboard seat: the active
        // card must name a stored entry of the open index.
        if !self.canonical_entry_clip_ready() {
            return None;
        }
        let list = self.canonical_list_id();
        match self.page_ref.target.current() {
            crate::page_ref_state::ActivationTarget::Card(card) if card.list == list => {
                Some(card.reference_id.clone())
            }
            _ => None,
        }
    }

    /// The 人工复核 seat's object on this face, on the
    /// bottom-to-top ladder (user ruling 2026-12-12): with
    /// an entry card active the object is that entry's
    /// resolved VERSION (the bottom rung — its mark then
    /// shows wherever the version is referenced); with no
    /// card active the object is the INDEX itself, open
    /// detail or wall selection alike, and the mark lands
    /// on the index row alone, never on the versions
    /// inside. The history / pins faces are other objects:
    /// no target while either stands. Returns
    /// (is_version, id).
    pub(crate) fn canonical_review_target(&self) -> Option<(bool, String)> {
        if self.index.canonical_selected_id.is_some() && !self.canonical_entry_wall_active() {
            return None;
        }
        let Some(index_id) = self.index.canonical_selected_id.clone() else {
            // The #20 wall: a selected index card is the
            // index object itself.
            return self
                .index
                .canonical_wall_selected_id
                .clone()
                .map(|id| (false, id));
        };
        if self.canonical_active_entry_id().is_some() {
            let targets = self.canonical_seat_targets();
            if let Some((_, vid, _, _)) = targets.first() {
                return Some((true, vid.clone()));
            }
            return None;
        }
        Some((false, index_id))
    }

    /// The toolbar seats' targets on this face (line UB,
    /// gap G-U1): the (module id, resolved version id,
    /// module name, resolved language) quadruples the
    /// 翻译 / 人工复核 seats act
    /// on, resolved through this face's own head read — the
    /// resolved half answers in the presentation language,
    /// so the seats act on the very versions the user sees
    /// (rulings 2026-12-04; 2026-12-06 00:18). With an
    /// active entry card the seat's object is that ONE
    /// entry; with no card active it is the whole open index
    /// (an open detail is its own object — the seats'
    /// standing rule). The history face and the pins face
    /// are other objects: no targets while either stands.
    pub(crate) fn canonical_seat_targets(&self) -> Vec<(String, String, String, String)> {
        let Some(index_id) = self.index.canonical_selected_id.clone() else {
            return Vec::new();
        };
        if self.index.canonical_selected_id.is_some() && !self.canonical_entry_wall_active() {
            return Vec::new();
        }
        let (stored, resolved) = self.canonical_head_entries(&index_id);
        if stored.is_empty() {
            return Vec::new();
        }
        let active = self.canonical_active_entry_id();
        let modules = self
            .call_work("GET", "/v1/modules", None)
            .ok()
            .and_then(|v| v.get("modules").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        let mut out = Vec::new();
        for (stored_entry, resolved_entry) in canonical_pair_entries(&stored, &resolved) {
            if let Some(active_id) = &active {
                if canonical_entry_id(&stored_entry) != *active_id {
                    continue;
                }
            }
            let module_id = canonical_entry_module_id(&stored_entry);
            let version_id = s(&resolved_entry, "version_id");
            if module_id.is_empty() || version_id.is_empty() {
                continue;
            }
            let name = modules
                .iter()
                .find(|m| s(m, "id") == module_id)
                .map(|m| s(m, "name"))
                .unwrap_or_default();
            out.push((module_id, version_id, name, s(&resolved_entry, "language")));
            if active.is_some() {
                break;
            }
        }
        out
    }

    /// Fix the named index down as a local presentation
    /// (line YH — the local-fix road, a separate button from
    /// 发布到组织 by the user's ruling): freeze every entry at
    /// its current resolution into a fresh local index and
    /// file it in the local showroom (「我的」). Purely
    /// local — no gates, no server call. The seat is the
    /// toolbar icon beside 发布到组织 (line YN, user ruling
    /// 2026-12-07 13:40); it calls this helper directly,
    /// so no CanonicalAction carries the road any more.
    pub(crate) fn fix_index_local_presentation(&mut self, index_id: &str) {
        // Purely local, no org gates — the freeze and the
        // showroom filing both run against the local
        // library in-process, and the receipt names where
        // the product stands (the VZ copy seat's wording
        // discipline).
        let detail = self.index.canonical_selected_id.as_deref() == Some(index_id);
        let branch = if detail { self.index.canonical_branch.as_str() } else { "main" };
        let published = detail && self.index.viewing_pins();
        let history = if detail && !published { self.index.history().map(String::as_str) } else { None };
        if history.is_some() && (history == Some("") || self.index.canonical_compare.is_some()) {
            self.msg = "请先打开一个历史版本".into();
            return;
        }
        match self.local.as_ref().map(|l| {
            l.fix_index_as_local_presentation(index_id, branch, history, published)
        })
        {
            Some(Ok(row)) => {
                let show=s(&row,"id");
                let folder=s(&row,"folder_id");
                if !folder.is_empty() && !self.local_showroom.iter().any(|item|s(item,"id")==show){
                    self.set_library_item_folder(&show,&folder);
                }
                self.refresh_local();
                let published = s(&row, "published_tag");
                let presenting = s(&row, "presenting_tag");
                self.msg = if !presenting.is_empty() && presenting != published {
                    crate::tr("已发布到本机演示「{title}」：本次发布 {published}，演示当前呈现 {presenting}，在演示厅「我的」· 本地演示")
                        .replace("{title}", &s(&row, "title"))
                        .replace("{published}", &published)
                        .replace("{presenting}", &presenting)
                } else {
                    crate::tr("已发布到本机演示「{title}」{tag}，在演示厅「我的」· 本地演示")
                        .replace("{title}", &s(&row, "title"))
                        .replace("{tag}", &presenting)
                };
            }
            Some(Err(e)) => {
                self.msg = format!("固定失败：{e}");
            }
            None => {
                self.msg = "固定失败：本地库未打开".to_string();
            }
        }
    }

    /// The import drain's seam import-insert hand-off
    /// (line ZA): an import started from an insertion seam
    /// (the ImportPptAtSeam arm) has landed — run the
    /// composition's second half. The standing insertion
    /// (ConfirmPick, through the same apply path the face
    /// itself spends) runs with the landed modules as
    /// follow-latest picks at the ticket's captured seam;
    /// every other outcome composes the honest receipt
    /// over the import's own wording. Called only from
    /// the import drain's success beat; the failure beat
    /// and every prompt exit call the abandon below.
    pub(crate) fn canonical_import_insert_finish(
        &mut self,
        import_msg: &str,
        landed_modules: &[String],
        imported_index: Option<&str>,
    ) {
        let Some(ticket) = self.index.canonical_import_insert.take() else {
            return;
        };
        let plan = canonical_import_insert_plan(
            &ticket,
            self.index.canonical_selected_id.as_deref(),
            landed_modules,
            self.index.canonical_pick_open,
        );
        let outcome = match plan {
            CanonicalImportInsertPlan::Nothing => return,
            CanonicalImportInsertPlan::NotInserted => {
                let reason = if self.index.canonical_pick_open {
                    "插入面板正在使用中"
                } else {
                    "你已离开原索引"
                };
                CanonicalImportInsertOutcome::NotInserted(reason.to_string())
            }
            CanonicalImportInsertPlan::InsertHere(_) => {
                // Import may have reused a historical version or permuted
                // its pages. Copy the actual entries instead of looking up
                // today's latest version by module ID.
                let insert = (|| -> Result<(), String> {
                    let source = imported_index.ok_or_else(|| tr("导入索引尚未生成，请先重试建索引"))?;
                    let (incoming, _) = self.canonical_read_head(source)?;
                    if incoming.is_empty() { return Err(tr("导入索引没有条目").into()); }
                    let (stored, _) = self.canonical_read_head(&ticket.index_id)?;
                    let ids: Vec<_> = stored.iter().map(canonical_entry_id).collect();
                    let at = match ticket.anchor.resolve_for_copy(&ids) {
                        crate::page_ref_state::AnchorResolution::Exact(at)
                        | crate::page_ref_state::AnchorResolution::Degraded(at) => at,
                        crate::page_ref_state::AnchorResolution::Invalid => return Err(tr("插入位置已失效").into()),
                    };
                    let mut rows: Vec<_> = stored.iter().map(canonical_commit_row).collect();
                    rows.splice(at..at, incoming.iter().map(canonical_commit_row));
                    if !self.canonical_commit_entries(&ticket.index_id, rows, "插入导入条目") {
                        return Err(self.msg.clone());
                    }
                    let branch = self.index.canonical_branch.clone();
                    let after = self.canonical_stored_entries_on(&ticket.index_id, &branch);
                    self.canonical_record_entry_history(vec![(ticket.index_id.clone(), branch, stored, after)]);
                    self.page_ref.target.insert_succeeded();
                    Ok(())
                })();
                match insert {
                    Ok(()) => CanonicalImportInsertOutcome::Inserted(None),
                    Err(e) => CanonicalImportInsertOutcome::NotInserted(e),
                }
            }
        };
        self.msg = canonical_import_insert_receipt(import_msg, &outcome);
    }

    /// Drop a seam import-insert ticket without inserting
    /// (line ZA): the import ended without a success beat
    /// (its failure beat, a plan / duplicate prompt exit,
    /// a connection switch), so its landed modules — if
    /// any — simply stand in the library and the import's
    /// own receipt is the whole report.
    pub(crate) fn canonical_import_insert_abandon(&mut self) {
        self.index.canonical_import_insert = None;
    }

    /// Open the branch-merge face on the open index
    /// (line YU), clearing the sibling sub-faces so the
    /// merge face is the one standing. Shared by the
    /// branch menu's 合并分支 and the toolbar's 发起合并
    /// seat (toolbar fix 2026-12-12) — one clearing list,
    /// no drift.
    pub(crate) fn open_canonical_merge_face(&mut self) {
        self.canonical_leave_entry_wall();
        self.index.route_to(IndexPage::Details);
        self.index.canonical_merge = Some(CanonicalIndexMerge {
            source_branch: String::new(),
            plan: None,
            resolutions: std::collections::HashMap::new(),
        });

        self.index.canonical_compare = None;
        self.index.canonical_compare_picks.clear();
    }
}

/// The publish dialog's default source commit (audit
/// B1/B5; pin priority user ruling 2026-12-21).
/// `board_read`: Some(true) a published board stands,
/// Some(false) none, None the board read failed. A
/// standing board always wins — the pinned set is the
/// index's formal release, so even an explicit caller
/// commit (showroom/picker anchor, detail head, opened
/// history) defaults to the board (None); publishing a
/// different commit means re-pinning it first. With no
/// board the caller's commit is preserved, and a caller
/// naming none defaults to the head. On a failed board
/// read an unnamed caller does NOT fall through to the
/// head: the caller records the read error and blocks
/// confirmation, so the default never changes silently.
fn submission_default_commit(
    caller: Option<String>,
    board_read: Option<bool>,
    head: Option<String>,
) -> Option<String> {
    match board_read {
        Some(true) => None,
        Some(false) => caller.or(head),
        None => caller,
    }
}

#[cfg(test)]
mod submission_default_commit_tests {
    use super::submission_default_commit;

    fn some(id: &str) -> Option<String> {
        Some(id.to_string())
    }

    #[test]
    fn published_board_wins_over_every_caller_commit() {
        // Pin priority (user ruling 2026-12-21): showroom /
        // picker anchor, opened history and detail head all
        // default to the board while one stands.
        for caller in ["anchor", "hist", "head"] {
            assert_eq!(
                submission_default_commit(some(caller), Some(true), some("head")),
                None
            );
        }
        assert_eq!(submission_default_commit(None, Some(true), some("head")), None);
    }

    #[test]
    fn without_a_board_the_caller_commit_stands() {
        assert_eq!(
            submission_default_commit(some("anchor"), Some(false), some("head")),
            some("anchor")
        );
        // Unnamed caller (wall / picker index row): head.
        assert_eq!(
            submission_default_commit(None, Some(false), some("head")),
            some("head")
        );
        assert_eq!(submission_default_commit(None, Some(false), None), None);
    }

    #[test]
    fn failed_board_read_never_falls_through_to_head() {
        assert_eq!(submission_default_commit(None, None, some("head")), None);
        // An explicit caller commit is still preserved; the
        // recorded read error blocks confirmation upstream.
        assert_eq!(
            submission_default_commit(some("anchor"), None, some("head")),
            some("anchor")
        );
    }
}
