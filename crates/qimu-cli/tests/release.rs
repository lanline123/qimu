//! CLI contract against a private synthetic library.
#[path = "../../qimu-core/tests/common/mod.rs"]
mod common;

use qimu_core::store::Store;
use std::process::Command;

#[test]
fn import_and_export_report_only_committed_changes() {
    let root = common::temp_root("cli-release");
    let library = root.join("library");
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_qimu"))
            .env("HOME", &root)
            .env("USERPROFILE", &root)
            .env("QIMU_CLIENT_DATA_DIR", &library)
            .args(["--library", library.to_str().unwrap()])
            .args(args)
            .output()
            .unwrap()
    };
    let first = root.join("first.pptx");
    let second = root.join("second.pptx");
    std::fs::write(&first, common::deck_bytes(&["First"], None)).unwrap();
    std::fs::write(&second, common::deck_bytes(&["Second"], None)).unwrap();
    let out = run(&["--json", "lib", "import", first.to_str().unwrap()]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let data: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let module = data["modules"][0]["module"]["id"].as_str().unwrap();
    let index = data["index_id"].as_str().unwrap();
    let file = second.to_str().unwrap();
    for action in ["新建正式版", "复用正式版"] {
        let out = run(&["lib", "import", file, "--module", module]);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(text.contains(action) && !text.contains("草稿"), "{text}");
    }
    let out = run(&["--json", "lib", "import", file, "--module", module]);
    let data: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(data["versions"][0]["reused"], true);
    assert!(data["versions"][0]["version"]["number"].is_string());

    let export = |path: &std::path::Path| {
        run(&[
            "lib",
            "export",
            "index",
            index,
            "--out",
            path.to_str().unwrap(),
        ])
    };
    let count = || {
        Store::open_readonly(&library)
            .unwrap()
            .list_exports(None)
            .unwrap()
            .len()
    };
    let before = count();
    assert!(!export(&root.join("missing").join("out.pptx"))
        .status
        .success());
    assert_eq!(count(), before);
    let delivered = root.join("out.pptx");
    let result = export(&delivered);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(count(), before + 1);
    qimu_core::pptx::check_exportable(&std::fs::read(delivered).unwrap()).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
