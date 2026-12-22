//! Reuse is confined to one assembly. Keys borrow original bytes instead of
//! duplicating large media, and equality compares the complete bytes.
use super::{
    is_master_part, parse_rels, parse_xml, resolve_target, El, Local, Package, CONTENT_TYPES,
    PRESENTATION,
};
use crate::pptx::{family_of, Rel};
use craft_opc::{rels_path, ContentTypes};
use std::collections::{BTreeMap, BTreeSet};

type Names = BTreeMap<String, String>;
type Leaf<'a> = (bool, String, String, &'a [u8]);
type Design<'a> = Vec<(&'a str, String, &'a [u8])>;

#[derive(Default)]
pub(super) struct Parts<'a> {
    leaves: BTreeMap<Leaf<'a>, String>,
    designs: BTreeMap<Design<'a>, Names>,
}

fn leaf(name: &str) -> bool {
    name.starts_with("ppt/media/") || name.starts_with("ppt/theme/")
}

fn design_part(name: &str) -> bool {
    is_master_part(name) || (name.starts_with("ppt/slideLayouts/") && name.ends_with(".xml"))
}

impl<'a> Parts<'a> {
    // The export gate checks family prefixes on slide -> layout -> master
    // -> theme edges. Choose the existing theme family before allocating
    // names; a unique suffix still isolates the slides and their sidecars.
    pub(super) fn theme_family(&self, pkg: &'a Package) -> Option<String> {
        let types = ContentTypes::parse(pkg.parts.get(CONTENT_TYPES)?);
        let mut family = None;
        for (name, data) in pkg
            .parts
            .iter()
            .filter(|(name, _)| name.starts_with("ppt/theme/"))
        {
            if name.ends_with(".rels") || pkg.parts.contains_key(&rels_path(name)) {
                return None;
            }
            let key = (
                true,
                name.rsplit_once('.')?.1.to_ascii_lowercase(),
                types.of(name)?.to_owned(),
                data.as_slice(),
            );
            let prefix = family_of(self.leaves.get(&key)?);
            if family.is_some_and(|previous| previous != prefix) {
                return None;
            }
            family = Some(prefix);
        }
        family.map(str::to_owned)
    }

    pub(super) fn register(
        &mut self,
        pkg: &'a Package,
        presentation: &El,
        rels: &[Rel],
        mut map: Names,
    ) -> (Names, BTreeSet<String>) {
        let mut reused = BTreeSet::new();
        let Some(xml) = pkg.parts.get(CONTENT_TYPES) else {
            return (map, reused);
        };
        let types = ContentTypes::parse(xml);
        for (name, output) in &mut map {
            if !leaf(name) || name.ends_with(".rels") || pkg.parts.contains_key(&rels_path(name)) {
                continue;
            }
            let Some(mime) = types.of(name) else { continue };
            let Some((_, ext)) = name.rsplit_once('.') else {
                continue;
            };
            let key = (
                name.starts_with("ppt/theme/"),
                ext.to_ascii_lowercase(),
                mime.to_owned(),
                pkg.parts[name].as_slice(),
            );
            let existing = self.leaves.entry(key).or_insert_with(|| output.clone());
            if name.starts_with("ppt/theme/") && family_of(existing) != family_of(output) {
                continue;
            }
            if existing != output {
                output.clone_from(existing);
                reused.insert(name.clone());
            }
        }

        if let Some(key) = design_key(pkg, presentation, rels, &types) {
            if let Some(previous) = self.designs.get(&key) {
                // Mixed or nested families may share only some dependencies.
                // Keep them independent if their gate identities disagree.
                if previous.iter().any(|(name, target)| {
                    map.get(name)
                        .is_none_or(|current| family_of(current) != family_of(target))
                }) {
                    return (map, reused);
                }
                for (name, output) in previous {
                    map.insert(name.clone(), output.clone());
                    reused.insert(name.clone());
                }
            } else {
                let names = map
                    .iter()
                    .filter(|(name, _)| {
                        design_part(name)
                            || (name.ends_with(".rels")
                                && design_part(&super::described_part(name)))
                    })
                    .map(|(a, b)| (a.clone(), b.clone()))
                    .collect();
                self.designs.insert(key, names);
            }
        }
        (map, reused)
    }
}

/// Compare complete families, including cyclic master/layout relationships.
/// Unknown edges (charts, embedded objects, external links, etc.) force the
/// original independent import. Never infer equivalence from filenames alone.
fn design_key<'a>(
    pkg: &'a Package,
    presentation: &El,
    rels: &[Rel],
    types: &ContentTypes,
) -> Option<Design<'a>> {
    let mut registered = BTreeSet::new();
    for master in presentation
        .find(Local("sldMasterIdLst"))?
        .children(Local("sldMasterId"))
    {
        let rid = master.attr_local("r:id")?;
        let rel = rels
            .iter()
            .find(|r| r.id == rid && !r.external && r.ty.ends_with("/slideMaster"))?;
        registered.insert(resolve_target(PRESENTATION, &rel.target));
    }
    if registered.is_empty() {
        return None;
    }
    let mut names = BTreeSet::new();
    for name in pkg.parts.keys().filter(|name| design_part(name)) {
        if is_master_part(name) && !registered.remove(name) {
            return None;
        }
        names.insert(name.as_str());
        let (sidecar, bytes) = pkg.parts.get_key_value(&rels_path(name))?;
        names.insert(sidecar.as_str());
        let xml = std::str::from_utf8(bytes).ok()?;
        let root = parse_xml(xml, sidecar).ok()?;
        let edges = parse_rels(xml);
        if edges.len() != root.elements().count() {
            return None;
        }
        for edge in edges {
            if edge.external {
                return None;
            }
            let target = resolve_target(name, &edge.target);
            let (part, _) = pkg.parts.get_key_value(&target)?;
            if !design_part(part)
                && (!leaf(part)
                    || part.ends_with(".rels")
                    || pkg.parts.contains_key(&rels_path(part)))
            {
                return None;
            }
            names.insert(part.as_str());
        }
    }
    if !registered.is_empty() {
        return None;
    }
    names
        .into_iter()
        .map(|name| {
            Some((
                name,
                types.of(name)?.to_owned(),
                pkg.parts.get(name)?.as_slice(),
            ))
        })
        .collect()
}
