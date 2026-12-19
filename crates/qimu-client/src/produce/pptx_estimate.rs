//! Read-only PPTX export previews. These jobs never go through a real export
//! or save endpoint: closing the dialog cannot leave files or ledger rows.
use super::*;
use qimu_core::store_media::PptxSizeEstimate;
use std::sync::Arc;

/// Captured from the picker, with no data sent to the network except the
/// existing resource IDs and quality selection for organization material.
pub(crate) enum PptxEstimateSource {
    Canonical(Arc<Vec<u8>>),
    RemoteIndex { id: String, selection: Value },
    Showroom(String),
    WallBatch(Vec<String>),
    Product(String),
}

const MAX_ESTIMATE_ITEMS: usize = 24;
const MAX_MATERIAL_ARCHIVE_BYTES: usize = 192 * 1024 * 1024;
const MAX_CANONICAL_ARCHIVE_BYTES: usize = 512 * 1024 * 1024;

fn estimate_limit() -> String {
    tr("文件过大或项目过多，无法预估；仍可直接导出。").to_string()
}

fn unavailable() -> String {
    tr("未能估算导出大小").to_string()
}

fn add_estimate(total: &mut PptxSizeEstimate, part: PptxSizeEstimate) -> Result<(), String> {
    total.original_bytes = total
        .original_bytes
        .checked_add(part.original_bytes)
        .ok_or_else(estimate_limit)?;
    total.estimated_bytes = total
        .estimated_bytes
        .checked_add(part.estimated_bytes)
        .ok_or_else(estimate_limit)?;
    total.image_quality_degraded = total
        .image_quality_degraded
        .saturating_add(part.image_quality_degraded);
    Ok(())
}

pub(super) async fn run(
    client: &RemoteClient,
    snap: &RouteSnap,
    source: PptxEstimateSource,
    quality: ExportImageQuality,
    knocked: &mut bool,
) -> Result<PptxSizeEstimate, String> {
    match source {
        PptxEstimateSource::Canonical(bytes) => {
            if bytes.len() > MAX_CANONICAL_ARCHIVE_BYTES {
                return Err(estimate_limit());
            }
            let local = snap.local.clone();
            tokio::task::spawn_blocking(move || match local {
                Some(local) => local.estimate_export_pptx(&bytes, quality),
                None if quality == ExportImageQuality::Original => {
                    qimu_core::pptx::check_exportable(&bytes)?;
                    Ok(PptxSizeEstimate {
                        original_bytes: bytes.len() as u64,
                        estimated_bytes: bytes.len() as u64,
                        image_quality_degraded: 0,
                    })
                }
                None => Err(tr("本地库未打开").to_string()),
            })
            .await
            .map_err(|e| e.to_string())?
        }
        PptxEstimateSource::RemoteIndex { id, mut selection } => {
            if !snap.may_knock || snap.server.is_empty() {
                return Err(unavailable());
            }
            selection["image_quality"] = json!(quality);
            *knocked = true;
            let response = client
                .call(
                    &snap.server,
                    snap.token.as_deref(),
                    "POST",
                    &format!("/v1/module-indexes/{id}/export-estimate"),
                    Some(selection),
                )
                .await
                .map_err(|error| error.into_string())?;
            serde_json::from_value(response["estimate"].clone()).map_err(|_| unavailable())
        }
        PptxEstimateSource::Showroom(id) => showroom(client, snap, id, quality, knocked).await,
        PptxEstimateSource::WallBatch(ids) => {
            if ids.is_empty() {
                return Err(unavailable());
            }
            if ids.len() > MAX_ESTIMATE_ITEMS {
                return Err(estimate_limit());
            }
            let mut total = PptxSizeEstimate {
                original_bytes: 0,
                estimated_bytes: 0,
                image_quality_degraded: 0,
            };
            // A wall batch writes one PPTX per item, so adding their
            // estimates is meaningful. If any item is missing, show no
            // total rather than silently pretending the partial total is all.
            for id in ids {
                add_estimate(
                    &mut total,
                    showroom(client, snap, id, quality, knocked).await?,
                )?;
            }
            Ok(total)
        }
        PptxEstimateSource::Product(id) => {
            let path = format!("/v1/products/{id}");
            let (k, response) = exec_work_once(client, snap, "GET", &path, None).await;
            *knocked |= k;
            let detail = response.map_err(|f| f.into_string())?;
            let materials = detail["materials"]
                .as_array()
                .ok_or_else(unavailable)?
                .iter()
                .filter(|m| s(m, "kind") == "ppt")
                .filter_map(|m| {
                    let kind = s(m, "ref_kind");
                    matches!(
                        kind.as_str(),
                        "module_index" | "module_version" | "showroom"
                    )
                    .then(|| (kind, s(m, "ref_id")))
                })
                .collect::<Vec<_>>();
            if materials.len() > MAX_ESTIMATE_ITEMS {
                return Err(estimate_limit());
            }
            let local = snap.local.clone();
            tokio::task::spawn_blocking(move || {
                let local = local.as_deref().ok_or_else(remote_product_unavailable)?;
                product(local, materials, quality)
            })
            .await
            .map_err(|e| e.to_string())?
        }
    }
}

async fn showroom(
    client: &RemoteClient,
    snap: &RouteSnap,
    id: String,
    quality: ExportImageQuality,
    knocked: &mut bool,
) -> Result<PptxSizeEstimate, String> {
    if let Some(local) = snap.local.clone() {
        let local_id = id.clone();
        let estimate = tokio::task::spawn_blocking(move || {
            local.estimate_showroom_deck(&local_id, true, quality)
        })
        .await
        .map_err(|e| e.to_string())?;
        match estimate {
            Some(Ok(estimate)) => return Ok(estimate),
            Some(Err(error)) => return Err(error),
            None => {}
        }
    }
    if !snap.may_knock || snap.server.is_empty() {
        return Err(unavailable());
    }
    *knocked = true;
    let wire = client
        .call(
            &snap.server,
            snap.token.as_deref(),
            "POST",
            &format!("/v1/showroom/{id}/export-estimate"),
            // Keep speaker notes in the preview, like the LAN PPTX export.
            Some(json!({ "kind": "personal", "include_notes": true, "image_quality": quality })),
        )
        .await
        .map_err(|f| f.into_string())?;
    serde_json::from_value(wire["estimate"].clone()).map_err(|_| unavailable())
}

fn remote_product_unavailable() -> String {
    tr("部分产品演示材料不在本地，无法预估合并后的大小；仍可直接导出。").to_string()
}

fn product(
    local: &crate::local_store::LocalStore,
    materials: Vec<(String, String)>,
    quality: ExportImageQuality,
) -> Result<PptxSizeEstimate, String> {
    if materials.is_empty() {
        return Err(tr("产品暂无可导出的 PPT 材料，请先添加演示或索引").to_string());
    }
    let mut original = Vec::new();
    let mut selected = Vec::new();
    let mut archive_bytes = 0usize;
    let mut degraded = 0usize;
    let need_selected = quality != ExportImageQuality::Original;
    for (kind, id) in materials {
        let (bytes, _) = local
            .assemble_product_material_deck(&kind, &id)
            .ok_or_else(remote_product_unavailable)??;
        archive_bytes = archive_bytes
            .checked_add(bytes.len())
            .ok_or_else(estimate_limit)?;
        if archive_bytes > MAX_MATERIAL_ARCHIVE_BYTES {
            return Err(estimate_limit());
        }
        let (changed, item_degraded) = local.render_export_pptx_quality(&bytes, quality, true)?;
        // Counts can overlap when materials share images; the UI only
        // indicates whether any image was known to be quality-limited.
        degraded = degraded.saturating_add(item_degraded);
        if need_selected {
            selected.extend(material_singles(changed.as_deref().unwrap_or(&bytes))?);
        }
        original.extend(material_singles(&bytes)?);
    }
    // A product (unlike a wall batch) exports one reassembled PPTX, with
    // deduplication, so the material estimates must not simply be added.
    let original_bytes = finish_product_deck(&original)?.len() as u64;
    drop(original);
    let estimated_bytes = if need_selected {
        finish_product_deck(&selected)?.len() as u64
    } else {
        original_bytes
    };
    Ok(PptxSizeEstimate {
        original_bytes,
        estimated_bytes,
        image_quality_degraded: degraded,
    })
}
