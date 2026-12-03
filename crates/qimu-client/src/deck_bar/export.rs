//! 导出组装：墙 / 索引 / 单元三路导出的字节生成与批量导出步进。

use crate::*;
use super::*;
use crate::local_dispatch::{EntrySetPage, UnitPagesSpec};

impl App {
    /// Display-ordered deck items for the showroom walls'
    /// effective selection (user rulings 2026-12-02: #10
    /// first, the sibling zones the same day): the wall's
    /// own display order first (sr_wall_order — zone-aware
    /// for all / plaza / inbox / groups; the library zone
    /// keeps per-group orders at its click sites by design
    /// and has no single wall order, so its selection runs
    /// in selection order), selected ids the wall no
    /// longer renders keep their selection order at the tail
    /// (the sequencing bar_view_target's wall arms use).
    pub(crate) fn wall_export_decks(&self) -> Vec<Value> {
        let targets = self.showroom.targets();
        if targets.is_empty() {
            return Vec::new();
        }
        let mut ordered: Vec<String> = Vec::new();
        for id in self.sr_wall_order() {
            if targets.contains(&id) && !ordered.contains(&id) {
                ordered.push(id);
            }
        }
        for id in &targets {
            if !ordered.contains(id) {
                ordered.push(id.clone());
            }
        }
        ordered
            .iter()
            .filter_map(|id| self.wall_export_deck_item(id))
            .collect()
    }

    /// Resolve one showroom wall selection id to the deck item
    /// the export chains consume: a real deck item when one
    /// carries the id; otherwise the merged wall's winning
    /// record is a share (inbox / groups), whose
    /// corresponding deck is its item_id — the export then
    /// addresses that deck (the local assembly misses, the
    /// server path serves it, or the file fails honestly in
    /// the batch summary).
    fn wall_export_deck_item(&self, sel_id: &str) -> Option<Value> {
        if let Some(item) = self.find_showroom_item(sel_id) {
            return Some(item);
        }
        let rec = self.sr_resolve_item(sel_id)?;
        let item_id = s(&rec, "item_id");
        if item_id.is_empty() {
            return None;
        }
        let mut item = rec;
        item["id"] = json!(item_id);
        Some(item)
    }

    /// Display-ordered index objects for the index
    /// overview's effective selection (user rulings
    /// 2026-12-02: #20 first, the #21 relationships face
    /// the same day): the overview's render order first
    /// (index_overview_display_order — the folder
    /// sections' order on #20, the filtered list order
    /// on #21), unrendered selected ids in selection
    /// order at the tail.
    pub(crate) fn wall_export_indexes(&self) -> Vec<Value> {
        let targets = match self.index.stack.top() {
            IndexFrame::Overview(ov) => ov.targets(),
            _ => return Vec::new(),
        };
        if targets.is_empty() {
            return Vec::new();
        }
        let mut ordered: Vec<String> = Vec::new();
        for id in self.index_overview_display_order() {
            if targets.contains(&id) && !ordered.contains(&id) {
                ordered.push(id);
            }
        }
        for id in &targets {
            if !ordered.contains(id) {
                ordered.push(id.clone());
            }
        }
        ordered
            .iter()
            .filter_map(|id| self.indexes.iter().find(|x| s(x, "id") == *id).cloned())
            .collect()
    }

    /// The PPTX bytes of one showroom deck, without the
    /// save dialog: export_showroom_pptx's production half
    /// (local assembly first, the server export as its
    /// fallback), for the wall batch exporter. The
    /// dialog-bearing original is unchanged.
    fn deck_pptx_bytes(&mut self, item: &Value) -> Result<Vec<u8>, String> {
        if let Some(local) = &self.local {
            match local.assemble_showroom_deck(&s(item, "id"), true) {
                Some(Ok((bytes, _))) => return Ok(bytes),
                Some(Err(e)) => {
                    eprintln!("[qimu] 本地组装稿件失败，回退服务端导出：{e}");
                }
                None => {}
            }
        }
        let v = self.call(
            "POST",
            &format!("/v1/showroom/{}/export", s(item, "id")),
            Some(json!({ "kind": "personal" })),
        )?;
        let data = v
            .get("data_base64")
            .and_then(|x| x.as_str())
            .ok_or_else(|| tr("服务端未返回导出数据").to_string())?;
        b64d(data)
    }

    /// The PDF bytes (slides form) of one showroom deck,
    /// without the save dialog: try_pdf_local's production
    /// half when the deck is local, the server's export-pdf
    /// otherwise — export_showroom_pdf's own two roads. A
    /// local TextLoss is an honest per-item failure here: a
    /// batch never raises the raster-fallback prompt
    /// mid-run.
    fn deck_pdf_bytes(&mut self, item: &Value) -> Result<Vec<u8>, String> {
        if let Some(local) = &self.local {
            match local.assemble_showroom_deck(&s(item, "id"), false) {
                Some(Ok((deck, _))) => {
                    return match local_render::export_pdf(&deck, "slides", None, true) {
                        Ok(bytes) => Ok(bytes),
                        Err(local_render::PdfFail::TextLoss { count, sample }) => {
                            Err(craft_i18n::fmt(
                                tr("{count} 个字没有覆盖字体（首个：{sample}）"),
                                &[
                                    ("count", &count.to_string()),
                                    ("sample", &sample),
                                ],
                            ))
                        }
                        Err(local_render::PdfFail::Other(e)) => Err(e),
                    };
                }
                Some(Err(e)) => {
                    eprintln!("[qimu] 本地组装稿件失败，回退服务端导出：{e}");
                }
                None => {}
            }
        }
        let v = self.call(
            "POST",
            &format!("/v1/showroom/{}/export-pdf", s(item, "id")),
            Some(json!({ "kind": "personal", "form": "slides" })),
        )?;
        let data = v
            .get("data_base64")
            .and_then(|x| x.as_str())
            .ok_or_else(|| tr("服务端未返回导出数据").to_string())?;
        b64d(data)
    }

    /// The assembled PPTX bytes of one index through the
    /// existing index export chain (export_index_file's
    /// call: the local dispatch assembles in-process for a
    /// local index), with the exported page count.
    fn index_pptx_bytes(
        &mut self,
        id: &str,
        branch: &str,
        include_notes: bool,
    ) -> Result<(Vec<u8>, i64), String> {
        let v = self.call_work(
            "POST",
            &format!("/v1/indexes/{id}/export"),
            Some(json!({
                "branch": branch,
                "kind": "personal",
                "include_notes": include_notes,
            })),
        )?;
        let data = v
            .get("data_base64")
            .and_then(|x| x.as_str())
            .ok_or_else(|| tr("服务端未返回导出数据").to_string())?;
        let bytes = b64d(data)?;
        Ok((
            bytes,
            v.get("page_count").and_then(|x| x.as_i64()).unwrap_or(0),
        ))
    }

    /// The PDF bytes of one index: its assembled deck fed
    /// to the in-process DeckCraft PDF renderer (the
    /// showroom local path's renderer — no index export-pdf
    /// route exists).
    fn index_pdf_bytes(
        &mut self,
        id: &str,
        branch: &str,
        include_notes: bool,
    ) -> Result<Vec<u8>, String> {
        let (deck, _) = self.index_pptx_bytes(id, branch, include_notes)?;
        match local_render::export_pdf(&deck, "slides", None, true) {
            Ok(bytes) => Ok(bytes),
            Err(local_render::PdfFail::TextLoss { count, sample }) => Err(craft_i18n::fmt(
                tr("{count} 个字没有覆盖字体（首个：{sample}）"),
                &[("count", &count.to_string()), ("sample", &sample)],
            )),
            Err(local_render::PdfFail::Other(e)) => Err(e),
        }
    }

    /// The content faces' export context (#30 / #31 / #105,
    /// user ruling 2026-12-02): which face's page selection
    /// the bar's export buttons would act on, in the same
    /// priority the view buttons follow — an open #105 light
    /// (Unit context) first, then the #31 unit frame, then
    /// the #30 wall's card selection. Cheap per frame: the
    /// full resolution (which may fetch a unit detail for the
    /// #105 whole-line case) runs only inside the click
    /// branches, in resolve_unit_export.
    pub(crate) fn unit_export_context(&self) -> Option<UnitExportCtx> {
        if let Some(Overlay::Light(l)) = self.overlays.last() {
            if matches!(l.ctx, LightCtx::Unit) && !l.unit_id.is_empty() {
                return Some(UnitExportCtx::Light);
            }
        }
        if self.page == Page::Content {
            match self.content.stack.top() {
                ContentFrame::Unit(st) => {
                    let has_pages = crate::content_detail::unit_wall_shown_version(
                        st,
                        &self.lang_priority_codes(),
                    )
                    .map(|v| {
                            !crate::content_detail::unit_page_targets(
                                st,
                                i(&v, "page_count").max(0) as usize,
                            )
                            .is_empty()
                        })
                        .unwrap_or(false);
                    if has_pages || crate::content_detail::resolve_unit_bar_version(st).is_some() {
                        return Some(UnitExportCtx::Unit);
                    }
                }
                ContentFrame::Wall(w) => {
                    if !w.multi.is_empty() || w.selected.is_some() {
                        return Some(UnitExportCtx::Wall);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Resolve the export spec list + file stem for the
    /// context unit_export_context named. The three faces'
    /// selection reads:
    /// - #105 (a Unit light): the host unit frame's standing
    ///   page targets when the light stands over its own
    ///   frame on the frame's shown version; else the light's
    ///   single page when it is a single-page light; else the
    ///   whole language line the language priority order
    ///   reaches first among the block's renditions (its
    ///   shown version, all pages — user ruling 2026-12-02
    ///   22:40).
    /// - #31: the page wall's effective targets
    ///   (unit_page_targets) of the shown version; with no
    ///   page picked, the bar version whole
    ///   (resolve_unit_bar_version — a picked version card
    ///   exports its version, the standing resolution).
    /// - #30: the effectively selected cards (a
    ///   multi-selection in wall display order, else the
    ///   anchor card), each contributing its shown version
    ///   whole — the first rendition's latest, the wall
    ///   card's own payload resolution (unit_latest_version's
    ///   read), concatenated in that order into one file.
    pub(crate) fn resolve_unit_export(&mut self) -> Option<(Vec<UnitPagesSpec>, String)> {
        match self.unit_export_context()? {
            UnitExportCtx::Light => self.resolve_light_export(),
            UnitExportCtx::Unit => self.resolve_unit31_export(),
            UnitExportCtx::Wall => self.resolve_wall30_export(),
        }
    }

    fn resolve_light_export(&mut self) -> Option<(Vec<UnitPagesSpec>, String)> {
        let (unit_id, single, stage_version_id) = match self.overlays.last() {
            Some(Overlay::Light(l)) => (
                l.unit_id.clone(),
                if l.pages.len() == 1 {
                    l.pages
                        .first()
                        .map(|p| (s(&p.version, "id"), s(&p.version, "rendition_id"), p.slot))
                } else {
                    None
                },
                s(&l.version, "id"),
            ),
            _ => return None,
        };
        // The host frame's standing page selection, when the
        // light stands over its own block's #31 frame and the
        // frame's shown version is the version on stage.
        if self.page == Page::Content {
            if let ContentFrame::Unit(st) = self.content.stack.top() {
                if st.unit_id == unit_id {
                    if let Some(shown) = crate::content_detail::unit_wall_shown_version(
                        st,
                        &self.lang_priority_codes(),
                    ) {
                        if s(&shown, "id") == stage_version_id {
                            let targets = crate::content_detail::unit_page_targets(
                                st,
                                i(&shown, "page_count").max(0) as usize,
                            );
                            if !targets.is_empty() {
                                let name = st
                                    .detail
                                    .get("unit")
                                    .map(|u| s(u, "name"))
                                    .unwrap_or_default();
                                return Some((
                                    vec![UnitPagesSpec {
                                        unit_id: unit_id.clone(),
                                        rendition_id: s(&shown, "rendition_id"),
                                        version_id: s(&shown, "id"),
                                        slots: Some(targets),
                                    }],
                                    name,
                                ));
                            }
                        }
                    }
                }
            }
        }
        // A single-page light is a page the user picked to
        // look at: that page alone.
        if let Some((version_id, rendition_id, slot)) = single {
            let name = self
                .unit_detail_for_export(&unit_id)
                .and_then(|d| d.get("unit").map(|u| s(u, "name")))
                .unwrap_or_default();
            return Some((
                vec![UnitPagesSpec {
                    unit_id,
                    rendition_id,
                    version_id,
                    slots: Some(vec![slot]),
                }],
                name,
            ));
        }
        // No page picked: the whole language line the
        // priority order reaches first — the line's shown
        // version (row_shown_version: the working head, else
        // the in-use version, else the latest), all pages.
        let detail = self.unit_detail_for_export(&unit_id)?;
        let rows = crate::content_detail::rendition_rows(&detail);
        let row = self.priority_line_row(&rows)?;
        let version =
            crate::content_detail::row_shown_version(row, &self.lang_priority_codes())?;
        let name = detail.get("unit").map(|u| s(u, "name")).unwrap_or_default();
        Some((
            vec![UnitPagesSpec {
                unit_id,
                rendition_id: row.rendition_id.clone(),
                version_id: s(&version, "id"),
                slots: None,
            }],
            name,
        ))
    }

    /// The unit detail payload for an export resolution: the
    /// open #31 frame's own payload when it is this unit's
    /// frame (no round-trip), else a direct read —
    /// light_bind_data's channel.
    fn unit_detail_for_export(&mut self, unit_id: &str) -> Option<Value> {
        if self.page == Page::Content {
            if let ContentFrame::Unit(st) = self.content.stack.top() {
                if st.unit_id == unit_id {
                    return Some(st.detail.clone());
                }
            }
        }
        self.call_work("GET", &format!("/v1/units/{unit_id}"), None)
            .ok()
    }

    /// The rendition row the language priority order reaches
    /// first: the earliest code of the ordered
    /// content-language list (lang_priority_codes — the
    /// unified read port of the language priority discipline)
    /// that a row carries; no row on the list falls back to
    /// the lead row, resolve_unit_bar_version's own fallback.
    fn priority_line_row<'a>(
        &self,
        rows: &'a [crate::content_detail::RendRow],
    ) -> Option<&'a crate::content_detail::RendRow> {
        for code in self.lang_priority_codes() {
            if let Some(row) = rows
                .iter()
                .find(|r| crate::content_detail::lang_code_of(&r.lang) == code)
            {
                return Some(row);
            }
        }
        rows.first()
    }

    fn resolve_unit31_export(&mut self) -> Option<(Vec<UnitPagesSpec>, String)> {
        let st = match self.content.stack.top() {
            ContentFrame::Unit(st) => st,
            _ => return None,
        };
        let name = st
            .detail
            .get("unit")
            .map(|u| s(u, "name"))
            .unwrap_or_default();
        if let Some(shown) =
            crate::content_detail::unit_wall_shown_version(st, &self.lang_priority_codes())
        {
            let targets = crate::content_detail::unit_page_targets(
                st,
                i(&shown, "page_count").max(0) as usize,
            );
            if !targets.is_empty() {
                return Some((
                    vec![UnitPagesSpec {
                        unit_id: st.unit_id.clone(),
                        rendition_id: s(&shown, "rendition_id"),
                        version_id: s(&shown, "id"),
                        slots: Some(targets),
                    }],
                    name,
                ));
            }
        }
        let (t, _non_latest) = crate::content_detail::resolve_unit_bar_version(st)?;
        Some((
            vec![UnitPagesSpec {
                unit_id: st.unit_id.clone(),
                rendition_id: t.rendition_id.clone(),
                version_id: s(&t.version, "id"),
                slots: None,
            }],
            name,
        ))
    }

    fn resolve_wall30_export(&mut self) -> Option<(Vec<UnitPagesSpec>, String)> {
        let w = match self.content.stack.top() {
            ContentFrame::Wall(w) => w,
            _ => return None,
        };
        // The effective selection in wall display order —
        // bar_view_target's wall sequencing: rendered cards
        // in display order first, unrendered selected ids in
        // selection order at the tail; a lone anchor card is
        // the selection when no multi-selection stands.
        let mut ordered: Vec<String> = Vec::new();
        if w.multi.len() > 1 {
            for (uid, _, _) in &w.card_rects {
                if w.multi.contains(uid) && !ordered.contains(uid) {
                    ordered.push(uid.clone());
                }
            }
            for uid in &w.multi {
                if !ordered.contains(uid) {
                    ordered.push(uid.clone());
                }
            }
        } else if w.multi.len() == 1 {
            ordered.push(w.multi[0].clone());
        } else if let Some(uid) = &w.selected {
            ordered.push(uid.clone());
        }
        let mut specs = Vec::new();
        let mut names = Vec::new();
        for uid in &ordered {
            // The wall card's shown version: the wall-display
            // rendition's latest (language priority — the
            // rendition the card itself shows), with its
            // rendition beside it.
            let Some(item) = self
                .units
                .iter()
                .find(|x| x.get("unit").map(|u| s(u, "id")).as_deref() == Some(uid.as_str()))
            else {
                continue;
            };
            let Some(rends) = item.get("renditions").and_then(|r| r.as_array()) else {
                continue;
            };
            let Some(rend) =
                crate::content::wall_display_rendition(&self.lang_priority_codes(), rends)
            else {
                continue;
            };
            let latest = rend.get("latest").cloned().unwrap_or(Value::Null);
            if !latest.is_object() || s(&latest, "id").is_empty() {
                continue;
            }
            let rendition_id = rend
                .get("rendition")
                .map(|r| s(r, "id"))
                .unwrap_or_default();
            names.push(item.get("unit").map(|u| s(u, "name")).unwrap_or_default());
            specs.push(UnitPagesSpec {
                unit_id: uid.clone(),
                rendition_id,
                version_id: s(&latest, "id"),
                slots: None,
            });
        }
        if specs.is_empty() {
            return None;
        }
        let stem = if specs.len() == 1 {
            names.into_iter().next().unwrap_or_default()
        } else {
            craft_i18n::fmt(tr("所选 {n} 个内容块"), &[("n", &specs.len().to_string())])
        };
        Some((specs, stem))
    }

    /// The PPTX bytes of a resolved page selection, with the
    /// exported page count: the local library assembles
    /// in-process first (assemble_unit_pages_deck — the index
    /// export's own funnel), the export-pages route is the
    /// fallback for a selection whose block is not in this
    /// library.
    fn unit_pages_pptx_bytes(&mut self, specs: &[UnitPagesSpec]) -> Result<(Vec<u8>, i64), String> {
        if let Some(local) = &self.local {
            match local.assemble_unit_pages_deck(specs) {
                Some(Ok(pair)) => return Ok(pair),
                Some(Err(e)) => {
                    eprintln!("[qimu] 本地组装选页稿件失败，回退导出通道：{e}");
                }
                None => {}
            }
        }
        let targets: Vec<Value> = specs
            .iter()
            .map(|sp| {
                json!({
                    "unit_id": sp.unit_id,
                    "rendition_id": sp.rendition_id,
                    "version_id": sp.version_id,
                    "slots": sp.slots,
                })
            })
            .collect();
        let v = self.call_work(
            "POST",
            "/v1/units/export-pages",
            Some(json!({
                "targets": targets,
                "kind": "personal",
                "include_notes": true,
            })),
        )?;
        let data = v
            .get("data_base64")
            .and_then(|x| x.as_str())
            .ok_or_else(|| tr("服务端未返回导出数据").to_string())?;
        let bytes = b64d(data)?;
        Ok((
            bytes,
            v.get("page_count").and_then(|x| x.as_i64()).unwrap_or(0),
        ))
    }

    /// The PPTX bytes of an explicit entry set (the
    /// switched language view's display pages, langswitch
    /// follow-up — user ruling 2026-12-03), with the
    /// exported page count: the local library assembles
    /// in-process first (assemble_entry_set_deck — the index
    /// export's own funnel), the export-entries route is
    /// the same assembly reached through the dispatch face.
    fn entry_set_pptx_bytes(
        &mut self,
        pages: &[EntrySetPage],
        include_notes: bool,
    ) -> Result<(Vec<u8>, i64), String> {
        if let Some(local) = &self.local {
            match local.assemble_entry_set_deck(pages, include_notes) {
                Some(Ok(pair)) => return Ok(pair),
                Some(Err(e)) => {
                    eprintln!("[qimu] 本地组装切换页集失败，回退导出通道：{e}");
                }
                None => {}
            }
        }
        let entries: Vec<Value> = pages
            .iter()
            .map(|p| {
                json!({
                    "unit_id": p.unit_id,
                    "version_id": p.version_id,
                    "page_idx": p.page_idx,
                })
            })
            .collect();
        let v = self.call_work(
            "POST",
            "/v1/units/export-entries",
            Some(json!({
                "entries": entries,
                "kind": "personal",
                "include_notes": include_notes,
            })),
        )?;
        let data = v
            .get("data_base64")
            .and_then(|x| x.as_str())
            .ok_or_else(|| tr("服务端未返回导出数据").to_string())?;
        let bytes = b64d(data)?;
        Ok((
            bytes,
            v.get("page_count").and_then(|x| x.as_i64()).unwrap_or(0),
        ))
    }

    /// 导出 PPTX for a resolved page selection (#30 / #31 /
    /// #105): export_showroom_pptx's write-point discipline
    /// (bytes first, the exportable gate on the exact bytes,
    /// then the save dialog) with the index bar flow's
    /// page-count message.
    pub(crate) fn export_unit_pages_pptx(&mut self, specs: &[UnitPagesSpec], stem: &str) {
        let (bytes, pages) = match self.unit_pages_pptx_bytes(specs) {
            Ok(pair) => pair,
            Err(e) => {
                self.msg = format!("导出失败：{e}");
                return;
            }
        };
        if let Err(e) = qimu_core::pptx::check_exportable(&bytes) {
            self.msg = format!("导出失败：{e}");
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{stem}.pptx"))
            .save_file()
        {
            self.msg = match std::fs::write(path, bytes) {
                Ok(()) => craft_i18n::fmt(
                    tr("已导出 {pages} 页（个人版）"),
                    &[("pages", &pages.to_string())],
                ),
                Err(e) => format!("导出失败：{e}"),
            };
        }
    }

    /// 导出 PDF for a resolved page selection: its assembled
    /// deck fed to the in-process renderer, the index bar PDF
    /// flow's shape — a TextLoss raises the same
    /// raster-fallback prompt (the deck bytes ride the
    /// ConfirmAction unchanged).
    pub(crate) fn export_unit_pages_pdf(&mut self, specs: &[UnitPagesSpec], stem: &str) {
        let (deck, _) = match self.unit_pages_pptx_bytes(specs) {
            Ok(pair) => pair,
            Err(e) => {
                self.msg = format!("导出 PDF 失败：{e}");
                return;
            }
        };
        match local_render::export_pdf(&deck, "slides", None, true) {
            Ok(bytes) => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(format!("{stem}.pdf"))
                    .save_file()
                {
                    self.msg = match std::fs::write(path, bytes) {
                        Ok(()) => tr("已保存").to_string(),
                        Err(e) => format!("保存 PDF 失败：{e}"),
                    };
                }
            }
            Err(local_render::PdfFail::TextLoss { count, sample }) => {
                self.overlays.push(Overlay::Confirm(ConfirmState {
                    title: tr("导出 PDF").into(),
                    body: craft_i18n::fmt(
                        tr("这份稿件有 {count} 个字没有覆盖字体（首个：{sample}），带文本层导出会让这些文字在 PDF 里丢失。改用纯图片导出可以继续：版面不变，但文字不可搜索、复制。"),
                        &[("count", &count.to_string()), ("sample", &sample)],
                    ),
                    confirm_label: tr("纯图片导出").into(),
                    danger: false,
                    action: ConfirmAction::PdfRasterFallback {
                        deck,
                        form: "slides".to_string(),
                        page: None,
                        stem: stem.to_string(),
                    },
                }));
            }
            Err(local_render::PdfFail::Other(e)) => {
                self.msg = format!("导出 PDF 失败：{e}");
            }
        }
    }

    /// 导出 PPTX for an explicit entry set (a switched
    /// index / deck detail's display pages, langswitch
    /// follow-up — user ruling 2026-12-03):
    /// export_unit_pages_pptx's write-point discipline and
    /// messages, addressed at the entry set instead of a
    /// page selection. The file stem is the detail's own
    /// name, exactly as the by-id export names it — no
    /// language suffix rides the name (the standing naming
    /// rule has none).
    pub(crate) fn export_entry_set_pptx(
        &mut self,
        pages: &[EntrySetPage],
        stem: &str,
        include_notes: bool,
    ) {
        let (bytes, pages_n) = match self.entry_set_pptx_bytes(pages, include_notes) {
            Ok(pair) => pair,
            Err(e) => {
                self.msg = format!("导出失败：{e}");
                return;
            }
        };
        if let Err(e) = qimu_core::pptx::check_exportable(&bytes) {
            self.msg = format!("导出失败：{e}");
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{stem}.pptx"))
            .save_file()
        {
            self.msg = match std::fs::write(path, bytes) {
                Ok(()) => craft_i18n::fmt(
                    tr("已导出 {pages} 页（个人版）"),
                    &[("pages", &pages_n.to_string())],
                ),
                Err(e) => format!("导出失败：{e}"),
            };
        }
    }

    /// 导出 PDF for an explicit entry set: its assembled
    /// deck fed to the in-process renderer, the unit-pages
    /// PDF flow's shape — a TextLoss raises the same
    /// raster-fallback prompt (the deck bytes ride the
    /// ConfirmAction unchanged).
    pub(crate) fn export_entry_set_pdf(
        &mut self,
        pages: &[EntrySetPage],
        stem: &str,
        include_notes: bool,
    ) {
        let (deck, _) = match self.entry_set_pptx_bytes(pages, include_notes) {
            Ok(pair) => pair,
            Err(e) => {
                self.msg = format!("导出 PDF 失败：{e}");
                return;
            }
        };
        match local_render::export_pdf(&deck, "slides", None, true) {
            Ok(bytes) => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(format!("{stem}.pdf"))
                    .save_file()
                {
                    self.msg = match std::fs::write(path, bytes) {
                        Ok(()) => tr("已保存").to_string(),
                        Err(e) => format!("保存 PDF 失败：{e}"),
                    };
                }
            }
            Err(local_render::PdfFail::TextLoss { count, sample }) => {
                self.overlays.push(Overlay::Confirm(ConfirmState {
                    title: tr("导出 PDF").into(),
                    body: craft_i18n::fmt(
                        tr("这份稿件有 {count} 个字没有覆盖字体（首个：{sample}），带文本层导出会让这些文字在 PDF 里丢失。改用纯图片导出可以继续：版面不变，但文字不可搜索、复制。"),
                        &[("count", &count.to_string()), ("sample", &sample)],
                    ),
                    confirm_label: tr("纯图片导出").into(),
                    danger: false,
                    action: ConfirmAction::PdfRasterFallback {
                        deck,
                        form: "slides".to_string(),
                        page: None,
                        stem: stem.to_string(),
                    },
                }));
            }
            Err(local_render::PdfFail::Other(e)) => {
                self.msg = format!("导出 PDF 失败：{e}");
            }
        }
    }

    /// 导出 PPTX for one index picked on the #20 overview
    /// (user ruling 2026-12-02): export_index_file's flow
    /// (save dialog, the index assembly chain, its message)
    /// addressed at an overview card — main branch, notes
    /// included, personal kind, the bar's standing export
    /// discipline. The detail page keeps export_index_file
    /// itself, untouched.
    fn export_index_bar_pptx(&mut self, id: &str, name: &str) {
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{name}.pptx"))
            .save_file()
        else {
            return;
        };
        self.msg = match self.index_pptx_bytes(id, "main", true) {
            Ok((bytes, pages)) => match std::fs::write(&path, bytes) {
                Ok(()) => craft_i18n::fmt(
                    tr("已导出 {pages} 页（个人版）"),
                    &[("pages", &pages.to_string())],
                ),
                Err(e) => format!("导出失败：{e}"),
            },
            Err(e) => format!("导出失败：{e}"),
        };
    }

    /// 导出 PDF for one index (a #20 overview card, or the
    /// open index on #20.1.1): assemble through the index
    /// chain, render in-process. A TextLoss raises the same
    /// raster-fallback prompt the deck PDF path raises —
    /// PdfRasterFallback carries raw deck bytes, so the
    /// index rides it unchanged.
    pub(crate) fn export_index_bar_pdf(&mut self, id: &str, branch: &str, include_notes: bool, name: &str) {
        let (deck, _) = match self.index_pptx_bytes(id, branch, include_notes) {
            Ok(pair) => pair,
            Err(e) => {
                self.msg = format!("导出 PDF 失败：{e}");
                return;
            }
        };
        match local_render::export_pdf(&deck, "slides", None, true) {
            Ok(bytes) => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(format!("{name}.pdf"))
                    .save_file()
                {
                    self.msg = match std::fs::write(path, bytes) {
                        Ok(()) => tr("已保存").to_string(),
                        Err(e) => format!("保存 PDF 失败：{e}"),
                    };
                }
            }
            Err(local_render::PdfFail::TextLoss { count, sample }) => {
                self.overlays.push(Overlay::Confirm(ConfirmState {
                    title: "导出 PDF".into(),
                    body: craft_i18n::fmt(
                        tr("这份索引有 {count} 个字没有覆盖字体（首个：{sample}），带文本层导出会让这些文字在 PDF 里丢失。改用纯图片导出可以继续：版面不变，但文字不可搜索、复制。"),
                        &[("count", &count.to_string()), ("sample", &sample)],
                    ),
                    confirm_label: "纯图片导出".into(),
                    danger: false,
                    action: ConfirmAction::PdfRasterFallback {
                        deck,
                        form: "slides".to_string(),
                        page: None,
                        stem: name.to_string(),
                    },
                }));
            }
            Err(local_render::PdfFail::Other(e)) => {
                self.msg = format!("导出 PDF 失败：{e}");
            }
        }
    }

    /// The wall-selection export behind the bar's two
    /// export buttons (user ruling 2026-12-02): one target
    /// runs the standing single-export flow (its own save
    /// dialog); several first pick ONE directory, then
    /// every target lands there under its own name —
    /// same-named files (already on disk, or earlier in
    /// this batch) take the dedupe suffix （2）, （3）, …
    /// the library's own reimport naming.
    pub(crate) fn wall_export(&mut self, items: Vec<WallExportItem>, kind: &'static str) {
        if self.export_batch.is_some() {
            return;
        }
        if items.len() == 1 {
            match (items.into_iter().next().unwrap(), kind) {
                (WallExportItem::Deck(item), "pptx") => self.export_showroom_pptx(&item),
                (WallExportItem::Deck(item), _) => {
                    self.export_showroom_pdf(&item, "slides", None)
                }
                (WallExportItem::Index { id, name }, "pptx") => {
                    self.export_index_bar_pptx(&id, &name)
                }
                (WallExportItem::Index { id, name }, _) => {
                    self.export_index_bar_pdf(&id, "main", true, &name)
                }
            }
            return;
        }
        let Some(dir) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        let ext = if kind == "pptx" { "pptx" } else { "pdf" };
        let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut queue: std::collections::VecDeque<(WallExportItem, std::path::PathBuf)> =
            std::collections::VecDeque::new();
        for item in items {
            let stem = sanitize_export_stem(&item.label());
            let mut file_name = format!("{stem}.{ext}");
            let mut n = 2;
            while used.contains(&file_name) || dir.join(&file_name).exists() {
                file_name = format!("{stem}（{n}）.{ext}");
                n += 1;
            }
            used.insert(file_name.clone());
            queue.push_back((item, dir.join(file_name)));
        }
        let total = queue.len();
        self.export_batch = Some(ExportBatch {
            kind,
            dir,
            queue,
            total,
            done: 0,
            failed: Vec::new(),
        });
    }

    /// One step of a running wall batch export: produce
    /// and write the next queued file, then report progress
    /// in the bar's message; the last step lands the
    /// summary (the success count, and every failure with
    /// its reason — one file's failure never stops the
    /// rest, user ruling 2026-12-02). Runs at the head of
    /// deckbar_actions, one item per frame.
    pub(crate) fn export_batch_step(&mut self) {
        let (kind, next) = match &mut self.export_batch {
            Some(batch) => (batch.kind, batch.queue.pop_front()),
            None => return,
        };
        let Some((item, dest)) = next else {
            return;
        };
        let label = item.label();
        let produced = match (&item, kind) {
            (WallExportItem::Deck(deck), "pptx") => self.deck_pptx_bytes(deck),
            (WallExportItem::Deck(deck), _) => self.deck_pdf_bytes(deck),
            (WallExportItem::Index { id, .. }, "pptx") => self
                .index_pptx_bytes(id, "main", true)
                .map(|(bytes, _)| bytes),
            (WallExportItem::Index { id, .. }, _) => self.index_pdf_bytes(id, "main", true),
        };
        let result = produced.and_then(|bytes| {
            std::fs::write(&dest, bytes).map_err(|e| format!("保存失败：{e}"))
        });
        let (done, total, finished) = {
            let batch = self.export_batch.as_mut().unwrap();
            batch.done += 1;
            if let Err(e) = result {
                batch.failed.push((label, e));
            }
            (batch.done, batch.total, batch.queue.is_empty())
        };
        if finished {
            let batch = self.export_batch.take().unwrap();
            let ok = batch.done - batch.failed.len();
            self.msg = if batch.failed.is_empty() {
                craft_i18n::fmt(
                    tr("已导出 {n} 份到「{dir}」"),
                    &[
                        ("n", &batch.total.to_string()),
                        ("dir", &batch.dir.display().to_string()),
                    ],
                )
            } else {
                let mut list = batch
                    .failed
                    .iter()
                    .take(3)
                    .map(|(label, reason)| format!("{label}：{reason}"))
                    .collect::<Vec<_>>()
                    .join("；");
                if batch.failed.len() > 3 {
                    list = format!("{list}；…");
                }
                craft_i18n::fmt(
                    tr("导出完成：成功 {ok} 份，失败 {fail} 份（{list}）"),
                    &[
                        ("ok", &ok.to_string()),
                        ("fail", &batch.failed.len().to_string()),
                        ("list", &list),
                    ],
                )
            };
        } else {
            self.msg = craft_i18n::fmt(
                tr("正在导出 {done}/{total}"),
                &[("done", &done.to_string()), ("total", &total.to_string())],
            );
        }
    }
}
