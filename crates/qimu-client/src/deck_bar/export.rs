//! 导出组装：墙 / 索引 / 单元三路导出的字节生成与批量导出步进。

use crate::*;
use super::*;
use crate::produce::PptxEstimateSource;
use qimu_core::store_media::{ExportImageQuality, PptxSizeEstimate};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

pub(crate) enum PptxExportTarget {
    Showroom(Value),
    WallBatch(Vec<WallExportItem>),
    Canonical {
        bytes: Arc<Vec<u8>>,
        stem: String,
        ledger: Option<(String, Value)>,
    },
    RemoteIndex { id: String, title: String, selection: Value },
    Product { id: String, title: String },
}

pub(crate) struct PptxExportDialog {
    target: PptxExportTarget,
    estimate: PptxEstimateUi,
    /// A preset, or None while the Custom field is selected.
    quality: Option<ExportImageQuality>,
    custom_ppi: String,
}

impl PptxExportDialog {
    fn effective_quality(&self) -> Option<ExportImageQuality> {
        effective_export_quality(self.quality, &self.custom_ppi)
    }
}

fn effective_export_quality(
    preset: Option<ExportImageQuality>,
    custom_ppi: &str,
) -> Option<ExportImageQuality> {
    preset.or_else(|| crate::widgets::parse_custom_ppi(custom_ppi).map(ExportImageQuality::Custom))
}

#[cfg(test)]
#[test]
fn desktop_custom_ppi_picker_never_dispatches_an_invalid_value() {
    use ExportImageQuality::Original;
    assert_eq!(
        effective_export_quality(Some(Original), "601"),
        Some(Original),
    );
    assert_eq!(effective_export_quality(None, "601"), None);
    assert_eq!(
        effective_export_quality(None, "257"),
        ExportImageQuality::custom(257),
    );
}

#[derive(Default)]
struct PptxEstimateUi {
    quality: Option<ExportImageQuality>,
    pending: Option<u64>,
    result: Option<Result<PptxSizeEstimate, String>>,
}

impl PptxEstimateUi {
    fn select_quality(&mut self, quality: Option<ExportImageQuality>) {
        if self.quality != quality {
            self.quality = quality;
            self.pending = None;
            self.result = None;
        }
    }

    fn finish(
        &mut self,
        request_id: u64,
        quality: ExportImageQuality,
        result: Result<PptxSizeEstimate, String>,
    ) {
        if self.pending == Some(request_id) && self.quality == Some(quality) {
            self.pending = None;
            self.result = Some(result);
        }
    }

    fn ui(&self, ui: &mut egui::Ui, worker_busy: bool) -> bool {
        let request = ui.horizontal(|ui| {
            let clicked = ui.add_enabled(
                !worker_busy && self.quality.is_some(),
                egui::Button::new(tr("预估导出大小")),
            ).clicked();
            if worker_busy {
                ui.spinner();
                ui.label(tr("正在计算大小…"));
            }
            clicked
        }).inner;
        match &self.result {
            Some(Ok(estimate)) => {
                let size = crate::migration::mig_fmt_bytes(estimate.estimated_bytes);
                let original = crate::migration::mig_fmt_bytes(estimate.original_bytes);
                ui.label(craft_i18n::fmt(
                    tr("预计约 {size}（原始品质约 {original}）"),
                    &[("size", &size), ("original", &original)],
                ));
                if estimate.image_quality_degraded > 0 {
                    ui.label(tr("部分图片已压缩，导出时沿用现有画质。"));
                }
            }
            Some(Err(error)) => {
                ui.label(format!("{}：{error}", tr("未能估算导出大小")));
            }
            None => {}
        }
        request
    }
}

impl PptxExportTarget {
    fn estimate_source(&self) -> PptxEstimateSource {
        match self {
            Self::Showroom(item) => PptxEstimateSource::Showroom(s(item, "id")),
            Self::WallBatch(items) => PptxEstimateSource::WallBatch(items.iter().map(|item| {
                let WallExportItem::Deck(deck) = item;
                s(deck, "id")
            }).collect()),
            Self::Canonical { bytes, .. } => PptxEstimateSource::Canonical(Arc::clone(bytes)),
            Self::RemoteIndex { id, selection, .. } => PptxEstimateSource::RemoteIndex {
                id: id.clone(),
                selection: selection.clone(),
            },
            Self::Product { id, .. } => PptxEstimateSource::Product(id.clone()),
        }
    }
}

static PPTX_ESTIMATE_ID: AtomicU64 = AtomicU64::new(1);

pub(crate) fn image_quality_notice(degraded: usize) -> String {
    if degraded == 0 {
        return String::new();
    }
    craft_i18n::fmt(tr("。其中 {n} 张图片此前已压缩，沿用现有品质，未放大。"), &[("n", &degraded.to_string())])
}

impl App {
    pub(crate) fn begin_pptx_export(&mut self, target: PptxExportTarget) {
        if self.pptx_export.is_none() {
            self.pptx_export = Some(PptxExportDialog {
                target,
                estimate: PptxEstimateUi::default(),
                quality: Some(ExportImageQuality::default()),
                custom_ppi: crate::widgets::DEFAULT_CUSTOM_PPI_TEXT.to_string(),
            });
        }
    }

    pub(crate) fn pptx_export_ui(&mut self, ctx: &egui::Context) {
        use ExportImageQuality::*;
        let Some(mut request) = self.pptx_export.take() else {
            return;
        };
        let mut start = false;
        let mut estimate = false;
        let worker_busy = self.produce_ctx.values().any(|ctx| matches!(ctx, ProduceCtx::PptxEstimate { .. }));
        if !worker_busy {
            request.estimate.pending = None;
        }
        let dialog = crate::modal_kit::show(
            ctx,
            crate::modal_kit::ModalSpec::new(
                egui::Id::new("pptx_export_image_quality"),
                tr("导出 PPTX：图片品质"),
                ChromeIcon::Export,
            )
            .width(420.0),
            |ui| {
                ui.radio_value(&mut request.quality, Some(Original), tr("原始品质"));
                ui.radio_value(&mut request.quality, Some(Ppi220), tr("高清 220 PPI"));
                ui.radio_value(&mut request.quality, Some(Ppi150), tr("标准 150 PPI"));
                ui.radio_value(&mut request.quality, Some(Ppi96), tr("小文件 96 PPI"));
                ui.radio_value(&mut request.quality, None, tr("自定义 PPI"));
                if request.quality.is_none() {
                    crate::widgets::custom_ppi_editor(ui, &mut request.custom_ppi);
                }
                ui.label(tr("原始品质使用当前页面中的图片，不恢复历史原图。其他档位按需压缩 JPEG，保留 PNG、裁剪图和组合内图片。"));
                ui.label(tr("优先复用合格的压缩副本，否则按需生成；无法安全压缩的图片保持不变。"));
                let chosen_quality = request.effective_quality();
                request.estimate.select_quality(chosen_quality);
                estimate = request.estimate.ui(ui, worker_busy);
                ui.horizontal(|ui| {
                    start = ui
                        .add_enabled(
                            request.effective_quality().is_some(),
                            egui::Button::new(tr("导出")),
                        )
                        .clicked();
                    if ui.button(tr("取消")).clicked() {
                        ui.close();
                    }
                });
            },
        );
        if let Some(quality) = start.then(|| request.effective_quality()).flatten() {
            match request.target {
                PptxExportTarget::Showroom(item) => self.save_showroom_pptx(&item, quality),
                PptxExportTarget::WallBatch(items) => self.start_wall_export(items, "pptx", quality),
                PptxExportTarget::Canonical { bytes, stem, ledger } => {
                    if let Err(e) = self.submit_produce(
                        RemoteKind::ProducePptx,
                        "canonical-pptx",
                        ProduceJob::CanonicalPptx {
                            bytes,
                            image_quality: quality,
                        },
                        ProduceCtx::PptxExport { title: stem, ledger },
                    ) {
                        self.msg = format!("{}：{}", tr("导出失败"), e.into_string());
                    }
                }
                PptxExportTarget::RemoteIndex { id, title, selection } => {
                    if let Err(e) = self.submit_produce(
                        RemoteKind::ProducePptx,
                        &format!("index-pptx:{id}"),
                        ProduceJob::RemoteIndexPptx { id, selection, image_quality: quality },
                        ProduceCtx::PptxExport { title, ledger: None },
                    ) {
                        self.msg = format!("{}：{}", tr("导出失败"), e.into_string());
                    }
                }
                PptxExportTarget::Product { id, title } => {
                    let key = format!("product-pptx:{id}");
                    if let Err(e) = self.submit_produce(
                        RemoteKind::ProducePptx,
                        &key,
                        ProduceJob::ProductPptx {
                            product_id: id,
                            image_quality: quality,
                        },
                        ProduceCtx::PptxExport { title, ledger: None },
                    ) {
                        self.msg = format!("{}：{}", tr("导出失败"), e.into_string());
                    }
                }
            }
        } else if !dialog.should_close() {
            if estimate {
                if let Some(quality) = request.effective_quality() {
                    let request_id = PPTX_ESTIMATE_ID.fetch_add(1, Ordering::Relaxed);
                    request.estimate.result = None;
                    match self.submit_produce(
                        RemoteKind::ProducePptxEstimate,
                        "pptx-estimate",
                        ProduceJob::PptxEstimate {
                            source: request.target.estimate_source(),
                            image_quality: quality,
                        },
                        ProduceCtx::PptxEstimate { request_id, quality },
                    ) {
                        Ok(()) => request.estimate.pending = Some(request_id),
                        Err(error) => request.estimate.result = Some(Err(error.into_string())),
                    }
                }
            }
            self.pptx_export = Some(request);
        }
    }

    pub(crate) fn finish_pptx_estimate(
        &mut self,
        request_id: u64,
        quality: ExportImageQuality,
        result: Result<PptxSizeEstimate, String>,
    ) {
        if let Some(open) = self.pptx_export.as_mut() {
            open.estimate.finish(request_id, quality, result);
        }
    }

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
            }
            return;
        }
        if kind == "pptx" {
            self.begin_pptx_export(PptxExportTarget::WallBatch(items));
        } else {
            self.start_wall_export(items, kind, ExportImageQuality::Original);
        }
    }

    fn start_wall_export(
        &mut self,
        items: Vec<WallExportItem>,
        kind: &'static str,
        image_quality: ExportImageQuality,
    ) {
        if self.export_batch.is_some() || items.is_empty() {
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
            image_quality,
            dir,
            queue,
            total,
            done: 0,
            degraded_files: 0,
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
        let (kind, image_quality, next) = match &mut self.export_batch {
            Some(batch) => (batch.kind, batch.image_quality, batch.queue.pop_front()),
            None => return,
        };
        let Some((item, dest)) = next else {
            return;
        };
        let label = item.label();
        let job = match (&item, kind) {
            (WallExportItem::Deck(deck), "pptx") => ProduceJob::DeckPptx {
                item_id: s(deck, "id"),
                image_quality,
            },
            (WallExportItem::Deck(deck), _) => ProduceJob::DeckPdf {
                item_id: s(deck, "id"),
            },
        };
        if let Err(f) = self.submit_produce(
            RemoteKind::ProduceBatchStep,
            "batch-step",
            job,
            ProduceCtx::BatchStep { item, dest },
        ) {
            self.finish_batch_step(label, Err(f.into_string()), false);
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
        canon_version_bytes(
            self.local.as_deref(),
            version_id,
            tr("本地库未打开").to_string(),
        )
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
        versions_deck_bytes(
            version_ids,
            tr("没有可导出的页面").to_string(),
            |version_id| self.canon_version_deck_bytes(version_id),
        )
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
        version_subset_bytes(
            version_id,
            slots,
            tr("没有可导出的页面").to_string(),
            |version_id| self.canon_version_deck_bytes(version_id),
        )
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
    pub(crate) fn export_canon_bytes_pptx(&mut self, bytes: Vec<u8>, stem: &str) {
        self.begin_pptx_export(PptxExportTarget::Canonical {
            bytes: bytes.into(),
            stem: stem.to_owned(),
            ledger: None,
        });
    }

    pub(crate) fn save_canon_pptx_with_ledger(
        &mut self,
        bytes: &[u8],
        stem: &str,
        ledger: Option<(String, Value)>,
    ) -> bool {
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
                if let Some((id, snapshot)) = ledger {
                    if let Err(e) = self.record_canon_export(&id, "pptx", &path, bytes.len() as i64, snapshot) {
                        self.msg.push_str(&format!("，但未能写入导出记录：{e}"));
                    }
                }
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
        path: &std::path::Path,
        byte_count: i64,
        snapshot: Value,
    ) -> Result<(), String> {
        let file_name = path.file_name().unwrap_or_default().to_string_lossy();
        let mut body = Self::canon_export_ledger_body(kind, "", byte_count, true)
            .ok_or_else(|| "未保存导出文件".to_string())?;
        body["file_name"] = json!(file_name);
        body["snapshot"] = snapshot;
        self.call_work(
            "POST",
            &format!("/v1/module-indexes/{index_id}/exports"),
            Some(body),
        ).map(|_| ())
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
        ledger: Option<(String, Value)>,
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

#[cfg(test)]
mod size_preview_tests {
    use super::*;

    fn preview() -> Result<PptxSizeEstimate, String> {
        Ok(PptxSizeEstimate { original_bytes: 6000, estimated_bytes: 3000, image_quality_degraded: 0 })
    }

    #[test]
    fn size_estimate_drops_old_quality_and_old_request() {
        let mut ui = PptxEstimateUi::default();
        ui.select_quality(Some(ExportImageQuality::Original));
        ui.pending = Some(1);
        ui.select_quality(Some(ExportImageQuality::Ppi96));
        ui.select_quality(Some(ExportImageQuality::Original));
        ui.pending = Some(2);
        ui.finish(1, ExportImageQuality::Original, preview());
        assert_eq!(ui.pending, Some(2));
        assert!(ui.result.is_none());
        ui.finish(2, ExportImageQuality::Original, preview());
        assert_eq!(ui.pending, None);
        assert_eq!(ui.result.unwrap().unwrap().estimated_bytes, 3000);
    }
}
