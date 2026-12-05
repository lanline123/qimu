//! The working-data dispatch face of `LocalStore`: the
//! router that serves the working-data REST paths from the
//! local library in-process, plus its route helpers (split
//! from `local_store.rs`; the methods below are the same
//! `impl LocalStore` block, continued).
//!
//! Split into a directory module (long-file split S5a): the
//! lease/edit-lock machinery lives in `lease`, the route
//! dispatcher in `dispatch`, the JSON payload helpers in
//! `payload`, and the deck/entry-set builders in `deck`.
//! New code lands in the submodule of its domain, not here.

use crate::content_detail::lang_code_of;
use crate::local_store::{values_of, LocalStore};
use crate::tr;
use qimu_core::manifest::{Binding, Manifest, SourceRef};
use qimu_core::pptx::{self, Package};
use qimu_core::store::{EditLockRec, FolderDeleteMode, Store, TrashRec, UserRec};
use serde_json::{json, Value};
use std::collections::BTreeMap;

mod deck;
mod dispatch;
mod lease;
mod payload;

pub(super) use dispatch::DispatchOutcome;
pub(super) use lease::{claimed_write, lazy_lease_id, EDIT_LOCK_TTL_MS, LAZY_LEASE_TTL_MS};
pub(crate) use deck::{
    build_deck_local, build_deck_local_asof, entries_deck_spec, entry_set_entries,
    entry_set_pages_of, payload_with_names, resolved_entries, resolved_entries_at,
    resolved_entries_at_lang, resolved_entries_pinned, resolved_entries_pinned_present,
    spec_pages_for, unit_json, unit_pages_entries, unit_pages_specs_of, EntrySetPage,
    UnitPagesSpec,
};

#[cfg(test)]
mod tests {
    use super::*;
    use qimu_core::model::{EntryPolicy, IndexEntry};

    fn temp_root(tag: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "qimu-local-{tag}-{}-{stamp}",
            std::process::id()
        ))
    }

    /// The merge dialog only ever calls the queue endpoints, so a local
    /// library must answer them itself. These arms used to be missing,
    /// which made every merge in local mode (no server) fail at the
    /// preview step: the dispatcher returned None and the caller fell
    /// through to REST.
    #[test]
    fn local_dispatch_answers_batch_merge_routes() {
        let root = temp_root("batchmerge");
        let local = LocalStore::open(&root).unwrap();
        let index_id = {
            let store = local.store.lock().unwrap();
            let unit = store
                .create_unit(
                    "封面",
                    None,
                    &local.default_group_id,
                    &local.owner.display_name,
                    "zh-CN",
                    "",
                )
                .unwrap();
            let rend = store
                .get_or_create_rendition(&unit.id, "standard", "zh-CN")
                .unwrap();
            let index = store
                .create_index(
                    "演示",
                    None,
                    &local.default_group_id,
                    &local.owner.display_name,
                    "company",
                    Vec::new(),
                )
                .unwrap();
            store
                .create_branch(&index.id, "b1", "main", &local.owner.display_name)
                .unwrap();
            store
                .create_commit(
                    &index.id,
                    "b1",
                    &local.owner.display_name,
                    "加封面",
                    vec![IndexEntry {
                        unit_id: qimu_core::model::Id(unit.id.clone()),
                        rendition_id: qimu_core::model::Id(rend.id.clone()),
                        lang: String::new(),
                        policy: EntryPolicy::FollowLatest,
                        locked_semver: None,
                        excerpt_slots: None,
                        provisional: None,
                    }],
                )
                .unwrap();
            index.id
        };

        let preview = local
            .dispatch(
                "POST",
                &format!("/v1/indexes/{index_id}/merge/batch/preview"),
                Some(&json!({ "from": ["b1"], "into": "main" })),
            )
            .expect("the batch preview must be served locally, not fall through to REST")
            .expect("batch preview must succeed");
        assert_eq!(preview["steps"].as_array().map(Vec::len), Some(1));
        assert!(preview["clean"].as_bool().unwrap_or(false));
        assert_eq!(preview["blocked_at"], Value::Null);

        let done = local
            .dispatch(
                "POST",
                &format!("/v1/indexes/{index_id}/merge/batch"),
                Some(&json!({ "from": ["b1"], "into": "main", "resolutions": {} })),
            )
            .expect("the batch execute must be served locally")
            .expect("batch execute must succeed");
        assert_eq!(done["commits"].as_array().map(Vec::len), Some(1));

        // Queue order survives the round trip: re-running the same queue
        // is a no-op with a reason, not an error.
        let again = local
            .dispatch(
                "POST",
                &format!("/v1/indexes/{index_id}/merge/batch"),
                Some(&json!({ "from": ["b1"], "into": "main" })),
            )
            .expect("route stays served")
            .expect("a fully merged queue is a no-op, not a failure");
        assert!(again["commits"].as_array().is_some_and(Vec::is_empty));
        assert_eq!(again["skipped"].as_array().map(Vec::len), Some(1));

        drop(local);
        let _ = std::fs::remove_dir_all(&root);
    }

    // ---- paste landing chain (paste-language fix, 2026-12-05) ----
    //
    // The builder below is the core test suite's minimal
    // deck builder, copied so the publish arm's fragment
    // sanity check has a real package to load.

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn build_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        let mut central: Vec<u8> = Vec::new();
        for (name, data) in entries {
            let crc = crc32(data);
            let size = data.len() as u32;
            let offset = out.len() as u32;
            let name = name.as_bytes();
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0x21u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name);
            out.extend_from_slice(data);
            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0x21u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name);
        }
        let cd_start = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_start.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    const RELS_NS: &str =
        "http://schemas.openxmlformats.org/package/2006/relationships";
    const REL_T: &str =
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

    fn rels_xml(rels: &[(&str, &str, &str)]) -> String {
        let mut s = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"{RELS_NS}\">"
        );
        for (id, ty, target) in rels {
            s.push_str(&format!(
                "<Relationship Id=\"{id}\" Type=\"{REL_T}/{ty}\" Target=\"{target}\"/>"
            ));
        }
        s.push_str("</Relationships>");
        s
    }

    fn slide_xml(text: &str) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
             xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
             <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>\
             </p:spTree></p:cSld></p:sld>"
        )
    }

    fn deck_bytes(texts: &[&str]) -> Vec<u8> {
        let n = texts.len();
        let mut ct = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
             <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
             <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
             <Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>",
        );
        for i in 1..=n {
            ct.push_str(&format!(
                "<Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
            ));
        }
        ct.push_str(
            "<Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>\
             <Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>\
             <Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>\
             </Types>",
        );
        let mut sld_ids = String::new();
        let mut pres_rels: Vec<(String, String, String)> = vec![(
            "rId1".into(),
            "slideMaster".into(),
            "slideMasters/slideMaster1.xml".into(),
        )];
        for i in 1..=n {
            sld_ids.push_str(&format!(
                "<p:sldId id=\"{}\" r:id=\"rId{}\"/>",
                255 + i,
                i + 1
            ));
            pres_rels.push((
                format!("rId{}", i + 1),
                "slide".into(),
                format!("slides/slide{i}.xml"),
            ));
        }
        let pres = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
             xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
             <p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
             <p:sldIdLst>{sld_ids}</p:sldIdLst>\
             <p:sldSz cx=\"9144000\" cy=\"5143500\"/></p:presentation>"
        );
        let pres_rels_refs: Vec<(&str, &str, &str)> = pres_rels
            .iter()
            .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
            .collect();
        let mut parts: Vec<(String, Vec<u8>)> = vec![
            ("[Content_Types].xml".into(), ct.into_bytes()),
            (
                "_rels/.rels".into(),
                rels_xml(&[("rId1", "officeDocument", "ppt/presentation.xml")])
                    .into_bytes(),
            ),
            ("ppt/presentation.xml".into(), pres.into_bytes()),
            (
                "ppt/_rels/presentation.xml.rels".into(),
                rels_xml(&pres_rels_refs).into_bytes(),
            ),
        ];
        for (i, text) in texts.iter().enumerate() {
            parts.push((
                format!("ppt/slides/slide{}.xml", i + 1),
                slide_xml(text).into_bytes(),
            ));
            parts.push((
                format!("ppt/slides/_rels/slide{}.xml.rels", i + 1),
                rels_xml(&[("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml")])
                    .into_bytes(),
            ));
        }
        parts.push((
            "ppt/slideLayouts/slideLayout1.xml".into(),
            "<p:sldLayout xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>"
                .as_bytes()
                .to_vec(),
        ));
        parts.push((
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(),
            rels_xml(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")])
                .into_bytes(),
        ));
        parts.push((
            "ppt/slideMasters/slideMaster1.xml".into(),
            "<p:sldMaster xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>"
                .as_bytes()
                .to_vec(),
        ));
        parts.push((
            "ppt/slideMasters/_rels/slideMaster1.xml.rels".into(),
            rels_xml(&[("rId1", "theme", "../theme/theme1.xml")]).into_bytes(),
        ));
        parts.push((
            "ppt/theme/theme1.xml".into(),
            "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"/>"
                .as_bytes()
                .to_vec(),
        ));
        build_zip(&parts)
    }

    /// One paste landing through the dispatch face, shaped
    /// exactly as the fixed publish choke point shapes it:
    /// create (with `lead_lang` when a source language is
    /// attributed) then publish (with the same language).
    /// Returns (unit id, version id).
    fn paste_land(local: &LocalStore, lang: Option<&str>) -> (String, String) {
        let mut create = json!({
            "name": "粘贴成块",
            "group_id": local.default_group_id,
        });
        if let Some(l) = lang {
            create["lead_lang"] = json!(l);
        }
        let created = local
            .dispatch("POST", "/v1/units", Some(&create))
            .expect("unit creation must be served locally")
            .expect("unit creation must succeed");
        let uid = created
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .or_else(|| {
                created
                    .get("unit")
                    .and_then(|u| u.get("id"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
            })
            .expect("creation returns the new unit id");
        let mut publish = json!({
            "data_base64": crate::b64e(&deck_bytes(&["page"])),
            "form": "标准",
            "bump": "minor",
            "note": "剪贴板逐页成块",
        });
        if let Some(l) = lang {
            publish["lang"] = json!(l);
        }
        let ver = local
            .dispatch(
                "POST",
                &format!("/v1/units/{uid}/publish"),
                Some(&publish),
            )
            .expect("publish must be served locally")
            .expect("publish must succeed");
        let vid = ver
            .get("id")
            .and_then(|v| v.as_str())
            .expect("publish returns the new version id")
            .to_string();
        (uid, vid)
    }

    /// The regression this line fixes: a paste whose source
    /// version is English must land as an English block —
    /// the unit's lead_lang AND the version row's birth
    /// language — not silently re-stamped Chinese by the
    /// publish defaults. A Chinese source stays Chinese,
    /// and a source-less paste (the pre-fix request shape:
    /// neither field sent) keeps the standing zh default
    /// byte-for-byte.
    #[test]
    fn paste_publish_lands_the_source_language() {
        let root = temp_root("pastelang");
        let local = LocalStore::open(&root).unwrap();

        let (uid, vid) = paste_land(&local, Some("en"));
        {
            let store = local.store.lock().unwrap();
            assert_eq!(store.get_unit(&uid).unwrap().lead_lang, "en");
            assert_eq!(store.get_version(&vid).unwrap().lang, "en");
        }

        let (uid, vid) = paste_land(&local, Some("zh"));
        {
            let store = local.store.lock().unwrap();
            assert_eq!(store.get_unit(&uid).unwrap().lead_lang, "zh");
            assert_eq!(store.get_version(&vid).unwrap().lang, "zh");
        }

        let (uid, vid) = paste_land(&local, None);
        {
            let store = local.store.lock().unwrap();
            assert_eq!(store.get_unit(&uid).unwrap().lead_lang, "zh");
            assert_eq!(store.get_version(&vid).unwrap().lang, "zh");
        }

        drop(local);
        let _ = std::fs::remove_dir_all(&root);
    }
}
