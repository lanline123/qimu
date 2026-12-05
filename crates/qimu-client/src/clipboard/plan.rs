//! 粘贴落点与去重计划：落点/路由判定、重复页守卫与粘贴分发。

use super::*;

/// Where a paste gesture lands, resolved from the current
/// page (paste plan §2.4). Shared by the internal dispatch
/// (Ctrl+V) and the external one (从 PowerPoint / WPS
/// 粘贴), so both channels land in exactly the same seats.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum PasteLanding {
    Wall,
    Unit,
    IndexDetail,
    IndexOverview,
    DeckWall,
    LocalWall { from_all: bool },
}

/// The unified arbitration's verdict for one paste
/// gesture (user ruling 2026-12-02 14:42): Ctrl+V and the
/// deck-bar paste buttons share this one dispatch, and
/// the channels it routes between are the dual-channel
/// pair as built — only the entry decision is new.
pub(crate) enum PasteRoute {
    /// The internal channel serves the gesture: the
    /// standing fragment (a standing PendingCut rides it
    /// through the entries' own handling), or — with
    /// nothing standing — the internal entries' own empty
    /// handling (their Empty arms own the file fall-through
    /// and the honest empty line).
    Internal,
    /// The latest copy is a host's slides: the external
    /// channel serves the gesture (paste_dispatch_external
    /// — the capture, the seqfix guard and the honest
    /// failure arms all live there).
    External,
    /// The latest copy is deck file(s) copied in Explorer:
    /// the file channel serves the gesture, through the
    /// shared landing table (paste_files_landing) the
    /// internal entries' Empty arms have always used.
    Files(Vec<std::path::PathBuf>),
}

/// The ordered per-page fingerprints of a fragment: split
/// into single-page packages first, then fingerprint each
/// one. The fingerprint deliberately ignores part names
/// (assembly renames them), so a page's fingerprint is the
/// same read from the fragment or from a stored version.
/// None when the fragment cannot be read at all — callers
/// treat that as "no opinion", never as a match.
pub(crate) fn fragment_page_fps(bytes: &[u8]) -> Option<Vec<String>> {
    let pkg = qimu_core::pptx::Package::load(bytes).ok()?;
    let singles = qimu_core::pptx::split(&pkg).ok()?;
    let mut fps = Vec::with_capacity(singles.len());
    for one in &singles {
        let slides = qimu_core::pptx::slides(one).ok()?;
        let first = slides.first()?;
        fps.push(qimu_core::pptx::page_fingerprint(one, &first.part));
    }
    Some(fps)
}

/// The fragment's page-entity id sequence (the store's
/// page_id_for_fp derivation) — the currency the sequence
/// duplicate guard compares in.
pub(crate) fn fragment_page_ids(bytes: &[u8]) -> Option<Vec<String>> {
    fragment_page_fps(bytes).map(|fps| {
        fps.iter()
            .map(|fp| qimu_core::store::page_id_for_fp(fp))
            .collect()
    })
}

/// One page of a fragment whose entity already lives in
/// the library (the paste duplicate guard's hit record):
/// where the preferred existing copy sits, in the terms
/// the duplicate message and the spoken summary speak.
/// `using` = the preferred container's version is its
/// line's using version (jump class A); `working` = it is
/// an unpublished working draft; otherwise the version is
/// a published but unselected one and `semver` names it.
#[derive(Clone)]
pub(crate) struct DupHit {
    pub page_id: String,
    pub title: String,
    pub unit_name: String,
    pub using: bool,
    pub working: bool,
    pub semver: String,
}

/// The fingerprint of a single-page package (the inner
/// step of fragment_page_fps, shared with the per-page
/// paste loops that already hold the split singles).
pub(crate) fn single_page_fp(pkg: &qimu_core::pptx::Package) -> Option<String> {
    let slides = qimu_core::pptx::slides(pkg).ok()?;
    let first = slides.first()?;
    Some(qimu_core::pptx::page_fingerprint(pkg, &first.part))
}

/// The spoken summary of a per-page paste under the
/// duplicate guard (DESIGN §6), or None when nothing was
/// a duplicate and the caller's legacy summary stands.
/// `made` counts created blocks (one per page in this
/// form), `hits` the skipped duplicate pages, `failed`
/// the pages that failed to publish.
pub(crate) fn paste_page_dup_say(
    made: usize,
    hits: usize,
    failed: usize,
    total: usize,
) -> Option<String> {
    if hits == 0 {
        return None;
    }
    Some(if made > 0 && failed == 0 {
        format!("已逐页成块：新建 {made} 个模块，{hits} 页已存在未重复新建")
    } else if made > 0 {
        format!(
            "逐页成块未全部完成：新建 {made} 个模块，{hits} 页已存在未重复新建，{failed} 页失败"
        )
    } else if failed > 0 {
        format!("未新建：{hits} 页已存在，{failed} 页失败")
    } else if total <= 1 {
        "这一页已存在，未重复新建".to_string()
    } else {
        format!("这 {total} 页都已存在，未新建")
    })
}

/// The spoken summary of a whole-form (group) paste under
/// the duplicate guard (user ruling 2026-12-02 10:39: the
/// group lands and its duplicate pages are removed — the
/// pre-publish filter in group_paste_plan reaches that
/// same end state without an intermediate version). A
/// group whose every page is a duplicate reads as not
/// pasted at all.
pub(crate) fn paste_group_dup_say(total: usize, dup: usize) -> String {
    if dup >= total {
        format!("整组未粘入：共 {total} 页均已存在，未重复新建")
    } else {
        format!("整组已粘入（共 {total} 页），其中 {dup} 页已存在、已自动移除")
    }
}

/// The ONE language a whole-form paste publishes under
/// (paste-language fix, user ruling 2026-12-05): a group
/// birth creates a single version, so it can carry only
/// one language. The input is the fragment's per-page
/// source languages in fragment order (None where a
/// page's source could not be attributed). Unanimous
/// known languages give that language; a mixed group
/// takes its FIRST page's known language — the group's
/// lead source, the same source the combined block takes
/// its name from. No known language at all gives None,
/// and the landing keeps the standing default.
pub(crate) fn paste_group_lang(page_langs: &[Option<String>]) -> Option<String> {
    page_langs.iter().flatten().next().cloned()
}

/// What a whole-form paste should publish under the
/// duplicate guard (DESIGN §6, ruling 2026-12-02 10:39).
pub(crate) enum GroupPastePlan {
    /// No page is a known duplicate — or the fragment gave
    /// no opinion: publish the fragment exactly as before.
    AsIs,
    /// Some pages are duplicates: publish `bytes`, the
    /// fragment re-assembled from the surviving pages only
    /// (the same end state as pasting whole and then
    /// removing the duplicate pages' references from the
    /// new version, with no intermediate version row and
    /// the library's existing pages untouched).
    Filtered {
        bytes: Vec<u8>,
        hits: Vec<DupHit>,
        total: usize,
    },
    /// Every page already lives in the library: publish
    /// nothing (no empty block, no empty version).
    AllDuplicate { hits: Vec<DupHit>, total: usize },
}

/// Whether `frag` already occurs in `target` as one
/// contiguous run, in order (paste phase 2's duplicate
/// guard): a whole pasted segment that is already there
/// must not be inserted a second time in silence.
/// Fragments of fewer than two pages never match — a
/// single page is a reference, and one page legitimately
/// occurs at several places of a sequence; that is the
/// entity model's normal shape, not a duplicate segment.
pub(crate) fn seq_has_run(target: &[String], frag: &[String]) -> bool {
    if frag.len() < 2 || target.len() < frag.len() {
        return false;
    }
    target.windows(frag.len()).any(|w| w == frag)
}

/// One version JSON's page-entity ids in slot order (""
/// where a page predates entity-ization and carries
/// none — such a page can never be part of a verified
/// duplicate run).
pub(crate) fn version_page_ids(version: &Value) -> Vec<String> {
    version
        .get("pages")
        .and_then(|p| p.as_array())
        .map(|arr| arr.iter().map(|p| s(p, "id")).collect())
        .unwrap_or_default()
}

impl App {
    /// The clipboard bytes (the button paths' spelling of
    /// clip_take): reports its own failures; None means
    /// "nothing usable".
    pub(crate) fn clip_source_bytes(&mut self) -> Option<Vec<u8>> {
        let nonce_before = self.toast_nonce;
        match self.clip_take() {
            ClipTake::Bytes(b) => Some(b),
            ClipTake::Empty(miss) => {
                self.say_clip_miss(&miss);
                None
            }
            // The Failed arm speaks for itself now (paste
            // hardening 2026-12-02): if the take already
            // reported, the nonce moved and this stays quiet;
            // if not, the fallback line goes out here instead
            // of silence.
            ClipTake::Failed => {
                self.say_take_failed_if_silent(nonce_before);
                None
            }
            // A capture is in flight: the gesture resumes
            // through the poll; nothing to return yet.
            ClipTake::Pending => None,
        }
    }

    /// The standing cut record's OWN fragment bytes, read
    /// straight off disk — the degraded-landing twin of
    /// move_pending_cut (internalclip fix 2026-12-02):
    /// landings that cannot perform the record move (the
    /// index faces, the #31 version seam) consume the
    /// RECORDED fragment itself instead of re-running the
    /// take arbitration, so a deferred cut's landing can
    /// never be hijacked by whatever the system clipboard
    /// did after the cut was registered. The invariant that
    /// makes this sound: while a PendingCut record stands,
    /// the fragment file IS the record's pages — every
    /// clip_store retires the record, so the fragment can
    /// only have been replaced together with the record.
    /// The record is NOT consumed here (the index faces'
    /// degrade-to-copy rule and the seam's copy treatment
    /// both leave it standing); an unreadable fragment
    /// fails honestly with the take's own line and the
    /// record stands for a retry.
    pub(crate) fn clip_cut_fragment_bytes(&mut self) -> Option<Vec<u8>> {
        match std::fs::read(clip_fragment_path()) {
            Ok(bytes) => {
                paste_log(
                    "clip_take",
                    &format!("cut fragment direct read {} bytes", bytes.len()),
                );
                Some(bytes)
            }
            Err(e) => {
                paste_log("clip_take", &format!("cut fragment read FAILED: {e}"));
                self.say(tr("粘贴失败：未能读取剪贴板内容"));
                None
            }
        }
    }

    /// The duplicate guard's fact for one page entity:
    /// the preferred existing container (core's
    /// page_containers ordering — DESIGN §4), or None when
    /// the page is not in this library (a page whose only
    /// containers sit in the recycle bin does not count:
    /// core filters them out). No local library = no
    /// opinion. Every read of the core PageContainer shape
    /// is confined to this one seat, so the line-1 contract
    /// has exactly one alignment point in the client.
    pub(crate) fn dup_hit_for_page(
        &self,
        page_id: &str,
        title: &str,
    ) -> Option<DupHit> {
        let local = self.local.clone()?;
        let first = local.page_containers(page_id).into_iter().next()?;
        Some(DupHit {
            page_id: page_id.to_string(),
            title: title.to_string(),
            unit_name: first.unit_name,
            using: first.is_use_version,
            working: first.is_working,
            semver: first.version_semver,
        })
    }

    /// dup_hit_for_page for a split single-page package.
    pub(crate) fn dup_hit_for_single(
        &self,
        one: &qimu_core::pptx::Package,
        title: &str,
    ) -> Option<DupHit> {
        let fp = single_page_fp(one)?;
        let page_id = qimu_core::store::page_id_for_fp(&fp);
        self.dup_hit_for_page(&page_id, title)
    }

    /// Persist one jumpable duplicate notice per hit page
    /// (DESIGN §6: records are per page — each carries its
    /// own page ref and so its own jump target), at most
    /// one per page per gesture; persist_duplicate_message
    /// keeps one live record per page across gestures.
    pub(crate) fn persist_dup_hits(&mut self, hits: &[DupHit]) {
        let mut seen: Vec<&str> = Vec::new();
        for hit in hits {
            if seen.contains(&hit.page_id.as_str()) {
                continue;
            }
            seen.push(hit.page_id.as_str());
            let tail = if hit.using {
                "当前在用版本".to_string()
            } else if hit.working {
                "未发布草稿".to_string()
            } else {
                format!("版本 {}（未在用）", hit.semver)
            };
            let body = format!("已存在于《{}》 · {tail}", hit.unit_name);
            self.persist_duplicate_message(&hit.page_id, &hit.title, &body);
        }
    }

    /// Decide what a whole-form paste publishes under the
    /// duplicate guard: judge every page against the
    /// library as it stands BEFORE this gesture, persist
    /// the hit pages' notices, and — for a partial hit —
    /// reassemble the fragment from the surviving pages
    /// (the copy channels' own assemble), which lands the
    /// group with the duplicate pages' references never
    /// written: the 2026-12-02 10:39 caliber (group lands,
    /// duplicates auto-removed) at its final state, with
    /// no intermediate version row. A fragment that cannot
    /// be read gives no opinion and lands whole, as before;
    /// a reassembly failure also falls back to the whole
    /// fragment (paste_log names it), never to a silent
    /// partial loss.
    pub(crate) fn group_paste_plan(&mut self, bytes: &[u8]) -> GroupPastePlan {
        let Ok(pkg) = qimu_core::pptx::Package::load(bytes) else {
            return GroupPastePlan::AsIs;
        };
        let Ok(singles) = qimu_core::pptx::split(&pkg) else {
            return GroupPastePlan::AsIs;
        };
        let total = singles.len();
        if total == 0 {
            return GroupPastePlan::AsIs;
        }
        let mut hits: Vec<DupHit> = Vec::new();
        let mut kept: Vec<qimu_core::pptx::Package> = Vec::new();
        for (idx, one) in singles.iter().enumerate() {
            let name = clip_page_name(one, idx);
            match self.dup_hit_for_single(one, &name) {
                Some(hit) => hits.push(hit),
                None => kept.push(one.clone()),
            }
        }
        if hits.is_empty() {
            return GroupPastePlan::AsIs;
        }
        self.persist_dup_hits(&hits);
        if kept.is_empty() {
            return GroupPastePlan::AllDuplicate { hits, total };
        }
        match qimu_core::assemble::assemble(&kept).and_then(|pkg| pkg.to_bytes()) {
            Ok(filtered) => GroupPastePlan::Filtered {
                bytes: filtered,
                hits,
                total,
            },
            Err(e) => {
                paste_log(
                    "group_paste_plan",
                    &format!("reassemble failed, landing whole: {e}"),
                );
                GroupPastePlan::AsIs
            }
        }
    }

    /// Split a fragment and publish every page as its own
    /// single-page block homed in `folder` (None = the library
    /// root), in page order — the shared engine of the #6 and
    /// #7 paste landings. Returns (created unit ids in page
    /// order, pages in the fragment, pages that failed, the
    /// duplicate guard's hits): a failed page is counted for
    /// the caller's summary, never silently skipped
    /// (clip_paste's accounting discipline); the publish call
    /// itself leaves the failure detail in self.msg.
    ///
    /// Duplicate guard (paste dedup, DESIGN §6): every page
    /// is judged against the library as it stands BEFORE
    /// this gesture — a page repeated inside the fragment
    /// itself is judged by the same pre-gesture state at
    /// both occurrences. A hit page is skipped (never
    /// published) and its jumpable notice persisted; the
    /// hits ride back so the landing composes the spoken
    /// summary.
    pub(crate) fn paste_pages_as_blocks(
        &mut self,
        bytes: &[u8],
        folder: Option<String>,
    ) -> (Vec<String>, usize, usize, Vec<DupHit>) {
        let pkg = match qimu_core::pptx::Package::load(bytes) {
            Ok(p) => p,
            Err(e) => {
                // Paste log + voice (pastefix2b): this was a
                // bare msg write — an identical text already
                // on the toast seat would never re-display.
                // It goes through say() now, like every other
                // paste failure.
                paste_log("paste_pages_as_blocks", &format!("load failed: {e}"));
                self.say(format!("粘贴失败：{e}"));
                return (Vec::new(), 0, 1, Vec::new());
            }
        };
        let singles = match qimu_core::pptx::split(&pkg) {
            Ok(v) => v,
            Err(e) => {
                paste_log("paste_pages_as_blocks", &format!("split failed: {e}"));
                self.say(format!("粘贴失败：{e}"));
                return (Vec::new(), 0, 1, Vec::new());
            }
        };
        let total = singles.len();
        let pre_hits: Vec<Option<DupHit>> = singles
            .iter()
            .enumerate()
            .map(|(idx, one)| self.dup_hit_for_single(one, &clip_page_name(one, idx)))
            .collect();
        let hits: Vec<DupHit> = pre_hits.iter().flatten().cloned().collect();
        // Paste-language fix (user ruling 2026-12-05): the
        // standing provenance's per-page source languages,
        // in fragment order — each block is born in the
        // language of the version its page came from. No
        // provenance (host captures, deck copies) leaves
        // every page unattributed and the publish keeps
        // its standing default.
        let src_langs = self.clip_source_page_langs(bytes);
        let mut created = Vec::new();
        let mut failed = 0usize;
        for (idx, one) in singles.iter().enumerate() {
            if pre_hits[idx].is_some() {
                continue;
            }
            let name = clip_page_name(one, idx);
            let Ok(b) = one.to_bytes() else {
                failed += 1;
                continue;
            };
            let lang = src_langs
                .as_ref()
                .and_then(|v| v.get(idx))
                .cloned()
                .flatten();
            match self.publish_bytes_as_unit_to(
                &b,
                &name,
                "剪贴板逐页成块",
                folder.clone(),
                lang.as_deref(),
            ) {
                Some(nid) => created.push(nid),
                None => failed += 1,
            }
        }
        if !hits.is_empty() {
            self.persist_dup_hits(&hits);
        }
        // Paste log (pastefix2b): the shared engine's exit
        // accounting, so a landing's silence can be told from
        // the engine's own accounting.
        paste_log(
            "paste_pages_as_blocks",
            &format!(
                "exit created={} total={total} failed={failed} duplicates={}",
                created.len(),
                hits.len()
            ),
        );
        (created, total, failed, hits)
    }

    /// Split a fragment and publish every page as its own
    /// single-page block homed in 未分类 (the showroom has
    /// no folder context — plan §5.3), resolving each
    /// block's current version into the (version id, slot)
    /// page ref the showroom channels speak: the shared
    /// engine of the two phase-2 showroom landings (the
    /// deck working-order insert and paste-creates-a-local
    /// -deck). Returns (page refs in page order, pages in
    /// the fragment, pages that failed): a page fails when
    /// its block cannot be published OR its version cannot
    /// be resolved — counted, never silently skipped
    /// (paste_pages_as_blocks' accounting discipline).
    pub(crate) fn paste_pages_as_refs(
        &mut self,
        bytes: &[u8],
    ) -> (Vec<(String, usize)>, usize, usize) {
        let pkg = match qimu_core::pptx::Package::load(bytes) {
            Ok(p) => p,
            Err(e) => {
                // Paste log + voice (pastefix2b): same
                // bare-msg conversion as paste_pages_as_blocks.
                paste_log("paste_pages_as_refs", &format!("load failed: {e}"));
                self.say(format!("粘贴失败：{e}"));
                return (Vec::new(), 0, 1);
            }
        };
        let singles = match qimu_core::pptx::split(&pkg) {
            Ok(v) => v,
            Err(e) => {
                paste_log("paste_pages_as_refs", &format!("split failed: {e}"));
                self.say(format!("粘贴失败：{e}"));
                return (Vec::new(), 0, 1);
            }
        };
        let total = singles.len();
        // Paste-language fix (user ruling 2026-12-05): as in
        // paste_pages_as_blocks, each block is born in its
        // page's source version language when the standing
        // provenance attributes one.
        let src_langs = self.clip_source_page_langs(bytes);
        let mut refs = Vec::new();
        let mut failed = 0usize;
        for (idx, one) in singles.iter().enumerate() {
            let name = clip_page_name(one, idx);
            let Ok(b) = one.to_bytes() else {
                failed += 1;
                continue;
            };
            let lang = src_langs
                .as_ref()
                .and_then(|v| v.get(idx))
                .cloned()
                .flatten();
            let Some(uid) = self.publish_bytes_as_unit_to(
                &b,
                &name,
                "剪贴板逐页成块",
                None,
                lang.as_deref(),
            ) else {
                failed += 1;
                continue;
            };
            match self.resolve_published_version(&uid) {
                Some(vid) => refs.push((vid, 0)),
                None => failed += 1,
            }
        }
        (refs, total, failed)
    }

    /// The version a freshly published block currently
    /// resolves to: the unit detail's first rendition row,
    /// working draft first, then the latest published
    /// version (unit_wall_shown_version's discipline),
    /// then the row's last listed version.
    pub(super) fn resolve_published_version(&mut self, unit_id: &str) -> Option<String> {
        let detail = self
            .call_work("GET", &format!("/v1/units/{unit_id}"), None)
            .ok()?;
        let row = detail.get("renditions")?.as_array()?.first()?;
        for key in ["working", "latest"] {
            let id = row.get(key).map(|v| s(v, "id")).unwrap_or_default();
            if !id.is_empty() {
                return Some(id);
            }
        }
        row.get("versions")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.last())
            .map(|v| s(v, "id"))
            .filter(|id| !id.is_empty())
    }

    /// The name of an existing index whose page sequence
    /// is EXACTLY the fragment's (same pages, same order —
    /// seq_fp over the fragment's page fingerprints, the
    /// import channel's whole-deck duplicate test), or
    /// None. The lookup reads the local store: in the
    /// standalone library that is the whole index set; a
    /// connected client's local store holds only its local
    /// indexes, so there the guard is best-effort by data
    /// availability — it can miss, it cannot falsely hit.
    pub(crate) fn seq_fp_duplicate_name(&mut self, bytes: &[u8]) -> Option<String> {
        let fps = fragment_page_fps(bytes)?;
        let seq_fp = qimu_core::store::seq_fp_of_fps(&fps);
        if seq_fp.is_empty() {
            return None;
        }
        let local = self.local.clone()?;
        local.find_index_by_seq_fp(&seq_fp).map(|m| m.index_name)
    }

    /// The landing the current page offers a paste gesture,
    /// if any (paste plan §2.4) — resolved once here for
    /// both paste dispatches, so the internal channel
    /// (Ctrl+V) and the external one (从 PowerPoint / WPS
    /// 粘贴) land in exactly the same seats. None = the
    /// page has no landing: the gesture is a silent no-op
    /// and never touches any clipboard at all.
    pub(super) fn paste_landing(&self) -> Option<PasteLanding> {
        // A view slot covering the current page owns the
        // surface (the plan's matrix: the hosted #211 / #212
        // never take a paste) — the wall behind it is not a
        // landing either.
        if self.seq_thumbs_here() || self.notes_here() {
            return None;
        }
        match self.page {
            Page::Content => match self.content.stack.top() {
                ContentFrame::Unit(st) => {
                    // The block's own in-page deck views (its
                    // #211 / #212 faces) take no paste — only
                    // the detail's page wall does.
                    if st.deck_view != crate::content_detail::UnitDeckView::Detail {
                        return None;
                    }
                    Some(PasteLanding::Unit)
                }
                ContentFrame::Wall(_) => Some(PasteLanding::Wall),
            },
            Page::Index => {
                // Line DF1: while the canonical index surface
                // stands (the page's default face), the legacy
                // index landings do not exist — a paste on this
                // page runs through the face's own service
                // (deck_bar keys / the clip_paste gate), never
                // through the fragment landings keyed on the
                // legacy stack below.
                if self.index.canonical_workspace {
                    return None;
                }
                match self.index.stack.top() {
                    IndexFrame::Detail(_) => Some(PasteLanding::IndexDetail),
                    IndexFrame::Overview(_) => Some(PasteLanding::IndexOverview),
                }
            }
            Page::Showroom => {
                // The 104 slot over a deck owns the surface
                // (its rail folds back into the deck frame
                // on close); pasting behind it would fight
                // that fold-back.
                if self.normal_here() {
                    return None;
                }
                match self.showroom.stack.top() {
                    // The deck's page wall (phase 2): the
                    // fragment joins the working order.
                    SrFrame::Deck(_) => Some(PasteLanding::DeckWall),
                    SrFrame::Wall => match self.showroom.zone.as_str() {
                        // The 我的 wall: the fragment
                        // becomes a new local deck.
                        "library" => Some(PasteLanding::LocalWall { from_all: false }),
                        // The org wall follows 我的 (plan
                        // §3): same creation, the product
                        // homed in 我的 and the completion
                        // line names the destination. The
                        // restored 全部 wall keeps its own
                        // pre-convergence ruling (2026-11-30):
                        // the same landing, from_all naming
                        // the destination the same way.
                        "org" | "all" => Some(PasteLanding::LocalWall { from_all: true }),
                        // The other zones are read walls of
                        // other people's decks: no landing.
                        _ => None,
                    },
                }
            }
            _ => None,
        }
    }

    /// The file channel's landing table (clipboard
    /// arbitration 2026-12-02): whole-deck files from the
    /// clipboard land exactly as the internal entries'
    /// Empty arms have always landed them — this helper IS
    /// that code, lifted so the arbitrated Files route and
    /// the Empty arms share one body. No arm here consults
    /// or consumes a standing PendingCut: files are never
    /// the record's payload.
    pub(super) fn paste_files_landing(
        &mut self,
        landing: PasteLanding,
        files: Vec<std::path::PathBuf>,
    ) {
        match landing {
            PasteLanding::Wall => {
                // The page wall's file paste runs the
                // per-page plan (user ruling 2026-12-02):
                // pasted decks land page by page, never
                // folded or adopted into earlier blocks.
                let folder = self.content.folder_filter.clone();
                self.paste_import_files(files, folder, true);
            }
            PasteLanding::IndexOverview => {
                self.paste_import_files(files, None, false);
            }
            PasteLanding::IndexDetail => {
                // Whole-PPT files into the OPEN index
                // (B line, user ruling 2026-12-02): the
                // files' pages become entries of this
                // index at the seam landing — the detail
                // is a file landing in its own right,
                // not the redirect below.
                self.clip_insert_pptx_files_into_index(files);
            }
            PasteLanding::Unit
            | PasteLanding::DeckWall
            | PasteLanding::LocalWall { .. } => {
                self.say("整份 PPT 请到页面或索引页粘贴");
            }
        }
    }

    /// The unified paste arbitration (user ruling
    /// 2026-12-02 14:42): whose copy is LATEST decides
    /// which channel serves the gesture. The evidence is
    /// read at the gesture moment and costs no host
    /// contact — the App-side generation clip_store paired
    /// with the standing fragment, the current generation,
    /// and the bridge's user32 format/owner probe:
    ///
    /// 1. A fragment stands, its store-time generation is
    ///    on record, and the counter has not moved since:
    ///    nothing has been copied anywhere after the
    ///    in-app copy — the latest copy IS the in-app one
    ///    (even if the clipboard still holds an older host
    ///    copy's formats: they predate the in-app copy,
    ///    which never writes the system clipboard). A
    ///    platform with no counter keeps the legacy
    ///    in-app-first shape.
    /// 2. The counter moved (or no store-time record
    ///    exists — a fragment persisted across a restart):
    ///    the format list decides. Host slide evidence →
    ///    External; deck files (CF_HDROP naming a .pptx)
    ///    → Files; only unrelated formats (text and the
    ///    like) → the in-app record, if any, is still the
    ///    latest PAGE copy and the gesture falls back to
    ///    Internal — copying a sentence in a browser can
    ///    no longer hijack or void an in-app paste.
    ///
    /// The generation is a tripwire for THIS decision
    /// only: it is never read by clip_take, never adopted
    /// on a miss, and an external copy can shadow the
    /// fragment for one gesture but can never void it —
    /// the structural difference from the retired
    /// sequence-validity regime (and from its 12:12
    /// caliber, which survives inside the external
    /// channel's own guard, where the user HAS named the
    /// host as the source).
    pub(crate) fn paste_route(&self) -> PasteRoute {
        let bridge = qimu_bridge::platform_bridge();
        let now_seq = bridge.clipboard_sequence_number();
        if self.ppt_clip.is_some() {
            match (self.clip_arb_seq, now_seq) {
                (Some(recorded), Some(now)) if recorded == now => {
                    paste_log(
                        "paste_route",
                        "internal: generation unchanged since store",
                    );
                    return PasteRoute::Internal;
                }
                (_, None) => {
                    paste_log(
                        "paste_route",
                        "internal: platform exposes no counter",
                    );
                    return PasteRoute::Internal;
                }
                _ => {}
            }
        }
        let probe = bridge.clipboard_probe();
        if probe_has_host_slides(&probe) {
            paste_log(
                "paste_route",
                &format!(
                    "external: host slide evidence formats={:?} owner={:?}",
                    probe.format_names, probe.owner_exe
                ),
            );
            return PasteRoute::External;
        }
        if probe.has_files {
            let files = bridge.read_clipboard_files();
            if files.iter().any(|f| {
                f.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("pptx"))
            }) {
                paste_log(
                    "paste_route",
                    &format!("files: {} clipboard paths", files.len()),
                );
                return PasteRoute::Files(files);
            }
        }
        paste_log("paste_route", "internal: no host/file evidence");
        PasteRoute::Internal
    }

    /// Ctrl+V landing dispatch (paste plan §2.4), behind
    /// the unified arbitration (user ruling 2026-12-02
    /// 14:42): paste_route reads whose copy is latest and
    /// routes the gesture — host slides delegate to the
    /// external dispatch, Explorer deck files run the file
    /// landing table — and the INTERNAL body below is the
    /// pre-arbitration dispatch verbatim: it serves the
    /// in-app fragment only (clip_take makes no bridge
    /// calls), then CF_HDROP files into the whole-deck
    /// import channel — the file channel opens only where
    /// the plan gives it a landing (#6 / #7, and the open
    /// index detail since the B line, user ruling
    /// 2026-12-02: there the files' pages become entries
    /// of the open index instead); on #101 and on the
    /// phase-2 showroom landings (the deck wall, the
    /// 我的 / 全部 walls) a file-only clipboard earns the
    /// plan's redirect line. Ctrl+V is always the per-page
    /// form (the whole-form stays on the deck-bar button,
    /// the plan's pending-item ruling).
    pub(crate) fn paste_dispatch(&mut self) {
        let Some(landing) = self.paste_landing() else {
            return;
        };
        if !self.need_identity_local("粘贴") {
            return;
        }
        // Paste log P5: the dispatch entry — landing and
        // in-app clipboard presence, the two facts every
        // later line in this chain is read against.
        paste_log(
            "paste_dispatch",
            &format!(
                "landing={} ppt_clip={}",
                match landing {
                    PasteLanding::Wall => "Wall",
                    PasteLanding::Unit => "Unit",
                    PasteLanding::IndexDetail => "IndexDetail",
                    PasteLanding::IndexOverview => "IndexOverview",
                    PasteLanding::DeckWall => "DeckWall",
                    PasteLanding::LocalWall { .. } => "LocalWall",
                },
                self.ppt_clip.is_some()
            ),
        );
        // Unified arbitration (user ruling 2026-12-02
        // 14:42): whose copy is latest is decided BEFORE
        // any channel runs. The External and Files routes
        // both bypass the PendingCut block below — the
        // record is an internal payload, and neither an
        // external copy nor an Explorer file copy may
        // consume it (the arbitration invariant); the
        // Internal route falls through to the standing
        // body untouched.
        match self.paste_route() {
            PasteRoute::External => {
                self.paste_dispatch_external();
                return;
            }
            PasteRoute::Files(files) => {
                self.paste_files_landing(landing, files);
                return;
            }
            PasteRoute::Internal => {}
        }
        // Deferred cut (stage 3): a standing PendingCut is
        // this gesture's real payload — the clipboard
        // fragment it pairs with would only COPY the pages.
        // The content landings perform the move through the
        // core's atomic channel and consume the record only
        // on success; the index landings degrade to the copy
        // flow below (record stands, source pages stay),
        // announced by the degrade helpers. The showroom
        // landings never consult the record: the stage-3
        // table gives them no move. With no record standing,
        // validate() is a silent None and this block is
        // inert — the ordinary flow below is untouched.
        match landing {
            PasteLanding::Wall => {
                if let Some(cut) = self.pending_cut_validate() {
                    self.move_cut_into_wall(cut, true);
                    return;
                }
            }
            PasteLanding::Unit => {
                if let Some(cut) = self.pending_cut_validate() {
                    // Ctrl+V carries the per-page form
                    // (the standing Ctrl+V rule; on the
                    // version face it births one version
                    // per page at a pinned seam).
                    self.move_cut_into_unit_detail(cut, true);
                    return;
                }
            }
            PasteLanding::IndexDetail => {
                if let Some(cut) = self.pending_cut_validate() {
                    self.copy_cut_into_index_detail(&cut, true);
                    return;
                }
            }
            PasteLanding::IndexOverview => {
                if let Some(cut) = self.pending_cut_validate() {
                    self.copy_cut_into_index_overview(&cut, true);
                    return;
                }
            }
            _ => {}
        }
        // The internal take never captures (dual-channel
        // separation): no resume is armed and the take can
        // never answer Pending.
        let nonce_before = self.toast_nonce;
        match self.clip_take() {
            ClipTake::Bytes(bytes) => match landing {
                PasteLanding::Wall => {
                    // The keyboard dispatch ignores the created
                    // ids (the button route's focus step lives in
                    // clip_paste); the landing itself selects the
                    // seat and scrolls via scroll_to_unit.
                    self.paste_into_content_wall(&bytes);
                }
                PasteLanding::Unit => self.paste_into_unit_detail_form(&bytes, true),
                PasteLanding::IndexDetail => self.clip_paste_into_index(true),
                PasteLanding::IndexOverview => self.paste_into_index_overview(&bytes, true),
                PasteLanding::DeckWall => self.paste_into_deck_wall(&bytes),
                PasteLanding::LocalWall { from_all } => {
                    self.paste_create_local_deck(&bytes, from_all)
                }
            },
            // The Failed arm speaks for itself now (paste
            // hardening 2026-12-02): the nonce guard keeps
            // it from repeating a line the take already said.
            ClipTake::Failed => self.say_take_failed_if_silent(nonce_before),
            // A capture is in flight: the poll replays this
            // dispatch when it lands.
            ClipTake::Pending => {}
            ClipTake::Empty(miss) => {
                let files =
                    qimu_bridge::platform_bridge().read_clipboard_files();
                if files.is_empty() {
                    self.say_clip_miss(&miss);
                    return;
                }
                // The shared file landing table (the
                // arbitrated Files route runs the same
                // body through paste_files_landing).
                self.paste_files_landing(landing, files);
            }
        }
    }

    /// 从 PowerPoint / WPS 粘贴 (the 文件 menu entry): the
    /// EXPLICIT external channel (dual-channel separation
    /// 2026-12-02) — and, since the unified arbitration
    /// (user ruling 2026-12-02 14:42), the channel an
    /// arbitrated Ctrl+V / paste-button gesture delegates
    /// to when the latest copy is the host's. In the menu
    /// entry the user named the host as the source
    /// outright; in the delegated entries the arbitration's
    /// format evidence named it. Either way this gesture —
    /// together with the toolbar's 粘贴新建, the
    /// pre-existing external entry — is the one that runs
    /// the bridge capture: it resolves
    /// the same landing Ctrl+V would, takes through
    /// clip_take_external (the capture, the seqfix guard
    /// and the honest failure arms all live there), and
    /// lands the captured pages exactly where an internal
    /// paste would. Two deliberate differences from
    /// paste_dispatch: a standing PendingCut is NOT
    /// consulted (the record is an internal payload — an
    /// explicit host paste must not consume it), and there
    /// is no CF_HDROP fall-through (files are not host
    /// pages; a capture miss is said as it stands).
    pub(crate) fn paste_dispatch_external(&mut self) {
        let Some(landing) = self.paste_landing() else {
            return;
        };
        if !self.need_identity_local("粘贴") {
            return;
        }
        paste_log(
            "paste_dispatch",
            &format!(
                "external landing={} ppt_clip={}",
                match landing {
                    PasteLanding::Wall => "Wall",
                    PasteLanding::Unit => "Unit",
                    PasteLanding::IndexDetail => "IndexDetail",
                    PasteLanding::IndexOverview => "IndexOverview",
                    PasteLanding::DeckWall => "DeckWall",
                    PasteLanding::LocalWall { .. } => "LocalWall",
                },
                self.ppt_clip.is_some()
            ),
        );
        // Arm this gesture's resume, then take: if the take
        // starts a bridge capture, the poll replays this
        // entry when it lands and this pass ends at the
        // Pending arm.
        self.clip_cap_armed = Some(ClipResume::DispatchExternal);
        let nonce_before = self.toast_nonce;
        match self.clip_take_external() {
            ClipTake::Bytes(bytes) => match landing {
                PasteLanding::Wall => {
                    self.paste_into_content_wall(&bytes);
                }
                PasteLanding::Unit => self.paste_into_unit_detail_form(&bytes, true),
                PasteLanding::IndexDetail => self.clip_paste_into_index(true),
                PasteLanding::IndexOverview => self.paste_into_index_overview(&bytes, true),
                PasteLanding::DeckWall => self.paste_into_deck_wall(&bytes),
                PasteLanding::LocalWall { from_all } => {
                    self.paste_create_local_deck(&bytes, from_all)
                }
            },
            ClipTake::Failed => self.say_take_failed_if_silent(nonce_before),
            // A capture is in flight: the poll replays this
            // entry when it lands.
            ClipTake::Pending => {}
            ClipTake::Empty(miss) => self.say_clip_miss(&miss),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::paste_group_lang;

    fn langs(v: &[Option<&str>]) -> Vec<Option<String>> {
        v.iter().map(|o| o.map(str::to_string)).collect()
    }

    /// Whole-form language decision (paste-language fix,
    /// user ruling 2026-12-05): unanimous known languages
    /// give that language, a mixed group takes its first
    /// page's known language, and a group with no
    /// attributed page at all keeps the standing default
    /// (None) — the host-capture shape.
    #[test]
    fn group_lang_unanimous_mixed_and_unknown() {
        assert_eq!(
            paste_group_lang(&langs(&[Some("en"), Some("en")])),
            Some("en".to_string())
        );
        assert_eq!(
            paste_group_lang(&langs(&[Some("en"), Some("zh")])),
            Some("en".to_string())
        );
        assert_eq!(
            paste_group_lang(&langs(&[None, Some("ja"), Some("en")])),
            Some("ja".to_string())
        );
        assert_eq!(paste_group_lang(&langs(&[None, None])), None);
        assert_eq!(paste_group_lang(&[]), None);
    }
}
