//! Async P3: byte-production pipelines （导出 / 分享领取）.
//!
//! Every production the export and share families run is a
//! two-half flow: produce the bytes (local assembly through
//! the LocalStore, an in-process PDF render, and/or remote
//! legs — server export, index export, fragment fetches), then
//! a UI-side finish (the exportable gate, the save dialog, the
//! file write, the dialog state). The production half now runs
//! as ONE TM flight per user gesture (`exec_produce` on the
//! worker, the sync producers' bodies ported leg for leg);
//! the finish half runs in `on_produce_landed` with the sync
//! seats' wording verbatim. Producer failures ride the report
//! as the very error strings the sync producers returned
//! (`CallFail::into_string` of a worker leg is the established
//! equivalence), so every 导出失败：{e} seat reads identically.

use super::*;
use qimu_core::store_media::{ExportImageQuality, PptxSizeEstimate};

mod pptx_estimate;
pub(crate) use pptx_estimate::PptxEstimateSource;
pub(crate) use crate::local_store::ExportBytesOrigin;

/// Empty language means no requested language (the
/// local leg filters "" to None): the server legs
/// omit the field entirely instead of sending
/// `"language": ""`, so both legs resolve the
/// same default language (fix-forward 310cc53b C-D4).
pub(crate) fn insert_language(body: &mut Value, language: &str) {
    if !language.is_empty() {
        body["language"] = json!(language);
    }
}

/// Same omission for a selection object built
/// elsewhere: drop an empty-string language key
/// before the object goes on the wire.
pub(crate) fn scrub_empty_language(body: &mut Value) {
    if body.get("language").and_then(Value::as_str) == Some("") {
        if let Some(object) = body.as_object_mut() {
            object.remove("language");
        }
    }
}

/// One production job (the worker's orders). The variants are
/// the sync producers, ported.
pub(super) enum ProduceJob {
    /// deck_pptx_bytes: local assembly, else the server
    /// export (the batch deck step + the share Item road).
    DeckPptx { keep_layouts: bool, item_id: String, image_quality: ExportImageQuality },
    /// deck_pdf_bytes: local assembly + in-process render,
    /// else the server export-pdf (slides form; a local
    /// TextLoss is a per-item error string, the batch
    /// discipline).
    DeckPdf { item_id: String },
    /// Apply image quality to a canonical module, index, or assembly
    /// snapshot off the UI thread, then land through the PPTX save gate.
    RemoteIndexPptx { keep_layouts: bool, id: String, selection: Value, image_quality: ExportImageQuality },
    /// One organization module version through the server
    /// quality leg (the version is not local-held, or its
    /// bytes are organization bytes).
    RemoteVersionPptx {
        keep_layouts: bool,
        version_id: String,
        language: Option<String>,
        image_quality: ExportImageQuality,
    },
    CanonicalPptx {
        keep_layouts: bool,
        bytes: std::sync::Arc<Vec<u8>>,
        image_quality: ExportImageQuality,
        /// Provenance of the captured bytes: organization bytes
        /// never register derivatives into the local library.
        origin: ExportBytesOrigin,
    },
    PptxEstimate {
        keep_layouts: bool,
        source: PptxEstimateSource,
        image_quality: ExportImageQuality,
        /// Cancellation generation captured at submit; closing
        /// the dialog or changing tier bumps it (see
        /// `App::cancel_pptx_estimate`).
        cancel_token: u64,
    },
    /// export_showroom_pdf's server arm alone.
    ShowroomPdfServer {
        item_id: String,
        form: String,
        page: Option<usize>,
    },
    /// try_pdf_local's render stage: the deck was assembled
    /// at the entrance (the page-range verdict is the
    /// entrance's too); the render runs here.
    ShowroomPdfRender {
        deck: Vec<u8>,
        form: String,
        page: Option<usize>,
        text_layer: bool,
    },
    /// The share family's acquisition (the link form and the
    /// external-open doors share it): the acquirers ported
    /// leg for leg. With `upload`, a named session also posts
    /// the link-share on the worker (the sync seat's order:
    /// acquire → write artifact → upload; the artifact write
    /// itself is the fill-in's, before it reads the upload
    /// verdict — the link fields settle there).
    ShareAcquire {
        subject: crate::share_dialogs::ShareSubject,
        upload: bool,
        named: bool,
        title: String,
        /// Link-share options (share architecture,
        /// 2026-12-15): lifetime days (0 = never), the
        /// optional acquisition password, the note, and
        /// the source identity the server package
        /// follows to the latest (empty = no source).
        valid_days: i64,
        password: String,
        note: String,
        source_kind: String,
        source_id: String,
    },
    /// claim_link_and_import's remote half: the claim POST +
    /// the artifact write in the share cache; the import
    /// itself is the fill-in's.
    LinkClaim { token: String, password: String },
    /// Claim a share's server snapshot package
    /// (share architecture, 2026-12-15): the snapshot
    /// POST + artifact write, landed through the
    /// import pipeline like a link claim.
    ShareSnapshotClaim { share_id: String },
    /// Link-share auto-update claim (tail D): the
    /// saved copy's new package, claimed by identity
    /// through the notification's ref — no link, no
    /// password. `updated:false` lands as a silent
    /// no-op report.
    LinkUpdateClaim { ref_id: String },
    /// The canonical presentation landing (line VZ, VG
    /// items 11/12): the member-side fetch GET for one
    /// organization presentation, the wire decode, core's
    /// single-transaction landing into the local library,
    /// and the local showroom item minted over the landed
    /// index under `title` — the source is read, never
    /// written. Serves both the detail face's 落地 seat
    /// (title = the source's) and its 复制 seat for an
    /// organization deck (title carries the 副本 suffix:
    /// for a deck this library does not hold, the landing
    /// IS the copy).
    CanonLand { item_id: String, title: String },
}

/// What a landed production feeds: the waiting entrance's
/// finish, with everything it needs carried home.
pub(super) enum ProduceCtx {
    PptxExport { title: String, ledger: Option<(String, Value)> },
    PptxEstimate { request_id: u64, quality: ExportImageQuality },
    ShowroomPdfServer { stem: String },
    ShowroomPdfRender {
        stem: String,
        text_layer: bool,
        form: String,
        page: Option<usize>,
        /// The export ledger's carry (line YZ): (index_id,
        /// version snapshot) for a canonical index export
        /// — recorded at the landing, only after the file is
        /// actually written. None for every other seat.
        ledger: Option<(String, Value)>,
    },
    BatchStep {
        item: crate::deck_bar::WallExportItem,
        dest: std::path::PathBuf,
    },
    ShareLink {
        state: Box<crate::share_dialogs::ShareDialogState>,
    },
    LinkClaim {
        state: Box<crate::share_dialogs::ShareCodeState>,
        /// true = the 打开分享链接 branch, false = 保存分享链接
        /// (their success lines differ; everything else is
        /// shared).
        open: bool,
    },
    SnapshotClaim {
        title: String,
    },
    /// Link auto-update landing (tail D).
    LinkUpdate,
    /// The CanonLand production's finish: `copy` selects the
    /// wording （落地 / 复制）; the landed deck itself already
    /// stands in the local library when this runs — the
    /// finish only speaks and refreshes.
    CanonLand {
        title: String,
        copy: bool,
        /// Library folder the landed deck files into (the
        /// paste seam's folder); None = unfiled, the
        /// standing landing.
        folder: Option<String>,
        /// The paste seam's seat (tail line B): an
        /// organization copy pasted at a seam seats when
        /// it lands, through reorder's batch record.
        seat: Option<crate::reorder::CanonLandSeat>,
    },
    ExtOpen { door: ExtDoor },
}

/// The external-open doors (their app-presence gates run at
/// the entrance; the launch runs at the landing).
#[derive(Clone, Copy, PartialEq)]
pub(super) enum ExtDoor {
    PowerPoint,
    Wps,
    DeckCraft,
}

/// Estimate cancellation generation. The dialog captures the
/// current token when it submits an estimate and bumps the
/// generation when it closes or the tier changes, so a queued
/// or between-legs estimate stops instead of occupying the
/// produce queue behind the export that follows it. A single
/// blocking encode already running cannot be interrupted from
/// here; its result is discarded and never cached.
static PPTX_ESTIMATE_GENERATION: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1);

pub(super) fn pptx_estimate_cancelled(token: u64) -> bool {
    PPTX_ESTIMATE_GENERATION.load(std::sync::atomic::Ordering::Relaxed) != token
}

pub(super) const PPTX_ESTIMATE_CANCELLED: &str = "预估已取消";

/// One estimated final deck held for the immediately following
/// export. The key is the target snapshot plus tier: captured
/// bytes identity for canonical targets (the source Arc is
/// held, so its address cannot be recycled under a live key),
/// item plus library change stamp for local showroom decks.
/// Any content change moves the stamp or the captured bytes
/// and the entry simply misses.
pub(super) enum EstimateCacheKey {
    Canonical {
        source: std::sync::Arc<Vec<u8>>,
        keep_layouts: bool,
        quality: ExportImageQuality,
    },
    Showroom {
        item_id: String,
        language: String,
        keep_layouts: bool,
        quality: ExportImageQuality,
        stamp: (u64, i64),
    },
}

pub(super) struct CachedEstimateDeck {
    pub(super) key: EstimateCacheKey,
    pub(super) bytes: Vec<u8>,
    pub(super) pages: i64,
    pub(super) degraded: usize,
    pub(super) safety_kept_reasons: Vec<(String, usize)>,
    stored: std::time::Instant,
}

impl CachedEstimateDeck {
    pub(super) fn new(
        key: EstimateCacheKey,
        bytes: Vec<u8>,
        pages: i64,
        degraded: usize,
        safety_kept_reasons: Vec<(String, usize)>,
    ) -> Self {
        Self {
            key,
            bytes,
            pages,
            degraded,
            safety_kept_reasons,
            stored: std::time::Instant::now(),
        }
    }
}

/// At most one estimate's worth of decks (a wall batch stores
/// one entry per local item), capped so a huge estimate cannot
/// pin unbounded memory while the dialog sits open.
static PPTX_ESTIMATE_CACHE: std::sync::Mutex<Vec<CachedEstimateDeck>> =
    std::sync::Mutex::new(Vec::new());
const PPTX_ESTIMATE_CACHE_CAP_BYTES: usize = 256 * 1024 * 1024;
const PPTX_ESTIMATE_CACHE_TTL: std::time::Duration =
    std::time::Duration::from_secs(600);

pub(super) fn store_estimate_cache(entries: Vec<CachedEstimateDeck>) {
    let total: usize = entries.iter().map(|entry| entry.bytes.len()).sum();
    let mut cache = PPTX_ESTIMATE_CACHE.lock().unwrap();
    *cache = if total <= PPTX_ESTIMATE_CACHE_CAP_BYTES {
        entries
    } else {
        Vec::new()
    };
}

pub(super) fn clear_estimate_cache() {
    PPTX_ESTIMATE_CACHE.lock().unwrap().clear();
}

fn take_estimate_cache(
    matches: impl Fn(&EstimateCacheKey) -> bool,
) -> Option<CachedEstimateDeck> {
    let mut cache = PPTX_ESTIMATE_CACHE.lock().unwrap();
    let position = cache.iter().position(|entry| {
        entry.stored.elapsed() <= PPTX_ESTIMATE_CACHE_TTL && matches(&entry.key)
    })?;
    Some(cache.remove(position))
}

/// Only transform the delivery copy, before the image plan and size estimate.
fn prepare_layouts(bytes: &[u8], keep_layouts: bool) -> Result<Option<Vec<u8>>, String> {
    if keep_layouts { return Ok(None); }
    let mut pkg = qimu_core::pptx::Package::load(bytes)?;
    if qimu_core::manifest::transform_delivery(
        &mut pkg, qimu_core::assemble::prune_unused_layouts,
    )? == 0 {
        return Ok(None);
    }
    let deck = pkg.to_delivery_bytes()?;
    qimu_core::pptx::check_exportable(&deck)?;
    Ok(Some(deck))
}

fn take_cached_canonical(
    keep_layouts: bool,
    source: &std::sync::Arc<Vec<u8>>,
    quality: ExportImageQuality,
) -> Option<CachedEstimateDeck> {
    take_estimate_cache(|key| match key {
        EstimateCacheKey::Canonical {
            source: cached,
            keep_layouts: cached_layouts,
            quality: cached_quality,
        } => *cached_layouts == keep_layouts && *cached_quality == quality && std::sync::Arc::ptr_eq(cached, source),
        EstimateCacheKey::Showroom { .. } => false,
    })
}

fn take_cached_showroom(
    keep_layouts: bool,
    language: &str,
    item_id: &str,
    quality: ExportImageQuality,
    stamp: (u64, i64),
) -> Option<CachedEstimateDeck> {
    take_estimate_cache(|key| match key {
        EstimateCacheKey::Showroom {
            item_id: cached_id,
            language: cached_language,
            keep_layouts: cached_layouts,
            quality: cached_quality,
            stamp: cached_stamp,
        } => *cached_layouts == keep_layouts && cached_language == language && cached_id == item_id && *cached_quality == quality && *cached_stamp == stamp,
        EstimateCacheKey::Canonical { .. } => false,
    })
}

/// A render verdict inside a production report.
fn render_report(deck: &[u8], form: &str, page: Option<usize>, text_layer: bool) -> Value {
    match local_render::export_pdf(deck, form, page, text_layer) {
        Ok(bytes) => json!({ "render": "ok", "bytes_b64": b64e(&bytes) }),
        Err(local_render::PdfFail::TextLoss { count, sample }) => json!({
            "render": "text_loss",
            "count": count,
            "sample": sample,
            "deck_b64": b64e(deck),
        }),
        Err(local_render::PdfFail::Other(e)) => json!({ "error": e }),
    }
}

/// The TextLoss error string the batch/index producers build
/// (their sync template, verbatim).
fn text_loss_error(count: usize, sample: &str) -> String {
    craft_i18n::fmt(
        tr("{count} 个字没有覆盖字体（首个：{sample}）"),
        &[("count", &count.to_string()), ("sample", sample)],
    )
}

impl App {
    /// Submit one production flight and park its finish.
    /// The refusal/gate verdict returns as the CallFail so
    /// each entrance surfaces it through its own wording.
    pub(super) fn submit_produce(
        &mut self,
        kind: RemoteKind,
        res_key: &str,
        job: ProduceJob,
        ctx: ProduceCtx,
    ) -> Result<(), CallFail> {
        match self.remote_submit_produce(kind, res_key, job) {
            SubmitResult::Flight(tok) => {
                self.produce_ctx.insert(tok, ctx);
                Ok(())
            }
            SubmitResult::Refused(f) | SubmitResult::Gated(f) => Err(f),
        }
    }

    /// The cancellation token a new estimate submission
    /// captures. The export dialog reads it at submit time.
    pub(crate) fn pptx_estimate_cancel_token(&self) -> u64 {
        PPTX_ESTIMATE_GENERATION.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Cancel any outstanding estimate: the dialog calls this
    /// when it closes and when the tier changes. Queued and
    /// between-legs estimates stop; a blocking encode already
    /// running finishes into the void (result discarded, cache
    /// cleared) instead of feeding a later export.
    pub(crate) fn cancel_pptx_estimate(&mut self, _request_id: u64) {
        PPTX_ESTIMATE_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        clear_estimate_cache();
    }

    /// Whether a single-object export production is
    /// currently in flight, per kind — (pdf, pptx). The
    /// export seats parked in `produce_ctx` are the
    /// flight's whole lifetime (inserted at submit,
    /// removed at landing), the same seat
    /// `export_batch_step` reads for its BatchStep.
    /// BatchStep belongs to the batch gate, and the
    /// share / ext-open seats are not exports: neither
    /// counts here. The deck bar's export pair reads
    /// this to grey out while a single export flies
    /// (interact audit D1) — the batch pair's discipline,
    /// extended to the single-object entrances.
    pub(super) fn single_export_in_flight(&self) -> (bool, bool) {
        let mut pdf = false;
        let mut pptx = false;
        for ctx in self.produce_ctx.values() {
            match ctx {
                ProduceCtx::ShowroomPdfServer { .. }
                | ProduceCtx::ShowroomPdfRender { .. } => pdf = true,
                ProduceCtx::PptxExport { .. } => pptx = true,
                _ => {}
            }
        }
        (pdf, pptx)
    }

    /// The production landing: run the waiting entrance's
    /// finish with the produced report (or the flight's
    /// failure, rendered into the report's error seat).
    pub(super) fn on_produce_landed(
        &mut self,
        kind: RemoteKind,
        outcome: Result<Value, CallFail>,
        ctx: Option<ProduceCtx>,
    ) {
        let Some(ctx) = ctx else { return };
        let report = match outcome {
            Ok(r) => r,
            Err(f) => json!({ "error": f.into_string() }),
        };
        let err = report
            .get("error")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let bytes = report
            .get("bytes_b64")
            .and_then(|v| v.as_str())
            .and_then(|d| b64d(d).ok());
        match ctx {
            ProduceCtx::PptxEstimate { request_id, quality } => {
                let result = match err {
                    Some(error) => Err(error),
                    None => serde_json::from_value::<PptxSizeEstimate>(report["estimate"].clone())
                        .map_err(|_| tr("未能估算导出大小").to_string()),
                };
                self.finish_pptx_estimate(request_id, quality, result);
            }
            ProduceCtx::PptxExport { title, ledger } => {
                if let Some(e) = err {
                    self.msg = format!("导出失败：{e}");
                    return;
                }
                let Some(bytes) = bytes else {
                    self.msg = "导出失败：服务端未返回导出数据，请重试".into();
                    return;
                };
                if let Err(e) = qimu_core::pptx::check_exportable(&bytes) {
                    self.msg = format!("导出失败：{e}");
                    return;
                }
                let ledger = ledger
                    .or_else(|| {
                        let id = report["exported_index"].as_str()?;
                        Some((id.to_string(), report["snapshot"].clone()))
                    })
                    .map(|(id, mut snapshot)| {
                        // The ledger records the tier and the
                        // degraded image count beside the version
                        // snapshot, so a saved file's quality is
                        // readable from its export record.
                        if let Some(object) = snapshot.as_object_mut() {
                            if let Some(quality) = report.get("image_quality") {
                                object.insert("image_quality".into(), quality.clone());
                            }
                            object.insert(
                                "image_quality_degraded".into(),
                                json!(image_quality_degraded(&report)),
                            );
                        }
                        (id, snapshot)
                    });
                if self.save_canon_pptx_with_ledger(&bytes, &title, ledger) {
                    let notice = crate::deck_bar::image_quality_notice_full(
                        image_quality_degraded(&report),
                        &safety_kept_reasons(&report),
                    );
                    self.msg.push_str(&notice);
                }
            }
            ProduceCtx::ShowroomPdfServer { stem } => {
                if let Some(e) = err {
                    self.msg = format!("导出 PDF 失败：{e}");
                    return;
                }
                let Some(bytes) = bytes else {
                    self.msg = "导出 PDF 失败：服务端未返回导出数据，请重试".into();
                    return;
                };
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(format!("{stem}.pdf"))
                    .save_file()
                {
                    self.msg = match craft_atomic::atomic_write(std::path::Path::new(&path), &bytes) {
                        Ok(()) => {
                            self.export_saved(&path);
                            format!("已保存{}", crate::deck_bar::pdf_quality_notice(image_quality_degraded(&report)))
                        }
                        Err(e) => format!("保存失败：{e}"),
                    };
                }
            }
            ProduceCtx::ShowroomPdfRender {
                stem,
                text_layer,
                form,
                page,
                ledger,
            } => {
                self.finish_showroom_pdf_render(&report, &stem, text_layer, &form, page, ledger);
            }
            ProduceCtx::BatchStep { item, dest } => {
                let label = item.label();
                let result = match (err, bytes) {
                    (Some(e), _) => Err(e),
                    (None, Some(bytes)) => {
                        // The landing gate (PPTX exits audit):
                        // the batch step is the last line for
                        // every item in the batch — the deck
                        // road's local assembly carries no gate
                        // of its own, so a deck the single-item
                        // export refuses twice was written here
                        // unverified. PPTX bytes pass the
                        // export gate before they touch disk;
                        // PDF bytes are the renderer's product,
                        // not a package.
                        let gated = if dest.extension().and_then(|x| x.to_str()) == Some("pptx") {
                            qimu_core::pptx::check_exportable(&bytes).map(|()| bytes)
                        } else {
                            Ok(bytes)
                        };
                        match gated {
                            Ok(bytes) => craft_atomic::atomic_write(std::path::Path::new(&dest), &bytes)
                                .map_err(|e| format!("保存失败：{e}")),
                            Err(e) => Err(e),
                        }
                    }
                    (None, None) => Err(tr("服务端未返回导出数据").to_string()),
                };
                self.finish_batch_step(
                    label,
                    result,
                    image_quality_degraded(&report),
                    safety_kept_reasons(&report),
                );
            }
            ProduceCtx::ShareLink { state } => {
                self.finish_share_link(*state, &report);
            }
            ProduceCtx::LinkClaim { state, open } => {
                self.finish_link_claim(*state, open, &report);
            }
            ProduceCtx::SnapshotClaim { title } => {
                self.finish_snapshot_claim(&title, &report);
            }
            ProduceCtx::LinkUpdate => {
                self.finish_link_update(&report);
            }
            ProduceCtx::ExtOpen { door } => {
                self.finish_ext_open(door, &report);
            }
            ProduceCtx::CanonLand {
                title,
                copy,
                folder,
                seat,
            } => {
                // The landing already committed in the
                // worker (or failed there): the finish only
                // speaks and refreshes the local faces.
                if let Some(e) = err {
                    if let Some(seat) = &seat {
                        self.canon_land_seat_record(seat, None);
                    }
                    self.msg = if copy {
                        format!("复制失败：{e}")
                    } else {
                        format!("落地失败：{e}")
                    };
                    return;
                }
                if let Some(folder) = &folder {
                    let landed_id = s(&report, "item_id");
                    if !landed_id.is_empty() {
                        self.set_library_item_folder(&landed_id, folder);
                    }
                }
                self.refresh_local();
                if let Some(seat) = &seat {
                    let landed_id = s(&report, "item_id");
                    self.canon_land_seat_record(
                        seat,
                        (!landed_id.is_empty()).then_some(landed_id),
                    );
                }
                self.changed(Change::ShowroomLive);
                self.msg = if copy {
                    format!(
                        "已复制为新演示「{title}」，在演示厅「我的」· 本地演示"
                    )
                } else {
                    format!(
                        "已落地到本地库「{title}」，在演示厅「我的」· 本地演示"
                    )
                };
            }
        }
        let _ = kind;
    }

    /// try_pdf_local's render finish (its sync seats,
    /// verbatim): Ok → the dialog + write （已保存， or the
    /// pure-image note when the render ran without a text
    /// layer); TextLoss with a text layer → the
    /// raster-fallback Confirm carrying the deck, the form
    /// and the page unchanged; TextLoss without → the
    /// spent-escape failure line; Other rides `error` and
    /// was already surfaced by the caller arm's seat.
    fn finish_showroom_pdf_render(
        &mut self,
        report: &Value,
        stem: &str,
        text_layer: bool,
        form: &str,
        page: Option<usize>,
        ledger: Option<(String, Value)>,
    ) {
        // Q8：错误座位先读——此前 render 缺失时落进
        // `_ => {}`，导出失败被静默吞掉。
        if let Some(e) = report.get("error").and_then(|v| v.as_str()) {
            self.msg = format!("导出 PDF 失败：{e}");
            return;
        }
        match report.get("render").and_then(|v| v.as_str()) {
            Some("ok") => {
                let Some(bytes) = report
                    .get("bytes_b64")
                    .and_then(|v| v.as_str())
                    .and_then(|d| b64d(d).ok())
                else {
                    self.msg = "导出 PDF 失败：未返回 PDF 数据，请重试".into();
                    return;
                };
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(format!("{stem}.pdf"))
                    .save_file()
                {
                    self.msg = match craft_atomic::atomic_write(std::path::Path::new(&path), &bytes) {
                        Ok(()) => {
                            self.export_saved(&path);
                            // Line YZ: the export ledger
                            // records only now — the file is
                            // actually on disk (a cancelled
                            // dialog leaves no record, the
                            // PPTX seat's caliber).
                            if let Some((index_id, snapshot)) = ledger {
                                if let Err(e) = self.record_canon_export(
                                    &index_id, "pdf", &path, bytes.len() as i64, snapshot,
                                ) {
                                    self.msg = format!("文件已保存，但未能写入导出记录：{e}");
                                    return;
                                }
                            }
                            if text_layer {
                                format!(
                                    "已保存{}",
                                    crate::deck_bar::pdf_quality_notice(0)
                                )
                            } else {
                                format!(
                                    "已保存（纯图片版：文字不可搜索、复制）{}",
                                    crate::deck_bar::pdf_quality_notice(0)
                                )
                            }
                        }
                        Err(e) => format!("保存 PDF 失败：{e}"),
                    };
                }
            }
            Some("text_loss") => {
                let count = i(report, "count");
                let sample = s(report, "sample");
                if text_layer {
                    let deck = report
                        .get("deck_b64")
                        .and_then(|v| v.as_str())
                        .and_then(|d| b64d(d).ok())
                        .unwrap_or_default();
                    self.overlays.push(Overlay::Confirm(ConfirmState {
                        title: "导出 PDF".into(),
                        body: format!(
                            "这份稿件有 {count} 个字没有覆盖字体（首个：{sample}），带文本层导出会让这些文字在 PDF 里丢失。改用纯图片导出可以继续：版面不变，但文字不可搜索、复制。"
                        ),
                        confirm_label: "纯图片导出".into(),
                        danger: false,
                        action: ConfirmAction::PdfRasterFallback {
                            deck,
                            form: form.to_string(),
                            page,
                            stem: stem.to_string(),
                            ledger,
                        },
                    }));
                } else {
                    self.msg = format!(
                        "导出 PDF 失败：{count} 个字没有覆盖字体（首个：{sample}），纯图片导出也保留不了这些文字，已取消导出"
                    );
                }
            }
            _ => {
                self.msg = "导出 PDF 失败：渲染未返回结果，请重试".into();
            }
        }
    }

    /// The wall batch's per-step bookkeeping (the sync
    /// export_batch_step tail, verbatim): one file's failure
    /// never stops the rest; the last step lands the summary.
    pub(super) fn finish_batch_step(
        &mut self,
        label: String,
        result: Result<(), String>,
        degraded_images: usize,
        safety_kept_reasons: Vec<(String, usize)>,
    ) {
        let (done, total, finished) = {
            let Some(batch) = self.export_batch.as_mut() else {
                return;
            };
            batch.done += 1;
            if let Err(e) = result {
                batch.failed.push((label, e));
            } else {
                // Degraded is counted in images everywhere
                // (single, estimate, batch).
                batch.degraded_images += degraded_images;
                for (reason, count) in safety_kept_reasons {
                    if let Some(row) = batch
                        .safety_kept_reasons
                        .iter_mut()
                        .find(|(existing, _)| *existing == reason)
                    {
                        row.1 += count;
                    } else {
                        batch.safety_kept_reasons.push((reason, count));
                    }
                }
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
            self.msg.push_str(&crate::deck_bar::image_quality_notice_full(
                batch.degraded_images,
                &batch.safety_kept_reasons,
            ));
        } else {
            self.msg = craft_i18n::fmt(
                tr("正在导出 {done}/{total}"),
                &[("done", &done.to_string()), ("total", &total.to_string())],
            );
        }
    }
}

/// The production worker body (TM): the sync producers,
/// ported leg for leg. Local assembly reads `snap.local`
/// (the very LocalStore the sync seats read); remote legs go
/// through the reqwest engine (Rest) or the Work channel
/// (exec_work_once — the local dispatch / REST fallback seat,
/// whose error strings are the sync call_work strings).
/// 大文件分片通路（旧尾 T5）：响应带 transfer 描述符时
/// 逐片下载（断点续传/逐片校验/进度取消在 transfer 服务
/// 内），把字节填回 data_base64 座，下游既有处理不变；
/// 无描述符（小包/旧服务器）原样返回。
async fn materialize_transfer_response(
    snap: &RouteSnap,
    response: &mut Value,
    label: &str,
) -> Result<(), String> {
    let Some(desc) = response
        .get("transfer")
        .filter(|v| v.is_object())
        .cloned()
    else {
        return Ok(());
    };
    let server = snap.server.clone();
    let token = snap.token.clone();
    let label = label.to_string();
    let bytes = tokio::task::spawn_blocking(move || {
        crate::transfer::download_payload(&server, token.as_deref(), &label, &desc)
    })
    .await
    .map_err(|e| format!("传输任务失败：{e}"))??;
    response["data_base64"] = json!(b64e(&bytes));
    if let Some(obj) = response.as_object_mut() {
        obj.remove("transfer");
    }
    Ok(())
}

/// 落地确认（T5 安全修复）：链接分享的领取游标只在
/// 下载成功并写进本地分享缓存后才推进——领取本身
/// 只是「提供」，取消/失败不 ack，新版下次还会再
/// 提供，不会先推进游标后丢新版。ack 失败不推翻
/// 已落地的包（下次重复提供一份，导入幂等面
/// 既有），只记进报告。
async fn ack_link_claim_landed(
    client: &RemoteClient,
    snap: &RouteSnap,
    response: &Value,
) -> Option<String> {
    let ref_id = response.get("ref_id").and_then(|v| v.as_str())?;
    let file_hash = response.get("file_hash").and_then(|v| v.as_str())?;
    if ref_id.is_empty() || file_hash.is_empty() {
        return None;
    }
    match client
        .call(
            &snap.server,
            snap.token.as_deref(),
            "POST",
            "/v1/link-shares/claim-ack",
            Some(json!({ "ref_id": ref_id, "file_hash": file_hash })),
        )
        .await
    {
        Ok(_) => None,
        Err(f) => Some(f.into_string()),
    }
}

pub(super) async fn exec_produce(
    client: RemoteClient,
    snap: RouteSnap,
    job: ProduceJob,
) -> (bool, Result<Value, CallFail>) {
    let mut knocked = false;
    let report = match job {
        ProduceJob::CanonLand { item_id, title } => {
            match canon_land(&client, &snap, &item_id, &title).await {
                Ok(rep) => rep,
                Err(e) => json!({ "error": e }),
            }
        }
        ProduceJob::DeckPptx { keep_layouts, item_id, image_quality } => {
            match deck_bytes(keep_layouts, &client, &snap, &item_id, true, image_quality, &mut knocked).await {
                Ok((bytes, pages, degraded, safety)) => {
                    json!({ "bytes_b64": b64e(&bytes), "page_count": pages, "image_quality_degraded": degraded, "safety_kept_reasons": safety })
                }
                Err(e) => json!({ "error": e }),
            }
        }
        ProduceJob::DeckPdf { item_id } => {
            match deck_pdf(&client, &snap, &item_id, &mut knocked).await {
                Ok((bytes, degraded)) => json!({
                    "bytes_b64": b64e(&bytes),
                    "image_quality_degraded": degraded,
                }),
                Err(e) => json!({ "error": e }),
            }
        }
        ProduceJob::PptxEstimate { keep_layouts, source, image_quality, cancel_token } => {
            match pptx_estimate::run(&client, &snap, source, image_quality, keep_layouts, cancel_token, &mut knocked).await {
                Ok(estimate) => json!({ "estimate": estimate }),
                Err(e) => json!({ "error": e }),
            }
        }
        ProduceJob::RemoteIndexPptx { keep_layouts, id, mut selection, image_quality } => {
            if let Err(error) = crate::local_store::ensure_export_quality_allowed(image_quality) {
                json!({ "error": error })
            } else {
            selection["keep_layouts"] = json!(keep_layouts);
            selection["image_quality"] = json!(image_quality);
            scrub_empty_language(&mut selection);
            knocked = true;
            match client.call(
                &snap.server, snap.token.as_deref(), "POST",
                &format!("/v1/module-indexes/{id}/export"), Some(selection),
            ).await {
                Ok(v) => match require_applied_export_quality(&v, image_quality)
                    .and_then(|()| require_applied_keep_layouts(&v, keep_layouts, true))
                {
                    Err(error) => json!({ "error": error }),
                    Ok(()) if v["snapshot"].is_object() && v["data_base64"].is_string() => json!({
                        "bytes_b64": v["data_base64"],
                        "snapshot": v["snapshot"],
                        "exported_index": id,
                        "image_quality": image_quality,
                        "image_quality_degraded": image_quality_degraded(&v),
                        "safety_kept_reasons": safety_kept_reasons(&v),
                    }),
                    Ok(()) => json!({ "error": "服务端未返回索引版本快照或文件内容" }),
                },
                Err(error) => json!({ "error": error.into_string() }),
            }
            }
        }
        ProduceJob::RemoteVersionPptx { keep_layouts, version_id, language, image_quality } => {
            if let Err(error) = crate::local_store::ensure_export_quality_allowed(image_quality) {
                json!({ "error": error })
            } else if snap.server.is_empty() || !snap.may_knock {
                json!({ "error": tr("这个组织版本需要连接组织服务器才能按所选图片品质导出；连接后重试。").to_string() })
            } else {
                knocked = true;
                let mut body = json!({ "keep_layouts": keep_layouts, "image_quality": image_quality });
                if let Some(language) = language.as_deref() {
                    insert_language(&mut body, language);
                }
                match client.call(
                    &snap.server, snap.token.as_deref(), "POST",
                    &format!("/v1/module-versions/{version_id}/export"),
                    Some(body),
                ).await {
                    Ok(v) => match require_applied_export_quality(&v, image_quality)
                        .and_then(|()| require_applied_keep_layouts(&v, keep_layouts, true))
                    {
                        Err(error) => json!({ "error": error }),
                        Ok(()) => match v.get("data_base64").and_then(|x| x.as_str()) {
                            Some(data) => json!({
                                "bytes_b64": data,
                                "image_quality": image_quality,
                                "image_quality_degraded": image_quality_degraded(&v),
                                "safety_kept_reasons": safety_kept_reasons(&v),
                            }),
                            None => json!({ "error": tr("服务端未返回导出数据").to_string() }),
                        },
                    },
                    Err(error) => json!({ "error": error.into_string() }),
                }
            }
        }
        ProduceJob::CanonicalPptx { keep_layouts, bytes, image_quality, origin } => {
            if let Err(error) = crate::local_store::ensure_export_quality_allowed(image_quality) {
                json!({ "error": error })
            } else if let Some(cached) = take_cached_canonical(keep_layouts, &bytes, image_quality) {
                json!({
                    "bytes_b64": b64e(&cached.bytes),
                    "image_quality": image_quality,
                    "image_quality_degraded": cached.degraded,
                    "safety_kept_reasons": cached.safety_kept_reasons,
                })
            } else {
                let bytes = std::sync::Arc::try_unwrap(bytes)
                    .unwrap_or_else(|shared| shared.as_ref().clone());
                let prepared = prepare_layouts(&bytes, keep_layouts)
                    .map(|slim| slim.unwrap_or(bytes))
                    .and_then(|bytes| match &snap.local {
                        Some(local) => {
                            local.prepare_export_pptx_with_origin(bytes, image_quality, origin)
                        }
                        None if image_quality == ExportImageQuality::Original => {
                            Ok((bytes, 0, Vec::new()))
                        }
                        None => Err(tr("本地库未打开").to_string()),
                    });
                match prepared {
                    Ok((bytes, degraded, safety)) => json!({
                        "bytes_b64": b64e(&bytes),
                        "image_quality": image_quality,
                        "image_quality_degraded": degraded,
                        "safety_kept_reasons": safety,
                    }),
                    Err(e) => json!({ "error": e }),
                }
            }
        }
        ProduceJob::ShowroomPdfServer {
            item_id,
            form,
            page,
        } => {
            let mut body = json!({ "kind": "personal", "form": form });
            insert_language(&mut body, snap.presentation_language(&item_id));
            if let Some(p) = page {
                body["page"] = json!(p);
            }
            let r = client
                .call(
                    &snap.server,
                    snap.token.as_deref(),
                    "POST",
                    &format!("/v1/showroom/{item_id}/export-pdf"),
                    Some(body),
                )
                .await;
            knocked = true;
            match r {
                Ok(v) => match v.get("data_base64").and_then(|x| x.as_str()) {
                    Some(data) => match b64d(data) {
                        Ok(bytes) => json!({
                            "bytes_b64": b64e(&bytes),
                            "image_quality_degraded": image_quality_degraded(&v),
                        }),
                        Err(_) => json!({ "nodata": true }),
                    },
                    None => json!({ "nodata": true }),
                },
                Err(f) => json!({ "error": f.into_string() }),
            }
        }
        ProduceJob::ShowroomPdfRender {
            deck,
            form,
            page,
            text_layer,
        } => render_report(&deck, &form, page, text_layer),
        ProduceJob::ShareAcquire {
            subject,
            upload,
            named,
            title,
            valid_days,
            password,
            note,
            source_kind,
            source_id,
        } => {
            match acquire_subject(&client, &snap, &subject, &mut knocked).await {
                Ok((bytes, subj_title)) => {
                    let mut report = json!({
                        "bytes_b64": b64e(&bytes),
                        "title": subj_title,
                    });
                    if upload && named {
                        let kind = match &subject {
                            crate::share_dialogs::ShareSubject::Item(_) => "deck",
                            crate::share_dialogs::ShareSubject::Pages { .. } => "pages",
                            crate::share_dialogs::ShareSubject::ModuleIndex { .. } => {
                                "module_index"
                            }
                            crate::share_dialogs::ShareSubject::Product { .. } => "product",
                            // Canonical module subjects (line
                            // XT-4) ride the link form too, under
                            // canonical kind labels (retire
                            // batch 5): one whole version is a
                            // "module_version", picked pages are
                            // "pages", and several versions
                            // concatenated into one file are a
                            // "deck".
                            crate::share_dialogs::ShareSubject::ModuleVersion { .. } => {
                                "module_version"
                            }
                            crate::share_dialogs::ShareSubject::ModuleVersions { .. } => "deck",
                            crate::share_dialogs::ShareSubject::ModulePages { .. } => "pages",
                        };
                        let file_name =
                            format!("{}.pptx", sanitize_file_stem(&title));
                        // 大包分片上传（旧尾 T5）：断点续传/
                        // 逐片校验/进度取消；旧服务器无此
                        // 通路（建会话 404）时回退整包。
                        let mut transfer_id: Option<String> = None;
                        let mut upload_failed: Option<String> = None;
                        if crate::transfer::should_transfer(bytes.len()) {
                            let server = snap.server.clone();
                            let token = snap.token.clone();
                            let payload = bytes.clone();
                            let up = tokio::task::spawn_blocking(move || {
                                crate::transfer::upload_payload(
                                    &server,
                                    token.as_deref(),
                                    "share_upload",
                                    "正在上传分享包",
                                    &payload,
                                )
                            })
                            .await;
                            knocked = true;
                            match up {
                                Ok(Ok(tid)) => transfer_id = Some(tid),
                                Ok(Err(e)) if e == "不存在" => {}
                                Ok(Err(e)) => upload_failed = Some(e),
                                Err(e) => {
                                    upload_failed =
                                        Some(format!("传输任务失败：{e}"))
                                }
                            }
                        }
                        if let Some(e) = upload_failed {
                            report["upload_error"] = json!(e);
                        } else {
                        let r = client
                            .call(
                                &snap.server,
                                snap.token.as_deref(),
                                "POST",
                                "/v1/link-shares",
                                Some(json!({
                                    "title": title,
                                    "kind": kind,
                                    "note": note,
                                    "file_name": file_name,
                                    "data_base64": if transfer_id.is_some() {
                                        String::new()
                                    } else {
                                        b64e(&bytes)
                                    },
                                    "transfer_id": transfer_id,
                                    "valid_days": valid_days,
                                    "password": password,
                                    "source_kind": source_kind,
                                    "source_id": source_id,
                                })),
                            )
                            .await;
                        knocked = true;
                        match r {
                            Ok(response) => {
                                if source_kind=="showroom" && response["server_follow"]!=true {
                                    if let Some(local)=&snap.local {
                                        let store=local.store.lock().unwrap();
                                        let hash=qimu_core::store::sha256_hex(s(&response,"token").as_bytes());
                                        if let Err(e)=store.track_show_link(&hash,&snap.server,&s(&response,"owner_id"),&source_id,
                                            response["expires_ms"].as_i64().unwrap_or(0)){
                                            report["upload_error"]=json!(e);
                                        }
                                    }
                                }
                                report["link"] = json!(s(&response, "link"));
                                report["token"] = json!(s(&response, "token"));
                            }
                            Err(f) => {
                                report["upload_error"] = json!(f.into_string());
                            }
                        }
                        }
                    }
                    report
                }
                Err(e) => json!({ "error": e }),
            }
        }
        ProduceJob::LinkClaim { token, password } => {
            let r = client
                .call(
                    &snap.server,
                    snap.token.as_deref(),
                    "POST",
                    "/v1/link-shares/claim",
                    Some(json!({ "token": token, "password": password, "transfer": true })),
                )
                .await;
            knocked = true;
            let r = match r {
                Ok(mut response) => {
                    match materialize_transfer_response(
                        &snap,
                        &mut response,
                        "正在下载分享包",
                    )
                    .await
                    {
                        Ok(()) => Ok(response),
                        Err(e) => Err(CallFail::Http(e)),
                    }
                }
                Err(f) => Err(f),
            };
            match r {
                Ok(response) => {
                    let title = s(&response, "title");
                    match response
                        .get("data_base64")
                        .and_then(|x| x.as_str())
                    {
                        None => json!({ "error": "服务端未返回分享包" }),
                        Some(data) => match b64d(data) {
                            Err(_) => json!({ "error": "分享包数据损坏" }),
                            Ok(bytes) => {
                                let name = s(&response, "file_name");
                                let file_name = if name.is_empty() {
                                    format!("{}.pptx", sanitize_file_stem(&title))
                                } else {
                                    name
                                };
                                let dir = cache_dir().join("share");
                                let path = dir.join(&file_name);
                                match std::fs::create_dir_all(&dir)
                                    .and_then(|_| craft_atomic::atomic_write(std::path::Path::new(&path), &bytes))
                                {
                                    Ok(()) => {
                                        let ack_error = ack_link_claim_landed(
                                            &client, &snap, &response,
                                        )
                                        .await;
                                        json!({
                                            "title": title,
                                            "path": path.display().to_string(),
                                            "ack_error": ack_error,
                                        })
                                    }
                                    Err(e) => {
                                        json!({ "error": format!("写入失败：{e}") })
                                    }
                                }
                            }
                        },
                    }
                }
                Err(f) => json!({ "error": f.into_string() }),
            }
        }
        ProduceJob::ShareSnapshotClaim { share_id } => {
            let r = client
                .call(
                    &snap.server,
                    snap.token.as_deref(),
                    "POST",
                    &format!("/v1/shares/{share_id}/snapshot?transfer=1"),
                    Some(json!({})),
                )
                .await;
            knocked = true;
            let r = match r {
                Ok(mut response) => {
                    match materialize_transfer_response(
                        &snap,
                        &mut response,
                        "正在下载分享快照",
                    )
                    .await
                    {
                        Ok(()) => Ok(response),
                        Err(e) => Err(CallFail::Http(e)),
                    }
                }
                Err(f) => Err(f),
            };
            match r {
                Ok(response) => {
                    let title = s(&response, "title");
                    // A product snapshot lands whole
                    // (product snapshot line): the
                    // manifest becomes this library's own
                    // product with every material kind —
                    // file blobs, links, intros — and PPT
                    // references rebuilt onto local objects
                    // (cross-library snapshot line). The
                    // merged deck still rides beside it,
                    // but the finish seat imports it only
                    // as salvage when materials remain
                    // unopenable here; a whole landing no
                    // longer duplicates the deck into the
                    // content wall under unreferenced ids.
                    // A product with no PPT material has
                    // no deck leg at all.
                    let landed: Result<(String, usize), String> =
                        match response.get("product_snapshot") {
                            None => Ok((String::new(), 0)),
                            Some(manifest) => {
                                let mut blobs: Vec<(String, Vec<u8>)> =
                                    Vec::new();
                                let mut corrupt = false;
                                if let Some(map) = response
                                    .get("blobs")
                                    .and_then(|b| b.as_object())
                                {
                                    for (hash, data) in map {
                                        match data
                                            .as_str()
                                            .and_then(|d| b64d(d).ok())
                                        {
                                            Some(bytes) => blobs
                                                .push((hash.clone(), bytes)),
                                            None => corrupt = true,
                                        }
                                    }
                                }
                                if corrupt {
                                    Err("分享快照数据损坏".to_string())
                                } else {
                                    match snap.local.as_ref() {
                                        None => Err(
                                            "本地库未打开，无法保存产品快照"
                                                .to_string(),
                                        ),
                                        Some(local) => local
                                            .land_product_snapshot(
                                                manifest, &blobs,
                                            ),
                                    }
                                }
                            }
                        };
                    let (product_id, material_issues) =
                        landed.clone().unwrap_or_default();
                    if let Err(e) = landed {
                        json!({ "error": e })
                    } else {
                        match response
                            .get("data_base64")
                            .and_then(|x| x.as_str())
                        {
                            None => {
                                json!({ "error": "服务端未返回分享快照" })
                            }
                            Some(data) => match b64d(data) {
                                Err(_) => {
                                    json!({ "error": "分享快照数据损坏" })
                                }
                                Ok(bytes) if bytes.is_empty() => json!({
                                    "title": title,
                                    "path": "",
                                    "product_id": product_id,
                                    "material_issues": material_issues,
                                }),
                                Ok(bytes) => {
                                    let name = s(&response, "file_name");
                                    let file_name = if name.is_empty() {
                                        format!(
                                            "{}.pptx",
                                            sanitize_file_stem(&title)
                                        )
                                    } else {
                                        sanitize_file_stem(
                                            name.strip_suffix(".pptx")
                                                .unwrap_or(&name),
                                        ) + ".pptx"
                                    };
                                    let dir = cache_dir().join("share");
                                    let path = dir.join(&file_name);
                                    match std::fs::create_dir_all(&dir)
                                        .and_then(|_| {
                                            craft_atomic::atomic_write(std::path::Path::new(&path), &bytes)
                                        })
                                    {
                                        Ok(()) => json!({
                                            "title": title,
                                            "path": path
                                                .display()
                                                .to_string(),
                                            "product_id": product_id,
                                            "material_issues": material_issues,
                                        }),
                                        Err(e) => json!({
                                            "error": format!("写入失败：{e}")
                                        }),
                                    }
                                }
                            },
                        }
                    }
                }
                Err(f) => json!({ "error": f.into_string() }),
            }
        }
        ProduceJob::LinkUpdateClaim { ref_id } => {
            let r = client
                .call(
                    &snap.server,
                    snap.token.as_deref(),
                    "POST",
                    "/v1/link-shares/claim-update",
                    Some(json!({ "ref_id": ref_id, "transfer": true })),
                )
                .await;
            knocked = true;
            let r = match r {
                Ok(mut response) => {
                    match materialize_transfer_response(
                        &snap,
                        &mut response,
                        "正在下载分享更新",
                    )
                    .await
                    {
                        Ok(()) => Ok(response),
                        Err(e) => Err(CallFail::Http(e)),
                    }
                }
                Err(f) => Err(f),
            };
            match r {
                Ok(response) => {
                    if response["updated"] != true {
                        json!({ "updated": false })
                    } else {
                        let title = s(&response, "title");
                        match response
                            .get("data_base64")
                            .and_then(|x| x.as_str())
                            .and_then(|d| b64d(d).ok())
                        {
                            None => json!({ "error": "服务端未返回分享包" }),
                            Some(bytes) => {
                                let name = s(&response, "file_name");
                                let file_name = if name.is_empty() {
                                    format!("{}.pptx", sanitize_file_stem(&title))
                                } else {
                                    sanitize_file_stem(
                                        name.strip_suffix(".pptx").unwrap_or(&name),
                                    ) + ".pptx"
                                };
                                let dir = cache_dir().join("share");
                                let path = dir.join(&file_name);
                                match std::fs::create_dir_all(&dir)
                                    .and_then(|_| craft_atomic::atomic_write(std::path::Path::new(&path), &bytes))
                                {
                                    Ok(()) => {
                                        let ack_error = ack_link_claim_landed(
                                            &client, &snap, &response,
                                        )
                                        .await;
                                        json!({
                                            "updated": true,
                                            "title": title,
                                            "path": path.display().to_string(),
                                            "ack_error": ack_error,
                                        })
                                    }
                                    Err(e) => {
                                        json!({ "error": format!("写入失败：{e}") })
                                    }
                                }
                            }
                        }
                    }
                }
                Err(f) => json!({ "error": f.into_string() }),
            }
        }
    };
    (knocked, Ok(report))
}

/// The canonical presentation landing's worker (line VZ):
/// fetch the presentation's bundle from the member-side
/// channel (line VP), decode it, land it into the local
/// library in core's single transaction, and mint the
/// local showroom item over the landed index under the
/// caller's title. Every failure is the report's error
/// string, in the wording of the layer that produced it —
/// nothing lands halfway (the landing is one transaction,
/// and the item is minted only after it commits).
async fn canon_land(
    client: &RemoteClient,
    snap: &RouteSnap,
    item_id: &str,
    title: &str,
) -> Result<Value, String> {
    let local = snap
        .local
        .as_ref()
        .ok_or_else(|| tr("本地库未打开，无法落地").to_string())?;
    let mut path = crate::canon_present::presentation_fetch_path(
        item_id, snap.presentation_language(item_id),
    );
    path.push_str(if path.contains('?') { "&transfer=1" } else { "?transfer=1" });
    let mut payload = client
        .call(&snap.server, snap.token.as_deref(), "GET", &path, None)
        .await
        .map_err(|f| f.into_string())?;
    // 组织下发与分享共用分片通路（旧尾 T5）：大包时
    // bundle 序列化字节分片下载，填回后按原形状解析。
    if payload.get("transfer").is_some_and(|v| v.is_object()) {
        let desc = payload["transfer"].clone();
        let server = snap.server.clone();
        let token = snap.token.clone();
        let bytes = tokio::task::spawn_blocking(move || {
            crate::transfer::download_payload(
                &server,
                token.as_deref(),
                "正在下载组织演示",
                &desc,
            )
        })
        .await
        .map_err(|e| format!("传输任务失败：{e}"))??;
        payload = serde_json::from_slice(&bytes)
            .map_err(|_| "组织演示包数据损坏".to_string())?;
    }
    let (manifest, files) =
        crate::canon_present::fetch_bundle_from_wire(&payload)?;
    let landing = local.land_canon_presentation(&manifest, &files)?;
    let row = local.save_canonical_showroom_copy(title, "", &landing.index_id)?;
    Ok(json!({
        "item_id": s(&row, "id"),
        "title": s(&row, "title"),
    }))
}

/// Safety-kept rows from a produce/server report
/// (`safety_kept_reasons: [[message, count], ...]`); absent on
/// older servers / PDF legs, which reads as no rows.
fn safety_kept_reasons(report: &Value) -> Vec<(String, usize)> {
    report["safety_kept_reasons"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    let pair = row.as_array()?;
                    Some((
                        pair.first()?.as_str()?.to_string(),
                        usize::try_from(pair.get(1)?.as_u64()?).ok()?,
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn image_quality_degraded(report: &Value) -> usize {
    report["image_quality_degraded"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0)
}

// Legacy servers may ignore unknown request fields and return an
// ordinary deck. A non-original tier must be confirmed in the
// response (`image_quality_applied`); without the confirmation the
// file is not saved, rather than silently saving original quality
// under a compressed tier's name. Original accepts a missing
// confirmation (old servers) but never a contradicting one.
pub(super) fn require_applied_export_quality(
    report: &Value,
    requested: ExportImageQuality,
) -> Result<(), String> {
    match report.get("image_quality_applied") {
        Some(applied) if *applied == json!(requested) => Ok(()),
        None if requested == ExportImageQuality::Original => Ok(()),
        _ => Err(tr(
            "服务端未确认图片品质档位，可能版本过旧，请更新服务端后重试；本次未保存文件。",
        )
        .to_string()),
    }
}

#[cfg(test)]
#[test]
fn server_export_must_confirm_the_applied_quality_tier() {
    assert!(require_applied_export_quality(
        &json!({ "image_quality_applied": "150" }),
        ExportImageQuality::Ppi150
    )
    .is_ok());
    assert!(require_applied_export_quality(
        &json!({ "image_quality_applied": "220" }),
        ExportImageQuality::Ppi150
    )
    .is_err());
    assert!(require_applied_export_quality(&json!({}), ExportImageQuality::Ppi150).is_err());
    assert!(require_applied_export_quality(&json!({}), ExportImageQuality::Original).is_ok());
    assert!(require_applied_export_quality(
        &json!({ "image_quality_applied": "150" }),
        ExportImageQuality::Original
    )
    .is_err());
}

/// The layout-option twin of the quality guard: a server
/// predating `keep_layouts` ignores the field and answers
/// with its standing behaviour — full template on the
/// material legs (index / version), slim on the showroom
/// leg, which always pruned. A missing
/// `keep_layouts_applied` echo therefore only confirms a
/// request that already matches that behaviour; anything
/// else is refused instead of silently delivering the
/// opposite layout option from the one the dialog showed.
pub(super) fn require_applied_keep_layouts(
    report: &Value,
    requested: bool,
    legacy_behaviour: bool,
) -> Result<(), String> {
    match report.get("keep_layouts_applied") {
        Some(applied) if applied.as_bool() == Some(requested) => Ok(()),
        None if requested == legacy_behaviour => Ok(()),
        _ => Err(tr(
            "服务端未确认模板版式选项，可能版本过旧，请更新服务端后重试。",
        )
        .to_string()),
    }
}

#[cfg(test)]
#[test]
fn server_export_must_confirm_the_applied_layout_option() {
    assert!(require_applied_keep_layouts(
        &json!({ "keep_layouts_applied": false }),
        false,
        true
    )
    .is_ok());
    assert!(require_applied_keep_layouts(
        &json!({ "keep_layouts_applied": true }),
        false,
        true
    )
    .is_err());
    // Legacy material leg (always full): keep passes, slim refuses.
    assert!(require_applied_keep_layouts(&json!({}), true, true).is_ok());
    assert!(require_applied_keep_layouts(&json!({}), false, true).is_err());
    // Legacy showroom leg (always slim): the mirror image.
    assert!(require_applied_keep_layouts(&json!({}), false, false).is_ok());
    assert!(require_applied_keep_layouts(&json!({}), true, false).is_err());
}

#[cfg(test)]
#[test]
fn estimate_cache_key_binds_snapshot_and_tier() {
    let source = std::sync::Arc::new(vec![1u8, 2, 3]);
    store_estimate_cache(vec![CachedEstimateDeck::new(
        EstimateCacheKey::Canonical {
            keep_layouts: false,
            source: std::sync::Arc::clone(&source),
            quality: ExportImageQuality::Ppi150,
        },
        vec![9u8],
        1,
        2,
        Vec::new(),
    )]);
    assert!(take_cached_canonical(true, &source, ExportImageQuality::Ppi150).is_none());
    // A different tier misses and leaves the entry in place.
    assert!(take_cached_canonical(false, &source, ExportImageQuality::Ppi220).is_none());
    // A different captured snapshot (new allocation) misses.
    let other = std::sync::Arc::new(vec![1u8, 2, 3]);
    assert!(take_cached_canonical(false, &other, ExportImageQuality::Ppi150).is_none());
    let hit = take_cached_canonical(false, &source, ExportImageQuality::Ppi150).unwrap();
    assert_eq!(hit.bytes, vec![9u8]);
    assert_eq!(hit.degraded, 2);
    // Consumed: a second export encodes afresh.
    assert!(take_cached_canonical(false, &source, ExportImageQuality::Ppi150).is_none());
    clear_estimate_cache();
}

/// deck_pptx_bytes' port: the LocalStore assembly first
/// (its failure only logs, exactly like the sync seat), the
/// server export as the fallback.
async fn deck_bytes(
    keep_layouts: bool,
    client: &RemoteClient,
    snap: &RouteSnap,
    item_id: &str,
    include_notes: bool,
    image_quality: ExportImageQuality,
    knocked: &mut bool,
) -> Result<(Vec<u8>, i64, usize, Vec<(String, usize)>), String> {
    crate::local_store::ensure_export_quality_allowed(image_quality)?;
    // An immediately preceding estimate of this unchanged item
    // at this tier already encoded the final deck.
    if include_notes {
        if let Some(stamp) = snap.local.as_ref().and_then(|local| local.change_stamp()) {
            if let Some(cached) = take_cached_showroom(keep_layouts, snap.presentation_language(item_id), item_id, image_quality, stamp) {
                return Ok((
                    cached.bytes,
                    cached.pages,
                    cached.degraded,
                    cached.safety_kept_reasons,
                ));
            }
        }
    }
    if let Some(local) = &snap.local {
        match local.assemble_showroom_deck_with_quality(item_id, snap.presentation_language(item_id), include_notes, image_quality, keep_layouts) {
            Some(Ok(pair)) => return Ok(pair),
            Some(Err(e)) => {
                startup_log(&format!("本地组装稿件失败，回退服务端导出：{e}"));
            }
            None => {}
        }
    }
    // Organization decks (and decks this library does not hold)
    // take the server quality leg; without a server there is no
    // honest local substitute for a non-original tier.
    if snap.server.is_empty() || !snap.may_knock {
        return Err(if image_quality == ExportImageQuality::Original {
            tr("这份演示不在本地库中，需要连接组织服务器才能导出；连接后重试。").to_string()
        } else {
            tr("这份演示需要连接组织服务器才能按所选图片品质导出；可改用原始品质，或连接后重试。")
                .to_string()
        });
    }
    let mut body = json!({ "kind": "personal", "include_notes": include_notes, "keep_layouts": keep_layouts, "image_quality": image_quality });
    insert_language(&mut body, snap.presentation_language(item_id));
    let v = client
        .call(
            &snap.server,
            snap.token.as_deref(),
            "POST",
            &format!("/v1/showroom/{item_id}/export"),
            Some(body),
        )
        .await
        .map_err(|f| f.into_string())?;
    *knocked = true;
    require_applied_export_quality(&v, image_quality)?;
    // The showroom leg always pruned before the option
    // existed, so a missing echo only confirms slim.
    require_applied_keep_layouts(&v, keep_layouts, false)?;
    let data = v
        .get("data_base64")
        .and_then(|x| x.as_str())
        .ok_or_else(|| tr("服务端未返回导出数据").to_string())?;
    let bytes = b64d(data)?;
    Ok((
        bytes,
        i(&v, "page_count"),
        image_quality_degraded(&v),
        safety_kept_reasons(&v),
    ))
}

/// deck_pdf_bytes' port (the batch discipline: a local
/// TextLoss is this item's error string, never a prompt).
async fn deck_pdf(
    client: &RemoteClient,
    snap: &RouteSnap,
    item_id: &str,
    knocked: &mut bool,
) -> Result<(Vec<u8>, usize), String> {
    if let Some(local) = &snap.local {
        match local.assemble_showroom_in_language(item_id, false, snap.presentation_language(item_id)) {
            Some(Ok((deck, _))) => {
                return match local_render::export_pdf(&deck, "slides", None, true) {
                    Ok(bytes) => Ok((bytes, 0)),
                    Err(local_render::PdfFail::TextLoss { count, sample }) => {
                        Err(text_loss_error(count, &sample))
                    }
                    Err(local_render::PdfFail::Other(e)) => Err(e),
                };
            }
            Some(Err(e)) => {
                startup_log(&format!("本地组装稿件失败，回退服务端导出：{e}"));
            }
            None => {}
        }
    }
    let mut body = json!({ "kind": "personal", "form": "slides" });
    insert_language(&mut body, snap.presentation_language(item_id));
    let v = client
        .call(
            &snap.server,
            snap.token.as_deref(),
            "POST",
            &format!("/v1/showroom/{item_id}/export-pdf"),
            Some(body),
        )
        .await
        .map_err(|f| f.into_string())?;
    *knocked = true;
    let data = v
        .get("data_base64")
        .and_then(|x| x.as_str())
        .ok_or_else(|| tr("服务端未返回导出数据").to_string())?;
    Ok((b64d(data)?, image_quality_degraded(&v)))
}

/// share_link_bytes' port (Item subjects): the LocalStore
/// assembly, else the server export.
async fn share_item_bytes(
    client: &RemoteClient,
    snap: &RouteSnap,
    item_id: &str,
    knocked: &mut bool,
) -> Result<Vec<u8>, String> {
    if let Some((bytes, _)) = local_first(
        snap.local
            .as_ref()
            .and_then(|local| local.assemble_showroom_in_language(item_id, true, snap.presentation_language(item_id))),
        "本地组装分享稿件失败，回退服务端导出",
    ) {
        return Ok(bytes);
    }
    let mut body = json!({ "kind": "personal", "include_notes": true });
    insert_language(&mut body, snap.presentation_language(item_id));
    let v = client
        .call(
            &snap.server,
            snap.token.as_deref(),
            "POST",
            &format!("/v1/showroom/{item_id}/export"),
            Some(body),
        )
        .await
        .map_err(|f| f.into_string())?;
    *knocked = true;
    server_export_bytes(&v, "服务端导出未返回文件内容")
}

/// One canonical module version's deck bytes (line
/// XT-4): the LocalStore material assembly — a module is
/// a local-only object (ruling G3), so there is no
/// server leg; a version this library does not hold
/// cannot be acquired. The sync seat
/// (share_dialogs.rs) spends the same assembly through
/// App::canon_version_deck_bytes.
async fn share_module_version_bytes_w(
    snap: &RouteSnap,
    version_id: &str,
) -> Result<Vec<u8>, String> {
    canon_version_bytes(
        snap.local.as_deref(),
        version_id,
        "本地库未打开".to_string(),
    )
}

/// Several canonical versions concatenated (line XT-4):
/// each version's material deck split to single-page
/// packages and the sequence reassembled — the sync
/// seat's canon_versions_deck_bytes craft, fed by the
/// worker leg above.
async fn share_module_versions_bytes_w(
    snap: &RouteSnap,
    version_ids: &[String],
) -> Result<Vec<u8>, String> {
    versions_deck_bytes(version_ids, "没有可分享的页面".into(), |version_id| {
        canon_version_bytes(
            snap.local.as_deref(),
            version_id,
            "本地库未打开".to_string(),
        )
    })
}

/// Picked pages of one canonical module version (line
/// XT-4): the version's material deck split at the
/// picked slots (the presented group's page order) and
/// reassembled — the sync seat's
/// canon_version_subset_bytes craft, fed by the worker
/// leg above. Notes ride the material deck's slides.
async fn share_module_pages_bytes_w(
    snap: &RouteSnap,
    version_id: &str,
    slots: &[usize],
) -> Result<Vec<u8>, String> {
    version_subset_bytes(
        version_id,
        slots,
        "没有可分享的页面".into(),
        |version_id| {
            canon_version_bytes(
                snap.local.as_deref(),
                version_id,
                "本地库未打开".to_string(),
            )
        },
    )
}

/// A canonical product material's deck bytes (line
/// SR2-b): the LocalStore assembly from core's canonical
/// export snapshot when this library holds the target,
/// else the server's material export of the same
/// snapshot — one byte source (canon_export_material)
/// whichever seat assembles it. The twin seat
/// (share_dialogs.rs) carries the same leg.
async fn share_canonical_material_bytes(
    client: &RemoteClient,
    snap: &RouteSnap,
    product_id: &str,
    material_id: &str,
    ref_kind: &str,
    ref_id: &str,
    knocked: &mut bool,
) -> Result<Vec<u8>, String> {
    if let Some((bytes, _)) = local_first(
        snap.local.as_ref().and_then(|local| {
            local.assemble_product_material_deck(ref_kind, ref_id)
        }),
        "本地组装 canonical 材料失败，回退服务端导出",
    ) {
        return Ok(bytes);
    }
    let v = client
        .call(
            &snap.server,
            snap.token.as_deref(),
            "POST",
            &format!("/v1/products/{product_id}/materials/{material_id}/export"),
            Some(json!({})),
        )
        .await
        .map_err(|f| f.into_string())?;
    *knocked = true;
    server_export_bytes(&v, "服务端导出未返回文件内容")
}

/// A canonical index's deck bytes (line SR3-d): the
/// LocalStore assembly from core's canonical export
/// snapshot when this library holds the index, else the
/// server's index export of the same snapshot — one byte
/// source whichever seat assembles it. The twin seat
/// (share_dialogs.rs) carries the same leg.
async fn share_module_index_bytes_w(
    client: &RemoteClient,
    snap: &RouteSnap,
    index_id: &str,
    knocked: &mut bool,
) -> Result<Vec<u8>, String> {
    if let Some((bytes, _)) = local_first(
        snap.local.as_ref().and_then(|local| {
            local.assemble_product_material_deck("module_index", index_id)
        }),
        "本地组装 canonical 索引失败，回退服务端导出",
    ) {
        return Ok(bytes);
    }
    let v = client
        .call(
            &snap.server,
            snap.token.as_deref(),
            "POST",
            &format!("/v1/module-indexes/{index_id}/export"),
            Some(json!({})),
        )
        .await
        .map_err(|f| f.into_string())?;
    *knocked = true;
    server_export_bytes(&v, "服务端导出未返回文件内容")
}

/// Assemble a product's existing PPT materials for sharing.
/// This is the share family's standing acquisition, not an
/// export: the one-click product aggregate export (and its
/// estimate) was withdrawn by user ruling 2026-12-20, and
/// per-material export keeps its own existing seats. Product
/// files and links remain share/visit materials, not pages.
async fn product_deck_bytes(
    client: &RemoteClient,
    snap: &RouteSnap,
    product_id: &str,
    knocked: &mut bool,
) -> Result<Vec<u8>, String> {
    let path = format!("/v1/products/{product_id}");
    let (k, r) = exec_work_once(client, snap, "GET", &path, None).await;
    *knocked |= k;
    let detail = r.map_err(|f| f.into_string())?;
    let materials =
        detail["materials"].as_array().cloned().unwrap_or_default();
    let mut singles: Vec<qimu_core::pptx::Package> = Vec::new();
    for m in &materials {
        if s(m, "kind") != "ppt" {
            continue;
        }
        let bytes = match s(m, "ref_kind").as_str() {
            // Canonical materials (line SR2-b):
            // their pages enter the product deck
            // from the canonical export snapshot —
            // before this leg they were silently
            // skipped and the product shared short.
            "module_index" | "module_version" | "showroom" => {
                share_canonical_material_bytes(
                    client,
                    snap,
                    product_id,
                    &s(m, "id"),
                    &s(m, "ref_kind"),
                    &s(m, "ref_id"),
                    knocked,
                )
                .await?
            }
            _ => continue,
        };
        singles.extend(material_singles(&bytes)?);
    }
    finish_product_deck(&singles)
}

/// The share family's acquisition, ported subject by
/// subject (the sync acquirers' bodies, leg for leg).
/// Returns the bytes and the subject's display title (the
/// external-open doors' return).
///
/// P4 twin note: the sync seat (share_dialogs.rs's
/// share_*_bytes family) is still live for the inline
/// consumers; the two seats were audited leg-for-leg
/// equivalent at P4 (2026-12-03) — transport seat and
/// this title return are the only differences. The
/// craft both seats share lives in share_bytes.rs since
/// converge batch 6; what remains per seat is the
/// transport leg itself.
async fn acquire_subject(
    client: &RemoteClient,
    snap: &RouteSnap,
    subject: &crate::share_dialogs::ShareSubject,
    knocked: &mut bool,
) -> Result<(Vec<u8>, String), String> {
    let (bytes, title) = acquire_subject_unchecked(client, snap, subject, knocked).await?;
    // The export gate at the acquisition's single exit
    // (PPTX exits audit): every subject arm's bytes leave
    // through here — the share artifact write, the
    // external-open cache file and the link-share upload
    // all consume this return, so one gate covers the
    // whole family and an unexportable deck is neither
    // written nor uploaded. The sync seat's LAN exit gates
    // the same way (generate_lan_share).
    qimu_core::pptx::check_exportable(&bytes)?;
    Ok((bytes, title))
}

/// acquire_subject's arms, before the exit gate above.
async fn acquire_subject_unchecked(
    client: &RemoteClient,
    snap: &RouteSnap,
    subject: &crate::share_dialogs::ShareSubject,
    knocked: &mut bool,
) -> Result<(Vec<u8>, String), String> {
    use crate::share_dialogs::ShareSubject;
    match subject {
        ShareSubject::Item(item) => {
            let bytes = share_item_bytes(client, snap, &s(item, "id"), knocked).await?;
            let title = {
                let t = s(item, "title");
                if t.is_empty() {
                    "演示稿".to_string()
                } else {
                    t
                }
            };
            Ok((bytes, title))
        }
        ShareSubject::Pages { title, pages, .. } => {
            let bytes = pages_deck_bytes(pages, |version_id| {
                canon_version_bytes(
                    snap.local.as_deref(),
                    version_id,
                    "本地库未打开".to_string(),
                )
            })?;
            Ok((bytes, title.clone()))
        }
        ShareSubject::ModuleIndex {
            title, index_id, ..
        } => {
            let bytes =
                share_module_index_bytes_w(client, snap, index_id, knocked).await?;
            Ok((bytes, title.clone()))
        }
        ShareSubject::Product { title, product_id, .. } => {
            let bytes = product_deck_bytes(client, snap, product_id, knocked).await?;
            Ok((bytes, title.clone()))
        }
        ShareSubject::ModuleVersion {
            title, version_id, ..
        } => {
            let bytes = share_module_version_bytes_w(snap, version_id).await?;
            Ok((bytes, title.clone()))
        }
        ShareSubject::ModuleVersions {
            title, version_ids, ..
        } => {
            let bytes = share_module_versions_bytes_w(snap, version_ids).await?;
            Ok((bytes, title.clone()))
        }
        ShareSubject::ModulePages {
            title,
            version_id,
            slots,
            ..
        } => {
            let bytes = share_module_pages_bytes_w(snap, version_id, slots).await?;
            Ok((bytes, title.clone()))
        }
    }
}

pub(super) async fn sync_show_links(client:RemoteClient,snap:RouteSnap,user:String){
    let Some(local)=snap.local.as_ref() else{return};
    let pending={
        let Ok(store)=local.store.try_lock() else{return};
        let Ok(rows)=store.pending_show_links(&snap.server,&user) else{return};
        rows
    };
    for (hash,id,stamp,revoke) in pending{
        let mut body=json!({"hash":hash,"revoke":revoke});
        if !revoke{
            let source=local.clone();
            let lang=snap.presentation_language(&id).to_owned();
            let Ok(Some(Ok((bytes,_))))=tokio::task::spawn_blocking(move||
                source.assemble_showroom_in_language(&id,true,&lang)).await else{continue};
            if crate::transfer::should_transfer(bytes.len()){
                let server=snap.server.clone();
                let token=snap.token.clone();
                let Ok(Ok(tid))=tokio::task::spawn_blocking(move||
                    crate::transfer::upload_payload(&server,token.as_deref(),"share_upload",tr("更新分享"),&bytes)).await else{continue};
                body["transfer_id"]=json!(tid);
            }else{body["data_base64"]=json!(b64e(&bytes));}
        }
        let Ok(answer)=client.call(&snap.server,snap.token.as_deref(),"POST","/v1/link-shares/sync-source",Some(body)).await else{continue};
        let gone=answer["gone"]==true;
        if gone||answer["ok"]==true{
            let _=local.store.lock().unwrap().ack_show_link(&hash,&stamp,gone);
        }
    }
}
