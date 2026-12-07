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

/// One production job (the worker's orders). The variants are
/// the sync producers, ported.
pub(super) enum ProduceJob {
    /// deck_pptx_bytes: local assembly, else the server
    /// export (the batch deck step + the share Item road).
    DeckPptx { item_id: String },
    /// deck_pdf_bytes: local assembly + in-process render,
    /// else the server export-pdf (slides form; a local
    /// TextLoss is a per-item error string, the batch
    /// discipline).
    DeckPdf { item_id: String },
    /// export_showroom_pptx's server arm alone (its local arm
    /// settles at the entrance): the export POST + the data
    /// extraction; a missing payload is a silent no-op in the
    /// sync seat and rides the report as `nodata`.
    ShowroomExport { item_id: String },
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
    /// index_pptx_bytes / export_index_file's leg: the index
    /// export POST through the Work channel.
    IndexBytes {
        index_id: String,
        branch: String,
        kind: String,
        include_notes: bool,
    },
    /// index_pdf_bytes: the index export leg, then the
    /// in-process render (the render verdict rides the
    /// report so the entrance can raise its raster prompt).
    IndexPdf {
        index_id: String,
        branch: String,
        include_notes: bool,
    },
    /// unit_pages_pptx_bytes (+ its PDF render stage).
    UnitPages {
        specs: Vec<crate::local_dispatch::UnitPagesSpec>,
        pdf: bool,
    },
    /// entry_set_pptx_bytes (+ its PDF render stage).
    EntrySet {
        pages: Vec<crate::local_dispatch::EntrySetPage>,
        include_notes: bool,
        pdf: bool,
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
    },
    /// claim_link_and_import's remote half: the claim POST +
    /// the artifact write in the share cache; the import
    /// itself is the fill-in's.
    LinkClaim { token: String },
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
    ShowroomExport { title: String },
    ShowroomPdfServer { stem: String },
    ShowroomPdfRender {
        stem: String,
        text_layer: bool,
        form: String,
        page: Option<usize>,
        /// The export ledger's carry (line YZ): (index_id,
        /// source byte count) for a canonical index export
        /// — recorded at the landing, only after the file is
        /// actually written. None for every other seat.
        ledger: Option<(String, i64)>,
    },
    IndexFile {
        index_id: String,
        kind: String,
        path: std::path::PathBuf,
    },
    IndexBarPptx { path: std::path::PathBuf },
    IndexBarPdf { name: String },
    UnitPages { stem: String, pdf: bool },
    EntrySet { stem: String, pdf: bool },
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
    /// The CanonLand production's finish: `copy` selects the
    /// wording （落地 / 复制）; the landed deck itself already
    /// stands in the local library when this runs — the
    /// finish only speaks and refreshes.
    CanonLand { title: String, copy: bool },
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
                | ProduceCtx::ShowroomPdfRender { .. }
                | ProduceCtx::IndexBarPdf { .. } => pdf = true,
                ProduceCtx::ShowroomExport { .. }
                | ProduceCtx::IndexBarPptx { .. }
                | ProduceCtx::IndexFile { .. } => pptx = true,
                ProduceCtx::UnitPages { pdf: p, .. }
                | ProduceCtx::EntrySet { pdf: p, .. } => {
                    if *p {
                        pdf = true;
                    } else {
                        pptx = true;
                    }
                }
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
            ProduceCtx::ShowroomExport { title } => {
                // The sync server arm: silent when the payload
                // carries no usable data; the gate on the
                // exact bytes; then the dialog + write.
                if let Some(e) = err {
                    self.msg = format!("导出失败：{e}");
                    return;
                }
                let Some(bytes) = bytes else { return };
                if let Err(e) = qimu_core::pptx::check_exportable(&bytes) {
                    self.msg = format!("导出失败：{e}");
                    return;
                }
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(format!("{title}.pptx"))
                    .save_file()
                {
                    self.msg = match std::fs::write(path, bytes) {
                        Ok(()) => "已保存".into(),
                        Err(e) => format!("保存失败：{e}"),
                    };
                }
            }
            ProduceCtx::ShowroomPdfServer { stem } => {
                if let Some(e) = err {
                    self.msg = format!("导出 PDF 失败：{e}");
                    return;
                }
                let Some(bytes) = bytes else { return };
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(format!("{stem}.pdf"))
                    .save_file()
                {
                    self.msg = match std::fs::write(path, bytes) {
                        Ok(()) => "已保存".into(),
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
            ProduceCtx::IndexFile {
                index_id: _,
                kind,
                path,
            } => {
                if let Some(e) = err {
                    self.msg = format!("导出失败：{e}");
                    return;
                }
                let Some(bytes) = bytes else { return };
                let pages = i(&report, "page_count");
                self.msg = match std::fs::write(&path, bytes) {
                    Ok(()) => format!(
                        "已导出 {} 页（{}）",
                        pages,
                        if kind == "company" {
                            "公用版"
                        } else {
                            "个人版"
                        }
                    ),
                    Err(e) => format!("导出失败：{e}"),
                };
            }
            ProduceCtx::IndexBarPptx { path } => {
                self.msg = match (err, bytes) {
                    (Some(e), _) => format!("导出失败：{e}"),
                    (None, Some(bytes)) => {
                        let pages = i(&report, "page_count");
                        match std::fs::write(&path, bytes) {
                            Ok(()) => craft_i18n::fmt(
                                tr("已导出 {pages} 页（个人版）"),
                                &[("pages", &pages.to_string())],
                            ),
                            Err(e) => format!("导出失败：{e}"),
                        }
                    }
                    (None, None) => format!("导出失败：{}", tr("服务端未返回导出数据")),
                };
            }
            ProduceCtx::IndexBarPdf { name } => {
                if let Some(e) = err {
                    self.msg = format!("导出 PDF 失败：{e}");
                    return;
                }
                self.finish_pdf_render(&report, &name, true, "index");
            }
            ProduceCtx::UnitPages { stem, pdf } => {
                if pdf {
                    if let Some(e) = err {
                        self.msg = format!("导出 PDF 失败：{e}");
                        return;
                    }
                    self.finish_pdf_render(&report, &stem, true, "deck");
                } else {
                    self.finish_pptx_bytes(&report, &stem);
                }
            }
            ProduceCtx::EntrySet { stem, pdf } => {
                if pdf {
                    if let Some(e) = err {
                        self.msg = format!("导出 PDF 失败：{e}");
                        return;
                    }
                    self.finish_pdf_render(&report, &stem, true, "deck");
                } else {
                    self.finish_pptx_bytes(&report, &stem);
                }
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
                            Ok(bytes) => std::fs::write(&dest, bytes)
                                .map_err(|e| format!("保存失败：{e}")),
                            Err(e) => Err(e),
                        }
                    }
                    (None, None) => Err(tr("服务端未返回导出数据").to_string()),
                };
                self.finish_batch_step(label, result);
            }
            ProduceCtx::ShareLink { state } => {
                self.finish_share_link(*state, &report);
            }
            ProduceCtx::LinkClaim { state, open } => {
                self.finish_link_claim(*state, open, &report);
            }
            ProduceCtx::ExtOpen { door } => {
                self.finish_ext_open(door, &report);
            }
            ProduceCtx::CanonLand { title, copy } => {
                // The landing already committed in the
                // worker (or failed there): the finish only
                // speaks and refreshes the local faces.
                if let Some(e) = err {
                    self.msg = if copy {
                        format!("复制失败：{e}")
                    } else {
                        format!("落地失败：{e}")
                    };
                    return;
                }
                self.refresh_local();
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

    /// The shared PPTX finish of the unit-pages / entry-set
    /// exports (their sync seats, verbatim): producer failure
    /// is 导出失败：{e}, the gate sits on the exact bytes,
    /// then the dialog + write with the page-count line.
    fn finish_pptx_bytes(&mut self, report: &Value, stem: &str) {
        if let Some(e) = report.get("error").and_then(|v| v.as_str()) {
            self.msg = format!("导出失败：{e}");
            return;
        }
        let Some(bytes) = report
            .get("bytes_b64")
            .and_then(|v| v.as_str())
            .and_then(|d| b64d(d).ok())
        else {
            self.msg = format!("导出失败：{}", tr("服务端未返回导出数据"));
            return;
        };
        if let Err(e) = qimu_core::pptx::check_exportable(&bytes) {
            self.msg = format!("导出失败：{e}");
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{stem}.pptx"))
            .save_file()
        {
            let pages = i(report, "page_count");
            self.msg = match std::fs::write(path, bytes) {
                Ok(()) => craft_i18n::fmt(
                    tr("已导出 {pages} 页（个人版）"),
                    &[("pages", &pages.to_string())],
                ),
                Err(e) => format!("导出失败：{e}"),
            };
        }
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
        ledger: Option<(String, i64)>,
    ) {
        match report.get("render").and_then(|v| v.as_str()) {
            Some("ok") => {
                let Some(bytes) = report
                    .get("bytes_b64")
                    .and_then(|v| v.as_str())
                    .and_then(|d| b64d(d).ok())
                else {
                    return;
                };
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(format!("{stem}.pdf"))
                    .save_file()
                {
                    self.msg = match std::fs::write(path, bytes) {
                        Ok(()) => {
                            // Line YZ: the export ledger
                            // records only now — the file is
                            // actually on disk (a cancelled
                            // dialog leaves no record, the
                            // PPTX seat's caliber).
                            if let Some((index_id, byte_count)) = ledger {
                                self.record_canon_export(&index_id, "pdf", stem, byte_count);
                            }
                            if text_layer {
                                "已保存".into()
                            } else {
                                "已保存（纯图片版：文字不可搜索、复制）".into()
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
            _ => {}
        }
    }

    /// The shared PDF-render finish for the unit-pages /
    /// entry-set / index-bar seats: Ok → the dialog + write
    /// （已保存）; TextLoss → the raster-fallback Confirm (the
    /// deck bytes ride it; `flavor` picks the 这份稿件 /
    /// 这份索引 wording, both seats' bodies verbatim).
    fn finish_pdf_render(
        &mut self,
        report: &Value,
        stem: &str,
        text_layer: bool,
        flavor: &str,
    ) {
        match report.get("render").and_then(|v| v.as_str()) {
            Some("ok") => {
                let Some(bytes) = report
                    .get("bytes_b64")
                    .and_then(|v| v.as_str())
                    .and_then(|d| b64d(d).ok())
                else {
                    return;
                };
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(format!("{stem}.pdf"))
                    .save_file()
                {
                    self.msg = match std::fs::write(path, bytes) {
                        Ok(()) => {
                            if flavor == "slides-check" && !text_layer {
                                "已保存（纯图片版：文字不可搜索、复制）".into()
                            } else {
                                tr("已保存").to_string()
                            }
                        }
                        Err(e) => format!("保存 PDF 失败：{e}"),
                    };
                }
            }
            Some("text_loss") => {
                let count = i(report, "count");
                let sample = s(report, "sample");
                if !text_layer {
                    self.msg = format!(
                        "导出 PDF 失败：{count} 个字没有覆盖字体（首个：{sample}），纯图片导出也保留不了这些文字，已取消导出"
                    );
                    return;
                }
                let deck = report
                    .get("deck_b64")
                    .and_then(|v| v.as_str())
                    .and_then(|d| b64d(d).ok())
                    .unwrap_or_default();
                let body = if flavor == "index" {
                    craft_i18n::fmt(
                        tr("这份索引有 {count} 个字没有覆盖字体（首个：{sample}），带文本层导出会让这些文字在 PDF 里丢失。改用纯图片导出可以继续：版面不变，但文字不可搜索、复制。"),
                        &[("count", &count.to_string()), ("sample", &sample)],
                    )
                } else {
                    craft_i18n::fmt(
                        tr("这份稿件有 {count} 个字没有覆盖字体（首个：{sample}），带文本层导出会让这些文字在 PDF 里丢失。改用纯图片导出可以继续：版面不变，但文字不可搜索、复制。"),
                        &[("count", &count.to_string()), ("sample", &sample)],
                    )
                };
                self.overlays.push(Overlay::Confirm(ConfirmState {
                    title: "导出 PDF".into(),
                    body,
                    confirm_label: "纯图片导出".into(),
                    danger: false,
                    action: ConfirmAction::PdfRasterFallback {
                        deck,
                        form: "slides".to_string(),
                        page: None,
                        stem: stem.to_string(),
                        ledger: None,
                    },
                }));
            }
            _ => {}
        }
    }

    /// The wall batch's per-step bookkeeping (the sync
    /// export_batch_step tail, verbatim): one file's failure
    /// never stops the rest; the last step lands the summary.
    pub(super) fn finish_batch_step(&mut self, label: String, result: Result<(), String>) {
        let (done, total, finished) = {
            let Some(batch) = self.export_batch.as_mut() else {
                return;
            };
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

/// The production worker body (TM): the sync producers,
/// ported leg for leg. Local assembly reads `snap.local`
/// (the very LocalStore the sync seats read); remote legs go
/// through the reqwest engine (Rest) or the Work channel
/// (exec_work_once — the local dispatch / REST fallback seat,
/// whose error strings are the sync call_work strings).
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
        ProduceJob::DeckPptx { item_id } => {
            match deck_bytes(&client, &snap, &item_id, true, &mut knocked).await {
                Ok((bytes, pages)) => {
                    json!({ "bytes_b64": b64e(&bytes), "page_count": pages })
                }
                Err(e) => json!({ "error": e }),
            }
        }
        ProduceJob::DeckPdf { item_id } => {
            match deck_pdf(&client, &snap, &item_id, &mut knocked).await {
                Ok(bytes) => json!({ "bytes_b64": b64e(&bytes) }),
                Err(e) => json!({ "error": e }),
            }
        }
        ProduceJob::ShowroomExport { item_id } => {
            let r = client
                .call(
                    &snap.server,
                    snap.token.as_deref(),
                    "POST",
                    &format!("/v1/showroom/{item_id}/export"),
                    Some(json!({ "kind": "personal" })),
                )
                .await;
            knocked = true;
            match r {
                Ok(v) => match v.get("data_base64").and_then(|x| x.as_str()) {
                    Some(data) => match b64d(data) {
                        Ok(bytes) => json!({ "bytes_b64": b64e(&bytes) }),
                        Err(_) => json!({ "nodata": true }),
                    },
                    None => json!({ "nodata": true }),
                },
                Err(f) => json!({ "error": f.into_string() }),
            }
        }
        ProduceJob::ShowroomPdfServer {
            item_id,
            form,
            page,
        } => {
            let mut body = json!({ "kind": "personal", "form": form });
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
                        Ok(bytes) => json!({ "bytes_b64": b64e(&bytes) }),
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
        ProduceJob::IndexBytes {
            index_id,
            branch,
            kind,
            include_notes,
        } => {
            match index_bytes(&client, &snap, &index_id, &branch, &kind, include_notes, &mut knocked)
                .await
            {
                Ok((v, bytes, pages)) => {
                    let _ = v;
                    json!({ "bytes_b64": b64e(&bytes), "page_count": pages })
                }
                Err(e) => json!({ "error": e }),
            }
        }
        ProduceJob::IndexPdf {
            index_id,
            branch,
            include_notes,
        } => {
            match index_bytes(&client, &snap, &index_id, &branch, "personal", include_notes, &mut knocked)
                .await
            {
                Ok((_, bytes, _)) => render_report(&bytes, "slides", None, true),
                Err(e) => json!({ "error": e }),
            }
        }
        ProduceJob::UnitPages { specs, pdf } => {
            match unit_pages_bytes(&client, &snap, &specs, &mut knocked).await {
                Ok((bytes, pages)) => {
                    if pdf {
                        render_report(&bytes, "slides", None, true)
                    } else {
                        json!({ "bytes_b64": b64e(&bytes), "page_count": pages })
                    }
                }
                Err(e) => json!({ "error": e }),
            }
        }
        ProduceJob::EntrySet {
            pages,
            include_notes,
            pdf,
        } => {
            match entry_set_bytes(&client, &snap, &pages, include_notes, &mut knocked).await {
                Ok((bytes, pages_n)) => {
                    if pdf {
                        render_report(&bytes, "slides", None, true)
                    } else {
                        json!({ "bytes_b64": b64e(&bytes), "page_count": pages_n })
                    }
                }
                Err(e) => json!({ "error": e }),
            }
        }
        ProduceJob::ShareAcquire {
            subject,
            upload,
            named,
            title,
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
                            crate::share_dialogs::ShareSubject::Index { .. } => "index",
                            crate::share_dialogs::ShareSubject::ModuleIndex { .. } => {
                                "index"
                            }
                            crate::share_dialogs::ShareSubject::Version { .. } => "version",
                            crate::share_dialogs::ShareSubject::Product { .. } => "product",
                            // Canonical module subjects (line
                            // XT-4) ride the link form too; the
                            // server validates the kind label
                            // against its fixed set, so each
                            // takes the label of its nearest
                            // seated analog: one whole version
                            // is a "version", picked pages are
                            // "pages", and several versions
                            // concatenated into one file are a
                            // "deck".
                            crate::share_dialogs::ShareSubject::ModuleVersion { .. } => "version",
                            crate::share_dialogs::ShareSubject::ModuleVersions { .. } => "deck",
                            crate::share_dialogs::ShareSubject::ModulePages { .. } => "pages",
                        };
                        let file_name =
                            format!("{}.pptx", sanitize_file_stem(&title));
                        let r = client
                            .call(
                                &snap.server,
                                snap.token.as_deref(),
                                "POST",
                                "/v1/link-shares",
                                Some(json!({
                                    "title": title,
                                    "kind": kind,
                                    "file_name": file_name,
                                    "data_base64": b64e(&bytes),
                                })),
                            )
                            .await;
                        knocked = true;
                        match r {
                            Ok(response) => {
                                report["link"] = json!(s(&response, "link"));
                                report["token"] = json!(s(&response, "token"));
                            }
                            Err(f) => {
                                report["upload_error"] = json!(f.into_string());
                            }
                        }
                    }
                    report
                }
                Err(e) => json!({ "error": e }),
            }
        }
        ProduceJob::LinkClaim { token } => {
            let r = client
                .call(
                    &snap.server,
                    snap.token.as_deref(),
                    "POST",
                    "/v1/link-shares/claim",
                    Some(json!({ "token": token })),
                )
                .await;
            knocked = true;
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
                                    .and_then(|_| std::fs::write(&path, &bytes))
                                {
                                    Ok(()) => json!({
                                        "title": title,
                                        "path": path.display().to_string(),
                                    }),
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
    let path = crate::canon_present::presentation_fetch_path(item_id, "");
    let payload = client
        .call(&snap.server, snap.token.as_deref(), "GET", &path, None)
        .await
        .map_err(|f| f.into_string())?;
    let (manifest, files) =
        crate::canon_present::fetch_bundle_from_wire(&payload)?;
    let landing = local.land_canon_presentation(&manifest, &files)?;
    let row = local.save_canonical_showroom_copy(title, "", &landing.index_id)?;
    Ok(json!({
        "item_id": s(&row, "id"),
        "title": s(&row, "title"),
    }))
}

/// deck_pptx_bytes' port: the LocalStore assembly first
/// (its failure only logs, exactly like the sync seat), the
/// server export as the fallback.
async fn deck_bytes(
    client: &RemoteClient,
    snap: &RouteSnap,
    item_id: &str,
    include_notes: bool,
    knocked: &mut bool,
) -> Result<(Vec<u8>, i64), String> {
    if let Some(local) = &snap.local {
        match local.assemble_showroom_deck(item_id, include_notes) {
            Some(Ok(pair)) => return Ok(pair),
            Some(Err(e)) => {
                eprintln!("[qimu] 本地组装稿件失败，回退服务端导出：{e}");
            }
            None => {}
        }
    }
    let v = client
        .call(
            &snap.server,
            snap.token.as_deref(),
            "POST",
            &format!("/v1/showroom/{item_id}/export"),
            Some(json!({ "kind": "personal" })),
        )
        .await
        .map_err(|f| f.into_string())?;
    *knocked = true;
    let data = v
        .get("data_base64")
        .and_then(|x| x.as_str())
        .ok_or_else(|| tr("服务端未返回导出数据").to_string())?;
    let bytes = b64d(data)?;
    Ok((bytes, i(&v, "page_count")))
}

/// deck_pdf_bytes' port (the batch discipline: a local
/// TextLoss is this item's error string, never a prompt).
async fn deck_pdf(
    client: &RemoteClient,
    snap: &RouteSnap,
    item_id: &str,
    knocked: &mut bool,
) -> Result<Vec<u8>, String> {
    if let Some(local) = &snap.local {
        match local.assemble_showroom_deck(item_id, false) {
            Some(Ok((deck, _))) => {
                return match local_render::export_pdf(&deck, "slides", None, true) {
                    Ok(bytes) => Ok(bytes),
                    Err(local_render::PdfFail::TextLoss { count, sample }) => {
                        Err(text_loss_error(count, &sample))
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
    let v = client
        .call(
            &snap.server,
            snap.token.as_deref(),
            "POST",
            &format!("/v1/showroom/{item_id}/export-pdf"),
            Some(json!({ "kind": "personal", "form": "slides" })),
        )
        .await
        .map_err(|f| f.into_string())?;
    *knocked = true;
    let data = v
        .get("data_base64")
        .and_then(|x| x.as_str())
        .ok_or_else(|| tr("服务端未返回导出数据").to_string())?;
    b64d(data)
}

/// index_pptx_bytes' port (the Work leg through
/// exec_work_once). Returns the raw response beside the
/// decoded pair (the IndexFile finish reads page_count).
async fn index_bytes(
    client: &RemoteClient,
    snap: &RouteSnap,
    index_id: &str,
    branch: &str,
    kind: &str,
    include_notes: bool,
    knocked: &mut bool,
) -> Result<(Value, Vec<u8>, i64), String> {
    let body = json!({
        "branch": branch,
        "kind": kind,
        "include_notes": include_notes,
    });
    let (k, r) = exec_work_once(
        client,
        snap,
        "POST",
        &format!("/v1/indexes/{index_id}/export"),
        Some(&body),
    )
    .await;
    *knocked |= k;
    let v = r.map_err(|f| f.into_string())?;
    let data = v
        .get("data_base64")
        .and_then(|x| x.as_str())
        .ok_or_else(|| tr("服务端未返回导出数据").to_string())?;
    let bytes = b64d(data)?;
    let pages = v.get("page_count").and_then(|x| x.as_i64()).unwrap_or(0);
    Ok((v, bytes, pages))
}

/// unit_pages_pptx_bytes' port.
async fn unit_pages_bytes(
    client: &RemoteClient,
    snap: &RouteSnap,
    specs: &[crate::local_dispatch::UnitPagesSpec],
    knocked: &mut bool,
) -> Result<(Vec<u8>, i64), String> {
    if let Some(local) = &snap.local {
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
    let body = json!({
        "targets": targets,
        "kind": "personal",
        "include_notes": true,
    });
    let (k, r) = exec_work_once(client, snap, "POST", "/v1/units/export-pages", Some(&body)).await;
    *knocked |= k;
    let v = r.map_err(|f| f.into_string())?;
    let data = v
        .get("data_base64")
        .and_then(|x| x.as_str())
        .ok_or_else(|| tr("服务端未返回导出数据").to_string())?;
    let bytes = b64d(data)?;
    let pages = v.get("page_count").and_then(|x| x.as_i64()).unwrap_or(0);
    Ok((bytes, pages))
}

/// entry_set_pptx_bytes' port.
async fn entry_set_bytes(
    client: &RemoteClient,
    snap: &RouteSnap,
    pages: &[crate::local_dispatch::EntrySetPage],
    include_notes: bool,
    knocked: &mut bool,
) -> Result<(Vec<u8>, i64), String> {
    if let Some(local) = &snap.local {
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
    let body = json!({
        "entries": entries,
        "kind": "personal",
        "include_notes": include_notes,
    });
    let (k, r) = exec_work_once(client, snap, "POST", "/v1/units/export-entries", Some(&body)).await;
    *knocked |= k;
    let v = r.map_err(|f| f.into_string())?;
    let data = v
        .get("data_base64")
        .and_then(|x| x.as_str())
        .ok_or_else(|| tr("服务端未返回导出数据").to_string())?;
    let bytes = b64d(data)?;
    let pages_n = v.get("page_count").and_then(|x| x.as_i64()).unwrap_or(0);
    Ok((bytes, pages_n))
}

/// load_unit_version_deck's port (the share family's
/// version loader): the LocalStore assembly, else the Work
/// fragment leg with the payload's scripts written back.
async fn version_deck(
    client: &RemoteClient,
    snap: &RouteSnap,
    version: &Value,
    knocked: &mut bool,
) -> Result<(Vec<u8>, i64), String> {
    let version_id = s(version, "id");
    let local_outcome = snap
        .local
        .as_ref()
        .and_then(|l| l.assemble_version_deck(&version_id));
    match local_outcome {
        Some(Ok(v)) => Ok(v),
        Some(Err(e)) => Err(e),
        None => {
            let path = format!("/v1/versions/{version_id}/fragment");
            let (k, r) = exec_work_once(client, snap, "GET", &path, None).await;
            *knocked |= k;
            let resp = r.map_err(|f| f.into_string())?;
            let data = resp
                .get("data_base64")
                .and_then(|x| x.as_str())
                .ok_or_else(|| "片段响应缺少数据".to_string())?;
            let raw = b64d(data).map_err(|_| "片段数据损坏".to_string())?;
            let scripts: Vec<String> = version
                .get("scripts")
                .and_then(|x| x.as_array())
                .map(|arr| {
                    arr.iter()
                        .map(|t| t.as_str().unwrap_or("").to_string())
                        .collect()
                })
                .unwrap_or_default();
            let bytes = if scripts.iter().any(|t| !t.is_empty()) {
                match qimu_core::pptx::Package::load(&raw) {
                    Ok(mut pkg) => {
                        for (slot, script) in scripts.iter().enumerate() {
                            if !script.is_empty() {
                                qimu_core::pptx::set_notes_text(&mut pkg, slot, script);
                            }
                        }
                        pkg.to_bytes().unwrap_or(raw)
                    }
                    Err(_) => raw,
                }
            } else {
                raw
            };
            Ok((bytes, i(version, "page_count")))
        }
    }
}

/// share_link_bytes' port (Item subjects): the LocalStore
/// assembly, else the server export.
async fn share_item_bytes(
    client: &RemoteClient,
    snap: &RouteSnap,
    item_id: &str,
    knocked: &mut bool,
) -> Result<Vec<u8>, String> {
    if let Some(local) = &snap.local {
        match local.assemble_showroom_deck(item_id, true) {
            Some(Ok((bytes, _))) => return Ok(bytes),
            Some(Err(e)) => {
                eprintln!("[qimu] 本地组装分享稿件失败，回退服务端导出：{e}");
            }
            None => {}
        }
    }
    let v = client
        .call(
            &snap.server,
            snap.token.as_deref(),
            "POST",
            &format!("/v1/showroom/{item_id}/export"),
            Some(json!({ "kind": "personal" })),
        )
        .await
        .map_err(|f| f.into_string())?;
    *knocked = true;
    let data = v
        .get("data_base64")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "服务端导出未返回文件内容".to_string())?;
    b64d(data)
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
    match snap
        .local
        .as_ref()
        .and_then(|l| l.assemble_product_material_deck("module_version", version_id))
    {
        Some(Ok((bytes, _))) => Ok(bytes),
        Some(Err(e)) => Err(e),
        None => Err("本地库未打开".to_string()),
    }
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
    let mut singles: Vec<qimu_core::pptx::Package> = Vec::new();
    for version_id in version_ids {
        let bytes = share_module_version_bytes_w(snap, version_id).await?;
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
        return Err("没有可分享的页面".into());
    }
    let assembled = qimu_core::assemble::assemble(&singles)
        .map_err(|e| format!("组装演示失败：{e}"))?;
    assembled.to_bytes().map_err(|e| format!("{e}"))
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
    if slots.is_empty() {
        return Err("没有可分享的页面".into());
    }
    let bytes = share_module_version_bytes_w(snap, version_id).await?;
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

/// share_index_bytes' port: the LocalStore assembly (its
/// failure is terminal, the sync seat's discipline), else
/// the Work export leg.
async fn share_index_bytes_w(
    client: &RemoteClient,
    snap: &RouteSnap,
    index_id: &str,
    branch: &str,
    knocked: &mut bool,
) -> Result<Vec<u8>, String> {
    let local_outcome = snap
        .local
        .as_ref()
        .and_then(|l| l.assemble_index_deck(index_id, branch));
    match local_outcome {
        Some(Ok((bytes, _))) => Ok(bytes),
        Some(Err(e)) => Err(e),
        None => {
            let body = json!({
                "branch": branch,
                "kind": "personal",
                "include_notes": true,
            });
            let (k, r) = exec_work_once(
                client,
                snap,
                "POST",
                &format!("/v1/indexes/{index_id}/export"),
                Some(&body),
            )
            .await;
            *knocked |= k;
            let resp = r.map_err(|f| f.into_string())?;
            let data = resp
                .get("data_base64")
                .and_then(|x| x.as_str())
                .ok_or_else(|| "导出响应缺少稿件数据".to_string())?;
            b64d(data).map_err(|_| "导出数据损坏".to_string())
        }
    }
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
    if let Some(local) = &snap.local {
        match local.assemble_product_material_deck(ref_kind, ref_id) {
            Some(Ok((bytes, _))) => return Ok(bytes),
            Some(Err(e)) => {
                eprintln!("[qimu] 本地组装 canonical 材料失败，回退服务端导出：{e}");
            }
            None => {}
        }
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
    let data = v
        .get("data_base64")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "服务端导出未返回文件内容".to_string())?;
    b64d(data)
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
    if let Some(local) = &snap.local {
        match local.assemble_product_material_deck("module_index", index_id) {
            Some(Ok((bytes, _))) => return Ok(bytes),
            Some(Err(e)) => {
                eprintln!("[qimu] 本地组装 canonical 索引失败，回退服务端导出：{e}");
            }
            None => {}
        }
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
    let data = v
        .get("data_base64")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "服务端导出未返回文件内容".to_string())?;
    b64d(data)
}

/// The share family's acquisition, ported subject by
/// subject (the sync acquirers' bodies, leg for leg).
/// Returns the bytes and the subject's display title (the
/// external-open doors' return).
///
/// P4 twin note: the sync seat (share_dialogs.rs's
/// share_*_bytes family over present/hosted.rs's
/// load_unit_version_deck) is still live for the inline
/// consumers; the two seats were audited leg-for-leg
/// equivalent at P4 (2026-12-03) — transport seat and this
/// title return are the only differences. Any change to
/// acquisition semantics must land in BOTH seats in the
/// same change.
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
            if pages.is_empty() {
                return Err("没有可分享的页面".into());
            }
            let mut decks: std::collections::HashMap<String, qimu_core::pptx::Package> =
                std::collections::HashMap::new();
            let mut singles = Vec::with_capacity(pages.len());
            for page in pages {
                if !decks.contains_key(&page.version_id) {
                    let version = json!({ "id": page.version_id });
                    let (bytes, _) = version_deck(client, snap, &version, knocked).await?;
                    let pkg = qimu_core::pptx::Package::load(&bytes)
                        .map_err(|e| format!("无法读取模块版本：{e}"))?;
                    decks.insert(page.version_id.clone(), pkg);
                }
                let full = decks.get(&page.version_id).expect("version deck loaded");
                let single = qimu_core::pptx::split_one(full, page.slot)
                    .map_err(|e| format!("无法提取第 {} 页：{e}", page.slot + 1))?;
                singles.push(single);
            }
            let mut assembled = qimu_core::assemble::assemble(&singles)?;
            for (slot, page) in pages.iter().enumerate() {
                if !page.note.is_empty() {
                    qimu_core::pptx::set_notes_text(&mut assembled, slot, &page.note);
                }
            }
            let bytes = assembled.to_bytes().map_err(|e| format!("{e}"))?;
            Ok((bytes, title.clone()))
        }
        ShareSubject::Index {
            title,
            index_id,
            branch,
            ..
        } => {
            let bytes =
                share_index_bytes_w(client, snap, index_id, branch, knocked).await?;
            Ok((bytes, title.clone()))
        }
        ShareSubject::ModuleIndex {
            title, index_id, ..
        } => {
            let bytes =
                share_module_index_bytes_w(client, snap, index_id, knocked).await?;
            Ok((bytes, title.clone()))
        }
        ShareSubject::Version {
            title,
            version,
            only_page,
            ..
        } => {
            let (bytes, _) = version_deck(client, snap, version, knocked).await?;
            let bytes = match only_page {
                None => bytes,
                Some(page) => {
                    let pkg = qimu_core::pptx::Package::load(&bytes)
                        .map_err(|e| format!("无法读取单页：{e}"))?;
                    let single = qimu_core::pptx::split_one(&pkg, *page)
                        .map_err(|e| format!("无法提取第 {} 页：{e}", page + 1))?;
                    single.to_bytes().map_err(|e| format!("{e}"))?
                }
            };
            Ok((bytes, title.clone()))
        }
        ShareSubject::Product {
            title, product_id, ..
        } => {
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
                    "module_index" | "module_version" => {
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
                let pkg = qimu_core::pptx::Package::load(&bytes)
                    .map_err(|e| format!("无法读取材料稿件：{e}"))?;
                let count = qimu_core::pptx::slides(&pkg)
                    .map_err(|e| format!("无法读取材料稿件：{e}"))?
                    .len();
                for slot in 0..count {
                    singles.push(
                        qimu_core::pptx::split_one(&pkg, slot).map_err(|e| {
                            format!("无法提取材料第 {} 页：{e}", slot + 1)
                        })?,
                    );
                }
            }
            if singles.is_empty() {
                return Err("产品暂无可分享的 PPT 材料，请先添加演示或索引".into());
            }
            let assembled = qimu_core::assemble::assemble(&singles)?;
            let bytes = assembled.to_bytes().map_err(|e| format!("{e}"))?;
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
