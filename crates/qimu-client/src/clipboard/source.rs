//! 复制/剪切源：复制源记录、待剪切记录与剪切/删除/合并的源侧结算。

use super::*;

/// Where a pending cut was registered (deferred cut,
/// phase 2): the surface the page selection stood on.
/// `Wall30` names the #30 content wall; at this baseline
/// the client has no page-level selection there (the
/// wall selects whole blocks, whose cut stays the
/// immediate trash path), so the only live registration
/// site is `Unit31` — the variant exists so phase 3 can
/// key its move semantics off the recorded source
/// without re-deriving it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CutSource {
    Wall30,
    Unit31,
}

/// A standing deferred cut (phase 2): Ctrl+X / the cut
/// button on a page selection REGISTER the cut here and
/// store the pages' fragment exactly as the old
/// immediate cut did, but the source pages do NOT move —
/// the move itself is phase 3's, performed through the
/// core's atomic move interface when a paste consumes
/// this record. The record and the fragment are a
/// consistent pair by construction: every later
/// clip_store retires the record (see clip_store), so a
/// standing record always describes the current
/// clipboard's provenance.
#[derive(Clone)]
pub(crate) struct PendingCut {
    pub source: CutSource,
    pub unit_id: String,
    /// The source version the pages were cut from, as
    /// shown at registration. The type contract does
    /// NOT restrict this to draft / working versions:
    /// it may name a published version, and validation
    /// reads it as-is either way. The phase-1 move
    /// primitive only rewrites draft / working versions
    /// in place, so when phase 3 consumes a record
    /// naming a published version it first maps the
    /// endpoint to its working draft (seeding one if
    /// needed) and moves out of the draft.
    pub version_id: String,
    /// The cut pages' entity ids, in source order.
    pub page_ids: Vec<String>,
    /// The pages' slots in the source version at
    /// registration, ascending — `page_ids[i]` stood at
    /// `source_order[i]`.
    pub source_order: Vec<usize>,
    /// Registration generation (App::pending_cut_seq at
    /// registration time): a re-cut replaces the record
    /// wholesale and bumps the token, so phase 3 can tell
    /// a record it already consumed from a fresh one.
    pub token: u64,
    /// Fingerprint of the bindings touching the cut
    /// pages at registration: the sorted id set of the
    /// source unit's binding rows naming any cut page
    /// (either side, by version + slot). Validation
    /// re-reads the same list and compares sets — any
    /// bind / unbind / re-slot touching these pages
    /// since registration changes the set and retires
    /// the cut.
    pub binding_snapshot: Vec<String>,
}

/// Where the standing in-app fragment's pages were
/// copied from (copy provenance, user ruling 2026-12-02
/// 23:28): per fragment page, in fragment order, the
/// (page entity id, source unit, source version) it was
/// copied out of. Registered by the copy entries whose
/// provenance is exact by construction (clip_copy_pages —
/// one version's picked pages; clip_copy_units — whole
/// blocks, each contributing its resolved version), and
/// by nothing else: deck copies, index-entry copies and
/// the host channel's captures register none, so their
/// pastes carry no provenance and never split. Session
/// state only, the pending cut's discipline verbatim:
/// every clip_store retires the record (a registering
/// copy assigns its own only after its store landed),
/// and a paste consults it only when the fragment's page
/// sequence still equals the record's.
///
/// Since the paste-language fix (user ruling 2026-12-05)
/// a whole-block CUT registers the same record with
/// `cut` set, so a cut fragment's pastes can attribute
/// each page's source language exactly like a copy's.
/// The flag keeps the two gestures apart where they
/// must stay apart: the #31 copy language split
/// (copy_bind_split, retired with the page-binding
/// model — D2, line R1) was a COPY gesture, and the
/// record's cut flag still guards the paste paths that
/// distinguish the gestures: a cut's pages land through
/// the standing paste paths like any unattributed
/// fragment's, only with their language attributed.
#[derive(Clone)]
pub(crate) struct ClipCopySource {
    pub pages: Vec<(String, String, String)>,
    /// True when the registering gesture was a cut
    /// (clip_copy_units with cut set): the record then
    /// serves language attribution only, never the
    /// copy split.
    pub cut: bool,
}

/// The sorted id set of binding rows that name any of
/// `slots` of `version_id` on either side (the
/// deferred-cut binding fingerprint, phase 2). A
/// missing mark (to_slot = -1) names no page and never
/// matches; bindings whose other end lives in another
/// unit's list are that unit's rows and stay outside
/// this fingerprint (validation re-reads the same list,
/// so the comparison is consistent).
fn pending_cut_binding_ids(bindings: &[Value], version_id: &str, slots: &[usize]) -> Vec<String> {
    let mut ids: Vec<String> = bindings
        .iter()
        .filter(|b| {
            let from_slot = i(b, "from_slot");
            let from_hit = s(b, "from_version_id") == version_id
                && from_slot >= 0
                && slots.contains(&(from_slot as usize));
            let to_slot = i(b, "to_slot");
            let to_hit = s(b, "to_version_id") == version_id
                && to_slot >= 0
                && slots.contains(&(to_slot as usize));
            from_hit || to_hit
        })
        .map(|b| s(b, "id"))
        .filter(|id| !id.is_empty())
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

impl App {
    /// 解除组合：split one multi-page block back into one
    /// single-page block per page — the inverse of 组合为模块.
    /// The split/publish machinery is clip_paste's （逐页成块）:
    /// pptx::split into single-page packages, each published as
    /// its own block, named like a per-page paste, but homed in
    /// the ORIGINAL block's folder. The original goes to the
    /// recycle bin (trash_add, the same path cut uses) only
    /// after every page landed as a new block — a partial
    /// failure keeps the original untouched.
    /// Returns true only when the split fully landed AND the
    /// original reached the recycle bin (audit N3): the deck-bar
    /// handler clears the selection on success only.
    pub(crate) fn clip_ungroup_unit(&mut self, uid: &str) -> bool {
        if !self.need_identity_local("解除组合") {
            return false;
        }
        let name = self.unit_name(uid);
        let Some(vid) = self.unit_latest_version_id(uid) else {
            self.say(format!("解除组合失败：「{name}」没有可用的版本"));
            return false;
        };
        let frag = match self.version_fragment_bytes(&vid) {
            Ok(b) => b,
            Err(e) => {
                self.say(format!("解除组合失败：{e}"));
                return false;
            }
        };
        let pkg = match qimu_core::pptx::Package::load(&frag) {
            Ok(p) => p,
            Err(e) => {
                self.say(format!("解除组合失败：{e}"));
                return false;
            }
        };
        let singles = match qimu_core::pptx::split(&pkg) {
            Ok(v) => v,
            Err(e) => {
                self.say(format!("解除组合失败：{e}"));
                return false;
            }
        };
        if singles.len() < 2 {
            self.say(format!("「{name}」只有一页，无需解除组合"));
            return false;
        }
        // The original block's home folder (empty = root).
        let folder: Option<String> = self
            .units
            .iter()
            .find_map(|item| {
                let unit = item.get("unit")?;
                if s(unit, "id") == uid {
                    Some(s(unit, "folder_id"))
                } else {
                    None
                }
            })
            .filter(|f| !f.is_empty());
        // Paste-language fix (user ruling 2026-12-05):
        // every split block holds pages of this one
        // version, so each is born in that version's own
        // effective language, not the publish default.
        let src_lang = self
            .local
            .as_ref()
            .and_then(|l| l.version_lang(&vid));
        let total = singles.len();
        let mut made = 0usize;
        let mut created: Vec<String> = Vec::new();
        for (idx, one) in singles.iter().enumerate() {
            let pname = clip_page_name(one, idx);
            let Ok(b) = one.to_bytes() else { continue };
            if let Some(nid) = self.publish_bytes_as_unit_to(
                &b,
                &pname,
                "解除组合",
                folder.clone(),
                src_lang.as_deref(),
            ) {
                made += 1;
                created.push(nid);
            }
        }
        // The recycle-bin outcome is part of the report (audit
        // N2): a failed trash_add used to be overwritten by the
        // success wording, telling the user the original was in
        // the bin while it still sat on the wall.
        let mut fully_done = false;
        if made == total {
            // Undo recording is suspended across this trash_add:
            // the ungroup records ONE composite entry below (the
            // funnel would otherwise record the original's trash
            // row as a standalone delete).
            self.undo_suspend += 1;
            let trashed = self.trash_add("unit", uid);
            self.undo_suspend -= 1;
            if trashed {
                fully_done = true;
                self.say(format!(
                    "已解除组合「{name}」：拆为 {made} 个单页模块，原模块已移入回收站"
                ));
            } else {
                self.say(format!(
                    "已解除组合「{name}」：拆为 {made} 个单页模块，但原模块移入回收站失败，仍保留在模块墙上"
                ));
            }
        } else if made > 0 {
            self.say(format!(
                "解除组合未完成：已新建 {made}/{total} 个单页模块，原模块「{name}」保留未动"
            ));
        } else {
            self.say(format!(
                "解除组合失败：未能新建任何单页模块，原模块「{name}」保留未动"
            ));
        }
        // Undo (Ctrl+Z): a full ungroup records one composite
        // entry — trash the split blocks AND bring the original
        // back. A partial ungroup (some pages landed, original
        // untouched) records just the created blocks.
        if fully_done {
            if let Some(local) = self.local.clone() {
                match local.undo_trash_find("unit", uid) {
                    Some(row) => {
                        self.push_undo(
                            format!("解除组合「{name}」"),
                            UndoAction::Ungroup {
                                created,
                                original: row,
                            },
                        );
                    }
                    None => {
                        if !created.is_empty() {
                            self.push_undo(
                                format!("解除组合「{name}」"),
                                UndoAction::CreatedUnits { ids: created },
                            );
                        }
                    }
                }
            }
        } else if !created.is_empty() {
            self.push_undo(
                format!("解除组合「{name}」（部分）"),
                UndoAction::CreatedUnits { ids: created },
            );
        }
        // Phase-1 (design §3.1 point 10): the split blocks are
        // new units; the original's move to the bin already
        // emitted its own events through trash_add.
        self.changed(Change::Units);
        fully_done
    }

    // ---------------- copy / cut sources ----------------

    /// The selected pages of a fragment as one merged fragment:
    /// split to single-page fragments, then cross-source assemble.
    pub(crate) fn clip_pick_pages(&self, frag: &[u8], pages: &[usize]) -> Result<Vec<u8>, String> {
        let pkg = qimu_core::pptx::Package::load(frag)?;
        let singles = qimu_core::pptx::split(&pkg)?;
        let mut picked = Vec::new();
        for &p in pages {
            match singles.get(p) {
                Some(one) => picked.push(one.clone()),
                None => return Err(format!("第 {} 页不存在", p + 1)),
            }
        }
        if picked.is_empty() {
            return Err("没有选中页面".into());
        }
        qimu_core::assemble::assemble(&picked)?.to_bytes()
    }

    /// All pages of the given blocks, in the given order, as one
    /// fragment. Each block contributes the version the refs
    /// path resolves — working draft first, then the latest
    /// published version, then the last listed version
    /// (resolve_published_version's order, deviation-4
    /// caliber, user ruling 2026-12-02): a block edited in
    /// #31 copies its draft pages, not the previous numbered
    /// version's. (The wall list's latest-only resolution
    /// this replaces silently dropped unpublished edits.)
    pub(crate) fn clip_bytes_from_units(&mut self, unit_ids: &[String]) -> Result<Vec<u8>, String> {
        let mut singles: Vec<qimu_core::pptx::Package> = Vec::new();
        for uid in unit_ids {
            let vid = self
                .resolve_published_version(uid)
                .ok_or_else(|| format!("「{}」没有可用的版本", self.unit_name(uid)))?;
            let frag = self.version_fragment_bytes(&vid)?;
            let pkg = qimu_core::pptx::Package::load(&frag)?;
            singles.extend(qimu_core::pptx::split(&pkg)?);
        }
        if singles.is_empty() {
            return Err("没有可复制的页面".into());
        }
        qimu_core::assemble::assemble(&singles)?.to_bytes()
    }

    /// 复制到 PPT 剪贴板 / 剪切：whole blocks from the content wall.
    /// Cut sends each source block to the recycle bin (回收站) —
    /// only after the clipboard holds its pages.
    /// Returns whether the operation fully succeeded (audit
    /// N3): for a copy, the clipboard holds the new fragment; for
    /// a cut, additionally every original reached the recycle
    /// bin. The deck-bar handler clears the selection on success
    /// only.
    pub(crate) fn clip_copy_units(&mut self, unit_ids: &[String], cut: bool) -> bool {
        let what = if cut {
            "剪切模块"
        } else {
            "复制模块"
        };
        if !self.need_identity_local(what) {
            return false;
        }
        if unit_ids.is_empty() {
            self.say("先选中模块");
            return false;
        }
        let label = if unit_ids.len() == 1 {
            self.unit_name(&unit_ids[0])
        } else {
            format!("{} 个模块", unit_ids.len())
        };
        match self.clip_bytes_from_units(unit_ids) {
            Ok(bytes) => {
                if !self.clip_store(&bytes, &label, false, "in_app") {
                    return false;
                }
                // Provenance (user ruling 2026-12-02
                // 23:28): each block contributes its
                // resolved version's pages, in the
                // fragment's order (the same resolution
                // clip_bytes_from_units assembled from).
                // The record stands only when the rebuilt
                // sequence equals the stored fragment's
                // own — any mismatch registers nothing and
                // the fragment pastes unsplit, as before.
                // Registered for a CUT as well as a copy
                // since the paste-language fix (user
                // ruling 2026-12-05): the record is built
                // here, while the sources still stand —
                // the trash loop below does not retire it
                // (only a clip_store does) — and it carries
                // the gesture's cut flag, so the copy
                // split can decline it while the paste
                // landings still attribute each page's
                // source language from it.
                {
                    let mut pages: Vec<(String, String, String)> = Vec::new();
                    let mut exact = true;
                    for uid in unit_ids {
                        let Some(vid) = self.resolve_published_version(uid) else {
                            exact = false;
                            break;
                        };
                        let ids = self
                            .version_fragment_bytes(&vid)
                            .ok()
                            .and_then(|b| fragment_page_ids(&b));
                        match ids {
                            Some(ids) => {
                                pages.extend(ids.into_iter().map(|id| {
                                    (id, uid.clone(), vid.clone())
                                }));
                            }
                            None => {
                                exact = false;
                                break;
                            }
                        }
                    }
                    if exact {
                        let want: Vec<String> =
                            pages.iter().map(|(id, _, _)| id.clone()).collect();
                        if fragment_page_ids(&bytes).as_deref() == Some(&want[..]) {
                            self.clip_copy_source =
                                Some(ClipCopySource { pages, cut });
                        }
                    }
                }
                if !cut {
                    return true;
                }
                // Per-unit trash outcomes are counted, not
                // overwritten by the success wording (audit N2).
                // Undo recording is suspended across the loop:
                // the cut records ONE batch entry below, not one
                // delete entry per source block.
                self.undo_suspend += 1;
                let mut trashed = 0usize;
                let mut trashed_ids: Vec<String> = Vec::new();
                for uid in unit_ids {
                    if self.trash_add("unit", uid) {
                        trashed += 1;
                        trashed_ids.push(uid.clone());
                    }
                }
                self.undo_suspend -= 1;
                if !trashed_ids.is_empty() {
                    let pairs: Vec<(&str, &str)> = trashed_ids
                        .iter()
                        .map(|id| ("unit", id.as_str()))
                        .collect();
                    self.record_trash_undo(format!("剪切 {label}"), &pairs);
                }
                let all = trashed == unit_ids.len();
                if all {
                    self.say(format!("已剪切 {label}（原模块已移入回收站）"));
                } else {
                    self.say(format!(
                        "已剪切 {label}，但 {} 个原模块移入回收站失败，仍保留在模块墙上",
                        unit_ids.len() - trashed
                    ));
                }
                // Phase-1 (design §3.1 point 11, as re-checked
                // against this baseline): the pure-copy path
                // returns above and never refreshed — this point
                // sits in the CUT branch, whose library writes
                // ride through trash_add (which emits Units +
                // Trash itself). Per the design's fallback rule
                // for points that do write the library, Units is
                // marked here as a backstop.
                self.changed(Change::Units);
                all
            }
            Err(e) => {
                self.say(format!("{}失败：{e}", if cut { "剪切" } else { "复制" }));
                false
            }
        }
    }

    /// Copy a showroom deck (演示厅成品) into the clipboard via its
    /// personal export — the deck-bar 复制到PPT剪贴板 wiring point.
    pub(crate) fn clip_copy_deck(&mut self, item: &Value) {
        // P4 sync-registered: the copy consumes the export
        // bytes inline (the pasteboard write below is the
        // landing); a single user-gesture POST, registered in
        // the P4 report — not TM-routed.
        let resp = self.call(
            "POST",
            &format!("/v1/showroom/{}/export", s(item, "id")),
            Some(json!({ "kind": "personal", "include_notes": true })),
        );
        match resp {
            Ok(v) => match v.get("data_base64").and_then(|x| x.as_str()) {
                Some(data) => match b64d(data) {
                    Ok(bytes) => {
                        self.clip_store(&bytes, &s(item, "title"), false, "in_app");
                    }
                    Err(_) => self.msg = "复制失败：演示稿数据损坏".into(),
                },
                None => self.msg = "复制失败：服务器未返回演示稿".into(),
            },
            Err(e) => self.msg = format!("复制失败：{e}"),
        }
    }

    /// Copy selected pages of one version (unit-detail page picking).
    pub(crate) fn clip_copy_pages(
        &mut self,
        unit_id: &str,
        version_id: &str,
        pages: &[usize],
        source: &str,
    ) {
        match self.version_fragment_bytes(version_id) {
            Ok(frag) => match self.clip_pick_pages(&frag, pages) {
                Ok(picked) => {
                    if self.clip_store(&picked, source, false, "in_app") {
                        // Copy provenance (user ruling
                        // 2026-12-02 23:28): assigned only
                        // after the store landed (the store
                        // retired any previous record), the
                        // pending cut's registration
                        // discipline verbatim. A fragment
                        // whose page ids cannot be read
                        // registers nothing — its pastes
                        // fall through unsplit, as before.
                        if let Some(ids) = fragment_page_ids(&picked) {
                            if ids.len() == pages.len() {
                                self.clip_copy_source = Some(ClipCopySource {
                                    pages: ids
                                        .into_iter()
                                        .map(|id| {
                                            (
                                                id,
                                                unit_id.to_string(),
                                                version_id.to_string(),
                                            )
                                        })
                                        .collect(),
                                    cut: false,
                                });
                            }
                        }
                    }
                }
                Err(e) => self.msg = format!("复制失败：{e}"),
            },
            Err(e) => self.msg = format!("复制失败：{e}"),
        }
    }

    /// The standing copy provenance for the CURRENT
    /// fragment, if it still describes it: the record and
    /// the fragment are a consistent pair by construction
    /// (every clip_store retires the record; a registering
    /// copy assigns its own only after its store landed),
    /// and this check is the pair's seal — the fragment's
    /// page sequence must equal the record's, in order.
    /// Nothing is consumed: a copy pastes again and again,
    /// and the record serves every paste until the next
    /// store retires it.
    pub(crate) fn clip_copy_source_validate(
        &self,
        bytes: &[u8],
    ) -> Option<ClipCopySource> {
        let record = self.clip_copy_source.as_ref()?;
        let ids = fragment_page_ids(bytes)?;
        if ids.len() != record.pages.len() {
            return None;
        }
        if ids
            .iter()
            .zip(record.pages.iter())
            .any(|(a, (b, _, _))| a != b)
        {
            return None;
        }
        Some(record.clone())
    }

    /// The standing provenance's per-page source
    /// languages for the CURRENT fragment, in fragment
    /// order (paste-language fix, user ruling 2026-12-05):
    /// each page's language is its source version's
    /// effective language (the local store's version_lang,
    /// the same read the page-move path takes), resolved
    /// once per distinct source version. None = no
    /// provenance stands for this fragment (host captures,
    /// deck copies, a record retired by a later store) —
    /// the paste then attributes nothing and the publish
    /// keeps its standing default. A page whose source
    /// version no longer resolves carries None in its
    /// slot; the rest still attribute. Serves copy and
    /// cut records alike: attribution is the one use a
    /// cut record is for.
    pub(crate) fn clip_source_page_langs(
        &self,
        bytes: &[u8],
    ) -> Option<Vec<Option<String>>> {
        let record = self.clip_copy_source_validate(bytes)?;
        let local = self.local.as_ref()?;
        let mut by_version: Vec<(String, Option<String>)> = Vec::new();
        let mut out: Vec<Option<String>> = Vec::with_capacity(record.pages.len());
        for (_, _, vid) in &record.pages {
            let lang = match by_version.iter().find(|(v, _)| v == vid) {
                Some((_, l)) => l.clone(),
                None => {
                    let l = local.version_lang(vid);
                    by_version.push((vid.clone(), l.clone()));
                    l
                }
            };
            out.push(lang);
        }
        Some(out)
    }

    /// The unit's current binding rows, read from the local
    /// store directly (line R1: the page-bindings REST arms
    /// retired with the binding model; the pending cut's
    /// binding fingerprint below is this read's last
    /// consumer, and it serves local units only). The rows
    /// serialize exactly as the retired route's payload
    /// carried them.
    pub(crate) fn fetch_page_bindings(&mut self, unit_id: &str) -> Result<Vec<Value>, String> {
        let Some(local) = self.local.as_ref() else {
            return Err("本地库未打开".to_string());
        };
        let store = local.store.lock().unwrap();
        store.get_unit(unit_id).map_err(|_| "模块不存在".to_string())?;
        let rows = store.list_related_page_bindings(unit_id)?;
        Ok(rows
            .iter()
            .map(|b| serde_json::to_value(b).unwrap_or(Value::Null))
            .collect())
    }

    /// Register a deferred cut over the selected pages
    /// of any shown version (phase 2; the source widened
    /// to published versions by the internalclip fix
    /// 2026-12-02): the pages' fragment lands on the
    /// clipboard exactly as the old immediate cut stored
    /// it — every paste path keeps working off the
    /// fragment — but the source pages stay where they
    /// are; the PendingCut record is the move's authority,
    /// and phase 3 performs the move when a paste consumes
    /// it. A published source is never rewritten: every
    /// landing resolves the record's endpoint to the
    /// working draft first (move_editable_endpoint seeds
    /// it), so the pages leave through the draft and the
    /// sealed snapshot keeps its own copy until the draft
    /// is published over it.
    /// Registration replaces any standing record (its
    /// own clip_store retires the old one first).
    /// Returns whether the record stands.
    pub(crate) fn clip_register_pending_cut(
        &mut self,
        unit_id: &str,
        version_id: &str,
        slots: &[usize],
    ) -> bool {
        let mut slots: Vec<usize> = slots.to_vec();
        slots.sort_unstable();
        slots.dedup();
        if slots.is_empty() {
            return false;
        }
        if !self.need_identity_local("剪切页面") {
            return false;
        }
        let frag = match self.version_fragment_bytes(version_id) {
            Ok(b) => b,
            Err(e) => {
                self.msg = format!("剪切失败：{e}");
                return false;
            }
        };
        let total = qimu_core::pptx::Package::load(&frag)
            .ok()
            .and_then(|p| qimu_core::pptx::slides(&p).ok())
            .map(|v| v.len())
            .unwrap_or(0);
        if slots.len() >= total {
            // The immediate cut's standing rule, kept: a
            // version never empties — phase 3's move
            // would face the same wall, so the refusal
            // stays at registration.
            self.msg = "不能剪切全部页面（至少保留一页）".into();
            return false;
        }
        let picked = match self.clip_pick_pages(&frag, &slots) {
            Ok(p) => p,
            Err(e) => {
                self.msg = format!("剪切失败：{e}");
                return false;
            }
        };
        let page_ids = match fragment_page_ids(&picked) {
            Some(ids) if ids.len() == slots.len() => ids,
            _ => {
                self.msg = "剪切失败：页面标识缺失".into();
                return false;
            }
        };
        // The binding fingerprint is read BEFORE the
        // store, so a failed read leaves the standing
        // clipboard (and any standing cut) untouched.
        let bindings = match self.fetch_page_bindings(unit_id) {
            Ok(rows) => rows,
            Err(e) => {
                self.msg = format!("剪切失败：绑定读取失败：{e}");
                return false;
            }
        };
        let binding_snapshot = pending_cut_binding_ids(&bindings, version_id, &slots);
        let source = self.unit_name(unit_id);
        if !self.clip_store(&picked, &source, false, "in_app") {
            return false;
        }
        self.pending_cut_seq += 1;
        let token = self.pending_cut_seq;
        let n = page_ids.len();
        self.pending_cut = Some(PendingCut {
            source: CutSource::Unit31,
            unit_id: unit_id.to_string(),
            version_id: version_id.to_string(),
            page_ids,
            source_order: slots,
            token,
            binding_snapshot,
        });
        paste_log(
            "pending_cut",
            &format!("registered unit={unit_id} version={version_id} pages={n} token={token}"),
        );
        self.say(format!("已剪切 {n} 页（粘贴完成时才真正移动）"));
        true
    }

    /// Re-verify the standing pending cut against the
    /// live library (phase 2): every cut page must
    /// still sit in the source version, and the binding
    /// fingerprint must be unchanged. Any mismatch — or
    /// any read the check depends on failing — retires
    /// the record with an honest line and returns None;
    /// phase 3 calls this before it may move anything.
    /// A passing record is returned as a copy and NOT
    /// consumed: the caller clears it (clear_pending_cut)
    /// once its move has actually landed, so a failed
    /// move never loses the record.
    pub(crate) fn pending_cut_validate(&mut self) -> Option<PendingCut> {
        let pc = self.pending_cut.clone()?;
        let mut stale: Option<String> = None;
        let current_ids = self
            .version_fragment_bytes(&pc.version_id)
            .ok()
            .and_then(|b| fragment_page_ids(&b));
        match &current_ids {
            None => stale = Some("源版本已无法读取".into()),
            Some(ids) => {
                if pc.page_ids.iter().any(|id| !ids.contains(id)) {
                    stale = Some("源页面已变化".into());
                }
            }
        }
        if stale.is_none() {
            let ids = current_ids.as_ref().unwrap();
            let cur_slots: Vec<usize> = pc
                .page_ids
                .iter()
                .map(|id| ids.iter().position(|x| x == id).unwrap_or(usize::MAX))
                .collect();
            match self.fetch_page_bindings(&pc.unit_id) {
                Ok(rows) => {
                    let now = pending_cut_binding_ids(&rows, &pc.version_id, &cur_slots);
                    if now != pc.binding_snapshot {
                        stale = Some("页面绑定已变化".into());
                    }
                }
                Err(_) => stale = Some("绑定读取失败".into()),
            }
        }
        if let Some(why) = stale {
            self.pending_cut = None;
            paste_log(
                "pending_cut",
                &format!("validate: stale ({why}); record retired"),
            );
            self.say(format!("待剪切已失效：{why}，请重新剪切"));
            return None;
        }
        paste_log("pending_cut", "validate: ok");
        Some(pc)
    }

    /// Whether the page entity (version, page_id) stands
    /// in the standing pending cut — the page faces'
    /// ghost-wash query. Entity-keyed on purpose (watchfix
    /// 2026-12-02): the registration slots in `source_order`
    /// are a snapshot, and validation allows in-version
    /// reordering to pass, so a slot-keyed query would wash
    /// the wrong page after a reorder.
    pub(crate) fn pending_cut_covers(&self, version_id: &str, page_id: &str) -> bool {
        self.pending_cut.as_ref().is_some_and(|pc| {
            pc.version_id == version_id && pc.page_ids.iter().any(|id| id == page_id)
        })
    }

    /// Retire the standing pending cut, if any (phase 3
    /// calls this once its move has landed; a fresh copy
    /// retires it implicitly through clip_store, a fresh
    /// cut by re-registration).
    pub(crate) fn clear_pending_cut(&mut self) {
        self.pending_cut = None;
    }

    /// Cut selected pages of a block: the pages land in the
    /// clipboard first; the remainder is published back to the same
    /// block as a new version — or, when nothing remains, the block
    /// goes to the recycle bin instead.
    pub(crate) fn clip_cut_pages(
        &mut self,
        unit_id: &str,
        version_id: &str,
        pages: &[usize],
        form: &str,
        lang: &str,
    ) {
        if !self.need_identity_local("剪切页面") {
            return;
        }
        let frag = match self.version_fragment_bytes(version_id) {
            Ok(b) => b,
            Err(e) => {
                self.msg = format!("剪切失败：{e}");
                return;
            }
        };
        let total = qimu_core::pptx::Package::load(&frag)
            .ok()
            .and_then(|p| qimu_core::pptx::slides(&p).ok())
            .map(|v| v.len())
            .unwrap_or(0);
        let stored = match self.clip_pick_pages(&frag, pages) {
            Ok(picked) => self.clip_store(&picked, &self.unit_name(unit_id), false, "in_app"),
            Err(e) => {
                self.msg = format!("剪切失败：{e}");
                return;
            }
        };
        if !stored {
            // Audit2 E-H1: the clipboard does not hold the cut
            // pages — the source block must stay exactly as it is.
            return;
        }
        if total == 0 || pages.len() >= total {
            if self.trash_add("unit", unit_id) {
                self.say("已剪切全部页面（原模块已移入回收站）");
            } else {
                self.say("已剪切全部页面，但原模块移入回收站失败，仍保留在模块墙上");
            }
            // Phase-1 (design §3.1 point 12).
            self.changed(Change::Units);
            return;
        }
        let rest: Vec<usize> = (0..total).filter(|p| !pages.contains(p)).collect();
        match self.clip_pick_pages(&frag, &rest) {
            Ok(rest_bytes) => match self.call_work(
                "POST",
                &format!("/v1/units/{unit_id}/publish"),
                Some(json!({
                    "data_base64": b64e(&rest_bytes),
                    "form": form,
                    "lang": lang,
                    "bump": "minor",
                    "note": "剪切页面",
                })),
            ) {
                Ok(_) => {
                    self.msg = format!("已剪切 {} 页（原模块已发布新版本）", pages.len());
                    // Phase-1 (design §3.1 point 13).
                    self.changed(Change::Units);
                }
                Err(e) => self.msg = format!("页面已复制到剪贴板，但源块发布新版本失败：{e}"),
            },
            Err(e) => self.msg = format!("剪切失败：{e}"),
        }
    }

    /// Delete pages out of a DRAFT / WORKING version in place
    /// (the #31 bottom-bar delete with a page selection, user
    /// ruling 2026-12-01): the governed remove-pages call
    /// takes the pages out of the draft —
    /// no clipboard, no publish, no trash; the draft keeps its
    /// identity with the surviving pages. The recovery path is
    /// the session undo stack instead of the clipboard: before
    /// the removal lands, the version's full page-id list and
    /// each removed page's own fragment + slot are snapshotted
    /// into an UndoAction::RemoveVersionPages entry, and
    /// Ctrl+Z puts every page back at its recorded slot
    /// through the governed insert channel (the content is
    /// unchanged, so the insert re-registers each page to its
    /// own entity). A version never empties: deleting every
    /// page refuses up front, before anything is snapshotted
    /// (the remove channel's own rule).
    pub(crate) fn clip_delete_working_pages(
        &mut self,
        unit_id: &str,
        version_id: &str,
        slots: &[usize],
    ) -> bool {
        if slots.is_empty() {
            return false;
        }
        if !self.need_identity_local("删除页面") {
            return false;
        }
        let (frag, total) = match self.version_fragment_bytes(version_id) {
            Ok(bytes) => match qimu_core::pptx::Package::load(&bytes) {
                Ok(pkg) => match qimu_core::pptx::slides(&pkg) {
                    Ok(s) => (bytes, s.len()),
                    Err(e) => {
                        self.msg = format!("删除失败：{e}");
                        return false;
                    }
                },
                Err(e) => {
                    self.msg = format!("删除失败：{e}");
                    return false;
                }
            },
            Err(e) => {
                self.msg = format!("删除失败：{e}");
                return false;
            }
        };
        if slots.len() >= total {
            self.msg = "不能删除全部页面（至少保留一页）".into();
            return false;
        }
        // The pre-delete page-id list is the undo entry's
        // guard image; it must name every slide in the
        // fragment or the snapshot could not be trusted.
        let before_ids = match fragment_page_ids(&frag) {
            Some(ids) if ids.len() == total => ids,
            _ => {
                self.msg = "删除失败：页面标识缺失".into();
                return false;
            }
        };
        // Each removed page's own fragment, in slot order:
        // the undo inserts them back one by one at their
        // recorded slots.
        let mut removed: Vec<RemovedPageSnap> = Vec::with_capacity(slots.len());
        for &slot in slots {
            let one = match self.clip_pick_pages(&frag, &[slot]) {
                Ok(p) => p,
                Err(e) => {
                    self.msg = format!("删除失败：{e}");
                    return false;
                }
            };
            let page_id = match fragment_page_ids(&one) {
                Some(ids) if ids.len() == 1 && ids[0] == before_ids[slot] => {
                    ids.into_iter().next().unwrap_or_default()
                }
                _ => {
                    self.msg = "删除失败：页面标识缺失".into();
                    return false;
                }
            };
            removed.push(RemovedPageSnap {
                slot,
                page_id,
                frag_b64: b64e(&one),
            });
        }
        let count = removed.len();
        let page_ids: Vec<String> = removed.iter().map(|r| r.page_id.clone()).collect();
        match self.call_work(
            "POST",
            &format!("/v1/versions/{version_id}/remove-pages"),
            Some(json!({ "page_ids": page_ids })),
        ) {
            Ok(_) => {
                self.push_undo(
                    format!("删除 {count} 页"),
                    UndoAction::RemoveVersionPages {
                        version_id: version_id.to_string(),
                        unit_id: unit_id.to_string(),
                        before_ids,
                        removed,
                    },
                );
                self.msg = format!("已删除 {count} 页");
                self.changed(Change::Units);
                true
            }
            Err(e) => {
                self.msg = format!("删除页面失败：{e}");
                false
            }
        }
    }

    pub(crate) fn clip_combine_units(&mut self, unit_ids: &[String]) -> bool {
        if !self.need_identity_local("组合") {
            return false;
        }
        if unit_ids.len() < 2 {
            self.say("组合需要至少选中 2 个模块");
            return false;
        }
        match self.clip_bytes_from_units(unit_ids) {
            Ok(bytes) => {
                let name = format!(
                    "{} 等 {} 个模块组合",
                    self.unit_name(&unit_ids[0]),
                    unit_ids.len()
                );
                // Paste-language fix (user ruling
                // 2026-12-05): the combined block is born
                // in its sources' language — each block
                // contributes the version
                // clip_bytes_from_units resolved for it;
                // the whole-form decision (unanimous, else
                // the lead block's) is the paste landings'
                // shared one.
                let src_langs: Vec<Option<String>> = unit_ids
                    .iter()
                    .map(|uid| {
                        self.resolve_published_version(uid).and_then(|vid| {
                            self.local.as_ref().and_then(|l| l.version_lang(&vid))
                        })
                    })
                    .collect();
                let lang = paste_group_lang(&src_langs);
                if let Some(new_id) = self.publish_bytes_as_unit(
                    &bytes,
                    &name,
                    "组合新建",
                    lang.as_deref(),
                ) {
                    self.say(format!("已组合为新模块「{name}」"));
                    // Undo (Ctrl+Z): the created block files
                    // into the trash (see UndoAction::CreatedUnits).
                    self.push_undo(
                        format!("组合为模块「{name}」"),
                        UndoAction::CreatedUnits { ids: vec![new_id] },
                    );
                    // Phase-1 (design §3.1 point 14).
                    self.changed(Change::Units);
                    true
                } else {
                    false
                }
            }
            Err(e) => {
                self.say(format!("组合失败：{e}"));
                false
            }
        }
    }

    /// 组合为新索引：one index whose entries are the selected
    /// blocks' lead renditions, in selection order. Each entry
    /// pins the lead rendition's latest published version —
    /// the version the wall card displays (deviation-2
    /// caliber, user ruling 2026-12-02: every entry-building
    /// path pins its source version). A lead rendition with
    /// no published version yet keeps the bare entry shape
    /// this path has always written; it resolves when the
    /// block first publishes.
    pub(crate) fn clip_combine_index(&mut self, unit_ids: &[String]) -> bool {
        if !self.need_identity_local("组合为新索引") {
            return false;
        }
        if unit_ids.len() < 2 {
            self.say("组合为新索引需要至少选中 2 个模块");
            return false;
        }
        let mut entries = Vec::new();
        for uid in unit_ids {
            match self.unit_lead_rendition(uid) {
                Some(rid) => match self.unit_latest_version(uid) {
                    Some(latest) => entries.push(json!({
                        "unit_id": uid,
                        "rendition_id": rid,
                        "policy": { "locked": { "version_id": s(&latest, "id") } },
                        "locked_semver": s(&latest, "semver"),
                        "excerpt_slots": Value::Null,
                    })),
                    None => entries.push(json!({ "unit_id": uid, "rendition_id": rid })),
                },
                None => {
                    self.say(format!("「{}」没有可用的版本形态", self.unit_name(uid)));
                    return false;
                }
            }
        }
        let group_id = self.groups.first().map(|g| s(g, "id")).unwrap_or_default();
        let name = format!(
            "{} 等 {} 个模块索引",
            self.unit_name(&unit_ids[0]),
            unit_ids.len()
        );
        match self.call_work(
            "POST",
            "/v1/indexes",
            Some(json!({
                "name": name,
                "group_id": group_id,
                "scope": "company",
                "entries": entries,
            })),
        ) {
            Ok(v) => {
                self.say(format!("已组合为新索引「{name}」"));
                // Undo (Ctrl+Z): the created index files into
                // the trash (see UndoAction::CreatedUnits).
                let created_id = s(&v, "id");
                if !created_id.is_empty() {
                    self.push_undo(
                        format!("组合为索引「{name}」"),
                        UndoAction::CreatedIndex { id: created_id },
                    );
                }
                // Phase-1 (design §3.1 point 15): a new index
                // (meta for the new id) over a units-backed
                // entry set; consumed at once — the caller acts
                // on the refreshed lists.
                let new_id = s(&v, "id");
                self.mark(Change::Units);
                self.mark(Change::Indexes);
                if new_id.is_empty() {
                    self.mark(Change::IndexMeta);
                } else {
                    self.mark_index_meta(&new_id);
                }
                self.flush_dirty_now();
                true
            }
            Err(e) => {
                self.say(format!("组合为新索引失败：{e}"));
                false
            }
        }
    }

    // The content wall's own clipboard/combine strip
    // (content_clip_bar) was removed by the 2026-11-25 deck-bar
    // consolidation ruling: the selection count, copy / cut,
    // combine, clear-selection and the two pastes now live only
    // in the bottom bar's action group (shell.rs
    // deckbar_actions), which calls the same clip_* methods.
    // clip_clear keeps its implementation — its only entry went
    // away with the strip, an accepted consequence of that
    // ruling (a fresh copy/cut overwrites the clipboard anyway).
}
