use crate::{Bounds3, Material, Mesh, Result};
use serde::Serialize;
use serde_json::json;
use std::{fs, io::Write, path::Path};

#[derive(Serialize, Debug)]
pub struct PartReport {
    pub name: String,
    pub triangles: usize,
    pub vertices: usize,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub size: [f32; 3],
}
#[derive(Serialize, Debug)]
pub struct SceneReport {
    pub name: String,
    pub part_count: usize,
    pub triangles: usize,
    pub vertices: usize,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub size: [f32; 3],
    pub grounded: bool,
    pub parts: Vec<PartReport>,
    pub warnings: Vec<String>,
}
pub struct Scene {
    pub(crate) name: String,
    pub(crate) parts: Vec<(String, Mesh, Material)>,
}
pub(crate) fn create(path: &Path) -> Result<fs::File> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?
    }
    Ok(fs::File::create(path)?)
}
impl Scene {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            parts: vec![],
        }
    }
    pub fn add(&mut self, name: impl Into<String>, mesh: Mesh, material: Material) -> Bounds3 {
        let b = mesh.bounds();
        self.parts.push((name.into(), mesh, material));
        b
    }
    pub fn bounds(&self) -> Bounds3 {
        Bounds3::of(
            self.parts
                .iter()
                .flat_map(|(_, m, _)| m.positions.iter().copied()),
        )
    }
    pub fn report(&self) -> SceneReport {
        let b = self.bounds();
        let mut warnings = vec![];
        let parts: Vec<_> = self
            .parts
            .iter()
            .map(|(name, m, _)| {
                let b = m.bounds();
                if m.indices.is_empty() {
                    warnings.push(format!("{name}: empty mesh skipped on export"))
                }
                PartReport {
                    name: name.clone(),
                    triangles: m.indices.len() / 3,
                    vertices: m.positions.len(),
                    bounds_min: b.min.into(),
                    bounds_max: b.max.into(),
                    size: b.size().into(),
                }
            })
            .collect();
        let vertices = parts.iter().map(|p| p.vertices).sum();
        SceneReport {
            name: self.name.clone(),
            part_count: parts.len(),
            triangles: parts.iter().map(|p| p.triangles).sum(),
            vertices,
            bounds_min: b.min.into(),
            bounds_max: b.max.into(),
            size: b.size().into(),
            grounded: vertices > 0 && b.min.y.abs() < 1e-5,
            parts,
            warnings,
        }
    }
    pub fn export_glb(&self, path: impl AsRef<Path>) -> Result<()> {
        self.write_glb(path.as_ref())
    }
    fn write_glb(&self, path: &Path) -> Result<()> {
        let mut bin = vec![];
        let mut views = vec![];
        let mut acc = vec![];
        let mut nodes = vec![];
        let mut meshes = vec![];
        let mut mats = vec![];
        let mut hdr = false;
        let mut budget = 6_000_000usize;
        for (name, m, mat) in &self.parts {
            if m.indices.is_empty() {
                continue;
            }
            budget = budget
                .checked_sub(m.positions.len() + m.indices.len())
                .ok_or_else(|| anyhow::anyhow!("viewport geometry budget exceeded at {name}"))?;
            anyhow::ensure!(
                mat.base_color
                    .iter()
                    .chain([&mat.roughness, &mat.metallic])
                    .all(|x| (0.0..=1.0).contains(x))
                    && mat.emissive.iter().all(|x| x.is_finite() && *x >= 0.),
                "invalid material for {name}"
            );
            let id = nodes.len();
            let first = acc.len();
            for (i, count) in [m.positions.len(), m.normals.len(), m.indices.len()]
                .into_iter()
                .enumerate()
            {
                anyhow::ensure!(
                    count <= 6_000_000,
                    "viewport accessor limit exceeded for {name}"
                );
                let offset = bin.len();
                if i == 2 {
                    for x in &m.indices {
                        bin.extend(x.to_le_bytes())
                    }
                } else {
                    for p in if i == 0 { &m.positions } else { &m.normals } {
                        for x in p.to_array() {
                            bin.extend(x.to_le_bytes())
                        }
                    }
                }
                let mut a = json!({"bufferView":views.len(),"componentType":if i==2{5125}else{5126},"count":count,"type":if i==2{"SCALAR"}else{"VEC3"}});
                if i == 0 {
                    let b = m.bounds();
                    a["min"] = json!(b.min.to_array());
                    a["max"] = json!(b.max.to_array())
                }
                views.push(json!({"buffer":0,"byteOffset":offset,"byteLength":bin.len()-offset}));
                acc.push(a)
            }
            let mut material = json!({"name":name,"pbrMetallicRoughness":{"baseColorFactor":mat.base_color,"roughnessFactor":mat.roughness,"metallicFactor":mat.metallic}});
            if mat.base_color[3] < 1. {
                material["alphaMode"] = json!("BLEND")
            }
            if mat.double_sided {
                material["doubleSided"] = json!(true)
            }
            if mat.emissive != [0.; 3] {
                let s = mat.emissive.into_iter().fold(1., f32::max);
                material["emissiveFactor"] = json!(mat.emissive.map(|x| x / s));
                if s > 1. {
                    hdr = true;
                    material["extensions"] =
                        json!({"KHR_materials_emissive_strength":{"emissiveStrength":s}})
                }
            }
            mats.push(material);
            meshes.push(json!({"name":name,"primitives":[{"attributes":{"POSITION":first,"NORMAL":first+1},"indices":first+2,"material":id,"mode":4}]}));
            nodes.push(json!({"name":name,"mesh":id}))
        }
        anyhow::ensure!(!nodes.is_empty(), "cannot export empty scene");
        let mut doc = json!({"asset":{"version":"2.0","generator":"meshkit"},"scene":0,"scenes":[{"name":self.name,"nodes":(0..nodes.len()).collect::<Vec<_>>()}],"nodes":nodes,"meshes":meshes,"materials":mats,"buffers":[{"byteLength":bin.len()}],"bufferViews":views,"accessors":acc});
        if hdr {
            doc["extensionsUsed"] = json!(["KHR_materials_emissive_strength"])
        }
        let mut j = serde_json::to_vec(&doc)?;
        j.resize(j.len().next_multiple_of(4), b' ');
        let total = u32::try_from(28 + j.len() + bin.len())?;
        let mut file = std::io::BufWriter::new(create(path)?);
        for x in [0x46546c67, 2, total, j.len() as u32, 0x4e4f534a] {
            file.write_all(&x.to_le_bytes())?
        }
        file.write_all(&j)?;
        file.write_all(&(bin.len() as u32).to_le_bytes())?;
        file.write_all(&0x004e4942u32.to_le_bytes())?;
        file.write_all(&bin)?;
        file.flush()?;
        Ok(())
    }
}
