//! Native local asset browser. Keep parsing/export logic in the existing modules.
use crate::{cockpit, export};
use eframe::egui::{self, Color32, Pos2, Sense, Shape, Stroke, Vec2};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind { Vehicle, Mesh, Cockpit, Sprite }
impl Kind {
    fn title(self) -> &'static str {
        match self { Self::Vehicle => "Vehicles", Self::Mesh => "Meshes", Self::Cockpit => "Cockpits", Self::Sprite => "Sprites" }
    }
}

#[derive(Clone, Debug)]
struct Asset {
    kind: Kind,
    path: PathBuf,
    resolution: String,
    label: String,
}
impl Asset {
    fn filename(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }
    fn stem(&self) -> String {
        self.path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
    }
}
fn find_dir(root: &Path, name: &str) -> Option<PathBuf> {
    let direct = root.join(name);
    if direct.is_dir() { return Some(direct); }
    fs::read_dir(root).ok()?.filter_map(|e| e.ok())
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name) && e.path().is_dir())
        .map(|e| e.path())
}
fn data_root(path: &Path) -> Result<PathBuf, String> {
    let root = find_dir(path, "DATA").unwrap_or_else(|| path.to_path_buf());
    if ["CARS", "MODELS", "PIXELMAP"].iter().any(|n| find_dir(&root,n).is_some()) {
        Ok(root)
    } else {
        Err("Choose the installed DATA directory or its immediate parent.".into())
    }
}
fn list(root: &Path, folder: &str, kind: Kind, resolution: &str, extensions: &[&str], assets: &mut Vec<Asset>) {
    if let Some(dir) = find_dir(root, folder) {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() { continue; }
                let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
                if !extensions.iter().any(|s| ext.eq_ignore_ascii_case(s)) { continue; }
                let file = entry.file_name().to_string_lossy().into_owned();
                // DATA/CARS normally contains resolution-independent descriptions,
                // so list a root cockpit only when its first plaintext token looks
                // like a pixelmap reference. Subdirectory descriptors need no guess.
                if kind == Kind::Vehicle {
                    let bytes = match fs::read(&path) { Ok(b) => b, Err(_) => continue };
                    if crate::support::descriptor::car_text(&bytes).is_none() { continue; }
                }
                if kind == Kind::Cockpit && resolution == "." {
                    let bytes = match fs::read(&path) { Ok(b) => b, Err(_) => continue };
                    let cockpit_like = crate::support::descriptor::candidates(&bytes).iter().any(|b| {
                        let content = String::from_utf8_lossy(b);
                        let first = content.lines().map(|s| s.split("//").next().unwrap_or("").trim())
                            .find(|s| !s.is_empty()).unwrap_or("").split_whitespace().next().unwrap_or("");
                        first.to_ascii_lowercase().ends_with(".pix")
                    });
                    if !cockpit_like { continue; }
                }
                let label = if resolution == "." { file } else { format!("{}  ·  {}", file, resolution) };
                assets.push(Asset { kind, path, resolution: resolution.to_owned(), label });
            }
        }
    }
}
fn scan(path: &Path) -> Result<(PathBuf, Vec<Asset>), String> {
    let root = data_root(path)?;
    let mut assets = Vec::new();
    list(&root, "CARS", Kind::Vehicle, ".", &["enc","txt"], &mut assets);
    list(&root, "MODELS", Kind::Mesh, ".", &["dat"], &mut assets);
    list(&root, "PIXELMAP", Kind::Sprite, ".", &["pix"], &mut assets);
    list(&root, "CARS", Kind::Cockpit, ".", &["enc", "txt"], &mut assets);
    if let Ok(entries) = fs::read_dir(&root) {
        for e in entries.flatten() {
            if !e.path().is_dir() { continue; }
            let resolution = e.file_name().to_string_lossy().into_owned();
            // Resolution-specific directories contain CARS and/or PIXELMAP.
            if find_dir(&e.path(), "CARS").is_some() {
                list(&e.path(), "CARS", Kind::Cockpit, &resolution, &["enc","txt"], &mut assets);
                list(&e.path(), "PIXELMAP", Kind::Sprite, &resolution, &["pix"], &mut assets);
            }
        }
    }
    assets.sort_by(|a,b| a.label.to_ascii_lowercase().cmp(&b.label.to_ascii_lowercase()));
    Ok((root, assets))
}

enum Preview { Geometry(export::PreviewGeometry), Sprites(cockpit::PreviewSprites) }
enum JobResult {
    Preview(Result<Preview, String>),
    Export(Result<PathBuf, String>),
}
type Job = Receiver<JobResult>;
fn safe_task<T>(task: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(task)).unwrap_or_else(|panic| {
        let message = panic.downcast_ref::<String>().map(String::as_str)
            .or_else(|| panic.downcast_ref::<&str>().copied()).unwrap_or("unknown parser panic");
        Err(format!("Legacy parser rejected this input: {}", message))
    })
}

struct Studio {
    source: String,
    root: Option<PathBuf>,
    palette: Option<PathBuf>,
    assets: Vec<Asset>,
    filter: Kind,
    query: String,
    selection: Option<Asset>,
    preview: Option<Preview>,
    texture: Option<egui::TextureHandle>,
    render_key: Option<[u32;5]>,
    sprite_index: usize,
    yaw: f32,
    pitch: f32,
    zoom: f32,
    sprite_zoom: f32,
    wireframe: bool,
    status: String,
    last_output: Option<PathBuf>,
    job: Option<Job>,
}
impl Default for Studio {
    fn default() -> Self {
        Self {
            source: String::new(), root: None, palette: None, assets: Vec::new(),
            filter: Kind::Vehicle, query: String::new(), selection: None, preview: None,
            texture: None, render_key: None, sprite_index: 0, yaw: 0.6, pitch: 0.25, zoom: 1.0,
            sprite_zoom: 1.0, wireframe: false, status: "Choose a local DATA folder to begin.".into(),
            last_output: None, job: None,
        }
    }
}
impl Studio {
    fn scan_source(&mut self) {
        match scan(Path::new(self.source.trim())) {
            Ok((root, assets)) => {
                self.source = root.display().to_string();
                self.palette = cockpit::default_palette(&root).ok();
                self.root = Some(root);
                self.assets = assets;
                if !self.assets.iter().any(|a| a.kind == self.filter) {
                    if let Some(first) = self.assets.first() { self.filter = first.kind; }
                }
                self.selection = None;
                self.preview = None;
                self.texture = None;
                self.render_key = None;
                self.status = format!("Found {} asset entries. Encoded TXT/ENC descriptions are read in memory.", self.assets.len());
            }
            Err(e) => self.status = e,
        }
    }
    fn launch_preview(&mut self, asset: Asset, ctx: &egui::Context) {
        let Some(root) = self.root.clone() else { return; };
        let palette = self.palette.clone();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let selected = asset.clone();
        self.selection = Some(asset);
        self.preview = None;
        self.texture = None;
                self.render_key = None;
        self.sprite_index = 0;
        self.zoom = 1.0;
        self.status = format!("Reading {}…", selected.label);
        self.job = Some(rx);
        thread::spawn(move || {
            let result = safe_task(|| match selected.kind {
                Kind::Vehicle | Kind::Mesh => export::preview(&selected.path, selected.kind == Kind::Mesh)
                    .map(Preview::Geometry).map_err(|e| e.to_string()),
                Kind::Cockpit => cockpit::preview_cockpit(&root, &selected.filename(), &selected.resolution)
                    .map(Preview::Sprites).map_err(|e| e.to_string()),
                Kind::Sprite => {
                    let pal = palette.as_ref().ok_or_else(|| "Choose a render palette first.".to_owned())?;
                    cockpit::preview_pix(&selected.path, pal).map(Preview::Sprites).map_err(|e| e.to_string())
                }
            });
            let _ = tx.send(JobResult::Preview(result));
            ctx.request_repaint();
        });
    }
    fn launch_export(&mut self, target: PathBuf, ctx: &egui::Context) {
        let Some(asset) = self.selection.clone() else { return; };
        let Some(root) = self.root.clone() else { return; };
        let palette = self.palette.clone();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.job = Some(rx);
        self.status = format!("Exporting to {}…", target.display());
        thread::spawn(move || {
            let result = safe_task(|| {
                match asset.kind {
                    Kind::Mesh | Kind::Vehicle => export::run(&asset.path, &target, asset.kind == Kind::Mesh),
                    Kind::Cockpit => cockpit::export_cockpit(&root, &asset.filename(), &target, &asset.resolution),
                    Kind::Sprite => {
                        let pal = palette.as_ref().ok_or_else(|| "Choose a render palette first.".to_owned())?;
                        cockpit::export_pix(&asset.path,pal,&target)
                    }
                }.map_err(|e| e.to_string())?;
                Ok(target)
            });
            let _ = tx.send(JobResult::Export(result));
            ctx.request_repaint();
        });
    }
    fn poll(&mut self, ctx: &egui::Context) {
        let answer = match self.job.as_ref().map(Receiver::try_recv) {
            Some(Ok(result)) => result,
            Some(Err(TryRecvError::Disconnected)) => {
                self.job = None;
                self.status = "Worker disconnected before reporting a result.".into();
                return;
            }
            Some(Err(TryRecvError::Empty)) => { ctx.request_repaint_after(Duration::from_millis(100)); return; }
            None => return,
        };
        self.job = None;
        match answer {
            JobResult::Preview(Ok(preview)) => {
                self.preview = Some(preview);
                self.sprite_index = 0;
                self.update_texture(ctx);
                self.status = match &self.preview {
                    Some(Preview::Sprites(s)) if !s.views.is_empty() => format!("Cockpit: {}/{} viewing directions available; {} warning(s).",s.views.iter().filter(|v|v.image_index.is_some()).count(),s.views.len(),s.warnings.len()),
                    _ => "Preview ready.".into(),
                };
            }
            JobResult::Preview(Err(err)) | JobResult::Export(Err(err)) => self.status = err,
            JobResult::Export(Ok(path)) => {
                self.status = format!("Export complete: {}", path.display());
                self.last_output = Some(path);
            }
        }
    }
    fn update_texture(&mut self, ctx: &egui::Context) {
        self.texture = match &self.preview {
            Some(Preview::Sprites(s)) => s.images.get(self.sprite_index).map(|image| {
                ctx.load_texture("sprite_preview", egui::ColorImage::from_rgba_unmultiplied(
                    [image.width,image.height], &image.pixels), egui::TextureOptions::NEAREST)
            }),
            _ => None,
        };
    }
    fn export_dialog(&mut self, extension: &str, ctx: &egui::Context) {
        let Some(asset) = self.selection.as_ref() else { return; };
        let destination = if asset.kind == Kind::Vehicle || asset.kind == Kind::Mesh {
            let name = format!("{}.{}",asset.stem(),extension);
            rfd::FileDialog::new().set_file_name(&name).add_filter(extension,&[extension]).save_file()
                .map(|mut path| { path.set_extension(extension); path })
        } else {
            let suffix = if asset.kind == Kind::Cockpit { "cockpit" } else { "sprites" };
            let name = format!("{}_{}",asset.stem(),suffix);
            rfd::FileDialog::new().pick_folder().map(|parent| unique_dir(&parent,&name))
        };
        if let Some(path) = destination { self.launch_export(path,ctx); }
    }
}
fn unique_dir(parent: &Path, name: &str) -> PathBuf {
    let initial = parent.join(name);
    if !initial.exists() { return initial; }
    for index in 2.. {
        let candidate = parent.join(format!("{}_{}", name, index));
        if !candidate.exists() { return candidate; }
    }
    unreachable!()
}
fn open_output(path: &Path) -> Result<(), String> {
    let folder = if path.is_dir() { path } else { path.parent().unwrap_or_else(|| Path::new(".")) };
    #[cfg(target_os = "macos")]
    let command = "open";
    #[cfg(target_os = "windows")]
    let command = "explorer";
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let command = "xdg-open";
    std::process::Command::new(command).arg(folder).spawn().map(|_| ()).map_err(|e| e.to_string())
}
fn project(p: [f32;3], center: [f32;3], yaw: f32, pitch: f32) -> [f32;3] {
    let [x,y,z] = [p[0]-center[0],p[1]-center[1],p[2]-center[2]];
    let (sy,cy) = yaw.sin_cos();
    let (sp,cp) = pitch.sin_cos();
    let xx = cy*x + sy*z;
    let zz = -sy*x + cy*z;
    [xx, cp*y-sp*zz, sp*y+cp*zz]
}
fn geometry_view(ui: &mut egui::Ui, g: &export::PreviewGeometry, yaw: &mut f32, pitch: &mut f32, zoom: f32, wireframe: bool, texture: &mut Option<egui::TextureHandle>, render_key: &mut Option<[u32;5]>) {
    let size = ui.available_size().max(Vec2::new(150.0,150.0));
    let (response,painter) = ui.allocate_painter(size,Sense::drag());
    let rect = response.rect;
    painter.rect_filled(rect, 4.0, Color32::from_rgb(23,29,32));
    let lines = Stroke::new(1.0,Color32::from_rgb(38,48,51));
    for i in 1..10 {
        let x = rect.left()+rect.width()*i as f32/10.0;
        let y = rect.top()+rect.height()*i as f32/10.0;
        painter.line_segment([Pos2::new(x,rect.top()),Pos2::new(x,rect.bottom())],lines);
        painter.line_segment([Pos2::new(rect.left(),y),Pos2::new(rect.right(),y)],lines);
    }
    if response.dragged() {
        let delta = response.drag_delta();
        *yaw += delta.x*0.009;
        *pitch = (*pitch - delta.y*0.009).clamp(-1.5,1.5);
    }
    if !wireframe && !g.textures.is_empty() {
        let ratio = (800.0 / rect.width().max(rect.height())).min(1.0);
        let w = (rect.width()*ratio).max(1.0) as usize;
        let h = (rect.height()*ratio).max(1.0) as usize;
        let key = [w as u32,h as u32,yaw.to_bits(),pitch.to_bits(),zoom.to_bits()];
        if *render_key != Some(key) || texture.is_none() {
            let pixels = crate::preview_render::raster(g,w,h,*yaw,*pitch,zoom);
            let image = egui::ColorImage::from_rgba_unmultiplied([w,h],&pixels);
            if let Some(t) = texture.as_mut() { t.set(image,egui::TextureOptions::NEAREST); }
            else { *texture=Some(ui.ctx().load_texture("model_render",image,egui::TextureOptions::NEAREST)); }
            *render_key=Some(key);
        }
        if let Some(t)=texture.as_ref(){
            painter.image(t.id(),rect,egui::Rect::from_min_max(Pos2::ZERO,Pos2::new(1.,1.)),Color32::WHITE);
        }
        return;
    }
    let mut center = [0.0;3];
    let mut extent = 0.0_f32;
    for axis in 0..3 {
        center[axis] = (g.bounds[0][axis]+g.bounds[1][axis])*0.5;
        extent = extent.max(g.bounds[1][axis]-g.bounds[0][axis]);
    }
    let scale = rect.width().min(rect.height())*0.72*zoom/extent.max(0.0001);
    let mut faces: Vec<_> = g.triangles.iter().map(|triangle| {
        let p = triangle.map(|v| project(v,center,*yaw,*pitch));
        let depth = (p[0][2]+p[1][2]+p[2][2])/3.0;
        (depth,p)
    }).collect();
    faces.sort_by(|a,b| a.0.total_cmp(&b.0));
    let mut shapes = Vec::with_capacity(faces.len());
    for (_,p) in faces {
        let screen: Vec<_> = p.iter().map(|v| rect.center()+Vec2::new(v[0]*scale,-v[1]*scale)).collect();
        if wireframe {
            shapes.push(Shape::closed_line(screen,Stroke::new(0.8,Color32::from_rgb(132,190,171))));
        } else {
            let ax = p[1][0]-p[0][0]; let ay = p[1][1]-p[0][1]; let az = p[1][2]-p[0][2];
            let bx = p[2][0]-p[0][0]; let by = p[2][1]-p[0][1]; let bz = p[2][2]-p[0][2];
            let n = [ay*bz-az*by,az*bx-ax*bz,ax*by-ay*bx];
            let len = (n[0]*n[0]+n[1]*n[1]+n[2]*n[2]).sqrt().max(0.000001);
            let light = ((n[0]*0.3+n[1]*0.6+n[2]*0.7)/len).abs().min(1.0);
            let c = (80.0+90.0*light) as u8;
            shapes.push(Shape::convex_polygon(screen,Color32::from_rgb(c/2,c,c.saturating_add(12)),Stroke::new(0.5,Color32::from_rgb(37,53,49))));
        }
    }
    painter.with_clip_rect(rect).extend(shapes);
}
impl eframe::App for Studio {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll(ctx);
        let busy = self.job.is_some();
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("BRRR");
                ui.separator();
                ui.label("BRender Asset Studio");
                if busy { ui.spinner(); }
            });
            ui.horizontal(|ui| {
                ui.add_enabled(!busy,egui::TextEdit::singleline(&mut self.source)
                    .hint_text("Local DATA directory").desired_width(470.0));
                if ui.add_enabled(!busy,egui::Button::new("Open folder…")).clicked() {
                    if let Some(path) = rfd::FileDialog::new().pick_folder() {
                        self.source = path.display().to_string();
                        self.scan_source();
                    }
                }
                if ui.add_enabled(!busy,egui::Button::new("Scan")).clicked() { self.scan_source(); }
                if ui.add_enabled(!busy,egui::Button::new("Choose palette…")).clicked() {
                    if let Some(path) = rfd::FileDialog::new().add_filter("BRender palette",&["pal","PAL"]).pick_file() {
                        self.palette=Some(path);
                        self.status="Custom palette selected for standalone sprites.".into();
                    }
                }
            });
        });
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                if busy { ui.spinner(); }
                ui.label(&self.status);
                if let Some(path) = &self.last_output {
                    if ui.button("Open output folder").clicked() {
                        if let Err(e) = open_output(path) { self.status = e; }
                    }
                }
            });
        });
        let mut picked = None;
        egui::SidePanel::left("assets").default_width(285.0).min_width(210.0).show(ctx,|ui| {
            ui.heading("Asset library");
            ui.horizontal_wrapped(|ui| {
                for kind in [Kind::Vehicle,Kind::Mesh,Kind::Cockpit,Kind::Sprite] {
                    let count = self.assets.iter().filter(|a| a.kind==kind).count();
                    ui.selectable_value(&mut self.filter,kind,format!("{} ({})",kind.title(),count));
                }
            });
            ui.add(egui::TextEdit::singleline(&mut self.query).hint_text("Search assets"));
            ui.separator();
            let query = self.query.to_ascii_lowercase();
            egui::ScrollArea::vertical().show(ui,|ui| {
                for asset in self.assets.iter().filter(|a| a.kind==self.filter && a.label.to_ascii_lowercase().contains(&query)) {
                    let selected = self.selection.as_ref().map(|s| s.path==asset.path && s.kind==asset.kind).unwrap_or(false);
                    if ui.add_enabled(!busy,egui::SelectableLabel::new(selected,&asset.label)).clicked() {
                        picked = Some(asset.clone());
                    }
                }
            });
        });
        if let Some(asset) = picked { self.launch_preview(asset,ctx); }
        let mut request_export = None;
        egui::SidePanel::right("inspector").default_width(265.0).min_width(220.0).show(ctx,|ui| {
            ui.heading("Inspector");
            if let Some(asset) = &self.selection {
                ui.label(&asset.label);
                ui.small(asset.path.display().to_string());
                ui.separator();
                match asset.kind {
                    Kind::Vehicle|Kind::Mesh => {
                        if ui.add_enabled(!busy,egui::Button::new("Export GLB…")).clicked() { request_export=Some("glb"); }
                        if ui.add_enabled(!busy,egui::Button::new("Export OBJ…")).clicked() { request_export=Some("obj"); }
                        ui.small("OBJ writes MTL and texture sidecars beside the model.");
                    }
                    Kind::Cockpit|Kind::Sprite => {
                        if ui.add_enabled(!busy,egui::Button::new("Export PNG package…")).clicked() { request_export=Some("png"); }
                        ui.small("Choose a parent directory; a new package folder will be created.");
                    }
                }
            }
            ui.separator();
            match &self.preview {
                Some(Preview::Geometry(g)) => {
                    ui.label(format!("Meshes: {}",g.mesh_count));
                    ui.label(format!("Triangles: {}",g.triangle_count));
                    ui.label(format!("Preview triangles: {}",g.triangles.len()));
                    ui.label(format!("Resolved textures: {}",g.textures.len()));
                    ui.label(format!("Textured preview faces: {} / {}",g.texture_ids.iter().filter(|id|id.is_some()).count(),g.triangles.len()));
                    if g.textures.is_empty() {ui.small("No local material/pixelmap matches. Geometry fallback.");}
                    else {ui.small("Nearest-neighbor texture preview; unresolved materials use flat color.");}
                }
                Some(Preview::Sprites(s)) => {
                    ui.label(format!("Images: {}",s.images.len()));
                    if let Some(p)=s.images.get(self.sprite_index) {
                        ui.label(format!("{} × {} px",p.width,p.height));
                    }
                    if !s.views.is_empty() {
                        ui.separator();
                        ui.label("Cockpit directions");
                        for view in &s.views {
                            ui.label(format!("{}: {}",view.direction,view.reference.as_deref().unwrap_or("none")));
                            if view.image_index.is_some(){ ui.small(&view.detail); }
                            else { ui.colored_label(Color32::from_rgb(240,180,110),&view.detail); }
                        }
                    }
                    if !s.warnings.is_empty() {
                        ui.collapsing(format!("Warnings ({})",s.warnings.len()),|ui| {
                            for warning in &s.warnings { ui.small(warning); }
                        });
                    }
                    egui::ScrollArea::vertical().show(ui,|ui| { ui.monospace(&s.metadata); });
                }
                None => { ui.label("Select an asset to inspect."); }
            }
        });
        if let Some(ext) = request_export { self.export_dialog(ext,ctx); }
        let mut texture_changed = false;
        egui::CentralPanel::default().show(ctx,|ui| {
            match &self.preview {
                Some(Preview::Geometry(g)) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.selectable_value(&mut self.wireframe,false,if g.textures.is_empty() {"Solid"} else {"Textured"});
                        ui.selectable_value(&mut self.wireframe,true,"Wireframe");
                        ui.add(egui::Slider::new(&mut self.zoom,0.3..=3.0).text("Zoom"));
                        if ui.button("Reset view").clicked() { self.yaw=0.6;self.pitch=0.25;self.zoom=1.0; }
                    });
                    ui.small(if !self.wireframe && !g.textures.is_empty() {"Drag to orbit • depth-tested textured inspection"} else {"Drag to orbit • geometry inspection"});
                    geometry_view(ui,g,&mut self.yaw,&mut self.pitch,self.zoom,self.wireframe,&mut self.texture,&mut self.render_key);
                }
                Some(Preview::Sprites(s)) => {
                    let old=self.sprite_index;
                    if !s.views.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            for direction in ["left","forward","right"] {
                                if let Some(view)=s.views.iter().find(|v|v.direction==direction) {
                                    let label=match direction {"left"=>"Look left","right"=>"Look right",_=>"Forward"};
                                    let response=ui.add_enabled(view.image_index.is_some(),egui::Button::new(label));
                                    let clicked=response.clicked();
                                    response.on_hover_text(format!("{}: {}",view.reference.as_deref().unwrap_or("none"),view.detail));
                                    if clicked { if let Some(index)=view.image_index { self.sprite_index=index; } }
                                }
                            }
                        });
                        ui.small("Select a viewing direction or inspect individual instrument and hand sprites below.");
                    }
                    egui::ComboBox::from_id_source("sprite").selected_text(s.images.get(self.sprite_index).map(|i| i.label.as_str()).unwrap_or("No image"))
                        .show_ui(ui,|ui| {
                            for (index,image) in s.images.iter().enumerate(){ ui.selectable_value(&mut self.sprite_index,index,&image.label); }
                        });
                    texture_changed=old!=self.sprite_index;
                    ui.add(egui::Slider::new(&mut self.sprite_zoom,1.0..=5.0).step_by(1.0).text("Pixel zoom"));
                    if let Some(texture)=&self.texture {
                        let size=texture.size_vec2()*self.sprite_zoom;
                        egui::ScrollArea::both().show(ui,|ui| {
                            let (rect,_) = ui.allocate_exact_size(size,Sense::hover());
                            let painter=ui.painter_at(rect);
                            painter.rect_filled(rect,0.0,Color32::from_gray(65));
                            let tile=12.0;
                            for y in 0..((rect.height()/tile).ceil() as usize) {
                                for x in 0..((rect.width()/tile).ceil() as usize) {
                                    if (x+y)%2==0 {
                                        let min=rect.min+Vec2::new(x as f32*tile,y as f32*tile);
                                        painter.rect_filled(egui::Rect::from_min_size(min,Vec2::splat(tile)).intersect(rect),0.0,Color32::from_gray(92));
                                    }
                                }
                            }
                            painter.image(texture.id(),rect,egui::Rect::from_min_max(Pos2::ZERO,Pos2::new(1.0,1.0)),Color32::WHITE);
                        });
                    }
                }
                None => {
                    ui.vertical_centered(|ui| {
                        ui.add_space(70.0);
                        ui.heading(if busy {"Reading asset…"} else {"Local asset preview"});
                        ui.label(if self.root.is_none() {"Open your DATA folder to browse its contents."} else if self.selection.is_some() && !busy {self.status.as_str()} else {"Select a vehicle, mesh, cockpit, or sprite in the asset library."});
                    });
                }
            }
        });
        if texture_changed { self.update_texture(ctx); ctx.request_repaint(); }
    }
}

pub fn run() -> eframe::Result<()> {
    let options=eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1240.0,800.0]).with_min_inner_size([880.0,600.0]),
        ..Default::default()
    };
    eframe::run_native("BRRR Asset Studio",options,Box::new(|cc| {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        Box::new(Studio::default())
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn orbit_preserves_origin() {
        assert_eq!(project([2.,3.,4.],[2.,3.,4.],0.7,0.2),[0.,0.,0.]);
    }
    #[test]
    fn finds_local_asset_folders() {
        let root=std::env::temp_dir().join(format!("brrr-desktop-scan-{}",std::process::id()));
        fs::create_dir_all(root.join("data/models")).unwrap();
        fs::write(root.join("data/models/test.dat"),b"synthetic placeholder").unwrap();
        let (data,assets)=scan(&root).unwrap();
        assert_eq!(data,root.join("data"));
        assert_eq!(assets.len(),1);
        assert_eq!(assets[0].kind,Kind::Mesh);
        fs::remove_dir_all(root).unwrap();
    }
}
