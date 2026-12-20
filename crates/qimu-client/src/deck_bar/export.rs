//! 导出组装：墙 / 索引 / 单元三路导出的字节生成与批量导出步进。

use crate::*;
use super::*;
use crate::produce::{ExportBytesOrigin, PptxEstimateSource};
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
        /// Byte provenance for image-quality routing: organization
        /// bytes are planned no-register and never judged by this
        /// library's lineage (produce/local_store seat).
        origin: ExportBytesOrigin,
    },
    RemoteIndex { id: String, title: String, selection: Value },
    /// One organization module version: the server quality leg
    /// owns its lineage/registry, so neither the estimate nor
    /// the export plans organization bytes locally.
    RemoteVersion {
        version_id: String,
        stem: String,
        language: Option<String>,
    },
    // 产品选中不再提供一键聚合导出（裁定 2026-12-20 第 4 项）：
    // 底栏按钮保留但不因产品选中启用，产品目标与产品预估入口
    // 一并撤下；produce 侧行为由 C 线删除。
}

pub(crate) struct PptxExportDialog {
    target: PptxExportTarget,
    estimate: PptxEstimateUi,
    /// 只剩原图 / 220 / 150 三档（裁定 2026-12-20 第 8 项：
    /// 不允许自定义、取消 96 档）。
    quality: ExportImageQuality,
    /// 旧偏好是 96 / 自定义时回落原图并在弹窗内明示（不静默改档）。
    legacy_quality_notice: bool,
}

/// 导出品质偏好在 client-settings.json 里的键。值域只认
/// "original" / "220" / "150"；历史写入的 "96" / "custom:<ppi>"
/// 读到时回落原图并置提示标记，首次（无偏好）默认原图。
pub(crate) const EXPORT_QUALITY_PREF_KEY: &str = "export_image_quality";

pub(crate) fn parse_export_quality_pref(raw: Option<&str>) -> (ExportImageQuality, bool) {
    match raw {
        None | Some("original") => (ExportImageQuality::Original, false),
        Some("220") => (ExportImageQuality::Ppi220, false),
        Some("150") => (ExportImageQuality::Ppi150, false),
        // 96 / custom:* / 其它旧值：回落原图，界面可见提示。
        Some(_) => (ExportImageQuality::Original, true),
    }
}

fn export_quality_pref_value(quality: ExportImageQuality) -> &'static str {
    match quality {
        ExportImageQuality::Ppi220 => "220",
        ExportImageQuality::Ppi150 => "150",
        _ => "original",
    }
}

fn load_export_quality_pref() -> (ExportImageQuality, bool) {
    let settings = client_settings();
    parse_export_quality_pref(settings[EXPORT_QUALITY_PREF_KEY].as_str())
}

fn save_export_quality_pref(quality: ExportImageQuality) {
    save_client_settings(json!({ EXPORT_QUALITY_PREF_KEY: export_quality_pref_value(quality) }));
}

pub(crate) fn export_quality_label(quality: ExportImageQuality) -> &'static str {
    match quality {
        ExportImageQuality::Ppi220 => tr("高清 220 PPI"),
        ExportImageQuality::Ppi150 => tr("标准 150 PPI"),
        _ => tr("原始品质"),
    }
}

#[cfg(test)]
#[test]
fn export_quality_pref_first_run_original_and_legacy_falls_back_with_notice() {
    assert_eq!(parse_export_quality_pref(None), (ExportImageQuality::Original, false));
    assert_eq!(parse_export_quality_pref(Some("220")), (ExportImageQuality::Ppi220, false));
    assert_eq!(parse_export_quality_pref(Some("150")), (ExportImageQuality::Ppi150, false));
    assert_eq!(parse_export_quality_pref(Some("96")), (ExportImageQuality::Original, true));
    assert_eq!(parse_export_quality_pref(Some("custom:180")), (ExportImageQuality::Original, true));
}

#[derive(Default)]
struct PptxEstimateUi {
    quality: Option<ExportImageQuality>,
    pending: Option<u64>,
    result: Option<Result<PptxSizeEstimate, String>>,
}

/// 老服务端没有 export-estimate 端点时回 404/405/501 或原文
/// 透传；弹窗只给人话，不把 HTTP 原文甩给用户（audit-3 低 4）。
pub(crate) fn humanize_estimate_error(error: &str) -> String {
    let lower = error.to_ascii_lowercase();
    if lower.contains("404")
        || lower.contains("405")
        || lower.contains("501")
        || lower.contains("export-estimate")
        || lower.contains("not found")
    {
        return tr("服务端版本较旧，不支持体积预估；仍可直接导出，或更新服务端后重试。").to_string();
    }
    if lower.contains("429") || lower.contains("too many") {
        return tr("预估请求太频繁，请稍后再试；仍可直接导出。").to_string();
    }
    error.to_string()
}

impl PptxEstimateUi {
    /// 换档即失效：旧结果清掉，旧请求号作废（迟到结果按号
    /// 丢弃）；返回被取消的请求号，调用方据此发取消信号给
    /// produce 作业（App::cancel_pptx_estimate，C 线实现）。
    fn select_quality(&mut self, quality: ExportImageQuality) -> Option<u64> {
        if self.quality != Some(quality) {
            self.quality = Some(quality);
            self.result = None;
            return self.pending.take();
        }
        None
    }

    /// 关弹窗 / 开始导出时取消在飞预估并作废结果。
    fn cancel_pending(&mut self) -> Option<u64> {
        self.result = None;
        self.pending.take()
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

    fn ui(&self, ui: &mut egui::Ui) -> bool {
        let busy = self.pending.is_some();
        let request = ui.horizontal(|ui| {
            let clicked = ui.add_enabled(
                !busy && self.quality.is_some(),
                egui::Button::new(tr("预估导出大小")),
            ).clicked();
            if busy {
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
                    ui.label(craft_i18n::fmt(
                        tr("其中 {n} 张图片此前已压缩，导出时沿用现有画质，未放大。"),
                        &[("n", &estimate.image_quality_degraded.to_string())],
                    ));
                }
                // 安全识别保留：张数 + 原因分类（core 扩展字段，
                // 见 REPORT 对接点 A-3）。
                let kept: usize = estimate.safety_kept_reasons.iter().map(|(_, n)| *n).sum();
                if kept > 0 {
                    ui.label(safety_kept_notice(&estimate.safety_kept_reasons));
                }
            }
            Some(Err(error)) => {
                ui.label(format!(
                    "{}：{}",
                    tr("未能估算导出大小"),
                    humanize_estimate_error(error)
                ));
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
            Self::Canonical { bytes, origin, .. } => PptxEstimateSource::Canonical {
                bytes: Arc::clone(bytes),
                origin: *origin,
            },
            Self::RemoteIndex { id, selection, .. } => PptxEstimateSource::RemoteIndex {
                id: id.clone(),
                selection: selection.clone(),
            },
            Self::RemoteVersion { version_id, language, .. } => {
                PptxEstimateSource::RemoteVersion {
                    version_id: version_id.clone(),
                    language: language.clone(),
                }
            }
        }
    }
}

static PPTX_ESTIMATE_ID: AtomicU64 = AtomicU64::new(1);

/// degraded 全站统一按「张」计（audit-1 L3：批量曾按文件数、
/// 产品曾只有有/无）。produce 落地处调用本函数拼完成提示。
pub(crate) fn image_quality_notice(degraded: usize) -> String {
    if degraded == 0 {
        return String::new();
    }
    craft_i18n::fmt(tr("。其中 {n} 张图片此前已压缩，沿用现有品质，未放大。"), &[("n", &degraded.to_string())])
}

/// 安全识别保留报告：总张数 + 原因分类逐项（原因文案由 core
/// 给出人话短句，客户端只拼数）。空集返回空串。
pub(crate) fn safety_kept_notice(reasons: &[(String, usize)]) -> String {
    let total: usize = reasons.iter().map(|(_, n)| *n).sum();
    if total == 0 {
        return String::new();
    }
    let detail = reasons
        .iter()
        .filter(|(_, n)| *n > 0)
        .map(|(reason, n)| {
            craft_i18n::fmt(
                tr("{reason} {n} 张"),
                &[("reason", reason.as_str()), ("n", &n.to_string())],
            )
        })
        .collect::<Vec<_>>()
        .join(tr("、"));
    craft_i18n::fmt(
        tr("。另有 {total} 张图片因安全识别保持原样（{detail}）。"),
        &[("total", &total.to_string()), ("detail", &detail)],
    )
}

/// 导出完成提示的完整版：degraded（张）+ 安全识别保留（张+原因）。
/// produce.rs 落地处应改调本函数（C 线，见 REPORT 对接点 C-2）。
pub(crate) fn image_quality_notice_full(
    degraded: usize,
    safety_kept_reasons: &[(String, usize)],
) -> String {
    let mut notice = image_quality_notice(degraded);
    notice.push_str(&safety_kept_notice(safety_kept_reasons));
    notice
}

/// PDF 无品质选择：明示原图渲染、不套品质档；degraded 诚实
/// 按张报（服务端 PDF 响应已带 degraded，produce 落地拼此句）。
pub(crate) fn pdf_quality_notice(degraded: usize) -> String {
    let mut notice = tr("。PDF 按原图渲染，不套用图片品质档位。").to_string();
    notice.push_str(&image_quality_notice(degraded));
    notice
}

impl App {
    pub(crate) fn begin_pptx_export(&mut self, target: PptxExportTarget) {
        if self.pptx_export.is_some() {
            // 弹窗占用时新点击不静默吞（audit-2 低 10）：替换为
            // 新目标、作废旧预估并取消在飞预估，界面明示已切换。
            // 先取请求号并释放 pptx_export 的可变借用，再发取消
            // 信号（cancel_pptx_estimate 同样要 &mut self），最后
            // 改目标——顺序与语义不变，只拆借用（E0499）。
            let request_id = self
                .pptx_export
                .as_mut()
                .and_then(|open| open.estimate.cancel_pending());
            if let Some(request_id) = request_id {
                self.cancel_pptx_estimate(request_id);
            }
            if let Some(open) = &mut self.pptx_export {
                open.target = target;
                open.estimate = PptxEstimateUi::default();
            }
            self.msg = tr("导出弹窗已切换到新选择的对象，之前的预估已作废。").to_string();
            return;
        }
        let (quality, legacy_quality_notice) = load_export_quality_pref();
        self.pptx_export = Some(PptxExportDialog {
            target,
            estimate: PptxEstimateUi::default(),
            quality,
            legacy_quality_notice,
        });
    }

    pub(crate) fn pptx_export_ui(&mut self, ctx: &egui::Context) {
        use ExportImageQuality::*;
        let Some(mut request) = self.pptx_export.take() else {
            return;
        };
        let mut start = false;
        let mut estimate = false;
        let quality_before = request.quality;
        let dialog = crate::modal_kit::show(
            ctx,
            crate::modal_kit::ModalSpec::new(
                egui::Id::new("pptx_export_image_quality"),
                tr("导出 PPTX：图片品质"),
                ChromeIcon::Export,
            )
            .width(420.0),
            |ui| {
                if request.legacy_quality_notice {
                    ui.label(
                        egui::RichText::new(tr(
                            "上次的导出档位（96 PPI / 自定义）已取消，本次已回落为原始品质；请选择 220 或 150 PPI，或保持原始品质。",
                        ))
                        .strong()
                        .color(palette_color(CHIP_ORANGE_FG)),
                    );
                    ui.add_space(6.0);
                }
                // 当前档醒目：选中项加粗 + 顶部当前选择行。
                ui.label(
                    egui::RichText::new(craft_i18n::fmt(
                        tr("当前选择：{quality}"),
                        &[("quality", export_quality_label(request.quality))],
                    ))
                    .strong(),
                );
                for quality in [Original, Ppi220, Ppi150] {
                    let label = export_quality_label(quality);
                    let text = if request.quality == quality {
                        egui::RichText::new(label).strong()
                    } else {
                        egui::RichText::new(label)
                    };
                    ui.radio_value(&mut request.quality, quality, text);
                }
                ui.label(tr("原始品质使用当前页面中的图片，不恢复历史原图。其他档位按需压缩 JPEG，保留 PNG、裁剪图和组合内图片。"));
                ui.label(tr("优先复用合格的压缩副本，否则按需生成；无法安全压缩的图片保持不变，完成后会报告保留张数与原因。"));
                estimate = request.estimate.ui(ui);
                ui.horizontal(|ui| {
                    start = ui.button(tr("导出")).clicked();
                    if ui.button(tr("取消")).clicked() {
                        ui.close();
                    }
                });
            },
        );
        if request.quality != quality_before {
            // 记住上次选择（选档即存，取消弹窗也保留）；旧档
            // 提示随用户改选消失。换档作废预估并取消在飞作业。
            save_export_quality_pref(request.quality);
            request.legacy_quality_notice = false;
            if let Some(request_id) = request.estimate.select_quality(request.quality) {
                self.cancel_pptx_estimate(request_id);
            }
        } else if let Some(request_id) = request.estimate.select_quality(request.quality) {
            self.cancel_pptx_estimate(request_id);
        }
        if start {
            let quality = request.quality;
            save_export_quality_pref(quality);
            if let Some(request_id) = request.estimate.cancel_pending() {
                self.cancel_pptx_estimate(request_id);
            }
            match request.target {
                PptxExportTarget::Showroom(item) => self.save_showroom_pptx(&item, quality),
                PptxExportTarget::WallBatch(items) => self.start_wall_export(items, "pptx", quality),
                PptxExportTarget::Canonical { bytes, stem, ledger, origin } => {
                    if let Err(e) = self.submit_produce(
                        RemoteKind::ProducePptx,
                        "canonical-pptx",
                        ProduceJob::CanonicalPptx {
                            bytes,
                            image_quality: quality,
                            origin,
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
                PptxExportTarget::RemoteVersion { version_id, stem, language } => {
                    if let Err(e) = self.submit_produce(
                        RemoteKind::ProducePptx,
                        &format!("version-pptx:{version_id}"),
                        ProduceJob::RemoteVersionPptx {
                            version_id,
                            language,
                            image_quality: quality,
                        },
                        ProduceCtx::PptxExport { title: stem, ledger: None },
                    ) {
                        self.msg = format!("{}：{}", tr("导出失败"), e.into_string());
                    }
                }
            }
        } else if !dialog.should_close() {
            if estimate {
                let quality = request.quality;
                let request_id = PPTX_ESTIMATE_ID.fetch_add(1, Ordering::Relaxed);
                request.estimate.result = None;
                match self.submit_produce(
                    RemoteKind::ProducePptxEstimate,
                    "pptx-estimate",
                    ProduceJob::PptxEstimate {
                        source: request.target.estimate_source(),
                        image_quality: quality,
                        cancel_token: self.pptx_estimate_cancel_token(),
                    },
                    ProduceCtx::PptxEstimate { request_id, quality },
                ) {
                    Ok(()) => request.estimate.pending = Some(request_id),
                    Err(error) => request.estimate.result = Some(Err(error.into_string())),
                }
            }
            self.pptx_export = Some(request);
        } else {
            // 关弹窗：取消在飞预估，结果作废，不占 produce 队列
            // 等后续导出（audit-3 中 3）。
            if let Some(request_id) = request.estimate.cancel_pending() {
                self.cancel_pptx_estimate(request_id);
            }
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
                    self.msg = tr("PDF 按原图渲染，不套用图片品质档位。").to_string();
                    self.export_showroom_pdf(&item, "slides", None)
                }
            }
            return;
        }
        if kind == "pptx" {
            self.begin_pptx_export(PptxExportTarget::WallBatch(items));
        } else {
            // PDF 无品质选择，明示原图渲染、不套品质档。
            self.msg = tr("PDF 按原图渲染，不套用图片品质档位。").to_string();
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
            degraded_images: 0,
            safety_kept_reasons: Vec::new(),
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
            self.finish_batch_step(label, Err(f.into_string()), 0, Vec::new());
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
        // Assembly-panel bytes are assembled from this library's
        // own references, so the origin is Local. Seats holding
        // organization bytes construct the target with their
        // provenance instead (deck_bar/actions.rs).
        self.begin_pptx_export(PptxExportTarget::Canonical {
            bytes: bytes.into(),
            stem: stem.to_owned(),
            ledger: None,
            origin: ExportBytesOrigin::Local,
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
                self.export_saved(&path);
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
        // Top-level tier for the ledger endpoint (explicit field
        // wins over the snapshot copy server-side); the snapshot
        // already carries it from the produce landing.
        if let Some(quality) = snapshot.get("image_quality") {
            body["image_quality"] = quality.clone();
        }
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
        Ok(PptxSizeEstimate { original_bytes: 6000, estimated_bytes: 3000, image_quality_degraded: 0, safety_kept_reasons: Vec::new() })
    }

    #[test]
    fn size_estimate_drops_old_quality_and_old_request() {
        let mut ui = PptxEstimateUi::default();
        ui.select_quality(ExportImageQuality::Original);
        ui.pending = Some(1);
        ui.select_quality(ExportImageQuality::Ppi150);
        ui.select_quality(ExportImageQuality::Original);
        ui.pending = Some(2);
        ui.finish(1, ExportImageQuality::Original, preview());
        assert_eq!(ui.pending, Some(2));
        assert!(ui.result.is_none());
        ui.finish(2, ExportImageQuality::Original, preview());
        assert_eq!(ui.pending, None);
        assert_eq!(ui.result.unwrap().unwrap().estimated_bytes, 3000);
    }
}
