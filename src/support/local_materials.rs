//! Resolve material and pixelmap references for a loose DAT inside a local DATA/MODELS tree.
//! Prefer its same-stem material library; do not guess when other libraries disagree.
use super::{material::Material, mesh::Mesh, texture::PixelMap};
use std::{collections::{HashMap, HashSet},fs,path::{Path,PathBuf}};

pub fn case_child(dir: &Path, name: &str) -> Option<PathBuf> {
    let exact = dir.join(name);
    if exact.exists() { return Some(exact); }
    fs::read_dir(dir).ok()?.flatten().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name)).map(|e|e.path())
}
fn files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut paths: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten()
        .map(|e|e.path()).filter(|p|p.extension().and_then(|s|s.to_str()).map(|s|s.eq_ignore_ascii_case(ext)).unwrap_or(false)).collect();
    paths.sort();
    paths
}
fn key(name: &str) -> String { name.to_ascii_uppercase() }
fn pix_key(name: &str) -> String { key(name).trim_end_matches(".PIX").to_owned() }
fn read_materials(path: &Path) -> Vec<Material> {
    std::panic::catch_unwind(|| Material::load_from(path.to_string_lossy().into_owned()))
        .ok().and_then(Result::ok).unwrap_or_default()
}
fn read_maps(path: &Path) -> Vec<PixelMap> {
    std::panic::catch_unwind(|| PixelMap::load_from(path.to_string_lossy().into_owned()))
        .ok().and_then(Result::ok).unwrap_or_default()
}
fn rgb_map(mut map: PixelMap, palette: &PixelMap) -> Option<PixelMap> {
    let count=usize::from(map.w)*usize::from(map.h);
    if map.unit_bytes != 1 || count == 0 || map.data.len()!=count || palette.unit_bytes!=4 || palette.data.len()<1024 { return None; }
    let data = map.data.iter().flat_map(|&i| {
        let k=usize::from(i)*4;
        [palette.data[k+1],palette.data[k+2],palette.data[k+3],255]
    }).collect();
    map.data=data; map.unit_bytes=4;
    Some(map)
}
pub fn resolve(input: &Path, meshes: &[Mesh]) -> HashMap<String,PixelMap> {
    let mut out=HashMap::new();
    let Some(model_dir)=input.parent() else {return out};
    if !model_dir.file_name().and_then(|s|s.to_str()).map(|s|s.eq_ignore_ascii_case("MODELS")).unwrap_or(false) {return out;}
    let Some(root)=model_dir.parent() else {return out};
    let Some(materials)=case_child(root,"MATERIAL") else {return out};
    let Some(pix)=case_child(root,"PIXELMAP") else {return out};
    let Ok(palette_path)=crate::cockpit::default_palette(root) else {return out};
    let palettes=read_maps(&palette_path);
    let Some(palette)=palettes.first() else {return out};
    let wanted: HashSet<_>=meshes.iter().flat_map(|m|m.material_names.iter().map(|n|key(n))).collect();
    if wanted.is_empty(){return out;}
    let stem=input.file_stem().and_then(|s|s.to_str()).unwrap_or("");
    let mut mappings=HashMap::<String,String>::new();
    let mut preferred=HashSet::new();
    let mut ambiguous=HashSet::new();
    let mut libs=files(&materials,"MAT");
    libs.sort_by_key(|p| !p.file_stem().and_then(|s|s.to_str()).map(|s|s.eq_ignore_ascii_case(stem)).unwrap_or(false));
    for lib in libs {
        let matching=lib.file_stem().and_then(|s|s.to_str()).map(|s|s.eq_ignore_ascii_case(stem)).unwrap_or(false);
        for m in read_materials(&lib) {
            let name=key(&m.name);
            if !wanted.contains(&name)||m.pixelmap_name.is_empty()||preferred.contains(&name){continue;}
            let target=pix_key(&m.pixelmap_name);
            if matching { preferred.insert(name.clone()); }
            if let Some(old)=mappings.get(&name) { if old!=&target { ambiguous.insert(name.clone()); } }
            mappings.insert(name,target);
        }
        if preferred.len()==wanted.len(){break;}
    }
    mappings.retain(|name,_| !ambiguous.contains(name));
    let targets:HashSet<_>=mappings.values().cloned().collect();
    let mut loaded=HashMap::new();
    // A PIX container may contain several internally named maps. Try filenames
    // matching the requested map first; then inspect other containers as needed.
    let mut paths=files(&pix,"PIX");
    paths.sort_by_key(|p| !p.file_stem().and_then(|s|s.to_str()).map(|s|targets.contains(&pix_key(s))).unwrap_or(false));
    for path in paths {
        if loaded.len()==targets.len(){break;}
        for map in read_maps(&path) {
            let name=pix_key(&map.name);
            if targets.contains(&name)&&!loaded.contains_key(&name) {
                if let Some(rgba)=rgb_map(map,palette) {loaded.insert(name,rgba);}
            }
        }
    }
    for (name,target) in mappings {
        if let Some(map)=loaded.get(&target) {out.insert(name,map.clone());}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_palette_rgb() {
        let mut p=PixelMap::default(); p.unit_bytes=4; p.data=vec![0;1024]; p.data[5..8].copy_from_slice(&[5,10,20]);
        let mut m=PixelMap::default(); m.w=1;m.h=1;m.unit_bytes=1;m.data=vec![1];
        assert_eq!(rgb_map(m,&p).unwrap().data,vec![5,10,20,255]);
    }
}
