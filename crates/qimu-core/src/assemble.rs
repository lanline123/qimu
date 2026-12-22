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
//! master. Identical leaf assets and closed, byte-identical master/layout
//! families reuse previously imported parts. Other designs remain isolated.
//!
//! SECTION WIRING POINT (PLAN §3.3 item 2, §8 decision 5): when
//! `crate::section_link::section_mode()` is `Native`, this is where
//! each assembled content block is additionally written as a
//! same-named PPT section (`p14:sectionLst`) and the manifest
//! records the block-id <-> section mapping. While the mode is
//! `ManifestOnly` (the P0 default), assembly stays byte-for-byte
//! the pre-integration behaviour: no sections written, block
//! boundaries live in the manifest alone.

mod reuse;

use crate::pptx::{
    described_part, drop_empty_id_lists, parse_rels, parse_xml, prune_unresolved_refs, rels_xml,
    resolve_target, serialize_xml, slides, strip_empty_ref_attrs, Package,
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
    // Where every final slide came from: (fragment index, the
    // slide's part name in that fragment) -> position in the final
    // order. The section rebuild below resolves each fragment's
    // section membership through this map; base slides occupy the
    // head of the final order, in order.
    let mut slide_final_pos: BTreeMap<(usize, String), usize> = final_slides
        .iter()
        .enumerate()
        .map(|(pos, (part, _))| ((0usize, part.clone()), pos))
        .collect();

    // Fresh rIds for presentation.xml.rels, above the base's maximum.
    let base_pres_rels = base.get_text(PRESENTATION_RELS)?;
    let mut next_rid: u32 = parse_rels(&base_pres_rels)
        .iter()
        .filter_map(|r| r.id.strip_prefix("rId").and_then(|n| n.parse::<u32>().ok()))
        .max()
        .unwrap_or(0)
        + 1;
    let mut fresh_rid = || -> Result<String, String> {
        let id = format!("rId{next_rid}");
        next_rid = next_rid
            .checked_add(1)
            .ok_or_else(|| "关系编号溢出，无法继续组装".to_string())?;
        Ok(id)
    };

    let mut new_pres_rel_items: Vec<(String, String, String, bool)> = Vec::new();
    let mut new_master_items: Vec<El> = Vec::new();
    // The base presentation tree, edited in place at the end (imports
    // never touch the shared presentation part itself).
    let mut pres_root = parse_xml(&base.get_text(PRESENTATION)?, PRESENTATION)?;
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

    let mut reuse = reuse::Parts::default();
    let base_names = base.parts.keys().map(|name| (name.clone(), name.clone())).collect();
    reuse.register(base, &pres_root, &parse_rels(&base_pres_rels), base_names);

    for (i, frag) in fragments.iter().enumerate().skip(1) {
        let family = reuse.theme_family(frag);
        let mut prefix = match &family {
            Some(family) => format!("{family}shared{i}_"),
            None => format!("q{i}_"),
        };
        // Collision guard (audit L10): if the base is itself an
        // assembled deck it may already carry parts under this
        // fragment's renamed names; inserting over them would
        // silently replace a base page with the fragment's.
        // Fall back to a distinct prefix for the whole fragment
        // (the rename map, rels and content types all follow).
        let mut salt = 1u32;
        while frag
            .parts
            .keys()
            .filter(|name| !is_shared(name))
            .any(|name| out.parts.contains_key(&renamed(name, &prefix)))
        {
            prefix = if let Some(family) = &family {
                format!("{family}shared{i}x{salt}_")
            } else if salt == 1 {
                format!("q{i}x_")
            } else {
                format!("q{i}x{salt}_")
            };
            salt += 1;
        }
        // rename map for this fragment
        let mut map: BTreeMap<String, String> = BTreeMap::new();
        for name in frag.parts.keys() {
            if !is_shared(name) {
                map.insert(name.clone(), renamed(name, &prefix));
            }
        }
        let frag_pres_root = parse_xml(&frag.get_text(PRESENTATION)?, PRESENTATION)?;
        let frag_pres_rels = parse_rels(&frag.get_text(PRESENTATION_RELS)?);
        let (map, reused) = reuse.register(frag, &frag_pres_root, &frag_pres_rels, map);
        // import parts (rewriting .rels on the way)
        for (old, new) in &map {
            if reused.contains(old) {
                continue;
            }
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
                    if reused.contains(part_name) {
                        continue;
                    }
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
                    if reused.contains(&abs) {
                        continue;
                    }
                    if let Some(new_master) = map.get(&abs) {
                        let new_rid = fresh_rid()?;
                        let mut item = El::new("p:sldMasterId");
                        item.set_attr("r:id", &new_rid);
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
                let new_rid = fresh_rid()?;
                new_pres_rel_items.push((
                    new_rid.clone(),
                    SLIDE_TYPE.to_string(),
                    craft_opc::relative(PRESENTATION, new_part),
                    false,
                ));
                final_slides.push((new_part.clone(), new_rid));
                slide_final_pos.insert((i, s.part.clone()), final_slides.len() - 1);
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
    // the renumbering above invalidated every id the fragments'
    // section lists carry, and the imported fragments' sections are
    // not the base's to rewrite (the old code remapped only the base
    // fragment's list, so every imported slide landed in no section
    // at all and strict readers repaired the deck over it). Rebuild
    // the list from all fragments before the tree is serialized.
    rebuild_section_list(
        &mut pres_root,
        fragments,
        &slide_final_pos,
        final_slides.len(),
    );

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
    // The prune above can empty a bookkeeping list whose master
    // assembly never carries — the base deck's handout master is
    // the standing case (a WPS source's handoutMasterIdLst loses
    // its only entry here). The empty element declares a master
    // the package does not hold, and PowerPoint repairs the deck
    // over exactly that; healthy decks omit the element, so an
    // emptied list is dropped whole (see drop_empty_id_lists).
    drop_empty_id_lists(&mut pres_root);
    strip_empty_ref_attrs(&mut pres_root);
    assign_design_ids(&mut out, &mut pres_root, &rel_items)?;

    out.parts
        .insert(PRESENTATION.to_string(), serialize_xml(&pres_root));
    out.parts.insert(
        PRESENTATION_RELS.to_string(),
        rels_xml(&rel_items).into_bytes(),
    );

    out.parts
        .insert(CONTENT_TYPES.to_string(), serialize_xml(&ct_root));

    // docProps/app.xml is the one bookkeeping part assembly has
    // always carried verbatim from the base fragment — where it
    // still describes that fragment's SOURCE deck (its slide and
    // notes counts, its heading pairs, its slide titles), not the
    // deck just assembled. Recompute it against the output package
    // so the file agrees with itself; a self-contradicting app.xml
    // is exactly what strict readers send to repair.
    rebuild_app_props(&mut out);
    Ok(out)
}

/// PowerPoint uses one numeric ID space for slide masters and their layouts.
/// Reserve existing IDs first, so adding a master cannot steal a layout ID
/// from a later fragment. Relationship IDs remain local to their own part.
fn assign_design_ids(
    pkg: &mut Package,
    presentation: &mut El,
    rels: &[(String, String, String, bool)],
) -> Result<(), String> {
    const FIRST: u32 = 1 << 31;
    let Some(list) = presentation.child_mut(Local("sldMasterIdLst")) else {
        return Ok(());
    };
    let targets: BTreeMap<_, _> = rels.iter()
        .filter(|(_, ty, _, external)| !external && ty.ends_with("/slideMaster"))
        .map(|(rid, _, path, _)| (rid.as_str(), resolve_target(PRESENTATION, path)))
        .collect();
    let mut taken = std::collections::BTreeSet::new();
    let mut pending = Vec::new();
    for master in list.elements_mut().filter(|e| e.is(Local("sldMasterId"))) {
        let Some(path) = master.attr_local("r:id").and_then(|rid| targets.get(rid)) else {
            return Err("母版条目缺少对应的幻灯片母版关系".into());
        };
        let mut root = parse_xml(&pkg.get_text(path)?, path)?;
        let mut max_layout = 0;
        let mut rewrite = false;
        if let Some(layouts) = root.child_mut(Local("sldLayoutIdLst")) {
            for layout in layouts.elements_mut().filter(|e| e.is(Local("sldLayoutId"))) {
                let id = layout.attr("id").and_then(|s| s.parse::<u32>().ok());
                match id {
                    Some(n) if n >= FIRST && taken.insert(n) => max_layout = max_layout.max(n),
                    _ => {
                        layout.remove_attr("id");
                        rewrite = true;
                    }
                }
            }
        }
        // Do not reserialize healthy masters: their bytes affect page fingerprints.
        pending.push((master, max_layout, path, rewrite.then_some(root)));
    }
    // A colliding master can be renumbered in presentation.xml alone.
    // Prefer this over modifying the original master part.
    for (master, ..) in &mut pending {
        let id = master.attr("id").and_then(|s| s.parse::<u32>().ok());
        if !id.is_some_and(|n| n >= FIRST && taken.insert(n)) {
            master.remove_attr("id");
        }
    }
    // Follow PowerPoint's order: start the next family after the previous
    // master and its layouts. Fall back to unused gaps at the u32 boundary.
    let mut next = FIRST;
    let mut allocate = |next: &mut u32| -> Result<u32, String> {
        let id = (*next..=u32::MAX).chain(FIRST..*next)
            .find(|n| taken.insert(*n))
            .ok_or_else(|| "母版与版式编号已用尽".to_string())?;
        *next = id.checked_add(1).unwrap_or(FIRST);
        Ok(id)
    };
    for (master, max_layout, path, rewrite) in pending {
        if let Some(id) = master.attr("id").and_then(|s| s.parse::<u32>().ok()) {
            next = next.max(id.saturating_add(1));
        } else {
            master.set_attr("id", allocate(&mut next)?);
        }
        next = next.max(max_layout.saturating_add(1));
        if let Some(mut root) = rewrite {
            if let Some(layouts) = root.child_mut(Local("sldLayoutIdLst")) {
                for layout in layouts.elements_mut().filter(|e| e.is(Local("sldLayoutId"))) {
                    if layout.attr("id").is_none() {
                        layout.set_attr("id", allocate(&mut next)?);
                    }
                }
            }
            pkg.parts.insert(path.clone(), serialize_xml(&root));
        }
    }
    Ok(())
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
    let Ok(deck_slides) = crate::pptx::slide_parts(pkg) else {
        return 0;
    };
    if deck_slides.is_empty() {
        return 0;
    }
    // The layouts this deck's slides actually use.
    let mut used_layouts: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for (part, _) in &deck_slides {
        let rels_name = craft_opc::rels_path(part);
        if let Some(bytes) = pkg.parts.get(&rels_name) {
            let text = String::from_utf8_lossy(bytes);
            for r in parse_rels(&text) {
                if !r.external && r.ty.ends_with("/slideLayout") {
                    used_layouts.insert(resolve_target(part, &r.target));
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
    for (part, _) in &deck_slides {
        stack.push(part.clone());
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
            || name == "qimu/manifest.json"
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
                // A master whose layouts were all unused (an
                // unused second master in the source deck) is
                // left with an empty sldLayoutIdLst shell; the
                // export gate's empty-list family rejects that
                // shell, so drop it like split/assemble drop
                // emptied presentation lists.
                drop_empty_id_lists(&mut root);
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

/// Canonical child order of the extended-properties root
/// (CT_Properties): a part created from scratch is inserted ahead
/// of the first existing child that follows it in this sequence.
const PROP_ORDER: &[&str] = &[
    "Template",
    "Manager",
    "Company",
    "Pages",
    "Words",
    "Characters",
    "PresentationFormat",
    "Lines",
    "Paragraphs",
    "Slides",
    "Notes",
    "HiddenSlides",
    "MMClips",
    "ScaleCrop",
    "HeadingPairs",
    "TitlesOfParts",
    "LinksUpToDate",
    "SharedDoc",
    "HyperlinksChanged",
    "AppVersion",
];

/// The named child of the properties root, created at its
/// canonical position when the carried part lacks it.
fn prop_slot<'a>(root: &'a mut El, name: &str) -> &'a mut El {
    if root.child_mut(Local(name)).is_none() {
        let my_idx = PROP_ORDER
            .iter()
            .position(|n| *n == name)
            .unwrap_or(usize::MAX);
        let pos = root.children.iter().position(|n| match n {
            Node::El(e) => PROP_ORDER
                .iter()
                .position(|x| *x == e.local())
                .is_some_and(|i| i > my_idx),
            _ => false,
        });
        match pos {
            Some(p) => root.children.insert(p, Node::El(El::new(name))),
            None => root.push(El::new(name)),
        }
    }
    root.child_mut(Local(name)).unwrap()
}

fn set_el_text(el: &mut El, text: &str) {
    el.children.clear();
    el.push(text);
}

/// The (category name, count) pairs of a properties root's
/// HeadingPairs, read before the element is rebuilt: the category
/// NAMES are locale strings the authoring application chose, and
/// the rebuild keeps them rather than imposing one locale's.
fn read_heading_pairs(root: &El) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Some(hp) = root.child(Local("HeadingPairs")) else {
        return out;
    };
    let Some(vec) = hp.child(Local("vector")) else {
        return out;
    };
    let variants: Vec<&El> = vec.children(Local("variant")).collect();
    for pair in variants.chunks(2) {
        if pair.len() == 2 {
            out.push((pair[0].deep_text(), pair[1].deep_text()));
        }
    }
    out
}

/// The source's own name for a heading category, matched against
/// the names the authoring applications in the wild write for it,
/// with this library's decks' prevailing locale as the fallback.
fn category_name(pairs: &[(String, String)], keys: &[&str], fallback: &str) -> String {
    pairs
        .iter()
        .find(|(n, _)| keys.iter().any(|k| n.eq_ignore_ascii_case(*k)))
        .map(|(n, _)| n.clone())
        .unwrap_or_else(|| fallback.to_string())
}

fn vt_variant(tag: &str, text: &str) -> El {
    let mut v = El::new("vt:variant");
    let mut t = El::new(tag);
    t.push(text);
    v.push(t);
    v
}

fn heading_pairs_el(pairs: &[(String, usize)]) -> El {
    let mut vec = El::new("vt:vector");
    vec.set_attr("size", (pairs.len() * 2).to_string());
    vec.set_attr("baseType", "variant");
    for (name, count) in pairs {
        vec.push(vt_variant("vt:lpstr", name));
        vec.push(vt_variant("vt:i4", &count.to_string()));
    }
    let mut hp = El::new("HeadingPairs");
    hp.push(vec);
    hp
}

fn titles_of_parts_el(entries: &[String]) -> El {
    let mut vec = El::new("vt:vector");
    vec.set_attr("size", entries.len().to_string());
    vec.set_attr("baseType", "lpstr");
    for e in entries {
        let mut t = El::new("vt:lpstr");
        t.push(e.as_str());
        vec.push(t);
    }
    let mut top = El::new("TitlesOfParts");
    top.push(vec);
    top
}

fn walk_elements(el: &El, f: &mut impl FnMut(&El)) {
    f(el);
    for c in el.elements() {
        walk_elements(c, f);
    }
}

/// The title text of one slide: the concatenated text of its
/// title (or centered-title) placeholder, empty when the slide
/// has none — the same per-slide entry the authoring applications
/// record in TitlesOfParts.
fn slide_title(pkg: &Package, part: &str) -> String {
    let Ok(text) = pkg.get_text(part) else {
        return String::new();
    };
    let Ok(root) = parse_xml(&text, part) else {
        return String::new();
    };
    let mut title = String::new();
    walk_elements(&root, &mut |el| {
        if !title.is_empty() || !el.is(Local("sp")) {
            return;
        }
        let is_title = el.descendants().any(|d| {
            d.is(Local("ph")) && matches!(d.attr("type"), Some("title") | Some("ctrTitle"))
        });
        if is_title {
            if let Some(tb) = el.child(Local("txBody")) {
                title = tb.deep_text();
            }
        }
    });
    title
}

/// One slide master's theme name for the TitlesOfParts theme
/// segment: the name of the theme part the master references,
/// falling back to the master's own name.
fn master_theme_name(pkg: &Package, master_part: &str) -> String {
    let rels_name = craft_opc::rels_path(master_part);
    if let Some(bytes) = pkg.parts.get(&rels_name) {
        let text = String::from_utf8_lossy(bytes);
        for r in parse_rels(&text) {
            if !r.external && r.ty.ends_with("/theme") {
                let theme_part = resolve_target(master_part, &r.target);
                if let Ok(t) = pkg.get_text(&theme_part) {
                    if let Ok(troot) = parse_xml(&t, &theme_part) {
                        if let Some(n) = troot.attr("name") {
                            if !n.is_empty() {
                                return n.to_string();
                            }
                        }
                    }
                }
            }
        }
    }
    pkg.get_text(master_part)
        .ok()
        .and_then(|t| parse_xml(&t, master_part).ok())
        .and_then(|root| {
            root.find(Local("cSld"))
                .and_then(|c| c.attr("name"))
                .map(str::to_string)
        })
        .unwrap_or_default()
}

/// Recompute `docProps/app.xml` against the assembled package.
///
/// Assembly carries this part verbatim from the base fragment,
/// whose copy still describes the fragment's SOURCE deck: slide
/// and notes counts of a deck that may have had sixteen slides,
/// heading pairs and a titles vector naming fonts, themes and
/// slide titles the output does not contain. PowerPoint compares
/// the part against the package and sends the deck to repair over
/// the contradiction (the sample export claimed 16 slides, 5
/// notes and 40 titles for a 2-slide file) — and the repair then
/// DELETES content, which is the second dialog the user saw.
///
/// The rebuild keeps everything that is the author's own record
/// (application, timings, word counts and the other cache fields
/// readers recompute anyway) and rewrites only what must agree
/// with the package: Slides / Notes / HiddenSlides counts, and
/// HeadingPairs + TitlesOfParts rebuilt from what the package
/// actually holds — fonts referenced by its themes, masters and
/// slides (parts the export funnel's layout pruning never drops,
/// so the list stays true after pruning), one theme entry per
/// slide master, and one title per slide in deck order. Vector
/// sizes and category counts are consistent by construction.
/// Categories that cannot be recomputed (the source's embedded
/// OLE servers and kin) are dropped rather than carried stale:
/// the part is a cache, and a shorter true cache is valid where
/// a longer false one is not.
fn rebuild_app_props(out: &mut Package) {
    const APP_PROPS: &str = "docProps/app.xml";
    if !out.parts.contains_key(APP_PROPS) {
        return;
    }
    let Ok(text) = out.get_text(APP_PROPS) else {
        return;
    };
    let Ok(mut root) = parse_xml(&text, APP_PROPS) else {
        return;
    };
    let Ok(deck) = slides(out) else {
        return;
    };
    let old_pairs = read_heading_pairs(&root);

    // Counts.
    let slide_count = deck.len();
    let notes_count = out
        .parts
        .keys()
        .filter(|k| k.starts_with("ppt/notesSlides/") && k.ends_with(".xml"))
        .count();
    let hidden_count = out
        .get_text(PRESENTATION)
        .ok()
        .and_then(|t| parse_xml(&t, PRESENTATION).ok())
        .and_then(|root| {
            root.find(Local("sldIdLst")).map(|lst| {
                lst.children(Local("sldId"))
                    .filter(|el| el.attr("show") == Some("0"))
                    .count()
            })
        })
        .unwrap_or(0);
    set_el_text(prop_slot(&mut root, "Slides"), &slide_count.to_string());
    set_el_text(prop_slot(&mut root, "Notes"), &notes_count.to_string());
    set_el_text(
        prop_slot(&mut root, "HiddenSlides"),
        &hidden_count.to_string(),
    );

    // Fonts: every typeface the package's themes, masters and
    // slides name, first-seen order.
    let mut fonts: Vec<String> = Vec::new();
    let mut scan: Vec<String> = out
        .parts
        .keys()
        .filter(|k| k.starts_with("ppt/theme/") && k.ends_with(".xml"))
        .cloned()
        .collect();
    scan.extend(
        out.parts
            .keys()
            .filter(|k| k.starts_with("ppt/slideMasters/") && k.ends_with(".xml"))
            .cloned(),
    );
    scan.extend(deck.iter().map(|s| s.part.clone()));
    for part in &scan {
        let Ok(t) = out.get_text(part) else { continue };
        let Ok(proot) = parse_xml(&t, part) else {
            continue;
        };
        walk_elements(&proot, &mut |el| {
            if let Some(tf) = el.attr("typeface") {
                if !tf.is_empty() && !fonts.iter().any(|f| f == tf) {
                    fonts.push(tf.to_string());
                }
            }
        });
    }

    // Themes: one entry per slide master, in sldMasterIdLst order.
    let mut themes: Vec<String> = Vec::new();
    if let Ok(pres_text) = out.get_text(PRESENTATION) {
        if let Ok(pres_root) = parse_xml(&pres_text, PRESENTATION) {
            let pres_rels = parse_rels(&out.get_text(PRESENTATION_RELS).unwrap_or_default());
            let rel_by_id: BTreeMap<&str, &crate::pptx::Rel> =
                pres_rels.iter().map(|r| (r.id.as_str(), r)).collect();
            if let Some(lst) = pres_root.find(Local("sldMasterIdLst")) {
                for el in lst.children(Local("sldMasterId")) {
                    if let Some(rel) = el.attr_local("r:id").and_then(|rid| rel_by_id.get(rid)) {
                        let master_part = resolve_target(PRESENTATION, &rel.target);
                        themes.push(master_theme_name(out, &master_part));
                    }
                }
            }
        }
    }

    // Slide titles, in deck order.
    let titles: Vec<String> = deck.iter().map(|s| slide_title(out, &s.part)).collect();

    let fonts_name = category_name(&old_pairs, &["已用的字体", "Fonts Used"], "已用的字体");
    let themes_name = category_name(&old_pairs, &["主题", "Themes"], "主题");
    let titles_name = category_name(&old_pairs, &["幻灯片标题", "Slide Titles"], "幻灯片标题");
    let pairs: Vec<(String, usize)> = vec![
        (fonts_name, fonts.len()),
        (themes_name, themes.len()),
        (titles_name, titles.len()),
    ];
    let mut entries: Vec<String> = Vec::new();
    entries.extend(fonts);
    entries.extend(themes);
    entries.extend(titles);
    *prop_slot(&mut root, "HeadingPairs") = heading_pairs_el(&pairs);
    *prop_slot(&mut root, "TitlesOfParts") = titles_of_parts_el(&entries);

    out.parts
        .insert(APP_PROPS.to_string(), serialize_xml(&root));
}

/// The section element names of one presentation tree, captured
/// from a real section list so rebuilt elements always use the
/// prefixes the file itself declares: (sectionLst, section,
/// sldIdLst, sldId).
type SectionNames = (String, String, String, String);

/// Every `p14:section` element of a presentation tree, in document
/// order (extLst -> ext -> sectionLst -> section).
fn section_elements(root: &El) -> Vec<&El> {
    let mut out = Vec::new();
    for ext_lst in root.children(Local("extLst")) {
        for ext in ext_lst.children(Local("ext")) {
            for lst in ext.children(Local("sectionLst")) {
                out.extend(lst.children(Local("section")));
            }
        }
    }
    out
}

/// The element names of the tree's own section list, when it has
/// one; sub-element names the list itself does not exhibit (an
/// empty list) are derived from its prefix.
fn section_lst_names(root: &El) -> Option<SectionNames> {
    for ext_lst in root.children(Local("extLst")) {
        for ext in ext_lst.children(Local("ext")) {
            for lst in ext.children(Local("sectionLst")) {
                let prefix = lst
                    .name
                    .split_once(':')
                    .map(|(p, _)| format!("{p}:"))
                    .unwrap_or_default();
                let sec_name = lst
                    .children(Local("section"))
                    .next()
                    .map(|s| s.name.clone())
                    .unwrap_or_else(|| format!("{prefix}section"));
                let id_lst_name = lst
                    .children(Local("section"))
                    .next()
                    .and_then(|s| s.children(Local("sldIdLst")).next())
                    .map(|l| l.name.clone())
                    .unwrap_or_else(|| format!("{prefix}sldIdLst"));
                let id_name = lst
                    .children(Local("section"))
                    .next()
                    .and_then(|s| s.children(Local("sldIdLst")).next())
                    .and_then(|l| l.children(Local("sldId")).next())
                    .map(|i| i.name.clone())
                    .unwrap_or_else(|| format!("{prefix}sldId"));
                return Some((lst.name.clone(), sec_name, id_lst_name, id_name));
            }
        }
    }
    None
}

/// One section of the assembled deck, merged across fragments:
/// identity is the source section's `id` GUID when it carries one
/// (name alone when it does not), the display name comes from the
/// first fragment that defined it, and `members` holds FINAL
/// numeric slide ids.
struct MergedSection {
    name: String,
    id_attr: Option<String>,
    members: std::collections::BTreeSet<u32>,
}

fn section_el(names: &SectionNames, sec: &MergedSection) -> El {
    let mut id_lst = El::new(&names.2);
    for id in &sec.members {
        let mut s = El::new(&names.3);
        s.set_attr("id", id.to_string());
        id_lst.push(s);
    }
    let mut el = El::new(&names.1);
    el.set_attr("name", &sec.name);
    if let Some(g) = &sec.id_attr {
        el.set_attr("id", g);
    }
    el.push(id_lst);
    el
}

/// Remove every section list from the presentation tree (then any
/// extension element it emptied, then an emptied extLst) — the
/// end state of a deck whose slides no surviving section claims:
/// exactly the sectionless shape, never a partial list.
fn strip_section_lists(pres_root: &mut El) {
    let Some(ext_lst) = pres_root.child_mut(Local("extLst")) else {
        return;
    };
    let mut ext_idx = 0;
    while ext_idx < ext_lst.children.len() {
        let mut drop_ext = false;
        if let Node::El(ext) = &mut ext_lst.children[ext_idx] {
            if ext.child(Local("sectionLst")).is_some() {
                ext.children
                    .retain(|n| !matches!(n, Node::El(e) if e.is(Local("sectionLst"))));
                drop_ext = ext.elements().next().is_none();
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

/// Rebuild the presentation's section list (`p14:sectionLst`,
/// inside the root `extLst`) from the section lists of ALL input
/// fragments, restricted to the slides actually assembled.
///
/// The pre-fix code rewrote only the BASE fragment's list through
/// a base-only id map: sections of imported fragments never
/// entered the output at all, and their slides belonged to no
/// section — one of the two defects that sent assembled decks to
/// PowerPoint's repair (the sample export's section list named
/// the first slide only, its second slide sectionless). Here each
/// fragment contributes its own sections: members are resolved
/// through the fragment's own slide order into final numeric ids
/// (`slide_final_pos`), sections sharing a GUID merge, a slide
/// claimed by two sections stays with the first, and sections
/// left empty are dropped.
///
/// Coverage is all-or-nothing. A surviving list must claim every
/// assembled slide exactly once (the export gate enforces the
/// same invariant), and assembly never invents membership — so
/// when the merged sections cannot cover the deck (a fragment
/// came from a sectionless or partially-sectioned source), the
/// list is dropped wholesale rather than left partial: sections
/// are a hint layer, and the sectionless shape is always valid.
/// Sources with no sections at all therefore stay sectionless —
/// nothing is fabricated for them either.
fn rebuild_section_list(
    pres_root: &mut El,
    fragments: &[Package],
    slide_final_pos: &BTreeMap<(usize, String), usize>,
    final_count: usize,
) {
    let mut merged: Vec<MergedSection> = Vec::new();
    let mut by_key: BTreeMap<String, usize> = BTreeMap::new();
    let mut names: Option<SectionNames> = None;
    for (fi, frag) in fragments.iter().enumerate() {
        let Ok(text) = frag.get_text(PRESENTATION) else {
            continue;
        };
        let Ok(root) = parse_xml(&text, PRESENTATION) else {
            continue;
        };
        if names.is_none() {
            names = section_lst_names(&root);
        }
        // This fragment's numeric slide ids -> final numeric ids,
        // through its own presentation order.
        let Ok(frag_slides) = slides(frag) else {
            continue;
        };
        let mut local_to_final: BTreeMap<String, u32> = BTreeMap::new();
        if let Some(lst) = root.find(Local("sldIdLst")) {
            for (el, s) in lst.children(Local("sldId")).zip(frag_slides.iter()) {
                if let (Some(old), Some(pos)) =
                    (el.attr("id"), slide_final_pos.get(&(fi, s.part.clone())))
                {
                    local_to_final.insert(old.to_string(), 256 + *pos as u32);
                }
            }
        }
        for sec in section_elements(&root) {
            let name = sec.attr("name").unwrap_or_default().to_string();
            let id_attr = sec.attr("id").map(str::to_string);
            let key = id_attr.clone().unwrap_or_else(|| format!("name:{name}"));
            let idx = *by_key.entry(key).or_insert_with(|| {
                merged.push(MergedSection {
                    name: name.clone(),
                    id_attr: id_attr.clone(),
                    members: std::collections::BTreeSet::new(),
                });
                merged.len() - 1
            });
            if let Some(id_lst) = sec.child(Local("sldIdLst")) {
                for el in id_lst.children(Local("sldId")) {
                    if let Some(fin) = el.attr("id").and_then(|old| local_to_final.get(old)) {
                        merged[idx].members.insert(*fin);
                    }
                }
            }
        }
    }
    // First definition wins when a slide is claimed twice; empty
    // sections go away.
    let mut claimed: std::collections::BTreeSet<u32> = std::collections::BTreeSet::new();
    for sec in merged.iter_mut() {
        sec.members.retain(|id| claimed.insert(*id));
    }
    merged.retain(|s| !s.members.is_empty());
    if merged.is_empty() || claimed.len() != final_count {
        strip_section_lists(pres_root);
        return;
    }
    // Element names: the output tree's own list is authoritative
    // for its file; a fragment's names (then the standard p14
    // literals) serve when the base carried no list at all.
    let names = section_lst_names(pres_root).or(names).unwrap_or_else(|| {
        (
            "p14:sectionLst".to_string(),
            "p14:section".to_string(),
            "p14:sldIdLst".to_string(),
            "p14:sldId".to_string(),
        )
    });
    // Rewrite the existing list in place when the base had one.
    let mut written = false;
    if let Some(ext_lst) = pres_root.child_mut(Local("extLst")) {
        for node in ext_lst.children.iter_mut() {
            let Node::El(ext) = node else { continue };
            if let Some(lst) = ext.child_mut(Local("sectionLst")) {
                lst.children = merged
                    .iter()
                    .map(|s| Node::El(section_el(&names, s)))
                    .collect();
                written = true;
                break;
            }
        }
    }
    if written {
        return;
    }
    // The base had no section list but an imported fragment did:
    // create the extension, declaring the section namespace on the
    // root first if the base never declared that prefix.
    let sec_prefix = names
        .0
        .split_once(':')
        .map(|(p, _)| p.to_string())
        .unwrap_or_default();
    if !sec_prefix.is_empty() {
        let decl = format!("xmlns:{sec_prefix}");
        if pres_root.attr(&decl).is_none() {
            pres_root.set_attr(
                &decl,
                "http://schemas.microsoft.com/office/powerpoint/2010/main",
            );
        }
    }
    let (ext_lst_name, ext_name) = match pres_root.name.split_once(':') {
        Some((p, _)) => (format!("{p}:extLst"), format!("{p}:ext")),
        None => ("extLst".to_string(), "ext".to_string()),
    };
    let mut lst = El::new(&names.0);
    for s in &merged {
        lst.push(section_el(&names, s));
    }
    let mut ext = El::new(&ext_name);
    ext.set_attr("uri", "{521415D9-36F0-4FBD-ABE6-6ED785790B25}");
    ext.push(lst);
    if let Some(ext_lst) = pres_root.child_mut(Local("extLst")) {
        ext_lst.push(ext);
    } else {
        let mut el = El::new(&ext_lst_name);
        el.push(ext);
        pres_root.push(el);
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

    /// A minimal one-slide deck in the shape of a WPS-authored
    /// source: its presentation declares a handout master (a part
    /// assembly never carries). Splitting must drop the handout
    /// list whole — an emptied `<p:handoutMasterIdLst/>` left
    /// standing is what PowerPoint repairs assembled decks over.
    fn wps_handout_deck() -> Package {
        let raw: Vec<(&str, &str)> = vec![
            (
                "[Content_Types].xml",
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/><Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/><Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/><Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/><Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/><Override PartName="/ppt/handoutMasters/handoutMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.handoutMaster+xml"/></Types>"#,
            ),
            (
                "_rels/.rels",
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/></Relationships>"#,
            ),
            (
                "ppt/presentation.xml",
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:handoutMasterIdLst><p:handoutMasterId r:id="rId2"/></p:handoutMasterIdLst><p:sldIdLst><p:sldId id="256" r:id="rId3"/></p:sldIdLst><p:sldSz cx="12192000" cy="6858000" type="screen16x9"/></p:presentation>"#,
            ),
            (
                "ppt/_rels/presentation.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/handoutMaster" Target="handoutMasters/handoutMaster1.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#,
            ),
            (
                "ppt/slides/slide1.xml",
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:cSld><p:spTree/></p:cSld></p:sld>"#,
            ),
            (
                "ppt/slides/_rels/slide1.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/></Relationships>"#,
            ),
            (
                "ppt/slideMasters/slideMaster1.xml",
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldMaster xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:cSld><p:spTree/></p:cSld><p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst></p:sldMaster>"#,
            ),
            (
                "ppt/slideMasters/_rels/slideMaster1.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/></Relationships>"#,
            ),
            (
                "ppt/slideLayouts/slideLayout1.xml",
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldLayout xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" type="blank"><p:cSld><p:spTree/></p:cSld></p:sldLayout>"#,
            ),
            (
                "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/></Relationships>"#,
            ),
            (
                "ppt/theme/theme1.xml",
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Office Theme"><a:themeElements><a:clrScheme name="Office"><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="44546A"/></a:dk2><a:lt2><a:srgbClr val="E7E6E6"/></a:lt2><a:accent1><a:srgbClr val="4472C4"/></a:accent1><a:accent2><a:srgbClr val="ED7D31"/></a:accent2><a:accent3><a:srgbClr val="A5A5A5"/></a:accent3><a:accent4><a:srgbClr val="FFC000"/></a:accent4><a:accent5><a:srgbClr val="5B9BD5"/></a:accent5><a:accent6><a:srgbClr val="70AD47"/></a:accent6><a:hlink><a:srgbClr val="0563C1"/></a:hlink><a:folHlink><a:srgbClr val="954F72"/></a:folHlink></a:clrScheme><a:fontScheme name="Office"><a:majorFont><a:latin typeface="Calibri Light"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/></a:minorFont></a:fontScheme><a:fmtScheme name="Office"><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst><a:lnStyleLst><a:ln><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst><a:effectStyleLst><a:effectStyle/></a:effectStyleLst><a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#,
            ),
            (
                "ppt/handoutMasters/handoutMaster1.xml",
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:handoutMaster xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:cSld><p:spTree/></p:cSld></p:handoutMaster>"#,
            ),
            (
                "ppt/handoutMasters/_rels/handoutMaster1.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/></Relationships>"#,
            ),
        ];
        let mut parts: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        for (name, text) in raw {
            parts.insert(name.to_string(), text.as_bytes().to_vec());
        }
        Package { parts }
    }

    #[test]
    fn handout_master_list_does_not_survive_assembly_empty() {
        let pkg = wps_handout_deck();
        let frags = split(&pkg).unwrap();
        assert_eq!(frags.len(), 1);
        // Split never carries the handout master part; its list
        // must be gone from the fragment, not standing empty.
        let frag_pres = frags[0].get_text(PRESENTATION).unwrap();
        assert!(
            !frag_pres.contains("handoutMasterIdLst"),
            "fragment keeps an empty handout list: {frag_pres}"
        );
        let merged = assemble(&frags).unwrap();
        let pres = merged.get_text(PRESENTATION).unwrap();
        assert!(
            !pres.contains("handoutMasterIdLst"),
            "assembled deck keeps an empty handout list: {pres}"
        );
        let errs = structural_errors(&merged);
        assert!(errs.is_empty(), "structural errors: {errs:?}");
        // And the finished bytes pass the export gate, empty-list
        // check included.
        crate::pptx::check_exportable(&merged.to_bytes().unwrap()).unwrap();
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
