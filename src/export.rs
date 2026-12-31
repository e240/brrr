//! Headless, local asset conversion. No source assets are bundled or downloaded.
use crate::support::{actor::ActorNode, car::Car, mesh::Mesh, texture::PixelMap};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{self, Write},
    path::Path,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Matrix = [f32; 16];
const IDENTITY: Matrix = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];

fn invalid(message: impl Into<String>) -> Box<dyn std::error::Error> {
    io::Error::new(io::ErrorKind::InvalidData, message.into()).into()
}

// BRender stores four rows of three components. glTF stores column-major
// matrices for column vectors, so the three-component rows become columns.
fn actor_matrix(t: &[f32; 12]) -> Matrix {
    [
        t[0], t[1], t[2], 0., t[3], t[4], t[5], 0., t[6], t[7], t[8], 0.,
        t[9], t[10], t[11], 1.,
    ]
}
fn multiply(a: Matrix, b: Matrix) -> Matrix {
    let mut out = [0.; 16];
    for col in 0..4 {
        for row in 0..4 {
            out[col * 4 + row] = (0..4).map(|k| a[k * 4 + row] * b[col * 4 + k]).sum();
        }
    }
    out
}
fn position(m: Matrix, p: [f32; 3]) -> [f32; 3] {
    [
        m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12],
        m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13],
        m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14],
    ]
}

struct Node<'a> {
    name: String,
    matrix: Matrix,
    mesh: Option<&'a Mesh>,
    children: Vec<usize>,
    visible: bool,
}
impl<'a> Node<'a> {
    fn new(name: String, mesh: Option<&'a Mesh>, visible: bool) -> Self {
        Self { name, matrix: IDENTITY, mesh, children: Vec::new(), visible }
    }
}
struct Scene<'a> {
    nodes: Vec<Node<'a>>,
    car: Option<&'a Car>,
    raw_textures: Option<&'a HashMap<String, PixelMap>>,
}
impl<'a> Scene<'a> {
    fn new(name: String, car: Option<&'a Car>) -> Self {
        Self { nodes: vec![Node::new(name, None, true)], car, raw_textures: None }
    }
    fn add(&mut self, parent: usize, node: Node<'a>) -> usize {
        let index = self.nodes.len();
        self.nodes.push(node);
        self.nodes[parent].children.push(index);
        index
    }
    fn car(car: &'a Car) -> Result<Self> {
        let mut scene = Self::new(car.name.clone(), Some(car));
        // Each ActorNode depth maps to its real owning actor, not GPU state.
        let mut parents = vec![0usize];
        for node in car.actors.traverse() {
            let depth = car.actors.get_node_depth(node);
            if depth == 1 { continue; }
            parents.truncate(depth - 1);
            let parent = *parents.last().ok_or_else(|| invalid("invalid actor depth"))?;
            match node.data() {
                ActorNode::Actor { name, visible } => {
                    let id = scene.add(parent, Node::new(name.clone(), None, *visible));
                    parents.push(id);
                }
                ActorNode::Transform(t) => {
                    scene.nodes[parent].matrix = actor_matrix(t);
                }
                ActorNode::MeshfileRef(name) => {
                    let mesh = car.meshes.get(name)
                        .ok_or_else(|| invalid(format!("missing mesh {}", name)))?;
                    if scene.nodes[parent].visible {
                        scene.add(parent, Node::new(name.clone(), Some(mesh), true));
                    }
                }
                ActorNode::MaterialRef(name) => {
                    eprintln!("Note: actor-level material override {:?} not exported", name);
                }
                ActorNode::Root => {}
            }
        }
        Ok(scene)
    }
    fn raw(meshes: &'a [Mesh]) -> Self {
        let mut scene = Self::new("BRender meshes".into(), None);
        for mesh in meshes {
            scene.add(0, Node::new(mesh.name.clone(), Some(mesh), true));
        }
        scene
    }
    fn texture(&self, name: &str) -> Option<&'a PixelMap> {
        if let Some(textures) = self.raw_textures { return textures.get(&name.to_ascii_uppercase()); }
        let car = self.car?;
        let material = car.materials.get(name).or_else(|| {
            car.materials.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v)
        })?;
        let pixname = if material.pixelmap_name.is_empty() {
            name.to_ascii_lowercase().replace(".mat", ".pix")
        } else {
            material.pixelmap_name.clone()
        };
        car.textures.get(&pixname).or_else(|| {
            car.textures.iter().find(|(k, _)| k.eq_ignore_ascii_case(&pixname)).map(|(_, v)| v)
        })
    }
}

fn grouped(mesh: &Mesh) -> Result<BTreeMap<u16, Vec<u16>>> {
    if mesh.vertices.is_empty() || mesh.faces.is_empty() {
        return Err(invalid(format!("empty mesh {}", mesh.name)));
    }
    for v in &mesh.vertices {
        if !v.position.iter().chain(v.tex_coords.iter()).all(|v| v.is_finite()) {
            return Err(invalid(format!("non-finite vertex in {}", mesh.name)));
        }
    }
    let mut groups = BTreeMap::<u16, Vec<u16>>::new();
    for face in &mesh.faces {
        if face.material_id as usize > mesh.material_names.len() {
            return Err(invalid(format!("invalid material index in {}", mesh.name)));
        }
        for i in [face.v1, face.v2, face.v3] {
            if i as usize >= mesh.vertices.len() {
                return Err(invalid(format!("invalid triangle index in {}", mesh.name)));
            }
            groups.entry(face.material_id).or_default().push(i);
        }
    }
    Ok(groups)
}
fn material_name(mesh: &Mesh, id: u16) -> &str {
    if id == 0 { "unassigned" } else { &mesh.material_names[id as usize - 1] }
}
fn png_bytes(tex: &PixelMap) -> Result<Vec<u8>> {
    let expected = usize::from(tex.w) * usize::from(tex.h) * 4;
    if tex.unit_bytes != 4 || expected == 0 || tex.data.len() != expected {
        return Err(invalid(format!("unsupported RGBA dimensions for {}", tex.name)));
    }
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, tex.w.into(), tex.h.into());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&tex.data)?;
    }
    Ok(bytes)
}

#[derive(Default)]
struct Gltf {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    meshes: Vec<Value>,
    materials: Vec<Value>,
    images: Vec<Value>,
    textures: Vec<Value>,
    material_ids: HashMap<String, usize>,
}
impl Gltf {
    fn align(&mut self) {
        while self.bin.len() % 4 != 0 { self.bin.push(0); }
    }
    fn view(&mut self, bytes: &[u8], target: Option<u32>) -> usize {
        self.align();
        let mut view = json!({
            "buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len()
        });
        if let Some(target) = target { view["target"] = json!(target); }
        self.bin.extend_from_slice(bytes);
        self.views.push(view);
        self.views.len() - 1
    }
    fn accessor(&mut self, bytes: &[u8], target: u32, size: usize, kind: &str,
                component: u32, bounds: Option<([f32; 3], [f32; 3])>) -> usize {
        let view = self.view(bytes, Some(target));
        let mut acc = json!({
            "bufferView": view, "componentType": component, "count": size, "type": kind
        });
        if let Some((lo, hi)) = bounds {
            acc["min"] = json!(lo);
            acc["max"] = json!(hi);
        }
        self.accessors.push(acc);
        self.accessors.len() - 1
    }
    fn material(&mut self, scene: &Scene, name: &str) -> Result<usize> {
        if let Some(&id) = self.material_ids.get(name) { return Ok(id); }
        let mut pbr = json!({"metallicFactor": 0.0, "roughnessFactor": 1.0});
        let mut mat = json!({"name": name, "doubleSided": true});
        if let Some(tex) = scene.texture(name) {
            let view = self.view(&png_bytes(tex)?, None);
            let image = self.images.len();
            self.images.push(json!({"name": tex.name, "bufferView": view, "mimeType": "image/png"}));
            let texture = self.textures.len();
            self.textures.push(json!({"source": image, "sampler": 0}));
            pbr["baseColorTexture"] = json!({"index": texture});
            if tex.data.chunks_exact(4).any(|p| p[3] != 255) {
                mat["alphaMode"] = json!("BLEND");
            }
        } else if scene.car.is_some() && name != "unassigned" {
            eprintln!("Note: no texture for material {:?}", name);
        }
        mat["pbrMetallicRoughness"] = pbr;
        let id = self.materials.len();
        self.materials.push(mat);
        self.material_ids.insert(name.into(), id);
        Ok(id)
    }
    fn mesh(&mut self, scene: &Scene, mesh: &Mesh) -> Result<usize> {
        let groups = grouped(mesh)?;
        let mut vertices = Vec::new();
        let mut uvs = Vec::new();
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for v in &mesh.vertices {
            for j in 0..3 {
                lo[j] = lo[j].min(v.position[j]);
                hi[j] = hi[j].max(v.position[j]);
                vertices.extend_from_slice(&v.position[j].to_le_bytes());
            }
            // Mesh loader flipped V for OpenGL. glTF uses top-left UVs.
            uvs.extend_from_slice(&v.tex_coords[0].to_le_bytes());
            uvs.extend_from_slice(&(1.0 - v.tex_coords[1]).to_le_bytes());
        }
        let pos = self.accessor(&vertices, 34962, mesh.vertices.len(), "VEC3", 5126, Some((lo, hi)));
        let uv = self.accessor(&uvs, 34962, mesh.vertices.len(), "VEC2", 5126, None);
        let mut primitives = Vec::new();
        for (id, indices) in groups {
            let bytes: Vec<u8> = indices.iter().flat_map(|i| u32::from(*i).to_le_bytes()).collect();
            let acc = self.accessor(&bytes, 34963, indices.len(), "SCALAR", 5125, None);
            let material = self.material(scene, material_name(mesh, id))?;
            // Deliberately omit the legacy loader's incorrect shared normals.
            primitives.push(json!({
                "attributes": {"POSITION": pos, "TEXCOORD_0": uv},
                "indices": acc, "material": material, "mode": 4
            }));
        }
        let id = self.meshes.len();
        self.meshes.push(json!({"name": mesh.name, "primitives": primitives}));
        Ok(id)
    }
}

fn glb(scene: &Scene) -> Result<Vec<u8>> {
    let mut g = Gltf::default();
    let mut nodes = Vec::new();
    let mut cache = HashMap::<*const Mesh, usize>::new();
    for n in &scene.nodes {
        if !n.matrix.iter().all(|v| v.is_finite()) {
            return Err(invalid("non-finite actor transformation"));
        }
        let mut node = json!({"name": n.name, "matrix": n.matrix});
        if !n.children.is_empty() { node["children"] = json!(n.children); }
        if let Some(mesh) = n.mesh {
            let key = mesh as *const Mesh;
            let id = if let Some(&id) = cache.get(&key) { id } else {
                let id = g.mesh(scene, mesh)?;
                cache.insert(key, id);
                id
            };
            node["mesh"] = json!(id);
        }
        nodes.push(node);
    }
    if g.meshes.is_empty() { return Err(invalid("no visible meshes")); }
    g.align();
    let mut doc = json!({
        "asset": {"version": "2.0", "generator": "BRRR model exporter"},
        "scene": 0, "scenes": [{"nodes": [0]}],
        "nodes": nodes, "meshes": g.meshes, "materials": g.materials,
        "buffers": [{"byteLength": g.bin.len()}],
        "bufferViews": g.views, "accessors": g.accessors
    });
    if !g.images.is_empty() {
        doc["images"] = json!(g.images);
        doc["textures"] = json!(g.textures);
        doc["samplers"] = json!([{"magFilter": 9728, "minFilter": 9728, "wrapS": 10497, "wrapT": 10497}]);
    }
    let mut json_bytes = serde_json::to_vec(&doc)?;
    while json_bytes.len() % 4 != 0 { json_bytes.push(b' '); }
    let total = u32::try_from(28usize + json_bytes.len() + g.bin.len())?;
    let mut out = Vec::new();
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&total.to_le_bytes());
    out.extend_from_slice(&u32::try_from(json_bytes.len())?.to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&u32::try_from(g.bin.len())?.to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&g.bin);
    Ok(out)
}

fn safe_name(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect()
}
fn obj(scene: &Scene, output: &Path) -> Result<()> {
    let stem = output.file_stem().and_then(|x| x.to_str()).ok_or_else(|| invalid("invalid output name"))?;
    let prefix = safe_name(stem);
    let mtl_name = format!("{}.mtl", prefix);
    let directory = output.parent().unwrap_or_else(|| Path::new("."));
    let mut geometry = Vec::new();
    let mut materials = Vec::new();
    let mut pngs = Vec::new();
    let mut material_ids = HashMap::<String, usize>::new();
    writeln!(geometry, "mtllib {}", mtl_name)?;
    let mut offset = 1usize;
    let mut pending = vec![(0usize, IDENTITY)];
    while let Some((index, parent)) = pending.pop() {
        let node = &scene.nodes[index];
        let world = multiply(parent, node.matrix);
        if !world.iter().all(|v| v.is_finite()) {
            return Err(invalid("non-finite actor transformation"));
        }
        for &child in node.children.iter().rev() { pending.push((child, world)); }
        if let Some(mesh) = node.mesh {
            let groups = grouped(mesh)?;
            writeln!(geometry, "o {}_{}", index, safe_name(&node.name))?;
            for vertex in &mesh.vertices {
                let p = position(world, vertex.position);
                writeln!(geometry, "v {} {} {}", p[0], p[1], p[2])?;
                writeln!(geometry, "vt {} {}", vertex.tex_coords[0], vertex.tex_coords[1])?;
            }
            // OBJ flattens actors. Reverse winding when the baked transform mirrors geometry.
            let determinant = world[0] * (world[5] * world[10] - world[9] * world[6])
                - world[4] * (world[1] * world[10] - world[9] * world[2])
                + world[8] * (world[1] * world[6] - world[5] * world[2]);
            for (mat, indices) in groups {
                let name = material_name(mesh, mat);
                let id = if let Some(&id) = material_ids.get(name) { id } else {
                    let id = material_ids.len();
                    writeln!(materials, "newmtl mat_{}\nKd 1 1 1\nillum 1", id)?;
                    if let Some(tex) = scene.texture(name) {
                        let filename = format!("{}_tex_{}.png", prefix, id);
                        writeln!(materials, "map_Kd {}", filename)?;
                        pngs.push((filename, png_bytes(tex)?));
                    }
                    material_ids.insert(name.to_owned(), id);
                    id
                };
                writeln!(geometry, "usemtl mat_{}", id)?;
                for triangle in indices.chunks_exact(3) {
                    let a = offset + triangle[0] as usize;
                    let mut b = offset + triangle[1] as usize;
                    let mut c = offset + triangle[2] as usize;
                    if determinant < 0.0 { std::mem::swap(&mut b, &mut c); }
                    writeln!(geometry, "f {0}/{0} {1}/{1} {2}/{2}", a, b, c)?;
                }
            }
            offset += mesh.vertices.len();
        }
    }
    if offset == 1 { return Err(invalid("no visible meshes")); }
    for (filename, bytes) in pngs { fs::write(directory.join(filename), bytes)?; }
    fs::write(directory.join(mtl_name), materials)?;
    fs::write(output, geometry)?;
    Ok(())
}

pub fn run(input: &Path, output: &Path, raw: bool) -> Result<()> {
    let fname = input.to_str().ok_or_else(|| invalid("input path must be UTF-8"))?.to_owned();
    let write = |scene: &Scene| -> Result<()> {
        match output.extension().and_then(|s| s.to_str()) {
            Some("glb") => fs::write(output, glb(scene)?)?,
            Some("obj") => obj(scene, output)?,
            _ => return Err(invalid("output extension must be .glb or .obj")),
        }
        Ok(())
    };
    if raw {
        let meshes = Mesh::load_from(fname).map_err(|e| invalid(format!("{:?}", e)))?;
        let textures = crate::support::local_materials::resolve(input, &meshes);
        let mut scene = Scene::raw(&meshes);
        scene.raw_textures = Some(&textures);
        write(&scene)?;
    } else {
        let car = Car::load_from(fname).map_err(|e| invalid(format!("{:?}", e)))?;
        write(&Scene::car(&car)?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support::{mesh::Face, Vertex};

    fn triangle() -> Mesh {
        let mut mesh = Mesh::default();
        mesh.name = "synthetic".into();
        for p in [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]] {
            mesh.vertices.push(Vertex { position: p, ..Default::default() });
        }
        let mut face = Face::default();
        face.v1 = 0;
        face.v2 = 1;
        face.v3 = 2;
        mesh.faces.push(face);
        mesh
    }
    #[test]
    fn glb_container_and_accessors() {
        let meshes = [triangle()];
        let bytes = glb(&Scene::raw(&meshes)).unwrap();
        assert_eq!(&bytes[..4], b"glTF");
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 2);
        assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize, bytes.len());
        let n = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let doc: Value = serde_json::from_slice(&bytes[20..20+n]).unwrap();
        assert_eq!(doc["accessors"][0]["count"], 3);
        assert_eq!(doc["accessors"][0]["max"], json!([1., 1., 0.]));
        assert_eq!(doc["meshes"][0]["primitives"][0]["mode"], 4);
        assert_eq!(&bytes[24+n..28+n], b"BIN\0");
    }
    #[test]
    fn retains_rotation_and_translation() {
        let m = actor_matrix(&[0., 1., 0., -1., 0., 0., 0., 0., 1., 2., 3., 4.]);
        assert_eq!(position(m, [1., 0., 0.]), [2., 4., 4.]);
        assert_eq!(multiply(IDENTITY, m), m);
    }
    #[test]
    fn rejects_invalid_triangle_index() {
        let mut mesh = triangle();
        mesh.faces[0].v3 = 99;
        assert!(glb(&Scene::raw(&[mesh])).is_err());
    }
    #[test]
    fn obj_writes_faces_and_materials() {
        let temp = std::env::temp_dir().join(format!("brrr-export-test-{}", std::process::id()));
        fs::create_dir_all(&temp).unwrap();
        let path = temp.join("fixture.obj");
        let meshes = [triangle()];
        obj(&Scene::raw(&meshes), &path).unwrap();
        assert!(fs::read_to_string(path).unwrap().contains("f 1/1 2/2 3/3"));
        assert!(fs::read_to_string(temp.join("fixture.mtl")).unwrap().contains("newmtl mat_0"));
        fs::remove_dir_all(temp).unwrap();
    }
}


/// CPU-only inspection geometry, sampled for responsive wireframe display.
/// Exports still use the full source scene.
pub struct PreviewGeometry {
    pub triangles: Vec<[[f32; 3]; 3]>,
    pub uv: Vec<[[f32; 2]; 3]>,
    pub texture_ids: Vec<Option<usize>>,
    pub textures: Vec<PixelMap>,
    pub triangle_count: usize,
    pub mesh_count: usize,
    pub bounds: [[f32; 3]; 2],
}
fn preview_scene(scene: &Scene) -> Result<PreviewGeometry> {
    let triangle_count: usize = scene.nodes.iter().filter_map(|n| n.mesh)
        .map(|m| m.faces.len()).sum();
    let stride = (triangle_count.saturating_add(11999) / 12000).max(1);
    let mut result = PreviewGeometry {
        triangles: Vec::new(), uv: Vec::new(), texture_ids: Vec::new(), textures: Vec::new(), triangle_count, mesh_count: 0,
        bounds: [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]],
    };
    let mut pending = vec![(0, IDENTITY)];
    let mut face_index = 0usize;
    let mut texture_ids = HashMap::<String, Option<usize>>::new();
    while let Some((index, parent)) = pending.pop() {
        let node = &scene.nodes[index];
        let world = multiply(parent, node.matrix);
        for &child in &node.children { pending.push((child, world)); }
        if let Some(mesh) = node.mesh {
            grouped(mesh)?;
            result.mesh_count += 1;
            for vertex in &mesh.vertices {
                let p = position(world, vertex.position);
                if !p.iter().all(|v| v.is_finite()) {
                    return Err(invalid("non-finite transformed vertex"));
                }
                for axis in 0..3 {
                    result.bounds[0][axis] = result.bounds[0][axis].min(p[axis]);
                    result.bounds[1][axis] = result.bounds[1][axis].max(p[axis]);
                }
            }
            for face in &mesh.faces {
                if face_index % stride == 0 {
                    let indices = [face.v1, face.v2, face.v3];
                    result.triangles.push(indices.map(|i| position(world, mesh.vertices[i as usize].position)));
                    result.uv.push(indices.map(|i| {
                        let v = mesh.vertices[i as usize].tex_coords;
                        [v[0], 1.0-v[1]]
                    }));
                    let material = material_name(mesh, face.material_id);
                    let id = *texture_ids.entry(material.to_ascii_uppercase()).or_insert_with(|| {
                        let tex = scene.texture(material)?;
                        if tex.unit_bytes != 4 || tex.w == 0 || tex.h == 0
                            || tex.data.len() != usize::from(tex.w)*usize::from(tex.h)*4 { return None; }
                        let index = result.textures.len();
                        result.textures.push(tex.clone());
                        Some(index)
                    });
                    result.texture_ids.push(id);
                }
                face_index += 1;
            }
        }
    }
    if result.triangles.is_empty() { return Err(invalid("no visible triangles")); }
    Ok(result)
}
pub fn preview(input: &Path, raw: bool) -> Result<PreviewGeometry> {
    let name = input.to_str().ok_or_else(|| invalid("input path must be UTF-8"))?.to_owned();
    if raw {
        let meshes = Mesh::load_from(name).map_err(|e| invalid(format!("{:?}", e)))?;
        let textures = crate::support::local_materials::resolve(input, &meshes);
        let mut scene = Scene::raw(&meshes);
        scene.raw_textures = Some(&textures);
        preview_scene(&scene)
    } else {
        let car = Car::load_from(name).map_err(|e| invalid(format!("{:?}", e)))?;
        preview_scene(&Scene::car(&car)?)
    }
}
