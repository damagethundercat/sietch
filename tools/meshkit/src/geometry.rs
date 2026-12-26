use crate::deg;
use glam::{Quat, Vec3};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug)]
pub struct Bounds3 {
    pub min: Vec3,
    pub max: Vec3,
}
impl Bounds3 {
    pub fn size(self) -> Vec3 {
        self.max - self.min
    }
    pub fn center(self) -> Vec3 {
        self.min * 0.5 + self.max * 0.5
    }
    pub(crate) fn of(mut pts: impl Iterator<Item = Vec3>) -> Self {
        let p = pts.next().unwrap_or_default();
        pts.fold(Self { min: p, max: p }, |b, v| Self {
            min: b.min.min(v),
            max: b.max.max(v),
        })
    }
}
#[derive(Default, Clone, Debug)]
pub struct Mesh {
    pub(crate) positions: Vec<Vec3>,
    pub(crate) normals: Vec<Vec3>,
    pub(crate) indices: Vec<u32>,
}
fn key(p: Vec3) -> [u32; 3] {
    p.to_array().map(|v| if v == 0. { 0 } else { v.to_bits() })
}
impl Mesh {
    pub fn positions(&self) -> &[Vec3] {
        &self.positions
    }
    pub fn normals(&self) -> &[Vec3] {
        &self.normals
    }
    pub fn indices(&self) -> &[u32] {
        &self.indices
    }
    pub(crate) fn faces(&self) -> impl Iterator<Item = [Vec3; 3]> + '_ {
        self.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| [t[0], t[1], t[2]].map(|i| self.positions[i as usize]))
    }
    pub(crate) fn tri(&mut self, a: Vec3, b: Vec3, c: Vec3) {
        assert!(a.is_finite() && b.is_finite() && c.is_finite());
        let Some(n) = (b - a).cross(c - a).try_normalize() else {
            return;
        };
        let i = self.positions.len() as u32;
        self.positions.extend([a, b, c]);
        self.normals.extend([n; 3]);
        self.indices.extend([i, i + 1, i + 2]);
    }
    pub(crate) fn quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3) {
        self.tri(a, b, c);
        self.tri(a, c, d)
    }
    pub fn bounds(&self) -> Bounds3 {
        Bounds3::of(self.positions.iter().copied())
    }
    fn append(&mut self, b: &Self) {
        let k = self.positions.len() as u32;
        self.positions.extend_from_slice(&b.positions);
        self.normals.extend_from_slice(&b.normals);
        self.indices.extend(b.indices.iter().map(|i| k + i))
    }
    pub fn merge(&self, b: &Self) -> Self {
        let mut m = self.clone();
        m.append(b);
        m
    }
    pub fn translate(mut self, x: f32, y: f32, z: f32) -> Self {
        for p in &mut self.positions {
            *p += Vec3::new(x, y, z);
            assert!(p.is_finite())
        }
        self
    }
    fn rotate(mut self, q: Quat) -> Self {
        assert!(q.is_finite());
        for v in self.positions.iter_mut().chain(&mut self.normals) {
            *v = q * *v;
            assert!(v.is_finite())
        }
        self
    }
    pub fn rotate_x(self, d: f32) -> Self {
        self.rotate(Quat::from_rotation_x(deg(d)))
    }
    pub fn rotate_y(self, d: f32) -> Self {
        self.rotate(Quat::from_rotation_y(deg(d)))
    }
    pub fn rotate_z(self, d: f32) -> Self {
        self.rotate(Quat::from_rotation_z(deg(d)))
    }
    pub fn scale(mut self, x: f32, y: f32, z: f32) -> Self {
        let s = Vec3::new(x, y, z);
        assert!(s.is_finite() && s.abs().min_element() > 0.);
        for (p, n) in self.positions.iter_mut().zip(&mut self.normals) {
            *p *= s;
            *n = (*n / s).normalize();
            assert!(p.is_finite() && n.is_finite())
        }
        if (x < 0.) ^ (y < 0.) ^ (z < 0.) {
            self.flip()
        }
        self
    }
    pub(crate) fn flip(&mut self) {
        for f in self.indices.as_chunks_mut::<3>().0 {
            f.swap(1, 2)
        }
    }
    pub fn scale_uniform(self, s: f32) -> Self {
        self.scale(s, s, s)
    }
    pub fn place_on_ground(self) -> Self {
        self.place_on_top(0.)
    }
    pub fn place_on_top_of(self, b: &Bounds3) -> Self {
        self.place_on_top(b.max.y)
    }
    pub fn place_on_top(self, y: f32) -> Self {
        let d = y - self.bounds().min.y;
        self.translate(0., d, 0.)
    }
    pub fn place_under(self, y: f32) -> Self {
        let d = y - self.bounds().max.y;
        self.translate(0., d, 0.)
    }
    pub fn center_xz(self) -> Self {
        let c = self.bounds().center();
        self.translate(-c.x, 0., -c.z)
    }
    pub fn center_all(self) -> Self {
        let c = self.bounds().center();
        self.translate(-c.x, -c.y, -c.z)
    }
    pub fn mirror_x(self) -> Self {
        self.scale(-1., 1., 1.)
    }
    pub fn mirror_z(self) -> Self {
        self.scale(1., 1., -1.)
    }
    pub fn sym_x(self) -> Self {
        self.clone().mirror_x().merge(&self)
    }
    pub fn sym_z(self) -> Self {
        self.clone().mirror_z().merge(&self)
    }
    pub fn linear_array(self, count: usize, step: [f32; 3]) -> Self {
        let mut m = Self::default();
        for i in 0..count {
            let [x, y, z] = step.map(|v| v * i as f32);
            m.append(&self.clone().translate(x, y, z))
        }
        m
    }
    pub fn radial_array(self, count: usize, total_angle_deg: f32) -> Self {
        let mut m = Self::default();
        for i in 0..count {
            m.append(
                &self
                    .clone()
                    .rotate_y(total_angle_deg * i as f32 / count as f32),
            )
        }
        m
    }
    pub fn with_flat_normals(self) -> Self {
        let mut m = Self::default();
        for [a, b, c] in self.faces() {
            m.tri(a, b, c)
        }
        m
    }
    /// Weld identical corners only when their angle-weighted shading normals agree.
    pub fn with_smooth_normals(self, crease_angle_deg: f32) -> Self {
        assert!((0.0..=180.).contains(&crease_angle_deg));
        let flat = self.with_flat_normals();
        let mut neighbors = HashMap::<_, Vec<(Vec3, f32)>>::new();
        for (i, t) in flat.positions.as_chunks::<3>().0.iter().enumerate() {
            for j in 0..3 {
                let p = t[j];
                let angle = (t[(j + 1) % 3] - p).angle_between(t[(j + 2) % 3] - p);
                neighbors
                    .entry(key(p))
                    .or_default()
                    .push((flat.normals[i * 3], angle))
            }
        }
        let mut m = Self::default();
        let mut ids = HashMap::new();
        let threshold = deg(crease_angle_deg).cos() - 1e-6;
        for (p, n) in flat.positions.into_iter().zip(flat.normals) {
            let sum: Vec3 = neighbors[&key(p)]
                .iter()
                .filter(|(v, _)| v.dot(n) >= threshold)
                .map(|(v, w)| *v * *w)
                .sum();
            let normal = sum.try_normalize().filter(|v| v.dot(n) > 0.).unwrap_or(n);
            let id = ids.entry((key(p), key(normal))).or_insert_with(|| {
                m.positions.push(p);
                m.normals.push(normal);
                m.positions.len() as u32 - 1
            });
            m.indices.push(*id)
        }
        m
    }
}

use csgrs::{
    mesh::{Mesh as Bsp, polygon::Polygon, vertex::Vertex},
    traits::CSG,
};
use nalgebra::{Point3, Vector3};
impl Mesh {
    fn bsp(&self, unit: f64) -> Bsp<()> {
        // Normalize both operands to a shared scale for the BSP tolerance.
        let polys = self
            .faces()
            .map(|[a, b, c]| {
                let n = (b - a).cross(c - a).normalize().as_dvec3();
                Polygon::new(
                    [a, b, c]
                        .map(|p| {
                            Vertex::new(
                                Point3::from((p.as_dvec3() / unit).to_array()),
                                Vector3::from(n.to_array()),
                            )
                        })
                        .to_vec(),
                    None,
                )
            })
            .collect::<Vec<_>>();
        Bsp::from_polygons(&polys, None)
    }
    fn boolean(&self, other: &Self, op: fn(&Bsp<()>, &Bsp<()>) -> Bsp<()>) -> Self {
        // BSP traversal recurses once per separating plane on convex surfaces.
        std::thread::scope(|s| {
            std::thread::Builder::new()
                .stack_size(32 << 20)
                .spawn_scoped(s, || {
                    let unit = self
                        .bounds()
                        .size()
                        .max(other.bounds().size())
                        .max_element() as f64;
                    let result = op(&self.bsp(unit), &other.bsp(unit));
                    let mut m = Self::default();
                    for poly in result.polygons {
                        // BSP clips triangles into convex pieces, preserving the boundary order.
                        let points: Vec<_> = poly
                            .vertices
                            .iter()
                            .map(|v| {
                                Vec3::new(
                                    (v.pos.x * unit) as _,
                                    (v.pos.y * unit) as _,
                                    (v.pos.z * unit) as _,
                                )
                            })
                            .collect();
                        for t in points[1..].windows(2) {
                            let a = points[0];
                            let b = t[0];
                            let c = t[1];
                            let cross = (b - a).cross(c - a);
                            if cross.length()
                                > 1e-9 * (b - a).length_squared().max((c - a).length_squared())
                            {
                                m.tri(a, b, c)
                            }
                        }
                    }
                    m
                })
                .unwrap()
                .join()
                .unwrap()
        })
    }
    pub fn union(&self, b: &Self) -> Self {
        if self.indices.is_empty() || b.indices.is_empty() {
            return self.merge(b);
        }
        self.boolean(b, Bsp::union)
    }
    pub fn difference(&self, b: &Self) -> Self {
        if self.indices.is_empty() || b.indices.is_empty() {
            return self.clone();
        }
        self.boolean(b, Bsp::difference)
    }
    pub fn intersect(&self, b: &Self) -> Self {
        if self.indices.is_empty() || b.indices.is_empty() {
            return Self::default();
        }
        self.boolean(b, Bsp::intersection)
    }
}
