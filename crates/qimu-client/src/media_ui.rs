//! 媒体压缩页（#107，独立视图段顺延；用户裁定 2026-12-02
//! 16:03 定形态、16:11 定语义）：设置「高级功能与备份」加
//! 「媒体压缩」行 + 打开按钮跳入本页。左固定栏 = 状态/格式
//! 过滤与合计；右侧 body_frame 标准框 = 档位 segctl + 全库
//! 图片表（扫描 canonical 页面内容包派生清单，按内容哈希
//! 去重；旧 pages/versions 扫描源已随旧模型退役，VG #22）。
//!
//! 压缩双语义并存（用户 2026-12-02 16:11 裁定）：默认压衍生
//! ——生成压缩衍生并登记，原件、页面指纹与已发布版本零改
//! 动，删登记即回退；同时保留直接压原件——执行前先查受影
//! 响范围，确认框逐字明示受影响页/版本数与「原图将被替
//! 换，但保留可恢复记录」，用户确认后才走核心的原件压缩通路。
//!
//! 本页不直算指纹、不碰片段字节：数据面全部经下方「核心
//! 对接面」一节的适配函数走 qimu-core 的 Store 方法。对接
//! 面与核心线最终形态若有出入，只改那一节（清单见本线
//! REPORT）。设计稿：~/workspace/qimu-mediacompress/DESIGN.md。

use super::*;
use qimu_core::store_media::MediaTier;

/// 可选压缩档位，JPEG 质量由核心统一设置。
pub(super) const MEDIA_TIERS: [(&str, &str); 2] = [
    ("220", "220 高清"),
    ("150", "150 标准"),
];

fn media_tier_label(key: &str) -> String {
    match key {
        "220" => "220 PPI".to_string(),
        "150" => "150 PPI".to_string(),
        _ => tr("未知品质").to_string(),
    }
}

/// 一张图的一份衍生登记（核心登记表的 UI 镜像）。
#[derive(Clone)]
pub(super) struct MediaDerivUi {
    pub(super) tier: String,
    pub(super) format: String,
    pub(super) quality: i64,
    pub(super) derived_bytes: i64,
    pub(super) width: i64,
    pub(super) height: i64,
    pub(super) created_ms: i64,
}

/// 图片表的一行：一张按内容哈希去重后的库内图片。
#[derive(Clone)]
pub(super) struct MediaRowUi {
    pub(super) hash: String,
    pub(super) format: String,
    pub(super) bytes: i64,
    pub(super) width: i64,
    pub(super) height: i64,
    /// 引用数：核心 ref_fragments —— 内容含此图的页面
    /// 实体数（含经版式/母版间接引用，口径在表头下注
    /// 明）。
    pub(super) ref_pages: i64,
    pub(super) max_disp_w_emu: i64,
    pub(super) max_disp_h_emu: i64,
    /// 原件被本功能压过的档位键；空 = 原件未处理。
    pub(super) orig_tier: String,
    /// 原件被压时用的 JPEG 质量（PNG 衍生为 0）。
    pub(super) orig_quality: i64,
    pub(super) derivatives: Vec<MediaDerivUi>,
}

impl MediaRowUi {
    /// Only JPEG is a candidate; the engine makes the content-based decision.
    pub(super) fn compressible(&self) -> bool {
        self.format == "jpeg" && self.orig_quality == 0
    }

    /// Protected formats may still have a legacy copy a user wants to delete.
    fn selectable(&self) -> bool {
        self.compressible() || self.has_derivative()
    }

    /// 不可压的原因短句（置灰行注明用）。
    pub(super) fn skip_reason(&self) -> &'static str {
        match self.format.as_str() {
            "png" => "保留 PNG，保护文字和透明背景",
            "jpeg" => "已压缩，避免再次损失画质",
            "svg" => "矢量图，不压缩",
            "emf" => "矢量图，不压缩",
            "wdp" => "WDP 格式，不压缩",
            "gif" => "动图，不压缩",
            _ => "此格式不压缩",
        }
    }

    pub(super) fn has_derivative(&self) -> bool {
        !self.derivatives.is_empty()
    }

    pub(super) fn orig_compressed(&self) -> bool {
        !self.orig_tier.is_empty()
    }

    /// 冗余度（设计稿 §3）：实际像素 ÷ 按最大显示尺寸 ×
    /// 150ppi 所需像素。无显示尺寸记录时为 None（显示 —）。
    pub(super) fn redundancy(&self) -> Option<f64> {
        if self.max_disp_w_emu <= 0 || self.max_disp_h_emu <= 0 {
            return None;
        }
        let need_w = self.max_disp_w_emu as f64 / 914_400.0 * 150.0;
        let need_h = self.max_disp_h_emu as f64 / 914_400.0 * 150.0;
        let need = need_w * need_h;
        if need <= 0.0 {
            return None;
        }
        Some((self.width as f64 * self.height as f64) / need)
    }

    /// 状态列文案（是否压缩过；唯一出处 = 核心登记，本页
    /// 不探测历史）：原件未处理 / 已压衍生·<档> / 已压原件·<档>。
    pub(super) fn status_text(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.orig_compressed() {
            parts.push(format!("已压原件·{}", media_tier_label(&self.orig_tier)));
        }
        if self.has_derivative() {
            // 多档并存时显示最近生成的档（设计稿 §6）。
            let latest = self
                .derivatives
                .iter()
                .max_by_key(|d| d.created_ms)
                .map(|d| media_tier_label(&d.tier))
                .unwrap_or_default();
            parts.push(format!("已压衍生·{latest}"));
        }
        if parts.is_empty() {
            tr("原件未处理").to_string()
        } else {
            parts.join(" · ")
        }
    }

    /// 品质列文案（设计稿 §3：只显示确切出处的数据）：
    /// 未处理原件 = 无损原件 / JPEG 原件；已压原件 = 其压
    /// 缩参数；衍生参数在「压缩后」列，不在此混列。
    pub(super) fn quality_text(&self) -> String {
        if self.orig_compressed() {
            let tier = media_tier_label(&self.orig_tier);
            if self.orig_quality > 0 {
                return format!("{tier} · JPEG q{}", self.orig_quality);
            }
            return format!("{tier} · PNG");
        }
        match self.format.as_str() {
            "png" => tr("无损原件").to_string(),
            "jpeg" => tr("JPEG 原件").to_string(),
            _ => "—".to_string(),
        }
    }

    /// 「压缩后」列：与本页当前档位一致的衍生优先，否则最
    /// 近生成的衍生；无衍生为 —。
    pub(super) fn derived_text(&self, tier: &str) -> String {
        let d = self
            .derivatives
            .iter()
            .find(|d| d.tier == tier)
            .or_else(|| self.derivatives.iter().max_by_key(|d| d.created_ms));
        match d {
            Some(d) => {
                let q = if d.quality > 0 {
                    format!(" · q{}", d.quality)
                } else {
                    String::new()
                };
                let pct = if self.bytes > 0 {
                    format!(
                        "（{}%）",
                        (d.derived_bytes as f64 / self.bytes as f64 * 100.0).round() as i64
                    )
                } else {
                    String::new()
                };
                format!(
                    "{} · {}{}{}",
                    media_fmt_bytes(d.derived_bytes),
                    media_tier_label(&d.tier),
                    q,
                    pct
                )
            }
            None => "—".to_string(),
        }
    }
}

/// 字节数的人读形态（本页局部助手；全站无现成同名工具）。
pub(super) fn media_fmt_bytes(n: i64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.2} MB", n as f64 / (1024.0 * 1024.0))
    }
}

/// 哈希短号（表内标识列）：首 4 … 尾 2。
pub(super) fn media_short_hash(hash: &str) -> String {
    if hash.len() > 8 {
        format!("{}…{}", &hash[..4], &hash[hash.len() - 2..])
    } else {
        hash.to_string()
    }
}

// ================= 核心对接面 =================
// 本节是本页与 qimu-core（store_media.rs）的唯一接缝：UI
// 期望形态与核心真实 API 的差异全部收在这里（字段映射与
// 降级口径见本线 REPORT 的对账表）。核心真实 API：
//
//   Store::list_media(&self) -> SResult<Vec<MediaItem>>
//       内部先跑增量 scan_media（fragment_media 缓存由核心
//       维护），返回按内容哈希聚合的图片清单。MediaItem：
//       hash / format / bytes / width / height /
//       ref_fragments（含此图的片段数）/ max_disp_w_emu /
//       max_disp_h_emu / redundancy / compressible /
//       derivatives: Vec<MediaDerivativeRec> /
//       inplace: Option<MediaInplaceRec>（此图本身是原件
//       压缩产物时有值，tier/quality 即其压缩参数）。
//       核心不提供「未拆整稿份数」计数：本页左栏标注恒
//       不显示（core_media_scan 返回 0 占位）。
//   Store::media_part_bytes(&self, media_hash)
//       -> SResult<Vec<u8>>
//       任一含此图的片段里解出的 part 原字节（缩略图用）。
//       核心此方法当前为私有，公开化是本线 REPORT 列明的
//       「需核心补一件」（仅改可见性，签名不变）。
//   Store::compress_media_derivative(&self, hash, tier)
//       -> SResult<Option<MediaDerivativeRec>>
//       生成衍生：先写 CAS 后写登记（media_derivatives），
//       同图同档可复用既有登记；Ok(None) 保持原样，不铸登记。
//   Store::delete_media_derivative(&self, hash, tier)
//       -> SResult<bool>   删一份衍生登记（bool = 是否真
//       删掉一行；false 视为已不存在的无操作成功）。
//   Store::media_original_impact(&self, hash, tier)
//       -> SResult<MediaOriginalImpact>
//       压原件受影响范围（计划级计数，页数为上限）：
//       page_count（内容含此图的页面实体数）/
//       draft_versions / published_versions（引用这些实体
//       的草稿 / 正式模块版本数）/ pages 逐页明细。页面是
//       全局共享实体：正式版本同样呈现压缩后的内容，确
//       认框据此明示，不再有旧模型的「已发布永不改写」
//       与新建工作草稿语义。（核心曾为旧模型形状兼容保
//       留的遗留字段已随旧扫描残部摘除，线 XK。）
//   Store::compress_media_original(&self, hash, tier, author)
//       -> SResult<MediaOriginalOutcome>
//       压原件全链（片段重写→指纹/实体迁移→inplace 登记），
//       author 传库主显示名（与 merge_pages 等既有口径一
//       致）；Outcome 只含新图哈希与迁移计数，无格式/品
//       质/尺寸字段——本页原件作业只计成败，不读这些字段。

pub(super) struct MediaImpactUi {
    permanent_confirmation: Option<String>,
    /// 预检全量字段（core 扩展，见 REPORT 对接点 A-1）：原大小、
    /// 预计压缩后大小、预计节省、全部拒绝原因、安全识别闸是否
    /// 拒绝及其原因、是否真会改变。确认前全部展示，不再出现
    /// 「预览说行、确认后才拒」（audit-1 M1）。
    pub(super) original_bytes: i64,
    pub(super) compressed_bytes: Option<i64>,
    pub(super) estimated_saving_bytes: i64,
    pub(super) rejection_reasons: Vec<String>,
    /// Core precheck warnings (classifier false-positive note,
    /// forced-permanent warning): shown pre-confirm, never a
    /// rejection and never blocks confirmation by themselves.
    pub(super) warnings: Vec<String>,
    pub(super) safety_gate_rejected: bool,
    pub(super) safety_reason: Option<String>,
    pub(super) will_change: bool,
    pub(super) page_ids: Vec<String>,
    /// 受影响版本总数（草稿 + 正式，核心两侧均为去重后
    /// 的版本行数）。
    pub(super) versions: i64,
    /// 其中正式版本数。页面是全局共享实体，正式版本与
    /// 草稿一样会呈现压缩后的内容——此数仅供确认框明示
    /// 影响面，不是豁免数。
    pub(super) published_versions: i64,
}

pub(super) struct MediaOutcomeUi {
    pub(super) result_hash: String,
    pub(super) format: String,
    pub(super) quality: i64,
    pub(super) bytes: i64,
    pub(super) width: i64,
    pub(super) height: i64,
    /// 核心登记的生成时刻（衍生镜像以此为准，不用客户端
    /// 时间）；原件路径不填（0），本页不读。
    pub(super) created_ms: i64,
}

/// 扫描全库图片清单（后台线程调用；核心 list_media 内部
/// 先跑增量扫描，清单永不旧于库）。核心不提供未拆整稿
/// 份数：第二元恒 0，左栏「未含未拆分整稿」标注不显示。
// A dialog must never hold the library mutex. A quality change is
// independently confirmed and remains in effect if a later import is skipped.
pub(super) fn review_picture_quality(
    local: &std::sync::Arc<local_store::LocalStore>,
    bytes: &[u8],
    restore: bool,
) -> Result<usize, String> {
    use rfd::{MessageButtons, MessageDialog, MessageDialogResult};
    // Fail-open on the import path: a quality-check failure
    // degrades to an independent import with a notice, never
    // a failed import. Restore is an explicit action and
    // still reports its failure.
    let choices = match local.store.lock().unwrap().picture_choices(bytes, restore) {
        Ok(choices) => choices,
        Err(error) if restore => return Err(error),
        Err(error) => {
            MessageDialog::new()
                .set_title("图片复用检查失败")
                .set_description(format!(
                    "未能检查库内是否有可复用的图片，本次将独立导入，不改变库内图片。\n{error}"
                ))
                .set_buttons(MessageButtons::Ok)
                .show();
            return Ok(0);
        }
    };
    if restore && choices.is_empty() {
        return Err("没有找到与库内压缩记录完全匹配的原图，请选择压缩前的 PPT。".into());
    }
    let mut decisions = Vec::new();
    for choice in &choices {
        let upgrade = if restore {
            true
        } else {
            // Windows without Common Controls v6 ignores custom button
            // names. Use native choices and spell out their effects.
            let instructions = if choice.can_upgrade {
                "是否复用库内图片？\n是：保留库内图片，记住此选择。\n否：查看升级选项。\n取消：独立导入，不改变库内图片。"
            } else {
                "是否复用库内图片并记住此选择？选择否或关闭窗口将独立导入。"
            };
            let result = MessageDialog::new()
                .set_title("发现相似图片")
                .set_description(format!(
                    "{}\n页面结构一致，图片可能有细节差异。\n{instructions}", choice.label
                ))
                .set_buttons(if choice.can_upgrade {
                    MessageButtons::YesNoCancel
                } else {
                    MessageButtons::YesNo
                })
                .show();
            match result {
                MessageDialogResult::Yes => false,
                MessageDialogResult::No if choice.can_upgrade => true,
                _ => continue,
            }
        };
        if upgrade {
            let skip = if restore { "跳过此图" } else { "独立导入此图" };
            let result = MessageDialog::new()
                .set_title("恢复或升级库内图片")
                .set_description(format!(
                    "{}\n确定立即替换所有引用页的图片吗？相关版本和演示会受影响。将保留修订记录，即使随后取消导入也会生效。\n取消将{skip}。",
                    choice.label
                ))
                .set_buttons(MessageButtons::OkCancel)
                .show();
            if result != MessageDialogResult::Ok { continue; }
        }
        decisions.push((choice, upgrade));
    }
    // Apply one picture at a time so a single failure cannot
    // roll back the rest of the batch.
    let mut applied = 0usize;
    let mut failures: Vec<String> = Vec::new();
    for decision in &decisions {
        match local.store.lock().unwrap().choose_pictures(&[*decision]) {
            Ok(()) => applied += 1,
            Err(error) => failures.push(error),
        }
    }
    if failures.is_empty() {
        return Ok(applied);
    }
    let detail = failures.join("；");
    if restore {
        return Err(format!(
            "已恢复 {applied} 张原图，{} 张失败：{detail}",
            failures.len()
        ));
    }
    MessageDialog::new()
        .set_title("部分图片未能复用或升级")
        .set_description(format!(
            "{} 张图片处理失败，将独立导入，不影响本次导入的其余内容。\n{detail}",
            failures.len()
        ))
        .set_buttons(MessageButtons::Ok)
        .show();
    Ok(applied)
}

fn core_media_scan(
    local: &std::sync::Arc<local_store::LocalStore>,
) -> Result<(Vec<MediaRowUi>, i64), String> {
    let store = local.store.lock().unwrap();
    let items = store.list_media()?;
    let rows = items
        .into_iter()
        .map(|r| MediaRowUi {
            hash: r.hash,
            format: r.format,
            bytes: r.bytes,
            width: r.width,
            height: r.height,
            ref_pages: r.ref_fragments,
            max_disp_w_emu: r.max_disp_w_emu,
            max_disp_h_emu: r.max_disp_h_emu,
            // 状态/品质列的唯一出处 = 核心登记：inplace 有
            // 值 = 此图本身是某次原件压缩的产物。
            orig_tier: r
                .inplace
                .as_ref()
                .map(|i| i.tier.clone())
                .unwrap_or_default(),
            orig_quality: r.inplace.as_ref().map(|i| i.quality).unwrap_or(0),
            derivatives: r
                .derivatives
                .into_iter()
                .map(|d| MediaDerivUi {
                    tier: d.tier,
                    format: d.format,
                    quality: d.quality,
                    derived_bytes: d.derived_bytes,
                    width: d.width,
                    height: d.height,
                    created_ms: d.created_ms,
                })
                .collect(),
        })
        .collect();
    Ok((rows, 0))
}

fn core_media_part_bytes(
    local: &std::sync::Arc<local_store::LocalStore>,
    hash: &str,
) -> Result<Option<Vec<u8>>, String> {
    let store = local.store.lock().unwrap();
    // 核心 media_part_bytes 找到即字节、找不到即 Err（本
    // 页缩略图取不到就画占位框，Err 在调用方被吞掉）。
    store.media_part_bytes(hash).map(Some)
}

fn core_media_compress_derivative(
    local: &std::sync::Arc<local_store::LocalStore>,
    hash: &str,
    tier: &str,
    force_safety_override: bool,
) -> Result<Option<MediaOutcomeUi>, String> {
    let store = local.store.lock().unwrap();
    // 手动选图可强制越过安全识别闸（二次确认后 force=true）；
    // 自动路永不传 force。core 对接点 A-2。
    let rec = store.compress_media_derivative_with_options(
        hash,
        tier,
        media_compress_options(force_safety_override),
    )?;
    Ok(rec.map(|rec| MediaOutcomeUi {
        result_hash: rec.derived_hash,
        format: rec.format,
        quality: rec.quality,
        bytes: rec.derived_bytes,
        width: rec.width,
        height: rec.height,
        created_ms: rec.created_ms,
    }))
}

fn core_media_delete_derivative(
    local: &std::sync::Arc<local_store::LocalStore>,
    hash: &str,
    tier: &str,
) -> Result<(), String> {
    let store = local.store.lock().unwrap();
    // bool = 是否真删掉一行；登记已不在（重复删/已被删）
    // 对本页是同一终态，false 不作失败，收口重扫对账。
    store.delete_media_derivative(hash, tier)?;
    Ok(())
}

/// B-side force flag -> A core gate mode (single caliber: the
/// core `*_with_options` seat; automatic paths never force).
fn media_compress_options(
    force_safety_override: bool,
) -> qimu_core::store_media::MediaCompressOptions {
    if force_safety_override {
        qimu_core::store_media::MediaCompressOptions::MANUAL_FORCE
    } else {
        qimu_core::store_media::MediaCompressOptions::AUTOMATIC
    }
}

/// Classification verdicts a manual force may bypass. Metadata
/// protection, lineage, crop/group and format rejections are
/// hard rejections and never appear here.
fn is_safety_gate_code(code: &str) -> bool {
    matches!(
        code,
        "graphic_or_uncertain"
            | "qr_like"
            | "too_small"
            | "extreme_aspect"
            | "too_many_pixels"
            | "too_large_bytes"
            | "decode_failed"
    )
}

fn core_media_original_impact(
    local: &std::sync::Arc<local_store::LocalStore>,
    hash: &str,
    tier: &str,
    permanent: bool,
    force_safety_override: bool,
) -> Result<MediaImpactUi, String> {
    let store = local.store.lock().unwrap();
    let options = media_compress_options(force_safety_override);
    if permanent {
        let info = store.media_permanent_impact_with_options(hash, tier, options)?;
        // Split core's full rejection set: classification verdicts
        // the user may force past go to the safety seat; every
        // other rejection is hard and blocks confirmation.
        let mut rejection_reasons = Vec::new();
        let mut safety_reason = None;
        for rejection in &info.rejections {
            if is_safety_gate_code(&rejection.code) {
                safety_reason = Some(rejection.message.clone());
            } else {
                rejection_reasons.push(rejection.message.clone());
            }
        }
        return Ok(MediaImpactUi {
            permanent_confirmation: (!info.confirmation.is_empty())
                .then_some(info.confirmation),
            original_bytes: info.orig_bytes,
            compressed_bytes: info.compressed_bytes,
            estimated_saving_bytes: i64::try_from(info.estimated_net_saving_bytes)
                .unwrap_or(i64::MAX),
            rejection_reasons,
            warnings: info.warnings,
            safety_gate_rejected: safety_reason.is_some(),
            safety_reason,
            will_change: info.eligible,
            versions: info.page_ids.len() as i64,
            published_versions: 0,
            page_ids: info.page_ids,
        });
    }
    let v = store.media_original_impact_with_options(hash, tier, options)?;
    let safety_gate_rejected = v
        .noop_reason
        .as_deref()
        .is_some_and(is_safety_gate_code);
    let mut rejection_reasons = Vec::new();
    if !v.will_change && !safety_gate_rejected {
        if let Some(message) = &v.noop_message {
            rejection_reasons.push(message.clone());
        }
    }
    Ok(MediaImpactUi {
        permanent_confirmation: None,
        original_bytes: v.orig_bytes,
        compressed_bytes: v.compressed_bytes,
        estimated_saving_bytes: v
            .compressed_bytes
            .map(|compressed| (v.orig_bytes - compressed).max(0))
            .unwrap_or(0),
        rejection_reasons,
        warnings: v.warnings,
        safety_gate_rejected,
        safety_reason: safety_gate_rejected.then(|| v.noop_message.clone()).flatten(),
        will_change: v.will_change,
        page_ids: v.pages.into_iter().map(|page| page.page_id).collect(),
        versions: v.draft_versions + v.published_versions,
        published_versions: v.published_versions,
    })
}

fn core_media_compress_original(
    local: &std::sync::Arc<local_store::LocalStore>,
    hash: &str,
    tier: &str,
    permanent_confirmation: Option<&str>,
    force_safety_override: bool,
) -> Result<Option<MediaOutcomeUi>, String> {
    let store = local.store.lock().unwrap();
    let options = media_compress_options(force_safety_override);
    if let Some(confirmation) = permanent_confirmation {
        let o = store.compress_media_permanent_with_options(
            hash,
            tier,
            &local.owner.display_name,
            confirmation,
            options,
        )?;
        if o.pages_migrated == 0 {
            // noop 不计成功（原样保留）。
            return Ok(None);
        }
        return Ok(Some(MediaOutcomeUi {
            result_hash: String::new(),
            format: String::new(),
            quality: 0,
            bytes: i64::try_from(o.estimated_net_bytes_after_gc).unwrap_or(i64::MAX),
            width: 0,
            height: 0,
            created_ms: 0,
        }));
    }
    let o = store.compress_media_original_with_options(
        hash,
        tier,
        &local.owner.display_name,
        options,
    )?;
    if !o.changed || o.pages_migrated == 0 {
        // noop 不计成功汇总（audit-2 中 7）。
        return Ok(None);
    }
    // MediaOriginalOutcome 只有新图哈希与迁移计数，没有
    // 格式/品质/尺寸：原件作业在本页只计成败（收口整表
    // 重扫），这些字段不读，置空占位。
    Ok(Some(MediaOutcomeUi {
        result_hash: o.new_media_hash,
        format: String::new(),
        quality: 0,
        bytes: 0,
        width: 0,
        height: 0,
        created_ms: 0,
    }))
}

// ================= 页面状态与后台事件 =================

/// 缩略图槽位：待取（未入队）/ 已就绪 / 取不到（解码失败或
/// 核心无此字节，行内画占位框，不重试）。
pub(super) enum MediaThumb {
    Ready(egui::TextureHandle),
    Failed,
}

/// 压缩对话框状态（modal_kit 形态，打开时 take 出渲染）。
pub(super) struct MediaCompressDialog {
    /// 本次要压的图片哈希（打开瞬间冻结的选择集）。
    pub(super) targets: Vec<String>,
    /// 对话框内档位（以本页 segctl 的当前档初始化）。
    tier: usize,
    /// 语义：false = 压衍生（默认），true = 压原件。
    pub(super) original: bool,
    permanent: bool,
    /// 手动强制越过安全识别闸（仅手动选图路；自动导出永不
    /// 强制）。force_ack 是第二道确认：明示可能压糊文字/线条。
    force_safety_override: bool,
    force_ack: bool,
}

impl MediaCompressDialog {
    fn effective_tier(&self) -> Option<MediaTier> {
        MediaTier::parse(MEDIA_TIERS.get(self.tier)?.0)
    }

    fn force_ready(&self) -> bool {
        !self.force_safety_override || self.force_ack
    }
}

#[cfg(test)]
#[test]
fn media_tiers_are_only_220_and_150_and_force_needs_ack() {
    assert_eq!(MEDIA_TIERS.len(), 2);
    let mut dlg = MediaCompressDialog {
        targets: Vec::new(),
        tier: 1,
        original: false,
        permanent: false,
        force_safety_override: true,
        force_ack: false,
    };
    assert_eq!(dlg.effective_tier().unwrap().cache_key(), "150");
    assert!(!dlg.force_ready());
    dlg.force_ack = true;
    assert!(dlg.force_ready());
}

/// 压原件的受影响范围确认（对话框二次确认）：先逐图查影
/// 响，全部回来后才允许确认执行。
pub(super) struct MediaImpactDialog {
    permanent: bool,
    pub(super) targets: Vec<String>,
    /// Freeze the exact validated tier used for the impact check.
    tier: MediaTier,
    /// true = 影响查询仍在后台跑，确认按钮禁用。
    pub(super) loading: bool,
    /// 查成功的逐图影响。
    pub(super) items: Vec<(String, MediaImpactUi)>,
    /// 查失败的逐图原因（这些图不进入执行集）。
    pub(super) failed: Vec<(String, String)>,
    /// 安全识别闸拒绝时的强制二次确认：勾选后按 force 重新
    /// 预检（永久确认令牌须绑定 force 口径），明示可能压糊
    /// 文字/线条、永久路不可恢复。
    force_ack: bool,
    force_safety_override: bool,
}

/// 一次批量作业（压缩衍生 / 压缩原件 / 删除衍生）的进度。
pub(super) struct MediaJob {
    pub(super) kind: MediaJobKind,
    pub(super) tier: String,
    pub(super) total: usize,
    pub(super) done: usize,
    pub(super) ok: usize,
    unchanged: usize,
    estimated_net_bytes_after_gc: i64,
    pub(super) failed: Vec<(String, String)>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum MediaJobKind {
    Derivative,
    Original,
    Permanent,
    DeleteDerivatives,
}

/// 后台线程 → UI 的事件（全部带代次；代次由每次开页/重置
/// 推进，旧代次结果一律丢弃——与 folder_del_gen 同纪律）。
pub(super) enum MediaEvent {
    Restored(u64, Result<usize, String>),
    ScanDone(u64, Result<(Vec<MediaRowUi>, i64), String>),
    Thumb(u64, String, Option<(usize, usize, Vec<u8>)>),
    ImpactDone(u64, Vec<(String, Result<MediaImpactUi, String>)>),
    ItemDone(u64, String, Result<Option<MediaOutcomeUi>, String>),
    DeleteDone(u64, String, Result<(), String>),
    JobDone(u64),
}

pub(super) struct MediaState {
    /// 状态过滤：0 全部 / 1 原件未处理 / 2 已压衍生 / 3 已压原件。
    pub(super) status_filter: usize,
    /// 格式过滤：0 全部 / 1 PNG / 2 JPEG / 3 不可压缩。
    pub(super) format_filter: usize,
    /// 排序：0 体积↓ / 1 冗余↓ / 2 引用↓。
    pub(super) sort: usize,
    /// 本页默认档位（segctl）：MEDIA_TIERS 下标。
    pub(super) tier: usize,
    pub(super) rows: Vec<MediaRowUi>,
    pub(super) loaded: bool,
    pub(super) scanning: bool,
    pub(super) scan_error: Option<String>,
    /// 未拆整稿份数（一期不入表；核心不提供此计数，
    /// core_media_scan 恒回 0，左栏标注不显示）。
    pub(super) unscanned_decks: i64,
    pub(super) selected: std::collections::HashSet<String>,
    pub(super) anchor: Option<String>,
    pub(super) thumbs: std::collections::HashMap<String, MediaThumb>,
    /// 已入队取缩略图的哈希（避免每帧重复派工）。
    pub(super) thumb_queued: std::collections::HashSet<String>,
    pub(super) dialog: Option<MediaCompressDialog>,
    pub(super) impact: Option<MediaImpactDialog>,
    pub(super) job: Option<MediaJob>,
    /// 当前清单对应的库根目录：与打开中的库不一致即视为
    /// 换库，旧清单作废重扫（多实例/换库时不显示别的库的图）。
    pub(super) lib_root: std::path::PathBuf,
    /// 表格空白处按下点（点空白清选的 press/release 纪律，
    /// 与 #30 墙面同口径：按下与释放在空白且位移小才算）。
    pub(super) blank_press: Option<egui::Pos2>,
    pub(super) gen: u64,
    pub(super) tx: std::sync::mpsc::Sender<MediaEvent>,
    pub(super) rx: std::sync::mpsc::Receiver<MediaEvent>,
}

impl MediaState {
    pub(super) fn new() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            status_filter: 0,
            format_filter: 0,
            sort: 0,
            tier: 1,
            rows: Vec::new(),
            loaded: false,
            scanning: false,
            scan_error: None,
            unscanned_decks: 0,
            selected: std::collections::HashSet::new(),
            anchor: None,
            thumbs: std::collections::HashMap::new(),
            thumb_queued: std::collections::HashSet::new(),
            dialog: None,
            impact: None,
            job: None,
            lib_root: std::path::PathBuf::new(),
            blank_press: None,
            gen: 0,
            tx,
            rx,
        }
    }

    pub(super) fn dialog_open(&self) -> bool {
        self.dialog.is_some() || self.impact.is_some()
    }

    /// 当前过滤+排序后的可见行（哈希序稳定由排序键决定）。
    pub(super) fn visible_rows(&self) -> Vec<&MediaRowUi> {
        let mut rows: Vec<&MediaRowUi> = self
            .rows
            .iter()
            .filter(|r| match self.status_filter {
                1 => !r.orig_compressed() && !r.has_derivative(),
                2 => r.has_derivative(),
                3 => r.orig_compressed(),
                _ => true,
            })
            .filter(|r| match self.format_filter {
                1 => r.format == "png",
                2 => r.format == "jpeg",
                3 => !r.compressible(),
                _ => true,
            })
            .collect();
        match self.sort {
            1 => rows.sort_by(|a, b| {
                b.redundancy()
                    .unwrap_or(0.0)
                    .partial_cmp(&a.redundancy().unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            }),
            2 => rows.sort_by(|a, b| b.ref_pages.cmp(&a.ref_pages)),
            _ => rows.sort_by(|a, b| b.bytes.cmp(&a.bytes)),
        }
        rows
    }
}

/// 缩略图解码（后台线程）：只读文件头判尺寸，超大图跳过
/// 解码（占位框），其余降采样到 112×84 内。
fn media_decode_thumb(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let (w, h) = reader.into_dimensions().ok()?;
    if (w as u64) * (h as u64) > 100_000_000 {
        return None;
    }
    let img = image::load_from_memory(bytes).ok()?;
    let thumb = img.thumbnail(112, 84);
    let rgba = thumb.to_rgba8();
    let (tw, th) = (rgba.width() as usize, rgba.height() as usize);
    Some((tw, th, rgba.into_raw()))
}

impl App {
    /// 设置页入口（「离线缓存」分区的媒体压缩卡；XC
    /// 2026-12-07 起全员可见，此前在超管专属的 92.10）：
    /// 跳入本页并在需要时起首扫。无本地库时不派工，
    /// 页面本体给如实空态。本函数与页面本体均无 role 门。
    pub(super) fn open_media_page(&mut self) {
        self.navigate_to(Page::Media);
        let stale = match &self.local {
            Some(local) => local.root != self.media.lib_root,
            None => false,
        };
        if self.local.is_some() && !self.media.scanning && (!self.media.loaded || stale) {
            self.media_start_scan();
        }
    }

    fn media_start_scan(&mut self) {
        let Some(local) = self.local.clone() else {
            return;
        };
        if self.media.lib_root != local.root {
            // 换库：旧库的清单/选择/缩略图一律作废。
            self.media.lib_root = local.root.clone();
            self.media.rows.clear();
            self.media.loaded = false;
            self.media.selected.clear();
            self.media.anchor = None;
            self.media.thumbs.clear();
            self.media.thumb_queued.clear();
        }
        self.media.gen += 1;
        let gen = self.media.gen;
        self.media.scanning = true;
        self.media.scan_error = None;
        let tx = self.media.tx.clone();
        std::thread::spawn(move || {
            let r = core_media_scan(&local);
            let _ = tx.send(MediaEvent::ScanDone(gen, r));
        });
    }

    /// 取缩略图派工：可见行里还没有槽位的可压图逐个入队，
    /// 一个后台线程串行取字节+解码（不占 UI 线程）。
    fn media_queue_thumbs(&mut self, hashes: Vec<String>) {
        let Some(local) = self.local.clone() else {
            return;
        };
        let mut fresh: Vec<String> = Vec::new();
        for h in hashes {
            if !self.media.thumbs.contains_key(&h) && self.media.thumb_queued.insert(h.clone()) {
                fresh.push(h);
            }
        }
        if fresh.is_empty() {
            return;
        }
        let gen = self.media.gen;
        let tx = self.media.tx.clone();
        std::thread::spawn(move || {
            for h in fresh {
                let decoded = core_media_part_bytes(&local, &h)
                    .ok()
                    .flatten()
                    .and_then(|bytes| media_decode_thumb(&bytes));
                let _ = tx.send(MediaEvent::Thumb(gen, h, decoded));
            }
        });
    }

    /// 每帧收集后台事件（由 workspace_ui 的 media_dialogs_ui
    /// 调用，与当前页无关：离开本页时扫描/作业照样收口）。
    fn media_poll(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.media.rx.try_recv() {
            match ev {
                MediaEvent::Restored(gen, result) => {
                    if gen != self.media.gen { continue; }
                    self.media.scanning = false;
                    self.msg = match result {
                        Ok(n) => format!("已恢复 {n} 张原图"),
                        Err(error) => error,
                    };
                    self.media_start_scan();
                    self.refresh_all();
                }
                MediaEvent::ScanDone(gen, r) => {
                    if gen != self.media.gen {
                        continue;
                    }
                    self.media.scanning = false;
                    match r {
                        Ok((rows, unscanned)) => {
                            self.media.loaded = true;
                            self.media.unscanned_decks = unscanned;
                            let live: std::collections::HashSet<String> =
                                rows.iter().map(|r| r.hash.clone()).collect();
                            self.media.selected.retain(|h| live.contains(h));
                            if let Some(a) = &self.media.anchor {
                                if !live.contains(a) {
                                    self.media.anchor = None;
                                }
                            }
                            self.media.rows = rows;
                        }
                        Err(e) => {
                            self.media.scan_error = Some(e);
                        }
                    }
                }
                MediaEvent::Thumb(gen, hash, decoded) => {
                    if gen != self.media.gen {
                        continue;
                    }
                    self.media.thumb_queued.remove(&hash);
                    match decoded {
                        Some((w, h, rgba)) => {
                            let ci = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                            let tex = ctx.load_texture(
                                format!("media-thumb-{hash}"),
                                ci,
                                egui::TextureOptions::LINEAR,
                            );
                            self.media.thumbs.insert(hash, MediaThumb::Ready(tex));
                        }
                        None => {
                            self.media.thumbs.insert(hash, MediaThumb::Failed);
                        }
                    }
                }
                MediaEvent::ImpactDone(gen, results) => {
                    if gen != self.media.gen {
                        continue;
                    }
                    if let Some(dlg) = &mut self.media.impact {
                        dlg.loading = false;
                        for (hash, r) in results {
                            match r {
                                Ok(v) => dlg.items.push((hash, v)),
                                Err(e) => dlg.failed.push((hash, e)),
                            }
                        }
                    }
                }
                MediaEvent::ItemDone(gen, hash, r) => {
                    if gen != self.media.gen {
                        continue;
                    }
                    let mut job = self.media.job.take();
                    if let Some(job) = &mut job {
                        job.done += 1;
                        match r {
                            Ok(Some(o)) => {
                                job.ok += 1;
                                if job.kind == MediaJobKind::Derivative {
                                    self.media_apply_derivative(&hash, &job.tier.clone(), &o);
                                } else if job.kind == MediaJobKind::Permanent {
                                    job.estimated_net_bytes_after_gc = o.bytes;
                                }
                            }
                            Ok(None) => job.unchanged += 1,
                            Err(e) => job.failed.push((hash, e)),
                        }
                    }
                    self.media.job = job;
                }
                MediaEvent::DeleteDone(gen, hash, r) => {
                    if gen != self.media.gen {
                        continue;
                    }
                    // 行镜像不在此逐项改：删除以核心登记为准，
                    // 作业收口时整表重扫对账（JobDone 分支）。
                    let mut job = self.media.job.take();
                    if let Some(job) = &mut job {
                        job.done += 1;
                        match r {
                            Ok(()) => job.ok += 1,
                            Err(e) => job.failed.push((hash, e)),
                        }
                    }
                    self.media.job = job;
                }
                MediaEvent::JobDone(gen) => {
                    if gen != self.media.gen {
                        continue;
                    }
                    if let Some(job) = self.media.job.take() {
                        let failed_n = job.failed.len();
                        let summary = match job.kind {
                            MediaJobKind::Derivative => craft_i18n::fmt(
                                tr("压缩副本：已处理 {ok} 张，原样保留 {unchanged} 张（不计成功），失败 {failed} 张"),
                                &[
                                    ("ok", job.ok.to_string().as_str()),
                                    ("unchanged", job.unchanged.to_string().as_str()),
                                    ("failed", failed_n.to_string().as_str()),
                                ],
                            ),
                            MediaJobKind::Original => craft_i18n::fmt(
                                tr("原件压缩：已替换 {ok} 张，原样保留未替换 {unchanged} 张（不计成功），失败 {failed} 张"),
                                &[
                                    ("ok", job.ok.to_string().as_str()),
                                    ("unchanged", job.unchanged.to_string().as_str()),
                                    ("failed", failed_n.to_string().as_str()),
                                ],
                            ),
                            MediaJobKind::Permanent if job.ok == 0 => tr("未执行永久压缩，原图未替换。").to_string(),
                            MediaJobKind::Permanent => craft_i18n::fmt(
                                tr("永久压缩完成。预计清理宽限期后可净减少 {size}，现在尚未释放空间。"),
                                &[("size", media_fmt_bytes(job.estimated_net_bytes_after_gc).as_str())],
                            ),
                            MediaJobKind::DeleteDerivatives => craft_i18n::fmt(
                                tr("衍生删除完成：成功 {ok} 张，失败 {failed} 张"),
                                &[
                                    ("ok", job.ok.to_string().as_str()),
                                    ("failed", failed_n.to_string().as_str()),
                                ],
                            ),
                        };
                        self.say(summary);
                        if failed_n > 0 {
                            let detail = job
                                .failed
                                .iter()
                                .take(3)
                                .map(|(h, e)| format!("{}：{}", media_short_hash(h), e))
                                .collect::<Vec<_>>()
                                .join("；");
                            self.msg = format!("{}（{}）", self.msg, detail);
                        }
                        // 压原件改了哈希与身份、删衍生改了登记：
                        // 整表以核心重扫为准，不在本页拼凑
                        // （单一真相来源）。
                        if job.ok > 0
                            && matches!(
                                job.kind,
                                MediaJobKind::Original | MediaJobKind::Permanent | MediaJobKind::DeleteDerivatives
                            )
                        {
                            self.media_start_scan();
                        }
                    }
                }
            }
        }
        if self.media.scanning || self.media.job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }

    /// 衍生作业逐项回填：以 (hash, tier) 替换/新增登记镜像。
    fn media_apply_derivative(&mut self, hash: &str, tier: &str, o: &MediaOutcomeUi) {
        if let Some(row) = self.media.rows.iter_mut().find(|x| x.hash == hash) {
            let entry = MediaDerivUi {
                tier: tier.to_string(),
                format: o.format.clone(),
                quality: o.quality,
                derived_bytes: o.bytes,
                width: o.width,
                height: o.height,
                // 以核心登记的生成时刻为准（「最近生成档」
                // 的显示排序不再靠客户端时间镜像）。
                created_ms: o.created_ms,
            };
            if let Some(slot) = row.derivatives.iter_mut().find(|d| d.tier == tier) {
                *slot = entry;
            } else {
                row.derivatives.push(entry);
            }
        }
    }

    fn media_start_job(
        &mut self, kind: MediaJobKind, tier: String, targets: Vec<String>,
        permanent_confirmation: Option<String>,
        force_safety_override: bool,
    ) {
        let Some(local) = self.local.clone() else {
            return;
        };
        let gen = self.media.gen;
        let tx = self.media.tx.clone();
        self.media.job = Some(MediaJob {
            kind,
            tier: tier.clone(),
            total: targets.len(),
            done: 0,
            ok: 0,
            unchanged: 0,
            estimated_net_bytes_after_gc: 0,
            failed: Vec::new(),
        });
        std::thread::spawn(move || {
            for hash in targets {
                match kind {
                    MediaJobKind::Derivative => {
                        let r = core_media_compress_derivative(&local, &hash, &tier, force_safety_override);
                        let _ = tx.send(MediaEvent::ItemDone(gen, hash, r));
                    }
                    MediaJobKind::Original | MediaJobKind::Permanent => {
                        let r = if kind == MediaJobKind::Permanent && permanent_confirmation.is_none() {
                            Err("缺少永久压缩确认，未替换原图。".to_string())
                        } else {
                            core_media_compress_original(&local, &hash, &tier, permanent_confirmation.as_deref(), force_safety_override)
                        };
                        let _ = tx.send(MediaEvent::ItemDone(gen, hash, r));
                    }
                    MediaJobKind::DeleteDerivatives => {
                        // 不走本通道（删除需逐档清单，走
                        // media_start_delete_job）；此臂不可达。
                        let _ = tx.send(MediaEvent::DeleteDone(
                            gen,
                            hash,
                            Err("内部错误：删除作业走错通道".into()),
                        ));
                    }
                }
            }
            let _ = tx.send(MediaEvent::JobDone(gen));
        });
    }

    /// 删除所选衍生派工：逐图逐档调核心删登记（删登记即
    /// 回退，原件本就没动）。一张图的任一档删除失败即整图
    /// 记失败（其余档仍逐个尝试），结果逐项汇总。
    fn media_start_delete_job(&mut self, items: Vec<(String, Vec<String>)>) {
        let Some(local) = self.local.clone() else {
            return;
        };
        let gen = self.media.gen;
        let tx = self.media.tx.clone();
        self.media.job = Some(MediaJob {
            kind: MediaJobKind::DeleteDerivatives,
            tier: String::new(),
            total: items.len(),
            done: 0,
            ok: 0,
            unchanged: 0,
            estimated_net_bytes_after_gc: 0,
            failed: Vec::new(),
        });
        std::thread::spawn(move || {
            for (hash, tiers) in items {
                let mut result: Result<(), String> = Ok(());
                for tier in &tiers {
                    if let Err(e) = core_media_delete_derivative(&local, &hash, tier) {
                        if result.is_ok() {
                            result = Err(e);
                        }
                    }
                }
                let _ = tx.send(MediaEvent::DeleteDone(gen, hash, result));
            }
            let _ = tx.send(MediaEvent::JobDone(gen));
        });
    }

    /// 左固定栏：状态/格式过滤（tree_row + 右端计数，与设
    /// 置导航同款）+ 合计与未扫整稿标注。只放过滤与合计，
    /// 不放操作按钮（设计稿 §4.2）。
    pub(super) fn media_nav_body(&mut self, ui: &mut egui::Ui) {
        let rows = &self.media.rows;
        let total = rows.len();
        let untreated = rows
            .iter()
            .filter(|r| !r.orig_compressed() && !r.has_derivative())
            .count();
        let derived = rows.iter().filter(|r| r.has_derivative()).count();
        let origed = rows.iter().filter(|r| r.orig_compressed()).count();
        let png = rows.iter().filter(|r| r.format == "png").count();
        let jpeg = rows.iter().filter(|r| r.format == "jpeg").count();
        let skipped = rows.iter().filter(|r| !r.compressible()).count();
        let total_bytes: i64 = rows.iter().map(|r| r.bytes).sum();
        // This is an accounting of already-generated standard copies,
        // not a PPTX size prediction or the default export policy.
        let saved: i64 = rows
            .iter()
            .filter_map(|r| {
                r.derivatives.iter().find(|d| d.tier == "150")
                    .map(|d| (r.bytes - d.derived_bytes).max(0))
            })
            .sum();

        ui.label(mini_title_text(tr("状态")));
        ui.add_space(4.0);
        let status_rows: [(&str, usize, usize); 4] = [
            ("全部图片", total, 0),
            ("原件未处理", untreated, 1),
            ("已压衍生", derived, 2),
            ("已压原件", origed, 3),
        ];
        for (label, count, idx) in status_rows {
            let resp = tree_row(
                ui,
                self.media.status_filter == idx,
                0.0,
                None,
                tr(label),
                12.5,
            );
            media_count_chip(ui, &resp, count);
            if resp.clicked() {
                self.media.status_filter = idx;
            }
        }
        ui.add_space(10.0);
        ui.label(mini_title_text(tr("格式")));
        ui.add_space(4.0);
        let format_rows: [(&str, usize, usize); 4] = [
            ("全部", total, 0),
            ("PNG", png, 1),
            ("JPEG", jpeg, 2),
            ("不可压缩", skipped, 3),
        ];
        for (label, count, idx) in format_rows {
            let resp = tree_row(
                ui,
                self.media.format_filter == idx,
                0.0,
                None,
                tr(label),
                12.5,
            );
            media_count_chip(ui, &resp, count);
            if resp.clicked() {
                self.media.format_filter = idx;
            }
        }
        ui.add_space(12.0);
        ui.separator();
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(craft_i18n::fmt(
                tr("合计 {n} 张 · {size}"),
                &[
                    ("n", total.to_string().as_str()),
                    ("size", media_fmt_bytes(total_bytes).as_str()),
                ],
            ))
            .size(12.0)
            .color(palette_color(TEXT_WEAK)),
        );
        if saved > 0 {
            ui.label(
                egui::RichText::new(craft_i18n::fmt(
                    tr("标准档已有副本：图片数据少 {size}"),
                    &[("size", media_fmt_bytes(saved).as_str())],
                ))
                .size(12.0)
                .color(palette_color(TEXT_WEAK)),
            );
        }
        if self.media.unscanned_decks > 0 {
            ui.label(
                egui::RichText::new(craft_i18n::fmt(
                    tr("未含未拆分整稿 {n} 份"),
                    &[("n", self.media.unscanned_decks.to_string().as_str())],
                ))
                .size(12.0)
                .color(palette_color(TEXT_WEAK)),
            );
        }
    }
}

/// 过滤行右端计数（与 st_nav_body 的审批队列计数同画法：
/// 行右端 10.5px 弱色数字，无底色）。
fn media_count_chip(ui: &mut egui::Ui, resp: &egui::Response, count: usize) {
    let font = egui::FontId::new(10.5, egui::FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(count.to_string(), font, palette_color(TEXT_WEAK));
    let pos = egui::pos2(
        resp.rect.max.x - galley.size().x - 8.0,
        resp.rect.center().y - galley.size().y / 2.0,
    );
    ui.painter().galley(pos, galley, palette_color(TEXT_WEAK));
}

// ================= 页面本体 =================

/// 表格列宽（像素，左起）：勾选 / 缩略图 / 标识 / 格式 /
/// 像素 / 体积（右对齐）/ 引用（右对齐）/ 冗余（右对齐）；
/// 其后 状态 / 品质 / 压缩后 三列分剩余宽度。
const MC_CHECK: f32 = 26.0;
const MC_THUMB: f32 = 62.0;
const MC_HASH: f32 = 76.0;
const MC_FMT: f32 = 54.0;
const MC_PIX: f32 = 110.0;
const MC_SIZE: f32 = 80.0;
const MC_REF: f32 = 48.0;
const MC_RED: f32 = 58.0;
const MC_FIXED: f32 = MC_CHECK + MC_THUMB + MC_HASH + MC_FMT + MC_PIX + MC_SIZE + MC_REF + MC_RED;
const MC_ROW_H: f32 = 46.0;

impl App {
    /// 右侧标准框：标准标题 + 档位 segctl + 图片表。
    pub(super) fn media_body(&mut self, ui: &mut egui::Ui) {
        // 兜底：任何路径直达本页（非设置入口）时也起首扫，
        // 不让页面停在空白；换库后清单自动作废重扫。扫描
        // 中/已加载/已报错都不重入。
        let stale = match &self.local {
            Some(local) => local.root != self.media.lib_root,
            None => false,
        };
        if self.local.is_some()
            && !self.media.scanning
            && self.media.scan_error.is_none()
            && (!self.media.loaded || stale)
        {
            self.media_start_scan();
        }
        body_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(std_title_text(tr("媒体压缩")));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if btn_default_enabled(
                        ui,
                        !self.media.scanning && self.media.job.is_none() && self.local.is_some(),
                        tr("从 PPT 恢复原图…"),
                    ).clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("PowerPoint", &["pptx"]).pick_file()
                        {
                            let local = self.local.clone().unwrap();
                            let tx = self.media.tx.clone();
                            let gen = self.media.gen;
                            self.media.scanning = true;
                            let wake = ui.ctx().clone();
                            std::thread::spawn(move || {
                                let result = std::fs::read(path).map_err(|e| e.to_string())
                                    .and_then(|data| review_picture_quality(&local, &data, true));
                                let _ = tx.send(MediaEvent::Restored(gen, result));
                                wake.request_repaint();
                            });
                        }
                    }
                    if btn_default_enabled(
                        ui,
                        !self.media.scanning && self.media.job.is_none() && self.local.is_some(),
                        tr("重新扫描"),
                    )
                    .clicked()
                    {
                        self.media_start_scan();
                    }
                });
            });
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(tr(
                    "默认保留原图，只生成压缩副本。替换当前原图前会核查影响范围，并保留页面历史。引用页数包含版式和母版的间接引用。",
                ))
                .size(12.0)
                .line_height(Some(12.0 * 1.45))
                .color(palette_color(TEXT_WEAK)),
            );
            ui.label(
                egui::RichText::new(tr(
                    "只尝试缩小判定为照片的 JPEG。优先保护截图、图纸和二维码；判断不准就保留原样。PNG、动图和矢量图不压缩。",
                ))
                .size(12.0)
                .line_height(Some(12.0 * 1.45))
                .color(palette_color(TEXT_WEAK)),
            );
            ui.add_space(10.0);

            if self.local.is_none() {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        egui::RichText::new(tr("当前没有打开的本地库"))
                            .size(13.5)
                            .strong()
                            .color(palette_color(TEXT_MAIN)),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(tr("媒体压缩作用于本机库内的图片；打开一个本地库后即可扫描。"))
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK)),
                    );
                });
                return;
            }
            if self.media.scanning && !self.media.loaded {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.spinner();
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(tr("正在扫描本库图片…"))
                            .size(12.5)
                            .color(palette_color(TEXT_WEAK)),
                    );
                    ui.label(
                        egui::RichText::new(tr("首次扫描要解包每个页片段，可能需要一点时间。"))
                            .size(11.5)
                            .color(palette_color(TEXT_FAINT)),
                    );
                });
                return;
            }
            if !self.media.loaded {
                if let Some(e) = &self.media.scan_error {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new(craft_i18n::fmt(
                                tr("扫描失败：{error}"),
                                &[("error", e.as_str())],
                            ))
                            .size(12.5)
                            .color(palette_color(ROSE)),
                        );
                    });
                }
                return;
            }
            if self.media.rows.is_empty() {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        egui::RichText::new(tr("本库暂无图片"))
                            .size(13.5)
                            .strong()
                            .color(palette_color(TEXT_MAIN)),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(tr("已拆分的页面片段里没有图片媒体。"))
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK)),
                    );
                });
                return;
            }

            // 工具行：档位 segctl + 排序 segctl + 操作按钮。
            let tier_labels: Vec<&str> = MEDIA_TIERS.iter().map(|t| t.1).collect();
            let sort_labels: Vec<&str> = vec![tr("体积"), tr("冗余"), tr("引用")];
            // 目标集先物化为 owned 数据，闭包内只剩 &mut 调用，
            // 不与行借用打架。
            let compress_targets: Vec<String> = self
                .media_selected_compressible()
                .iter()
                .map(|r| r.hash.clone())
                .collect();
            let delete_items: Vec<(String, Vec<String>)> = self
                .media_selected_with_derivatives()
                .iter()
                .map(|r| {
                    (
                        r.hash.clone(),
                        r.derivatives.iter().map(|d| d.tier.clone()).collect(),
                    )
                })
                .collect();
            let busy = self.media.job.is_some() || self.media.scanning;
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr("档位"))
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                );
                if let Some(sel) = segmented(ui, &tier_labels, self.media.tier) {
                    self.media.tier = sel;
                }
                ui.add_space(14.0);
                ui.label(
                    egui::RichText::new(tr("排序"))
                        .size(12.5)
                        .color(palette_color(TEXT_WEAK)),
                );
                if let Some(sel) = segmented(ui, &sort_labels, self.media.sort) {
                    self.media.sort = sel;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if btn_default_enabled(ui, !busy && !delete_items.is_empty(), tr("删除所选衍生"))
                        .clicked()
                    {
                        self.media_start_delete_job(delete_items.clone());
                    }
                    let primary = ui
                        .add_enabled_ui(!busy && !compress_targets.is_empty(), |ui| {
                            q_primary_button(ui, tr("压缩所选"))
                        })
                        .inner;
                    if primary.clicked() {
                        self.media.dialog = Some(MediaCompressDialog {
                            targets: compress_targets.clone(),
                            tier: self.media.tier.min(MEDIA_TIERS.len() - 1),
                            original: false,
                            permanent: false,
                            force_safety_override: false,
                            force_ack: false,
                        });
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(craft_i18n::fmt(
                    tr("已选 {n} 张"),
                    &[("n", self.media.selected.len().to_string().as_str())],
                ))
                .size(11.5)
                .color(palette_color(TEXT_FAINT)),
            );

            // 作业进度行（扫描重扫 / 压缩 / 删除共用一席）。
            if self.media.scanning {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        egui::RichText::new(tr("正在重新扫描…"))
                            .size(12.0)
                            .color(palette_color(TEXT_WEAK)),
                    );
                });
            } else if let Some(job) = &self.media.job {
                ui.add_space(4.0);
                let verb = match job.kind {
                    MediaJobKind::Derivative => tr("正在压衍生"),
                    MediaJobKind::Original => tr("正在压原件"),
                    MediaJobKind::Permanent => tr("正在永久压缩"),
                    MediaJobKind::DeleteDerivatives => tr("正在删除衍生"),
                };
                let frac = if job.total > 0 {
                    job.done as f32 / job.total as f32
                } else {
                    0.0
                };
                ui.horizontal(|ui| {
                    ui.add(egui::ProgressBar::new(frac).desired_width(220.0));
                    ui.label(
                        egui::RichText::new(craft_i18n::fmt(
                            tr("{verb}… {done}/{total}"),
                            &[
                                ("verb", verb),
                                ("done", job.done.to_string().as_str()),
                                ("total", job.total.to_string().as_str()),
                            ],
                        ))
                        .size(12.0)
                        .color(palette_color(TEXT_WEAK)),
                    );
                });
            }
            ui.add_space(6.0);

            self.media_table(ui);
        });
    }

    /// 当前选择里可压的行（对话框/作业的目标集来源）。
    fn media_selected_compressible(&self) -> Vec<&MediaRowUi> {
        self.media
            .rows
            .iter()
            .filter(|r| r.compressible() && self.media.selected.contains(&r.hash))
            .collect()
    }

    /// 当前选择里有衍生登记的行（删除衍生的目标集来源）。
    fn media_selected_with_derivatives(&self) -> Vec<&MediaRowUi> {
        self.media
            .rows
            .iter()
            .filter(|r| r.has_derivative() && self.media.selected.contains(&r.hash))
            .collect()
    }

    fn media_table(&mut self, ui: &mut egui::Ui) {
        let visible: Vec<MediaRowUi> = self
            .media
            .visible_rows()
            .into_iter()
            .cloned()
            .collect();
        // Keep PNG thumbnails available even though PNGs are not compressed.
        let thumb_hashes: Vec<String> = visible
            .iter()
            .filter(|r| matches!(r.format.as_str(), "png" | "jpeg"))
            .map(|r| r.hash.clone())
            .collect();
        self.media_queue_thumbs(thumb_hashes);

        let tier_key = MEDIA_TIERS[self.media.tier].0;
        let width = ui.available_width();
        let flex = (width - MC_FIXED).max(180.0);
        let status_w = flex * 0.34;
        let quality_w = flex * 0.28;
        // 列 x 偏移（相对行左缘）。
        let x_hash = MC_CHECK + MC_THUMB;
        let x_fmt = x_hash + MC_HASH;
        let x_pix = x_fmt + MC_FMT;
        let x_size = x_pix + MC_PIX;
        let x_ref = x_size + MC_SIZE;
        let x_red = x_ref + MC_REF;
        let x_status = x_red + MC_RED;
        let x_quality = x_status + status_w;
        let x_derived = x_quality + quality_w;

        let table_rect = ui.available_rect_before_wrap();
        let mut row_rects: Vec<egui::Rect> = Vec::new();

        // 表头。
        let (head_rect, _) = ui.allocate_exact_size(egui::vec2(width, 24.0), egui::Sense::hover());
        {
            let painter = ui.painter();
            let headers: [(f32, &str, bool); 11] = [
                (MC_CHECK + 2.0, "", false),
                (x_hash, tr("标识"), false),
                (x_fmt, tr("格式"), false),
                (x_pix, tr("像素"), false),
                (x_size + MC_SIZE - 4.0, tr("体积"), true),
                (x_ref + MC_REF - 4.0, tr("引用"), true),
                (x_red + MC_RED - 4.0, tr("冗余"), true),
                (x_status, tr("状态"), false),
                (x_quality, tr("品质"), false),
                (x_derived, tr("压缩后"), false),
                (0.0, "", false),
            ];
            for (x, text, right) in headers {
                if text.is_empty() {
                    continue;
                }
                media_paint_cell(
                    painter,
                    head_rect,
                    x,
                    text,
                    11.5,
                    palette_color(TEXT_WEAK),
                    right,
                );
            }
            painter.hline(
                head_rect.x_range(),
                head_rect.max.y - 0.5,
                egui::Stroke::new(1.0, palette_color(SEPARATOR)),
            );
        }
        row_rects.push(head_rect);

        let mods = ui.input(|i| i.modifiers);
        let mut click: Option<(String, bool, bool)> = None; // (hash, checkbox, toggle_only)
        egui::ScrollArea::vertical()
            .id_salt("media_table")
            .show(ui, |ui| {
                ui.set_width(width);
                if visible.is_empty() {
                    ui.add_space(18.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new(tr("当前过滤下没有图片"))
                                .size(12.5)
                                .color(palette_color(TEXT_WEAK)),
                        );
                    });
                    return;
                }
                for row in &visible {
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(width, MC_ROW_H), egui::Sense::click());
                    row_rects.push(rect);
                    let selected = self.media.selected.contains(&row.hash);
                    let grey = !row.compressible();
                    let selectable = row.selectable();
                    let painter = ui.painter();
                    if selected && selectable {
                        painter.rect_filled(rect, 4.0, palette_color(SEL_BG));
                    } else if resp.hovered() && selectable {
                        painter.rect_filled(rect, 4.0, palette_color(HOVER_BG));
                    }
                    let main_color = if grey {
                        palette_color(TEXT_FAINT)
                    } else {
                        palette_color(TEXT_MAIN)
                    };
                    let weak_color = if grey {
                        palette_color(TEXT_FAINT)
                    } else {
                        palette_color(TEXT_WEAK)
                    };
                    // 受保护的格式仍可通过勾选删除旧压缩副本。
                    if selectable {
                        let box_rect = egui::Rect::from_min_size(
                            egui::pos2(rect.min.x + 6.0, rect.center().y - 7.0),
                            egui::vec2(14.0, 14.0),
                        );
                        if selected {
                            painter.rect_filled(box_rect, 2.0, ACCENT);
                            let c = box_rect.center();
                            painter.line_segment(
                                [
                                    egui::pos2(c.x - 4.0, c.y + 0.5),
                                    egui::pos2(c.x - 1.2, c.y + 3.2),
                                ],
                                egui::Stroke::new(1.8, egui::Color32::WHITE),
                            );
                            painter.line_segment(
                                [
                                    egui::pos2(c.x - 1.2, c.y + 3.2),
                                    egui::pos2(c.x + 4.2, c.y - 3.4),
                                ],
                                egui::Stroke::new(1.8, egui::Color32::WHITE),
                            );
                        } else {
                            painter.rect_stroke(
                                box_rect,
                                2.0,
                                egui::Stroke::new(1.0, palette_color(FIELD_BORDER)),
                                egui::StrokeKind::Inside,
                            );
                        }
                    }
                    // 缩略图（54×38 框内按原比例贴合）。
                    let thumb_rect = egui::Rect::from_min_size(
                        egui::pos2(rect.min.x + MC_CHECK + 4.0, rect.center().y - 19.0),
                        egui::vec2(54.0, 38.0),
                    );
                    match self.media.thumbs.get(&row.hash) {
                        Some(MediaThumb::Ready(tex)) => {
                            let ts = tex.size_vec2();
                            if ts.x > 0.0 && ts.y > 0.0 {
                                let scale = (thumb_rect.width() / ts.x)
                                    .min(thumb_rect.height() / ts.y)
                                    .min(1.0);
                                let size = ts * scale;
                                let dst = egui::Rect::from_center_size(thumb_rect.center(), size);
                                painter.image(
                                    tex.id(),
                                    dst,
                                    egui::Rect::from_min_max(
                                        egui::pos2(0.0, 0.0),
                                        egui::pos2(1.0, 1.0),
                                    ),
                                    egui::Color32::WHITE,
                                );
                            }
                        }
                        _ => {
                            painter.rect_filled(thumb_rect, 2.0, palette_color(HOVER_BG));
                            painter.rect_stroke(
                                thumb_rect,
                                2.0,
                                egui::Stroke::new(1.0, palette_color(SEPARATOR)),
                                egui::StrokeKind::Inside,
                            );
                        }
                    }
                    // 文本列。
                    media_paint_cell(
                        painter,
                        rect,
                        x_hash,
                        &media_short_hash(&row.hash),
                        11.5,
                        weak_color,
                        false,
                    );
                    media_paint_cell(
                        painter,
                        rect,
                        x_fmt,
                        &row.format.to_uppercase(),
                        12.0,
                        main_color,
                        false,
                    );
                    let pix = if row.width > 0 && row.height > 0 {
                        format!("{} × {}", row.width, row.height)
                    } else {
                        "—".to_string()
                    };
                    media_paint_cell(painter, rect, x_pix, &pix, 12.0, main_color, false);
                    media_paint_cell(
                        painter,
                        rect,
                        x_size + MC_SIZE - 4.0,
                        &media_fmt_bytes(row.bytes),
                        12.0,
                        main_color,
                        true,
                    );
                    media_paint_cell(
                        painter,
                        rect,
                        x_ref + MC_REF - 4.0,
                        &row.ref_pages.to_string(),
                        12.0,
                        main_color,
                        true,
                    );
                    let red = match row.redundancy() {
                        Some(v) => format!("{v:.1}×"),
                        None => "—".to_string(),
                    };
                    media_paint_cell(
                        painter,
                        rect,
                        x_red + MC_RED - 4.0,
                        &red,
                        12.0,
                        main_color,
                        true,
                    );
                    if grey {
                        media_paint_cell(
                            painter,
                            rect,
                            x_status,
                            tr(row.skip_reason()),
                            12.0,
                            weak_color,
                            false,
                        );
                        if row.has_derivative() {
                            media_paint_cell(
                                painter,
                                rect,
                                x_derived,
                                &row.derived_text(tier_key),
                                12.0,
                                weak_color,
                                false,
                            );
                        }
                    } else {
                        media_paint_cell(
                            painter,
                            rect,
                            x_status,
                            &row.status_text(),
                            12.0,
                            main_color,
                            false,
                        );
                        media_paint_cell(
                            painter,
                            rect,
                            x_quality,
                            &row.quality_text(),
                            12.0,
                            weak_color,
                            false,
                        );
                        media_paint_cell(
                            painter,
                            rect,
                            x_derived,
                            &row.derived_text(tier_key),
                            12.0,
                            weak_color,
                            false,
                        );
                    }
                    painter.hline(
                        rect.x_range(),
                        rect.max.y - 0.5,
                        egui::Stroke::new(1.0, palette_color(SEPARATOR)),
                    );
                    if resp.clicked() && selectable {
                        let on_check = resp
                            .interact_pointer_pos()
                            .map(|p| p.x < rect.min.x + MC_CHECK)
                            .unwrap_or(false);
                        click = Some((row.hash.clone(), on_check, on_check));
                    }
                }
            });

        // 点空白清选（#30 墙面同纪律：按下与释放在空白、
        // 位移 ≤6px 才算一次点击；行上按下不记候选）。
        let (pressed, released, pos) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_released(),
                i.pointer.interact_pos(),
            )
        });
        if pressed {
            self.media.blank_press = match pos {
                Some(p)
                    if table_rect.contains(p)
                        && !row_rects.iter().any(|r| r.contains(p))
                        && self.media.dialog.is_none()
                        && self.media.impact.is_none() =>
                {
                    Some(p)
                }
                _ => None,
            };
        }
        if released {
            if let Some(p0) = self.media.blank_press.take() {
                if let Some(p) = pos {
                    if (p - p0).length() <= 6.0
                        && table_rect.contains(p)
                        && !row_rects.iter().any(|r| r.contains(p))
                    {
                        self.media.selected.clear();
                        self.media.anchor = None;
                    }
                }
            }
        }

        if let Some((hash, _on_check, toggle_only)) = click {
            self.media_row_click(&visible, &hash, mods.ctrl, mods.shift, toggle_only);
        }
    }

    /// 行点击的选择语义（#6 口径）：普通点击单选并设锚，
    /// Ctrl 增减，Shift 以锚为起点连选（替换选择集），勾选
    /// 框点击 = 增减。连选包含可压或有旧副本可删除的行。
    fn media_row_click(
        &mut self,
        visible: &[MediaRowUi],
        hash: &str,
        ctrl: bool,
        shift: bool,
        toggle_only: bool,
    ) {
        if toggle_only || ctrl {
            if !self.media.selected.remove(hash) {
                self.media.selected.insert(hash.to_string());
            }
            self.media.anchor = Some(hash.to_string());
            return;
        }
        if shift {
            if let Some(anchor) = self.media.anchor.clone() {
                let a = visible.iter().position(|r| r.hash == anchor);
                let b = visible.iter().position(|r| r.hash == hash);
                if let (Some(a), Some(b)) = (a, b) {
                    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                    let mut set: std::collections::HashSet<String> = std::collections::HashSet::new();
                    for r in &visible[lo..=hi] {
                        if r.selectable() {
                            set.insert(r.hash.clone());
                        }
                    }
                    self.media.selected = set;
                    return;
                }
            }
        }
        self.media.selected.clear();
        self.media.selected.insert(hash.to_string());
        self.media.anchor = Some(hash.to_string());
    }
}

/// 表格单元格文本（单行不换行，垂直居中；right = 右对齐，
/// x 为右缘）。
fn media_paint_cell(
    painter: &egui::Painter,
    row_rect: egui::Rect,
    x: f32,
    text: &str,
    size: f32,
    color: egui::Color32,
    right: bool,
) {
    let font = egui::FontId::new(size, egui::FontFamily::Proportional);
    let galley = painter.layout_no_wrap(text.to_string(), font, color);
    let gx = if right {
        row_rect.min.x + x - galley.size().x
    } else {
        row_rect.min.x + x
    };
    let gy = row_rect.center().y - galley.size().y / 2.0;
    painter.galley(egui::pos2(gx, gy), galley, color);
}

// ================= 对话框 =================

impl App {
    /// 每帧由 workspace_ui 调用：先收后台事件，再画本页的
    /// 两个对话框（modal_kit 形态）。
    pub(super) fn media_dialogs_ui(&mut self, ctx: &egui::Context) {
        self.media_poll(ctx);
        self.media_compress_dialog_ui(ctx);
        self.media_impact_dialog_ui(ctx);
    }

    /// 压缩对话框：选档位 + 选语义（压衍生默认 / 压原件）。
    /// 压原件提交后不直接执行，先转影响核查对话框。
    fn media_compress_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.media.dialog.take() else {
            return;
        };
        let (n, total_bytes) = {
            let mut bytes = 0i64;
            for h in &dlg.targets {
                if let Some(r) = self.media.rows.iter().find(|r| &r.hash == h) {
                    bytes += r.bytes;
                }
            }
            (dlg.targets.len(), bytes)
        };
        let subtitle = craft_i18n::fmt(
            tr("已选 {n} 张图片 · 合计 {size}"),
            &[
                ("n", n.to_string().as_str()),
                ("size", media_fmt_bytes(total_bytes).as_str()),
            ],
        );
        let tier_labels: Vec<&str> = MEDIA_TIERS.iter().map(|t| t.1).collect();
        let mut submit = false;
        let dialog = super::modal_kit::show(
            ctx,
            super::modal_kit::ModalSpec::new(
                egui::Id::unique("media-compress"),
                tr("压缩图片"),
                ChromeIcon::Cache,
            )
            .subtitle(&subtitle)
            .width(480.0),
            |ui| {
                super::modal_kit::section_label(ui, tr("压缩档位"));
                ui.add_space(6.0);
                if let Some(sel) = segmented(ui, &tier_labels, dlg.tier) {
                    dlg.tier = sel;
                }
                ui.label(tr("只保留 220 / 150 两档压缩档；安全识别为截图、图纸、图表、二维码等的图片默认保持原样。"));
                ui.add_space(14.0);
                super::modal_kit::section_label(ui, tr("压缩方式"));
                ui.add_space(6.0);
                if super::modal_kit::choice_row(
                    ui,
                    tr("保留原图（推荐）"),
                    tr("生成供导出选用的压缩副本，不修改库内页面，也不会释放原图占用的本地空间。"),
                    !dlg.original,
                ) {
                    dlg.original = false;
                    dlg.permanent = false;
                }
                ui.add_space(6.0);
                if super::modal_kit::choice_row(
                    ui,
                    tr("压原件"),
                    tr("替换当前原图，保留历史恢复。旧图仍可能占用空间，库体积可能暂时增加。下一步核查受影响范围。"),
                    dlg.original && !dlg.permanent,
                ) {
                    dlg.original = true;
                    dlg.permanent = false;
                }
                if dlg.targets.len() == 1 {
                    ui.add_space(6.0);
                    if super::modal_kit::choice_row(
                        ui,
                        tr("永久压缩（单张）"),
                        tr("仅适用于没有历史或共享引用的本地草稿。不会保留当前原图的恢复记录；空间由之后的清理回收。"),
                        dlg.permanent,
                    ) {
                        dlg.original = true;
                        dlg.permanent = true;
                    }
                }
                ui.add_space(14.0);
                super::modal_kit::section_label(ui, tr("安全识别"));
                ui.add_space(6.0);
                ui.checkbox(
                    &mut dlg.force_safety_override,
                    tr("强制压缩被安全识别保留的图片（手动选图专用）"),
                );
                if dlg.force_safety_override {
                    ui.label(
                        egui::RichText::new(tr(
                            "安全识别是启发式判断，可能误判：被保留的图可能是截图、图纸、图表或二维码，强制压缩可能压糊文字和线条。压原件/永久压缩还会在下一步逐图展示拒绝原因并再次确认。",
                        ))
                        .color(palette_color(CHIP_ORANGE_FG)),
                    );
                    ui.checkbox(
                        &mut dlg.force_ack,
                        tr("我了解风险，仍要强制压缩"),
                    );
                } else {
                    dlg.force_ack = false;
                }
                let primary_label = if dlg.original {
                    tr("核查受影响范围")
                } else {
                    tr("开始压缩")
                };
                if super::modal_kit::footer(
                    ui,
                    primary_label,
                    !dlg.targets.is_empty() && dlg.effective_tier().is_some() && dlg.force_ready(),
                ) {
                    submit = true;
                }
            },
        );
        if let Some(tier) = submit.then(|| dlg.effective_tier()).flatten() {
            let tier_key = tier.cache_key().into_owned();
            if dlg.original {
                // 压原件：先逐图核查受影响范围，确认框回来
                // 才允许执行（media_impact_dialog_ui）。
                self.media.impact = Some(MediaImpactDialog {
                    permanent: dlg.permanent,
                    targets: dlg.targets.clone(),
                    tier,
                    loading: true,
                    items: Vec::new(),
                    failed: Vec::new(),
                    force_ack: dlg.force_ack,
                    force_safety_override: dlg.force_safety_override,
                });
                if let Some(local) = self.local.clone() {
                    let gen = self.media.gen;
                    let tx = self.media.tx.clone();
                    let targets = dlg.targets.clone();
                    let tier_for_impact = tier_key.clone();
                    let permanent = dlg.permanent;
                    let force = dlg.force_safety_override;
                    std::thread::spawn(move || {
                        let results: Vec<(String, Result<MediaImpactUi, String>)> = targets
                            .into_iter()
                            .map(|h| {
                                let r = core_media_original_impact(&local, &h, &tier_for_impact, permanent, force);
                                (h, r)
                            })
                            .collect();
                        let _ = tx.send(MediaEvent::ImpactDone(gen, results));
                    });
                } else if let Some(d) = &mut self.media.impact {
                    d.loading = false;
                    d.failed = dlg
                        .targets
                        .iter()
                        .map(|h| (h.clone(), "当前没有打开的本地库".to_string()))
                        .collect();
                }
            } else {
                self.media_start_job(MediaJobKind::Derivative, tier_key, dlg.targets.clone(), None, dlg.force_safety_override);
            }
        } else if !dialog.should_close() {
            self.media.dialog = Some(dlg);
        }
    }

    /// 压原件 / 永久压缩确认：确认前展示预检全部结果——原大小
    /// →预计压缩后、预计节省、全部拒绝原因、安全识别原因与
    /// 启发式误判提示；被识别闸拒时给强制二次确认（勾选后按
    /// force 重新预检，永久确认令牌随之重发）。硬拒绝（非识别
    /// 闸）或预计不省空间时确认禁用，不再确认后才拒。
    fn media_impact_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.media.impact.take() else {
            return;
        };
        let mut confirm = false;
        let force_ack_before = dlg.force_ack;
        // 预检汇总（确认按钮门与展示共用同一口径）。
        let hard_rejected = dlg.items.iter().any(|(_, item)| {
            !item.rejection_reasons.is_empty() && !item.safety_gate_rejected
        });
        let safety_rejected = dlg.items.iter().any(|(_, item)| item.safety_gate_rejected);
        let any_will_change = dlg.items.iter().any(|(_, item)| item.will_change);
        let confirm_ready = !dlg.loading
            && !dlg.items.is_empty()
            && !hard_rejected
            && any_will_change
            && (!safety_rejected || dlg.force_safety_override)
            && (!dlg.permanent
                || dlg.items.first().is_some_and(|(_, item)| item.permanent_confirmation.is_some()));
        let dialog = super::modal_kit::show(
            ctx,
            super::modal_kit::ModalSpec::new(
                egui::Id::unique("media-compress-original"),
                if dlg.permanent { tr("永久压缩 · 二次确认") } else { tr("压缩原件 · 确认") },
                ChromeIcon::Cache,
            )
            .width(520.0),
            |ui| {
                ui.label(craft_i18n::fmt(
                    tr("目标分辨率：{quality}"),
                    &[("quality", &media_tier_label(dlg.tier.cache_key().as_ref()))],
                ));
                if dlg.loading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            egui::RichText::new(tr("正在核查受影响范围…"))
                                .size(12.5)
                                .color(palette_color(TEXT_WEAK)),
                        );
                    });
                } else {
                    // 逐图预检：大小变化、节省、全部拒绝原因。
                    for (hash, item) in &dlg.items {
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(craft_i18n::fmt(
                                tr("图片 {hash}：{original} → {compressed}，预计节省 {saving}"),
                                &[
                                    ("hash", media_short_hash(hash).as_str()),
                                    ("original", media_fmt_bytes(item.original_bytes).as_str()),
                                    (
                                        "compressed",
                                        item.compressed_bytes
                                            .map(media_fmt_bytes)
                                            .unwrap_or_else(|| tr("无法预计").to_string())
                                            .as_str(),
                                    ),
                                    ("saving", media_fmt_bytes(item.estimated_saving_bytes).as_str()),
                                ],
                            ))
                            .size(12.5)
                            .strong()
                            .color(palette_color(TEXT_MAIN)),
                        );
                        if !item.will_change {
                            ui.label(tr("这张图预计不会变小，执行将原样保留（不计成功）。"));
                        }
                        for reason in &item.rejection_reasons {
                            ui.label(
                                egui::RichText::new(craft_i18n::fmt(
                                    tr("拒绝原因：{reason}"),
                                    &[("reason", reason.as_str())],
                                ))
                                .size(12.5)
                                .color(palette_color(ROSE)),
                            );
                        }
                        if let Some(reason) = &item.safety_reason {
                            ui.label(craft_i18n::fmt(
                                tr("安全识别：{reason}"),
                                &[("reason", reason.as_str())],
                            ));
                        }
                        for warning in &item.warnings {
                            ui.label(
                                egui::RichText::new(warning.as_str())
                                    .size(12.5)
                                    .color(palette_color(CHIP_ORANGE_FG)),
                            );
                        }
                    }
                    for (_, reason) in &dlg.failed {
                        ui.label(
                            egui::RichText::new(craft_i18n::fmt(
                                tr("预检失败：{reason}"),
                                &[("reason", reason.as_str())],
                            ))
                            .color(palette_color(ROSE)),
                        );
                    }
                    ui.add_space(6.0);
                    ui.label(tr("安全识别是启发式判断，可能误判：被判为照片的图也可能含文字/线条，被保留的图也可能其实是照片。"));
                    if dlg.permanent {
                        if let Some((_, item)) = dlg.items.first() {
                            ui.label(craft_i18n::fmt(
                                tr("将永久替换 {pages} 个草稿页面中的原图，本次不会生成可恢复旧图的页面历史，不可恢复。"),
                                &[("pages", item.page_ids.len().to_string().as_str())],
                            ));
                        }
                        ui.label(tr("如果还有冻结演示、历史或其他有效引用保留原图，或者预计不能减少占用，将拒绝此次压缩。空间不会立即释放，预计节省在清理宽限期后才兑现。"));
                    } else {
                        let mut pages = std::collections::HashSet::new();
                        let (mut versions, mut published) = (0i64, 0i64);
                        for (_, v) in &dlg.items {
                            pages.extend(v.page_ids.iter());
                            versions += v.versions;
                            published += v.published_versions;
                        }
                        ui.label(craft_i18n::fmt(
                            tr("影响范围：{pages} 个共享页面。按图片合计，最多涉及 {versions} 个版本，其中正式版最多 {published} 个。仍引用该共享页的版本可能随之更新；冻结快照不变。"),
                            &[
                                ("pages", pages.len().to_string().as_str()),
                                ("versions", versions.to_string().as_str()),
                                ("published", published.to_string().as_str()),
                            ],
                        ));
                        ui.label(tr("可以在页面版本历史中逐页恢复，但没有一次撤销整批的操作。历史、冻结演示或其他引用保留的原图不会释放空间；本次操作也可能增加本地占用。"));
                    }
                    if safety_rejected && !dlg.force_safety_override {
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(tr(
                                "上述图片被安全识别闸保留。如确认这是照片、可以有损压缩，可强制执行；强制可能压糊文字和线条，永久压缩下不可恢复。",
                            ))
                            .strong()
                            .color(palette_color(CHIP_ORANGE_FG)),
                        );
                        ui.checkbox(
                            &mut dlg.force_ack,
                            tr("我了解可能压糊文字/线条且不可恢复，仍要强制压缩"),
                        );
                    }
                }
                if super::modal_kit::footer(
                    ui,
                    if dlg.permanent { tr("确认永久替换，不保留旧图修订") } else { tr("替换当前原图，保留历史") },
                    confirm_ready,
                ) {
                    confirm = true;
                }
            },
        );
        if confirm {
            let targets: Vec<String> = dlg.items.iter().map(|(h, _)| h.clone()).collect();
            let tier_key = dlg.tier.cache_key().into_owned();
            let (kind, confirmation) = if dlg.permanent {
                (MediaJobKind::Permanent, dlg.items.first().and_then(|(_, item)| item.permanent_confirmation.clone()))
            } else {
                (MediaJobKind::Original, None)
            };
            self.media_start_job(kind, tier_key, targets, confirmation, dlg.force_safety_override);
        } else if !dialog.should_close() {
            if dlg.force_ack && !force_ack_before && !dlg.force_safety_override {
                // 强制二次确认：按 force 重新预检，拿到绑定 force
                // 口径的新确认令牌与新预计大小后再允许确认。
                dlg.force_safety_override = true;
                dlg.loading = true;
                dlg.items.clear();
                dlg.failed.clear();
                if let Some(local) = self.local.clone() {
                    let gen = self.media.gen;
                    let tx = self.media.tx.clone();
                    let targets = dlg.targets.clone();
                    let tier_key = dlg.tier.cache_key().into_owned();
                    let permanent = dlg.permanent;
                    std::thread::spawn(move || {
                        let results: Vec<(String, Result<MediaImpactUi, String>)> = targets
                            .into_iter()
                            .map(|h| {
                                let r = core_media_original_impact(&local, &h, &tier_key, permanent, true);
                                (h, r)
                            })
                            .collect();
                        let _ = tx.send(MediaEvent::ImpactDone(gen, results));
                    });
                } else {
                    dlg.loading = false;
                    dlg.failed = dlg
                        .targets
                        .iter()
                        .map(|h| (h.clone(), tr("当前没有打开的本地库").to_string()))
                        .collect();
                }
            }
            self.media.impact = Some(dlg);
        }
    }
}
