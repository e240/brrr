//! Local sprite inspection and conversion. Reads only explicitly supplied files.
//! Format notes derived from documented BRender structures and Dethrace's
//! loading.c / displays.c. No game artwork or engine code is bundled here.
use crate::support::texture::PixelMap;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn invalid(message: impl Into<String>) -> Box<dyn std::error::Error> {
    io::Error::new(io::ErrorKind::InvalidData, message.into()).into()
}

// DOS filenames are case insensitive; Unix filesystems may not be.
fn child(parent: &Path, name: &str) -> Result<PathBuf> {
    if name.is_empty() || name == "." || name == ".."
        || name.contains('/') || name.contains('\\') || name.contains(':')
    {
        return Err(invalid(format!("expected a single filename, not {:?}", name)));
    }
    let exact = parent.join(name);
    if exact.exists() {
        return Ok(exact);
    }
    let mut matches = Vec::new();
    for entry in fs::read_dir(parent)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().eq_ignore_ascii_case(name) {
            matches.push(entry.path());
        }
    }
    match matches.len() {
        1 => Ok(matches.remove(0)),
        0 => Err(io::Error::new(io::ErrorKind::NotFound, format!("missing {}", exact.display())).into()),
        _ => Err(invalid(format!("ambiguous case-insensitive filename {}", exact.display()))),
    }
}

fn descriptor(dir: &Path, name: &str) -> Result<PathBuf> {
    let dir = child(dir, "CARS")?;
    // Explicit extensions select a file; otherwise prefer already-decoded ENC.
    if Path::new(name).extension().is_some() {
        return child(&dir, name);
    }
    for ext in ["ENC", "TXT"] {
        if let Ok(path) = child(&dir, &format!("{}.{}", name, ext)) {
            return Ok(path);
        }
    }
    Err(invalid(format!("cannot find decoded descriptor for {:?} in {}", name, dir.display())))
}

struct Lines {
    rows: Vec<Vec<String>>,
    cursor: usize,
}
impl Lines {
    fn parse(bytes: &[u8]) -> Result<Self> {
        let text = String::from_utf8_lossy(bytes);
        let mut rows = Vec::new();
        for line in text.lines() {
            if line.trim_start().starts_with('@') {
                return Err(invalid("encoded descriptor; decode a local copy first"));
            }
            let body = line.split("//").next().unwrap_or("").trim();
            if !body.is_empty() {
                rows.push(body.split(|c: char| c.is_whitespace() || c == ',')
                    .filter(|s| !s.is_empty()).map(str::to_owned).collect());
            }
        }
        Ok(Self { rows, cursor: 0 })
    }
    fn next(&mut self, context: &str, min: usize) -> Result<Vec<String>> {
        let index = self.cursor;
        let row = self.rows.get(index).ok_or_else(|| invalid(format!("missing {} at descriptor row {}", context, index + 1)))?;
        if row.len() < min {
            return Err(invalid(format!("{} at descriptor row {} requires {} fields, found {}", context, index + 1, min, row.len())));
        }
        self.cursor += 1;
        Ok(row.clone())
    }
    fn remaining(&self) -> usize {
        self.rows.len() - self.cursor
    }
}
fn ints(row: &[String]) -> Result<Vec<i32>> {
    row.iter().map(|s| s.parse::<i32>().map_err(|_| invalid(format!("invalid integer {:?}", s)))).collect()
}
fn floats(row: &[String]) -> Result<Vec<f64>> {
    row.iter().map(|s| {
        let n: f64 = s.parse().map_err(|_| invalid(format!("invalid number {:?}", s)))?;
        if n.is_finite() { Ok(n) } else { Err(invalid("non-finite number")) }
    }).collect()
}
fn reference(name: &str, refs: &mut BTreeSet<String>) -> Value {
    if name.eq_ignore_ascii_case("none") || name.eq_ignore_ascii_case("none.pix") {
        Value::Null
    } else {
        let key = name.to_ascii_uppercase();
        refs.insert(key.clone());
        json!(key)
    }
}
fn sprite(row: &[String], refs: &mut BTreeSet<String>) -> Result<Value> {
    Ok(json!({"position": ints(&row[..2])?, "image": reference(&row[2], refs)}))
}
fn gauge(lines: &mut Lines, kind: &str, mode: usize, refs: &mut BTreeSet<String>) -> Result<Value> {
    let row = lines.next(kind, 4)?;
    let digital = row[0].eq_ignore_ascii_case("d");
    let mut value = json!({
        "kind": kind, "layout": mode, "type": if digital { "digital" } else { "analog" },
        "position": ints(&row[1..3])?, "image": reference(&row[3], refs)
    });
    if digital {
        if kind == "speedometer" {
            if row.len() < 5 { return Err(invalid("missing digital speedometer digit pitch")); }
            value["digit_x_pitch"] = json!(ints(&row[4..5])?[0]);
        }
    } else {
        let minimum = if kind == "speedometer" { 12 } else { 11 };
        if row.len() < minimum { return Err(invalid(format!("short analog {} descriptor", kind))); }
        let fields = ints(&row[4..minimum])?;
        value["center"] = json!(&fields[..2]);
        value["radii"] = json!(&fields[2..4]);
        value["angles"] = json!(&fields[4..6]);
        value["needle_palette_index"] = json!(fields[6]);
        if kind == "speedometer" { value["maximum"] = json!(fields[7]); }
    }
    Ok(value)
}

fn parse_layout(bytes: &[u8]) -> Result<(Value, BTreeSet<String>)> {
    let mut error = None;
    let candidates = crate::support::descriptor::candidates(bytes);
    for candidate in &candidates {
        match parse_layout_plain(candidate) {
            Ok(doc) => return Ok(doc),
            Err(e) => if error.is_none() { error = Some(e); },
        }
    }
    // A release-specific gauge or damage row should not hide the independently
    // readable front/left/right artwork. Preserve the parse failure in metadata.
    for candidate in &candidates {
        if let Ok(mut lines) = Lines::parse(candidate) {
            let mut refs = BTreeSet::new();
            if let Ok(views) = parse_views(&mut lines, &mut refs) {
                let warning = error.as_ref().map(|e| e.to_string()).unwrap_or_default();
                return Ok((json!({"views":views,"warnings":[format!("Only three view images parsed; remaining layout: {}",warning)],
                    "unparsed_tail":&lines.rows[lines.cursor..]}),refs));
            }
        }
    }
    Err(error.unwrap_or_else(|| invalid("unreadable cockpit descriptor")))
}
fn parse_views(lines: &mut Lines, refs: &mut BTreeSet<String>) -> Result<Vec<Value>> {
    let mut views = Vec::new();
    for direction in ["forward", "left", "right"] {
        let image = lines.next("view image", 1)?;
        let name = &image[0];
        if !(name.to_ascii_lowercase().ends_with(".pix") || name.eq_ignore_ascii_case("none")) {
            return Err(invalid(format!("invalid view image name {:?}", name)));
        }
        let rect = lines.next("view rectangle", 4)?;
        views.push(json!({"direction":direction,"image":reference(name,refs),"render_rect":ints(&rect[..4])?}));
    }
    Ok(views)
}
fn parse_layout_plain(bytes: &[u8]) -> Result<(Value, BTreeSet<String>)> {
    let mut lines = Lines::parse(bytes)?;
    let mut refs = BTreeSet::new();
    let views = parse_views(&mut lines, &mut refs)?;
    let mut gauges = Vec::new();
    for kind in ["speedometer", "tachometer"] {
        for mode in 0..2 { gauges.push(gauge(&mut lines, kind, mode, &mut refs)?); }
    }
    let mut gears = Vec::new();
    let first_gear = lines.next("gear image", 3)?;
    gears.push(sprite(&first_gear, &mut refs)?);
    let second_gear = lines.next("gear alternate position", 2)?;
    gears.push(json!({"position": ints(&second_gear[..2])?, "image": gears[0]["image"].clone()}));
    let count = ints(&lines.next("hand frame count", 1)?[..1])?[0];
    if !(0..=64).contains(&count) { return Err(invalid("invalid hand frame count")); }
    let mut hands = Vec::new();
    for index in 0..count {
        let row = lines.next("hand frame", 6)?;
        hands.push(json!({"index": index, "left": sprite(&row[..3], &mut refs)?, "right": sprite(&row[3..6], &mut refs)?}));
    }
    let mirror = ints(&lines.next("mirror rectangle", 4)?[..4])?;
    let driver_cam = ints(&lines.next("driver camera rectangle", 4)?[..4])?;
    let mut damage = Vec::new();
    let mut damage_background = Value::Null;
    let mut warnings = Vec::new();
    // The 11 non-driver damage entries are optional for inspection. Preserve
    // per-frame blink rates in their source units; do not simulate them.
    let names = ["engine", "transmission", "steering", "lf_brake", "rf_brake",
        "lr_brake", "rr_brake", "lf_wheel", "rf_wheel", "lr_wheel", "rr_wheel"];
    if lines.remaining() >= 12 {
        for name in names {
            let row = lines.next("damage indicator", 8)?;
            damage.push(json!({"kind": name, "position": ints(&row[..2])?,
                "rates": floats(&row[2..7])?, "image": reference(&row[7], &mut refs)}));
        }
        let row = lines.next("damage background", 5)?;
        damage_background = json!({"offset": ints(&row[..2])?, "position": ints(&row[2..4])?,
            "image": reference(&row[4], &mut refs)});
    } else if lines.remaining() > 0 {
        warnings.push("Incomplete optional damage section; omitted");
    }
    // Keep remaining dim/HUD settings verbatim as token rows, not interpreted.
    let unparsed = lines.rows[lines.cursor..].to_vec();
    Ok((json!({
        "views": views, "gauges": gauges, "gear": gears, "hands": hands,
        "mirror_rect": mirror, "driver_camera_rect": driver_cam,
        "damage": damage, "damage_background": damage_background,
        "unparsed_tail": unparsed, "warnings": warnings
    }), refs))
}

fn camera_metadata(bytes: &[u8]) -> Result<Value> {
    let decoded = crate::support::descriptor::car_text(bytes)
        .ok_or_else(|| invalid("could not decode car camera descriptor"))?;
    let mut lines = Lines::parse(decoded.as_bytes())?;
    lines.next("car name", 1)?;
    let marker = lines.next("drivable marker", 1)?;
    if marker.join(" ") != "START OF DRIVABLE STUFF" {
        return Err(invalid("car descriptor missing drivable marker"));
    }
    let driver = floats(&lines.next("driver offset", 3)?[..3])?;
    let head = floats(&lines.next("head angles", 2)?[..2])?;
    let mirror = floats(&lines.next("mirror camera", 4)?[..4])?;
    Ok(json!({"driver_offset": driver, "head_angles": head, "mirror_offset": &mirror[..3],
        "mirror_fov": mirror[3]}))
}

// Strictly stop at EOF between maps, not on a damaged block.
fn pixelmaps(path: &Path) -> Result<Vec<PixelMap>> {
    let mut file = BufReader::new(File::open(path)?);
    let mut maps = Vec::new();
    while !file.fill_buf()?.is_empty() {
        let pm = PixelMap::load(&mut file).map_err(|e| invalid(format!("{}: {:?}", path.display(), e)))?;
        maps.push(pm);
    }
    if maps.is_empty() { return Err(invalid(format!("no maps in {}", path.display()))); }
    Ok(maps)
}
fn rgba(pm: &PixelMap, palette: &PixelMap) -> Result<Vec<u8>> {
    let pixels = usize::from(pm.w) * usize::from(pm.h);
    if pm.unit_bytes != 1 || pixels == 0 || pm.data.len() != pixels {
        return Err(invalid(format!("{}: expected tightly packed 8-bit indexed pixels; got {}x{}, {} bytes/unit, {} bytes", pm.name, pm.w, pm.h, pm.unit_bytes, pm.data.len())));
    }
    if palette.unit_bytes != 4 || palette.data.len() < 256 * 4 {
        return Err(invalid("expected 256-entry, four-byte BRender palette"));
    }
    let mut output = Vec::with_capacity(pixels * 4);
    for &index in &pm.data {
        let i = usize::from(index) * 4;
        output.extend_from_slice(&[palette.data[i+1], palette.data[i+2], palette.data[i+3],
            if index == 0 { 0 } else { 255 }]);
    }
    Ok(output)
}
fn write_png(path: &Path, pm: &PixelMap, palette: &PixelMap) -> Result<()> {
    let rgba = rgba(pm, palette)?;
    let mut encoder = png::Encoder::new(File::create(path)?, pm.w.into(), pm.h.into());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&rgba)?;
    Ok(())
}
fn prepare_output(output: &Path) -> Result<()> {
    fs::create_dir_all(output)?;
    if fs::read_dir(output)?.next().is_some() {
        return Err(invalid(format!("output directory must be empty: {}", output.display())));
    }
    Ok(())
}
fn export_maps(path: &Path, key: &str, palette: &PixelMap, output: &Path, counter: &mut usize) -> Result<Vec<Value>> {
    let mut entries = Vec::new();
    for pm in pixelmaps(path)? {
        let file = format!("sprite_{:04}.png", *counter);
        *counter += 1;
        write_png(&output.join(&file), &pm, palette)?;
        entries.push(json!({"reference": key, "name": pm.name, "file": file,
            "width": pm.w, "height": pm.h}));
    }
    Ok(entries)
}
fn find_pixelmap(root: &Path, resolution: &Path, name: &str) -> Result<PathBuf> {
    for folder in [resolution, root] {
        if let Ok(dir) = child(folder, "PIXELMAP") {
            if let Ok(path) = child(&dir, name) { return Ok(path); }
        }
    }
    Err(invalid(format!("pixelmap not found: {}", name)))
}
fn save_manifest(output: &Path, manifest: &Value) -> Result<()> {
    fs::write(output.join("cockpit.json"), serde_json::to_vec_pretty(manifest)?)?;
    // Inline JSON enables offline preview over file:// without fetch or a server.
    let data = serde_json::to_string(manifest)?.replace('<', "\\u003c");
    let page = include_str!("cockpit_preview.html").replace("__MANIFEST_JSON__", &data);
    fs::write(output.join("preview.html"), page)?;
    Ok(())
}

pub fn export_cockpit(root: &Path, car: &str, output: &Path, resolution: &str) -> Result<()> {
    // Some low-resolution releases keep their layout directly in DATA.
    let resolution_dir = if resolution == "." {
        root.to_path_buf()
    } else {
        child(root, resolution)?
    };
    let layout = descriptor(&resolution_dir, car)?;
    let (mut manifest, refs) = parse_layout(&fs::read(&layout)?)?;
    manifest["schema_version"] = json!(1);
    manifest["descriptor"] = json!(layout.file_name().unwrap_or_default().to_string_lossy());
    manifest["resolution_folder"] = json!(resolution);
    manifest["alpha_policy"] = json!("index zero is transparent; all other indices opaque");
    // Independent metadata is optional; report failures instead of guessing.
    match descriptor(root, car).and_then(|p| Ok(fs::read(p)?)).and_then(|b| camera_metadata(&b)) {
        Ok(metadata) => manifest["camera"] = metadata,
        Err(e) => manifest["warnings"].as_array_mut().ok_or_else(|| invalid("invalid warning array"))?
            .push(json!(format!("Camera metadata omitted: {}", e))),
    }
    let palette_dir = child(&child(root, "REG")?, "PALETTES")?;
    let palettes = pixelmaps(&child(&palette_dir, "DRRENDER.PAL")?)?;
    let palette = &palettes[0];
    // Resolve every required input before creating the destination.
    let resolved: Vec<_> = refs.iter().map(|r| Ok((r.clone(), find_pixelmap(root, &resolution_dir, r)?)))
        .collect::<Result<_>>()?;
    prepare_output(output)?;
    let mut counter = 0;
    let mut images = Vec::new();
    for (key, path) in resolved {
        images.extend(export_maps(&path, &key, palette, output, &mut counter)?);
    }
    manifest["images"] = json!(images);
    save_manifest(output, &manifest)?;
    Ok(())
}

pub fn export_pix(input: &Path, palette: &Path, output: &Path) -> Result<()> {
    let palettes = pixelmaps(palette)?;
    prepare_output(output)?;
    let key = input.file_name().unwrap_or_default().to_string_lossy().to_ascii_uppercase();
    let mut counter = 0;
    let images = export_maps(input, &key, &palettes[0], output, &mut counter)?;
    save_manifest(output, &json!({"schema_version": 1, "images": images,
        "alpha_policy": "index zero is transparent; all other indices opaque"}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> &'static [u8] {
        b"v0.pix\n0 0 10 10\nv1.pix\n1 2 3 4\nv2.pix\n0 0 10 10\n\
d 1 2 s.pix 4\na 1 2 s2.pix 3 4 5 6 7 8 9 100\n\
d 3 4 t.pix\na 3 4 t2.pix 1 2 3 4 5 6 7\n\
2 3 gear.pix\n4 5\n2\n1 2 left.pix 3 4 right.pix\n0 0 none 5 6 right2.pix\n\
1 2 3 4\n5 6 7 8\n"
    }
    #[test]
    fn parses_layout_and_references() {
        let (doc, refs) = parse_layout(layout()).unwrap();
        assert_eq!(doc["views"][1]["direction"], "left");
        assert_eq!(doc["gauges"][1]["maximum"], 100);
        assert_eq!(doc["hands"][1]["left"]["image"], Value::Null);
        assert_eq!(doc["gear"][1]["image"], "GEAR.PIX");
        assert!(refs.contains("RIGHT2.PIX"));
        assert!(!refs.contains("NONE"));
    }
    #[test]
    fn rejects_invalid_and_short_input() {
        assert!(parse_layout(b"@encoded\n").is_err());
        assert!(parse_layout(b"v.pix\n0 0 2 2\n").is_err());
    }
    #[test]
    fn preserves_views_when_auxiliary_layout_is_unknown() {
        let (doc,refs)=parse_layout(b"a.pix\n0 0 5 5\nb.pix\n0 0 5 5\nc.pix\n0 0 5 5\nunknown\n").unwrap();
        assert_eq!(doc["views"].as_array().unwrap().len(),3);
        assert!(refs.contains("A.PIX"));
        assert!(doc["warnings"][0].as_str().unwrap().contains("Only three"));
    }
    #[test]
    fn sprite_alpha_and_rgb() {
        let mut image = PixelMap::default();
        image.w = 2;
        image.h = 1;
        image.unit_bytes = 1;
        image.data = vec![0, 1];
        let mut palette = PixelMap::default();
        palette.unit_bytes = 4;
        palette.data = vec![0; 1024];
        palette.data[5..8].copy_from_slice(&[17, 32, 99]);
        assert_eq!(rgba(&image, &palette).unwrap(), vec![0,0,0,0,17,32,99,255]);
        image.data.pop();
        assert!(rgba(&image, &palette).is_err());
    }
    #[test]
    fn parses_camera() {
        let v = camera_metadata(b"fixture\nSTART OF DRIVABLE STUFF\n1,2,3\n45,50\n0,1,2,60\n").unwrap();
        assert_eq!(v["mirror_fov"], json!(60.0));
        assert_eq!(v["driver_offset"], json!([1.0,2.0,3.0]));
    }
}


pub struct PreviewSprite {
    pub label: String,
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}
/// One descriptor view, even when several directions share the same PIX.
pub struct PreviewView {
    pub direction: String,
    pub reference: Option<String>,
    pub image_index: Option<usize>,
    pub detail: String,
}
pub struct PreviewSprites {
    pub images: Vec<PreviewSprite>,
    pub views: Vec<PreviewView>,
    pub warnings: Vec<String>,
    pub metadata: String,
}
pub fn default_palette(root: &Path) -> Result<PathBuf> {
    child(&child(&child(root, "REG")?, "PALETTES")?, "DRRENDER.PAL")
}
fn preview_maps(path: &Path, label: &str, palette: &PixelMap, images: &mut Vec<PreviewSprite>, bytes: &mut usize) -> Result<()> {
    for p in pixelmaps(path)? {
        let decoded_size = usize::from(p.w) * usize::from(p.h) * 4;
        if images.len() >= 128 || bytes.saturating_add(decoded_size) > 96 * 1024 * 1024 {
            return Err(invalid("preview limit reached; export for all sprites"));
        }
        let pixels = rgba(&p, palette)?;
        *bytes += pixels.len();
        images.push(PreviewSprite {
            label: format!("{} / {}", label, p.name), width: p.w.into(), height: p.h.into(), pixels,
        });
    }
    Ok(())
}
pub fn preview_pix(input: &Path, palette: &Path) -> Result<PreviewSprites> {
    let palettes = pixelmaps(palette)?;
    let mut images = Vec::new();
    let mut bytes = 0usize;
    preview_maps(input, &input.file_name().unwrap_or_default().to_string_lossy(), &palettes[0], &mut images, &mut bytes)?;
    Ok(PreviewSprites { images, views: Vec::new(), warnings: Vec::new(), metadata: "Indexed sprite inspection; palette index 0 is transparent.".into() })
}
// Direction records are independent from deduplicated images. A shared
// filename is a valid alias, not a missing side view.
fn view_records(doc: &Value, loaded: &BTreeMap<String, (Option<usize>, String)>) -> Vec<PreviewView> {
    doc["views"].as_array().into_iter().flatten().map(|v| {
        let direction = v["direction"].as_str().unwrap_or("view").to_owned();
        let reference = v["image"].as_str().map(str::to_owned);
        let (image_index,detail) = match &reference {
            Some(key) => loaded.get(key).cloned().unwrap_or((None,"Reference was not loaded".into())),
            None => (None,"No image specified by the descriptor".into()),
        };
        PreviewView {direction,reference,image_index,detail}
    }).collect()
}
pub fn preview_cockpit(root: &Path, car: &str, resolution: &str) -> Result<PreviewSprites> {
    let dir = if resolution == "." { root.to_path_buf() } else { child(root, resolution)? };
    let layout = descriptor(&dir, car)?;
    let (mut doc, mut refs) = parse_layout(&fs::read(layout)?)?;
    let palettes = pixelmaps(&default_palette(root)?)?;
    let mut ordered = Vec::<(String, String)>::new();
    // Prioritize directional artwork. Keep aliases in the separate view records.
    if let Some(views) = doc["views"].as_array() {
        for v in views {
            if let Some(key) = v["image"].as_str() {
                if refs.remove(key) {
                    let directions: Vec<&str> = views.iter().filter(|item|item["image"].as_str()==Some(key))
                        .filter_map(|item|item["direction"].as_str()).collect();
                    ordered.push((key.to_owned(), format!("{} / {}", directions.join(" + "), key)));
                }
            }
        }
    }
    ordered.extend(refs.into_iter().map(|key| (key.clone(), key)));
    let mut images = Vec::new();
    let mut bytes = 0usize;
    let mut issues = Vec::new();
    let mut loaded = BTreeMap::new();
    for (key, label) in ordered {
        let first = images.len();
        // Do not let an unsupported auxiliary PIX panic erase other loaded views.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let path = find_pixelmap(root, &dir, &key)?;
            preview_maps(&path, &label, &palettes[0], &mut images, &mut bytes)
        })).unwrap_or_else(|_| Err(invalid("legacy pixelmap parser rejected this file")));
        let index = if images.len()>first {Some(first)} else {None};
        let detail = match result {
            Ok(()) if index.is_some() => format!("{} image(s) loaded",images.len()-first),
            Ok(()) => "File contained no usable images".into(),
            Err(e) => {
                issues.push(format!("{}: {}", key, e));
                format!("{}",e)
            }
        };
        loaded.insert(key,(index,detail));
    }
    let views = view_records(&doc,&loaded);
    if images.is_empty() { return Err(invalid(format!("no previewable sprites: {}", issues.join("; ")))); }
    let mut warnings: Vec<String> = doc["warnings"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
    warnings.extend(issues.iter().cloned());
    doc["preview_warnings"] = json!(issues);
    doc["view_status"] = json!(views.iter().map(|v| json!({"direction":v.direction,"reference":v.reference,"image_index":v.image_index,"detail":v.detail})).collect::<Vec<_>>());
    Ok(PreviewSprites { images, views, warnings, metadata: serde_json::to_string_pretty(&doc)? })
}

#[cfg(test)]
mod view_tests {
    use super::*;
    #[test]
    fn aliases_and_missing_views_are_distinguished() {
        let doc = json!({"views":[{"direction":"forward","image":"A.PIX"},{"direction":"left","image":"A.PIX"},{"direction":"right","image":null}]});
        let loaded = BTreeMap::from([("A.PIX".to_owned(),(Some(0),"loaded".to_owned()))]);
        let views=view_records(&doc,&loaded);
        assert_eq!(views.len(),3);
        assert_eq!(views[0].image_index,Some(0));
        assert_eq!(views[1].image_index,Some(0));
        assert_eq!(views[2].image_index,None);
        assert!(views[2].detail.contains("No image specified"));
    }
    #[test]
    fn failed_side_reference_reports_reason() {
        let doc=json!({"views":[{"direction":"left","image":"L.PIX"}]});
        let loaded=BTreeMap::from([("L.PIX".to_owned(),(None,"missing file".to_owned()))]);
        let views=view_records(&doc,&loaded);
        assert_eq!(views[0].reference.as_deref(),Some("L.PIX"));
        assert_eq!(views[0].image_index,None);
        assert_eq!(views[0].detail,"missing file");
    }
}
