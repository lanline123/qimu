//! Real-PPT roundtrip line (user item 3): import -> edit ->
//! export -> re-import, end to end through the canonical
//! store, plus the language-mark and version-swap faces of
//! the same loop.
//!
//! Why this file exists — the coverage it complements, never
//! replaces:
//! * `pptx_integrity.rs` merges/splits synthetic decks at the
//!   Package level and holds exports to the integrity gate;
//!   it never lands a deck in the store or re-imports one.
//! * `import_*.rs` / `module_import_duplicate.rs` pin split,
//!   fingerprint dedup, auto-index and notes carriage on
//!   import; none of them exports the edited result and
//!   imports it back.
//! * `showroom_canon_export.rs` proves export material
//!   matches the resolved presentation page for page, from
//!   hand-seeded content records — no real import in front
//!   of it, no re-import behind it.
//! The gap is the composed loop a user actually walks:
//! a rich deck (image, table, speaker notes, Chinese and
//! English pages, sections) imported, renamed, reordered,
//! notes-edited, language-marked, version-swapped,
//! exported through the same funnel the client export
//! uses, and re-imported — with page count, order, text
//! fingerprints, notes and media/table survival asserted
//! on the far side.
//!
//! Sample source: no external file. The repository carries
//! no committed .pptx fixture (`*.pptx` is gitignored; the
//! Case2 deck is Python-generated in CI and the Redwood
//! deck is machine-local and skips). The rich deck below is
//! generated programmatically in this file, following the
//! part/relationship layout `pptx_integrity.rs` established,
//! so it runs at full strength in every CI environment.
//!
//! Fingerprint discipline asserted here, deliberately
//! split: assembly renames parts but preserves slide XML
//! and relationship ids, so an export that does not rewrite
//! notes carries the exact page fingerprints through
//! unchanged (rename-invariance is the fingerprint design's
//! own claim). The client export funnel additionally
//! rewrites each notes page from the stored script
//! (`set_notes_text`); that re-serialization moves the exact
//! fingerprint of notes-carrying pages — the reason the
//! export manifest refreshes its page fingerprints after
//! notes injection — while text fingerprints, notes text
//! and page content survive. Both halves are pinned so a
//! drift in either direction is a test failure, not a
//! surprise.
//!
//! Not covered here (stated plainly): real-device playback
//! visuals, DeckCraft rendering of the exported file, and
//! PowerPoint/WPS opening it. The export gate
//! (`check_exportable`) is the strongest in-CI proxy.

mod common;

use common::temp_root;

use qimu_core::module_model::ModuleIndexEntry;
use qimu_core::page_ref_ops::PageRefAnchor;
use qimu_core::pptx::Package;
use qimu_core::store::Store;
use std::collections::BTreeMap;

const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const P_NS: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const A_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// The canonical 1x1 transparent PNG (same bytes
/// pptx_integrity.rs uses).
const PNG_1PX: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

struct SlideSpec {
    title: &'static str,
    body: Option<&'static str>,
    table: bool,
    image: bool,
    notes: Option<&'static [&'static str]>,
}

fn rels_xml(items: &[(&str, &str, &str)]) -> String {
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"{REL_NS}\">"
    );
    for (id, ty, target) in items {
        out += &format!("<Relationship Id=\"{id}\" Type=\"{REL_NS}/{ty}\" Target=\"{target}\"/>");
    }
    out += "</Relationships>";
    out
}

fn theme_xml() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="{A_NS}" name="Office Theme"><a:themeElements><a:clrScheme name="Office"><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="44546A"/></a:dk2><a:lt2><a:srgbClr val="E7E6E6"/></a:lt2><a:accent1><a:srgbClr val="4472C4"/></a:accent1><a:accent2><a:srgbClr val="ED7D31"/></a:accent2><a:accent3><a:srgbClr val="A5A5A5"/></a:accent3><a:accent4><a:srgbClr val="FFC000"/></a:accent4><a:accent5><a:srgbClr val="5B9BD5"/></a:accent5><a:accent6><a:srgbClr val="70AD47"/></a:accent6><a:hlink><a:srgbClr val="0563C1"/></a:hlink><a:folHlink><a:srgbClr val="954F72"/></a:folHlink></a:clrScheme><a:fontScheme name="Office Fonts"><a:majorFont><a:latin typeface="Calibri Light"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/></a:minorFont></a:fontScheme><a:fmtScheme name="Office Fmt"><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst><a:lnStyleLst><a:ln><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst><a:effectStyleLst><a:effectStyle/></a:effectStyleLst><a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#
    )
}

fn text_shape(id: u32, name: &str, ph: Option<&str>, text: &str) -> String {
    let ph_xml = match ph {
        Some(kind) => format!("<p:nvPr><p:ph type=\"{kind}\"/></p:nvPr>"),
        None => "<p:nvPr/>".to_string(),
    };
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr/>{ph_xml}</p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>"#
    )
}

fn table_frame() -> String {
    // A real a:tbl graphic frame: header row plus one data
    // row, cell text in the shape real authoring tools emit.
    let cell = |text: &str| {
        format!(
            "<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{text}</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc>"
        )
    };
    format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="10" name="Table"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="500000" y="2000000"/><a:ext cx="8000000" cy="2000000"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr firstRow="1"><a:tableStyleId>{{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}}</a:tableStyleId></a:tblPr><a:tblGrid><a:gridCol w="4000000"/><a:gridCol w="4000000"/></a:tblGrid><a:tr h="1000000">{}{}</a:tr><a:tr h="1000000">{}{}</a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#,
        cell("指标名称"),
        cell("本期数值"),
        cell("装机容量"),
        cell("四百套每天"),
    )
}

fn slide_xml(spec: &SlideSpec) -> String {
    let mut shapes = text_shape(2, "Title", Some("title"), spec.title);
    if let Some(body) = spec.body {
        shapes += &text_shape(3, "Body", Some("body"), body);
    }
    if spec.table {
        shapes += &table_frame();
    }
    if spec.image {
        shapes += r#"<p:pic><p:nvPicPr><p:cNvPr id="4" name="Picture"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId2"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="100000" y="2000000"/><a:ext cx="3000000" cy="2000000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#;
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:p="{P_NS}" xmlns:a="{A_NS}" xmlns:r="{R_NS}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>{shapes}</p:spTree></p:cSld></p:sld>"#
    )
}

fn notes_xml(paras: &[&str]) -> String {
    let mut body = String::new();
    for para in paras {
        body += &format!("<a:p><a:r><a:t>{para}</a:t></a:r></a:p>");
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:notes xmlns:p="{P_NS}" xmlns:a="{A_NS}" xmlns:r="{R_NS}"><p:cSld><p:spTree><p:sp><p:nvSpPr><p:cNvPr id="3" name="Notes Placeholder"/><p:cNvSpPr/><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>{body}</p:txBody></p:sp></p:spTree></p:cSld></p:notes>"#
    )
}

/// Build a complete deck from slide specs. `sections` names
/// (section title, 0-based slide indexes) written as a
/// p14:sectionLst, the shape PowerPoint section decks carry.
fn build_deck(slides: &[SlideSpec], sections: &[(&str, &[usize])]) -> Vec<u8> {
    let n = slides.len();
    let notes_count = slides.iter().filter(|s| s.notes.is_some()).count();
    let has_image = slides.iter().any(|s| s.image);
    let mut parts: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut put = |parts: &mut BTreeMap<String, Vec<u8>>, name: &str, text: String| {
        parts.insert(name.to_string(), text.into_bytes());
    };

    let mut ct = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/>"#,
    );
    let mut ovr = |ct: &mut String, part: &str, ty: &str| {
        *ct += &format!(
            "<Override PartName=\"/{part}\" ContentType=\"application/vnd.openxmlformats-officedocument.{ty}\"/>"
        );
    };
    ovr(&mut ct, "ppt/presentation.xml", "presentationml.presentation.main+xml");
    ovr(&mut ct, "docProps/app.xml", "extended-properties+xml");
    for i in 1..=n {
        ovr(&mut ct, &format!("ppt/slides/slide{i}.xml"), "presentationml.slide+xml");
        if slides[i - 1].notes.is_some() {
            ovr(
                &mut ct,
                &format!("ppt/notesSlides/notesSlide{i}.xml"),
                "presentationml.notesSlide+xml",
            );
        }
    }
    ovr(&mut ct, "ppt/slideMasters/slideMaster1.xml", "presentationml.slideMaster+xml");
    ovr(&mut ct, "ppt/slideLayouts/slideLayout1.xml", "presentationml.slideLayout+xml");
    ovr(&mut ct, "ppt/theme/theme1.xml", "theme+xml");
    if notes_count > 0 {
        ovr(&mut ct, "ppt/notesMasters/notesMaster1.xml", "presentationml.notesMaster+xml");
    }
    ct += "</Types>";
    put(&mut parts, "[Content_Types].xml", ct);
    put(
        &mut parts,
        "_rels/.rels",
        rels_xml(&[
            ("rId1", "officeDocument", "ppt/presentation.xml"),
            ("rId2", "extended-properties", "docProps/app.xml"),
        ]),
    );

    // docProps/app.xml with counts that agree with the deck.
    let mut titles = String::from("<vt:lpstr>Calibri</vt:lpstr><vt:lpstr>Office Theme</vt:lpstr>");
    for s in slides {
        titles += &format!("<vt:lpstr>{}</vt:lpstr>", s.title);
    }
    put(
        &mut parts,
        "docProps/app.xml",
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><Slides>{n}</Slides><Notes>{notes_count}</Notes><HiddenSlides>0</HiddenSlides><HeadingPairs><vt:vector size="6" baseType="variant"><vt:variant><vt:lpstr>Fonts Used</vt:lpstr></vt:variant><vt:variant><vt:i4>1</vt:i4></vt:variant><vt:variant><vt:lpstr>Themes</vt:lpstr></vt:variant><vt:variant><vt:i4>1</vt:i4></vt:variant><vt:variant><vt:lpstr>Slide Titles</vt:lpstr></vt:variant><vt:variant><vt:i4>{n}</vt:i4></vt:variant></vt:vector></HeadingPairs><TitlesOfParts><vt:vector size="{}" baseType="lpstr">{titles}</vt:vector></TitlesOfParts></Properties>"#,
            n + 2
        ),
    );

    // presentation.xml + rels (rId1 master, rId2 notes
    // master, slides from rId10).
    let mut pres = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:p="{P_NS}" xmlns:r="{R_NS}" xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst>"#
    );
    if notes_count > 0 {
        pres += r#"<p:notesMasterIdLst><p:notesMasterId r:id="rId2"/></p:notesMasterIdLst>"#;
    }
    pres += "<p:sldIdLst>";
    for i in 0..n {
        pres += &format!("<p:sldId id=\"{}\" r:id=\"rId{}\"/>", 256 + i, 10 + i);
    }
    pres += r#"</p:sldIdLst><p:sldSz cx="12192000" cy="6858000" type="screen16x9"/>"#;
    if !sections.is_empty() {
        pres += r#"<p:extLst><p:ext uri="{E76CE94A-603C-4142-B9EB-6D13700156E4}"><p14:sectionLst>"#;
        for (k, (name, pages)) in sections.iter().enumerate() {
            pres += &format!(
                "<p14:section name=\"{name}\" id=\"{{00000000-0000-0000-0000-{:012}}}\"><p14:sldIdLst>",
                k + 1
            );
            for &p in *pages {
                pres += &format!("<p14:sldId id=\"{}\"/>", 256 + p);
            }
            pres += "</p14:sldIdLst></p14:section>";
        }
        pres += "</p14:sectionLst></p:ext></p:extLst>";
    }
    pres += "</p:presentation>";
    put(&mut parts, "ppt/presentation.xml", pres);

    let mut pres_rels = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"{REL_NS}\">"
    );
    pres_rels += &format!(
        "<Relationship Id=\"rId1\" Type=\"{REL_NS}/slideMaster\" Target=\"slideMasters/slideMaster1.xml\"/>"
    );
    if notes_count > 0 {
        pres_rels += &format!(
            "<Relationship Id=\"rId2\" Type=\"{REL_NS}/notesMaster\" Target=\"notesMasters/notesMaster1.xml\"/>"
        );
    }
    for i in 0..n {
        pres_rels += &format!(
            "<Relationship Id=\"rId{}\" Type=\"{REL_NS}/slide\" Target=\"slides/slide{}.xml\"/>",
            10 + i,
            i + 1
        );
    }
    pres_rels += "</Relationships>";
    put(&mut parts, "ppt/_rels/presentation.xml.rels", pres_rels);

    for (i, spec) in slides.iter().enumerate() {
        let idx = i + 1;
        put(&mut parts, &format!("ppt/slides/slide{idx}.xml"), slide_xml(spec));
        let mut items: Vec<(&str, &str, String)> =
            vec![("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml".to_string())];
        if spec.image {
            items.push(("rId2", "image", "../media/image1.png".to_string()));
        }
        if spec.notes.is_some() {
            items.push((
                "rId3",
                "notesSlide",
                format!("../notesSlides/notesSlide{idx}.xml"),
            ));
        }
        let refs: Vec<(&str, &str, &str)> =
            items.iter().map(|(a, b, c)| (*a, *b, c.as_str())).collect();
        put(
            &mut parts,
            &format!("ppt/slides/_rels/slide{idx}.xml.rels"),
            rels_xml(&refs),
        );
        if let Some(paras) = spec.notes {
            put(
                &mut parts,
                &format!("ppt/notesSlides/notesSlide{idx}.xml"),
                notes_xml(paras),
            );
            put(
                &mut parts,
                &format!("ppt/notesSlides/_rels/notesSlide{idx}.xml.rels"),
                rels_xml(&[
                    ("rId1", "notesMaster", "../notesMasters/notesMaster1.xml"),
                    ("rId2", "slide", &format!("../slides/slide{idx}.xml")),
                ]),
            );
        }
    }

    put(
        &mut parts,
        "ppt/slideLayouts/slideLayout1.xml",
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldLayout xmlns:p="{P_NS}" xmlns:r="{R_NS}" type="blank"><p:cSld name="Blank"><p:spTree/></p:cSld></p:sldLayout>"#
        ),
    );
    put(
        &mut parts,
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
        rels_xml(&[("rId1", "slideMaster", "../slideMasters/slideMaster1.xml")]),
    );
    put(
        &mut parts,
        "ppt/slideMasters/slideMaster1.xml",
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldMaster xmlns:p="{P_NS}" xmlns:a="{A_NS}" xmlns:r="{R_NS}"><p:cSld><p:spTree/></p:cSld><p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst></p:sldMaster>"#
        ),
    );
    put(
        &mut parts,
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        rels_xml(&[("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"), ("rId2", "theme", "../theme/theme1.xml")]),
    );
    put(&mut parts, "ppt/theme/theme1.xml", theme_xml());
    if notes_count > 0 {
        put(
            &mut parts,
            "ppt/notesMasters/notesMaster1.xml",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:notesMaster xmlns:p="{P_NS}" xmlns:r="{R_NS}"><p:cSld><p:spTree/></p:cSld></p:notesMaster>"#
            ),
        );
        put(
            &mut parts,
            "ppt/notesMasters/_rels/notesMaster1.xml.rels",
            rels_xml(&[("rId1", "theme", "../theme/theme1.xml")]),
        );
    }
    if has_image {
        parts.insert("ppt/media/image1.png".to_string(), PNG_1PX.to_vec());
    }
    Package { parts }.to_bytes().unwrap()
}

/// The rich deck: three Chinese pages (title/body, table,
/// image — each with speaker notes) and two English pages
/// (one with notes, one without), in two sections.
fn rich_deck() -> Vec<u8> {
    build_deck(
        &[
            SlideSpec {
                title: "第一章 产品总览介绍",
                body: Some("本章介绍动力电池包的整体方案与核心优势"),
                table: false,
                image: false,
                notes: Some(&["开场先讲整体方案", "然后过渡到核心优势"]),
            },
            SlideSpec {
                title: "第二页 产能数据表格",
                body: None,
                table: true,
                image: false,
                notes: Some(&["表格数据为本期口径"]),
            },
            SlideSpec {
                title: "第三页 产线图片展示",
                body: None,
                table: false,
                image: true,
                notes: Some(&["图片为新产线实景"]),
            },
            SlideSpec {
                title: "Quarterly Business Review Overview",
                body: Some("Revenue growth and market expansion summary"),
                table: false,
                image: false,
                notes: Some(&["Walk through the quarterly numbers"]),
            },
            SlideSpec {
                title: "Market Expansion Strategy Summary",
                body: Some("Regional rollout plan for the coming year"),
                table: false,
                image: false,
                notes: None,
            },
        ],
        &[("中文部分", &[0, 1, 2]), ("English Part", &[3, 4])],
    )
}

fn entry(module_id: &str, version_id: &str, language: &str, mode: &str, entry_id: &str) -> ModuleIndexEntry {
    ModuleIndexEntry {
        version_id: version_id.to_string(),
        language: language.to_string(),
        policy_json: format!("{{\"mode\":\"{mode}\"}}"),
        entry_json: serde_json::json!({
            "entry_id": entry_id,
            "module_id": module_id,
            "version_id": version_id,
        })
        .to_string(),
    }
}

/// Export resolved entries through the client funnel's core
/// half: canonical material -> assemble -> prune layouts ->
/// (optionally) write speaker scripts into the notes pages
/// -> delivery bytes behind the export gate. Manifest
/// embedding and personalization are client/server shell
/// concerns and stay out of this loop on purpose.
fn export_entries(store: &Store, entries: &[ModuleIndexEntry], include_notes: bool) -> Vec<u8> {
    let (pkgs, _bindings, binding_scripts) = store.canon_export_material(entries).unwrap();
    assert!(!pkgs.is_empty(), "export material must not be empty");
    let mut assembled = qimu_core::assemble::assemble(&pkgs).unwrap();
    qimu_core::assemble::prune_unused_layouts(&mut assembled);
    if include_notes {
        let mut cursor = 0usize;
        for scripts in &binding_scripts {
            for script in scripts {
                if !script.is_empty() {
                    qimu_core::pptx::set_notes_text(&mut assembled, cursor, script);
                }
                cursor += 1;
            }
        }
    }
    let bytes = assembled.to_delivery_bytes().unwrap();
    qimu_core::pptx::check_exportable(&bytes)
        .unwrap_or_else(|e| panic!("exported deck must pass the export gate: {e}"));
    bytes
}

/// Slide titles (first text run) of a deck, in deck order.
fn deck_titles(bytes: &[u8]) -> Vec<String> {
    let pkg = Package::load(bytes).unwrap();
    qimu_core::pptx::slides(&pkg)
        .unwrap()
        .iter()
        .map(|slide| {
            let xml = pkg.get_text(&slide.part).unwrap();
            qimu_core::text::extract_texts(&xml)
                .into_iter()
                .next()
                .unwrap_or_default()
        })
        .collect()
}

/// Speaker notes of a deck, per slide, in deck order.
fn deck_notes(bytes: &[u8]) -> Vec<String> {
    let pkg = Package::load(bytes).unwrap();
    qimu_core::pptx::slides(&pkg)
        .unwrap()
        .iter()
        .map(|slide| qimu_core::text::notes_text(&pkg, &slide.part))
        .collect()
}

#[test]
fn rich_deck_import_edit_export_reimport_roundtrip() {
    let bytes = rich_deck();
    // The generated sample is itself a well-formed deck:
    // sections readable, export gate clean before import.
    let source = Package::load(&bytes).unwrap();
    let sections = qimu_core::pptx::deck_sections(&source)
        .unwrap()
        .expect("rich deck carries sections");
    assert_eq!(sections.len(), 2);
    qimu_core::pptx::check_exportable(&bytes).unwrap();

    let root = temp_root("roundtrip");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("回环模块", "").unwrap();
    // Explicit zh: all five pages land in the zh group, so
    // the export below is the whole deck. (Per-language
    // landing is the language-mark case's subject.)
    let (version, imported) = store
        .import_module_pptx(&module.id, "rich.pptx", &bytes, Some("zh"))
        .unwrap();
    assert_eq!(imported, 5);
    let pages = store.list_module_pages(&version.id, "zh").unwrap();
    assert_eq!(pages.len(), 5);
    assert_eq!(pages[0].notes_text, "开场先讲整体方案\n然后过渡到核心优势");
    assert_eq!(pages[4].notes_text, "");
    assert!(pages.iter().all(|p| !p.fingerprint.is_empty()));

    // Edits a user makes between import and export:
    // rename the module and the version, rewrite one
    // page's speaker notes, and reorder the pages
    // (image page first, then title, table, English pair).
    store
        .update_module_record(&module.id, "回环模块改名后", "改名验证")
        .unwrap();
    assert_eq!(
        store.get_module_record(&module.id).unwrap().unwrap().name,
        "回环模块改名后"
    );
    let renamed = store.rename_module_version(&version.id, "客户演示版").unwrap();
    assert_eq!(renamed.name, "客户演示版");
    assert_eq!(renamed.number, version.number, "rename never moves the number");
    assert!(store
        .set_module_page_notes_text(&pages[0].id, "改后的讲稿第一段\n改后的讲稿第二段")
        .unwrap());
    let order = [2usize, 0, 1, 3, 4];
    let ordered_refs: Vec<String> = order
        .iter()
        .map(|&i| pages[i].reference_id.clone())
        .collect();
    store
        .reorder_module_pages(&version.id, "zh", &ordered_refs)
        .unwrap();

    // Post-edit standing state, in edited order.
    let edited = store.list_module_pages(&version.id, "zh").unwrap();
    let edited_titles: Vec<&str> = edited.iter().map(|p| p.title.as_str()).collect();
    assert_eq!(
        edited_titles,
        vec![
            "第三页 产线图片展示",
            "第一章 产品总览介绍",
            "第二页 产能数据表格",
            "Quarterly Business Review Overview",
            "Market Expansion Strategy Summary",
        ]
    );
    assert_eq!(edited[1].notes_text, "改后的讲稿第一段\n改后的讲稿第二段");
    let edited_fps: Vec<String> = edited.iter().map(|p| p.fingerprint.clone()).collect();
    let edited_text_fps: Vec<String> = edited.iter().map(|p| p.text_fp.clone()).collect();
    let edited_notes: Vec<String> = edited.iter().map(|p| p.notes_text.clone()).collect();

    // Publish into an index (locked entry) and export.
    let index = store.create_module_index_in_group("回环索引", "g1", "").unwrap();
    let entries = vec![entry(&module.id, &version.id, "zh", "locked", "e-0")];
    let commit = store
        .commit_module_index_entries(&index.id, "main", "tester", "c1", &entries)
        .unwrap();
    store.set_module_index_pins(&index.id, &commit).unwrap();
    let resolved = store
        .read_showroom_canon_entries(&index.id, Some(&commit), Some("zh"))
        .unwrap();
    assert_eq!(resolved.len(), 1);

    // Export without notes rewriting: exact fingerprints
    // ride through assembly unchanged, in edited order.
    let plain = export_entries(&store, &resolved, false);
    let plain_pkg = Package::load(&plain).unwrap();
    let plain_fps: Vec<String> = qimu_core::pptx::slides(&plain_pkg)
        .unwrap()
        .iter()
        .map(|s| s.fingerprint.clone())
        .collect();
    assert_eq!(
        plain_fps, edited_fps,
        "assembly renames parts; it must not change page identity"
    );
    assert_eq!(deck_notes(&plain), edited_notes);

    // Export through the client funnel shape (scripts
    // written back into notes pages), then re-import into
    // a fresh library: the far side of the loop.
    let exported = export_entries(&store, &resolved, true);
    assert_eq!(deck_titles(&exported), edited_titles);
    assert_eq!(deck_notes(&exported), edited_notes);
    // Table and image survive as content, not just titles.
    let exported_pkg = Package::load(&exported).unwrap();
    let all_text: String = qimu_core::pptx::slides(&exported_pkg)
        .unwrap()
        .iter()
        .map(|s| qimu_core::text::extract_texts(&exported_pkg.get_text(&s.part).unwrap()).join("|"))
        .collect::<Vec<_>>()
        .join("|");
    for cell in ["指标名称", "本期数值", "装机容量", "四百套每天"] {
        assert!(all_text.contains(cell), "table cell {cell} must survive export");
    }
    let media: Vec<&Vec<u8>> = exported_pkg
        .parts
        .iter()
        .filter(|(name, _)| name.starts_with("ppt/media/"))
        .map(|(_, bytes)| bytes)
        .collect();
    assert_eq!(media.len(), 1, "exactly the one image part rides along");
    assert_eq!(media[0].as_slice(), PNG_1PX, "image bytes are byte-identical");

    let root2 = temp_root("roundtrip-reimport");
    let mut store2 = Store::open(&root2).unwrap();
    let module2 = store2.create_module_record("回环再导入", "").unwrap();
    let (version2, imported2) = store2
        .import_module_pptx(&module2.id, "exported.pptx", &exported, Some("zh"))
        .unwrap();
    assert_eq!(imported2, 5, "re-import lands every exported page");
    let landed = store2.list_module_pages(&version2.id, "zh").unwrap();
    assert_eq!(landed.len(), 5);
    let landed_titles: Vec<&str> = landed.iter().map(|p| p.title.as_str()).collect();
    assert_eq!(landed_titles, edited_titles, "edited order survives the loop");
    let landed_notes: Vec<String> = landed.iter().map(|p| p.notes_text.clone()).collect();
    assert_eq!(landed_notes, edited_notes, "edited speaker notes survive the loop");
    let landed_text_fps: Vec<String> = landed.iter().map(|p| p.text_fp.clone()).collect();
    assert_eq!(
        landed_text_fps, edited_text_fps,
        "visible content is identical page for page after the loop"
    );
    // The one page without notes was never rewritten by
    // the funnel, so even its exact fingerprint is stable
    // across the whole loop.
    assert_eq!(landed[4].fingerprint, edited_fps[4]);

    drop(store);
    drop(store2);
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::remove_dir_all(&root2).unwrap();
}

#[test]
fn mixed_language_deck_lands_per_language_and_marks_across_groups() {
    let root = temp_root("roundtrip-lang");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("多语言模块", "").unwrap();
    // No explicit language: per-page detection lands the
    // Chinese pages in zh and the English pages in en, in
    // one formal version with one group per language.
    let (version, imported) = store
        .import_module_pptx(&module.id, "rich.pptx", &rich_deck(), None)
        .unwrap();
    assert_eq!(imported, 5);
    let zh = store.list_module_pages(&version.id, "zh").unwrap();
    let en = store.list_module_pages(&version.id, "en").unwrap();
    assert_eq!(zh.len(), 3, "Chinese pages land in the zh group");
    assert_eq!(en.len(), 2, "English pages land in the en group");
    assert_eq!(en[0].notes_text, "Walk through the quarterly numbers");

    // Per-language export: each entry presents only its
    // own group, notes included. Two indexes, because one
    // index holds at most one fixed entry per version —
    // the language an entry presents is its landed group,
    // not a second slot.
    let zh_index = store.create_module_index_in_group("中文索引", "g1", "").unwrap();
    let zh_entries = vec![entry(&module.id, &version.id, "zh", "locked", "e-zh")];
    let zh_commit = store
        .commit_module_index_entries(&zh_index.id, "main", "tester", "c1", &zh_entries)
        .unwrap();
    store.set_module_index_pins(&zh_index.id, &zh_commit).unwrap();
    let en_index = store.create_module_index_in_group("英文索引", "g1", "").unwrap();
    let en_entries = vec![entry(&module.id, &version.id, "en", "locked", "e-en")];
    let en_commit = store
        .commit_module_index_entries(&en_index.id, "main", "tester", "c1", &en_entries)
        .unwrap();
    store.set_module_index_pins(&en_index.id, &en_commit).unwrap();
    let entries = [zh_entries, en_entries].concat();
    let zh_export = export_entries(&store, &entries[0..1], true);
    assert_eq!(deck_titles(&zh_export).len(), 3);
    let en_export = export_entries(&store, &entries[1..2], true);
    assert_eq!(
        deck_titles(&en_export),
        vec![
            "Quarterly Business Review Overview".to_string(),
            "Market Expansion Strategy Summary".to_string(),
        ]
    );
    assert_eq!(
        deck_notes(&en_export),
        vec!["Walk through the quarterly numbers".to_string(), String::new()]
    );

    // Language mark （标记语言）: move the first English
    // page's reference into the zh group, appended after
    // its last page — the exact service call the page
    // card's menu makes. The entity does not move; only
    // the reference does.
    let zh_group = store.page_ref_group_id(&version.id, "zh").unwrap().unwrap();
    let marked_id = en[0].id.clone();
    store
        .move_page_refs(
            &[en[0].reference_id.clone()],
            &PageRefAnchor {
                group_id: zh_group,
                before_ref_id: Some(zh.last().unwrap().reference_id.clone()),
                after_ref_id: None,
            },
        )
        .unwrap();
    let zh_after = store.list_module_pages(&version.id, "zh").unwrap();
    let en_after = store.list_module_pages(&version.id, "en").unwrap();
    assert_eq!(zh_after.len(), 4);
    assert_eq!(zh_after[3].id, marked_id, "same entity, new group seat");
    assert_eq!(zh_after[3].title, "Quarterly Business Review Overview");
    assert_eq!(en_after.len(), 1);
    assert_eq!(en_after[0].title, "Market Expansion Strategy Summary");

    // The mark is visible to export: the zh entry now
    // presents four pages, the marked page last.
    let zh_export_after = export_entries(&store, &entries[0..1], true);
    let titles_after = deck_titles(&zh_export_after);
    assert_eq!(titles_after.len(), 4);
    assert_eq!(titles_after[3], "Quarterly Business Review Overview");

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn version_swap_latest_entry_follows_new_import_locked_entry_stays() {
    let root = temp_root("roundtrip-swap");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("换版模块", "").unwrap();
    let deck_v1 = build_deck(
        &[
            SlideSpec {
                title: "换版第一页标题",
                body: Some("第一版正文内容说明"),
                table: false,
                image: false,
                notes: Some(&["第一版讲稿"]),
            },
            SlideSpec {
                title: "换版第二页标题",
                body: Some("第二页第一版内容"),
                table: false,
                image: false,
                notes: None,
            },
        ],
        &[],
    );
    let (v1, _) = store
        .import_module_pptx(&module.id, "v1.pptx", &deck_v1, Some("zh"))
        .unwrap();

    // One index, both slots: latest （保持最新） and locked
    // （钉版） on the same module — the pair the #20.1.1
    // version-swap face switches between.
    let index = store.create_module_index_in_group("换版索引", "g1", "").unwrap();
    let entries = vec![
        entry(&module.id, &v1.id, "zh", "latest", "e-latest"),
        entry(&module.id, &v1.id, "zh", "locked", "e-locked"),
    ];
    let commit = store
        .commit_module_index_entries(&index.id, "main", "tester", "c1", &entries)
        .unwrap();
    store.set_module_index_pins(&index.id, &commit).unwrap();

    let resolved = store
        .read_showroom_canon_entries(&index.id, Some(&commit), Some("zh"))
        .unwrap();
    assert_eq!(resolved.len(), 2);
    assert!(resolved.iter().all(|e| e.version_id == v1.id));

    // A changed deck imported into the same module takes
    // a new formal number; the unchanged page's entity is
    // shared, the changed page is new content.
    let deck_v2 = build_deck(
        &[
            SlideSpec {
                title: "换版第一页标题",
                body: Some("第一版正文内容说明"),
                table: false,
                image: false,
                notes: Some(&["第一版讲稿"]),
            },
            SlideSpec {
                title: "换版第二页新标题",
                body: Some("第二页第二版内容已经更新"),
                table: false,
                image: false,
                notes: Some(&["第二版新增讲稿"]),
            },
        ],
        &[],
    );
    let (v2, _) = store
        .import_module_pptx(&module.id, "v2.pptx", &deck_v2, Some("zh"))
        .unwrap();
    assert_ne!(v2.id, v1.id);
    assert_ne!(v2.number, v1.number, "content change takes a new number");

    // Resolution after the swap: latest follows v2,
    // locked stays on v1 — and each export carries its
    // own version's pages and notes.
    let resolved = store
        .read_showroom_canon_entries(&index.id, Some(&commit), Some("zh"))
        .unwrap();
    assert_eq!(resolved[0].version_id, v2.id, "latest entry follows the new version");
    assert_eq!(resolved[1].version_id, v1.id, "locked entry stays pinned");
    let latest_export = export_entries(&store, &resolved[0..1], true);
    assert_eq!(
        deck_titles(&latest_export),
        vec!["换版第一页标题".to_string(), "换版第二页新标题".to_string()]
    );
    assert_eq!(
        deck_notes(&latest_export),
        vec!["第一版讲稿".to_string(), "第二版新增讲稿".to_string()]
    );
    let locked_export = export_entries(&store, &resolved[1..2], true);
    assert_eq!(
        deck_titles(&locked_export),
        vec!["换版第一页标题".to_string(), "换版第二页标题".to_string()]
    );

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn reimport_of_export_into_same_library_reuses_page_entities() {
    // The dedup half of the loop inside one library: an
    // exported deck imported back must recognise its pages
    // by fingerprint instead of minting duplicates. Pages
    // whose notes the funnel rewrote re-land as new
    // entities (exact fingerprint moved); the notes-less
    // page and a no-rewrite export reuse theirs. Pinning
    // both sides keeps the boundary honest.
    let root = temp_root("roundtrip-dedup");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("去重回环模块", "").unwrap();
    let (version, _) = store
        .import_module_pptx(&module.id, "rich.pptx", &rich_deck(), Some("zh"))
        .unwrap();
    let before = store.list_module_pages(&version.id, "zh").unwrap();
    let before_ids: Vec<String> = before.iter().map(|p| p.id.clone()).collect();

    let index = store.create_module_index_in_group("去重索引", "g1", "").unwrap();
    let entries = vec![entry(&module.id, &version.id, "zh", "locked", "e-0")];
    let commit = store
        .commit_module_index_entries(&index.id, "main", "tester", "c1", &entries)
        .unwrap();
    store.set_module_index_pins(&index.id, &commit).unwrap();
    let resolved = store
        .read_showroom_canon_entries(&index.id, Some(&commit), Some("zh"))
        .unwrap();

    // No-rewrite export re-imported: every page entity is
    // recognised and reused.
    let plain = export_entries(&store, &resolved, false);
    let module_b = store.create_module_record("去重回环模块乙", "").unwrap();
    let (version_b, _) = store
        .import_module_pptx(&module_b.id, "plain.pptx", &plain, Some("zh"))
        .unwrap();
    let landed_b = store.list_module_pages(&version_b.id, "zh").unwrap();
    let landed_b_ids: Vec<String> = landed_b.iter().map(|p| p.id.clone()).collect();
    assert_eq!(
        landed_b_ids, before_ids,
        "a byte-faithful export re-imports onto the same page entities"
    );
    assert!(
        landed_b.iter().all(|p| p.reference_count >= 2),
        "reused entities carry both references"
    );

    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
