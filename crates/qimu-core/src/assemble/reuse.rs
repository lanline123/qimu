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
// Compare relationship targets by content. Filenames, layout numbers and
// the order of relationship records are local to an individual package.
type Dependencies<'a> = Vec<(String, String, String, &'a [u8])>;
type Layout<'a> = (String, &'a [u8], Dependencies<'a>);
type Design<'a> = (String, Vec<u8>, Dependencies<'a>, Vec<Layout<'a>>);

#[derive(Default)]
pub(super) struct Parts<'a> {
    leaves: BTreeMap<Leaf<'a>, String>,
    designs: BTreeMap<Design<'a>, Vec<String>>,
}

fn leaf(name: &str) -> bool {
    name.starts_with("ppt/media/") || name.starts_with("ppt/theme/")
}

impl<'a> Parts<'a> {
    // The export gate checks family prefixes on slide -> layout -> master
    // -> theme edges. Choose the existing theme family before allocating
    // names; a unique suffix still isolates the slides and their sidecars.
    pub(super) fn theme_family(&self, pkg: &'a Package) -> Option<String> {
        let types = ContentTypes::parse(pkg.parts.get(CONTENT_TYPES)?);
        let mut family = None;
        // Notes and handout themes do not determine the slide family.
        for master in pkg.parts.keys().filter(|name| is_master_part(name)) {
            let edges = edges(pkg, master)?;
            let theme = edges.iter().find(|r| r.ty.ends_with("/theme"))?;
            let path = resolve_target(master, &theme.target);
            let name = path.as_str();
            let data = pkg.parts.get(name)?;
            if pkg.parts.contains_key(&rels_path(name)) {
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

        if let Some(list) = presentation.find(Local("sldMasterIdLst")) {
            for entry in list.children(Local("sldMasterId")) {
                let Some(r) = rels.iter().find(|r| {
                    Some(r.id.as_str()) == entry.attr_local("r:id")
                        && !r.external
                        && r.ty.ends_with("/slideMaster")
                }) else {
                    continue;
                };
                let master = resolve_target(PRESENTATION, &r.target);
                let Some((key, names)) = design_key(pkg, &master, &types) else {
                    continue;
                };
                let Some(outputs) = names
                    .iter()
                    .map(|n| map.get(n).cloned())
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                let previous = self.designs.entry(key).or_insert_with(|| outputs.clone());
                if previous == &outputs
                    || previous
                        .iter()
                        .zip(&outputs)
                        .any(|(a, b)| family_of(a) != family_of(b))
                {
                    continue;
                }
                for (name, target) in names.into_iter().zip(previous.iter()) {
                    if map.get(&name) == Some(target) {
                        continue;
                    }
                    reused.insert(rels_path(&name));
                    reused.insert(name.clone());
                    map.insert(name, target.clone());
                }
            }
        }
        (map, reused)
    }
}

fn edges(pkg: &Package, name: &str) -> Option<Vec<Rel>> {
    let sidecar = rels_path(name);
    let xml = std::str::from_utf8(pkg.parts.get(&sidecar)?).ok()?;
    let root = parse_xml(xml, &sidecar).ok()?;
    let rels = parse_rels(xml);
    (rels.len() == root.elements().count() && !rels.iter().any(|r| r.external)).then_some(rels)
}

// Only closed, known leaf dependencies may be shared. In particular, WPS
// stores metadata in ppt/tags; differing tag values must stay independent.
fn dependencies<'a>(
    pkg: &'a Package,
    owner: &str,
    rels: &[Rel],
    types: &ContentTypes,
    tags: &mut Vec<String>,
) -> Option<Dependencies<'a>> {
    let mut result = Vec::new();
    let mut links: Vec<_> = rels.iter().collect();
    links.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    for r in links {
        let target = resolve_target(owner, &r.target);
        if (!leaf(&target) && !(target.starts_with("ppt/tags/") && r.ty.ends_with("/tags")))
            || target.ends_with(".rels")
            || pkg.parts.contains_key(&rels_path(&target))
        {
            return None;
        }
        result.push((
            r.id.clone(),
            r.ty.clone(),
            types.of(&target)?.to_owned(),
            pkg.parts.get(&target)?.as_slice(),
        ));
        if r.ty.ends_with("/tags") {
            tags.push(target);
        }
    }
    Some(result)
}

fn design_key<'a>(
    pkg: &'a Package,
    master: &str,
    types: &ContentTypes,
) -> Option<(Design<'a>, Vec<String>)> {
    let mut root = parse_xml(&pkg.get_text(master).ok()?, master).ok()?;
    let list = root.child_mut(Local("sldLayoutIdLst"))?;
    let mut rels = edges(pkg, master)?;
    let mut layouts = Vec::new();
    for item in list.children(Local("sldLayoutId")) {
        let rid = item.attr_local("r:id")?;
        let pos = rels
            .iter()
            .position(|r| r.id == rid && r.ty.ends_with("/slideLayout"))?;
        let path = resolve_target(master, &rels.swap_remove(pos).target);
        if !path.starts_with("ppt/slideLayouts/") || !path.ends_with(".xml") {
            return None;
        }
        let mut links = edges(pkg, &path)?;
        let parent = links.iter().position(|r| r.ty.ends_with("/slideMaster"))?;
        if resolve_target(&path, &links.swap_remove(parent).target) != master {
            return None;
        }
        let mut tags = Vec::new();
        let key = (
            types.of(&path)?.to_owned(),
            pkg.parts.get(&path)?.as_slice(),
            dependencies(pkg, &path, &links, types, &mut tags)?,
        );
        layouts.push((key, (path, tags)));
    }
    if layouts.is_empty() || rels.iter().filter(|r| r.ty.ends_with("/theme")).count() != 1 {
        return None;
    }
    // The list is represented by the actual layout XML and its resolved
    // assets below. Export assigns globally unique numeric IDs afterwards.
    list.children.clear();
    layouts.sort_by(|a, b| a.0.cmp(&b.0));
    let mut names = vec![master.to_owned()];
    let mut tags = Vec::new();
    let mut keys = Vec::with_capacity(layouts.len());
    for (key, (path, metadata)) in layouts {
        keys.push(key);
        names.push(path);
        tags.extend(metadata);
    }
    let key = (
        types.of(master)?.to_owned(),
        super::serialize_xml(&root),
        dependencies(pkg, master, &rels, types, &mut tags)?,
        keys,
    );
    // Map metadata alongside the layouts: their original relationship
    // tables are skipped, so importing extra tags would create orphans.
    names.extend(tags);
    Some((key, names))
}
