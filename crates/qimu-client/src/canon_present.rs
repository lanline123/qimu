//! 演示对象（新版发布演示的客户端座位，线 VP / 规划 VG 的
//! 总前置 P0）：已发布 canonical 演示在客户端的统一形态。
//!
//! The canonical presentation object — the client seat of a
//! published presentation (line VP, plan VG's prerequisite
//! P0). The object itself is core's `CanonPresentation`:
//! a showroom item's canonical anchor read through the
//! unified resolution chain into its entry/page sequence —
//! the same read the server's member-side channel
//! (`/v1/presentations`) serves and the #20.1.3 published
//! face renders, so the walls, the detail faces and a
//! landed copy all consume ONE shape. This module carries
//! the wire shapes around that object: the list channel's
//! summary rows, the channel's paths, and the fetch
//! bundle's wire decoding — the landing itself is
//! `LocalStore::land_canon_presentation` over core's
//! landing, and locally published items answer the same
//! detail/fetch paths from the local dispatch (see
//! local_dispatch), so a consumer cannot tell a local item
//! from an organization item by the shape it receives.
//!
//! Line VY: the #211 detail family (the deck frame and
//! its 缩略 / 普通 / 备注 views) consumes the object
//! through `App::canon_item_presentation` below; the
//! showroom walls migrate onto the list channel in their
//! own wave.

use super::*;
use std::collections::HashMap;

pub use qimu_core::canon_presentation::{
    CanonLanding, CanonPresentation, CanonPresentationEntry, CanonPresentationPage,
};
pub use qimu_core::store::CanonSubmissionManifest;

/// One row of the list channel (`GET /v1/presentations`):
/// the item record as served, plus the presentation summary
/// the channel read for it (page/entry counts, the landed
/// languages, the cover page) — the facts a wall card
/// presents without opening the presentation.
#[derive(Debug, Clone, Default)]
pub struct CanonPresentationSummary {
    pub item: Value,
    pub entry_count: i64,
    pub page_count: i64,
    pub languages: Vec<String>,
    pub cover_page_id: Option<String>,
}

impl CanonPresentationSummary {
    pub fn from_row(row: &Value) -> Self {
        CanonPresentationSummary {
            item: row.clone(),
            entry_count: i(row, "entry_count"),
            page_count: i(row, "page_count"),
            languages: row
                .get("languages")
                .and_then(Value::as_array)
                .map(|langs| {
                    langs
                        .iter()
                        .filter_map(|l| l.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            cover_page_id: row
                .get("cover_page_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        }
    }

    pub fn id(&self) -> String {
        s(&self.item, "id")
    }

    pub fn title(&self) -> String {
        s(&self.item, "title")
    }

    /// The publication scope frozen at publish time
    /// (§7.8 tier or `group:<id>`), verbatim.
    pub fn scope(&self) -> String {
        s(&self.item, "scope")
    }
}

/// The list channel's path: the approved canonical
/// presentations, optionally narrowed to one scope bucket
/// (`org` | `dept` | `group` | `public` | `private`) and
/// steered to the caller's presented language.
pub fn presentations_list_path(scope: Option<&str>, lang: &str) -> String {
    let mut params: Vec<String> = Vec::new();
    if let Some(scope) = scope.filter(|s| !s.is_empty()) {
        params.push(format!("scope={}", query_component(scope)));
    }
    if !lang.is_empty() {
        params.push(format!("lang={}", query_component(lang)));
    }
    if params.is_empty() {
        "/v1/presentations".to_string()
    } else {
        format!("/v1/presentations?{}", params.join("&"))
    }
}

/// The detail channel's path: one presentation's full
/// object (item + resolved entry/page sequence).
pub fn presentation_path(item_id: &str, lang: &str) -> String {
    if lang.is_empty() {
        format!("/v1/presentations/{item_id}")
    } else {
        format!(
            "/v1/presentations/{item_id}?lang={}",
            query_component(lang)
        )
    }
}

/// The fetch channel's path: one presentation's
/// object-level bundle for landing.
pub fn presentation_fetch_path(item_id: &str, lang: &str) -> String {
    if lang.is_empty() {
        format!("/v1/presentations/{item_id}/fetch")
    } else {
        format!(
            "/v1/presentations/{item_id}/fetch?lang={}",
            query_component(lang)
        )
    }
}

/// The presentation channel's thumbnail door (line WU):
/// one page of the presentation rendered server-side,
/// addressed by the gated showroom id — `page` indexes the
/// presentation's flattened page sequence, so the cover is
/// page 0.
pub fn presentation_thumb_path(item_id: &str, page: usize, lang: &str) -> String {
    if lang.is_empty() {
        format!("/v1/presentations/{item_id}/thumb/{page}")
    } else {
        format!(
            "/v1/presentations/{item_id}/thumb/{page}?lang={}",
            query_component(lang)
        )
    }
}

impl App {
    /// The canonical presentation object of a canon-anchored
    /// showroom item (line VY): the #211 detail family's one
    /// read of a canonical deck. The detail door answers
    /// from the local dispatch for items this library holds
    /// and from the server for organization items, in the
    /// one wire shape, so a consumer cannot tell the two
    /// apart. The requested language is the standing deck
    /// frame's switch target when this item's deck stands
    /// open switched (a switched presentation is a re-read
    /// at the target, never a counterpart lookup), else the
    /// caller's content-language preference — the language
    /// the wall presented the item in. None when the item
    /// is not canon-anchored or the read fails; the caller
    /// keeps its honest empty posture.
    pub(crate) fn canon_item_presentation(&self, item: &Value) -> Option<CanonPresentation> {
        if !showroom_is_canon(item) {
            return None;
        }
        let item_id = s(item, "id");
        if item_id.is_empty() {
            return None;
        }
        let lang = match self.showroom.stack.top() {
            SrFrame::Deck(d) if s(&d.item, "id") == item_id => {
                d.view_lang.clone().unwrap_or_else(|| self.pref_lang())
            }
            _ => self.pref_lang(),
        };
        let payload = self
            .call_work("GET", &presentation_path(&item_id, &lang), None)
            .ok()?;
        presentation_from_detail(&payload)
            .ok()
            .map(|(_, presentation)| presentation)
    }
}

/// Parse a detail-channel payload into the presentation
/// object. The item half rides back to the caller
/// untouched; the presentation half is core's object,
/// deserialized from the same JSON the server serialized
/// it from — one definition on both ends of the wire.
pub fn presentation_from_detail(
    payload: &Value,
) -> Result<(Value, CanonPresentation), String> {
    let presentation: CanonPresentation = serde_json::from_value(
        payload
            .get("presentation")
            .cloned()
            .unwrap_or(Value::Null),
    )
    .map_err(|e| format!("演示对象解析失败：{e}"))?;
    Ok((payload.get("item").cloned().unwrap_or(Value::Null), presentation))
}

/// Decode a fetch-channel payload into the landing's
/// inputs: the format-2 manifest and the page bytes keyed
/// by the content hash the manifest declares. The landing
/// itself re-verifies every file against its declared
/// hash before writing (core's `land_canon_presentation`),
/// so a corrupt bundle fails there, never lands halfway.
pub fn fetch_bundle_from_wire(
    payload: &Value,
) -> Result<(CanonSubmissionManifest, HashMap<String, Vec<u8>>), String> {
    let manifest: CanonSubmissionManifest = serde_json::from_value(
        payload.get("manifest").cloned().unwrap_or(Value::Null),
    )
    .map_err(|e| format!("演示包清单解析失败：{e}"))?;
    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    for file in payload
        .get("files")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let hash = s(file, "content_hash");
        if hash.is_empty() {
            return Err("演示包文件缺少内容哈希".to_string());
        }
        files.insert(hash, b64d(&s(file, "data_base64"))?);
    }
    Ok((manifest, files))
}
