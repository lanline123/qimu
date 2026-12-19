//! 分享字节管线的共享纯工艺层（收敛第 6 批）。
//!
//! 分享字节有三个入口座位，传输各异、故意不并：同步座
//! （share_dialogs 的 share_*_bytes 家族，局域网分享与
//! 内联消费者用）、worker 孪生座（produce 的
//! acquire_subject，链接分享与外部打开用）、底栏导出座
//! （deck_bar 的 canon_*_bytes）。三座逐字相同的部分
//! 收在这里：本地优先的回退判定、服务端导出载荷提取、
//! canonical 版本字节、拆单页/拼整册工艺与各 subject
//! 的组装。文案差异（导出座「没有可导出的页面」走
//! tr()、分享座「没有可分享的页面」为字面量等）由调用
//! 方以参数给出，一字不改；端点、请求体与传输仍归各座。

use super::*;

/// The local-first verdict every acquisition leg shares:
/// a local assembly that produced bytes wins; a local
/// failure only logs (the server export is the fallback);
/// no local verdict (the target is not in this library)
/// falls through the same way.
pub(super) fn local_first<T>(
    attempt: Option<Result<(Vec<u8>, T), String>>,
    log_prefix: &str,
) -> Option<(Vec<u8>, T)> {
    match attempt {
        Some(Ok(pair)) => Some(pair),
        Some(Err(e)) => {
            startup_log(&format!("{log_prefix}：{e}"));
            None
        }
        None => None,
    }
}

/// The bytes inside a server export response: its
/// `data_base64` payload, or the seat's own
/// missing-payload wording.
pub(super) fn server_export_bytes(v: &Value, missing: &str) -> Result<Vec<u8>, String> {
    let data = v
        .get("data_base64")
        .and_then(|x| x.as_str())
        .ok_or_else(|| missing.to_string())?;
    b64d(data)
}

/// One canonical module version's deck bytes through the
/// local material channel: a module is a local-only
/// object (ruling G3), so there is no server leg; a
/// version this library does not hold cannot be acquired
/// (`missing` is each seat's own wording for that).
pub(super) fn canon_version_bytes(
    local: Option<&local_store::LocalStore>,
    version_id: &str,
    missing: String,
) -> Result<Vec<u8>, String> {
    match local.and_then(|l| l.assemble_product_material_deck("module_version", version_id)) {
        Some(Ok((bytes, _))) => Ok(bytes),
        Some(Err(e)) => Err(e),
        None => Err(missing),
    }
}

/// Split a whole deck into single-page packages, in
/// page order. `load_err` prefixes both the load and
/// the slide-count failures (every seat words them
/// alike); `split_err` words a split failure by slot.
pub(super) fn deck_singles(
    bytes: &[u8],
    load_err: &str,
    split_err: impl Fn(usize, &str) -> String,
) -> Result<Vec<qimu_core::pptx::Package>, String> {
    let package =
        qimu_core::pptx::Package::load(bytes).map_err(|e| format!("{load_err}：{e}"))?;
    let count = qimu_core::pptx::slides(&package)
        .map_err(|e| format!("{load_err}：{e}"))?
        .len();
    let mut singles = Vec::with_capacity(count);
    for slot in 0..count {
        singles.push(
            qimu_core::pptx::split_one(&package, slot)
                .map_err(|e| split_err(slot, &e.to_string()))?,
        );
    }
    Ok(singles)
}

/// Assemble single-page packages into one deck's bytes.
/// `assemble_err` prefixes an assembly failure when the
/// seat words one; None passes the assembler's own
/// error through, as the page/product seats do.
pub(super) fn assemble_deck_bytes(
    singles: &[qimu_core::pptx::Package],
    assemble_err: Option<&str>,
) -> Result<Vec<u8>, String> {
    let assembled = match assemble_err {
        Some(prefix) => qimu_core::assemble::assemble(singles)
            .map_err(|e| format!("{prefix}：{e}"))?,
        None => qimu_core::assemble::assemble(singles)?,
    };
    assembled.to_bytes().map_err(|e| format!("{e}"))
}

/// Several canonical versions concatenated into one
/// deck: each version's material deck split to
/// single-page packages and the sequence reassembled.
/// `fetch` is the seat's version-bytes leg; `empty_err`
/// is its wording when no page stands.
pub(super) fn versions_deck_bytes(
    version_ids: &[String],
    empty_err: String,
    mut fetch: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    let mut singles: Vec<qimu_core::pptx::Package> = Vec::new();
    for version_id in version_ids {
        let bytes = fetch(version_id)?;
        singles.extend(deck_singles(&bytes, "读取演示失败", |_, e| {
            format!("拆分页面失败：{e}")
        })?);
    }
    if singles.is_empty() {
        return Err(empty_err);
    }
    assemble_deck_bytes(&singles, Some("组装演示失败"))
}

/// Picked pages of one canonical version: the version's
/// material deck split at the picked slots — the
/// presented language group's page order — and
/// reassembled. Speaker notes ride the material deck's
/// own slides, so nothing is written back.
pub(super) fn version_subset_bytes(
    version_id: &str,
    slots: &[usize],
    empty_err: String,
    mut fetch: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    if slots.is_empty() {
        return Err(empty_err);
    }
    let bytes = fetch(version_id)?;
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
    assemble_deck_bytes(&singles, Some("组装演示失败"))
}

/// A temporary page sequence's deck bytes: every page
/// split out of its version's deck — `fetch` is the
/// seat's version-bytes leg, each version fetched once
/// however many of its pages stand — and the singles
/// assembled in sequence order with their speaker notes
/// written back. Nothing is registered or persisted:
/// the sequence exists only as this call's artifact.
pub(super) fn pages_deck_bytes(
    pages: &[ShowroomPage],
    mut fetch: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    if pages.is_empty() {
        return Err("没有可分享的页面".into());
    }
    let mut decks: std::collections::HashMap<String, qimu_core::pptx::Package> =
        std::collections::HashMap::new();
    let mut singles = Vec::with_capacity(pages.len());
    for page in pages {
        if !decks.contains_key(&page.version_id) {
            let bytes = fetch(&page.version_id)?;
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
    assembled.to_bytes().map_err(|e| format!("{e}"))
}

/// One product material's pages as single-page packages
/// (the product deck's per-material craft; which
/// materials enter, and how their bytes are acquired, is
/// each seat's own loop over its transport).
pub(super) fn material_singles(
    bytes: &[u8],
) -> Result<Vec<qimu_core::pptx::Package>, String> {
    deck_singles(bytes, "无法读取材料稿件", |slot, e| {
        format!("无法提取材料第 {} 页：{e}", slot + 1)
    })
}

/// The product deck's finish: the collected singles
/// assembled into one deck, or the standing refusal
/// when no PPT material contributed a page (PDF and link
/// materials never enter the artifact — the share form's
/// artifact is an importable deck file, as for every
/// subject).
pub(super) fn finish_product_deck(
    singles: &[qimu_core::pptx::Package],
) -> Result<Vec<u8>, String> {
    if singles.is_empty() {
        return Err("产品暂无可分享的 PPT 材料，请先添加演示或索引".into());
    }
    assemble_deck_bytes(singles, None)
}
