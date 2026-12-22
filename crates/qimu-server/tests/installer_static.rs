//! Static installer contract tests (run on the ubuntu test-rust gate).
//!
//! These assert the *declared* Windows install/upgrade/uninstall
//! policy in the NSIS scripts, server-host.ps1 and release.sh, so a
//! packaging edit cannot silently drop silent-install support, start
//! deleting user data on uninstall, or desync the version stamps.
//! They do NOT prove the installers work on Windows: that is
//! tools/windows-install-smoke.ps1, which needs a windows runner
//! (no such workflow exists yet; all current workflows are ubuntu).

const CLIENT_NSI: &str = include_str!("../../../packaging/启幕-客户端.nsi");
const SERVER_NSI: &str = include_str!("../../../packaging/启幕-服务器.nsi");
const COMMON_NSH: &str = include_str!("../../../packaging/install-common.nsh");
const SERVER_HOST: &str = include_str!("../../../packaging/server-host.ps1");
const RELEASE_SH: &str = include_str!("../../../tools/release.sh");
const SMOKE_PS1: &str = include_str!("../../../tools/windows-install-smoke.ps1");
const PACKAGING_README: &str = include_str!("../../../packaging/README-打包.md");
const WORKSPACE_CARGO: &str = include_str!("../../../Cargo.toml");

fn must_contain(haystack: &str, needle: &str, what: &str) {
    assert!(haystack.contains(needle), "{what}: missing {needle:?}");
}
fn must_not_contain(haystack: &str, needle: &str, what: &str) {
    assert!(!haystack.contains(needle), "{what}: must not contain {needle:?}");
}

/// The `Section "Uninstall"` body (to end of file in both scripts).
fn uninstall_section(nsi: &str) -> &str {
    let start = nsi.find("Section \"Uninstall\"").expect("uninstall section");
    &nsi[start..]
}

#[test]
fn both_packages_are_per_machine_admin_and_silent_capable() {
    for (nsi, key, what) in [
        (CLIENT_NSI, "QimuClient", "client installer"),
        (SERVER_NSI, "QimuServer", "server installer"),
    ] {
        must_contain(nsi, "RequestExecutionLevel admin", what);
        must_contain(
            nsi,
            &format!("InstallDirRegKey HKLM \"Software\\{key}\" \"InstallDir\""),
            what,
        );
        must_contain(nsi, "WriteUninstaller \"$INSTDIR\\uninstall.exe\"", what);
        // Silent mode (/S) must never block on a dialog: every
        // MessageBox either carries /SD or sits behind an IfSilent
        // guard in the same script.
        must_contain(nsi, "IfSilent", what);
        for line in nsi.lines().filter(|l| l.contains("MessageBox")) {
            assert!(
                line.contains("/SD") || nsi.contains("IfSilent"),
                "{what}: MessageBox without silent default: {line}"
            );
        }
        // Version stamps come from release.sh defines, never literals.
        must_contain(nsi, "VIAddVersionKey \"ProductVersion\" \"${VERSION}\"", what);
        must_contain(
            nsi,
            "VIAddVersionKey \"FileVersion\" \"${VERSION} (${BUILD_ID})\"",
            what,
        );
        must_contain(
            nsi,
            &format!("Uninstall\\{key}\" \"DisplayVersion\" \"${{VERSION}}\""),
            what,
        );
        must_contain(nsi, "!include \"install-common.nsh\"", what);
    }
    // The two packages must not share an install dir or registry key.
    must_contain(CLIENT_NSI, "QimuValidateDirectory QimuClient QimuServer", "client");
    must_contain(SERVER_NSI, "QimuValidateDirectory QimuServer QimuClient", "server");
}

#[test]
fn install_directory_policy_is_pinned() {
    // 64-bit only, fixed-D preference, upgrade must reuse the
    // registered directory (847434a1 policy).
    must_contain(COMMON_NSH, "RunningX64", "install-common");
    must_contain(COMMON_NSH, "GetDriveTypeW", "install-common");
    must_contain(COMMON_NSH, "D:\\Program Files\\${Folder}", "install-common");
    must_contain(COMMON_NSH, "升级须使用原安装目录", "install-common");
    must_contain(COMMON_NSH, "客户端与服务端必须安装到不同目录", "install-common");
    // Building without release.sh-supplied versions is an error, and
    // the numeric Windows version is the one release.sh derived.
    must_contain(COMMON_NSH, "!ifndef WIN_VERSION", "install-common");
    must_contain(COMMON_NSH, "VIProductVersion \"${WIN_VERSION}\"", "install-common");
    must_contain(CLIENT_NSI, "InstallDir \"$PROGRAMFILES64\\", "client default dir");
    must_contain(SERVER_NSI, "InstallDir \"$PROGRAMFILES64\\", "server default dir");
}

#[test]
fn uninstall_never_deletes_user_data() {
    for (nsi, what) in [(CLIENT_NSI, "client"), (SERVER_NSI, "server")] {
        let un = uninstall_section(nsi);
        // No recursive directory removal anywhere in the package:
        // data may live beside the exe (qimu-data) or in the install
        // dir of an old layout, and only empty dirs may be removed.
        must_not_contain(nsi, "RMDir /r", what);
        must_contain(un, "RMDir \"$INSTDIR\"", what);
        for forbidden in [
            "ProgramData",
            "QimuData",
            ".qimu",
            "LOCALAPPDATA",
            "qimu.db",
            "server-data",
        ] {
            must_not_contain(un, forbidden, &format!("{what} uninstall"));
        }
        // Registry cleanup is limited to the package's own keys.
        must_contain(un, "DeleteRegKey HKLM \"Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\", what);
    }
    must_contain(SERVER_NSI, "数据及备份始终保留", "server uninstall policy");
    // server-host.ps1 Remove stops/deletes the service only; it must
    // never delete the data root it manages.
    must_not_contain(SERVER_HOST, "Remove-Item -LiteralPath $root", "server-host");
    must_not_contain(SERVER_HOST, "Remove-Item $root", "server-host");
    must_not_contain(SERVER_HOST, "Remove-Item -Recurse", "server-host");
}

#[test]
fn server_modes_and_data_locations_are_pinned() {
    // Silent install defaults to console mode; /SERVICE opts into
    // the Windows service; an existing service stays service mode.
    must_contain(SERVER_NSI, "${GetOptions} $R2 \"/SERVICE\"", "server /SERVICE");
    must_contain(SERVER_NSI, "IfSilent host_selected", "server silent default");
    must_contain(
        SERVER_NSI,
        "WriteRegStr HKCU \"Software\\Microsoft\\Windows\\CurrentVersion\\Run\" \"QimuServer\"",
        "server console autostart",
    );
    must_contain(SERVER_NSI, "DeleteRegValue HKCU", "server uninstall autostart");
    // Service data under %ProgramData%\QimuServer\{data,backups},
    // running as LocalService, health-checked before success.
    must_contain(SERVER_HOST, "Join-Path $env:ProgramData 'QimuServer'", "server-host root");
    must_contain(SERVER_HOST, "QIMU_SERVER_DATA_DIR=$root\\data", "server-host data env");
    must_contain(SERVER_HOST, "QIMU_BACKUP_DIR=$root\\backups", "server-host backup env");
    must_contain(SERVER_HOST, "NT AUTHORITY\\LocalService", "server-host account");
    must_contain(SERVER_HOST, "/health", "server-host health check");
    // Upgrade prechecks (19c7befc): disabled service and third-party
    // port listeners abort before files are replaced.
    must_contain(SERVER_HOST, "StartMode -eq 'Disabled'", "server-host disabled precheck");
    must_contain(SERVER_HOST, "already in use by", "server-host port precheck");
    // Pure ASCII so Windows PowerShell 5.1 parses it under any codepage.
    assert!(SERVER_HOST.is_ascii(), "server-host.ps1 must stay ASCII");
    assert!(SMOKE_PS1.is_ascii(), "windows-install-smoke.ps1 must stay ASCII");
}

#[test]
fn version_policy_is_single_sourced() {
    // Workspace version is the only version; every shipped crate
    // inherits it, and release.sh maps it to the numeric Windows
    // version (rc.N -> .N, final -> .65535 so finals sort after RCs).
    let version_line = WORKSPACE_CARGO
        .lines()
        .skip_while(|l| !l.starts_with("[workspace.package]"))
        .find(|l| l.starts_with("version = "))
        .expect("workspace.package version");
    let version = version_line
        .trim_start_matches("version = \"")
        .trim_end_matches('"');
    let (core, rc) = match version.split_once("-rc.") {
        Some((c, n)) => (c, Some(n)),
        None => (version, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    assert_eq!(parts.len(), 3, "version {version} must be x.y.z[-rc.N]");
    assert!(
        parts.iter().all(|p| p.parse::<u32>().is_ok()),
        "version {version} core must be numeric"
    );
    if let Some(n) = rc {
        assert!(n.parse::<u32>().is_ok(), "rc suffix of {version} numeric");
    }
    for (cargo, what) in [
        (include_str!("../../qimu-client/Cargo.toml"), "qimu-client"),
        (include_str!("../../qimu-server/Cargo.toml"), "qimu-server"),
        (include_str!("../../qimu-cli/Cargo.toml"), "qimu-cli"),
        (include_str!("../../qimu-core/Cargo.toml"), "qimu-core"),
    ] {
        must_contain(cargo, "version.workspace = true", what);
    }
    must_contain(RELEASE_SH, "revision=${BASH_REMATCH[5]:-65535}", "release.sh rc mapping");
    must_contain(RELEASE_SH, "\"-DVERSION=$version\"", "release.sh VERSION define");
    must_contain(RELEASE_SH, "\"-DWIN_VERSION=$numeric\"", "release.sh WIN_VERSION define");
    must_contain(RELEASE_SH, "\"-DBUILD_ID=$QIMU_BUILD_ID\"", "release.sh BUILD_ID define");
}

#[test]
fn smoke_script_covers_the_lifecycle_and_matches_registry_keys() {
    for needle in [
        "/S /D=",          // silent install into a chosen dir
        "/S /SERVICE /D=", // silent service-mode server install
        "_?=",             // waitable silent uninstall
        "install-smoke-sentinel.txt",
        "Assert-Sentinel",
        "pre-upgrade-*",   // upgrade snapshot assertion
        "Restore-Data",    // rollback restores pre-upgrade data
        "exit 1",
        "exit 2",
    ] {
        must_contain(SMOKE_PS1, needle, "windows-install-smoke.ps1");
    }
    // Registry keys the smoke script asserts are the ones the
    // installers write (guards against one side renaming alone).
    for key in ["QimuClient", "QimuServer"] {
        must_contain(SMOKE_PS1, key, "smoke registry key");
    }
    must_contain(PACKAGING_README, "静默安装参数为 `/S`", "packaging README");
    must_contain(PACKAGING_README, "/SERVICE", "packaging README");
}
