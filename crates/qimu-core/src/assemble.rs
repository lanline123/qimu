//! Assembly: merge an ordered list of fragments (single-slide or
//! multi-slide) into one presentation. This is the export engine.
//!
//! Strategy: the first fragment is the base (its masters, theme, slide
//! size and package scaffolding win). Every other fragment's parts are
//! imported under a per-fragment filename prefix (`q{i}_`), keeping
//! directories — so relationship targets only ever change their final
//! filename segment, and each slide keeps its own layout/master/theme
//! chain (faithful rendering per source deck). Notes slides are imported;
//! their notes-master reference is repointed at the base deck's notes
//! master. Correctness over size: shared parts are duplicated per
//! fragment, content-hash dedup is a later optimization.
//!
//! SECTION WIRING POINT (PLAN §3.3 item 2, §8 decision 5): when
//! `crate::section_link::section_mode()` is `Native`, this is where
//! each assembled content block is additionally written as a
//! same-named PPT section (`p14:sectionLst`) and the manifest
//! records the block-id <-> section mapping. While the mode is
//! `ManifestOnly` (the P0 default), assembly stays byte-for-byte
//! the pre-integration behaviour: no sections written, block
//! boundaries live in the manifest alone.

use crate::pptx::{
    described_part, parse_rels, parse_xml, prune_unresolved_refs, rels_xml, resolve_target,
    serialize_xml, slides, strip_empty_ref_attrs, Package,
};
use craft_xml::{El, Local, Node};
use std::collections::BTreeMap;

const PRESENTATION: &str = "ppt/presentation.xml";
const PRESENTATION_RELS: &str = "ppt/_rels/presentation.xml.rels";
const CONTENT_TYPES: &str = "[Content_Types].xml";
const SLIDE_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide";
const MASTER_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster";

fn is_shared(part: &str) -> bool {
    part == CONTENT_TYPES
        || part == "_rels/.rels"
        || part == PRESENTATION
        || part == PRESENTATION_RELS
        || part.starts_with("docProps/")
        || part == "ppt/presProps.xml"
        || part == "ppt/viewProps.xml"
        || part == "ppt/tableStyles.xml"
        || part.starts_with("ppt/notesMasters/")
}

fn renamed(part: &str, prefix: &str) -> String {
    let dir = craft_opc::dir_of(part);
    if dir.is_empty() {
        format!("{prefix}{}", craft_opc::file_of(part))
    } else {
        format!("{dir}/{prefix}{}", craft_opc::file_of(part))
    }
}

/// Rewrite one imported .rels part: targets are repointed at renamed
/// parts; references to shared parts are dropped, except notes-master
/// references which are repointed at the base deck's notes master.
/// Relationships are parsed and re-serialized (craft-xml via
/// `pptx::rels_xml`), ids preserved; only the target values change
/// semantically.
fn rewrite_rels(
    rels_src: &str,
    owner_old: &str,
    rename_map: &BTreeMap<String, String>,
    base_notes_master: &Option<String>,
) -> String {
    let items: Vec<(String, String, String, bool)> = parse_rels(rels_src)
        .into_iter()
        .filter_map(|r| {
            if r.external {
                return Some((r.id, r.ty, r.target, true));
            }
            let abs = resolve_target(owner_old, &r.target);
            let new_abs = if let Some(n) = rename_map.get(&abs) {
                n.clone()
            } else if abs.starts_with("ppt/notesMasters/") {
                base_notes_master.clone()?
            } else {
                // Shared scaffolding (is_shared) and anything not
                // imported with this fragment: dropped, as before.
                return None;
            };
            Some((r.id, r.ty, craft_opc::relative(owner_old, &new_abs), false))
        })
        .collect();
    rels_xml(&items)
}

pub fn assemble(fragments: &[Package]) -> Result<Package, String> {
    if fragments.is_empty() {
        return Err("没有可组装的片段".into());
    }
    let base = &fragments[0];
    let mut out = base.clone();
    let base_notes_master = base
        .parts
        .keys()
        .find(|k| k.starts_with("ppt/notesMasters/") && k.ends_with(".xml"))
        .cloned();

    // Final slide order: (part name in `out`, presentation rId).
    let mut final_slides: Vec<(String, String)> = slides(base)?
        .iter()
        .map(|s| (s.part.clone(), s.rid.clone()))
        .collect();

    // Fresh rIds for presentation.xml.rels, above the base's maximum.
    let base_pres_rels = base.get_text(PRESENTATION_RELS)?;
    let mut next_rid: u32 = parse_rels(&base_pres_rels)
        .iter()
        .filter_map(|r| r.id.strip_prefix("rId").and_then(|n| n.parse::<u32>().ok()))
        .max()
        .unwrap_or(0)
        + 1;
    let mut fresh_rid = || {
        let id = format!("rId{next_rid}");
        next_rid += 1;
        id
    };

    let mut new_pres_rel_items: Vec<(String, String, String, bool)> = Vec::new();
    let mut new_master_items: Vec<El> = Vec::new();
    // The base presentation tree, edited in place at the end (imports
    // never touch the shared presentation part itself).
    let mut pres_root = parse_xml(&base.get_text(PRESENTATION)?, PRESENTATION)?;
    // The base's original slide ids, in sldIdLst order. The section
    // list references slides by these numeric ids; once the final
    // numbering is known they are rewritten through this list
    // (base slides occupy the head of the final order, in order).
    let base_old_ids: Vec<String> = pres_root
        .find(Local("sldIdLst"))
        .map(|lst| {
            lst.children(Local("sldId"))
                .filter_map(|el| el.attr("id").map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let mut master_id: u64 = pres_root
        .find(Local("sldMasterIdLst"))
        .and_then(|lst| {
            lst.children(Local("sldMasterId"))
                .filter_map(|el| el.attr("id").and_then(|v| v.parse::<u64>().ok()))
                .max()
        })
        .unwrap_or(2147483648)
        + 1;

    // The base [Content_Types].xml tree; fragment overrides for
    // imported parts are appended to it, and fragment Defaults are
    // unioned in (see the import loop).
    let mut ct_root = parse_xml(&out.get_text(CONTENT_TYPES)?, CONTENT_TYPES)?;
    let mut ct_known: std::collections::BTreeSet<String> = ct_root
        .elements()
        .filter(|el| el.is(Local("Override")))
        .filter_map(|el| el.attr("PartName").map(str::to_string))
        .collect();
    // Default registrations (extension -> content type, extension
    // lowercased) already in the output, base first.
    let mut ct_defaults: BTreeMap<String, String> = ct_root
        .elements()
        .filter(|el| el.is(Local("Default")))
        .filter_map(|el| {
            Some((
                el.attr("Extension")?.to_ascii_lowercase(),
                el.attr("ContentType")?.to_string(),
            ))
        })
        .collect();

    for (i, frag) in fragments.iter().enumerate().skip(1) {
        let mut prefix = format!("q{i}_");
        // Collision guard (audit L10): if the base is itself an
        // assembled deck it may already carry parts under this
        // fragment's renamed names; inserting over them would
        // silently replace a base page with the fragment's.
        // Fall back to a distinct prefix for the whole fragment
        // (the rename map, rels and content types all follow).
        if frag
            .parts
            .keys()
            .filter(|name| !is_shared(name))
            .any(|name| out.parts.contains_key(&renamed(name, &prefix)))
        {
            prefix = format!("q{i}x_");
        }
        // rename map for this fragment
        let mut map: BTreeMap<String, String> = BTreeMap::new();
        for name in frag.parts.keys() {
            if !is_shared(name) {
                map.insert(name.clone(), renamed(name, &prefix));
            }
        }
        // import parts (rewriting .rels on the way)
        for (old, new) in &map {
            let bytes = frag.get(old)?;
            if old.ends_with(".rels") {
                let owner = described_part(old);
                let text =
                    String::from_utf8(bytes.to_vec()).map_err(|_| format!("{old} is not UTF-8"))?;
                let rewritten = rewrite_rels(&text, &owner, &map, &base_notes_master);
                out.parts.insert(new.clone(), rewritten.into_bytes());
            } else {
                out.parts.insert(new.clone(), bytes.to_vec());
            }
        }
        // content types: union this fragment's Defaults in, and
        // adopt its overrides for imported parts. The Defaults half
        // is not optional: a source deck that registers an extension
        // (svg, webp, emf, embedded fonts, ...) only by Default
        // leaves every imported part of that extension uncovered in
        // the output — no Override names them — and strict readers
        // reject the whole package over a part with no content type.
        if let Ok(frag_ct) = frag.get_text(CONTENT_TYPES) {
            if let Ok(frag_ct_root) = parse_xml(&frag_ct, CONTENT_TYPES) {
                for el in frag_ct_root.elements() {
                    if el.is(Local("Default")) {
                        let (Some(ext), Some(cty)) =
                            (el.attr("Extension"), el.attr("ContentType"))
                        else {
                            continue;
                        };
                        let key = ext.to_ascii_lowercase();
                        match ct_defaults.get(&key) {
                            Some(existing) if existing != cty => {
                                return Err(format!(
                                    "内容类型默认值冲突：扩展名 {ext} 在不同源稿中分别登记为 {existing} 与 {cty}，无法组装"
                                ));
                            }
                            Some(_) => {}
                            None => {
                                ct_defaults.insert(key, cty.to_string());
                                let mut d = El::new("Default");
                                d.set_attr("Extension", ext);
                                d.set_attr("ContentType", cty);
                                ct_root.push(d);
                            }
                        }
                        continue;
                    }
                    if !el.is(Local("Override")) {
                        continue;
                    }
                    let (Some(pn), Some(cty)) = (el.attr("PartName"), el.attr("ContentType"))
                    else {
                        continue;
                    };
                    let part_name = pn.strip_prefix('/').unwrap_or(pn);
                    if let Some(new_name) = map.get(part_name) {
                        let new_pn = format!("/{new_name}");
                        if ct_known.insert(new_pn.clone()) {
                            let mut o = El::new("Override");
                            o.set_attr("PartName", &new_pn);
                            o.set_attr("ContentType", cty);
                            ct_root.push(o);
                        }
                    }
                }
            }
        }
        // masters of this fragment → presentation entries + rels
        let frag_pres_root = parse_xml(&frag.get_text(PRESENTATION)?, PRESENTATION)?;
        let frag_pres_rels = parse_rels(&frag.get_text(PRESENTATION_RELS)?);
        let rel_by_id: BTreeMap<&str, &crate::pptx::Rel> =
            frag_pres_rels.iter().map(|r| (r.id.as_str(), r)).collect();
        let master_items: Vec<El> = frag_pres_root
            .find(Local("sldMasterIdLst"))
            .map(|lst| lst.children(Local("sldMasterId")).cloned().collect())
            .unwrap_or_default();
        for el in &master_items {
            if let Some(rid) = el.attr_local("r:id") {
                if let Some(rel) = rel_by_id.get(rid) {
                    let abs = resolve_target(PRESENTATION, &rel.target);
                    if let Some(new_master) = map.get(&abs) {
                        let new_rid = fresh_rid();
                        let mut item = El::new("p:sldMasterId");
                        item.set_attr("id", master_id.to_string());
                        item.set_attr("r:id", &new_rid);
                        master_id += 1;
                        new_master_items.push(item);
                        new_pres_rel_items.push((
                            new_rid,
                            MASTER_TYPE.to_string(),
                            craft_opc::relative(PRESENTATION, new_master),
                            false,
                        ));
                    }
                }
            }
        }
        // slides of this fragment
        for s in slides(frag)? {
            if let Some(new_part) = map.get(&s.part) {
                let new_rid = fresh_rid();
                new_pres_rel_items.push((
                    new_rid.clone(),
                    SLIDE_TYPE.to_string(),
                    craft_opc::relative(PRESENTATION, new_part),
                    false,
                ));
                final_slides.push((new_part.clone(), new_rid));
            }
        }
    }

    // presentation.xml: masters = base + imported; slides = final order
    if let Some(lst) = pres_root.child_mut(Local("sldMasterIdLst")) {
        for item in new_master_items {
            lst.push(item);
        }
    }
    if let Some(lst) = pres_root.child_mut(Local("sldIdLst")) {
        lst.children = final_slides
            .iter()
            .enumerate()
            .map(|(idx, (_, rid))| {
                let mut el = El::new("p:sldId");
                el.set_attr("id", (256 + idx).to_string());
                el.set_attr("r:id", rid);
                Node::El(el)
            })
            .collect();
    }

    // presentation rels: base rels (document order) + new entries
    let mut rel_items: Vec<(String, String, String, bool)> =
        parse_rels(&out.get_text(PRESENTATION_RELS)?)
            .into_iter()
            .map(|r| (r.id, r.ty, r.target, r.external))
            .collect();
    rel_items.extend(new_pres_rel_items);

    // Sections reference slides by numeric id, not by relationship —
    // the renumbering above just invalidated every id the base's
    // section list carries. Rewrite the list through the old->new
    // map before the tree is serialized.
    let section_id_map: BTreeMap<String, String> = base_old_ids
        .iter()
        .enumerate()
        .map(|(idx, old)| (old.clone(), (256 + idx).to_string()))
        .collect();
    rewrite_section_list(&mut pres_root, &section_id_map);

    // Exit invariant, the same sweep split applies: no r:id-bearing
    // entry may survive in the presentation tree unless the output
    // relationship table defines it. A base fragment split before
    // split learned to prune its bookkeeping lists can carry a
    // second master entry or a presentation-level tags reference
    // whose relationship is not in this package; left in place,
    // strict readers reject the whole deck.
    let defined: std::collections::BTreeSet<String> =
        rel_items.iter().map(|r| r.0.clone()).collect();
    prune_unresolved_refs(&mut pres_root, &defined);
    strip_empty_ref_attrs(&mut pres_root);

    out.parts
        .insert(PRESENTATION.to_string(), serialize_xml(&pres_root));
    out.parts.insert(
        PRESENTATION_RELS.to_string(),
        rels_xml(&rel_items).into_bytes(),
    );

    out.parts
        .insert(CONTENT_TYPES.to_string(), serialize_xml(&ct_root));
    Ok(out)
}

/// Whether a part is a slide master (its own file, not its .rels):
/// masters are the one part kind whose relationship table lists
/// parts — the whole layout family — that a given deck may not
/// use at all.
fn is_master_part(part: &str) -> bool {
    part.starts_with("ppt/slideMasters/") && part.ends_with(".xml")
}

/// Export-exit layout pruning (user ruling 2026-12-02): shrink an
/// ASSEMBLED deck to the slide layouts its slides actually use.
/// Assembly carries, per fragment, the whole master -> all-layouts
/// relationship closure, so a one-page export can drag megabytes
/// of media that only unused layouts reference (the 1234.pptx
/// case: 89.6% of the file was one image referenced solely by an
/// unused layout). This pass drops every part that is unreachable
/// from the deck's slides once master -> slideLayout edges to
/// unused layouts are cut, rewrites the masters' relationship
/// tables and layout-id lists to match, and prunes the dropped
/// parts' [Content_Types] overrides. Returns the number of parts
/// dropped.
///
/// Export copies only: the library's stored fragments keep the
/// full family on purpose — page fingerprints hash every layout
/// part of the master family (see `pptx::page_fingerprint`), so
/// pruning stored material would change page identity. Nothing
/// here touches the library, and the caller's structural gate
/// (`check_exportable`) still runs on the result.
pub fn prune_unused_layouts(pkg: &mut Package) -> usize {
    let Ok(deck_slides) = slides(pkg) else {
        return 0;
    };
    if deck_slides.is_empty() {
        return 0;
    }
    // The layouts this deck's slides actually use.
    let mut used_layouts: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for s in &deck_slides {
        let rels_name = craft_opc::rels_path(&s.part);
        if let Some(bytes) = pkg.parts.get(&rels_name) {
            let text = String::from_utf8_lossy(bytes);
            for r in parse_rels(&text) {
                if !r.external && r.ty.ends_with("/slideLayout") {
                    used_layouts.insert(resolve_target(&s.part, &r.target));
                }
            }
        }
    }
    // Reachability from the presentation, the slides and the
    // notes masters — the same walk split performs, except that a
    // master's edges to layouts outside the used set are not
    // followed: that single cut is the whole pruning.
    let mut keep: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut stack: Vec<String> = vec![PRESENTATION.to_string()];
    for s in &deck_slides {
        stack.push(s.part.clone());
    }
    for name in pkg.parts.keys() {
        if name.starts_with("ppt/notesMasters/") && name.ends_with(".xml") {
            stack.push(name.clone());
        }
    }
    while let Some(p) = stack.pop() {
        if !keep.insert(p.clone()) {
            continue;
        }
        let rels_name = craft_opc::rels_path(&p);
        if let Some(bytes) = pkg.parts.get(&rels_name) {
            keep.insert(rels_name.clone());
            let text = String::from_utf8_lossy(bytes);
            for r in parse_rels(&text) {
                if r.external {
                    continue;
                }
                let t = resolve_target(&p, &r.target);
                if !pkg.parts.contains_key(&t) {
                    continue;
                }
                if is_master_part(&p)
                    && r.ty.ends_with("/slideLayout")
                    && !used_layouts.contains(&t)
                {
                    continue;
                }
                stack.push(t);
            }
        }
    }
    // Package scaffolding is kept wholesale, exactly as split
    // keeps it: bookkeeping, properties, notes masters, fonts.
    for name in pkg.parts.keys() {
        if name == CONTENT_TYPES
            || name == "_rels/.rels"
            || name.starts_with("docProps/")
            || name == PRESENTATION
            || name == PRESENTATION_RELS
            || name == "ppt/presProps.xml"
            || name == "ppt/viewProps.xml"
            || name == "ppt/tableStyles.xml"
            || name.starts_with("ppt/notesMasters/")
            || name.starts_with("ppt/fonts/")
        {
            keep.insert(name.clone());
        }
    }
    let dropped: std::collections::BTreeSet<String> = pkg
        .parts
        .keys()
        .filter(|k| !keep.contains(*k))
        .cloned()
        .collect();
    if dropped.is_empty() {
        return 0;
    }
    for name in &dropped {
        pkg.parts.remove(name);
    }
    // Masters are the only kept parts whose relationship tables
    // named dropped parts (the walk followed every other kept
    // part's edges). Rewrite those tables without the dropped
    // entries and sweep the masters' layout-id lists with the
    // surviving relationship ids, the same sweep split and
    // assemble apply to the presentation tree. A master whose
    // table lost nothing keeps its original bytes.
    let masters: Vec<String> = pkg
        .parts
        .keys()
        .filter(|k| is_master_part(k))
        .cloned()
        .collect();
    for master in masters {
        let rels_name = craft_opc::rels_path(&master);
        let Some(bytes) = pkg.parts.get(&rels_name).cloned() else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let rels = parse_rels(&text);
        let kept: Vec<(String, String, String, bool)> = rels
            .iter()
            .filter(|r| {
                r.external || !dropped.contains(&resolve_target(&master, &r.target))
            })
            .map(|r| (r.id.clone(), r.ty.clone(), r.target.clone(), r.external))
            .collect();
        if kept.len() == rels.len() {
            continue;
        }
        pkg.parts.insert(rels_name, rels_xml(&kept).into_bytes());
        if let Ok(xml) = pkg.get_text(&master) {
            if let Ok(mut root) = parse_xml(&xml, &master) {
                let defined: std::collections::BTreeSet<String> =
                    kept.iter().map(|r| r.0.clone()).collect();
                prune_unresolved_refs(&mut root, &defined);
                pkg.parts.insert(master.clone(), serialize_xml(&root));
            }
        }
    }
    // [Content_Types].xml: drop the overrides of dropped parts
    // (the same retain split applies to its fragments).
    if let Ok(ct_xml) = pkg.get_text(CONTENT_TYPES) {
        if let Ok(mut ct_root) = parse_xml(&ct_xml, CONTENT_TYPES) {
            ct_root.children.retain(|node| match node {
                Node::El(el) if el.is(Local("Override")) => match el.attr("PartName") {
                    Some(p) => !dropped.contains(p.trim_start_matches('/')),
                    None => true,
                },
                _ => true,
            });
            pkg.parts
                .insert(CONTENT_TYPES.to_string(), serialize_xml(&ct_root));
        }
    }
    dropped.len()
}

/// Rewrite the base presentation's section list (`p14:sectionLst`,
/// inside the root `extLst`) through the slide-id renumbering:
/// members are remapped to their new ids, members naming slides
/// the output does not contain are dropped, and a section left
/// empty — then the list itself, then its extension element — is
/// removed rather than left pointing at slides that do not exist.
/// Lossless for every slide actually assembled; section membership
/// of slides that were never part of this assembly is the only
/// thing dropped, and dropping it is what keeps the package valid.
fn rewrite_section_list(pres_root: &mut El, id_map: &BTreeMap<String, String>) {
    let Some(ext_lst) = pres_root.child_mut(Local("extLst")) else {
        return;
    };
    let mut ext_idx = 0;
    while ext_idx < ext_lst.children.len() {
        let mut drop_ext = false;
        if let Node::El(ext) = &mut ext_lst.children[ext_idx] {
            if let Some(lst) = ext.child_mut(Local("sectionLst")) {
                let mut sec_idx = 0;
                while sec_idx < lst.children.len() {
                    let mut keep_sec = true;
                    if let Node::El(sec) = &mut lst.children[sec_idx] {
                        keep_sec = false;
                        if let Some(id_lst) = sec.child_mut(Local("sldIdLst")) {
                            let mut id_idx = 0;
                            while id_idx < id_lst.children.len() {
                                let mut keep_id = true;
                                if let Node::El(id_el) = &mut id_lst.children[id_idx] {
                                    keep_id = false;
                                    if let Some(new) = id_el
                                        .attr("id")
                                        .and_then(|old| id_map.get(old))
                                        .cloned()
                                    {
                                        id_el.set_attr("id", &new);
                                        keep_id = true;
                                    }
                                }
                                if keep_id {
                                    id_idx += 1;
                                } else {
                                    id_lst.children.remove(id_idx);
                                }
                            }
                            keep_sec = id_lst
                                .children
                                .iter()
                                .any(|n| matches!(n, Node::El(_)));
                        }
                    }
                    if keep_sec {
                        sec_idx += 1;
                    } else {
                        lst.children.remove(sec_idx);
                    }
                }
                if lst.children.iter().all(|n| !matches!(n, Node::El(_))) {
                    ext.children
                        .retain(|n| !matches!(n, Node::El(e) if e.is(Local("sectionLst"))));
                    drop_ext = ext.elements().next().is_none();
                }
            }
        }
        if drop_ext {
            ext_lst.children.remove(ext_idx);
        } else {
            ext_idx += 1;
        }
    }
    if ext_lst.children.iter().all(|n| !matches!(n, Node::El(_))) {
        pres_root
            .children
            .retain(|n| !matches!(n, Node::El(e) if e.is(Local("extLst"))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pptx::{split, structural_errors};
    use sha2::{Digest, Sha256};

    fn xml_hash(pkg: &Package, part: &str) -> String {
        let mut h = Sha256::new();
        h.update(pkg.get(part).unwrap());
        format!("{:x}", h.finalize())
    }

    #[test]
    fn assemble_mixed_order_preserves_slide_xml() {
        let Some(bytes) = crate::test_fixtures::redwood_deck() else {
            eprintln!("{}", crate::test_fixtures::skip_msg("Redwood deck"));
            return;
        };
        let pkg = Package::load(&bytes).unwrap();
        let frags = split(&pkg).unwrap();
        assert_eq!(frags.len(), 17);
        // pick slides 5, 2, 16 (0-based 4, 1, 15) in that order
        let picked = vec![frags[4].clone(), frags[1].clone(), frags[15].clone()];
        let merged = assemble(&picked).unwrap();
        let errs = structural_errors(&merged);
        assert!(errs.is_empty(), "structural errors: {errs:?}");
        let merged_slides = slides(&merged).unwrap();
        assert_eq!(merged_slides.len(), 3);
        // slide XML bytes must equal the originals' (identity by content)
        let orig = slides(&pkg).unwrap();
        for (pos, src_idx) in [4usize, 1, 15].iter().enumerate() {
            assert_eq!(
                xml_hash(&merged, &merged_slides[pos].part),
                xml_hash(&pkg, &orig[*src_idx].part),
                "slide at position {pos} differs from source slide {src_idx}"
            );
        }
        // and the merged deck itself splits/reassembles cleanly
        let report = crate::pptx::split_reassemble_verify(&merged).unwrap();
        assert!(report.ok);
    }

    #[test]
    fn prune_unused_layouts_keeps_used_and_stays_valid() {
        let Some(bytes) = crate::test_fixtures::redwood_deck() else {
            eprintln!("{}", crate::test_fixtures::skip_msg("Redwood deck"));
            return;
        };
        let pkg = Package::load(&bytes).unwrap();
        let frags = split(&pkg).unwrap();
        // Two pages of the deck: the layouts they use must survive
        // pruning, everything the cut removes must be unreachable
        // weight, and the result must stay structurally sound.
        let picked = vec![frags[0].clone(), frags[1].clone()];
        let mut merged = assemble(&picked).unwrap();
        let before = slides(&merged).unwrap();
        prune_unused_layouts(&mut merged);
        let errs = structural_errors(&merged);
        assert!(errs.is_empty(), "structural errors after prune: {errs:?}");
        let after = slides(&merged).unwrap();
        assert_eq!(before.len(), after.len());
        // assembly preserved the picked order, so merged slide i
        // is source slide i, byte for byte
        let orig = slides(&pkg).unwrap();
        for (pos, a) in after.iter().enumerate() {
            assert_eq!(
                xml_hash(&merged, &a.part),
                xml_hash(&pkg, &orig[pos].part),
                "slide bytes changed by pruning"
            );
            // the slide's layout part is still in the package
            let rels_name = craft_opc::rels_path(&a.part);
            let text = merged.get_text(&rels_name).unwrap();
            for r in parse_rels(&text) {
                if !r.external && r.ty.ends_with("/slideLayout") {
                    let layout = resolve_target(&a.part, &r.target);
                    assert!(
                        merged.parts.contains_key(&layout),
                        "used layout {layout} was pruned"
                    );
                }
            }
        }
        // pruning an already-pruned deck drops nothing more
        assert_eq!(prune_unused_layouts(&mut merged), 0);
    }
}

#[cfg(test)]
mod debug_tests {
    use super::*;
    use crate::pptx::{split, split_reassemble_verify};

    #[test]
    fn nested_assembly_like_server_export() {
        let Some(bytes) = crate::test_fixtures::redwood_deck() else {
            eprintln!("{}", crate::test_fixtures::skip_msg("Redwood deck"));
            return;
        };
        let pkg = Package::load(&bytes).unwrap();
        let singles = split(&pkg).unwrap();
        // blocks like the server import
        let mut block_frags = Vec::new();
        for range in [0..6usize, 6..12, 12..17] {
            let picked: Vec<Package> = singles[range].to_vec();
            block_frags.push(assemble(&picked).unwrap());
        }
        // export: split each block, assemble all
        let mut all: Vec<Package> = Vec::new();
        for bf in &block_frags {
            all.extend(split(bf).unwrap());
        }
        assert_eq!(all.len(), 17);
        let merged = assemble(&all).unwrap();
        // Regression: rewritten .rels parts must be well-formed — exactly
        // one <Relationships root (a prefix-collision in scan_elements
        // once doubled it, which strict readers reject).
        for (name, bytes) in &merged.parts {
            if name.ends_with(".rels") {
                let text = String::from_utf8_lossy(bytes);
                assert_eq!(
                    text.matches("<Relationships").count(),
                    1,
                    "doubled Relationships root in {name}"
                );
                assert!(
                    text.trim_end().ends_with("</Relationships>"),
                    "unterminated rels in {name}"
                );
            }
        }
        let report = split_reassemble_verify(&merged).unwrap();
        println!(
            "verify: slides={} fp_match={} errors={:?}",
            report.slide_count, report.fingerprints_match, report.structural_errors
        );
        let errs = crate::pptx::structural_errors(&merged);
        println!(
            "structural on merged: {} {:?}",
            errs.len(),
            &errs[..errs.len().min(5)]
        );
        assert!(report.ok, "nested assembly failed verification");
    }
}

#[cfg(test)]
mod debug_charts {
    use super::*;
    use crate::pptx::split;

    #[test]
    fn case2_charts_survive_split_and_assemble() {
        let Some(bytes) = crate::test_fixtures::case2_deck() else {
            eprintln!("{}", crate::test_fixtures::skip_msg("Case2 deck"));
            return;
        };
        let pkg = Package::load(&bytes).unwrap();
        let singles = split(&pkg).unwrap();
        assert_eq!(singles.len(), 7);
        for (i, s) in singles.iter().enumerate() {
            let charts: Vec<&String> = s
                .parts
                .keys()
                .filter(|k| k.contains("charts/") && k.ends_with(".xml"))
                .collect();
            println!("single {i}: {} parts, charts: {charts:?}", s.parts.len());
        }
        let merged = assemble(&singles).unwrap();
        let charts: Vec<&String> = merged
            .parts
            .keys()
            .filter(|k| k.contains("chart"))
            .collect();
        println!("merged charts: {charts:?}");
        assert!(
            charts.iter().any(|c| c.contains("chart1")),
            "charts lost in assemble"
        );
    }
}
