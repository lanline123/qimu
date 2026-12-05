use super::*;

/// How long a lazy-split lease may go without a claim or a
/// heartbeat before another client instance may take the
/// deck over (multi-open line 2/3). Conservative on purpose:
/// a split step is one page (seconds at worst), and the
/// holder heartbeats through every list read and every
/// split step, so two minutes of silence means the holder
/// is gone or wedged — never merely slow.
pub(crate) const LAZY_LEASE_TTL_MS: i64 = 120_000;

/// How long a page edit lock (phase 1, design
/// ~/workspace/qimu-pagelock/DESIGN.md §5.3) may go without
/// a claim or a heartbeat before another client instance
/// may take the surface over. The same 120s as the split
/// lease, deliberately: the editor heartbeats every 30s,
/// so two minutes of silence means the holder is gone or
/// wedged — and a holder provably dead on this machine is
/// taken over at once through the arm's pid_alive fast
/// path, without waiting the TTL out.
pub(crate) const EDIT_LOCK_TTL_MS: i64 = 120_000;

/// This client process's split-lease identity: its pid and
/// a per-process boot token (the pid plus the process's
/// start time in ms). The pid alone cannot name an instance
/// across restarts (pids are recycled); the pair can — a
/// restarted process always mints a fresh token, so a dead
/// instance's lease is never mistaken for its successor's.
/// Generated once per process; the worker, the dispatcher
/// and the UI all read the same value.
pub(crate) fn lazy_lease_id() -> (i64, String) {
    static ID: std::sync::OnceLock<(i64, String)> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        let pid = std::process::id() as i64;
        (pid, format!("{pid}:{}", qimu_core::auth::now_ms()))
    })
    .clone()
}

/// Whether one edit lock row still stands (page edit lock,
/// phase 2 — design ~/workspace/qimu-pagelock/DESIGN.md
/// §5.7): its beat is inside the TTL and its holder process
/// is not provably dead on this machine. `pid_alive` is
/// conservative (an unprovable read counts as alive), so a
/// live holder is never waved through; a crashed holder's
/// row stops standing at once instead of lingering for the
/// TTL — the same rule the claim arm's dead-holder fast
/// path applies, shared by the write gates below and the
/// lock list the version cards read.
pub(super) fn edit_lock_row_live(h: &EditLockRec, now_ms: i64) -> bool {
    h.beat_ms > now_ms - EDIT_LOCK_TTL_MS
        && u32::try_from(h.holder_pid)
            .is_ok_and(|p| crate::local_store::pid_alive(p))
}

/// The phase-2 write gate (design §5.7): refuse a version
/// write while ANOTHER instance holds the version's edit
/// lock. The keys checked are the ones an editor opening
/// this version would claim (§5.1): the version's own
/// `ver:` key when the row is a draft / working draft, and
/// always its rendition's `work:` key (a published version
/// being edited in another window writes through that one
/// working-draft slot). A lock this very process holds
/// never gates its own writes — the #106 session's own
/// landings pass through several of these arms. A version
/// this library does not hold gates nothing; the caller's
/// own presence check answers for it. The refusal names
/// only what is provable — the version is being edited in
/// another Qimu window, and which action is blocked.
pub(super) fn edit_lock_gate(store: &Store, version_id: &str, what: &str) -> Result<(), String> {
    let Ok(ver) = store.get_version(version_id) else {
        return Ok(());
    };
    let (pid, boot) = lazy_lease_id();
    let now = qimu_core::auth::now_ms();
    let mut keys = vec![format!("work:{}", ver.rendition_id)];
    if ver.status == "draft" || ver.status == "working" {
        keys.push(format!("ver:{version_id}"));
    }
    for key in &keys {
        if let Ok(Some(h)) = store.edit_lock_holder(key) {
            if h.holder_pid == pid && h.holder_boot == boot {
                continue;
            }
            if edit_lock_row_live(&h, now) {
                return Err(format!(
                    "该版本正被另一个启幕窗口编辑，暂时不能{what}"
                ));
            }
        }
    }
    Ok(())
}

/// Whether (method, path) is a WRITE route this dispatcher
/// claims — the shape-level mirror of dispatch_impl's write
/// arms, in the same order, for the no-local-library throat
/// guard (session.rs's call_work, http.rs's work_call_thread):
/// with no local library open, a write to a claimed route
/// must never reach the server (user ruling 2026-12-02:
/// working data — indexes above all — never touches the
/// server; only an index formally published to the showroom
/// may be pushed up to apply for public release).
///
/// MAINTENANCE BINDING: dispatch_impl's match below is the
/// authority; this predicate is its write-shape shadow. The
/// two cannot share one source without restructuring the
/// dispatcher — its arms decide object ownership against the
/// live store, which a store-less predicate cannot do — so
/// when a write route is added to dispatch_impl, add its
/// shape here too, and vice versa. Family-level shortcuts
/// are NOT safe: several families mix claimed and
/// organization shapes (/v1/showroom/{id}/rename is
/// claimed, /v1/showroom/{id}/review is not;
/// /v1/settings/languages is claimed, the other
/// /v1/settings/* routes are organization surfaces).
pub(crate) fn claimed_write(method: &str, path: &str) -> bool {
    if !matches!(method, "POST" | "PUT" | "PATCH" | "DELETE") {
        return false;
    }
    let p = path.split('?').next().unwrap_or(path);
    let seg: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
    matches!(
        (method, seg.as_slice()),
        ("POST", ["v1", "import", "propose"])
            | ("POST", ["v1", "import", "open"])
            | ("POST", ["v1", "import", "group"])
            | ("POST", ["v1", "import", "lazy-open"])
            | ("POST", ["v1", "import", "lazy-list"])
            | ("POST", ["v1", "import", "lazy-split"])
            | ("POST", ["v1", "import", "lazy-fail"])
            | ("POST", ["v1", "import", "lazy-forget"])
            | ("POST", ["v1", "import", "lazy-dup-decision"])
            | ("POST", ["v1", "import", "lazy-claim"])
            | ("POST", ["v1", "import"])
            | ("POST", ["v1", "modules"])
            | ("PUT", ["v1", "modules", _])
            | ("POST", ["v1", "modules", _, "versions"])
            | ("POST", ["v1", "modules", _, "import-pptx"])
            | ("POST", ["v1", "module-versions", _, "formalize"])
            | ("DELETE", ["v1", "module-versions", _])
            | ("POST", ["v1", "module-versions", _, "languages"])
            | ("DELETE", ["v1", "module-versions", _, "languages", _])
            | ("POST", ["v1", "module-versions", _, "pages"])
            | ("POST", ["v1", "module-versions", _, "page-references"])
            | ("POST", ["v1", "module-versions", _, "pages", "reorder"])
            | ("POST", ["v1", "modules", _, "versions", "delete-batch"])
            | ("POST", ["v1", "modules", _, "versions", "reorder"])
            | ("POST", ["v1", "modules", _, "versions", "copy"])
            | ("PUT", ["v1", "module-pages", _])
            | ("DELETE", ["v1", "module-page-references", _])
            | ("POST", ["v1", "module-versions", "merge"])
            | ("POST", ["v1", "module-indexes"])
            | ("PUT", ["v1", "module-indexes", _])
            | ("POST", ["v1", "module-indexes", _, "branches"])
            | ("POST", ["v1", "module-indexes", _, "branches", _, "commits"])
            | ("POST", ["v1", "units"])
            | ("POST", ["v1", "units", "move"])
            | ("POST", ["v1", "units", "export-pages"])
            | ("POST", ["v1", "units", "export-entries"])
            | ("PATCH", ["v1", "units", _])
            | ("POST", ["v1", "units", _, "merge-page"])
            | ("POST", ["v1", "units", _, "merge-new-draft"])
            | ("POST", ["v1", "units", _, "merge-into-target"])
            | ("POST", ["v1", "units", _, "merge-simple-bind"])
            | ("POST", ["v1", "units", _, "split-out-line"])
            | ("POST", ["v1", "pages", "merge-preview"])
            | ("POST", ["v1", "pages", "merge"])
            | ("POST", ["v1", "pages", "unmerge"])
            | ("POST", ["v1", "pages", "thumb-phash"])
            | ("POST", ["v1", "units", _, "publish"])
            | ("POST", ["v1", "units", _, "page-bindings"])
            | ("POST", ["v1", "units", _, "page-bindings", _, "delete"])
            | ("POST", ["v1", "units", _, "page-bindings", _, "meta"])
            | ("POST", ["v1", "units", _, "versions", _, "bind"])
            | ("POST", ["v1", "units", _, "versions", _, "unbind"])
            | ("POST", ["v1", "versions", _, "recall"])
            | ("POST", ["v1", "versions", _, "publish-draft"])
            | ("POST", ["v1", "versions", _, "publish-working"])
            | ("POST", ["v1", "versions", _, "insert-at"])
            | ("POST", ["v1", "versions", _, "renumber"])
            | ("POST", ["v1", "versions", _, "reject"])
            | ("POST", ["v1", "versions", _, "restore"])
            | ("POST", ["v1", "versions", "move-pages"])
            | ("POST", ["v1", "versions", "review-mark-toggle"])
            | ("POST", ["v1", "versions", "move-pages-split"])
            | ("POST", ["v1", "renditions", _, "seed-working"])
            | ("POST", ["v1", "renditions", _, "insert-version-at"])
            | ("POST", ["v1", "units", _, "use-sel"])
            | ("POST", ["v1", "versions", _, "language"])
            | ("POST", ["v1", "units", _, "move-pages-to-language"])
            | ("POST", ["v1", "units", _, "lang-mount"])
            | ("POST", ["v1", "units", _, "line-order"])
            | ("POST", ["v1", "versions", _, "reorder-pages"])
            | ("POST", ["v1", "versions", _, "reorder-member-pages"])
            | ("POST", ["v1", "versions", _, "insert-pages"])
            | ("POST", ["v1", "versions", _, "remove-pages"])
            | ("POST", ["v1", "versions", _, "delete"])
            | ("PUT", ["v1", "versions", _, "scripts"])
            | ("POST", ["v1", "versions", _, "edit-pages"])
            | ("POST", ["v1", "versions", _, "replace-content"])
            | ("POST", ["v1", "versions", _, "edit-lock"])
            | ("POST", ["v1", "versions", _, "edit-unlock"])
            | ("POST", ["v1", "folders"])
            | ("POST", ["v1", "folders", _, "rename"])
            | ("POST", ["v1", "folders", _, "note"])
            | ("POST", ["v1", "folders", _, "move"])
            | ("DELETE", ["v1", "folders", _])
            | ("POST", ["v1", "folders", _, "delete"])
            | ("POST", ["v1", "folders", _, "color"])
            | ("PUT", ["v1", "settings", "languages"])
            | ("POST", ["v1", "trash"])
            | ("POST", ["v1", "trash", "purge-all"])
            | ("POST", ["v1", "trash", _, "restore"])
            | ("POST", ["v1", "trash", _, "purge"])
            | ("POST", ["v1", "indexes", _, "rename"])
            | ("POST", ["v1", "showroom", _, "rename"])
            | ("POST", ["v1", "indexes", _, "note"])
            | ("POST", ["v1", "indexes"])
            | ("POST", ["v1", "indexes", _, "commits"])
            | ("POST", ["v1", "indexes", _, "tags"])
            | ("POST", ["v1", "indexes", _, "branches"])
            | ("POST", ["v1", "indexes", _, "merge", "preview"])
            | ("POST", ["v1", "indexes", _, "merge"])
            | ("POST", ["v1", "indexes", _, "merge", "batch", "preview"])
            | ("POST", ["v1", "indexes", _, "merge", "batch"])
            | ("POST", ["v1", "indexes", _, "folder"])
            | ("POST", ["v1", "indexes", "reorder"])
            | ("POST", ["v1", "indexes", _, "lifecycle"])
            | ("POST", ["v1", "lang-resolve"])
            | ("POST", ["v1", "attachments"])
            | ("POST", ["v1", "indexes", _, "export"])
            | ("POST", ["v1", "local-messages", "system"])
            | ("POST", ["v1", "local-messages", "merge"])
            | ("POST", ["v1", "local-messages", "read"])
            | ("POST", ["v1", "local-messages", "delete"])
            | ("POST", ["v1", "local-messages", "clear"])
            | ("POST", ["v1", "products"])
            | ("PATCH", ["v1", "products", _])
            | ("POST", ["v1", "products", _, "delete"])
            | ("POST", ["v1", "products", _, "cache"])
            | ("POST", ["v1", "products", _, "uncache"])
            | ("POST", ["v1", "products", _, "materials"])
            | ("POST", ["v1", "products", _, "materials", _, "delete"])
            | ("POST", ["v1", "product-folders"])
            | ("POST", ["v1", "product-folders", _, "delete"])
    )
}


#[cfg(test)]
mod module_model_route_claim_tests {
    use super::claimed_write;

    #[test]
    fn canonical_module_model_writes_are_claimed_locally() {
        let routes = [
            ("POST", "/v1/modules"),
            ("PUT", "/v1/modules/module-1"),
            ("POST", "/v1/modules/module-1/versions"),
            ("POST", "/v1/modules/module-1/import-pptx"),
            ("POST", "/v1/modules/module-1/versions/delete-batch"),
            ("POST", "/v1/modules/module-1/versions/reorder"),
            ("POST", "/v1/modules/module-1/versions/copy"),
            ("POST", "/v1/module-versions/version-1/formalize"),
            ("DELETE", "/v1/module-versions/version-1"),
            ("POST", "/v1/module-versions/version-1/languages"),
            ("DELETE", "/v1/module-versions/version-1/languages/en"),
            ("POST", "/v1/module-versions/version-1/pages"),
            ("POST", "/v1/module-versions/version-1/page-references"),
            ("POST", "/v1/module-versions/version-1/pages/reorder"),
            ("PUT", "/v1/module-pages/page-1"),
            ("DELETE", "/v1/module-page-references/reference-1"),
            ("POST", "/v1/module-versions/merge"),
            ("POST", "/v1/module-indexes"),
            ("PUT", "/v1/module-indexes/index-1"),
            ("POST", "/v1/module-indexes/index-1/branches"),
            ("POST", "/v1/module-indexes/index-1/branches/main/commits"),
        ];

        for (method, path) in routes {
            assert!(
                claimed_write(method, path),
                "canonical local write was not claimed: {method} {path}"
            );
        }
    }

    #[test]
    fn module_model_route_claims_ignore_query_strings_but_not_other_methods() {
        assert!(claimed_write(
            "POST",
            "/v1/module-versions/version-1/pages/reorder?language=zh"
        ));
        assert!(claimed_write(
            "DELETE",
            "/v1/module-page-references/reference-1?source=wall"
        ));
        assert!(!claimed_write("GET", "/v1/modules"));
        assert!(!claimed_write("GET", "/v1/module-versions/version-1/pages"));
        assert!(!claimed_write("POST", "/v1/settings/base-languages"));
    }
}
