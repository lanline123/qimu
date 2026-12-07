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
        // Line I-2: the overview selection this read died
        // with the legacy wall; no deck-bar export set
        // stands on the index page any more.
        Vec::new()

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
                            !crate::unit_select::unit_page_targets(
                                st,
                                i(&v, "page_count").max(0) as usize,
                            )
                            .is_empty()
                        })
                        .unwrap_or(false);
                    if has_pages || crate::content_detail::resolve_unit_bar_version(st, &self.lang_priority_codes()).is_some() {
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
                            let targets = crate::unit_select::unit_page_targets(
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
    /// light_target_data's channel.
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
                .find(|r| crate::unit_text::lang_code_of(&r.lang) == code)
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
            let targets = crate::unit_select::unit_page_targets(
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
        let (t, _non_latest) =
            crate::content_detail::resolve_unit_bar_version(st, &self.lang_priority_codes())?;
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
            craft_i18n::fmt(tr("所选 {n} 个模块"), &[("n", &specs.len().to_string())])
        };
        Some((specs, stem))
    }



    /// 导出 PPTX for a resolved page selection (#30 / #31 /
    /// #105): the production rides a TM flight (async P3);
    /// its landing runs the write-point discipline — the
    /// exportable gate on the exact bytes, then the save
    /// dialog — with the index bar flow's page-count message
    /// (produce.rs, UnitPages).
    pub(crate) fn export_unit_pages_pptx(&mut self, specs: &[UnitPagesSpec], stem: &str) {
        if let Err(f) = self.submit_produce(
            RemoteKind::ProduceUnitPagesPptx,
            "unit-pages-pptx",
            ProduceJob::UnitPages {
                specs: specs.to_vec(),
                pdf: false,
            },
            ProduceCtx::UnitPages {
                stem: stem.to_string(),
                pdf: false,
            },
        ) {
            self.msg = format!("导出失败：{}", f.into_string());
        }
    }

    /// 导出 PDF for a resolved page selection: the
    /// production + render ride a TM flight (async P3); a
    /// TextLoss landing raises the same raster-fallback
    /// prompt (the deck bytes ride the ConfirmAction
    /// unchanged).
    pub(crate) fn export_unit_pages_pdf(&mut self, specs: &[UnitPagesSpec], stem: &str) {
        if let Err(f) = self.submit_produce(
            RemoteKind::ProduceUnitPagesPdf,
            "unit-pages-pdf",
            ProduceJob::UnitPages {
                specs: specs.to_vec(),
                pdf: true,
            },
            ProduceCtx::UnitPages {
                stem: stem.to_string(),
                pdf: true,
            },
        ) {
            self.msg = format!("导出 PDF 失败：{}", f.into_string());
        }
    }


    /// 导出 PPTX for an explicit entry set (a switched
    /// index / deck detail's display pages, langswitch
    /// follow-up — user ruling 2026-12-03):
    /// export_unit_pages_pptx's production flight and
    /// write-point discipline, addressed at the entry set
    /// instead of a page selection. The file stem is the
    /// detail's own name, exactly as the by-id export names
    /// it — no language suffix rides the name (the standing
    /// naming rule has none).
    pub(crate) fn export_entry_set_pptx(
        &mut self,
        pages: &[EntrySetPage],
        stem: &str,
        include_notes: bool,
    ) {
        if let Err(f) = self.submit_produce(
            RemoteKind::ProduceEntrySetPptx,
            "entry-set-pptx",
            ProduceJob::EntrySet {
                pages: pages.to_vec(),
                include_notes,
                pdf: false,
            },
            ProduceCtx::EntrySet {
                stem: stem.to_string(),
                pdf: false,
            },
        ) {
            self.msg = format!("导出失败：{}", f.into_string());
        }
    }

    /// 导出 PDF for an explicit entry set: the production +
    /// render ride a TM flight (async P3); a TextLoss
    /// landing raises the same raster-fallback prompt.
    pub(crate) fn export_entry_set_pdf(
        &mut self,
        pages: &[EntrySetPage],
        stem: &str,
        include_notes: bool,
    ) {
        if let Err(f) = self.submit_produce(
            RemoteKind::ProduceEntrySetPdf,
            "entry-set-pdf",
            ProduceJob::EntrySet {
                pages: pages.to_vec(),
                include_notes,
                pdf: true,
            },
            ProduceCtx::EntrySet {
                stem: stem.to_string(),
                pdf: true,
            },
        ) {
            self.msg = format!("导出 PDF 失败：{}", f.into_string());
        }
    }


    /// 导出 PPTX for one index picked on the #20 overview
    /// (user ruling 2026-12-02): export_index_file's flow
    /// (save dialog, the index assembly chain, its message)
    /// addressed at an overview card — main branch, notes
    /// included, personal kind, the bar's standing export
    /// discipline. The detail page keeps export_index_file
    /// itself. Async P3: the dialog still precedes; the
    /// production leg rides a TM flight and its landing
    /// writes the file.
    fn export_index_bar_pptx(&mut self, id: &str, name: &str) {
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{name}.pptx"))
            .save_file()
        else {
            return;
        };
        if let Err(f) = self.submit_produce(
            RemoteKind::ProduceIndexBarPptx,
            &format!("index-bar:{id}"),
            ProduceJob::IndexBytes {
                index_id: id.to_string(),
                branch: "main".to_string(),
                kind: "personal".to_string(),
                include_notes: true,
            },
            ProduceCtx::IndexBarPptx { path },
        ) {
            self.msg = format!("导出失败：{}", f.into_string());
        }
    }

    /// 导出 PDF for one index (a #20 overview card, or the
    /// open index on #20.1.1): the production + render ride
    /// a TM flight (async P3); a TextLoss landing raises
    /// the same raster-fallback prompt the deck PDF path
    /// raises — PdfRasterFallback carries raw deck bytes,
    /// so the index rides it unchanged.
    pub(crate) fn export_index_bar_pdf(&mut self, id: &str, branch: &str, include_notes: bool, name: &str) {
        if let Err(f) = self.submit_produce(
            RemoteKind::ProduceIndexPdf,
            &format!("index-pdf:{id}"),
            ProduceJob::IndexPdf {
                index_id: id.to_string(),
                branch: branch.to_string(),
                include_notes,
            },
            ProduceCtx::IndexBarPdf {
                name: name.to_string(),
            },
        ) {
            self.msg = format!("导出 PDF 失败：{}", f.into_string());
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

    /// One step of a running wall batch export: submit the
    /// next queued file's production as a TM flight (async
    /// P3); its landing writes the file and reports progress
    /// in the bar's message (`finish_batch_step` in
    /// produce.rs — the summary discipline is unchanged:
    /// one file's failure never stops the rest, user ruling
    /// 2026-12-02). Runs at the head of deckbar_actions; a
    /// step whose predecessor is still in flight waits.
    pub(crate) fn export_batch_step(&mut self) {
        if self
            .produce_ctx
            .values()
            .any(|c| matches!(c, ProduceCtx::BatchStep { .. }))
        {
            return;
        }
        let (kind, next) = match &mut self.export_batch {
            Some(batch) => (batch.kind, batch.queue.pop_front()),
            None => return,
        };
        let Some((item, dest)) = next else {
            return;
        };
        let label = item.label();
        let job = match (&item, kind) {
            (WallExportItem::Deck(deck), "pptx") => ProduceJob::DeckPptx {
                item_id: s(deck, "id"),
            },
            (WallExportItem::Deck(deck), _) => ProduceJob::DeckPdf {
                item_id: s(deck, "id"),
            },
            (WallExportItem::Index { id, .. }, "pptx") => {
                ProduceJob::IndexBytes {
                    index_id: id.clone(),
                    branch: "main".to_string(),
                    kind: "personal".to_string(),
                    include_notes: true,
                }
            }
            (WallExportItem::Index { id, .. }, _) => ProduceJob::IndexPdf {
                index_id: id.clone(),
                branch: "main".to_string(),
                include_notes: true,
            },
        };
        if let Err(f) = self.submit_produce(
            RemoteKind::ProduceBatchStep,
            "batch-step",
            job,
            ProduceCtx::BatchStep { item, dest },
        ) {
            self.finish_batch_step(label, Err(f.into_string()));
        }
    }

    /// One canonical version's deck bytes through the
    /// local material channel (line WC): the same
    /// assembly the canonical show seat feeds the hosted
    /// views — the export seats on #31, the #30 wall and
    /// the #105 canonical light spend it for the whole
    /// version they present.
    pub(crate) fn canon_version_deck_bytes(
        &self,
        version_id: &str,
    ) -> Result<Vec<u8>, String> {
        match self.local.as_ref().and_then(|l| {
            l.assemble_product_material_deck("module_version", version_id)
        }) {
            Some(Ok((bytes, _))) => Ok(bytes),
            Some(Err(e)) => Err(e),
            None => Err(tr("本地库未打开").to_string()),
        }
    }

    /// Several canonical versions concatenated into one
    /// deck (line WC): the #30 wall's multi-module export
    /// keeps the wall export's one-file caliber (the
    /// legacy wall30 path concatenated its units the same
    /// way) — each version's material deck is split to
    /// single-page packages and the sequence reassembled,
    /// the craft the share seat's page picking spends.
    pub(crate) fn canon_versions_deck_bytes(
        &self,
        version_ids: &[String],
    ) -> Result<Vec<u8>, String> {
        let mut singles: Vec<qimu_core::pptx::Package> = Vec::new();
        for version_id in version_ids {
            let bytes = self.canon_version_deck_bytes(version_id)?;
            let package = qimu_core::pptx::Package::load(&bytes)
                .map_err(|e| format!("读取演示失败：{e}"))?;
            let count = qimu_core::pptx::slides(&package)
                .map_err(|e| format!("读取演示失败：{e}"))?
                .len();
            for slot in 0..count {
                singles.push(
                    qimu_core::pptx::split_one(&package, slot)
                        .map_err(|e| format!("拆分页面失败：{e}"))?,
                );
            }
        }
        if singles.is_empty() {
            return Err(tr("没有可导出的页面").to_string());
        }
        let assembled = qimu_core::assemble::assemble(&singles)
            .map_err(|e| format!("组装演示失败：{e}"))?;
        assembled.to_bytes().map_err(|e| format!("{e}"))
    }

    /// Picked pages of one canonical version (line XT-4,
    /// the G8 subset assembly): the version's material deck
    /// split at the picked slots — the presented language
    /// group's page order — and reassembled, the
    /// canon_versions_deck_bytes craft narrowed to a slot
    /// list. Speaker notes ride the material deck's own
    /// slides, so nothing is written back. The share seat's
    /// ModulePages subject spends this (line XT-4); the
    /// #31 export seat's picked-refs branch (gap G8)
    /// spends the same helper.
    pub(crate) fn canon_version_subset_bytes(
        &self,
        version_id: &str,
        slots: &[usize],
    ) -> Result<Vec<u8>, String> {
        if slots.is_empty() {
            return Err(tr("没有可导出的页面").to_string());
        }
        let bytes = self.canon_version_deck_bytes(version_id)?;
        let package = qimu_core::pptx::Package::load(&bytes)
            .map_err(|e| format!("读取演示失败：{e}"))?;
        let count = qimu_core::pptx::slides(&package)
            .map_err(|e| format!("读取演示失败：{e}"))?
            .len();
        let mut singles = Vec::with_capacity(slots.len());
        for &slot in slots {
            if slot >= count {
                return Err(format!("无法提取第 {} 页", slot + 1));
            }
            singles.push(
                qimu_core::pptx::split_one(&package, slot)
                    .map_err(|e| format!("拆分页面失败：{e}"))?,
            );
        }
        let assembled = qimu_core::assemble::assemble(&singles)
            .map_err(|e| format!("组装演示失败：{e}"))?;
        assembled.to_bytes().map_err(|e| format!("{e}"))
    }

    /// Write already-acquired deck bytes out as a PPTX
    /// (line WC): the save dialog and write the in-process
    /// landing of the bar's PDF seat performs after its
    /// render (produce.rs) — the canonical export seats
    /// hold their bytes synchronously, so the dialog and
    /// the write are the whole flight.
    /// Returns true only when the file was actually
    /// written (line YQ: the canonical export ledger's
    /// trace keys on this — a cancelled dialog or a failed
    /// write leaves no record).
    pub(crate) fn export_canon_bytes_pptx(&mut self, bytes: &[u8], stem: &str) -> bool {
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(&format!("{stem}.pptx"))
            .add_filter("PowerPoint", &["pptx"])
            .save_file()
        else {
            return false;
        };
        match std::fs::write(&path, bytes) {
            Ok(()) => {
                self.msg = format!("{} {}", tr("已保存"), path.display());
                true
            }
            Err(e) => {
                self.msg = format!("{}：{e}", tr("保存文件失败"));
                false
            }
        }
    }

    /// Write one landed index export into the canonical
    /// export ledger (line YQ, timing line YZ): call only
    /// after the file is actually on disk — the PPTX seat
    /// after its synchronous write, the PDF landing after
    /// its write, the raster fallback after its write. A
    /// merely accepted render job or a cancelled save dialog
    /// never reaches here, so a cancelled export leaves no
    /// record.
    pub(crate) fn record_canon_export(
        &mut self,
        index_id: &str,
        kind: &str,
        stem: &str,
        byte_count: i64,
    ) {
        if let Some(body) = Self::canon_export_ledger_body(kind, stem, byte_count, true) {
            let _ = self.call_work(
                "POST",
                &format!("/v1/module-indexes/{index_id}/exports"),
                Some(body),
            );
        }
    }

    /// Line YZ: the export ledger's write gate, as a pure
    /// decision — a record exists only for a file that
    /// actually landed on disk. `landed` is true for the
    /// PPTX seat's synchronous write and for the PDF
    /// landing's write; a merely accepted PDF render job
    /// and a cancelled save dialog both pass false and
    /// write nothing.
    pub(crate) fn canon_export_ledger_body(
        kind: &str,
        stem: &str,
        byte_count: i64,
        landed: bool,
    ) -> Option<Value> {
        if !landed {
            return None;
        }
        Some(json!({
            "kind": kind,
            "file_name": format!("{stem}.{kind}"),
            "byte_count": byte_count,
        }))
    }

    /// Render already-acquired deck bytes out as a PDF
    /// (line WC): the showroom PDF seat's flight verbatim
    /// — the local render job whose landing runs the save
    /// dialog and the text-layer honesty (a text-loss
    /// report raises the raster-fallback confirm there).
    /// Returns true when the render job was accepted.
    /// The export ledger does NOT record here (line YZ):
    /// `ledger` rides the production ctx to the landing,
    /// which records only after the file is actually
    /// written — a cancelled save dialog leaves no record,
    /// the PPTX seat's caliber. A rejected job leaves no
    /// record either.
    pub(crate) fn export_canon_bytes_pdf(
        &mut self,
        bytes: Vec<u8>,
        stem: &str,
        ledger: Option<(String, i64)>,
    ) -> bool {
        match self.submit_produce(
            RemoteKind::ProduceShowroomPdf,
            &format!("canon-pdf:{stem}"),
            ProduceJob::ShowroomPdfRender {
                deck: bytes,
                form: "slides".to_string(),
                page: None,
                text_layer: true,
            },
            ProduceCtx::ShowroomPdfRender {
                stem: stem.to_string(),
                text_layer: true,
                form: "slides".to_string(),
                page: None,
                ledger,
            },
        ) {
            Ok(_) => true,
            Err(f) => {
                self.msg = format!("{}：{}", tr("导出 PDF 失败"), f.into_string());
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_ledger_records_only_a_landed_file() {
        // Line YZ: the PDF record used to be written when
        // the render job was accepted — a cancelled save
        // dialog still left a record for a file that never
        // existed. The gate is the file actually landing:
        // acceptance and cancellation write nothing.
        assert!(App::canon_export_ledger_body("pdf", "索引", 123, false).is_none());
        assert!(App::canon_export_ledger_body("pptx", "索引", 123, false).is_none());
        // A landed write records, with the landed kind,
        // file name and source byte count.
        assert_eq!(
            App::canon_export_ledger_body("pdf", "索引", 123, true).unwrap(),
            json!({ "kind": "pdf", "file_name": "索引.pdf", "byte_count": 123 })
        );
        assert_eq!(
            App::canon_export_ledger_body("pptx", "索引", 456, true).unwrap(),
            json!({ "kind": "pptx", "file_name": "索引.pptx", "byte_count": 456 })
        );
    }
}
