mod common;

use common::{deck_bytes_multi, rels_xml, temp_root};
use image::{codecs::jpeg::JpegEncoder, ExtendedColorType, Rgb, RgbImage};
use qimu_core::module_model::VersionKind;
use qimu_core::pptx::Package;
use qimu_core::store::Store;
use qimu_core::store_media::{
    apply_media_derivative_plan, classify_media_image, compress_image_bytes, ExportImageQuality,
    MediaImageKind, MediaTier,
};
use sha2::{Digest, Sha256};

const INCH: i64 = 914_400;

fn jpeg(img: RgbImage) -> Vec<u8> {
    let mut data = Vec::new();
    JpegEncoder::new_with_quality(&mut data, 94)
        .encode(
            img.as_raw(),
            img.width(),
            img.height(),
            ExtendedColorType::Rgb8,
        )
        .unwrap();
    data
}

// Valid QR version 2, level M, payload https://example.org/q. The four
// surrounding white modules and JPEG encoding model a code in a slide.
const QR_MODULES: [&[u8]; 25] = [
    b"1111111011001100001111111",
    b"1000001001011100101000001",
    b"1011101010100110001011101",
    b"1011101001100111001011101",
    b"1011101000101110001011101",
    b"1000001010111110001000001",
    b"1111111010101010101111111",
    b"0000000001000011100000000",
    b"1010001100110010100100101",
    b"0101000010000101011101011",
    b"1111001110011001010011101",
    b"0000100110110010100101000",
    b"0011111110101001101100001",
    b"0111010001001011101100011",
    b"1100001000101111111001101",
    b"0001100001111010110111000",
    b"1101101011000110111110010",
    b"0000000011100100100010001",
    b"1111111011110000101010001",
    b"1000001000100101100010010",
    b"1011101000011101111110001",
    b"1011101001001000010010110",
    b"1011101011101111110111011",
    b"1000001000111011111110000",
    b"1111111010000110101001001",
];

fn qr_image(light: [u8; 3], dark: [u8; 3]) -> Vec<u8> {
    jpeg(RgbImage::from_fn(660, 660, |x, y| {
        let (x, y) = ((x / 20) as usize, (y / 20) as usize);
        if (4..29).contains(&x) && (4..29).contains(&y) && QR_MODULES[y - 4][x - 4] == b'1' {
            Rgb(dark)
        } else {
            Rgb(light)
        }
    }))
}

fn chart_image() -> Vec<u8> {
    const BAR: [u32; 10] = [143, 193, 127, 175, 221, 164, 225, 242, 273, 237];
    jpeg(RgbImage::from_fn(640, 640, |x, y| {
        if y < 76 {
            if (30..216).contains(&x) && (29..44).contains(&y) && x % 13 > 2 {
                return Rgb([239, 246, 255]); // title glyph strokes
            }
            return Rgb([34, 80, 153]);
        }
        if !(44..596).contains(&x) || !(116..501).contains(&y) {
            return Rgb([241, 244, 250]);
        }
        let column = (x - 44) / 54;
        if column < 10 && (x - 44) % 54 < 35 && y >= 482 - BAR[column as usize] && y < 482 {
            return Rgb(if column % 2 == 0 {
                [53, 109, 224]
            } else {
                [22, 158, 132]
            });
        }
        if y == 483 || x == 45 || y % 47 == 0 {
            return Rgb([183, 191, 205]); // thin axis/grid strokes
        }
        Rgb([255, 255, 255])
    }))
}

fn blueprint_image() -> Vec<u8> {
    jpeg(RgbImage::from_fn(640, 640, |x, y| {
        let dx = x as i32 - 320;
        let dy = y as i32 - 320;
        let circle = dx * dx + dy * dy;
        let fine_grid = x % 24 == 0 || y % 24 == 0;
        if ((178 * 178)..(181 * 181)).contains(&circle) || dx == -188 || dy == 188 {
            Rgb([82, 226, 202])
        } else if dx.abs() < 90 && (-2..=2).contains(&dy) {
            Rgb([232, 167, 92])
        } else if fine_grid {
            Rgb([36, 80, 123])
        } else {
            Rgb([20, 54, 97])
        }
    }))
}

#[test]
fn valid_qr_codes_and_colored_technical_graphics_survive_lossy_presets() {
    let samples = [
        ("QR", qr_image([250, 250, 250], [8, 8, 8])),
        ("colored QR", qr_image([215, 241, 220], [61, 108, 94])),
        ("dashboard screenshot", chart_image()),
        ("CAD drawing", blueprint_image()),
    ];
    for (label, input) in samples {
        assert_eq!(
            classify_media_image(&input, "jpeg"),
            MediaImageKind::GraphicOrUncertain,
            "misclassified {label}"
        );
        for tier in [MediaTier::Ppi150, MediaTier::Ppi220] {
            let output = compress_image_bytes(&input, "jpeg", INCH, INCH, tier).unwrap();
            assert!(!output.changed, "changed {label} at {tier:?}");
            assert_eq!(output.bytes, input, "rewrote {label}");
        }
    }
}

#[test]
fn qr_overlay_remains_intact_even_when_background_is_photographic() {
    let photo = |x: u32, y: u32| {
        let (x, y) = (f64::from(x), f64::from(y));
        let a = (x * 0.086 + y * 0.015).sin();
        let b = (y * 0.10 - x * 0.039).sin();
        let c = (x * 0.027 + y * 0.094).sin();
        let d = (x * 0.13 - y * 0.097).sin();
        Rgb([
            (124. + 51. * a + 33. * b + 22. * d) as u8,
            (124. + 37. * b + 38. * c + 13. * d) as u8,
            (119. + 53. * c - 29. * a + 22. * d) as u8,
        ])
    };
    let clean = jpeg(RgbImage::from_fn(660, 660, photo));
    assert_eq!(
        classify_media_image(&clean, "jpeg"),
        MediaImageKind::Photographic,
        "fixture background must be eligible without the overlaid code"
    );
    let source = jpeg(RgbImage::from_fn(660, 660, |x, y| {
        if (516..648).contains(&x) && (516..648).contains(&y) {
            let (col, row) = (((x - 516) / 4) as usize, ((y - 516) / 4) as usize);
            if (4..29).contains(&col)
                && (4..29).contains(&row)
                && QR_MODULES[row - 4][col - 4] == b'1'
            {
                Rgb([32, 40, 48])
            } else {
                Rgb([232, 244, 250])
            }
        } else {
            photo(x, y)
        }
    }));
    assert_eq!(
        classify_media_image(&source, "jpeg"),
        MediaImageKind::GraphicOrUncertain,
        "a photo background must not hide an overlaid QR code"
    );
    let result = compress_image_bytes(&source, "jpeg", INCH, INCH, MediaTier::Ppi150).unwrap();
    assert!(!result.changed);
    assert_eq!(result.bytes, source);
}

#[test]
fn risky_original_and_previous_cache_cannot_bypass_protection() {
    let root = temp_root("classifier-protect-old-cache");
    let mut store = Store::open(&root).unwrap();
    let module = store.create_module_record("test", "").unwrap();
    let draft = store
        .create_module_version(&module.id, VersionKind::Draft, None)
        .unwrap();
    let source = chart_image();
    let source_hash = format!("{:x}", Sha256::digest(&source));
    let mut pkg = Package::load(&deck_bytes_multi(&["dashboard"])).unwrap();
    const PATH: &str = "ppt/media/dashboard.jpg";
    pkg.parts.insert(PATH.into(), source.clone());
    pkg.parts.insert(
        "ppt/slides/_rels/slide1.xml.rels".into(),
        rels_xml(&[
            ("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"),
            ("rChart", "image", "../media/dashboard.jpg"),
        ])
        .into_bytes(),
    );
    let slide = pkg.parts.get_mut("ppt/slides/slide1.xml").unwrap();
    *slide = String::from_utf8(std::mem::take(slide))
        .unwrap()
        .replace(
            "</p:spTree>",
            r#"<p:pic xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
        <p:blipFill><a:blip r:embed="rChart"/></p:blipFill>
        <p:spPr><a:xfrm><a:ext cx="914400" cy="914400"/></a:xfrm></p:spPr>
        </p:pic></p:spTree>"#,
        )
        .into_bytes();
    let bytes = pkg.to_bytes().unwrap();
    let page = store
        .append_module_page_content(&draft.id, "zh", &bytes, "fp", "", "")
        .unwrap();

    let smaller = jpeg(image::imageops::resize(
        &image::load_from_memory(&source).unwrap().into_rgb8(),
        100,
        100,
        image::imageops::FilterType::Triangle,
    ));
    assert!(smaller.len() < source.len());
    let smaller_hash = store.file_put(&smaller).unwrap();
    {
        let conn = rusqlite::Connection::open(root.join("qimu.db")).unwrap();
        conn.execute(
            "INSERT INTO media_derivatives
             (orig_hash,tier,derived_hash,format,quality,orig_bytes,derived_bytes,width,height,created_ms)
             VALUES (?1,'150',?2,'jpeg',80,?3,?4,100,100,1)",
            rusqlite::params![source_hash, smaller_hash, source.len() as i64, smaller.len() as i64],
        )
        .unwrap();
    }
    let plan = store
        .media_derivative_plan(std::slice::from_ref(&pkg), ExportImageQuality::Ppi150)
        .unwrap();
    assert_eq!(apply_media_derivative_plan(&mut pkg, &plan), 0);
    assert_eq!(pkg.parts[PATH], source);
    match store.compress_media_derivative(&source_hash, "150") {
        Ok(None) => {}
        result => panic!("protected screenshot should be skipped, got {result:?}"),
    }
    let impact = store.media_permanent_impact(&source_hash, "150").unwrap();
    assert!(!impact.eligible);
    assert!(!impact.rejections.is_empty());
    let result = store
        .compress_media_original(&source_hash, "150", "test")
        .unwrap();
    assert_eq!(result.pages_migrated, 0);
    assert!(!result.changed, "noop must be distinguishable");
    assert!(result.noop_reason.is_some());
    assert_eq!(
        store.get_module_page_content(&page.id).unwrap().unwrap(),
        bytes
    );
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn manual_force_bypasses_classification_but_not_format() {
    use qimu_core::store_media::{
        classify_media_image_detailed, compress_image_bytes_with_options,
        MediaCompressOptions, MediaImageRejectReason,
    };
    let chart = chart_image();
    assert_eq!(
        classify_media_image_detailed(&chart, "jpeg").kind,
        MediaImageKind::GraphicOrUncertain
    );
    let automatic = compress_image_bytes(&chart, "jpeg", INCH, INCH, MediaTier::Ppi150).unwrap();
    assert!(!automatic.changed);
    let forced = compress_image_bytes_with_options(
        &chart,
        "jpeg",
        INCH,
        INCH,
        MediaTier::Ppi150,
        MediaCompressOptions::MANUAL_FORCE,
    )
    .unwrap();
    assert!(forced.changed);
    assert_eq!(forced.format, "jpeg");
    assert_ne!(
        classify_media_image_detailed(&chart, "jpeg").reason,
        MediaImageRejectReason::Photographic
    );
}
