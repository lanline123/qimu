use super::*;

// 粘贴进详情：整块/逐页粘贴、缝位出生与详情快照。

impl App {
    // ------------------------------------------------------------
    // The #101 body, in the prototype's block order: thumbnails
    // (+ bind panel directly after), embedded blocks, history.
    // The wall shows the selected rendition's working head —
    // the unnumbered draft when one exists, else its latest
    // version. A history selection never moves the wall.
    // ------------------------------------------------------------
    /// Ctrl+V landing on the block detail (paste plan §3
    /// #101): the pages land in the DRAFT sequence — the
    /// governed insert channel decides where they actually
    /// file (the shown version in place when it is a draft /
    /// the working draft; a freshly seeded working draft when
    /// the shown version is published), so a paste on a
    /// published version's wall is announced with the reorder
    /// drop's exact words. The seat is the pinned seam, else
    /// just after the selected page, else the end. No undo
    /// entry: the insert is a version-content write like the
    /// governed reorder's own drop, which records none either
    /// (its undo lives in the version history itself).
    /// The paste landing in its whole-fragment form (one
    /// birth at a version seam): every pre-form call site
    /// keeps its exact behavior through this wrapper.
    pub(crate) fn paste_into_unit_detail(&mut self, bytes: &[u8]) {
        self.paste_into_unit_detail_form(bytes, false);
    }

    /// The #31 paste landing with the paste FORM the
    /// gesture carries (user supplement 2026-12-02): the
    /// form governs only the version-seam birth — per-page
    /// births one version per pasted page at the seam,
    /// whole births a single version holding them all
    /// (the #30 wall's 逐页成块 / 整组成块 pair, mirrored).
    /// Ctrl+V and the host channel carry per-page (the
    /// standing Ctrl+V rule); the bottom-bar buttons carry
    /// their own form. The page landing below (pages
    /// joining the shown sequence) has no form: a sequence
    /// insert is neither.
    pub(crate) fn paste_into_unit_detail_form(&mut self, bytes: &[u8], per_page: bool) {
        // Version-seam landing (user ruling 2026-12-02): a
        // pinned VERSION-wall seam outranks the page landing
        // — the paste births a new version at the seam
        // instead of joining the draft sequence. A pin whose
        // rendition is no longer the displayed line is stale:
        // it drops here and the paste falls through to the
        // normal page landing.
        let vh_seam = (|| {
            let ContentFrame::Unit(st) = self.content.stack.top() else {
                return None;
            };
            let (rid, seat) = st.vh_pinned_seam.clone()?;
            let rows = rendition_rows(&st.detail);
            // The pin fires only on the line it was pinned
            // on AND that line must be the displayed one
            // (the unit_101_body resolution: the selected
            // rendition, else the first).
            let shown_id = st
                .selected_rendition
                .clone()
                .filter(|id| rows.iter().any(|r| &r.rendition_id == id))
                .or_else(|| rows.first().map(|r| r.rendition_id.clone()))?;
            if rid != shown_id {
                return None;
            }
            Some((st.unit_id.clone(), rid, seat))
        })();
        if let Some((unit_id, rid, seat)) = vh_seam {
            // Copy language split (user ruling 2026-12-02
            // 23:28): different-language pages of an in-app
            // copy bind to the seam base version's pages
            // instead of birthing in this line; the rest
            // birth as they always did. None = not a split
            // case — the birth below is untouched.
            if let Some(rest) = self.copy_bind_split(
                bytes,
                &unit_id,
                &CutBindAnchor::Seam {
                    rendition_id: rid.clone(),
                    seat,
                },
            ) {
                if rest.halt {
                    return;
                }
                if rest.same_indices.is_empty() {
                    if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                        st.vh_pinned_seam = None;
                        st.vh_seam_press = None;
                        st.pinned_seam = None;
                        st.seam_press = None;
                        st.page_anchor = None;
                        st.page_sel.clear();
                    }
                    self.msg = rest.note;
                    self.reload_unit_detail(&unit_id);
                    self.changed(Change::Units);
                    return;
                }
                let sub = match self.clip_pick_pages(bytes, &rest.same_indices) {
                    Ok(b) => b,
                    Err(e) => {
                        self.msg = format!("粘贴失败：{e}");
                        return;
                    }
                };
                self.paste_birth_at_seam(&sub, unit_id, rid, seat, per_page);
                if !rest.note.is_empty() {
                    self.msg = format!("{} · {}", self.msg, rest.note);
                }
                return;
            }
            self.paste_birth_at_seam(bytes, unit_id, rid, seat, per_page);
            return;
        }
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            if st.vh_pinned_seam.is_some() {
                st.vh_pinned_seam = None;
                st.vh_seam_press = None;
            }
        }
        let Some((unit_id, version_id, at)) = (|| {
            let ContentFrame::Unit(st) = self.content.stack.top() else {
                return None;
            };
            let shown = unit_wall_shown_version(st, &self.lang_priority_codes())?;
            let version_id = s(&shown, "id");
            if version_id.is_empty() {
                return None;
            }
            let page_count = i(&shown, "page_count").max(0) as usize;
            let at = st
                .pinned_seam
                .map(|seat| seat.min(page_count))
                .or_else(|| {
                    st.selected_page.map(|sel| (sel + 1).min(page_count))
                })
                .unwrap_or(page_count);
            Some((st.unit_id.clone(), version_id, at))
        })() else {
            return;
        };
        // Copy language split (user ruling 2026-12-02
        // 23:28): different-language pages of an in-app
        // copy bind to the shown version's pages instead
        // of joining its sequence; the anchor-language
        // pages insert as they always did, through the
        // duplicate guard below on the surviving
        // sub-fragment alone. None = not a split case —
        // the landing below is untouched.
        let mut split_sub: Option<Vec<u8>> = None;
        let mut split_note = String::new();
        if let Some(rest) = self.copy_bind_split(
            bytes,
            &unit_id,
            &CutBindAnchor::Version {
                version_id: version_id.clone(),
            },
        ) {
            if rest.halt {
                return;
            }
            if rest.same_indices.is_empty() {
                if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
                    st.pinned_seam = None;
                    st.seam_press = None;
                    st.page_anchor = None;
                    st.page_sel.clear();
                }
                self.msg = rest.note;
                self.reload_unit_detail(&unit_id);
                self.changed(Change::Units);
                return;
            }
            match self.clip_pick_pages(bytes, &rest.same_indices) {
                Ok(b) => {
                    split_note = rest.note;
                    split_sub = Some(b);
                }
                Err(e) => {
                    self.msg = format!("粘贴失败：{e}");
                    return;
                }
            }
        }
        let bytes: &[u8] = split_sub.as_deref().unwrap_or(bytes);
        // Duplicate guard (paste phase 2 item 3): the
        // whole segment already sits in the shown version's
        // page sequence, in order — the insert channel
        // would double it in silence. The shown version is
        // the insert's base (the held draft is seeded from
        // it, or IS it), so its sequence is the one the
        // pages would join. Checked before the seam is
        // consumed, so a refused paste keeps the seam armed
        // for a different fragment.
        if let Some(frag) = fragment_page_ids(bytes) {
            if frag.len() >= 2 {
                let target = (|| {
                    let ContentFrame::Unit(st) = self.content.stack.top() else {
                        return Vec::new();
                    };
                    unit_wall_shown_version(st, &self.lang_priority_codes())
                        .map(|v| version_page_ids(&v))
                        .unwrap_or_default()
                })();
                if seq_has_run(&target, &frag) {
                    self.msg = format!(
                        "这 {} 页已在该模块中（同序），未重复插入",
                        frag.len()
                    );
                    return;
                }
            }
        }
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            st.pinned_seam = None;
            st.seam_press = None;
            // The insert shifts every slot at and after the
            // landing: the page multi-selection clears with
            // the paste (the entry wall's commit discipline).
            st.page_anchor = None;
            st.page_sel.clear();
        }
        match self.call_work(
            "POST",
            &format!("/v1/versions/{version_id}/insert-pages"),
            Some(json!({ "at": at, "data_base64": b64e(bytes) })),
        ) {
            Ok(resp) => {
                let held_id = resp
                    .get("version")
                    .map(|v| s(v, "id"))
                    .filter(|x| !x.is_empty())
                    .unwrap_or_else(|| version_id.clone());
                self.msg = if held_id != version_id {
                    "已插入页面 · 已存入未定号草稿，发布时定号".into()
                } else {
                    format!("已插入到草稿第 {} 页之前", at + 1)
                };
                self.reload_unit_detail(&unit_id);
                self.changed(Change::Units);
                // 卷入即转正 (user ruling 2026-12-03, both
                // draft forms): the paste named the shown
                // version, and when the pages filed into it
                // DIRECTLY (held_id == version_id) a draft
                // shown version formalizes in place with the
                // pasted pages inside. When the insert rode
                // a seeded draft instead (a published shown
                // version), the seed is a byproduct the
                // gesture never named — it is NOT formalized.
                // A failed formalization speaks through the
                // hook's own toast; the landing stands.
                if held_id == version_id {
                    self.formalize_working_version(&unit_id, &version_id);
                }
            }
            Err(e) => {
                self.msg = format!("插入页面失败：{e}");
            }
        }
        // The copy split's binding line rides the insert's
        // own line (user ruling 2026-12-02 23:28): the two
        // streams are one gesture, so its outcome is spoken
        // whole — on an insert failure the bindings that
        // landed are still reported, never hidden behind
        // the failure.
        if !split_note.is_empty() {
            self.msg = format!("{} · {}", self.msg, split_note);
        }
    }

    /// Birth version(s) at a version seam from a fragment,
    /// in the gesture's form (user supplement 2026-12-02):
    /// whole form — one birth holding every page (the
    /// standing seam landing); per-page form — one birth
    /// per page, each at the next seat down, so the born
    /// versions stand in the fragment's page order (every
    /// birth re-resolves the line, so seat + born keeps
    /// the sequence). Returns how many versions were born;
    /// the single-birth primitive speaks for itself on
    /// self.msg either way, and a multi-birth run replaces
    /// the last birth's line with the run's summary. A
    /// birth's success is read off its own summary line
    /// (the primitive's failure lines never carry it).
    pub(crate) fn paste_birth_at_seam(
        &mut self,
        bytes: &[u8],
        unit_id: String,
        rendition_id: String,
        seat: usize,
        per_page: bool,
    ) -> usize {
        let total = qimu_core::pptx::Package::load(bytes)
            .ok()
            .and_then(|p| qimu_core::pptx::slides(&p).ok())
            .map(|v| v.len())
            .unwrap_or(0);
        if !per_page || total <= 1 {
            self.paste_into_unit_version_seam(bytes, unit_id, rendition_id, seat);
            return if self.msg.contains("已在缝位新建版本") {
                1
            } else {
                0
            };
        }
        let mut born = 0usize;
        for i in 0..total {
            let single = match self.clip_pick_pages(bytes, &[i]) {
                Ok(p) => p,
                Err(_) => break,
            };
            self.paste_into_unit_version_seam(
                &single,
                unit_id.clone(),
                rendition_id.clone(),
                seat + born,
            );
            if self.msg.contains("已在缝位新建版本") {
                born += 1;
            } else {
                break;
            }
        }
        if born > 1 {
            self.msg = format!("已在缝位逐页新建 {born} 个版本");
        }
        born
    }

    /// The version-seam paste landing (user ruling
    /// 2026-12-02): the pasted pages birth a NEW version at
    /// the pinned seat of the displayed rendition line — the
    /// version holds only the pasted pages, born published
    /// with the number the core's insert-at cascade assigns
    /// (the base's minor bump, newer numbers shifting up).
    /// The pin is consumed before the call (the page
    /// landing's discipline: a failed paste leaves no stale
    /// pin armed). The whole step is ONE Ctrl+Z entry: the
    /// pre/post whole-line snapshots ride the undo payload
    /// and the core restores numbers + positions under its
    /// own guards. No duplicate guard: versions share pages
    /// by reference as a matter of course (a seeded draft
    /// copies the head's pages), so the page wall's
    /// same-sequence refusal has no meaning here.
    pub(crate) fn paste_into_unit_version_seam(
        &mut self,
        bytes: &[u8],
        unit_id: String,
        rendition_id: String,
        seat: usize,
    ) {
        let Some(local) = self.local.clone() else {
            self.msg = "本地库不可用，无法在缝位新建版本".into();
            return;
        };
        // Resolve the seam against the CURRENT line: the
        // base is the version displayed immediately older
        // than the seat (None at the tail seat).
        let base_id = (|| {
            let ContentFrame::Unit(st) = self.content.stack.top() else {
                return None;
            };
            let rows = rendition_rows(&st.detail);
            let row = rows.iter().find(|r| r.rendition_id == rendition_id)?;
            let versions = display_versions(row);
            if versions.is_empty() {
                return None;
            }
            let seat = seat.min(versions.len());
            Some(versions.get(seat).map(|v| s(v, "id")))
        })();
        let Some(base_id) = base_id else {
            self.msg = "版本线已变化，缝位新建版本未执行".into();
            return;
        };
        let pre = local.undo_snapshot_version_line(&rendition_id);
        if let ContentFrame::Unit(st) = self.content.stack.top_mut() {
            st.vh_pinned_seam = None;
            st.vh_seam_press = None;
        }
        match self.call_work(
            "POST",
            &format!("/v1/renditions/{rendition_id}/insert-version-at"),
            Some(json!({
                "base_version_id": base_id,
                "data_base64": b64e(bytes),
            })),
        ) {
            Ok(resp) => {
                let ver = resp.get("version").cloned().unwrap_or(Value::Null);
                let new_id = s(&ver, "id");
                let semver = s(&ver, "semver");
                let pages = i(&ver, "page_count").max(0);
                let shifts: Vec<(String, String)> = resp
                    .get("shifts")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter().map(|sh| (s(sh, "from"), s(sh, "to"))).collect()
                    })
                    .unwrap_or_default();
                self.msg = if shifts.is_empty() {
                    craft_i18n::fmt(
                        &tr("已在缝位新建版本 {semver}（粘贴 {pages} 页）"),
                        &[("semver", &semver), ("pages", &pages.to_string())],
                    )
                } else {
                    let cascade = shifts
                        .iter()
                        .map(|(f, t)| format!("{f} → {t}"))
                        .collect::<Vec<_>>()
                        .join("、");
                    craft_i18n::fmt(
                        &tr("已在缝位新建版本 {semver}（粘贴 {pages} 页）· 级联顺移：{shifts}"),
                        &[
                            ("semver", &semver),
                            ("pages", &pages.to_string()),
                            ("shifts", &cascade),
                        ],
                    )
                };
                // Undo registration, only with a complete
                // pre-image: the pre snapshot must cover the
                // displayed line (it is the guard image the
                // core checks the post state against).
                if !new_id.is_empty() {
                    if let (Some(pre), Some(post)) = (
                        pre,
                        local.undo_snapshot_version_line(&rendition_id),
                    ) {
                        let covers = (|| {
                            let ContentFrame::Unit(st) = self.content.stack.top()
                            else {
                                return false;
                            };
                            let rows = rendition_rows(&st.detail);
                            let Some(row) = rows
                                .iter()
                                .find(|r| r.rendition_id == rendition_id)
                            else {
                                return false;
                            };
                            display_versions(row).iter().all(|v| {
                                pre.iter().any(|sn| sn.row.id == s(v, "id"))
                            })
                        })();
                        if covers {
                            self.push_undo(
                                format!("缝位新建版本 {semver}"),
                                UndoAction::InsertedVersionAt {
                                    unit_id: unit_id.clone(),
                                    rendition_id: rendition_id.clone(),
                                    new_version_id: new_id,
                                    pre,
                                    post,
                                },
                            );
                        }
                    }
                }
                self.reload_unit_detail(&unit_id);
                self.changed(Change::Units);
            }
            Err(e) => {
                self.msg = format!("新建版本失败：{e}");
            }
        }
    }

    /// A unit's detail payload without navigating: the open
    /// frame's own copy when it shows this unit, else a fresh
    /// read through the work channel.
    pub(super) fn unit_detail_snapshot(&mut self, unit_id: &str) -> Option<Value> {
        if let ContentFrame::Unit(st) = self.content.stack.top() {
            if st.unit_id == unit_id {
                return Some(st.detail.clone());
            }
        }
        self.call_work("GET", &format!("/v1/units/{unit_id}"), None)
            .ok()
    }

}
