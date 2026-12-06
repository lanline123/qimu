//! The manifest embedded in managed PPTX files exported before the
//! manifest family was retired (line XO): deck ID, source index
//! triple, and per-block bindings by ID, carried in a
//! `qimu_manifest` custom document property (JSON inside
//! docProps/custom.xml), mirrored into a plain part
//! `qimu/manifest.json`, plus a minimal `qimu:<deck_id>` token in
//! docProps/core.xml keywords. The write side (`embed_manifest`)
//! and the update-check doors that consumed it are retired with
//! the old bindings model (D2); what remains is the read side —
//! `read_manifest` / `read_deck_id` — used by the local
//! `deck info` tool to report whether a file is a managed deck
//! and which deck it is.

use crate::pptx::Package;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceRef {
    pub index_id: String,
    pub branch: String,
    pub commit_id: String,
    pub tag: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Binding {
    pub unit_id: String,
    pub rendition_id: String,
    pub version_id: String,
    pub version_semver: String,
    /// Per-page fingerprints of the pages this binding contributed to the
    /// deck, in deck order (a subset for excerpted bindings).
    pub page_fps: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub deck_id: String,
    /// personal | public (personal-binding resolution used at export).
    pub kind: String,
    pub source: Option<SourceRef>,
    pub exported_ms: i64,
    pub bindings: Vec<Binding>,
}

const CUSTOM_PART: &str = "docProps/custom.xml";
const MIRROR_PART: &str = "qimu/manifest.json";
const CORE_PART: &str = "docProps/core.xml";

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// The deck ID from any surviving carrier: full manifest first, then the
/// core-keywords token.
pub fn read_deck_id(deck: &[u8]) -> Option<String> {
    if let Some(m) = read_manifest(deck) {
        return Some(m.deck_id);
    }
    let pkg = Package::load(deck).ok()?;
    let core = pkg.get_text(CORE_PART).ok()?;
    // Editors may normalize the token (LibreOffice turns "qimu:deck_x"
    // into "qimu deck_x" — the colon becomes a keyword separator), so
    // accept any light separator run before the deck_ id. Scan every
    // "qimu" occurrence in case `<dc:creator>qimu</dc:creator>` sits
    // before `<cp:keywords>`.
    let mut search = core.as_str();
    while let Some(pos) = search.find("qimu") {
        let rest = &search[pos + "qimu".len()..];
        let trimmed = rest.trim_start_matches(|c| c == ':' || c == ' ' || c == ';' || c == ',');
        let id: String = trimmed
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if id.starts_with("deck_") {
            return Some(id);
        }
        search = rest;
    }
    None
}

pub fn read_manifest(deck: &[u8]) -> Option<Manifest> {
    let pkg = Package::load(deck).ok()?;
    // primary: custom property
    if let Ok(custom) = pkg.get_text(CUSTOM_PART) {
        if let Some(mpos) = custom.find("name=\"qimu_manifest\"") {
            let after = &custom[mpos..];
            if let Some(s) = after.find("<vt:lpwstr>") {
                let val_start = s + "<vt:lpwstr>".len();
                if let Some(e) = after[val_start..].find("</vt:lpwstr>") {
                    let raw = &after[val_start..val_start + e];
                    if let Ok(m) = serde_json::from_str::<Manifest>(&xml_unescape(raw)) {
                        return Some(m);
                    }
                }
            }
        }
    }
    // fallback: mirror part
    if let Ok(bytes) = pkg.get(MIRROR_PART) {
        if let Ok(m) = serde_json::from_slice::<Manifest>(bytes) {
            return Some(m);
        }
    }
    None
}
