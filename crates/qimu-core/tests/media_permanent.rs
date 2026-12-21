mod common;

use common::{deck_bytes_multi, rels_xml, temp_root};
use image::{codecs::jpeg::JpegEncoder, ExtendedColorType};
use qimu_core::module_model::VersionKind;
use qimu_core::pptx::Package;
use qimu_core::store::Store;
use sha2::{Digest, Sha256};

fn fixture(label: &str) -> (Store, String, String, String) {
    let root = temp_root(label);
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("test", "").unwrap();
    let draft = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let src = image::RgbImage::from_fn(600, 400, |x, y| {
        let (x, y) = (x as f64, y as f64);
        let a = (x * 0.086 + y * 0.015).sin();
        let b = (y * 0.10 - x * 0.039).sin();
        let c = (x * 0.027 + y * 0.094).sin();
        let d = (x * 0.13 - y * 0.097).sin();
        image::Rgb([
            (124. + 51. * a + 33. * b + 22. * d) as u8,
            (124. + 37. * b + 38. * c + 13. * d) as u8,
            (119. + 53. * c - 29. * a + 22. * d) as u8,
        ])
    });
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 96)
        .encode(src.as_raw(), 600, 400, ExtendedColorType::Rgb8)
        .unwrap();
    let hash = format!("{:x}", Sha256::digest(&jpeg));
    let mut pkg = Package::load(&deck_bytes_multi(&["test"])).unwrap();
    pkg.parts.insert("ppt/media/photo.jpg".into(), jpeg);
    pkg.parts.insert(
        "ppt/slides/_rels/slide1.xml.rels".into(),
        rels_xml(&[
            ("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"),
            ("rPhoto", "image", "../media/photo.jpg"),
        ])
        .into_bytes(),
    );
    let slide = pkg.parts.get_mut("ppt/slides/slide1.xml").unwrap();
    *slide = String::from_utf8(std::mem::take(slide))
        .unwrap()
        .replace(
            "</p:spTree>",
            r#"<p:pic xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
        <p:blipFill><a:blip r:embed="rPhoto"/></p:blipFill>
        <p:spPr><a:xfrm><a:ext cx="1371600" cy="914400"/></a:xfrm></p:spPr>
        </p:pic></p:spTree>"#,
        )
        .into_bytes();
    let bytes = pkg.to_bytes().unwrap();
    let page = store
        .append_module_page_content(&draft.id, "zh", &bytes, "test-fp", "", "")
        .unwrap();
    (store, draft.id, page.id, hash)
}

#[test]
fn permanent_mode_keeps_no_old_revision_and_leaves_reclamation_to_gc() {
    let (store, draft, page_id, hash) = fixture("media-permanent");
    let before = store.list_module_pages(&draft, "zh").unwrap()[0]
        .content_hash
        .clone();
    let preview = store.media_permanent_impact(&hash, "150").unwrap();
    assert!(preview.eligible, "{:?}", preview.rejections);
    assert_eq!(preview.page_ids, vec![page_id.clone()]);
    assert!(preview.orig_bytes > 0);
    assert!(preview.compressed_bytes.is_some_and(|n| n < preview.orig_bytes));
    assert!(preview.estimated_net_saving_bytes > 0);
    assert!(!preview.warnings.is_empty());
    // Simulate a previously orphaned blob that became live again before
    // the next sweep. A new release must not inherit that expired age.
    store
        .set_setting("file_gc_candidates_v2", &format!(r#"{{"{hash}":1}}"#))
        .unwrap();
    assert!(store
        .compress_media_permanent(&hash, "150", "test", "incorrect")
        .is_err());
    let outcome = store
        .compress_media_permanent(&hash, "150", "test", &preview.confirmation)
        .unwrap();
    assert_eq!(outcome.pages_migrated, 1);
    assert!(outcome.estimated_net_bytes_after_gc > 0);
    assert_ne!(
        store.list_module_pages(&draft, "zh").unwrap()[0].content_hash,
        before
    );
    assert!(!store.referenced_file_hashes().unwrap().contains(&hash));
    assert!(store.file_get(&hash).is_ok(), "no immediate removal");
    let now = 2 * qimu_core::store_gc::FILE_GC_GRACE_MS;
    store.sweep_orphan_files_at(now).unwrap();
    assert!(store.file_get(&hash).is_ok(), "no inherited orphan age");
    let revisions = store.list_module_page_revisions(&page_id).unwrap();
    assert_eq!(revisions.len(), 1);
    assert_ne!(revisions[0].snapshot.content_hash, before);
}

#[test]
fn permanent_mode_protects_preexisting_revision_and_derivative_roots() {
    let (store, draft, page_id, hash) = fixture("media-permanent-protected");
    let before = store.list_module_pages(&draft, "zh").unwrap()[0]
        .content_hash
        .clone();
    let preview = store.media_permanent_impact(&hash, "150").unwrap();
    assert!(store
        .compress_media_derivative(&hash, "150")
        .unwrap()
        .is_some());
    let error = store
        .compress_media_permanent(&hash, "150", "test", &preview.confirmation)
        .unwrap_err();
    assert!(error.contains("仍引用原图"), "{error}");
    assert_eq!(
        store.list_module_pages(&draft, "zh").unwrap()[0].content_hash,
        before
    );
    assert!(store.referenced_file_hashes().unwrap().contains(&hash));
    assert_eq!(store.list_module_page_revisions(&page_id).unwrap().len(), 1);
    let impact = store.media_permanent_impact(&hash, "150").unwrap();
    assert!(!impact.eligible);
    assert!(impact.rejections.iter().any(|r| r.code == "derivative_registered"));
}

#[test]
fn permanent_mode_keeps_frozen_snapshot_package_and_live_page_unchanged() {
    let (mut store, draft, page_id, hash) = fixture("media-permanent-frozen");
    let old = store.list_module_pages(&draft, "zh").unwrap()[0]
        .content_hash
        .clone();
    let snapshot = store.file_get(&old).unwrap();
    let index_id = store.create_module_index("test freeze").unwrap();
    // Fixture only: the manifest references historical bytes by their package
    // hash, independently of current page contents or version identities.
    let conn = rusqlite::Connection::open(store.root().join("qimu.db")).unwrap();
    conn.execute(
        "INSERT INTO module_index_frozen_pages(index_id,sequence,entry_position,page_position,page_id,content_hash)
         VALUES(?1,0,0,0,?2,?3)",
        rusqlite::params![index_id, page_id, old],
    ).unwrap();
    drop(conn);

    let preview = store.media_permanent_impact(&hash, "150").unwrap();
    assert!(!preview.eligible, "frozen root must be caught in precheck");
    assert!(preview
        .rejections
        .iter()
        .any(|r| r.code == "root_still_referenced"));
    let error = store
        .compress_media_permanent(&hash, "150", "test", &preview.confirmation)
        .unwrap_err();
    assert!(error.contains("仍引用原图"), "{error}");
    assert_eq!(
        store.list_module_pages(&draft, "zh").unwrap()[0].content_hash,
        old
    );
    assert_eq!(store.file_get(&old).unwrap(), snapshot);
    assert!(store.referenced_file_hashes().unwrap().contains(&hash));
}

#[test]
fn incomplete_media_schema_stops_collection_instead_of_guessing_references() {
    let root = temp_root("permanent-legacy-audit");
    let store = Store::open(&root).unwrap();
    let orig = store.file_put(b"legacy-original").unwrap();
    let dst = store.file_put(b"legacy-compressed").unwrap();
    let conn = rusqlite::Connection::open(store.root().join("qimu.db")).unwrap();
    conn.execute_batch("ALTER TABLE media_inplace_log DROP COLUMN keep_source;")
        .unwrap();
    conn.execute(
        "INSERT INTO media_inplace_log(orig_hash,new_hash,tier,quality,orig_bytes,new_bytes,created_ms)
         VALUES(?1,?2,'96',75,15,17,1)",
        rusqlite::params![orig, dst],
    ).unwrap();
    drop(conn);

    let reader = Store::open_readonly(&root).unwrap();
    assert!(reader.referenced_file_hashes().is_err());
}

#[test]
fn permanent_precheck_rejects_retired_tiers_and_png() {
    let (store, _draft, _page_id, hash) = fixture("media-permanent-tiers");
    for tier in ["96", "custom:150"] {
        let err = store.media_permanent_impact(&hash, tier).unwrap_err();
        assert!(err.contains("图片品质只能选原图"), "{err}");
        assert!(store
            .compress_media_permanent(&hash, tier, "test", "x")
            .unwrap_err()
            .contains("图片品质只能选原图、150 PPI 或 220 PPI。"));
    }
}

#[test]
fn original_reimport_respects_compression_until_explicit_restore() {
    let (mut store, draft, id, hash) = fixture("media-import-quality");
    let read = |s: &Store| {
        let row = &s.list_module_pages(&draft, "zh").unwrap()[0];
        s.file_get(&row.content_hash).unwrap()
    };
    let source = read(&store);
    let preview = store.media_permanent_impact(&hash, "150").unwrap();
    store.compress_media_permanent(&hash, "150", "test", &preview.confirmation).unwrap();
    let small = read(&store);
    let photo = |data: &[u8]| Package::load(data).unwrap().parts["ppt/media/photo.jpg"].clone();
    assert_ne!(photo(&source), photo(&small));
    assert!(store.picture_choices(&source, false).unwrap().is_empty());
    let opened = store.open_module_import(&source, Some("zh"), "original.pptx").unwrap();
    assert_eq!(opened.pages[0].known_page_id.as_ref(), Some(&id));
    assert_eq!(photo(&store.file_get(&opened.deck_hash).unwrap()), photo(&small));
    assert_eq!(read(&store), small);

    let choices = store.picture_choices(&source, true).unwrap();
    assert_eq!(choices.len(), 1);
    store.choose_pictures(&[(&choices[0], true)]).unwrap();
    assert_eq!(photo(&read(&store)), photo(&source));
    assert!(store.choose_pictures(&[(&choices[0], true)]).is_err());
    let opened = store.open_module_import(&small, Some("zh"), "small.pptx").unwrap();
    assert_eq!(opened.pages[0].known_page_id.as_ref(), Some(&id));
    assert_eq!(photo(&store.file_get(&opened.deck_hash).unwrap()), photo(&source));
    assert_eq!(store.list_module_page_revisions(&id).unwrap().len(), 2);
}

#[test]
fn similar_picture_requires_matching_structure_and_confirmation() {
    let (mut store, draft, id, _) = fixture("media-quality-similarity");
    let page = &store.list_module_pages(&draft, "zh").unwrap()[0];
    let bytes = store.file_get(&page.content_hash).unwrap();
    let mut pkg = Package::load(&bytes).unwrap();
    let photo = pkg.parts.get_mut("ppt/media/photo.jpg").unwrap();
    let enlarged = image::load_from_memory(photo).unwrap()
        .resize_exact(1200, 800, image::imageops::FilterType::Triangle);
    photo.clear();
    JpegEncoder::new_with_quality(photo, 98).encode_image(&enlarged).unwrap();
    let big = pkg.to_bytes().unwrap();
    let choices = store.picture_choices(&big, false).unwrap();
    assert_eq!(choices.len(), 1);
    assert!(choices[0].can_upgrade);
    assert_eq!(store.list_module_pages(&draft, "zh").unwrap()[0].content_hash, page.content_hash);
    let slide = pkg.parts.get_mut("ppt/slides/slide1.xml").unwrap();
    *slide = String::from_utf8(std::mem::take(slide)).unwrap()
        .replace("1371600", "1371601").into_bytes();
    assert!(store.picture_choices(&pkg.to_bytes().unwrap(), false).unwrap().is_empty());

    store.choose_pictures(&[(&choices[0], true)]).unwrap();
    let opened = store.open_module_import(&bytes, Some("zh"), "original-small.pptx").unwrap();
    assert_eq!(opened.pages[0].known_page_id.as_ref(), Some(&id));
}
