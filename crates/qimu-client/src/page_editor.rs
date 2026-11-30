use super::*;
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub(super) const SHAPE_PRESETS: &[(&str, &str)] = &[
    ("rect", "矩形"),
    ("roundRect", "圆角矩形"),
    ("ellipse", "椭圆"),
    ("triangle", "三角形"),
    ("diamond", "菱形"),
    ("hexagon", "六边形"),
    ("rightArrow", "右箭头"),
];

pub(super) fn read_elements(elements: &[Value]) -> Vec<ElWork> {
    fn visit(values: &[Value], parents: &[usize], out: &mut Vec<ElWork>) {
        for (index, value) in values.iter().enumerate() {
            let mut path = parents.to_vec();
            path.push(index);
            let mut el = elwork_from_json(value);
            el.path = path.clone();
            out.push(el);
            if let Some(children) = value["children"].as_array() {
                visit(children, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    visit(elements, &[], &mut out);
    out
}

#[derive(Clone, Copy)]
pub(super) enum AlignElements {
    Left,
    Horizontal,
    Right,
    Top,
    Vertical,
    Bottom,
}

pub(super) const ALIGNMENTS: &[(AlignElements, &str)] = &[
    (AlignElements::Left, "左对齐"),
    (AlignElements::Horizontal, "水平居中"),
    (AlignElements::Right, "右对齐"),
    (AlignElements::Top, "顶对齐"),
    (AlignElements::Vertical, "垂直居中"),
    (AlignElements::Bottom, "底对齐"),
];

impl PageEditState {
    pub(super) fn select_element(&mut self, index: Option<usize>, extend: bool) {
        if !extend || index.is_none() {
            self.selection.clear();
        }
        if let Some(index) = index {
            if extend && self.selection.contains(&index) {
                self.selection.remove(&index);
            } else {
                self.selection.insert(index);
            }
        }
        self.sel = index
            .filter(|index| self.selection.contains(index))
            .or_else(|| self.selection.iter().next_back().copied());
    }

    pub(super) fn added_pages(&self) -> usize {
        self.page_count - self.original_page_count
    }

    pub(super) fn add_page(&mut self) {
        self.push_undo();
        self.page = self.page_count;
        self.page_count += 1;
        self.work.insert(self.page, Vec::new());
        self.elems.insert(self.page, Vec::new());
        self.scripts.push(String::new());
        self.select_element(None, false);
    }

    pub(super) fn add_element(&mut self, kind: &str, picture: Option<(String, Vec<u8>)>) {
        self.push_undo();
        let page = self.elems.entry(self.page).or_default();
        let root_index = page.iter().filter(|el| el.path.len() == 1).count();
        let preset = match kind {
            "shape" | "text" => Some("rect".into()),
            "line" => Some("line".into()),
            _ => None,
        };
        let paras = if kind == "text" {
            vec![ParaWork {
                runs: vec![RunWork {
                    text: tr("新文本").into(),
                    ..RunWork::default()
                }],
            }]
        } else {
            Vec::new()
        };
        let position = 0.10 + (root_index % 5) as f32 * 0.04;
        page.push(ElWork {
            path: vec![root_index],
            kind: kind.into(),
            name: el_kind_label(kind).into(),
            x: (self.slide_cx as f32 * position) as i64,
            y: (self.slide_cy as f32 * position) as i64,
            cx: self.slide_cx / 4,
            cy: if matches!(kind, "line" | "text") {
                self.slide_cy / 12
            } else {
                self.slide_cy / 4
            },
            has_xfrm: true,
            preset,
            line_color: (kind == "line").then(|| "333333".into()),
            group_view: None,
            rot: 0,
            flip_h: false,
            flip_v: false,
            media: None,
            paras,
            new_image: picture,
        });
        let index = page.len() - 1;
        self.select_element(Some(index), false);
    }

    pub(super) fn can_align(&self) -> bool {
        let Some(elements) = self.elems.get(&self.page) else {
            return false;
        };
        let Some(first) = self
            .selection
            .iter()
            .next()
            .and_then(|index| elements.get(*index))
        else {
            return false;
        };
        self.selection.len() >= 2
            && self.selection.iter().all(|index| {
                elements
                    .get(*index)
                    .is_some_and(|el| el.has_xfrm && el.parents() == first.parents())
            })
    }

    pub(super) fn align(&mut self, direction: AlignElements) {
        if !self.can_align() {
            return;
        }
        self.push_undo();
        let elements = self.elems.get_mut(&self.page).unwrap();
        let mut min_x = i64::MAX;
        let mut min_y = i64::MAX;
        let mut max_x = i64::MIN;
        let mut max_y = i64::MIN;
        for &index in &self.selection {
            let el = &elements[index];
            min_x = min_x.min(el.x);
            min_y = min_y.min(el.y);
            max_x = max_x.max(el.x + el.cx);
            max_y = max_y.max(el.y + el.cy);
        }
        for &index in &self.selection {
            let el = &mut elements[index];
            match direction {
                AlignElements::Left => el.x = min_x,
                AlignElements::Horizontal => el.x = (min_x + max_x - el.cx) / 2,
                AlignElements::Right => el.x = max_x - el.cx,
                AlignElements::Top => el.y = min_y,
                AlignElements::Vertical => el.y = (min_y + max_y - el.cy) / 2,
                AlignElements::Bottom => el.y = max_y - el.cy,
            }
        }
    }
}

impl ElWork {
    pub(super) fn parents(&self) -> &[usize] {
        &self.path[..self.path.len().saturating_sub(1)]
    }

    /// The exact element insertion precedes all its subsequent edits on the wire.
    pub(super) fn seed_insert(&self, page: usize, out: &mut Vec<Value>) -> Self {
        let mut base = self.clone();
        let text = self
            .paras
            .first()
            .and_then(|para| para.runs.first())
            .map(|run| run.text.clone())
            .unwrap_or_default();
        let mut op = json!({
            "kind": "add_element", "page": page, "el": self.path.last(),
            "element_kind": self.kind, "preset": self.preset, "text": text,
            "x": self.x, "y": self.y, "cx": self.cx, "cy": self.cy,
        });
        if let Some((ext, bytes)) = &self.new_image {
            op["ext"] = json!(ext);
            op["data_base64"] = json!(b64e(bytes));
        }
        out.push(op);
        if self.kind == "text" {
            base.paras = vec![ParaWork {
                runs: vec![RunWork {
                    text,
                    ..RunWork::default()
                }],
            }];
        }
        if self.kind == "line" {
            base.line_color = Some("333333".into());
        }
        base
    }
}

pub(super) fn pick_editor_picture() -> Option<(String, Vec<u8>)> {
    let path = rfd::FileDialog::new()
        .add_filter("图片", &["png", "jpg", "jpeg", "gif", "bmp"])
        .pick_file()?;
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some((ext, std::fs::read(path).ok()?))
}

#[derive(Clone, Copy)]
pub(super) struct StageTransform {
    pub origin: egui::Pos2,
    pub x_axis: egui::Vec2,
    pub y_axis: egui::Vec2,
}

impl StageTransform {
    fn vector(self, vector: egui::Vec2) -> egui::Vec2 {
        self.x_axis * vector.x + self.y_axis * vector.y
    }

    fn point(self, x: f32, y: f32) -> egui::Pos2 {
        self.origin + self.vector(egui::vec2(x, y))
    }

    pub(super) fn project(self, el: &ElWork) -> egui::Rect {
        let origin = egui::vec2(el.x as f32, el.y as f32);
        let size = egui::vec2(el.cx as f32, el.cy as f32);
        let rotation = egui::emath::Rot2::from_angle((el.rot as f32 / 60_000.0).to_radians());
        let mid = origin + size * 0.5;
        let points = [
            egui::Vec2::ZERO,
            egui::vec2(size.x, 0.0),
            size,
            egui::vec2(0.0, size.y),
        ]
        .map(|corner| {
            let p = mid + rotation * (corner - size * 0.5);
            self.point(p.x, p.y)
        });
        let mut area = egui::Rect::NOTHING;
        for point in points {
            area.extend_with(point);
        }
        if area.width() < 4.0 {
            area = area.expand2(egui::vec2(2.0, 0.0));
        }
        if area.height() < 4.0 {
            area = area.expand2(egui::vec2(0.0, 2.0));
        }
        area
    }

    pub(super) fn world_delta(self, point_delta: egui::Vec2) -> egui::Vec2 {
        let det = self.x_axis.x * self.y_axis.y - self.x_axis.y * self.y_axis.x;
        if det.abs() <= f32::EPSILON * f32::EPSILON {
            return egui::Vec2::ZERO;
        }
        egui::vec2(
            (point_delta.x * self.y_axis.y - point_delta.y * self.y_axis.x) / det,
            (self.x_axis.x * point_delta.y - self.x_axis.y * point_delta.x) / det,
        )
    }

    fn group(self, el: &ElWork) -> Self {
        let Some([x, y, cx, cy]) = el.group_view.filter(|rect| rect[2] > 0 && rect[3] > 0) else {
            return self;
        };
        let rotation = egui::emath::Rot2::from_angle((el.rot as f32 / 60_000.0).to_radians());
        let sx = el.cx as f32 / cx as f32 * if el.flip_h { -1.0 } else { 1.0 };
        let sy = el.cy as f32 / cy as f32 * if el.flip_v { -1.0 } else { 1.0 };
        let x_axis = self.vector(rotation * egui::vec2(sx, 0.0));
        let y_axis = self.vector(rotation * egui::vec2(0.0, sy));
        let center = self.point(
            el.x as f32 + el.cx as f32 / 2.0,
            el.y as f32 + el.cy as f32 / 2.0,
        );
        Self {
            origin: center
                - x_axis * (x as f32 + cx as f32 * 0.5)
                - y_axis * (y as f32 + cy as f32 * 0.5),
            x_axis,
            y_axis,
        }
    }
}

pub(super) fn stage_transforms(elements: &[ElWork], root: StageTransform) -> Vec<StageTransform> {
    let mut groups = BTreeMap::new();
    elements
        .iter()
        .map(|el| {
            let parent = groups.get(el.parents()).copied().unwrap_or(root);
            if el.kind == "group" {
                groups.insert(el.path.as_slice(), parent.group(el));
            }
            parent
        })
        .collect()
}

type PreviewResult = Result<egui::ColorImage, String>;

#[derive(Default)]
pub(super) struct EditStagePreview {
    desired: (usize, u64),
    revision: u64,
    ready_at: Option<Instant>,
    request: Option<PreviewRequest>,
    rendered: Option<(usize, egui::TextureHandle)>,
    error: Option<String>,
    extra_pages: usize,
    page_elements: Vec<ElWork>,
}

struct PreviewRequest {
    key: (usize, u64),
    receiver: mpsc::Receiver<PreviewResult>,
}

impl App {
    pub(super) fn update_page_edit_preview(&self, ctx: &egui::Context, pe: &mut PageEditState) {
        let now = Instant::now();
        let page = pe.page;
        let elements = pe.elems.get(&page).map(Vec::as_slice).unwrap_or(&[]);
        let base = pe.elems_base.get(&page).map(Vec::as_slice).unwrap_or(&[]);
        let dirty =
            pe.elems.contains_key(&page) && (page >= pe.original_page_count || elements != base);
        let added = pe.added_pages();
        let preview = &mut pe.preview;
        if preview.desired.0 != page
            || preview.page_elements != elements
            || preview.extra_pages != added
        {
            preview.revision = preview.revision.wrapping_add(1);
            preview.desired = (page, preview.revision);
            preview.page_elements = elements.to_vec();
            preview.extra_pages = added;
            preview.ready_at = dirty.then_some(now + Duration::from_millis(240));
            preview.error = None;
        }
        if !dirty {
            preview.rendered = None;
            preview.ready_at = None;
        }
        if let Some(request) = &preview.request {
            if let Ok(result) = request.receiver.try_recv() {
                if request.key == preview.desired && dirty {
                    match result {
                        Ok(image) => {
                            preview.rendered = Some((
                                page,
                                ctx.load_texture(
                                    "page-editor-stage",
                                    image,
                                    egui::TextureOptions::LINEAR,
                                ),
                            ));
                            preview.error = None;
                        }
                        Err(error) => preview.error = Some(error),
                    }
                }
                preview.request = None;
            }
        }
        if preview.request.is_some() {
            return;
        }
        let Some(ready_at) = preview.ready_at else {
            return;
        };
        if now < ready_at {
            ctx.request_repaint_after(ready_at - now);
            return;
        }
        let key = preview.desired;
        preview.ready_at = None;
        let request =
            json!({ "preview_page": page, "added_pages": added, "ops": pe.page_ops(Some(page)) });
        let server = self.server.clone();
        let token = self.token.clone();
        let path = format!("/v1/versions/{}/edit-pages", pe.version_id);
        let (tx, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        // Transplant T0: with the local library open, the stage
        // preview is produced in-process (preview_png_in_process:
        // the same core ops application the server performs, then
        // local_render at scale 1 / edit mode). Any case it does not
        // cover — no local library, version not local, a local
        // pipeline failure — falls back to the server request below.
        let local = self.local.clone();
        let version_id = pe.version_id.clone();
        std::thread::spawn(move || {
            let result = local
                .as_deref()
                .and_then(|store| {
                    preview_png_in_process(store, &version_id, page, added, &request["ops"])
                })
                .map_or_else(
                    || {
                        raw_call(
                            &server,
                            token.as_deref(),
                            "POST",
                            &path,
                            Some(request),
                            false,
                        )
                        .and_then(|response| b64d(&s(&response, "data_base64")))
                    },
                    Ok,
                )
            .and_then(|bytes| {
                let image = image::load_from_memory(&bytes)
                    .map_err(|error| error.to_string())?
                    .into_rgba8();
                Ok(egui::ColorImage::from_rgba_unmultiplied(
                    [image.width() as usize, image.height() as usize],
                    image.as_raw(),
                ))
            });
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        pe.preview.request = Some(PreviewRequest { key, receiver });
    }
}

impl EditStagePreview {
    pub(super) fn texture(&self, page: usize) -> Option<egui::TextureHandle> {
        self.rendered
            .as_ref()
            .filter(|(index, _)| *index == page)
            .map(|(_, texture)| texture.clone())
    }

    pub(super) fn status(&self, ui: &mut egui::Ui) {
        if let Some(error) = &self.error {
            ui.label(
                egui::RichText::new(format!("{} · {error}", tr("舞台预览失败")))
                    .color(palette_color(BADGE_BAD_FG)),
            );
        } else if self.ready_at.is_some() || self.request.is_some() {
            ui.label(egui::RichText::new(tr("正在更新舞台…")).weak());
        }
    }
}

/// Sniff an image format from magic bytes (None = unrecognized).
/// Mirrors the server's helper of the same name (edit-pages).
fn sniff_image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF8") {
        Some("gif")
    } else if bytes.starts_with(b"BM") {
        Some("bmp")
    } else {
        None
    }
}

/// Convert the wire ops of one edit-pages request (the JSON shape
/// `PageEditState::page_ops` emits) into core `SlideOp`s grouped by
/// page — a line-for-line mirror of the conversion the server
/// performs in its edit-pages handler, so the in-process preview
/// applies exactly the operations the server would.
pub(super) fn slide_ops_from_json(
    ops: &[Value],
) -> Result<std::collections::BTreeMap<usize, Vec<qimu_core::pptx::SlideOp>>, String> {
    use qimu_core::pptx::SlideOp;
    if ops.len() > 20_000 {
        return Err("编辑操作过多".into());
    }
    let str_of = |op: &Value, key: &str| -> Option<String> {
        op.get(key).and_then(|v| v.as_str()).map(str::to_string)
    };
    let usize_of = |op: &Value, key: &str| -> Option<usize> {
        op.get(key).and_then(|v| v.as_u64()).map(|n| n as usize)
    };
    let i64_of = |op: &Value, key: &str| -> Option<i64> { op.get(key).and_then(|v| v.as_i64()) };
    // Picture payloads are decoded and sniffed up front, exactly
    // like the server: op index -> (bytes, ext).
    let mut pic_bytes: std::collections::HashMap<usize, (Vec<u8>, String)> =
        std::collections::HashMap::new();
    for (i, op) in ops.iter().enumerate() {
        let kind = str_of(op, "kind").unwrap_or_default();
        let needs_picture = kind == "replace_pic"
            || (kind == "add_element" && str_of(op, "element_kind").as_deref() == Some("picture"));
        if !needs_picture {
            continue;
        }
        let b64 = str_of(op, "data_base64").ok_or("替换图片缺少图片数据")?;
        let bytes = b64d(&b64)?;
        let sniffed = sniff_image_ext(&bytes).ok_or("只支持 PNG / JPEG / GIF / BMP 图片")?;
        let ext = match str_of(op, "ext").map(|e| e.to_ascii_lowercase()) {
            Some(e) if e == sniffed || (e == "jpeg" && sniffed == "jpg") => {
                sniffed.to_string()
            }
            Some(_) => return Err("图片扩展名与实际格式不一致".into()),
            None => sniffed.to_string(),
        };
        pic_bytes.insert(i, (bytes, ext));
    }
    let mut ops_by_page: std::collections::BTreeMap<usize, Vec<SlideOp>> =
        std::collections::BTreeMap::new();
    for (i, op) in ops.iter().enumerate() {
        let kind = str_of(op, "kind").unwrap_or_default();
        let el = usize_of(op, "el").unwrap_or(0);
        let para = usize_of(op, "para");
        let sop = match kind.as_str() {
            "set_text" => SlideOp::SetText {
                el,
                para: para.unwrap_or(0),
                run: usize_of(op, "run").unwrap_or(0),
                text: str_of(op, "text").unwrap_or_default(),
            },
            "set_style" => SlideOp::SetStyle {
                el,
                para: para.unwrap_or(0),
                run: usize_of(op, "run").unwrap_or(0),
                sz: op.get("sz").and_then(|v| v.as_f64()).map(|f| f as f32),
                b: op.get("b").and_then(|v| v.as_bool()),
                color: str_of(op, "color"),
            },
            "add_para" => SlideOp::AddPara {
                el,
                after: para,
                text: str_of(op, "text").unwrap_or_default(),
            },
            "del_para" => SlideOp::DeletePara {
                el,
                para: para.unwrap_or(0),
            },
            "add_run" => SlideOp::AddRun {
                el,
                para: para.unwrap_or(0),
                text: str_of(op, "text").unwrap_or_default(),
            },
            "del_run" => SlideOp::DeleteRun {
                el,
                para: para.unwrap_or(0),
                run: usize_of(op, "run").unwrap_or(0),
            },
            "move" => SlideOp::Move {
                el,
                x: i64_of(op, "x").unwrap_or(0),
                y: i64_of(op, "y").unwrap_or(0),
            },
            "resize" => SlideOp::Resize {
                el,
                cx: i64_of(op, "cx").unwrap_or(0),
                cy: i64_of(op, "cy").unwrap_or(0),
            },
            "reset_style" => SlideOp::ResetStyle {
                el,
                para: para.unwrap_or(0),
                run: usize_of(op, "run").unwrap_or(0),
            },
            "line_color" => SlideOp::LineColor {
                el,
                color: str_of(op, "color").ok_or("缺少线条颜色")?,
            },
            "preset" => {
                let preset = str_of(op, "preset")
                    .filter(|p| qimu_core::pptx::editor_preset_allowed(p))
                    .ok_or("未知的形状预设")?;
                SlideOp::Preset { el, preset }
            }
            "add_element" => SlideOp::AddElement(qimu_core::pptx::NewSlideElement {
                kind: str_of(op, "element_kind").ok_or("缺少元素类型")?,
                preset: str_of(op, "preset"),
                text: str_of(op, "text").unwrap_or_default(),
                x: i64_of(op, "x").unwrap_or(0),
                y: i64_of(op, "y").unwrap_or(0),
                cx: i64_of(op, "cx").unwrap_or(0),
                cy: i64_of(op, "cy").unwrap_or(0),
                picture: pic_bytes.remove(&i),
            }),
            "replace_pic" => {
                let (bytes, ext) = pic_bytes
                    .get(&i)
                    .ok_or("替换图片数据丢失")?
                    .clone();
                SlideOp::ReplacePic { el, bytes, ext }
            }
            other => return Err(format!("未知编辑操作 {other}")),
        };
        let parents: Vec<usize> = op
            .get("parents")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_u64().map(|n| n as usize))
                    .collect()
            })
            .unwrap_or_default();
        if parents.len() > 32 {
            return Err("组合层级过深".into());
        }
        let sop = if parents.is_empty() {
            sop
        } else {
            SlideOp::InGroup {
                parents,
                op: Box::new(sop),
            }
        };
        ops_by_page
            .entry(usize_of(op, "page").unwrap_or(0))
            .or_default()
            .push(sop);
    }
    Ok(ops_by_page)
}

/// In-process stage preview (transplant T0): replay the server
/// edit-pages preview pipeline against the local library — load the
/// version's fragment, append the added pages, apply the request's
/// v2 ops with qimu-core, then render the page via local_render.
/// Returns None when the version is not in the local library or any
/// step fails; the caller then falls back to the server request.
fn preview_png_in_process(
    local: &crate::local_store::LocalStore,
    version_id: &str,
    page: usize,
    added_pages: usize,
    ops: &Value,
) -> Option<Vec<u8>> {
    let frag = local.version_fragment(version_id)?;
    let mut pkg = qimu_core::pptx::Package::load(&frag).ok()?;
    qimu_core::pptx::append_blank_slides(&mut pkg, added_pages).ok()?;
    let ops_by_page = slide_ops_from_json(ops.as_array()?).ok()?;
    for (p, list) in &ops_by_page {
        qimu_core::pptx::apply_slide_ops(&mut pkg, *p, list).ok()?;
    }
    if page >= qimu_core::pptx::slides(&pkg).ok()?.len() {
        return None;
    }
    let bytes = pkg.to_bytes().ok()?;
    crate::local_render::render_edit_preview(&bytes, page).ok()
}


/// Working copy of one text run in the v2 element editor (mirrors
/// core's ElRun; style fields are `None` when the run inherits).
#[derive(Clone, Default, PartialEq)]
pub(super) struct RunWork {
    pub(super) reset_style: bool,
    pub(super) text: String,
    pub(super) sz: Option<f32>,
    pub(super) b: Option<bool>,
    pub(super) color: Option<String>,
}

#[derive(Clone, PartialEq)]
pub(super) struct ParaWork {
    pub(super) runs: Vec<RunWork>,
}

/// Working copy of one slide element (mirrors core's SlideElement;
/// geometry in EMU). `new_image` is a pending picture replacement —
/// (extension, bytes) picked by the user, uploaded at save time and
/// stored through the server's content-addressed file layer.
#[derive(Clone, PartialEq)]
pub(super) struct ElWork {
    pub(super) path: Vec<usize>,
    pub(super) preset: Option<String>,
    pub(super) line_color: Option<String>,
    pub(super) group_view: Option<[i64; 4]>,
    pub(super) rot: i64,
    pub(super) flip_h: bool,
    pub(super) flip_v: bool,
    pub(super) kind: String,
    pub(super) name: String,
    pub(super) x: i64,
    pub(super) y: i64,
    pub(super) cx: i64,
    pub(super) cy: i64,
    pub(super) has_xfrm: bool,
    pub(super) media: Option<String>,
    pub(super) paras: Vec<ParaWork>,
    pub(super) new_image: Option<(String, Vec<u8>)>,
}

/// An in-progress stage drag (move or resize), anchored at the
/// pointer position and the element geometry when the drag started,
/// so per-frame updates never accumulate drift.
#[derive(Clone, Copy)]
pub(super) struct ElDrag {
    pub(super) el: usize,
    pub(super) resize: bool,
    pub(super) start_pos: egui::Pos2,
    pub(super) transform: StageTransform,
    pub(super) x: i64,
    pub(super) y: i64,
    pub(super) cx: i64,
    pub(super) cy: i64,
}

pub(super) fn el_kind_label(kind: &str) -> &str {
    match kind {
        "text" => tr("文本"),
        "shape" => tr("形状"),
        "picture" => tr("图片"),
        "line" => tr("线条"),
        "graphic" => tr("图表"),
        "group" => tr("组合"),
        _ => tr("元素"),
    }
}

/// One undoable editor state: the flat run lists (v1 path), the
/// element working copies (v2 path) and the speaker notes. Undo/redo
/// are session-level: they never touch the published version, only
/// this overlay's working state.
#[derive(Clone, PartialEq)]
pub(super) struct EditSnapshot {
    pub(super) page_count: usize,
    pub(super) work: std::collections::HashMap<usize, Vec<String>>,
    pub(super) elems: std::collections::HashMap<usize, Vec<ElWork>>,
    pub(super) scripts: Vec<String>,
}

pub(super) fn elwork_from_json(v: &Value) -> ElWork {
    let paras = v
        .get("paras")
        .and_then(|x| x.as_array())
        .map(|ps| {
            ps.iter()
                .map(|p| ParaWork {
                    runs: p
                        .get("runs")
                        .and_then(|x| x.as_array())
                        .map(|rs| {
                            rs.iter()
                                .map(|r| {
                                    let st = r.get("style").cloned().unwrap_or(json!({}));
                                    RunWork {
                                        reset_style: false,
                                        text: s(r, "text"),
                                        sz: st.get("sz").and_then(|x| x.as_f64()).map(|f| f as f32),
                                        b: st.get("b").and_then(|x| x.as_bool()),
                                        color: st
                                            .get("color")
                                            .and_then(|x| x.as_str())
                                            .map(str::to_string),
                                    }
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    let group_view = v["group_view"].as_array().and_then(|numbers| {
        let coords: Vec<_> = numbers.iter().filter_map(Value::as_i64).collect();
        coords.try_into().ok()
    });
    ElWork {
        path: Vec::new(),
        preset: v["geom"].as_str().map(str::to_owned),
        line_color: v["line_color"].as_str().map(str::to_owned),
        group_view,
        rot: i(v, "rot"),
        flip_h: v["flip_h"] == true,
        flip_v: v["flip_v"] == true,
        kind: s(v, "kind"),
        name: s(v, "name"),
        x: i(v, "x") as i64,
        y: i(v, "y") as i64,
        cx: i(v, "cx") as i64,
        cy: i(v, "cy") as i64,
        has_xfrm: v.get("has_xfrm").and_then(|x| x.as_bool()).unwrap_or(false),
        media: v.get("media").and_then(|x| x.as_str()).map(str::to_string),
        paras,
        new_image: None,
    }
}

pub(super) fn emu_mm(v: i64) -> f32 {
    v as f32 / 36000.0
}

pub(super) fn mm_emu(v: f32) -> i64 {
    (v * 36000.0).round() as i64
}

pub(super) fn hex_color32(hex: &str) -> egui::Color32 {
    let p = |a: usize| {
        hex.get(a..a + 2)
            .and_then(|h| u8::from_str_radix(h, 16).ok())
            .unwrap_or(0)
    };
    egui::Color32::from_rgb(p(0), p(2), p(4))
}

pub(super) fn color32_hex(c: egui::Color32) -> String {
    format!("{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

/// Send changed direct formatting. Reset removes the three editable overrides.
pub(super) fn push_style_op(
    out: &mut Vec<Value>,
    page: usize,
    el: usize,
    para: usize,
    run: usize,
    wr: &RunWork,
    br: &RunWork,
) {
    if wr.reset_style && !br.reset_style {
        out.push(json!({"kind": "reset_style", "page": page, "el": el, "para": para, "run": run}));
        push_full_style_op(out, page, el, para, run, wr);
        return;
    }
    let mut op = json!({"kind": "set_style", "page": page, "el": el, "para": para, "run": run});
    let mut any = false;
    if wr.sz != br.sz {
        if let Some(v) = wr.sz {
            op["sz"] = json!(v);
            any = true;
        }
    }
    if wr.b != br.b {
        if let Some(v) = wr.b {
            op["b"] = json!(v);
            any = true;
        }
    }
    if wr.color != br.color {
        if let Some(v) = &wr.color {
            op["color"] = json!(v);
            any = true;
        }
    }
    if any {
        out.push(op);
    }
}

/// Full-style op for a run created during this session (no base run
/// to diff against): every set field is shipped.
pub(super) fn push_full_style_op(
    out: &mut Vec<Value>,
    page: usize,
    el: usize,
    para: usize,
    run: usize,
    wr: &RunWork,
) {
    let mut op = json!({"kind": "set_style", "page": page, "el": el, "para": para, "run": run});
    let mut any = false;
    if let Some(v) = wr.sz {
        op["sz"] = json!(v);
        any = true;
    }
    if let Some(v) = wr.b {
        op["b"] = json!(v);
        any = true;
    }
    if let Some(v) = &wr.color {
        op["color"] = json!(v);
        any = true;
    }
    if any {
        out.push(op);
    }
}

/// Page-level visual editor state: v1 flat run lists (`base` /
/// `work`) plus the v2 element working copies (`elems`).
pub(super) struct PageEditState {
    pub(super) version_id: String,
    // The block the edited version belongs to (sdBlockPublish's
    // publish half searches indexes by it). Filled at both
    // construction points, which all have the unit in hand.
    pub(super) unit_id: String,
    pub(super) unit_name: String,
    pub(super) semver: String,
    pub(super) page_count: usize,
    pub(super) original_page_count: usize,
    pub(super) page: usize,
    pub(super) base: std::collections::HashMap<usize, Vec<String>>,
    pub(super) work: std::collections::HashMap<usize, Vec<String>>,
    pub(super) scripts: Vec<String>,
    pub(super) scripts_base: Vec<String>,
    pub(super) bump: usize, // 0 major | 1 minor | 2 patch — the publish dialog's rule
    pub(super) note: String,
    // v2 element editing (2026-11-23 completion): per-page element
    // working copies loaded from the page-text endpoint's element
    // model. Pages present in `elems` save through the op list;
    // pages absent from it keep the v1 flat-run path.
    pub(super) elems: std::collections::HashMap<usize, Vec<ElWork>>,
    pub(super) elems_base: std::collections::HashMap<usize, Vec<ElWork>>,
    pub(super) slide_cx: i64,
    pub(super) slide_cy: i64,
    pub(super) sel: Option<usize>,
    pub(super) selection: std::collections::BTreeSet<usize>,
    pub(super) preview: EditStagePreview,
    pub(super) drag: Option<ElDrag>,
    pub(super) undo: Vec<EditSnapshot>,
    pub(super) redo: Vec<EditSnapshot>,
}

impl PageEditState {
    pub(super) fn dirty(&self) -> bool {
        if self.added_pages() > 0 || self.scripts != self.scripts_base {
            return true;
        }
        if self
            .elems
            .iter()
            .any(|(page, list)| self.elems_base.get(page) != Some(list))
        {
            return true;
        }
        self.work
            .iter()
            .any(|(p, runs)| self.base.get(p).map(|b| b != runs).unwrap_or(false))
    }
    /// The flat edit list for the save call: (page, run, new text)
    /// for every run whose working copy differs from the baseline.
    pub(super) fn edits(&self) -> Vec<(usize, usize, String)> {
        let mut out = Vec::new();
        let mut pages: Vec<usize> = self.work.keys().cloned().collect();
        pages.sort();
        for p in pages {
            let (Some(w), Some(b)) = (self.work.get(&p), self.base.get(&p)) else {
                continue;
            };
            for (r, text) in w.iter().enumerate() {
                if b.get(r) != Some(text) {
                    out.push((p, r, text.clone()));
                }
            }
        }
        out
    }
    /// Legacy flat edits restricted to pages that have no element
    /// model (v2 pages save exclusively through `ops()`, so a text
    /// change is never applied twice).
    pub(super) fn legacy_edits(&self) -> Vec<(usize, usize, String)> {
        self.edits()
            .into_iter()
            .filter(|(p, _, _)| !self.elems.contains_key(p))
            .collect()
    }
    pub(super) fn snapshot(&self) -> EditSnapshot {
        EditSnapshot {
            page_count: self.page_count,
            work: self.work.clone(),
            elems: self.elems.clone(),
            scripts: self.scripts.clone(),
        }
    }
    /// Record the current state as an undo step. Called BEFORE a
    /// mutation lands (or, for focus-driven text fields, on the
    /// frame focus is gained — before any character changes).
    /// Consecutive identical snapshots coalesce.
    pub(super) fn push_undo(&mut self) {
        let snap = self.snapshot();
        if self.undo.last() == Some(&snap) {
            return;
        }
        self.undo.push(snap);
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }
    pub(super) fn do_undo(&mut self) {
        if let Some(snap) = self.undo.pop() {
            let cur = self.snapshot();
            self.redo.push(cur);
            self.page_count = snap.page_count;
            self.page = self.page.min(self.page_count.saturating_sub(1));
            self.work = snap.work;
            self.elems = snap.elems;
            self.scripts = snap.scripts;
            self.select_element(None, false);
            self.drag = None;
        }
    }
    pub(super) fn do_redo(&mut self) {
        if let Some(snap) = self.redo.pop() {
            let cur = self.snapshot();
            self.undo.push(cur);
            self.page_count = snap.page_count;
            self.page = self.page.min(self.page_count.saturating_sub(1));
            self.work = snap.work;
            self.elems = snap.elems;
            self.scripts = snap.scripts;
            self.select_element(None, false);
            self.drag = None;
        }
    }
    /// The v2 save payload: element operations for every page with
    /// an element model, in the index-safe order the core applies
    /// (per element: replacement/geometry, run updates, run
    /// deletions descending, run insertions, paragraph deletions
    /// descending, paragraph insertions ascending).
    pub(super) fn page_ops(&self, only_page: Option<usize>) -> Vec<Value> {
        let mut out: Vec<Value> = Vec::new();
        let mut pages: Vec<usize> = self
            .elems
            .keys()
            .copied()
            .filter(|&page| only_page.is_none_or(|only| only == page))
            .collect();
        pages.sort_unstable();
        for p in pages {
            let w = &self.elems[&p];
            let b = self.elems_base.get(&p).map(Vec::as_slice).unwrap_or(&[]);
            for (index, we) in w.iter().enumerate() {
                let Some(&ei) = we.path.last() else { continue };
                let seed;
                let be = if let Some(base) = b.get(index) {
                    base
                } else {
                    seed = we.seed_insert(p, &mut out);
                    &seed
                };
                let first = out.len();
                if let Some((ext, bytes)) = we.new_image.as_ref().filter(|_| index < b.len()) {
                    out.push(json!({
                        "kind": "replace_pic", "page": p, "el": ei,
                        "ext": ext, "data_base64": b64e(bytes),
                    }));
                }
                if (we.x, we.y) != (be.x, be.y) {
                    out.push(json!({
                        "kind": "move", "page": p, "el": ei,
                        "x": we.x, "y": we.y,
                    }));
                }
                if (we.cx, we.cy) != (be.cx, be.cy) {
                    out.push(json!({
                        "kind": "resize", "page": p, "el": ei,
                        "cx": we.cx, "cy": we.cy,
                    }));
                }
                if we.preset != be.preset {
                    out.push(json!({"kind":"preset", "page":p, "el":ei, "preset":we.preset}));
                }
                if we.line_color != be.line_color {
                    out.push(
                        json!({"kind":"line_color", "page":p, "el":ei, "color":we.line_color}),
                    );
                }
                let common = we.paras.len().min(be.paras.len());
                for pi in 0..common {
                    let (wp, bp) = (&we.paras[pi], &be.paras[pi]);
                    let rcommon = wp.runs.len().min(bp.runs.len());
                    for ri in 0..rcommon {
                        let (wr, br) = (&wp.runs[ri], &bp.runs[ri]);
                        if wr.text != br.text {
                            out.push(json!({
                                "kind": "set_text", "page": p, "el": ei,
                                "para": pi, "run": ri, "text": wr.text,
                            }));
                        }
                        push_style_op(&mut out, p, ei, pi, ri, wr, br);
                    }
                    for ri in (rcommon..bp.runs.len()).rev() {
                        out.push(json!({
                            "kind": "del_run", "page": p, "el": ei,
                            "para": pi, "run": ri,
                        }));
                    }
                    for ri in rcommon..wp.runs.len() {
                        let wr = &wp.runs[ri];
                        out.push(json!({
                            "kind": "add_run", "page": p, "el": ei,
                            "para": pi, "text": wr.text,
                        }));
                        push_full_style_op(&mut out, p, ei, pi, ri, wr);
                    }
                }
                for pi in (common..be.paras.len()).rev() {
                    out.push(json!({
                        "kind": "del_para", "page": p, "el": ei, "para": pi,
                    }));
                }
                for pi in common..we.paras.len() {
                    let wp = &we.paras[pi];
                    let first = wp.runs.first();
                    out.push(json!({
                        "kind": "add_para", "page": p, "el": ei,
                        "para": if pi == 0 { Value::Null } else { json!(pi - 1) },
                        "text": first.map(|r| r.text.clone()).unwrap_or_default(),
                    }));
                    if let Some(fr) = first {
                        push_full_style_op(&mut out, p, ei, pi, 0, fr);
                    }
                    for ri in 1..wp.runs.len() {
                        let wr = &wp.runs[ri];
                        out.push(json!({
                            "kind": "add_run", "page": p, "el": ei,
                            "para": pi, "text": wr.text,
                        }));
                        push_full_style_op(&mut out, p, ei, pi, ri, wr);
                    }
                }
                if !we.parents().is_empty() {
                    for op in &mut out[first..] {
                        op["parents"] = json!(we.parents());
                    }
                }
            }
        }
        out
    }
}

/// A millimetre field for an EMU value; returns the new EMU value on
/// change. Focus gain raises `want_snapshot` (see the inspector's
/// undo discipline).
pub(super) fn mm_field(ui: &mut egui::Ui, label: &str, emu: i64, want_snapshot: &mut bool) -> Option<i64> {
    let mut v = emu_mm(emu);
    let mut out = None;
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(label)
                .size(11.5)
                .color(palette_color(TEXT_FAINT)),
        );
        let resp = ui.add(
            egui::DragValue::new(&mut v)
                .speed(0.1)
                .range(0.0..=1000.0)
                .suffix(" mm"),
        );
        if resp.gained_focus() {
            *want_snapshot = true;
        }
        if resp.changed() {
            out = Some(mm_emu(v));
        }
    });
    out
}

/// The v2 editor's side-panel inspector: the page's element list
/// plus the selected element's editors. It works on a CLONE of the
/// selected element and returns it through `commit`; the caller
/// snapshots the pre-edit state (when `want_snapshot` was raised)
/// before landing the commit, which keeps every mutation made here
/// undoable at session level.
pub(super) fn page_edit_inspector(
    ui: &mut egui::Ui,
    pe: &PageEditState,
    want_snapshot: &mut bool,
    commit: &mut Option<(usize, ElWork)>,
    sel_req: &mut Option<Option<usize>>,
) {
    let Some(list) = pe.elems.get(&pe.page) else {
        return;
    };
    ui.label(
        egui::RichText::new(format!("{}（{}）", tr("元素"), list.len()))
            .size(12.5)
            .color(palette_color(TEXT_MAIN)),
    );
    ui.add_space(4.0);
    if list.is_empty() {
        ui.label(
            egui::RichText::new(tr("本页没有元素。"))
                .size(12.0)
                .color(palette_color(TEXT_WEAK)),
        );
        return;
    }
    for (idx, el) in list.iter().enumerate() {
        let label = format!(
            "{} · {}",
            el_kind_label(&el.kind),
            if el.name.is_empty() {
                format!("{} {}", tr("元素"), idx + 1)
            } else {
                el.name.clone()
            }
        );
        let indent = "　".repeat(el.parents().len());
        if ui
            .selectable_label(pe.selection.contains(&idx), format!("{indent}{label}"))
            .clicked()
        {
            *sel_req = Some(Some(idx));
        }
    }
    let Some(sel) = pe.sel.filter(|s| *s < list.len()) else {
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(tr("点选画布或列表中的元素进行编辑。"))
                .size(12.0)
                .color(palette_color(TEXT_WEAK)),
        );
        return;
    };
    let orig = list[sel].clone();
    let mut elw = orig.clone();
    ui.add_space(8.0);
    ui.separator();
    ui.label(
        egui::RichText::new(format!(
            "{} · {}",
            el_kind_label(&elw.kind),
            if elw.name.is_empty() {
                tr("未命名元素")
            } else {
                elw.name.as_str()
            }
        ))
        .size(12.5)
        .color(palette_color(TEXT_MAIN)),
    );
    ui.add_space(4.0);
    if !elw.parents().is_empty() {
        ui.label(egui::RichText::new(tr("组内坐标")).weak());
    }
    // Geometry (EMU on the wire, millimetres in the panel).
    if elw.has_xfrm {
        if let Some(v) = mm_field(ui, tr("位置 X"), elw.x, want_snapshot) {
            elw.x = v;
        }
        if let Some(v) = mm_field(ui, tr("位置 Y"), elw.y, want_snapshot) {
            elw.y = v;
        }
        if let Some(v) = mm_field(ui, tr("宽度"), elw.cx, want_snapshot) {
            elw.cx = v.max(20000);
        }
        if let Some(v) = mm_field(ui, tr("高度"), elw.cy, want_snapshot) {
            elw.cy = v.max(20000);
        }
    } else {
        ui.label(
            egui::RichText::new(tr("位置由版式决定，不可拖动（可改文本与样式）。"))
                .size(11.5)
                .color(palette_color(TEXT_FAINT)),
        );
    }
    ui.add_space(6.0);
    match elw.kind.as_str() {
        "picture" => {
            if let Some(m) = &elw.media {
                ui.label(
                    egui::RichText::new(format!("{}：{}", tr("当前图片"), m))
                        .size(11.5)
                        .color(palette_color(TEXT_WEAK)),
                );
            }
            if elw.new_image.is_some() {
                ui.label(
                    egui::RichText::new(tr("已选择新图片，保存后替换。"))
                        .size(11.5)
                        .color(palette_color(ACCENT_DEEP)),
                );
            }
            if ui.button(tr("替换图片…")).clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("图片", &["png", "jpg", "jpeg", "gif", "bmp"])
                    .pick_file()
                {
                    if let Ok(bytes) = std::fs::read(&path) {
                        let ext = path
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("png")
                            .to_lowercase();
                        elw.new_image = Some((ext, bytes));
                        *want_snapshot = true;
                    }
                }
            }
        }
        "text" | "shape" => {
            if let Some(preset) = &mut elw.preset {
                let label = SHAPE_PRESETS
                    .iter()
                    .find(|(key, _)| key == preset)
                    .map(|(_, label)| tr(label))
                    .unwrap_or(preset);
                egui::ComboBox::from_id_salt(("shape-preset", sel))
                    .selected_text(label.to_owned())
                    .show_ui(ui, |ui| {
                        for (key, label) in SHAPE_PRESETS {
                            if ui
                                .selectable_value(preset, (*key).into(), tr(label))
                                .changed()
                            {
                                *want_snapshot = true;
                            }
                        }
                    });
            }
            let para_count = elw.paras.len();
            let mut del_para_req: Option<usize> = None;
            for (pi, para) in elw.paras.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!("{} {}", tr("段"), pi + 1))
                            .size(11.5)
                            .color(palette_color(TEXT_FAINT)),
                    );
                    if ui.small_button(tr("＋文本")).clicked() {
                        para.runs.push(RunWork {
                            reset_style: false,
                            text: tr("新文本").to_string(),
                            sz: None,
                            b: None,
                            color: None,
                        });
                        *want_snapshot = true;
                    }
                    if para_count > 1 && ui.small_button(tr("删段")).clicked() {
                        del_para_req = Some(pi);
                        *want_snapshot = true;
                    }
                });
                let mut del_run_req: Option<usize> = None;
                for (ri, run) in para.runs.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!("{}", ri + 1))
                                .size(11.5)
                                .color(palette_color(TEXT_FAINT)),
                        );
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut run.text)
                                .desired_width(168.0)
                                .margin(egui::vec2(6.0, 4.0)),
                        );
                        if resp.gained_focus() {
                            *want_snapshot = true;
                        }
                        if ui.small_button(tr("删")).clicked() {
                            del_run_req = Some(ri);
                            *want_snapshot = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.add_space(14.0);
                        ui.label(
                            egui::RichText::new(tr("字号"))
                                .size(11.0)
                                .color(palette_color(TEXT_FAINT)),
                        );
                        let mut szv = run.sz.unwrap_or(18.0);
                        let resp = ui.add(
                            egui::DragValue::new(&mut szv)
                                .speed(0.25)
                                .range(6.0..=96.0)
                                .suffix(" pt"),
                        );
                        if resp.gained_focus() {
                            *want_snapshot = true;
                        }
                        if resp.changed() {
                            run.sz = Some(szv);
                        }
                        if run.sz.is_none() {
                            ui.label(
                                egui::RichText::new(tr("继承"))
                                    .size(11.0)
                                    .color(palette_color(TEXT_FAINT)),
                            );
                        }
                        let mut bv = run.b.unwrap_or(false);
                        if ui.checkbox(&mut bv, tr("加粗")).changed() {
                            run.b = Some(bv);
                            *want_snapshot = true;
                        }
                        let mut cc = run
                            .color
                            .as_deref()
                            .map(hex_color32)
                            .unwrap_or(egui::Color32::WHITE);
                        if ui.color_edit_button_srgba(&mut cc).changed() {
                            run.color = Some(color32_hex(cc));
                            *want_snapshot = true;
                        }
                        if ui.small_button(tr("重置样式")).clicked() {
                            run.sz = None;
                            run.b = None;
                            run.color = None;
                            run.reset_style = true;
                            *want_snapshot = true;
                        }
                    });
                }
                if let Some(ri) = del_run_req {
                    para.runs.remove(ri);
                }
            }
            if let Some(pi) = del_para_req {
                elw.paras.remove(pi);
            }
            if ui.button(tr("＋ 加一段")).clicked() {
                elw.paras.push(ParaWork {
                    runs: vec![RunWork {
                        reset_style: false,
                        text: tr("新文本").to_string(),
                        sz: None,
                        b: None,
                        color: None,
                    }],
                });
                *want_snapshot = true;
            }
        }
        "line" => {
            ui.horizontal(|ui| {
                ui.label(tr("线条颜色"));
                let mut color = elw
                    .line_color
                    .as_deref()
                    .map(hex_color32)
                    .unwrap_or(egui::Color32::DARK_GRAY);
                if ui.color_edit_button_srgba(&mut color).changed() {
                    elw.line_color = Some(color32_hex(color));
                    *want_snapshot = true;
                }
            });
        }
        "graphic" => {
            ui.label(
                egui::RichText::new(tr("图表：仅位置与大小可调，数据请回源文件编辑。"))
                    .size(11.5)
                    .color(palette_color(TEXT_FAINT)),
            );
        }
        "group" => {
            ui.label(egui::RichText::new(tr("在上方展开的层级列表中选择组内元素。")).weak());
        }
        _ => {}
    }
    if elw != orig {
        *commit = Some((sel, elw));
    }
}
impl App {
    /// Open the page-level editor overlay for version `v` at
    /// `page` — the same PageEditState the version rows'
    /// 编辑页面 button builds, landed on the requested page.
    pub(super) fn open_page_editor(&mut self, unit: &Value, v: &Value, page: usize) {
        let mut scripts: Vec<String> = v
            .get("scripts")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|t| t.as_str().unwrap_or("").to_string())
                    .collect()
            })
            .unwrap_or_default();
        let pages = i(v, "page_count") as usize;
        while scripts.len() < pages {
            scripts.push(String::new());
        }
        self.overlays.push(Overlay::PageEdit(PageEditState {
            version_id: s(v, "id"),
            unit_id: s(unit, "id"),
            unit_name: s(unit, "name"),
            semver: s(v, "semver"),
            page_count: pages,
            original_page_count: pages,
            page,
            base: Default::default(),
            work: Default::default(),
            scripts_base: scripts.clone(),
            scripts,
            bump: 1,
            note: String::new(),
            elems: Default::default(),
            elems_base: Default::default(),
            slide_cx: 12192000,
            slide_cy: 6858000,
            sel: None,
            selection: Default::default(),
            preview: Default::default(),
            drag: None,
            undo: Vec::new(),
            redo: Vec::new(),
        }));
    }

    /// The page editor's save — ONE implementation shared by
    /// the editor footer's 保存并发布新版本 and the bottom bar's
    /// 保存到索引 (sdBlockSave): the §8 bump-rule payload, the
    /// edit-pages call, the result message, the unit-detail
    /// reopen and the refresh. Returns Some(version id the
    /// save landed on) when the editor should close (saved, or
    /// nothing to save); None keeps it open after a failed
    /// call, with the failure in self.msg.
    pub(super) fn save_page_edit(&mut self, pe: &PageEditState) -> Option<String> {
        let edits = pe.legacy_edits();
        let ops = pe.page_ops(None);
        let mut new_semver = String::new();
        // The version the save lands on: the newly inserted
        // version for content edits, the edited version itself
        // for script-only and no-op saves. Returned for
        // sdBlockPublish's resolved-version check; None is a
        // failed save (its message is already set).
        let mut saved_version_id = pe.version_id.clone();
        if !edits.is_empty() || !ops.is_empty() || pe.added_pages() > 0 {
            let bump = ["major", "minor", "patch"][pe.bump];
            let payload = json!({
                "edits": edits.iter().map(|(p, r, t)| json!({
                    "page": p, "run": r, "text": t,
                })).collect::<Vec<_>>(),
                "ops": ops,
                "added_pages": pe.added_pages(),
                "scripts": pe.scripts,
                "bump": bump,
                "note": pe.note,
            });
            match self.call_work(
                "POST",
                &format!("/v1/versions/{}/edit-pages", pe.version_id),
                Some(payload),
            ) {
                Ok(v) => {
                    let ver = v.get("version").cloned().unwrap_or(json!({}));
                    new_semver = s(&ver, "semver");
                    let id = s(&ver, "id");
                    if !id.is_empty() {
                        saved_version_id = id;
                    }
                }
                Err(e) => {
                    self.msg = format!("保存失败：{e}");
                    return None;
                }
            }
        } else if pe.scripts != pe.scripts_base {
            if let Err(e) = self.call_work(
                "PUT",
                &format!("/v1/versions/{}/scripts", pe.version_id),
                Some(json!({ "scripts": pe.scripts })),
            ) {
                self.msg = format!("讲稿保存失败：{e}");
                return None;
            }
        }
        self.msg = if new_semver.is_empty() {
            "已保存".into()
        } else {
            format!("已保存为新版本 v{new_semver}")
        };
        let open_uid = match self.content.stack.top() {
            ContentFrame::Unit(st) => Some(st.unit_id.clone()),
            _ => None,
        };
        if let Some(uid) = open_uid {
            self.reload_unit_detail(&uid);
        }
        // Phase-1 (design §3.1 point 16): the detail reload
        // above is the D1 path; the wall only needs Units. The
        // caller reads nothing but the returned version id.
        self.changed(Change::Units);
        Some(saved_version_id)
    }

    /// Page-level visual editor (prototype A29 shell): page rail,
    /// large preview, per-run text editing and the speaker notes
    /// of the page. Saving publishes a NEW version under the §8
    /// bump rule (the bump choice + note ride along) — the edited
    /// version itself is never mutated.
    pub(super) fn page_edit_ui(
        &mut self,
        ui: &mut egui::Ui,
        screen: egui::Rect,
        mut pe: PageEditState,
    ) -> Option<Overlay> {
        // Load the current page's runs (v1) and element model (v2)
        // once per page.
        if !pe.work.contains_key(&pe.page) {
            let vid = pe.version_id.clone();
            let page = pe.page;
            match self.call_work(
                "GET",
                &format!("/v1/versions/{vid}/page-text?page={page}"),
                None,
            ) {
                Ok(v) => {
                    let runs: Vec<String> = v
                        .get("runs")
                        .and_then(|x| x.as_array())
                        .map(|arr| {
                            arr.iter()
                                .map(|t| t.as_str().unwrap_or("").to_string())
                                .collect()
                        })
                        .unwrap_or_default();
                    pe.base.insert(page, runs.clone());
                    pe.work.insert(page, runs);
                    if let Some(els) = v.get("elements").and_then(|x| x.as_array()) {
                        let list: Vec<ElWork> = read_elements(els);
                        pe.elems.insert(page, list.clone());
                        pe.elems_base.insert(page, list);
                        pe.slide_cx = i(&v, "slide_cx");
                        pe.slide_cy = i(&v, "slide_cy");
                        if pe.slide_cx <= 0 {
                            pe.slide_cx = 12192000;
                        }
                        if pe.slide_cy <= 0 {
                            pe.slide_cy = 6858000;
                        }
                    }
                }
                Err(e) => {
                    self.msg = format!("读取页面文本失败：{e}");
                    pe.base.insert(page, Vec::new());
                    pe.work.insert(page, Vec::new());
                }
            }
        }
        while pe.scripts.len() < pe.page_count {
            pe.scripts.push(String::new());
        }
        let v2 = pe.elems.contains_key(&pe.page);
        let mut close = false;
        let mut save = false;
        let mut undo_req = false;
        let mut redo_req = false;
        let mut nav = None;
        let mut add_page = false;
        let mut add_element = None;
        let mut alignment = None;
        // Set when a control gains focus (text/drag fields snapshot
        // on the gain frame, before any character changes) or when
        // the inspector's clone is about to be committed.
        let mut want_snapshot = false;
        let mut commit: Option<(usize, ElWork)> = None;
        let mut sel_req: Option<Option<usize>> = None;
        egui::Area::new(egui::Id::new("page_edit"))
            .fixed_pos(screen.min)
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(palette_color(PANEL_BG))
                    .show(ui, |ui| {
                        ui.set_min_size(screen.size());
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            ui.add_space(14.0);
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} · v{} · {}",
                                    pe.unit_name,
                                    pe.semver,
                                    tr("页面编辑")
                                ))
                                .size(14.0)
                                .color(palette_color(TEXT_MAIN)),
                            );
                            ui.add_space(10.0);
                            if ui
                                .add_enabled(!pe.undo.is_empty(), egui::Button::new(tr("撤销")))
                                .clicked()
                            {
                                undo_req = true;
                            }
                            if ui
                                .add_enabled(!pe.redo.is_empty(), egui::Button::new(tr("重做")))
                                .clicked()
                            {
                                redo_req = true;
                            }
                            ui.add_enabled_ui(v2, |ui| {
                                ui.menu_button(tr("添加元素"), |ui| {
                                    for (kind, label) in [
                                        ("text", "文本"),
                                        ("shape", "形状"),
                                        ("line", "线条"),
                                        ("picture", "图片"),
                                    ] {
                                        if ui.button(tr(label)).clicked() {
                                            add_element = Some(kind);
                                            ui.close();
                                        }
                                    }
                                });
                            });
                            ui.add_enabled_ui(pe.can_align(), |ui| {
                                ui.menu_button(tr("多选对齐"), |ui| {
                                    for (direction, label) in ALIGNMENTS {
                                        if ui.button(tr(label)).clicked() {
                                            alignment = Some(*direction);
                                            ui.close();
                                        }
                                    }
                                });
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.add_space(14.0);
                                    if text_action(ui, "✕ 关闭", palette_color(TEXT_MAIN), 13.0)
                                    {
                                        close = true;
                                    }
                                },
                            );
                        });
                        ui.add_space(8.0);
                        ui.separator();
                        ui.horizontal_top(|ui| {
                            ui.vertical(|ui| {
                                if btn_default_enabled(ui, pe.added_pages() < 100, tr("＋ 加页"))
                                    .clicked()
                                {
                                    add_page = true;
                                }
                                egui::ScrollArea::vertical()
                                    .id_salt("editor-page-rail")
                                    .max_width(124.0)
                                    .max_height((screen.height() - 176.0).max(132.0))
                                    .show(ui, |ui| {
                                        for pno in 0..pe.page_count {
                                            let clicked = if pno < pe.original_page_count {
                                                self.thumb_button(
                                                    ui,
                                                    &pe.version_id,
                                                    pno,
                                                    104.0,
                                                    pno == pe.page,
                                                )
                                            } else {
                                                ui.add_sized(
                                                    [104.0, 58.0],
                                                    egui::Button::new(format!(
                                                        "{} {}",
                                                        tr("第"),
                                                        pno + 1
                                                    ))
                                                    .selected(pno == pe.page),
                                                )
                                                .clicked()
                                            };
                                            if clicked {
                                                nav = Some(pno);
                                            }
                                        }
                                    });
                            });
                            ui.separator();
                            // Center: the stage with element boxes (v2) or
                            // the v1 thumbnail + flat run editors.
                            if v2 {
                                ui.vertical(|ui| {
                                    self.page_edit_stage(ui, &mut pe);
                                    pe.preview.status(ui);
                                    ui.add_space(8.0);
                                    let hint =
                                        match pe.sel.and_then(|s| {
                                            pe.elems.get(&pe.page).and_then(|l| l.get(s))
                                        }) {
                                            Some(el) => format!(
                                                "{} · {}",
                                                el_kind_label(&el.kind),
                                                if el.name.is_empty() {
                                                    tr("未命名元素")
                                                } else {
                                                    el.name.as_str()
                                                }
                                            ),
                                            None => tr("点选元素，按住 Ctrl 或 Shift 多选。")
                                                .to_string(),
                                        };
                                    ui.label(
                                        egui::RichText::new(hint)
                                            .size(12.0)
                                            .color(palette_color(TEXT_WEAK)),
                                    );
                                });
                            } else {
                                egui::ScrollArea::vertical().show(ui, |ui| {
                                    self.thumb_ui(ui, &pe.version_id.clone(), pe.page, 620.0);
                                    ui.add_space(10.0);
                                    ui.label(
                                        egui::RichText::new(tr(
                                            "文本内容（逐段编辑，保存后生成新版本）",
                                        ))
                                        .size(12.5)
                                        .color(palette_color(TEXT_MAIN)),
                                    );
                                    ui.add_space(6.0);
                                    let has_runs = pe
                                        .work
                                        .get(&pe.page)
                                        .map(|r| !r.is_empty())
                                        .unwrap_or(false);
                                    if !has_runs {
                                        ui.label(
                                            egui::RichText::new(tr("本页没有可编辑的文本段。"))
                                                .size(12.0)
                                                .color(palette_color(TEXT_WEAK)),
                                        );
                                    }
                                    if let Some(runs) = pe.work.get_mut(&pe.page) {
                                        for (ri, run) in runs.iter_mut().enumerate() {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "{} {}",
                                                        tr("文本"),
                                                        ri + 1
                                                    ))
                                                    .size(11.5)
                                                    .color(palette_color(TEXT_FAINT)),
                                                );
                                                let resp = ui.add(
                                                    egui::TextEdit::singleline(run)
                                                        .desired_width(520.0)
                                                        .margin(egui::vec2(8.0, 5.0)),
                                                );
                                                if resp.gained_focus() {
                                                    want_snapshot = true;
                                                }
                                            });
                                        }
                                    }
                                    ui.add_space(12.0);
                                });
                            }
                            ui.separator();
                            // Side panel: element list + inspector (v2)
                            // or the page position alone (v1), then the
                            // speaker notes for both.
                            ui.vertical(|ui| {
                                ui.set_width(if v2 { 308.0 } else { 210.0 });
                                egui::ScrollArea::vertical()
                                    .id_salt("editor-inspector")
                                    .max_height((screen.height() - 176.0).max(132.0))
                                    .show(ui, |ui| {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{} {} / {} {}",
                                                tr("第"),
                                                pe.page + 1,
                                                pe.page_count,
                                                tr("页")
                                            ))
                                            .size(12.0)
                                            .color(palette_color(TEXT_WEAK)),
                                        );
                                        if v2 {
                                            ui.add_space(8.0);
                                            page_edit_inspector(
                                                ui,
                                                &pe,
                                                &mut want_snapshot,
                                                &mut commit,
                                                &mut sel_req,
                                            );
                                        }
                                        ui.add_space(10.0);
                                        ui.label(
                                            egui::RichText::new(tr("讲稿"))
                                                .size(12.5)
                                                .color(palette_color(TEXT_MAIN)),
                                        );
                                        if pe.page < pe.scripts.len() {
                                            let resp = ui.add(
                                                egui::TextEdit::multiline(&mut pe.scripts[pe.page])
                                                    .desired_width(if v2 { 292.0 } else { 196.0 })
                                                    .desired_rows(10),
                                            );
                                            if resp.gained_focus() {
                                                want_snapshot = true;
                                            }
                                        }
                                    });
                            });
                        });
                        ui.separator();
                        // Footer (B5): bump choice per the §8 rule, the
                        // publish note, cancel / save-as-new-version.
                        ui.horizontal(|ui| {
                            ui.add_space(14.0);
                            if let Some(b) = segmented(
                                ui,
                                &[tr("大版本"), tr("小版本"), tr("修订号")],
                                pe.bump,
                                SegStyle::Soft,
                            ) {
                                pe.bump = b;
                            }
                            ui.add(
                                egui::TextEdit::singleline(&mut pe.note)
                                    .hint_text(tr("发布说明"))
                                    .desired_width(220.0)
                                    .margin(egui::vec2(8.0, 5.0)),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.add_space(14.0);
                                    let can_save = pe.dirty();
                                    if ui
                                        .add_enabled(
                                            can_save,
                                            egui::Button::new(tr("保存并发布新版本")),
                                        )
                                        .clicked()
                                    {
                                        save = true;
                                    }
                                    if btn_default(ui, tr("取消")).clicked() {
                                        close = true;
                                    }
                                },
                            );
                        });
                        ui.add_space(10.0);
                    });
            });
        // Keyboard undo/redo, only when no text field holds focus
        // (a focused TextEdit keeps Ctrl+Z for its own buffer).
        if ui.ctx().memory(|m| m.focused().is_none()) {
            let (undo_key, redo_key) = ui.input(|inp| {
                (
                    inp.modifiers.ctrl && !inp.modifiers.shift && inp.key_pressed(egui::Key::Z),
                    inp.modifiers.ctrl
                        && (inp.key_pressed(egui::Key::Y)
                            || (inp.modifiers.shift && inp.key_pressed(egui::Key::Z))),
                )
            });
            if undo_key {
                undo_req = true;
            }
            if redo_key {
                redo_req = true;
            }
        }
        // Deferred mutations, in undo order: snapshot the pre-edit
        // state first, then land the inspector's committed clone,
        // then any undo/redo request.
        if want_snapshot {
            pe.push_undo();
        }
        if let Some((idx, elw)) = commit {
            if let Some(list) = pe.elems.get_mut(&pe.page) {
                if idx < list.len() {
                    list[idx] = elw;
                }
            }
        }
        if let Some(selection) = sel_req {
            pe.select_element(
                selection,
                ui.input(|input| {
                    input.modifiers.command || input.modifiers.ctrl || input.modifiers.shift
                }),
            );
        }
        if let Some(page) = nav {
            pe.page = page;
            pe.select_element(None, false);
            pe.drag = None;
        }
        if add_page {
            pe.add_page();
        }
        if let Some(kind) = add_element {
            let picture = if kind == "picture" {
                pick_editor_picture()
            } else {
                None
            };
            if kind != "picture" || picture.is_some() {
                pe.add_element(kind, picture);
            }
        }
        if let Some(direction) = alignment {
            pe.align(direction);
        }
        self.update_page_edit_preview(ui.ctx(), &mut pe);
        if undo_req {
            pe.do_undo();
        }
        if redo_req {
            pe.do_redo();
        }
        if close {
            if pe.dirty() {
                self.overlays.push(Overlay::Confirm(ConfirmState {
                    title: "放弃未保存的修改？".into(),
                    body: "页面编辑尚未保存为新版本，关闭将丢弃这些修改。".into(),
                    confirm_label: "放弃修改".into(),
                    danger: true,
                    action: ConfirmAction::DiscardPageEdit,
                }));
                return Some(Overlay::PageEdit(pe));
            }
            return None;
        }
        if save {
            if self.save_page_edit(&pe).is_some() {
                return None;
            }
            return Some(Overlay::PageEdit(pe));
        }
        Some(Overlay::PageEdit(pe))
    }

    pub(super) fn page_edit_stage(&mut self, ui: &mut egui::Ui, pe: &mut PageEditState) {
        let page = pe.page;
        let width = (ui.ctx().content_rect().width() - 480.0).clamp(300.0, 850.0);
        let height = width * pe.slide_cy.max(1) as f32 / pe.slide_cx.max(1) as f32;
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click_and_drag());
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let picture = pe.preview.texture(page).or_else(|| {
            (page < pe.original_page_count)
                .then(|| self.thumb(&pe.version_id, page))
                .flatten()
        });
        if let Some(texture) = picture {
            painter.image(
                texture.id(),
                rect,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        } else {
            painter.rect_filled(
                rect,
                0.0,
                if page >= pe.original_page_count {
                    egui::Color32::WHITE
                } else {
                    palette_color(HOVER_BG)
                },
            );
        }
        let elements = pe.elems.get(&page).map(Vec::as_slice).unwrap_or(&[]);
        let scale = width / pe.slide_cx.max(1) as f32;
        let root = StageTransform {
            origin: rect.min,
            x_axis: egui::vec2(scale, 0.0),
            y_axis: egui::vec2(0.0, scale),
        };
        let transforms = stage_transforms(elements, root);
        let bounds: Vec<_> = elements
            .iter()
            .zip(&transforms)
            .map(|(element, transform)| transform.project(element))
            .collect();
        let handle = |element: egui::Rect| {
            egui::Rect::from_min_size(element.max - egui::vec2(9.0, 9.0), egui::vec2(9.0, 9.0))
        };
        for (index, area) in bounds.iter().copied().enumerate() {
            let selected = pe.selection.contains(&index);
            if elements[index].has_xfrm {
                painter.rect_stroke(
                    area,
                    0.0,
                    egui::Stroke::new(
                        if selected { 1.8 } else { 0.6 },
                        if selected {
                            ACCENT
                        } else {
                            palette_color(TEXT_FAINT).gamma_multiply(0.55)
                        },
                    ),
                    egui::StrokeKind::Middle,
                );
                if pe.sel == Some(index) && pe.selection.len() == 1 {
                    painter.rect_filled(handle(area), 0.0, ACCENT);
                }
            }
        }
        let Some(pointer) = response.interact_pointer_pos() else {
            if response.drag_stopped() {
                pe.drag = None;
            }
            return;
        };
        let hit = || {
            bounds
                .iter()
                .enumerate()
                .rev()
                .find(|(index, area)| elements[*index].has_xfrm && area.contains(pointer))
                .map(|(index, _)| index)
        };
        if response.drag_started() {
            let resize = pe.sel.filter(|&index| {
                pe.selection.len() == 1
                    && bounds
                        .get(index)
                        .is_some_and(|area| handle(*area).expand(2.0).contains(pointer))
            });
            if let Some(index) = resize.or_else(hit) {
                let element = &elements[index];
                let drag = ElDrag {
                    el: index,
                    resize: resize.is_some(),
                    start_pos: pointer,
                    transform: transforms[index],
                    x: element.x,
                    y: element.y,
                    cx: element.cx,
                    cy: element.cy,
                };
                pe.select_element(Some(index), false);
                pe.push_undo();
                pe.drag = Some(drag);
            }
        } else if response.clicked() {
            let extend = ui.input(|input| {
                input.modifiers.command || input.modifiers.ctrl || input.modifiers.shift
            });
            pe.select_element(hit(), extend);
        }
        if response.dragged() {
            if let Some(drag) = pe.drag {
                let delta = drag.transform.world_delta(pointer - drag.start_pos);
                if let Some(element) = pe
                    .elems
                    .get_mut(&page)
                    .and_then(|items| items.get_mut(drag.el))
                {
                    if drag.resize {
                        element.cx = (drag.cx + delta.x as i64).max(20_000);
                        element.cy = (drag.cy + delta.y as i64).max(20_000);
                    } else {
                        element.x = drag.x + delta.x as i64;
                        element.y = drag.y + delta.y as i64;
                    }
                }
            }
        }
        if response.drag_stopped() {
            pe.drag = None;
        }
    }

}
