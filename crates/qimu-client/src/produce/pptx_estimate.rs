//! Read-only PPTX export previews. These jobs never go through a real export
//! or save endpoint: closing the dialog cannot leave files or ledger rows.
//! The encoded final deck of a local estimate is held in memory (keyed by
//! target snapshot + tier) for the immediately following export, so the
//! images are not encoded twice; it is never written to disk or the DB.
use super::*;
use qimu_core::store_media::PptxSizeEstimate;
use std::sync::Arc;

/// Captured from the picker, with no data sent to the network except the
/// existing resource IDs and quality selection for organization material.
pub(crate) enum PptxEstimateSource {
    Canonical {
        bytes: Arc<Vec<u8>>,
        origin: ExportBytesOrigin,
    },
    RemoteIndex { id: String, selection: Value },
    RemoteVersion {
        version_id: String,
        language: Option<String>,
    },
    Showroom(String),
    WallBatch(Vec<String>),
}

const MAX_ESTIMATE_ITEMS: usize = 24;
const MAX_CANONICAL_ARCHIVE_BYTES: usize = 512 * 1024 * 1024;

fn estimate_limit() -> String {
    tr("文件过大或项目过多，无法预估；仍可直接导出。").to_string()
}

fn unavailable() -> String {
    tr("未能估算导出大小").to_string()
}

fn check_cancelled(token: u64) -> Result<(), String> {
    if pptx_estimate_cancelled(token) {
        Err(PPTX_ESTIMATE_CANCELLED.to_string())
    } else {
        Ok(())
    }
}

/// An old server has no estimate endpoint (404) or rejects the
/// quality field; say so in plain words instead of relaying the
/// raw transport error into the dialog.
fn estimate_server_error(error: String) -> String {
    let lower = error.to_ascii_lowercase();
    if lower.contains("404")
        || lower.contains("not found")
        || error.contains("不存在")
        || lower.contains("image_quality")
    {
        tr("服务端版本过旧，不支持导出大小预估；仍可直接导出。").to_string()
    } else {
        error
    }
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
    for (reason, count) in part.safety_kept_reasons {
        if let Some(row) = total
            .safety_kept_reasons
            .iter_mut()
            .find(|(existing, _)| *existing == reason)
        {
            row.1 = row.1.saturating_add(count);
        } else {
            total.safety_kept_reasons.push((reason, count));
        }
    }
    Ok(())
}

pub(super) async fn run(
    client: &RemoteClient,
    snap: &RouteSnap,
    source: PptxEstimateSource,
    quality: ExportImageQuality,
    keep_layouts: bool,
    cancel_token: u64,
    knocked: &mut bool,
) -> Result<PptxSizeEstimate, String> {
    crate::local_store::ensure_export_quality_allowed(quality)?;
    check_cancelled(cancel_token)?;
    match source {
        PptxEstimateSource::Canonical { bytes, origin } => {
            if bytes.len() > MAX_CANONICAL_ARCHIVE_BYTES {
                return Err(estimate_limit());
            }
            let local = snap.local.clone();
            let captured = Arc::clone(&bytes);
            let (estimate, final_bytes) = tokio::task::spawn_blocking(move || {
                let slim = super::prepare_layouts(&captured, keep_layouts)?;
                let payload = slim.as_deref().unwrap_or(&captured);
                match local {
                    Some(local) => local.estimate_export_pptx_with_bytes(payload, quality, origin),
                    None if quality == ExportImageQuality::Original => {
                        qimu_core::pptx::check_exportable(payload)?;
                        Ok((
                            PptxSizeEstimate {
                                original_bytes: payload.len() as u64,
                                estimated_bytes: payload.len() as u64,
                                image_quality_degraded: 0,
                                safety_kept_reasons: Vec::new(),
                            },
                            slim.unwrap_or_else(|| captured.as_ref().clone()),
                        ))
                    }
                    None => Err(tr("本地库未打开").to_string()),
                }
            })
            .await
            .map_err(|e| e.to_string())??;
            check_cancelled(cancel_token)?;
            store_estimate_cache(vec![CachedEstimateDeck::new(
                EstimateCacheKey::Canonical {
                    keep_layouts,
                    source: bytes,
                    quality,
                },
                final_bytes,
                0,
                estimate.image_quality_degraded,
                estimate.safety_kept_reasons.clone(),
            )]);
            Ok(estimate)
        }
        PptxEstimateSource::RemoteIndex { id, mut selection } => {
            if !snap.may_knock || snap.server.is_empty() {
                return Err(unavailable());
            }
            selection["keep_layouts"] = json!(keep_layouts);
            selection["image_quality"] = json!(quality);
            scrub_empty_language(&mut selection);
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
                .map_err(|error| estimate_server_error(error.into_string()))?;
            check_cancelled(cancel_token)?;
            require_applied_export_quality(&response, quality)
                .map_err(|_| estimate_server_error("image_quality".into()))?;
            require_applied_keep_layouts(&response, keep_layouts, true)?;
            serde_json::from_value(response["estimate"].clone()).map_err(|_| unavailable())
        }
        PptxEstimateSource::RemoteVersion {
            version_id,
            language,
        } => {
            if !snap.may_knock || snap.server.is_empty() {
                return Err(unavailable());
            }
            *knocked = true;
            let mut body = json!({ "image_quality": quality, "keep_layouts": keep_layouts });
            if let Some(language) = language.as_deref() {
                insert_language(&mut body, language);
            }
            let response = client
                .call(
                    &snap.server,
                    snap.token.as_deref(),
                    "POST",
                    &format!("/v1/module-versions/{version_id}/export-estimate"),
                    Some(body),
                )
                .await
                .map_err(|error| estimate_server_error(error.into_string()))?;
            check_cancelled(cancel_token)?;
            require_applied_export_quality(&response, quality)
                .map_err(|_| estimate_server_error("image_quality".into()))?;
            require_applied_keep_layouts(&response, keep_layouts, true)?;
            serde_json::from_value(response["estimate"].clone()).map_err(|_| unavailable())
        }
        PptxEstimateSource::Showroom(id) => {
            let (estimate, cached) =
                showroom(client, snap, id, quality, keep_layouts, cancel_token, knocked).await?;
            check_cancelled(cancel_token)?;
            store_estimate_cache(cached.into_iter().collect());
            Ok(estimate)
        }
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
                safety_kept_reasons: Vec::new(),
            };
            let mut cached = Vec::new();
            // A wall batch writes one PPTX per item, so adding their
            // estimates is meaningful. If any item is missing, show no
            // total rather than silently pretending the partial total is all.
            for id in ids {
                check_cancelled(cancel_token)?;
                let (part, entry) =
                    showroom(client, snap, id, quality, keep_layouts, cancel_token, knocked).await?;
                add_estimate(&mut total, part)?;
                cached.extend(entry);
            }
            check_cancelled(cancel_token)?;
            store_estimate_cache(cached);
            Ok(total)
        }
    }
}

async fn showroom(
    client: &RemoteClient,
    snap: &RouteSnap,
    id: String,
    quality: ExportImageQuality,
    keep_layouts: bool,
    cancel_token: u64,
    knocked: &mut bool,
) -> Result<(PptxSizeEstimate, Option<CachedEstimateDeck>), String> {
    if let Some(local) = snap.local.clone() {
        let local_id = id.clone();
        let language = snap.presentation_language(&id).to_owned();
        let estimate = tokio::task::spawn_blocking(move || {
            local.estimate_showroom_in_language(&local_id, true, &language, quality, keep_layouts)
        })
        .await
        .map_err(|e| e.to_string())?;
        check_cancelled(cancel_token)?;
        match estimate {
            Some(Ok((estimate, bytes, pages, stamp))) => {
                // The numbers describe the snapshot at `stamp`;
                // if the library moved under the estimate, say
                // so instead of presenting a stale size.
                if let Some(current) =
                    snap.local.as_ref().and_then(|local| local.change_stamp())
                {
                    if current != stamp {
                        return Err(tr("内容已变化，请重新预估。").to_string());
                    }
                }
                let entry = CachedEstimateDeck::new(
                    EstimateCacheKey::Showroom {
                        keep_layouts,
                        language: snap.presentation_language(&id).to_owned(),
                        item_id: id,
                        quality,
                        stamp,
                    },
                    bytes,
                    pages,
                    estimate.image_quality_degraded,
                    estimate.safety_kept_reasons.clone(),
                );
                return Ok((estimate, Some(entry)));
            }
            Some(Err(error)) => return Err(error),
            // Not held locally, or organization bytes at a
            // non-original tier: the server quality leg, the
            // same routing as the true export.
            None => {}
        }
    }
    if !snap.may_knock || snap.server.is_empty() {
        return Err(tr(
            "这份演示需要连接组织服务器才能预估所选图片品质的大小；仍可改用原始品质或连接后重试。",
        )
        .to_string());
    }
    *knocked = true;
    // Keep speaker notes in the preview, like the LAN PPTX export.
    let mut body = json!({ "kind": "personal", "include_notes": true, "image_quality": quality, "keep_layouts": keep_layouts });
    insert_language(&mut body, snap.presentation_language(&id));
    let wire = client
        .call(
            &snap.server,
            snap.token.as_deref(),
            "POST",
            &format!("/v1/showroom/{id}/export-estimate"),
            Some(body),
        )
        .await
        .map_err(|f| estimate_server_error(f.into_string()))?;
    check_cancelled(cancel_token)?;
    require_applied_export_quality(&wire, quality)
        .map_err(|_| estimate_server_error("image_quality".into()))?;
    require_applied_keep_layouts(&wire, keep_layouts, false)?;
    let estimate =
        serde_json::from_value(wire["estimate"].clone()).map_err(|_| unavailable())?;
    Ok((estimate, None))
}
