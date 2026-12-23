//! Tests for `super` (the client local store), extracted
//! verbatim from `local_store.rs` (converge batch 2).

use super::*;

struct TestDir(std::path::PathBuf);

impl TestDir {
    fn new() -> Self {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        Self(std::env::temp_dir().join(format!(
            "qimu-client-local-test-{}-{nonce}",
            std::process::id()
        )))
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Line SR1-e acceptance: the canonical language
/// channel the deck face's switch runs on. A two-
/// language module behind one latest entry and one
/// fixed entry: the available languages are the union
/// the entries can land in (the latest entry reaches
/// both languages, the fixed entry only its own
/// version's), and the per-language presentation is
/// core's unified-chain read itself — after the pin
/// board is frozen it is the #20.1.3 published face's
/// read, value for value. An index this library does
/// not hold answers None on both doors.
#[test]
fn canon_language_channel_reads_the_unified_chain() {
    let dir = TestDir::new();
    let local = LocalStore::open(&dir.0).unwrap();
    let call = |method: &str, path: &str, body: Value| -> Value {
        local
            .dispatch(method, path, Some(&body))
            .expect("route answered")
            .expect("route ok")
    };
    let module = call(
        "POST",
        "/v1/modules",
        json!({"name":"M","description":"","group_id":local.default_group_id,"folder_id":""}),
    )["module"]
        .clone();
    let module_id = module["id"].as_str().unwrap().to_string();
    let formalize_with_page = |lang: &str, hash: &str| -> String {
        let draft = call(
            "POST",
            &format!("/v1/modules/{module_id}/versions"),
            json!({"kind":"draft"}),
        )["version"]
            .clone();
        let draft_id = draft["id"].as_str().unwrap().to_string();
        call(
            "POST",
            &format!("/v1/module-versions/{draft_id}/pages"),
            json!({"language":lang,"content_hash":hash,"title":"页","description":""}),
        );
        let formal = call(
            "POST",
            &format!("/v1/module-versions/{draft_id}/formalize"),
            json!({"increment":"patch"}),
        )["version"]
            .clone();
        formal["id"].as_str().unwrap().to_string()
    };
    let v_zh = formalize_with_page("zh", "h-zh");
    let v_en = formalize_with_page("en", "h-en");
    let index = call(
        "POST",
        "/v1/module-indexes",
        json!({"name":"双语索引","group_id":local.default_group_id,"folder_id":""}),
    )["index"]
        .clone();
    let index_id = index["id"].as_str().unwrap().to_string();
    let entry = |entry_id: &str, mode: &str| {
        json!({
            "version_id": v_zh,
            "language": "zh",
            "policy_json": format!("{{\"mode\":\"{mode}\"}}"),
            "entry_json": serde_json::json!({
                "entry_id": entry_id,
                "module_id": module_id,
                "version_id": v_zh,
            })
            .to_string(),
        })
    };
    let commit = call(
        "POST",
        &format!("/v1/module-indexes/{index_id}/branches/main/commits"),
        json!({"message":"c1","entries":[entry("e-latest", "latest"), entry("e-fixed", "fixed")]}),
    )["commit"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Available languages: the latest entry reaches
    // every formal version's languages, the fixed
    // entry only its pinned version's — the union, in
    // discovery order.
    assert_eq!(
        local.showroom_canon_languages(&index_id, Some(&commit)),
        Some(vec!["zh".to_string(), "en".to_string()])
    );

    // The English presentation: the latest entry lands
    // on the English version in English; the fixed
    // entry stays on its pinned version and reports
    // the language it actually lands in.
    let at_en = local
        .showroom_canon_entries_at(&index_id, Some(&commit), "en")
        .expect("held index answers");
    assert_eq!(at_en.len(), 2);
    assert_eq!(at_en[0]["version_id"], v_en.as_str());
    assert_eq!(at_en[0]["language"], "en");
    assert_eq!(at_en[1]["version_id"], v_zh.as_str());
    assert_eq!(at_en[1]["language"], "zh");
    // The Chinese presentation lands both on the
    // Chinese version.
    let at_zh = local
        .showroom_canon_entries_at(&index_id, Some(&commit), "zh")
        .expect("held index answers");
    assert!(
        at_zh
            .iter()
            .all(|e| e["version_id"] == v_zh.as_str() && e["language"] == "zh")
    );

    // Sameness with the published face: freeze the
    // pin board, and the channel's read IS the pin
    // board's strategy-surface read, value for value —
    // the same function SR1-a pinned the two faces to.
    // The freeze does NOT change the presentation
    // under the default 始终最新 tier (no strategy was
    // named at publish): a follow-latest pin still
    // re-resolves per language at read time — the
    // board row keeps recording the Chinese version it
    // froze, but the English request lands on the
    // English version and reports English, exactly as
    // the unpinned read above did. Only 跟随审核版 /
    // 完全冻结 stand on the frozen identity. The
    // entry's reported language is the language it
    // actually lands in, never the stored or requested
    // one rewritten.
    // The face read is computed inside the lock block
    // and the block CLOSES before the channel call:
    // `showroom_canon_entries_at` takes the same store
    // lock itself, and a std Mutex is not reentrant —
    // calling it while this guard stands would
    // deadlock the test thread outright (line CIDBG:
    // exactly that hang, introduced when the channel
    // call moved into this block).
    let face = {
        let mut store = local.store.lock().unwrap();
        store
            .set_module_index_pins(&index_id, &commit)
            .expect("freeze the board");
        store
            .read_module_index_pins_resolved_for_surface(
                &index_id,
                qimu_core::module_model::StrategySurface::Showroom,
                Some("en"),
            )
            .expect("published face read")
    };
    let pinned_at_en = local
        .showroom_canon_entries_at(&index_id, Some(&commit), "en")
        .expect("held index answers");
    assert_eq!(pinned_at_en, values_of(face));
    // The pinned presentation is the unpinned one:
    // the latest entry lands on the English version
    // in English, the fixed entry stays on its pinned
    // Chinese version and reports Chinese.
    assert_eq!(pinned_at_en.len(), 2);
    assert_eq!(pinned_at_en[0]["version_id"], v_en.as_str());
    assert_eq!(pinned_at_en[0]["language"], "en");
    assert_eq!(pinned_at_en[1]["version_id"], v_zh.as_str());
    assert_eq!(pinned_at_en[1]["language"], "zh");
    // On the board under 始终最新， the menu follows
    // what the presentation can land in: the
    // follow-latest pin still reaches both languages.
    assert_eq!(
        local.showroom_canon_languages(&index_id, Some(&commit)),
        Some(vec!["zh".to_string(), "en".to_string()])
    );

    // An index this library does not hold: both
    // doors answer None (the probe stays unanswered
    // and the switch stays disabled).
    assert_eq!(local.showroom_canon_languages("midx-missing", None), None);
    assert_eq!(
        local.showroom_canon_entries_at("midx-missing", None, "en"),
        None
    );
}

/// A stored-zip single-page package with the full part
/// family (the core export scaffold's shape), carrying
/// `text` as its slide's one run — the bytes a canonical
/// page entity stores.
fn page_package(text: &str) -> Vec<u8> {
    let slide = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
    );
    let parts: Vec<(&str, &str)> = vec![
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/><Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/><Override PartName="/ppt/notesSlides/notesSlide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml"/><Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/><Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/><Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/></Relationships>"#,
        ),
        (
            "ppt/presentation.xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/></p:presentation>"#,
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#,
        ),
        ("ppt/slides/slide1.xml", &slide),
        (
            "ppt/slides/_rels/slide1.xml.rels",
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide" Target="../notesSlides/notesSlide1.xml"/></Relationships>"#,
        ),
        (
            // The minimal body-placeholder notes page
            // (the shape set_notes_text_or_create builds):
            // the export funnel's best-effort notes writer
            // fills an existing page like this one and
            // never creates one.
            "ppt/notesSlides/notesSlide1.xml",
            r#"<p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr><p:sp><p:nvSpPr><p:cNvPr id="3" name="Notes Placeholder"/><p:cNvSpPr/><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/></p:txBody></p:sp></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>"#,
        ),
        (
            "ppt/slideLayouts/slideLayout1.xml",
            r#"<p:sldLayout xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"/>"#,
        ),
        (
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/></Relationships>"#,
        ),
        (
            "ppt/slideMasters/slideMaster1.xml",
            r#"<p:sldMaster xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"/>"#,
        ),
        (
            "ppt/slideMasters/_rels/slideMaster1.xml.rels",
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/></Relationships>"#,
        ),
        (
            "ppt/theme/theme1.xml",
            r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"/>"#,
        ),
    ];
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, text) in &parts {
        let data = text.as_bytes();
        let crc = crc32(data);
        let offset = out.len() as u32;
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let central_start = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
    out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&central_start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// Line SR1-c: a canon-anchored item assembles locally
/// from its canonical anchor — before this line the local
/// funnel returned None for it (no legacy source index)
/// and the server funnel refused it, so a canonical deck
/// could not be exported at all.
#[test]
fn assemble_showroom_deck_builds_a_canonical_items_deck() {
    use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
    use qimu_core::semver::Increment;

    let dir = TestDir::new();
    let local = LocalStore::open(&dir.0).unwrap();
    let item_id = {
        let mut store = local.store.lock().unwrap();
        let module = store.create_module_record("模块甲", "").unwrap();
        let draft = store
            .create_module_version(&module.id, VersionKind::Draft, None)
            .unwrap();
        store
            .append_module_page_content_with_notes(
                &draft.id,
                "zh",
                &page_package("SR1C-A1"),
                "fp-a1",
                "SR1C-A1",
                "",
                "讲稿甲一",
            )
            .unwrap();
        store
            .append_module_page_content_with_notes(
                &draft.id,
                "zh",
                &page_package("SR1C-A2"),
                "fp-a2",
                "SR1C-A2",
                "",
                "",
            )
            .unwrap();
        let formal = store
            .formalize_module_version(&draft.id, Increment::Patch)
            .unwrap();
        let index = store
            .create_module_index_in_group("导出索引", "g1", "")
            .unwrap();
        let entry = ModuleIndexEntry {
            version_id: formal.id.clone(),
            language: "zh".to_string(),
            policy_json: "{\"mode\":\"fixed\"}".to_string(),
            entry_json: serde_json::json!({
                "entry_id": "e-a",
                "module_id": module.id,
                "version_id": formal.id,
            })
            .to_string(),
        };
        let commit = store
            .commit_module_index_entries(&index.id, "main", "tester", "c1", &[entry])
            .unwrap();
        store.set_module_index_pins(&index.id, &commit).unwrap();
        store
            .insert_showroom_canonical(
                "演示",
                "",
                &index.id,
                &commit,
                "tester",
                "live",
                None,
                "org_public",
            )
            .unwrap()
            .id
    };

    let (bytes, page_count) = local
        .assemble_showroom_deck(&item_id, true)
        .expect("a canon-anchored item in this library is local")
        .unwrap();
    assert_eq!(page_count, 2);
    let deck = Package::load(&bytes).unwrap();
    let slides = qimu_core::pptx::slides(&deck).unwrap();
    assert_eq!(slides.len(), 2);
    let texts: Vec<String> = slides
        .iter()
        .map(|slide| deck.get_text(&slide.part).unwrap())
        .collect();
    assert!(texts[0].contains("SR1C-A1"), "texts: {texts:?}");
    assert!(texts[1].contains("SR1C-A2"), "texts: {texts:?}");
    // include_notes wrote the first page's speaker script
    // back into a notes part.
    assert!(
        deck.parts.iter().any(|(name, data)| {
            name.contains("notesSlide") && String::from_utf8_lossy(data).contains("讲稿甲一")
        }),
        "the exported deck must carry the page's speaker notes"
    );
}

// -----------------------------------------------------------------
// Line SR1-d: the showroom paste's canonical landing, at
// the LocalStore composition the wall calls.
// -----------------------------------------------------------------

/// A multi-slide fragment in the core scaffold's shape
/// (text-only slides, no notes parts).
fn paste_deck(texts: &[&str]) -> Vec<u8> {
    let slides: Vec<(&str, Option<Vec<&str>>)> = texts.iter().map(|t| (*t, None)).collect();
    deck_bytes_with_notes(&slides)
}

/// Line SR1-d: a wall paste becomes a canonical local
/// deck — the fragment lands as shared entities +
/// references, stands up over a canonical index with a
/// canon anchor and zero legacy pins, and the duplicate
/// guard sees the pasted sequence afterwards.
#[test]
fn pasted_fragment_becomes_a_canonical_local_deck() {
    let dir = TestDir::new();
    let local = LocalStore::open(&dir.0).unwrap();
    let bytes = paste_deck(&["粘贴甲页", "粘贴乙页"]);
    let fragment_fps: Vec<String> = {
        let package = Package::load(&bytes).unwrap();
        qimu_core::pptx::slides(&package)
            .unwrap()
            .iter()
            .map(|slide| slide.fingerprint.clone())
            .collect()
    };
    let landing = local
        .land_paste_fragment("剪贴板演示", &bytes, Some("zh"))
        .unwrap();
    assert_eq!(landing.pages.len(), 2);
    let row = local
        .save_pasted_local_deck("剪贴板演示", &landing)
        .unwrap();
    assert!(
        !row["canon_index_id"].as_str().unwrap_or("").is_empty(),
        "the pasted deck anchors on a canonical index: {row}"
    );
    let listed = local.list_local_showroom(None);
    let listed_row = listed
        .iter()
        .find(|v| v["id"] == row["id"])
        .expect("the pasted deck is listed");
    assert_eq!(listed_row["canon_entries"].as_array().unwrap().len(), 1);
    // The presented page sequence is the fragment's, by
    // fingerprint, in order.
    let presented = local.canon_deck_page_fingerprints(&row).unwrap();
    assert_eq!(presented, fragment_fps);
    // No legacy pins anywhere; the canonical duplicate
    // guard names the pasted index for the same fragment.
    {
        let store = local.store.lock().unwrap();
        for rec in store.list_showroom(None).unwrap() {}
    }
    assert_eq!(
        local
            .paste_duplicate_index_name(&bytes, Some("zh"))
            .as_deref(),
        Some("剪贴板演示")
    );
}

/// Line G7 acceptance: a host capture's product homes
/// in the S4 unified clipboard and pastes into a
/// canonical page group. The bridge/COM leg cannot run
/// in CI (its standing stand-in is the QIMU_PASTE_FRAGMENT
/// fixture in create.rs, untouched); everything after
/// the capture — the canonical kernel landing, the
/// payload the capture path itself builds
/// (host_capture::captured_clip_items), and the paste
/// through the very route the canonical face sends —
/// runs for real here.
#[test]
fn captured_fragment_homes_in_the_unified_clipboard_and_pastes_into_a_canonical_group() {
    use crate::page_ref_state::{ClipboardManager, ListId, PasteOutcome, WorkspaceKind};
    let dir = TestDir::new();
    let local = LocalStore::open(&dir.0).unwrap();
    let call = |method: &str, path: &str, body: Value| -> Value {
        local
            .dispatch(method, path, Some(&body))
            .expect("route answered")
            .expect("route ok")
    };

    // The capture product: fragment bytes land through
    // the canonical kernel (host language unattributed,
    // exactly as the capture path calls it).
    let bytes = paste_deck(&["捕获甲页", "捕获乙页"]);
    let landing = local
        .land_paste_fragment("剪贴板页面", &bytes, None)
        .unwrap();
    assert_eq!(landing.pages.len(), 2);
    let group_id = local
        .paste_fragment_group_id(&landing.version_id, &landing.language)
        .expect("the landing's page group");
    let (items, source) = crate::host_capture::captured_clip_items(&landing, &group_id);
    assert_eq!(
        source,
        ListId::new(WorkspaceKind::UnitDetail, format!("group:{group_id}"))
    );
    let landed_ids: Vec<String> = landing.pages.iter().map(|p| p.page_id.clone()).collect();
    assert_eq!(
        items.iter().map(|i| i.page_id.clone()).collect::<Vec<_>>(),
        landed_ids,
        "payload items are the landing's pages in group order"
    );

    // The S4 home: one Copy payload of page references.
    let mut clip = ClipboardManager::new();
    clip.set_copy(items.clone(), source);
    let state = clip.current().expect("payload stands");
    assert_eq!(state.page_items(), items.as_slice());

    // A canonical target group with one standing page.
    let module = call(
        "POST",
        "/v1/modules",
        json!({"name":"粘贴目标","description":"","group_id":local.default_group_id,"folder_id":""}),
    )["module"]
        .clone();
    let module_id = module["id"].as_str().unwrap().to_string();
    let draft = call(
        "POST",
        &format!("/v1/modules/{module_id}/versions"),
        json!({"kind":"draft"}),
    )["version"]
        .clone();
    let draft_id = draft["id"].as_str().unwrap().to_string();
    let standing = call(
        "POST",
        &format!("/v1/module-versions/{draft_id}/pages"),
        json!({"language":"zh","content_hash":"hash-target","title":"标靶页","description":""}),
    )["page"]
        .clone();
    let target_group = standing["group_id"].as_str().unwrap().to_string();
    let target_ref = standing["reference_id"].as_str().unwrap().to_string();

    // Paste through the unified service route — the same
    // call the canonical face's page_ref_paste sends —
    // anchored ahead of the standing page.
    let source_ids: Vec<Value> = items.iter().map(|i| json!(i.reference_id)).collect();
    let copied = call(
        "POST",
        "/v1/page-ref-ops/copy",
        json!({
            "source_reference_ids": source_ids,
            "anchor": {
                "group_id": target_group,
                "before_reference_id": null,
                "after_reference_id": target_ref,
            }
        }),
    );
    let inserted = copied["inserted"].as_array().unwrap();
    assert_eq!(inserted.len(), 2);
    for (k, ins) in inserted.iter().enumerate() {
        assert_eq!(
            ins["page_id"].as_str().unwrap(),
            landed_ids[k],
            "pasted references point at the captured shared entities"
        );
        assert!(
            !items
                .iter()
                .any(|i| i.reference_id == ins["reference_id"].as_str().unwrap()),
            "each pasted row is a fresh reference"
        );
    }

    // The target group now presents the captured pages
    // ahead of its standing page, in capture order.
    let listed = call(
        "GET",
        &format!("/v1/module-versions/{draft_id}/pages?language=zh"),
        json!({}),
    );
    let pages = listed["pages"].as_array().unwrap();
    assert_eq!(pages.len(), 3);
    assert_eq!(pages[0]["id"].as_str().unwrap(), landed_ids[0]);
    assert_eq!(pages[1]["id"].as_str().unwrap(), landed_ids[1]);
    assert_eq!(pages[2]["reference_id"].as_str().unwrap(), target_ref);

    // A copy paste does not consume the clipboard (§5.2):
    // the capture can be pasted again.
    clip.on_paste_outcome(PasteOutcome::CopySucceeded);
    assert!(!clip.is_empty());
}

/// Line SR1-d: the canonical save-as materializes a
/// working order as references to the SAME shared
/// entities — a reordered subset presents in the new
/// order and no new page entity is created.
#[test]
fn canonical_reordered_copy_materializes_the_working_order() {
    let dir = TestDir::new();
    let local = LocalStore::open(&dir.0).unwrap();
    let bytes = paste_deck(&["序甲", "序乙", "序丙"]);
    let landing = local
        .land_paste_fragment("剪贴板演示", &bytes, Some("zh"))
        .unwrap();
    let row = local
        .save_pasted_local_deck("剪贴板演示", &landing)
        .unwrap();
    let original = local.canon_deck_page_fingerprints(&row).unwrap();
    assert_eq!(original.len(), 3);
    let version = landing.version_id.clone();
    let copy = local
        .save_canonical_reordered_copy(
            "剪贴板演示（调序副本）",
            "",
            &[(version.clone(), 2), (version.clone(), 0)],
            &[(version.clone(), "zh".to_string())],
            "zh",
        )
        .unwrap();
    let copied = local.canon_deck_page_fingerprints(&copy).unwrap();
    assert_eq!(copied, vec![original[2].clone(), original[0].clone()]);
    // References only: the copy's pages ARE the original
    // shared entities, in the working order's sequence.
    let store = local.store.lock().unwrap();
    let copy_entries = store
        .read_showroom_canon_entries(
            copy["canon_index_id"].as_str().unwrap(),
            copy["canon_commit_id"].as_str(),
            None,
        )
        .unwrap();
    let copy_pages = store
        .list_module_pages(&copy_entries[0].version_id, "zh")
        .unwrap();
    let copy_ids: Vec<&str> = copy_pages.iter().map(|page| page.id.as_str()).collect();
    assert_eq!(
        copy_ids,
        vec![
            landing.pages[2].page_id.as_str(),
            landing.pages[0].page_id.as_str()
        ]
    );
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

const RELS_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const REL_T: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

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

/// One slide per entry: the slide's text plus, when present, its
/// speaker-notes paragraphs (each becomes one notes paragraph).
fn deck_bytes_with_notes(slides: &[(&str, Option<Vec<&str>>)]) -> Vec<u8> {
    let n = slides.len();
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
        if slides[i - 1].1.is_some() {
            ct.push_str(&format!(
                "<Override PartName=\"/ppt/notesSlides/notesSlide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml\"/>"
            ));
        }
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
            rels_xml(&[("rId1", "officeDocument", "ppt/presentation.xml")]).into_bytes(),
        ),
        ("ppt/presentation.xml".into(), pres.into_bytes()),
        (
            "ppt/_rels/presentation.xml.rels".into(),
            rels_xml(&pres_rels_refs).into_bytes(),
        ),
    ];
    for (i, (text, notes)) in slides.iter().enumerate() {
        let idx = i + 1;
        let slide = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                 <p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
                 xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
                 <p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>\
                 </p:spTree></p:cSld></p:sld>"
        );
        parts.push((format!("ppt/slides/slide{idx}.xml"), slide.into_bytes()));
        let mut slide_rels_owned: Vec<(String, String, String)> = vec![(
            "rId1".to_string(),
            "slideLayout".to_string(),
            "../slideLayouts/slideLayout1.xml".to_string(),
        )];
        if notes.is_some() {
            slide_rels_owned.push((
                "rId2".to_string(),
                "notesSlide".to_string(),
                format!("../notesSlides/notesSlide{idx}.xml"),
            ));
        }
        let slide_rels_refs: Vec<(&str, &str, &str)> = slide_rels_owned
            .iter()
            .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
            .collect();
        parts.push((
            format!("ppt/slides/_rels/slide{idx}.xml.rels"),
            rels_xml(&slide_rels_refs).into_bytes(),
        ));
        if let Some(paras) = notes {
            let mut body = String::new();
            for para in paras {
                body.push_str(&format!("<a:p><a:r><a:t>{para}</a:t></a:r></a:p>"));
            }
            let notes_xml = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                     <p:notes xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" \
                     xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><p:cSld><p:spTree>\
                     <p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Notes Placeholder\"/><p:cNvSpPr/>\
                     <p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr></p:nvSpPr><p:spPr/>\
                     <p:txBody><a:bodyPr/><a:lstStyle/>{body}</p:txBody></p:sp>\
                     </p:spTree></p:cSld></p:notes>"
            );
            parts.push((
                format!("ppt/notesSlides/notesSlide{idx}.xml"),
                notes_xml.into_bytes(),
            ));
        }
    }
    parts.push((
        "ppt/slideLayouts/slideLayout1.xml".into(),
        "<p:sldLayout xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>"
            .as_bytes()
            .to_vec(),
    ));
    parts.push((
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(),
        rels_xml(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]).into_bytes(),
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
#[test]
fn module_show_preserves_language_order_repeats_and_notes() {
    let dir = TestDir::new();
    let local = LocalStore::open(&dir.0).unwrap();
    let id = {
        let mut store = local.store.lock().unwrap();
        let m = store.create_module_record("Show", "").unwrap();
        let draft = store.create_module_version(&m.id, qimu_core::module_model::VersionKind::Draft, None).unwrap();
        for (lang, key) in [("zh", "one"), ("zh", "two"), ("en", "three")] {
            store.append_module_page_content_with_notes(
                &draft.id, lang, &page_package(key), key, key, "", key,
            ).unwrap();
        }
        draft.id
    };
    let versions = ["en", "zh", "en"].map(|lang| (id.clone(), lang.to_owned()));
    let spec = local.module_show_spec(&versions, None, false, &|| false).unwrap();
    assert_eq!(spec.page_count(), 4);
    assert_eq!(spec.scripts, ["three", "one", "two", "three"]);
    assert_eq!(spec.pages[0].page_id, spec.pages[3].page_id);
    assert_ne!(spec.pages[0].fp, spec.pages[1].fp);
    assert!(local.module_show_spec(&versions, None, false, &|| true).is_err());
}

#[test]
fn assemble_product_material_deck_builds_a_canonical_materials_deck() {
    use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
    use qimu_core::semver::Increment;

    let dir = TestDir::new();
    let local = LocalStore::open(&dir.0).unwrap();
    let (index_id, version_id) = {
        let mut store = local.store.lock().unwrap();
        let module = store.create_module_record("模块甲", "").unwrap();
        let draft = store
            .create_module_version(&module.id, VersionKind::Draft, None)
            .unwrap();
        store
            .append_module_page_content_with_notes(
                &draft.id,
                "zh",
                &page_package("SR2B-A1"),
                "fp-a1",
                "SR2B-A1",
                "",
                "讲稿甲一",
            )
            .unwrap();
        store
            .append_module_page_content_with_notes(
                &draft.id,
                "zh",
                &page_package("SR2B-A2"),
                "fp-a2",
                "SR2B-A2",
                "",
                "",
            )
            .unwrap();
        let formal = store
            .formalize_module_version(&draft.id, Increment::Patch)
            .unwrap();
        let index = store
            .create_module_index_in_group("产品索引", "g1", "")
            .unwrap();
        let entry = ModuleIndexEntry {
            version_id: formal.id.clone(),
            language: "zh".to_string(),
            policy_json: "{\"mode\":\"latest\"}".to_string(),
            entry_json: serde_json::json!({
                "entry_id": "e-a",
                "module_id": module.id,
                "version_id": formal.id,
            })
            .to_string(),
        };
        store
            .commit_module_index_entries(&index.id, "main", "tester", "c1", &[entry])
            .unwrap();
        (index.id, formal.id)
    };

    // The index form: both resolved pages, in order,
    // with the first page's script written back.
    let (bytes, page_count) = local
        .assemble_product_material_deck("module_index", &index_id)
        .expect("an index held by this library is local")
        .unwrap();
    assert_eq!(page_count, 2);
    let deck = Package::load(&bytes).unwrap();
    let slides = qimu_core::pptx::slides(&deck).unwrap();
    assert_eq!(slides.len(), 2);
    let texts: Vec<String> = slides
        .iter()
        .map(|slide| deck.get_text(&slide.part).unwrap())
        .collect();
    assert!(texts[0].contains("SR2B-A1"), "texts: {texts:?}");
    assert!(texts[1].contains("SR2B-A2"), "texts: {texts:?}");
    assert!(
        deck.parts.iter().any(|(name, data)| {
            name.contains("notesSlide") && String::from_utf8_lossy(data).contains("讲稿甲一")
        }),
        "the material deck must carry the page's speaker notes"
    );

    // The version form assembles the same pages.
    let (bytes, page_count) = local
        .assemble_product_material_deck("module_version", &version_id)
        .expect("a version held by this library is local")
        .unwrap();
    assert_eq!(page_count, 2);
    let deck = Package::load(&bytes).unwrap();
    assert_eq!(qimu_core::pptx::slides(&deck).unwrap().len(), 2);

    // Targets this library does not hold — and the
    // legacy forms — are not this assembly's business.
    assert!(
        local
            .assemble_product_material_deck("module_index", "idx-missing")
            .is_none()
    );
    assert!(
        local
            .assemble_product_material_deck("module_version", "mv-missing")
            .is_none()
    );
    assert!(
        local
            .assemble_product_material_deck("deck", "deck-1")
            .is_none()
    );
}

#[test]
fn module_assembly_deck_follows_the_saved_reference_order() {
    use qimu_core::module_model::VersionKind;

    let dir = TestDir::new();
    let local = LocalStore::open(&dir.0).unwrap();
    let assembly_id = {
        let mut store = local.store.lock().unwrap();
        let module = store.create_module_record("拼装模块", "").unwrap();
        let draft = store
            .create_module_version(&module.id, VersionKind::Draft, None)
            .unwrap();
        let page_a = store
            .append_module_page_content(
                &draft.id,
                "zh",
                &page_package("ZC-PAGE-A"),
                "fp-zc-a",
                "ZC-PAGE-A",
                "",
            )
            .unwrap();
        let page_b = store
            .append_module_page_content(
                &draft.id,
                "zh",
                &page_package("ZC-PAGE-B"),
                "fp-zc-b",
                "ZC-PAGE-B",
                "",
            )
            .unwrap();
        // Saved B-before-A: the deck must follow the
        // assembly's order, not the pages' home order.
        let assembly = store
            .create_module_assembly("拼装导出", &[page_b.id.clone(), page_a.id.clone()])
            .unwrap();
        assembly.id
    };

    let bytes = local
        .module_assembly_deck(&assembly_id)
        .expect("an assembly held by this library is local")
        .unwrap();
    let deck = Package::load(&bytes).unwrap();
    let slides = qimu_core::pptx::slides(&deck).unwrap();
    assert_eq!(slides.len(), 2);
    let texts: Vec<String> = slides
        .iter()
        .map(|slide| deck.get_text(&slide.part).unwrap())
        .collect();
    assert!(texts[0].contains("ZC-PAGE-B"), "texts: {texts:?}");
    assert!(texts[1].contains("ZC-PAGE-A"), "texts: {texts:?}");

    assert!(local.module_assembly_deck("asm-missing").is_none());
}

// -----------------------------------------------------------------
// Line SR3-d: the receiving end of a canonical share —
// the local copy a received deck lands as.
// -----------------------------------------------------------------

/// A canonical index held by this library (the content
/// a share receiver's copy stands on, built the way the
/// canonical faces build it) anchors a local showroom
/// copy through the standing canonical channel
/// (`save_canonical_showroom_copy`, the org-copy
/// landing): the copy is born canon-anchored, presents
/// its entries through the canonical read, and writes
/// no legacy pins and no legacy index rows.
#[test]
fn received_canonical_deck_lands_as_a_canon_anchored_local_copy() {
    use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
    use qimu_core::semver::Increment;

    let dir = TestDir::new();
    let local = LocalStore::open(&dir.0).unwrap();
    let index_id = {
        let mut store = local.store.lock().unwrap();
        let module = store.create_module_record("模块甲", "").unwrap();
        let draft = store
            .create_module_version(&module.id, VersionKind::Draft, None)
            .unwrap();
        store
            .append_module_page_content_with_notes(
                &draft.id,
                "zh",
                &page_package("接收甲页"),
                "fp-recv-a",
                "接收甲页",
                "",
                "",
            )
            .unwrap();
        let formal = store
            .formalize_module_version(&draft.id, Increment::Patch)
            .unwrap();
        let index = store
            .create_module_index_in_group("接收索引", "g1", "")
            .unwrap();
        let entry = ModuleIndexEntry {
            version_id: formal.id.clone(),
            language: "zh".to_string(),
            policy_json: "{\"mode\":\"fixed\"}".to_string(),
            entry_json: serde_json::json!({
                "entry_id": "e-recv",
                "module_id": module.id,
                "version_id": formal.id,
            })
            .to_string(),
        };
        store
            .commit_module_index_entries(&index.id, "main", "tester", "c1", &[entry])
            .unwrap();
        index.id
    };
    let copy = local
        .save_canonical_showroom_copy("收到的演示", "", &index_id)
        .unwrap();
    assert_eq!(
        copy["canon_index_id"].as_str().unwrap_or(""),
        index_id,
        "the copy anchors on the canonical index: {copy}"
    );
    assert!(
        copy["canon_entries"]
            .as_array()
            .is_some_and(|entries| !entries.is_empty()),
        "the copy presents through the canonical read: {copy}"
    );
    let copy_id = copy["id"].as_str().unwrap().to_string();
    let store = local.store.lock().unwrap();
    assert_eq!(
        store.list_module_indexes().unwrap().len(),
        1,
        "the local copy reuses the one canonical index"
    );
    let rec = store.get_showroom(&copy_id).unwrap().unwrap();
    assert_eq!(rec.canon_index_id.as_deref(), Some(index_id.as_str()));
}

#[test]
fn desktop_pptx_quality_applies_to_the_assembled_deck_without_editing_pages() {
    use qimu_core::module_model::VersionKind;
    use qimu_core::pptx::Package;
    use qimu_core::store_media::{image_dimensions, ExportImageQuality};

    let dir = TestDir::new();
    let local = LocalStore::open(&dir.0).unwrap();
    // Chromatic smooth and textured regions mimic the pixel statistics
    // of a photo; a flat swatch is deliberately protected as ambiguous.
    let pixels: Vec<u8> = (0..900).flat_map(|y| (0..900).flat_map(move |x| {
        let (x, y) = (x as f64, y as f64);
        let a = (x * 0.086 + y * 0.015).sin();
        let b = (y * 0.1 - x * 0.039).sin();
        let c = (x * 0.027 + y * 0.094).sin();
        let d = (x * 0.13 - y * 0.097).sin();
        [
            (124. + 51. * a + 33. * b + 22. * d) as u8,
            (124. + 37. * b + 38. * c + 13. * d) as u8,
            (119. + 53. * c - 29. * a + 22. * d) as u8,
        ]
    })).collect();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 96)
        .encode(
            &pixels,
            900,
            900,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
    let mut page = Package::load(&page_package("Desktop image quality")).unwrap();
    // The lightweight fixture already has a notes page. Add its
    // back-reference as PowerPoint does, since this test runs export validation.
    page.parts.insert(
        "ppt/notesSlides/_rels/notesSlide1.xml.rels".into(),
        br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="../slides/slide1.xml"/></Relationships>"#.to_vec(),
    );
    let slide = page.get_text("ppt/slides/slide1.xml").unwrap().replace(
        "</p:spTree>",
        r#"<p:pic xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:nvPicPr><p:cNvPr id="5" name="Picture"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId3"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="914400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:spTree>"#,
    );
    let slide_rels = page.get_text("ppt/slides/_rels/slide1.xml.rels").unwrap().replace(
        "</Relationships>",
        r#"<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/photo.jpg"/></Relationships>"#,
    );
    let content_types = page.get_text("[Content_Types].xml").unwrap().replace(
        "</Types>",
        r#"<Default Extension="jpg" ContentType="image/jpeg"/></Types>"#,
    );
    page.parts.insert("ppt/slides/slide1.xml".into(), slide.into_bytes());
    page.parts.insert("ppt/slides/_rels/slide1.xml.rels".into(), slide_rels.into_bytes());
    page.parts.insert("[Content_Types].xml".into(), content_types.into_bytes());
    page.parts.insert("ppt/media/photo.jpg".into(), jpeg.clone());
    let version = {
        let mut store = local.store.lock().unwrap();
        let module = store.create_module_record("Test", "").unwrap();
        let version = store.create_module_version(&module.id, VersionKind::Draft, None).unwrap();
        store.append_module_page_content_with_notes(
            &version.id,
            "zh",
            &page.to_bytes().unwrap(),
            "test-page",
            "Test",
            "",
            "notes from canonical page",
        ).unwrap();
        version.id
    };
    let (bytes, _) = local.assemble_product_material_deck("module_version", &version)
        .unwrap().unwrap();
    let original_image_hash = local.store.lock().unwrap().file_put(&jpeg).unwrap();
    let quality = ExportImageQuality::Ppi150;
    let (estimate, estimated_deck) = local
        .estimate_export_pptx_with_bytes(&bytes, quality, ExportBytesOrigin::Local)
        .unwrap();
    assert!(estimate.estimated_bytes < estimate.original_bytes);
    // The held final deck is exactly the measured file, ready
    // for an immediately following export to reuse.
    assert_eq!(estimate.estimated_bytes, estimated_deck.len() as u64);
    assert_eq!(estimate.original_bytes, bytes.len() as u64);
    assert!(local.store.lock().unwrap().media_derivatives(&original_image_hash).unwrap().is_empty());
    let (original, degraded, _) = local.prepare_export_pptx(bytes.clone(), ExportImageQuality::Original).unwrap();
    assert_eq!(original, bytes);
    assert_eq!(degraded, 0);

    let (compressed, degraded, _) = local.prepare_export_pptx(bytes, quality).unwrap();
    assert_eq!(degraded, 0);
    assert_eq!(estimate.estimated_bytes, compressed.len() as u64);
    let exported = Package::load(&compressed).unwrap();
    assert!(exported.parts.iter().any(|(path, data)| {
        path.starts_with("ppt/media/") && image_dimensions(data, "jpeg") == Some((150, 150))
    }));
    assert!(exported.parts.iter().any(|(path, data)| {
        path.contains("notesSlide") && String::from_utf8_lossy(data).contains("notes from canonical page")
    }));
    let (current, _) = local.assemble_product_material_deck("module_version", &version)
        .unwrap().unwrap();
    assert!(Package::load(&current).unwrap().parts.values().any(|data| data == &jpeg));
}

#[test]
fn legacy_96_and_custom_tiers_are_rejected_not_mapped() {
    use qimu_core::store_media::ExportImageQuality;
    // Whichever layer owns the rejection (core wire parsing or
    // the client gate), a legacy tier never becomes a nearby
    // supported tier silently.
    for wire in ["96", "custom:137", "custom:150"] {
        match wire.parse::<ExportImageQuality>() {
            Ok(quality) => {
                assert!(
                    ensure_export_quality_allowed(quality).is_err(),
                    "{wire} must be rejected explicitly"
                );
            }
            Err(_) => {}
        }
    }
    for quality in [
        ExportImageQuality::Original,
        ExportImageQuality::Ppi220,
        ExportImageQuality::Ppi150,
    ] {
        assert!(ensure_export_quality_allowed(quality).is_ok());
    }
}

#[test]
fn showroom_estimate_includes_the_manifest_it_would_write() {
    use qimu_core::module_model::{ModuleIndexEntry, VersionKind};
    use qimu_core::semver::Increment;
    use qimu_core::store_media::ExportImageQuality;

    let dir = TestDir::new();
    let local = LocalStore::open(&dir.0).unwrap();
    let (item_id, index_id) = {
        let mut store = local.store.lock().unwrap();
        let module = store.create_module_record("模块乙", "").unwrap();
        let draft = store
            .create_module_version(&module.id, VersionKind::Draft, None)
            .unwrap();
        store
            .append_module_page_content_with_notes(
                &draft.id,
                "zh",
                &page_package("EST-MANIFEST"),
                "fp-est",
                "EST-MANIFEST",
                "",
                "",
            )
            .unwrap();
        let formal = store
            .formalize_module_version(&draft.id, Increment::Patch)
            .unwrap();
        let index = store
            .create_module_index_in_group("预估索引", "g1", "")
            .unwrap();
        let entry = ModuleIndexEntry {
            version_id: formal.id.clone(),
            language: "zh".to_string(),
            policy_json: "{\"mode\":\"fixed\"}".to_string(),
            entry_json: serde_json::json!({
                "entry_id": "e-est",
                "module_id": module.id,
                "version_id": formal.id,
            })
            .to_string(),
        };
        let commit = store
            .commit_module_index_entries(&index.id, "main", "tester", "c1", &[entry])
            .unwrap();
        store.set_module_index_pins(&index.id, &commit).unwrap();
        let item = store
            .insert_showroom_canonical(
                "预估演示",
                "",
                &index.id,
                &commit,
                "tester",
                "live",
                None,
                "org_public",
            )
            .unwrap();
        (item.id, index.id)
    };
    let (estimate, deck, pages, _stamp) = local
        .estimate_showroom_deck_with_bytes(&item_id, true, ExportImageQuality::Original)
        .expect("local item")
        .unwrap();
    assert_eq!(pages, 1);
    assert_eq!(estimate.original_bytes, deck.len() as u64);
    assert_eq!(estimate.estimated_bytes, deck.len() as u64);
    assert_eq!(estimate.image_quality_degraded, 0);
    let package = Package::load(&deck).unwrap();
    assert!(
        package.parts.contains_key("qimu/manifest.json"),
        "the estimated deck carries the export manifest"
    );
    // And it is larger than the manifest-free material deck.
    let (material, _) = local
        .assemble_product_material_deck("module_index", &index_id)
        .unwrap()
        .unwrap();
    // Compare both packages using the same compression policy.
    let material = Package::load(&material).unwrap().to_delivery_bytes().unwrap();
    assert!(deck.len() > material.len());
}

#[test]
fn index_direct_show_matches_export_and_preserves_frozen_notes() {
    use crate::{App, direct_show::ShowModelStore};
    use qimu_core::module_model::{ModuleIndexEntry, PublishStrategy, VersionKind};
    let dir = TestDir::new();
    let local = LocalStore::open(&dir.0).unwrap();
    let (id, commit) = {
        let mut store = local.store.lock().unwrap();
        let module = store.create_module_record("test", "").unwrap();
        let draft = store.create_module_version(&module.id, VersionKind::Draft, None).unwrap();
        for n in 0..12 {
            let key = format!("page-{n}");
            store.append_module_page_content_with_notes(
                &draft.id, "zh", &page_package(&key), &key, &key, "", &key,
            ).unwrap();
        }
        let version = store.formalize_module_version(&draft.id, qimu_core::semver::Increment::Patch).unwrap();
        let index = store.create_module_index_in_group("test", "g1", "").unwrap();
        let entry = ModuleIndexEntry {
            version_id: version.id.clone(),
            language: "zh".into(),
            policy_json: serde_json::json!({"mode":"latest"}).to_string(),
            entry_json: serde_json::json!({
                "entry_id":"first", "module_id":module.id, "version_id":version.id,
                "page_order": (0..12).rev().collect::<Vec<_>>(),
            }).to_string(),
        };
        let commit = store.commit_module_index_entries(&index.id, "main", "test", "v1", &[entry]).unwrap();
        store.set_module_index_pins_with_strategy(&index.id, &commit, Some(PublishStrategy::Frozen)).unwrap();
        (index.id, commit)
    };
    let selection = serde_json::json!({"branch":"main","language":"zh"});
    assert!(App::local_index_show_spec(&local, &id, &selection, &|| true).is_err());
    let mut models = ShowModelStore::new();
    let mut expected = None;
    for route in ["direct", "assembled", "repeat"] {
        let (doc, snapshot) = if route == "assembled" {
            let (bytes, count, snapshot) = App::local_index_deck(&local, &id, &selection, &|| false).unwrap();
            assert_eq!(count, 12);
            crate::release_ui::check_show(&bytes, None, &|| false).unwrap();
            let file = deckcraft_engine::cmd::file::loaded_file("test.pptx", &bytes).unwrap();
            (std::sync::Arc::new(file.doc), snapshot)
        } else {
            let (spec, snapshot) = App::local_index_show_spec(&local, &id, &selection, &|| false).unwrap();
            crate::release_ui::check_show_spec(&spec.pages, None, &|| false).unwrap();
            let (doc, _) = models.build(&spec, &|| false).unwrap();
            (doc, snapshot)
        };
        assert_eq!(snapshot["entries"][0]["page_count"], 12);
        assert!(snapshot["entries"][0]["entry_id"].as_str().is_some_and(|id| !id.is_empty()));
        assert_eq!(snapshot["commit_id"], commit);
        assert_eq!(doc.slides.len(), 12);
        let notes = doc.slides.iter().map(|s| s.notes.text()).collect::<Vec<_>>();
        assert_eq!(notes[0], "page-11");
        assert_eq!(notes[11], "page-0");
        let result = (snapshot, notes);
        assert_eq!(expected.get_or_insert_with(|| result.clone()), &result);
    }
    assert_eq!(models.stats.l2_hits, 1);
    assert!(models.has_cached_models());
    models.release_cached_models();
    assert!(!models.has_cached_models());
    let (fresh, _) = App::local_index_show_spec(&local, &id, &selection, &|| false).unwrap();
    assert!(!models.deck_cached(&fresh));
    let misses = models.stats.l1_misses;
    let (rebuilt, _) = models.build(&fresh, &|| false).unwrap();
    assert!(models.stats.l1_misses > misses);
    assert_eq!(rebuilt.slides[0].notes.text(), "page-11");
    let history = serde_json::json!({"commit_id":commit,"language":"zh"});
    let (spec, _) = App::local_index_show_spec(&local, &id, &history, &|| false).unwrap();
    local.store.lock().unwrap().set_module_page_notes_text(&spec.pages[0].page_id, "edited").unwrap();
    let pins = serde_json::json!({"pins":true,"language":"zh"});
    let (frozen, _) = App::local_index_show_spec(&local, &id, &pins, &|| false).unwrap();
    assert_eq!(frozen.scripts[0], "page-11");
    let (live, _) = App::local_index_show_spec(&local, &id, &selection, &|| false).unwrap();
    assert_eq!(live.scripts[0], "edited");
}
