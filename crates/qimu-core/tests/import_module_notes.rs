//! Canonical PPTX import speaker-notes carriage (line N1,
//! phase-5 prerequisite gap found by the line-V import audit):
//! the legacy chain reads each slide's speaker notes
//! (`text::notes_text`) and stores them with the version, but
//! the canonical chain used to drop them. Now
//! `import_module_pptx` records every slide's notes on the page
//! entity's canonical content record (`module_page_contents`),
//! judged here on the final DB state: a slide with notes lands
//! with its notes in place, a slide without notes imports
//! cleanly with empty notes, and the notes never feed the
//! language decision (that keeps reading the slide's own text).

mod common;

use common::{deck_bytes_with_notes, temp_root};

use qimu_core::store::Store;
use rusqlite::Connection;
use std::path::Path;


/// The notes recorded in the canonical content records, keyed by
/// page id, read straight from the DB file.
fn db_notes(root: &Path) -> Vec<(String, String)> {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    let mut stmt = conn
        .prepare("SELECT page_id, notes_text FROM module_page_contents")
        .unwrap();
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    rows.collect::<Result<Vec<_>, _>>().unwrap()
}

#[test]
fn canonical_import_records_speaker_notes_per_page() {
    let root = temp_root("notes");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("讲稿模块", "").unwrap();
    let bytes = deck_bytes_with_notes(&[
        ("第一页标题", Some(vec!["第一段讲稿", "第二段讲稿"])),
        ("第二页标题", None),
    ]);
    let (version, imported) = store
        .import_module_pptx(&module.id, "deck.pptx", &bytes, Some("zh"))
        .unwrap();
    assert_eq!(imported, 2);

    // The pages read carries the notes per page, in deck order.
    let pages = store.list_module_pages(&version.id, "zh").unwrap();
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].notes_text, "第一段讲稿\n第二段讲稿");
    assert_eq!(
        pages[1].notes_text, "",
        "a slide without notes imports with empty notes, not an error"
    );

    // DB final state: the notes live on each entity's canonical
    // content record, and the Store read entry agrees.
    let recorded: std::collections::HashMap<String, String> =
        db_notes(&root).into_iter().collect();
    assert_eq!(recorded.len(), 2);
    assert_eq!(
        recorded.get(&pages[0].id).map(String::as_str),
        Some("第一段讲稿\n第二段讲稿")
    );
    assert_eq!(recorded.get(&pages[1].id).map(String::as_str), Some(""));
    assert_eq!(
        store
            .get_module_page_notes_text(&pages[0].id)
            .unwrap()
            .as_deref(),
        Some("第一段讲稿\n第二段讲稿")
    );
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn canonical_import_without_any_notes_keeps_notes_empty() {
    let root = temp_root("plain");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("无讲稿模块", "").unwrap();
    let bytes = deck_bytes_with_notes(&[("只有标题", None), ("第二页", None)]);
    let (version, imported) = store
        .import_module_pptx(&module.id, "deck.pptx", &bytes, Some("zh"))
        .unwrap();
    assert_eq!(imported, 2);
    let pages = store.list_module_pages(&version.id, "zh").unwrap();
    assert!(pages.iter().all(|p| p.notes_text.is_empty()));
    assert!(db_notes(&root).iter().all(|(_, n)| n.is_empty()));
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn notes_do_not_feed_the_import_language_decision() {
    // The language decision reads the slide's own full text only.
    // A Chinese deck whose notes are long English prose must
    // still land in the Chinese group, notes intact.
    let root = temp_root("lang");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("语言判定模块", "").unwrap();
    let bytes = deck_bytes_with_notes(&[(
        "中文标题页内容",
        Some(vec![
            "This speaker note is written entirely in English",
            "and it is long enough to dominate any naive text vote",
        ]),
    )]);
    let (version, imported) = store
        .import_module_pptx(&module.id, "deck.pptx", &bytes, None)
        .unwrap();
    assert_eq!(imported, 1);
    let pages = store.list_module_pages(&version.id, "zh").unwrap();
    assert_eq!(
        pages.len(),
        1,
        "the deck must resolve to the Chinese group from its slide text"
    );
    assert!(pages[0].notes_text.starts_with("This speaker note"));
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
