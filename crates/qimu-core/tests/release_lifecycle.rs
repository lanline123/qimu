mod common;
use common::{deck_bytes, temp_root};
use qimu_core::store::Store;
use rusqlite::Connection;

fn seed(label: &str) -> (std::path::PathBuf, Store, String, String) {
    let root = temp_root(label);
    let mut s = Store::open(&root).unwrap();
    let deck = deck_bytes(&["第一页"], None);
    let opened = s.open_module_import(&deck, Some("zh"), "原稿").unwrap();
    let landed = s
        .commit_module_import_new_modules(&opened, &opened.plan, &deck, "原稿", "grp-a", "")
        .unwrap();
    let index = s
        .build_import_auto_index(&landed, "原稿.pptx", "主索引", "tester", "grp-a", "")
        .index_id
        .unwrap();
    let commit = s
        .get_module_index_branch_head(&index, "main")
        .unwrap()
        .unwrap();
    (root, s, index, commit)
}

#[test]
fn shared_release_survives_workspace_then_collects_with_last_owner() {
    let (root, mut s, index, first) = seed("release-detach");
    s.publish_index_commit(&index, &first, None, Some("v2.9.0"))
        .unwrap();
    let show = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    assert_eq!(
        s.publish_local_release(&index, "main", &first, "tester")
            .unwrap(),
        show
    );
    assert_eq!(s.list_module_indexes().unwrap().len(), 1);
    let tag = s.showroom_release_history(&show).unwrap().remove(0);
    assert_eq!(tag.tag, "v2.9.0");
    s.rename_release_tag(&tag.id, "旧版").unwrap();
    assert_eq!(
        s.module_index_commit_graph(&index).unwrap()["commits"][0]["tag"],
        "旧版"
    );
    let entries = s.read_module_index_entries(&first).unwrap();
    let next = s
        .commit_module_index_entries(&index, "main", "tester", "第二版", &entries)
        .unwrap();
    s.publish_index_commit(&index, &next, None, Some("v2.10.0"))
        .unwrap();
    assert_eq!(
        s.publish_local_release(&index, "main", &next, "tester")
            .unwrap(),
        show
    );
    assert_eq!(
        s.publish_local_release(&index, "main", &first, "tester")
            .unwrap(),
        show
    );
    let history = s.showroom_release_history(&show).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].tag, "v2.10.0");
    assert_eq!(
        s.get_showroom(&show)
            .unwrap()
            .unwrap()
            .canon_commit_id
            .as_deref(),
        Some(next.as_str())
    );
    let draft = s
        .commit_module_index_entries(&index, "main", "tester", "未发布", &entries)
        .unwrap();
    s.publish_index_commit(&index, &draft, None, Some("v3.0.0"))
        .unwrap();
    s.delete_module_index(&index).unwrap();
    assert_eq!(
        s.read_canon_presentation(&tag.id, Some(&first), None)
            .unwrap()
            .entries
            .len(),
        1
    );
    s.rename_release_tag(&tag.id, "恢复时可见").unwrap();
    s.restore_module_index(&index).unwrap();
    assert!(s.module_index_commit_graph(&index).unwrap()["commits"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["tag"] == "恢复时可见"));
    let bin = s
        .trash_add("showroom", &show, "标题", "", "tester")
        .unwrap();
    s.delete_module_index(&index).unwrap();
    s.purge_module_index(&index).unwrap();
    drop(s);
    let s = Store::open(&root).unwrap();
    assert!(s.get_module_index(&index).unwrap().is_none());
    assert!(s.get_module_index_commit(&draft).unwrap().is_none());
    s.trash_restore(&bin.id).unwrap();
    assert_eq!(s.showroom_release_history(&show).unwrap().len(), 2);
    assert_eq!(
        s.read_canon_presentation(&tag.id, Some(&first), None)
            .unwrap()
            .entries
            .len(),
        1
    );
    assert!(s
        .build_module_index_submission_package(&tag.id, Some(&first))
        .is_ok());
    assert!(s
        .read_canon_presentation(&tag.id, Some(&next), None)
        .is_err());
    let bin = s
        .trash_add("showroom", &show, "标题", "", "tester")
        .unwrap();
    s.trash_purge(&bin.id).unwrap();
    assert!(s.get_module_index_commit(&first).unwrap().is_none());
    assert!(s.get_module_index_commit(&next).unwrap().is_none());
    assert!(s
        .get_module_version(&entries[0].version_id)
        .unwrap()
        .is_some());
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn purge_show_first_keeps_index_and_branches_separate() {
    let (root, mut s, index, first) = seed("release-show-first");
    let show = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    assert_eq!(s.showroom_release_history(&show).unwrap()[0].tag, "v1.0.0");
    s.fork_module_index_commit(&index, "dev", &first).unwrap();
    let dev = s
        .publish_local_release(&index, "dev", &first, "tester")
        .unwrap();
    assert_ne!(show, dev);
    let bin = s
        .trash_add("showroom", &show, "标题", "", "tester")
        .unwrap();
    s.trash_purge(&bin.id).unwrap();
    assert_eq!(
        s.module_index_commit_graph(&index).unwrap()["commits"][0]["tag"],
        "v1.0.0"
    );
    s.delete_module_index(&index).unwrap();
    s.purge_module_index(&index).unwrap();
    assert!(s.get_module_index_commit(&first).unwrap().is_some());
    let bin = s.trash_add("showroom", &dev, "标题", "", "tester").unwrap();
    s.trash_purge(&bin.id).unwrap();
    assert!(s.get_module_index_commit(&first).unwrap().is_none());
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn old_tag_schema_migrates_without_changing_entries_or_names() {
    let (root, s, index, first) = seed("release-old");
    drop(s);
    let db = Connection::open(root.join("qimu.db")).unwrap();
    // The seed DB was opened by current code, so it
    // carries the aaa69ce7 title-follow trigger; a real
    // pre-aaa library has neither trigger. Drop them to
    // simulate that library faithfully before rewinding
    // the tag schema.
    db.execute_batch("PRAGMA foreign_keys=OFF;
        DROP TRIGGER IF EXISTS follow_index_title;
        DROP TRIGGER IF EXISTS remove_release_preferences;
        DROP TABLE showroom_releases;
        DROP TABLE module_index_release_tags;
        CREATE TABLE old_commits(id TEXT PRIMARY KEY,index_id TEXT NOT NULL REFERENCES module_indexes(id) ON DELETE CASCADE,
          branch TEXT NOT NULL,parent_commit_id TEXT,author TEXT NOT NULL,message TEXT NOT NULL,created_ms INTEGER NOT NULL);
        INSERT INTO old_commits SELECT * FROM module_index_commits;
        DROP TABLE module_index_commits;
        ALTER TABLE old_commits RENAME TO module_index_commits;
        CREATE TABLE module_index_release_tags(commit_id TEXT PRIMARY KEY REFERENCES module_index_commits(id) ON DELETE CASCADE,
            index_id TEXT NOT NULL REFERENCES module_indexes(id) ON DELETE CASCADE,tag TEXT NOT NULL COLLATE NOCASE,UNIQUE(index_id,tag));").unwrap();
    db.execute(
        "INSERT INTO module_index_release_tags VALUES(?1,?2,'历史标签')",
        [&first, &index],
    )
    .unwrap();
    drop(db);
    let mut s = Store::open(&root).unwrap();
    assert_eq!(s.read_module_index_entries(&first).unwrap().len(), 1);
    let id = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    assert_eq!(s.showroom_release_history(&id).unwrap()[0].tag, "历史标签");
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn tag_only_leaves_pins_and_showroom_untouched() {
    let (root, mut s, index, first) = seed("tag-only");
    let tag = s.tag_index_commit(&index, Some("main"), None, None).unwrap();
    assert_eq!(tag.commit_id, first);
    assert_eq!(tag.tag, "v1.0.0");
    assert!(s.tag_index_commit(&index, None, Some(&first), None).is_err());
    // A taken name on another commit refuses friendly,
    // never a raw UNIQUE error, and burns no number.
    let entries = s.read_module_index_entries(&first).unwrap();
    let next = s
        .commit_module_index_entries(&index, "main", "tester", "第二版", &entries)
        .unwrap();
    let err = s
        .tag_index_commit(&index, None, Some(&next), Some("V1.0.0"))
        .unwrap_err();
    assert!(err.contains("已使用"), "{err}");
    assert!(!err.contains("UNIQUE"), "{err}");
    assert_eq!(
        s.tag_index_commit(&index, None, Some(&next), None).unwrap().tag,
        "v1.0.1"
    );
    // An empty index has no arrangement to keep: tagging
    // refuses instead of burning v1.0.0 on a version that
    // could never publish.
    let empty = s.create_module_index("空索引").unwrap();
    assert!(s.tag_index_commit(&empty, Some("main"), None, None).is_err());
    s.commit_module_index_entries(&index, "main", "tester", "清空", &[])
        .unwrap();
    let err = s.tag_index_commit(&index, Some("main"), None, None).unwrap_err();
    assert!(err.contains("索引为空"), "{err}");
    assert!(s.list_module_index_pins(&index).unwrap().is_none());
    assert!(s.list_showroom(None).unwrap().is_empty());
    let show = s.publish_local_release(&index, "main", &first, "tester").unwrap();
    assert_eq!(s.showroom_release_history(&show).unwrap()[0].id, tag.id);
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn local_publish_refuses_missing_module_by_name() {
    let (root, s, index, first) = seed("release-missing");
    drop(s);
    // One surviving entry plus one entry whose module was
    // purged: the old code froze the survivor alone.
    let db = Connection::open(root.join("qimu.db")).unwrap();
    db.execute(
        "INSERT INTO module_index_entries(commit_id,position,module_id,version_id,language,policy_json,entry_json)
         SELECT commit_id,position+1,module_id,version_id,language,policy_json,entry_json
         FROM module_index_entries WHERE commit_id=?1",
        [&first],
    )
    .unwrap();
    db.execute(
        "INSERT INTO purged_module_names(module_id,name) VALUES('mod_missing','已删模块')",
        [],
    )
    .unwrap();
    db.execute(
        "UPDATE module_index_entries SET module_id='mod_missing',version_id='ver_missing',
         entry_json='{\"module_id\":\"mod_missing\",\"version_id\":\"ver_missing\"}'
         WHERE commit_id=?1 AND position=0",
        [&first],
    )
    .unwrap();
    drop(db);
    let mut s = Store::open(&root).unwrap();
    let err = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap_err();
    assert!(err.contains("缺失模块"), "{err}");
    assert!(err.contains("已删模块"), "{err}");
    assert!(s.list_showroom(None).unwrap().is_empty());
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn graph_carries_per_branch_tags_for_shared_commit() {
    let (root, mut s, index, first) = seed("release-graph-tags");
    s.fork_module_index_commit(&index, "dev", &first).unwrap();
    // Tagged from dev only: the commit was created on main.
    let dev_show = s
        .publish_local_release(&index, "dev", &first, "tester")
        .unwrap();
    assert_eq!(s.showroom_release_history(&dev_show).unwrap()[0].tag, "v1.0.0");
    let graph = s.module_index_commit_graph(&index).unwrap();
    let row = &graph["commits"][0];
    assert_eq!(row["id"], first);
    assert_eq!(row["branch"], "main");
    assert_eq!(row["tag"], "v1.0.0");
    // de09250c: each tag also carries its numeric version
    // and release id, so the history face can sort and
    // manage tags without a second lookup.
    let tags = row["tags"].as_array().unwrap();
    assert_eq!(tags.len(), 1);
    assert_eq!(tags[0]["branch"], "dev");
    assert_eq!(tags[0]["tag"], "v1.0.0");
    assert_eq!(tags[0]["number"], serde_json::json!([1, 0, 0]));
    assert!(tags[0]["release_id"].as_str().unwrap().starts_with("release_"));
    // Main tags the same commit independently; both stand.
    s.publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    let graph = s.module_index_commit_graph(&index).unwrap();
    let tags = graph["commits"][0]["tags"].as_array().unwrap();
    assert_eq!(tags.len(), 2);
    assert_eq!(tags[0]["branch"], "dev");
    assert_eq!(tags[1]["branch"], "main");
    for tag in tags {
        assert_eq!(tag["tag"], "v1.0.0");
        assert_eq!(tag["number"], serde_json::json!([1, 0, 0]));
        assert!(tag["release_id"].as_str().unwrap().starts_with("release_"));
    }
    assert_ne!(tags[0]["release_id"], tags[1]["release_id"]);
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn semver_tag_after_freeform_label_and_rename_collisions() {
    let (root, mut s, index, first) = seed("release-tag-collision");
    // A free-form label occupies the 1.0.0 numeric slot.
    let free = s
        .tag_index_commit(&index, Some("main"), None, Some("旧版"))
        .unwrap();
    assert_eq!((free.number.major, free.number.minor, free.number.patch), (1, 0, 0));
    let entries = s.read_module_index_entries(&first).unwrap();
    let next = s
        .commit_module_index_entries(&index, "main", "tester", "第二版", &entries)
        .unwrap();
    // Naming that slot explicitly must not die on UNIQUE:
    // spelling preserved, numeric slot bumped past it.
    let named = s
        .tag_index_commit(&index, None, Some(&next), Some("V1.0.0"))
        .unwrap();
    assert_eq!(named.tag, "V1.0.0");
    assert_eq!((named.number.major, named.number.minor, named.number.patch), (1, 0, 1));
    // Custom name and internal ordering number are
    // independent (eae1bcca, confirmed design): renaming
    // onto a semver spelling whose number another release
    // holds is not a collision — only the text changes,
    // the numeric identity is immutable.
    s.rename_release_tag(&free.id, "V1.0.1").unwrap();
    s.rename_release_tag(&free.id, "V3.0.0").unwrap();
    let show = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    s.publish_local_release(&index, "main", &next, "tester")
        .unwrap();
    let history = s.showroom_release_history(&show).unwrap();
    // Ordering and latest follow the immutable numbers,
    // never the custom names: V3.0.0-the-name (number
    // 1.0.0) still sorts below V1.0.0-the-name (1.0.1),
    // and the show presents the numeric latest.
    assert_eq!(history[0].tag, "V1.0.0");
    assert_eq!(
        (history[0].number.major, history[0].number.minor, history[0].number.patch),
        (1, 0, 1)
    );
    assert_eq!(history[1].tag, "V3.0.0");
    assert_eq!(
        (history[1].number.major, history[1].number.minor, history[1].number.patch),
        (1, 0, 0)
    );
    assert_eq!(
        s.get_showroom(&show).unwrap().unwrap().canon_commit_id.as_deref(),
        Some(next.as_str())
    );
    // Rename onto a taken name: friendly too.
    let err = s.rename_release_tag(&named.id, "V3.0.0").unwrap_err();
    assert!(err.contains("已使用"), "{err}");
    assert!(!err.contains("UNIQUE"), "{err}");
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn local_publish_heals_dangling_show_and_respects_owner_state() {
    let (root, mut s, index, first) = seed("release-prior");
    let show = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    // Another owner publishing the same branch gets their
    // own show, never tester's.
    let other = s
        .publish_local_release(&index, "main", &first, "other")
        .unwrap();
    assert_ne!(show, other);
    assert_eq!(
        s.publish_local_release(&index, "main", &first, "other").unwrap(),
        other
    );
    drop(s);
    // The other owner's show leaves the live state and
    // tester's showroom row vanishes under its links.
    let db = Connection::open(root.join("qimu.db")).unwrap();
    db.execute("UPDATE showroom SET state='pending_admin' WHERE id=?1", [&other])
        .unwrap();
    db.execute("DELETE FROM showroom WHERE id=?1", [&show]).unwrap();
    drop(db);
    let mut s = Store::open(&root).unwrap();
    // Dangling links heal: a fresh show stands instead of
    // a permanent "restore from recycle bin" refusal.
    let healed = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    assert_ne!(healed, show);
    assert_eq!(s.showroom_release_history(&healed).unwrap().len(), 1);
    assert_eq!(
        s.publish_local_release(&index, "main", &first, "tester").unwrap(),
        healed
    );
    // The non-live show is not adopted either.
    let relived = s
        .publish_local_release(&index, "main", &first, "other")
        .unwrap();
    assert_ne!(relived, other);
    assert_eq!(s.get_showroom(&relived).unwrap().unwrap().state, "live");
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn local_show_counts_as_module_reference() {
    let (root, mut s, index, first) = seed("release-refs");
    let show = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    let entries = s.read_module_index_entries(&first).unwrap();
    let module_id = s
        .get_module_version(&entries[0].version_id)
        .unwrap()
        .unwrap()
        .module_id;
    let refs = s.module_references().unwrap();
    assert!(
        refs.shows.get(&show).is_some_and(|(_, ids)| ids.contains(&module_id)),
        "local show missing from module references: {:?}",
        refs.shows.keys().collect::<Vec<_>>()
    );
    let counts = s.module_latest_reference_counts(&module_id).unwrap();
    assert_eq!(counts.2 + counts.3, 1, "republish impact showrooms: {counts:?}");
    let outcomes = s
        .org_follow_apply(&module_id, &entries[0].version_id, "rev", true)
        .unwrap();
    assert!(
        outcomes.iter().any(|o| o.subscriber_kind == "showroom" && o.subscriber_id == show),
        "local show missing from follow subscribers"
    );
    // Dual-holder: the index goes to the recycle bin, the
    // show still presents the module and still counts.
    s.delete_module_index(&index).unwrap();
    let refs = s.module_references().unwrap();
    assert!(
        refs.shows.get(&show).is_some_and(|(_, ids)| ids.contains(&module_id)),
        "local show lost after index trash"
    );
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn showroom_title_follows_index_until_customised_and_reset() {
    let (root, mut s, index, first) = seed("release-title");
    let show = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    assert_eq!(s.get_showroom(&show).unwrap().unwrap().title, "主索引");
    // Index rename: the show title follows.
    s.update_module_index(&index, "新索引名", "", "").unwrap();
    assert_eq!(s.get_showroom(&show).unwrap().unwrap().title, "新索引名");
    // A non-first-language rename writes only that slot;
    // it must not stop the base title following.
    s.rename_showroom(&show, "English Deck", Some("en")).unwrap();
    s.update_module_index(&index, "再改名", "", "").unwrap();
    assert_eq!(s.get_showroom(&show).unwrap().unwrap().title, "再改名");
    // A first-language rename customises: follow stops.
    // The composite history id renames the show itself.
    let release = s.showroom_release_history(&show).unwrap()[0].id.clone();
    s.rename_showroom(&format!("{show}@{release}"), "自定义名", None)
        .unwrap();
    s.update_module_index(&index, "第三次改名", "", "").unwrap();
    assert_eq!(s.get_showroom(&show).unwrap().unwrap().title, "自定义名");
    assert_eq!(
        s.object_name("showroom", &show, None).unwrap().as_deref(),
        Some("自定义名")
    );
    // Reset restores the index name on every read path
    // (base column and display slot) and re-arms follow.
    s.reset_showroom_title(&show).unwrap();
    assert_eq!(s.get_showroom(&show).unwrap().unwrap().title, "第三次改名");
    assert_eq!(
        s.object_name("showroom", &show, None).unwrap().as_deref(),
        Some("第三次改名")
    );
    s.update_module_index(&index, "第四次改名", "", "").unwrap();
    assert_eq!(
        s.object_name("showroom", &show, None).unwrap().as_deref(),
        Some("第四次改名")
    );
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn trashing_a_history_version_deck_bins_the_show_itself() {
    let (root, mut s, index, first) = seed("release-trash-composite");
    let show = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    let release = s.showroom_release_history(&show).unwrap()[0].id.clone();
    let bin = s
        .trash_add(
            "showroom",
            &format!("{show}@{release}"),
            "主索引",
            "演示厅",
            "tester",
        )
        .unwrap();
    assert_eq!(bin.object_id, show);
    assert!(s.get_showroom(&show).unwrap().is_none());
    s.trash_restore(&bin.id).unwrap();
    assert!(s.get_showroom(&show).unwrap().is_some());
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn default_release_folder_inheritance_and_remove_version() {
    let (root, mut s, index, first) = seed("release-default-folder");
    let parent = s.create_folder("一级", None, "index", None).unwrap();
    let child = s
        .create_folder("二级", Some(&parent.id), "index", None)
        .unwrap();
    s.update_module_index(&index, "主索引", &child.id, "").unwrap();
    let show = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    // The show inherits the index folder path, mirrored
    // into the library tree by name (de09250c: the local
    // demo wall reads library-scope folders).
    let folders = s.list_folders().unwrap();
    let show_folder = s.get_showroom(&show).unwrap().unwrap().folder_id.unwrap();
    let leaf = folders.iter().find(|f| f.id == show_folder).unwrap();
    assert_eq!((leaf.scope.as_str(), leaf.name.as_str()), ("library", "二级"));
    let leaf_parent = folders
        .iter()
        .find(|f| Some(&f.id) == leaf.parent_id.as_ref())
        .unwrap();
    assert_eq!(
        (leaf_parent.scope.as_str(), leaf_parent.name.as_str()),
        ("library", "一级")
    );
    let entries = s.read_module_index_entries(&first).unwrap();
    let next = s
        .commit_module_index_entries(&index, "main", "tester", "第二版", &entries)
        .unwrap();
    s.publish_local_release(&index, "main", &next, "tester")
        .unwrap();
    assert_eq!(
        s.get_showroom(&show).unwrap().unwrap().canon_commit_id.as_deref(),
        Some(next.as_str())
    );
    // Default version pins presentation to the old
    // release across a republish; clearing returns to
    // the numeric latest.
    let history = s.showroom_release_history(&show).unwrap();
    let old = history.iter().find(|t| t.commit_id == first).unwrap().id.clone();
    s.set_showroom_default_release(&show, Some(&old)).unwrap();
    assert_eq!(
        s.get_showroom(&show).unwrap().unwrap().canon_commit_id.as_deref(),
        Some(first.as_str())
    );
    s.publish_local_release(&index, "main", &next, "tester")
        .unwrap();
    assert_eq!(
        s.get_showroom(&show).unwrap().unwrap().canon_commit_id.as_deref(),
        Some(first.as_str())
    );
    s.set_showroom_default_release(&show, None).unwrap();
    assert_eq!(
        s.get_showroom(&show).unwrap().unwrap().canon_commit_id.as_deref(),
        Some(next.as_str())
    );
    let err = s.set_showroom_default_release("show_missing", None).unwrap_err();
    assert!(err.contains("演示版本不存在"), "{err}");
    // Removing a version unlinks it from the show only;
    // the index Tag stands.
    s.remove_showroom_release(&show, &old).unwrap();
    assert_eq!(s.showroom_release_history(&show).unwrap().len(), 1);
    assert!(s
        .module_index_commit_graph(&index)
        .unwrap()["commits"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["tag"] == "v1.0.0"));
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn restoring_index_resyncs_other_owners_show_anchor() {
    let (root, mut s, index, first) = seed("release-restore-other");
    s.fork_module_index_commit(&index, "dev", &first).unwrap();
    let dev_show = s
        .publish_local_release(&index, "dev", &first, "tester")
        .unwrap();
    let show = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    let other = s
        .publish_local_release(&index, "main", &first, "other")
        .unwrap();
    let release = s.showroom_release_history(&show).unwrap()[0].id.clone();
    s.delete_module_index(&index).unwrap();
    s.purge_module_index(&index).unwrap();
    // The purged index is rebuilt from the show; the
    // shared commit is copied, and the other owner's
    // show (same release linked) must present through
    // the copy, not the stale pre-copy commit.
    let rebuilt = s
        .index_from_release(&show, &release, false, "grp-a", "tester")
        .unwrap();
    assert_ne!(rebuilt, index);
    let tag_commit = s.showroom_release_history(&show).unwrap()[0]
        .commit_id
        .clone();
    let other_item = s.get_showroom(&other).unwrap().unwrap();
    assert_eq!(other_item.canon_commit_id.as_deref(), Some(tag_commit.as_str()));
    assert_eq!(
        s.read_canon_presentation(&release, other_item.canon_commit_id.as_deref(), None)
            .unwrap()
            .entries
            .len(),
        1
    );
    // The dev show keeps presenting the original commit.
    assert_eq!(
        s.get_showroom(&dev_show).unwrap().unwrap().canon_commit_id.as_deref(),
        Some(first.as_str())
    );
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn repairing_a_missing_release_entry_refuses_a_duplicate_slot() {
    // 65ee4981 audit: the replace pick session carries no
    // taken set for a release, so repair itself must refuse
    // a replacement whose slot a surviving entry already
    // holds — otherwise one module lands twice in the deck.
    let root = temp_root("release-repair-dup");
    let mut s = Store::open(&root).unwrap();
    let import = |s: &mut Store, name: &str, page: &str| {
        let module = s.create_module_record(name, "").unwrap();
        let deck = deck_bytes(&[page], None);
        let opened = s.open_module_import(&deck, Some("zh"), "deck").unwrap();
        let (version, _) = s.commit_module_import(&module.id, &opened, &deck).unwrap();
        (module.id, version.id)
    };
    let (module_a, version_a) = import(&mut s, "模块甲", "甲页");
    let (module_b, version_b) = import(&mut s, "模块乙", "乙页");
    let (module_c, version_c) = import(&mut s, "模块丙", "丙页");
    let entry = |version: &str, module: &str, id: &str| {
        qimu_core::module_model::ModuleIndexEntry {
            version_id: version.to_string(),
            language: "zh".to_string(),
            policy_json: "{\"mode\":\"latest\"}".to_string(),
            entry_json: serde_json::json!({
                "entry_id": id, "module_id": module, "version_id": version,
            })
            .to_string(),
        }
    };
    let index = s.create_module_index_in_group("索引", "g1", "").unwrap();
    let commit = s
        .commit_module_index_entries(
            &index.id,
            "main",
            "tester",
            "c1",
            &[
                entry(&version_a, &module_a, "e-a"),
                entry(&version_b, &module_b, "e-b"),
            ],
        )
        .unwrap();
    let show = s
        .publish_local_release(&index.id, "main", &commit, "tester")
        .unwrap();
    let tag = s.showroom_release_history(&show).unwrap().remove(0);
    // Empty module A: its only formal goes to the bin, the
    // release entry becomes a missing placeholder.
    s.delete_module_version(&version_a).unwrap();
    let missing = s.missing_release_entries(&tag.id).unwrap();
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].0, 0);
    // Replacing with module B duplicates B's latest slot.
    let err = s
        .repair_release_entry(
            &tag.id,
            &tag.commit_id,
            0,
            &[entry(&version_b, &module_b, "e-repair")],
        )
        .unwrap_err();
    assert!(err.contains("重复"), "{err}");
    assert_eq!(s.missing_release_entries(&tag.id).unwrap().len(), 1);
    // A fresh module repairs cleanly and no entry is lost.
    let next = s
        .repair_release_entry(
            &tag.id,
            &tag.commit_id,
            0,
            &[entry(&version_c, &module_c, "e-repair")],
        )
        .unwrap();
    let entries = s.read_module_index_entries(&next).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].version_id, version_c);
    assert_eq!(entries[1].version_id, version_b);
    assert!(s.missing_release_entries(&tag.id).unwrap().is_empty());
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

fn sql_count(root: &std::path::Path, sql: &str) -> i64 {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn sql_exec(root: &std::path::Path, sql: &str) {
    let conn = Connection::open(root.join("qimu.db")).unwrap();
    conn.execute_batch(sql).unwrap();
}

#[test]
fn detached_tag_reattaches_keeping_id_and_number() {
    let (root, mut s, index, first) = seed("release-reattach");
    let show = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    let tag = s.showroom_release_history(&show).unwrap().remove(0);
    assert_eq!(tag.tag, "v1.0.0");
    // The tag floats detached (the show still owns it);
    // its release_numbers row is gone too, as after an
    // index purge's FK cascade.
    s.detach_index_tag(&index, &first, "main").unwrap();
    assert_eq!(s.release_source_index(&tag.id).unwrap(), None);
    sql_exec(&root, "DELETE FROM release_numbers");
    // Republishing the same commit reattaches the very
    // same release — same id, same number — instead of
    // minting a new tag, and backfills release_numbers.
    let again = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    assert_eq!(again, show);
    let history = s.showroom_release_history(&show).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].id, tag.id);
    assert_eq!(history[0].tag, "v1.0.0");
    assert_eq!(
        (history[0].number.major, history[0].number.minor, history[0].number.patch),
        (1, 0, 0)
    );
    assert_eq!(s.release_source_index(&tag.id).unwrap().as_deref(), Some(index.as_str()));
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM release_numbers"), 1);
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn reattach_refuses_name_taken_while_detached_by_name() {
    let (root, mut s, index, first) = seed("release-reattach-name");
    let show = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    let tag = s.showroom_release_history(&show).unwrap().remove(0);
    s.detach_index_tag(&index, &first, "main").unwrap();
    // While v1.0.0 floats, another commit takes the name.
    let entries = s.read_module_index_entries(&first).unwrap();
    let next = s
        .commit_module_index_entries(&index, "main", "tester", "第二版", &entries)
        .unwrap();
    s.tag_index_commit(&index, None, Some(&next), Some("v1.0.0"))
        .unwrap();
    // Republishing the detached commit refuses with a
    // friendly, named error — never a raw UNIQUE failure —
    // and the retained release stays detached and intact.
    let err = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap_err();
    assert!(err.contains("Tag「v1.0.0」已被占用"), "{err}");
    assert!(!err.contains("UNIQUE"), "{err}");
    assert_eq!(s.release_source_index(&tag.id).unwrap(), None);
    assert_eq!(s.showroom_release_history(&show).unwrap()[0].id, tag.id);
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn reattach_refuses_number_slot_taken_while_detached() {
    let (root, mut s, index, first) = seed("release-reattach-slot");
    let show = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    let tag = s.showroom_release_history(&show).unwrap().remove(0);
    s.rename_release_tag(&tag.id, "旧版").unwrap();
    s.detach_index_tag(&index, &first, "main").unwrap();
    sql_exec(&root, "DELETE FROM release_numbers");
    // Another commit now occupies the 1.0.0 numeric slot
    // under a different name.
    let entries = s.read_module_index_entries(&first).unwrap();
    let next = s
        .commit_module_index_entries(&index, "main", "tester", "第二版", &entries)
        .unwrap();
    s.tag_index_commit(&index, None, Some(&next), Some("v1.0.0"))
        .unwrap();
    let err = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap_err();
    assert!(err.contains("Tag「旧版」的版本号 v1.0.0 已被占用"), "{err}");
    assert!(!err.contains("UNIQUE"), "{err}");
    assert_eq!(s.release_source_index(&tag.id).unwrap(), None);
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn reattach_rename_refuses_sibling_name_in_same_show() {
    let (root, mut s, index, first) = seed("release-reattach-rename");
    let show = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    let entries = s.read_module_index_entries(&first).unwrap();
    let next = s
        .commit_module_index_entries(&index, "main", "tester", "第二版", &entries)
        .unwrap();
    s.publish_local_release(&index, "main", &next, "tester")
        .unwrap();
    let history = s.showroom_release_history(&show).unwrap();
    assert_eq!(history.len(), 2);
    // Both tags float detached; renaming the older one
    // onto its sibling's name through reattach must hit
    // the rename guard, not silently rename a published
    // version.
    s.detach_index_tag(&index, &first, "main").unwrap();
    s.detach_index_tag(&index, &next, "main").unwrap();
    let sibling = history[0].tag.clone();
    let err = s
        .publish_index_commit(&index, &first, None, Some(&sibling))
        .unwrap_err();
    assert!(err.contains("演示中已有同名版本"), "{err}");
    assert!(err.contains(&sibling), "{err}");
    let after = s.showroom_release_history(&show).unwrap();
    assert_eq!(after.len(), 2);
    assert_ne!(after[0].tag, after[1].tag);
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn removing_a_release_kills_its_fixed_shares_and_side_rows_only() {
    let (root, mut s, index, first) = seed("release-fixed-share");
    let show = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    let entries = s.read_module_index_entries(&first).unwrap();
    let next = s
        .commit_module_index_entries(&index, "main", "tester", "第二版", &entries)
        .unwrap();
    s.publish_local_release(&index, "main", &next, "tester")
        .unwrap();
    let history = s.showroom_release_history(&show).unwrap();
    let fixed_release = &history[1].id;
    // One fixed-version share and one whole-show share,
    // each with claim/dismissal/unlock side rows, plus a
    // fixed link share.
    sql_exec(
        &root,
        &format!(
            "INSERT INTO shares(id,item_kind,item_id,title,from_user,target_kind,target_id,created_ms)
               VALUES('shr-fixed','showroom','{show}@{fixed_release}','演示','tester','user','u1',1),
                     ('shr-whole','showroom','{show}','演示','tester','user','u1',1);
             INSERT INTO share_claims VALUES('shr-fixed','u1',1),('shr-whole','u1',1);
             INSERT INTO share_dismissals VALUES('shr-fixed','u1',1),('shr-whole','u1',1);
             INSERT INTO share_unlocks VALUES('shr-fixed','u1',1),('shr-whole','u1',1);
             INSERT INTO link_shares(token_hash,title,from_user,file_hash,created_ms,source_kind,source_id)
               VALUES('tok-fixed','演示','tester','h',1,'showroom','{show}@{fixed_release}'),
                     ('tok-whole','演示','tester','h',1,'showroom','{show}');"
        ),
    );
    s.remove_showroom_release(&show, fixed_release).unwrap();
    // The fixed share and its link die; the whole-show
    // share survives untouched.
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM shares WHERE id='shr-fixed'"), 0);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM shares WHERE id='shr-whole'"), 1);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM link_shares WHERE token_hash='tok-fixed'"), 0);
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM link_shares WHERE token_hash='tok-whole'"), 1);
    // No orphans in the three side tables; the surviving
    // share keeps its rows.
    for table in ["share_claims", "share_dismissals", "share_unlocks"] {
        assert_eq!(
            sql_count(&root, &format!("SELECT COUNT(*) FROM {table} WHERE share_id='shr-fixed'")),
            0,
            "{table} orphans"
        );
        assert_eq!(
            sql_count(&root, &format!("SELECT COUNT(*) FROM {table} WHERE share_id='shr-whole'")),
            1,
            "{table} survivor rows"
        );
    }
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn purging_show_with_live_index_keeps_commit_and_cleans_shares() {
    let (root, mut s, index, first) = seed("release-purge-show");
    let show = s
        .publish_local_release(&index, "main", &first, "tester")
        .unwrap();
    let tag = s.showroom_release_history(&show).unwrap().remove(0);
    sql_exec(
        &root,
        &format!(
            "INSERT INTO shares(id,item_kind,item_id,title,from_user,target_kind,target_id,created_ms)
               VALUES('shr-whole','showroom','{show}','演示','tester','user','u1',1),
                     ('shr-fixed','showroom','{show}@{0}','演示','tester','user','u1',1);
             INSERT INTO share_claims VALUES('shr-whole','u1',1),('shr-fixed','u1',1);
             INSERT INTO share_dismissals VALUES('shr-whole','u1',1),('shr-fixed','u1',1);
             INSERT INTO share_unlocks VALUES('shr-whole','u1',1),('shr-fixed','u1',1);",
            tag.id
        ),
    );
    let bin = s.trash_add("showroom", &show, "标题", "", "tester").unwrap();
    s.trash_purge(&bin.id).unwrap();
    // The index is alive, so its commit and tag survive
    // the show's purge.
    assert!(s.get_module_index_commit(&first).unwrap().is_some());
    assert_eq!(
        s.module_index_commit_graph(&index).unwrap()["commits"][0]["tag"],
        "v1.0.0"
    );
    // Both shares and every side row are gone.
    assert_eq!(sql_count(&root, "SELECT COUNT(*) FROM shares"), 0);
    for table in ["share_claims", "share_dismissals", "share_unlocks"] {
        assert_eq!(sql_count(&root, &format!("SELECT COUNT(*) FROM {table}")), 0, "{table} orphans");
    }
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn release_shortcut_tracks_one_release_without_owning_it() {
    let (root, mut s, index, first) = seed("release-shortcut");
    let show = s.publish_local_release(&index, "main", &first, "tester").unwrap();
    let tag = s.showroom_release_history(&show).unwrap().remove(0);
    let id = format!("{show}@{}", tag.id);
    assert!(s.add_release_shortcut(&show, &tag.id).unwrap());
    assert!(!s.add_release_shortcut(&show, &tag.id).unwrap());
    let entries = s.read_module_index_entries(&first).unwrap();
    let next = s.commit_module_index_entries(&index, "main", "tester", "next", &entries).unwrap();
    s.publish_local_release(&index, "main", &next, "tester").unwrap();
    s.rename_release_tag(&tag.id, "启动版").unwrap();
    drop(s);
    let s = Store::open(&root).unwrap();
    assert_eq!(s.release_shortcuts().unwrap(), vec![(show.clone(), tag.id.clone(), first.clone())]);
    assert_eq!(s.local_release_labels().unwrap()[&tag.id].1, "启动版");
    assert_eq!(s.get_showroom(&id).unwrap().unwrap().canon_commit_id, Some(first));
    assert_eq!(s.get_showroom(&show).unwrap().unwrap().canon_commit_id, Some(next));
    assert!(s.trash_add("showroom", &id, "", "", "tester").is_err());
    s.remove_release_shortcut(&id).unwrap();
    assert!(s.remove_release_shortcut(&id).is_err());
    assert_eq!(s.showroom_release_history(&show).unwrap().len(), 2);
    assert!(s.get_showroom(&id).unwrap().is_some());
    assert!(s.add_release_shortcut(&show, &tag.id).unwrap());
    let bin = s.trash_add("showroom", &show, "", "", "tester").unwrap();
    assert!(s.get_showroom(&id).unwrap().is_none());
    s.trash_restore(&bin.id).unwrap();
    assert!(s.get_showroom(&id).unwrap().is_some());
    assert_eq!(s.release_shortcut_count(&show, None).unwrap(), 1);
    assert_eq!(s.release_shortcut_count(&show, Some(&tag.id)).unwrap(), 1);
    s.remove_showroom_release(&show, &tag.id).unwrap();
    assert!(s.release_shortcuts().unwrap().is_empty());
    assert_eq!(s.release_shortcut_count(&show, None).unwrap(), 0);
    assert!(s.add_release_shortcut(&show, &tag.id).is_err());
}
