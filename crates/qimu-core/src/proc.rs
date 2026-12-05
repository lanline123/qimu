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

