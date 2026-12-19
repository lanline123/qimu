use super::*;
use std::collections::BTreeMap;

// Payload helpers for the dispatch face, plus the personal
// binding seat the canonical showroom direct spec
// (`LocalStore::showroom_deck_spec`) personalizes through.
// The legacy deck-spec builders that lived here
// (spec_pages_for / entries_deck_spec over legacy commit
// entries, unit_json, resolved_entries, trash_cover) retired
// with the old model (retire batch 5): canonical decks
// resolve through core's presentation read, and the trash
// bin lists canonical module versions, not trash_items rows.
/// The "personal" binding's substitution values for
/// `owner`, built exactly as the deck builders build
/// them: company profile fields mapped to their
/// `company_*` tokens (non-empty values only), then
/// `name`, then the owner's own profile entries
/// (non-empty only).
pub(crate) fn personal_values(
    store: &Store,
    owner: &UserRec,
) -> Result<BTreeMap<String, String>, String> {
    let mut values: BTreeMap<String, String> = BTreeMap::new();
    for (k, v) in store.company_profile()? {
        let token = match k.as_str() {
            "phone" => "company_phone",
            "website" => "company_website",
            "address" => "company_address",
            "gongzhonghao" => "company_gongzhonghao",
            _ => continue,
        };
        if !v.is_empty() {
            values.insert(token.to_string(), v);
        }
    }
    values.insert("name".to_string(), owner.display_name.clone());
    for (k, v) in store.profile(&owner.id)? {
        if !v.is_empty() {
            values.insert(k, v);
        }
    }
    Ok(values)
}

/// The personalize refusal verdict over a set of page
/// packages, identical to running `substitute` on their
/// assembly: assembly keeps every fragment's slide parts
/// verbatim, so the assembled deck's token set is the
/// union over the packages, and the missing set (tokens
/// with no value, sorted and deduped as `substitute`
/// returns it) is this.
pub(crate) fn missing_placeholders(
    pkgs: &[Package],
    values: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut missing: Vec<String> = Vec::new();
    for pkg in pkgs {
        for tok in qimu_core::personalize::find_tokens(pkg) {
            if !values.contains_key(&tok) && !missing.contains(&tok) {
                missing.push(tok);
            }
        }
    }
    missing.sort();
    missing.dedup();
    missing
}

pub(crate) fn payload_with_names(store: &Store, kind: &str, id: &str, mut v: Value) -> Value {
    if let Ok(map) = store.object_names_map(kind, id) {
        if !map.is_empty() {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("names".to_string(), Value::Object(map));
            }
        }
    }
    v
}

/// The batch form (perf line P7): attach a pre-fetched
/// per-language name map — one `object_names_maps` query for
/// the whole listing instead of one query per card. Same
/// payload shape as `payload_with_names`: no `names` key at
/// all when the object carries no slots.
pub(crate) fn payload_with_name_map(
    map: Option<&serde_json::Map<String, Value>>,
    mut v: Value,
) -> Value {
    if let Some(map) = map.filter(|m| !m.is_empty()) {
        if let Some(obj) = v.as_object_mut() {
            obj.insert("names".to_string(), Value::Object(map.clone()));
        }
    }
    v
}

/// One query parameter of a request path, percent-decoded (the
/// client's `query_component` encodes everything outside
/// `[A-Za-z0-9-._~]` as %XX, so a literal '+' is data, never a
/// space).
pub(super) fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

fn percent_decode(s: &str) -> String {
    fn hex(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    }
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
