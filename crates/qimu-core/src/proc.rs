//! Process-identity helpers shared by every local face (client,
//! CLI, and any future frontend): reading the pid recorded in a
//! pid/registry file, and probing whether that pid is still alive.
//!
//! Extracted from the client's `local_store` and the CLI's local
//! face, which used to keep hand-aligned verbatim copies of these
//! two functions (audit L2). The probe contract is conservative by
//! design: when liveness cannot be proven either way, the pid is
//! treated as alive, so a stale entry is kept rather than a live
//! process misjudged.

/// Read the holder pid from a registry file (line 1). `None` when
/// the file is missing, unreadable, or carries no parsable pid —
/// e.g. a registration written by the P0 build, which stored only
/// the pid line.
pub fn read_lock_pid(lock_path: &std::path::Path) -> Option<u32> {
    std::fs::read_to_string(lock_path)
        .ok()?
        .lines()
        .next()?
        .trim()
        .parse()
        .ok()
}

/// Is `pid` still a live process on this machine? Conservative
/// `true` when the check itself cannot run — a registration whose
/// holder cannot be proven dead is kept rather than pruned, so the
/// worst case is a stale registry entry, never a wrong verdict
/// about a live process.
#[cfg(target_os = "windows")]
pub fn pid_alive(pid: u32) -> bool {
    // tasklist ships in System32 on every Windows; /FO CSV /NH keeps
    // the output machine-readable across locales — a live holder
    // yields one CSV row whose second field is the pid, a dead one
    // yields only the localized INFO line. The `,"{pid}",` needle
    // cannot match any other field: image names hold no quotes, and
    // the memory-usage field always carries its " K" suffix.
    let mut cmd = std::process::Command::new("cmd");
    cmd.args([
        "/C",
        "tasklist",
        "/FI",
        &format!("PID eq {pid}"),
        "/FO",
        "CSV",
        "/NH",
    ])
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::null());
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    match cmd.output() {
        Ok(out) => {
            let text = String::from_utf8_lossy(&out.stdout);
            text.lines().any(|l| l.contains(&format!(",\"{pid}\",")))
        }
        Err(_) => true,
    }
}

/// Same contract as the Windows half; `kill -0` probes existence
/// without signalling.
#[cfg(not(target_os = "windows"))]
pub fn pid_alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(true)
}

/// Register this process in the library root's instance
/// registry (multi-open §4.0) and prune registrations whose
/// holders are provably gone. The registry is information only —
/// "who has this library open" — and never gates the open: any
/// number of local faces may hold the library at once (the user
/// ruling the multi-open work implements), and a registration
/// failure is logged and swallowed rather than failing an open
/// the data layer is perfectly able to serve. Returns this
/// process's own registry file (the caller removes it again on
/// Drop); the fallback name is returned when even that could not
/// be written, so the caller's cleanup simply finds nothing to
/// remove.
///
/// This is the one registration implementation for every local
/// face: the client's `local_store` delegates here, and the CLI's
/// local face registers through here since line I-6 retired its
/// exclusive `qimu-local.lock`. That lock file is no longer
/// created, read or honoured by anyone; a file left behind by an
/// older build is inert residue — it is deliberately not deleted
/// here, because a still-running old-build process believes it
/// owns it; that process's own exit removes it.
pub fn register_instance(root: &std::path::Path) -> std::path::PathBuf {
    let dir = root.join("qimu-instances");
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let own = dir.join(format!("{}-{started}.reg", std::process::id()));
    if std::fs::create_dir_all(&dir).is_err() {
        return own;
    }
    // A leftover file under our own name can only be a crashed
    // earlier incarnation of this pid in this same second; clear
    // it so the create_new below cannot fail on it.
    let _ = std::fs::remove_file(&own);
    // Prune dead holders' registrations (a crashed process never
    // runs its cleanup). A live holder's entry stays; an entry
    // whose pid cannot be proven dead also stays (pid_alive is
    // conservative by contract).
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if let Some(pid) = read_lock_pid(&path) {
                if pid != std::process::id() && !pid_alive(pid) {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
    }
    // Write our own entry: pid (line 1) + start time (line 2),
    // the payload shape the P0 lock file established, so
    // read_lock_pid keeps reading it unchanged.
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&own)
    {
        Ok(mut f) => {
            use std::io::Write;
            let _ = writeln!(f, "{}\n{started}", std::process::id());
        }
        Err(e) => {
            eprintln!(
                "[qimu] 本地库实例登记失败（不影响打开）：{}：{e}",
                own.display()
            );
        }
    }
    own
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Registration writes this process's own entry (pid on
    /// line 1), prunes a provably dead holder's entry, and never
    /// touches the retired exclusive lock file.
    #[test]
    fn register_instance_writes_own_entry_and_prunes_dead_holders() {
        let root = std::env::temp_dir().join(format!("qimu-proc-reg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("qimu-instances");
        std::fs::create_dir_all(&dir).unwrap();
        // A holder pid far outside any plausible live range:
        // kill -0 / tasklist both prove it dead.
        let dead = dir.join("4000000000-1.reg");
        std::fs::write(&dead, "4000000000\n1\n").unwrap();
        let own = register_instance(&root);
        assert!(own.is_file(), "own registration is written");
        assert!(!dead.exists(), "dead holder registration is pruned");
        let text = std::fs::read_to_string(&own).unwrap();
        assert_eq!(read_lock_pid(&own), Some(std::process::id()));
        assert!(text.lines().count() >= 2, "pid + start seconds payload");
        assert!(
            !root.join("qimu-local.lock").exists(),
            "the retired lock is never created"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
