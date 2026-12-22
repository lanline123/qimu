//! Update-channel probes: the LAN mirror of the signed-in
//! organization server, or GitHub Releases when not signed in.
//!
//! Split out of main.rs (2026-11-30, pure move — no behaviour change).

use super::*;

/// The update channel a check runs against (user ruling
/// 2026-11-30, login-state split): a named (real-name) session
/// is served by its organization server's LAN mirror; every
/// other state — anonymous, unconnected — is served by the
/// project's GitHub Releases.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum UpdateChannel {
    LanMirror,
    Github,
}

/// Whether a server address points at this machine. The
/// client's built-in default server is a loopback address
/// (http://127.0.0.1:8730), and the channel ruling bars it as
/// an update source: a fresh, unconnected client must never
/// probe its own loopback for releases.
pub(super) fn server_is_loopback(server: &str) -> bool {
    let rest = server
        .trim()
        .trim_start_matches("http://")
        .trim_start_matches("https://");
    rest.starts_with("127.")
        || rest.starts_with("localhost")
        || rest.starts_with("[::1]")
        || rest.starts_with("::1")
}

/// One GitHub Releases probe for the not-logged-in update
/// channel (user ruling 2026-11-30): the same craft-update
/// protocol layer as the LAN mirror, read from the public
/// API — prompt only, nothing is downloaded or installed.
pub(super) fn github_update_check() -> Result<Option<String>, String> {
    if qimu_core::intranet_only() { return Ok(None); }
    let text = ureq::get("https://api.github.com/repos/lanline123/qimu/releases")
        .timeout(std::time::Duration::from_secs(5))
        .set("User-Agent", "qimu-client")
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("读取 GitHub 发布列表失败：{e}"))?
        .into_string()
        .map_err(|e| format!("读取 GitHub 发布列表失败：{e}"))?;
    let latest = craft_update::parse_github_release_list(&text, "lanline123/qimu", false)
        .map_err(|e| format!("解析 GitHub 发布列表失败：{e}"))?;
    let Some(rel) = latest else { return Ok(None) };
    let (Some(rel_v), Some(cur_v)) = (
        rel.version.as_ref(),
        craft_update::parse_version(env!("CARGO_PKG_VERSION")),
    ) else {
        return Ok(None);
    };
    if !craft_update::version::offers_update(rel_v, &cur_v) {
        return Ok(None);
    }
    let mut note = format!(
        "发现新版本 {}（当前 v{}）：{}",
        rel.version_label(),
        env!("CARGO_PKG_VERSION"),
        rel.name
    );
    // The release carries the server installer next to the
    // client's; offer the client's (the parser has already
    // confined every asset URL to this repo's own downloads).
    let asset = rel.assets.iter().find(|a| client_installer(&a.name));
    if let Some(asset) = asset {
        note += &format!("；安装包 {} 可从 GitHub 下载：{}", asset.name, asset.url);
    }
    note += "（仅提示，不会自动下载安装）";
    Ok(Some(note))
}

/// One LAN update-mirror probe against a qimu-server's /update/ endpoints,
/// using craft-update's protocol layer (storytold/craft-libs, MIT OR
/// Apache-2.0): the mirror serves a GitHub-shaped release list; we parse
/// it, compare versions, and map the first asset back under the mirror —
/// prompt only, nothing is downloaded or installed here.
/// Ok(Some(note)) = a newer release is offered; Ok(None) = up to date (or
/// the mirror has no releases); Err = the probe itself failed.
pub(super) fn lan_update_check(server: &str) -> Result<Option<String>, String> {
    let base = format!("{}/update/", server.trim_end_matches('/'));
    let text = ureq::get(&format!("{base}releases.json"))
        .timeout(std::time::Duration::from_secs(5))
        .call()
        .map_err(|e| format!("读取镜像发布列表失败：{e}"))?
        .into_string()
        .map_err(|e| format!("读取镜像发布列表失败：{e}"))?;
    // Audit2 X7: the slug was mistyped "lanline136" — craft-update
    // filters assets by exact release URL, so every mirrored asset
    // was filtered out and the prompt never carried a download.
    let latest = craft_update::parse_github_release_list(&text, "lanline123/qimu", false)
        .map_err(|e| format!("解析镜像发布列表失败：{e}"))?;
    let Some(rel) = latest else { return Ok(None) };
    let (Some(rel_v), Some(cur_v)) = (
        rel.version.as_ref(),
        craft_update::parse_version(env!("CARGO_PKG_VERSION")),
    ) else {
        return Ok(None);
    };
    if !craft_update::version::offers_update(rel_v, &cur_v) {
        return Ok(None);
    }
    let mut note = format!(
        "发现新版本 {}（当前 v{}）：{}",
        rel.version_label(),
        env!("CARGO_PKG_VERSION"),
        rel.name
    );
    if let Some(asset) = rel.assets.iter().find(|a| client_installer(&a.name)) {
        let url = format!("{}{}/{}", base, rel.tag, asset.name);
        if craft_update::release::download_url_under_mirror(&url, &base) {
            note += &format!("；安装包 {} 可从本服务器下载：{}", asset.name, url);
        }
    }
    note += "（仅提示，不会自动下载安装）";
    Ok(Some(note))
}

impl App {
    /// The primary update channel under the login-state split
    /// (user ruling 2026-11-30): a named session checks its
    /// organization server's /update/ mirror; every other
    /// state (anonymous, unconnected) checks GitHub Releases.
    /// A loopback server is never an update source, so a named
    /// session against one lands on GitHub too.
    pub(super) fn update_channel(&self) -> UpdateChannel {
        if self.named_session_active() && !server_is_loopback(&self.server) {
            UpdateChannel::LanMirror
        } else {
            UpdateChannel::Github
        }
    }

    /// Update check (craft-update protocol layer; prompt only —
    /// never downloads or installs). Runs on a worker thread
    /// against the channel update_channel selects. A failed
    /// LAN-mirror probe is reported as an error and never
    /// falls back to GitHub (user ruling 2026-11-30: a named
    /// session's updates come from its organization mirror
    /// only — a silent detour to a public channel would defeat
    /// the split). The result lands via upd_rx.
    pub(super) fn check_update(&mut self, manual: bool) {
        let channel = self.update_channel();
        let server = self.server.clone();
        let tx = self.upd_tx.clone();
        std::thread::spawn(move || {
            let (used, res) = match channel {
                UpdateChannel::LanMirror => match lan_update_check(&server) {
                    Err(lan_err) => (
                        UpdateChannel::LanMirror,
                        Err(format!("组织服务器镜像不可用（{lan_err}）")),
                    ),
                    ok => (UpdateChannel::LanMirror, ok),
                },
                UpdateChannel::Github => (UpdateChannel::Github, github_update_check()),
            };
            let _ = tx.send((manual, used, res));
        });
    }

    // ---- connection management ----

}

fn client_installer(name: &str) -> bool {
    ["启幕-Setup.exe", "启幕客户端-Setup.exe", "Qimu-Setup.exe"]
        .iter().any(|candidate| name.eq_ignore_ascii_case(candidate))
}

#[test]
fn release_asset_must_be_a_client_installer() {
    assert!(client_installer("启幕-Setup.exe"));
    for name in ["启幕服务端-Setup.exe", "启幕服务器-Setup.exe", "SHA256SUMS", "qimu.exe"] {
        assert!(!client_installer(name));
    }
}
