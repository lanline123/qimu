use super::*;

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

/// This client process's instance identity (named for the
/// split lease it originally served; the edit locks use it
/// now): its pid and a per-process boot token (the pid plus
/// the process's start time in ms). The pid alone cannot
/// name an instance across restarts (pids are recycled); the
/// pair can — a restarted process always mints a fresh token,
/// so a dead instance's lease is never mistaken for its
/// successor's. Generated once per process; the dispatcher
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
/// shape here too, and vice versa.
///
/// Retire batch 5 pruned the legacy shapes (units / renditions
/// / versions / indexes / trash-restore-purge) from this
/// list: no client producer sends them, no dispatch arm owns
/// them, and the server routes behind them retired in batch
/// 4 — a stray write of those shapes now 404s at the server
/// and can write nothing there, so the gate loses nothing.
/// Two shapes WITHOUT a dispatch arm stay claimed on purpose,
/// because their server routes still stand and a no-local
/// write must never land on them: folders/:id/note and
/// product-folders/:id/delete. Family-level shortcuts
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
        ("POST", ["v1", "modules"])
            | ("POST", ["v1", "modules", "paste-cut"])
            | ("PUT", ["v1", "modules", _])
            | ("POST", ["v1", "modules", _, "versions"])
            | ("POST", ["v1", "modules", _, "import-pptx"])
            | ("POST", ["v1", "module-versions", _, "formalize"])
            | ("POST", ["v1", "module-versions", _, "number"])
            | ("POST", ["v1", "module-versions", _, "republish"])
            | ("DELETE", ["v1", "module-versions", _])
            | ("POST", ["v1", "module-versions", _, "languages"])
            | ("DELETE", ["v1", "module-versions", _, "languages", _])
            | ("POST", ["v1", "module-versions", _, "pages"])
            | ("POST", ["v1", "module-versions", _, "page-references"])
            | ("POST", ["v1", "module-versions", _, "pages", "reorder"])
            | ("POST", ["v1", "module-versions", _, "edit-lock"])
            | ("POST", ["v1", "module-versions", _, "edit-unlock"])
            | ("POST", ["v1", "module-versions", _, "replace-deck"])
            | ("POST", ["v1", "modules", _, "versions", "delete-batch"])
            | ("POST", ["v1", "modules", _, "versions", "reorder"])
            | ("POST", ["v1", "modules", _, "versions", "copy"])
            | ("PUT", ["v1", "module-pages", _])
            | ("DELETE", ["v1", "module-page-references", _])
            | ("POST", ["v1", "module-versions", "merge"])
            | ("POST", ["v1", "module-indexes"])
            | ("PUT", ["v1", "module-indexes", _])
            | ("POST", ["v1", "module-indexes", _, "restore"])
            | ("POST", ["v1", "module-indexes", _, "purge"])
            | ("POST", ["v1", "module-indexes", _, "branches"])
            | ("POST", ["v1", "module-indexes", _, "branches", _, "commits"])
            | ("POST", ["v1", "module-pages", "merge-preview"])
            | ("POST", ["v1", "module-pages", "translation-links"])
            | ("DELETE", ["v1", "module-pages", "translation-links", _])
            | ("POST", ["v1", "module-pages", "translation-links", _, "review"])
            | ("POST", ["v1", "module-pages", _, "translation-review"])
            | ("POST", ["v1", "pages", "unmerge"])
            | ("POST", ["v1", "versions", "review-mark-toggle"])
            | ("POST", ["v1", "folders"])
            | ("POST", ["v1", "folders", _, "rename"])
            | ("POST", ["v1", "folders", _, "note"])
            | ("POST", ["v1", "folders", _, "move"])
            | ("DELETE", ["v1", "folders", _])
            | ("POST", ["v1", "folders", _, "delete"])
            | ("POST", ["v1", "folders", _, "color"])
            | ("PUT", ["v1", "settings", "languages"])
            | ("POST", ["v1", "trash"])
            | ("POST", ["v1", "trash", _, "restore"])
            | ("POST", ["v1", "trash", _, "purge"])
            | ("POST", ["v1", "showroom", _, "rename"])
            | ("POST", ["v1", "attachments"])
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
            ("POST", "/v1/module-versions/version-1/number"),
            ("POST", "/v1/module-versions/version-1/republish"),
            ("DELETE", "/v1/module-versions/version-1"),
            ("POST", "/v1/module-versions/version-1/languages"),
            ("DELETE", "/v1/module-versions/version-1/languages/en"),
            ("POST", "/v1/module-versions/version-1/pages"),
            ("POST", "/v1/module-versions/version-1/page-references"),
            ("POST", "/v1/module-versions/version-1/pages/reorder"),
            ("POST", "/v1/module-versions/version-1/edit-lock"),
            ("POST", "/v1/module-versions/version-1/edit-unlock"),
            ("POST", "/v1/module-versions/version-1/replace-deck"),
            ("PUT", "/v1/module-pages/page-1"),
            ("DELETE", "/v1/module-page-references/reference-1"),
            ("POST", "/v1/module-versions/merge"),
            ("POST", "/v1/module-indexes"),
            ("PUT", "/v1/module-indexes/index-1"),
            ("POST", "/v1/module-indexes/index-1/restore"),
            ("POST", "/v1/module-indexes/index-1/purge"),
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
        assert!(!claimed_write("GET", "/v1/modules/module-1/import-stats"));
        assert!(!claimed_write("GET", "/v1/module-versions/version-1/pages"));
        assert!(!claimed_write("POST", "/v1/settings/base-languages"));
    }
}
