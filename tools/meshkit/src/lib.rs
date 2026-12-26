//! Y-up, right-handed geometry in meters. Rotations accept degrees.
//! Builders assert their geometric preconditions. Empty boolean results are allowed.
mod geometry;
mod scene;
mod sheet;
mod solid;
pub use anyhow::Result;
pub use geometry::*;
pub use scene::*;
pub use serde_json;
pub use sheet::SheetOptions;
pub use solid::Profile2D;
pub mod prelude {
    pub use crate::*;
    pub use glam::{Mat4, Quat, Vec2, Vec3};
}
pub fn mm(v: f32) -> f32 {
    v / 1000.
}
pub fn cm(v: f32) -> f32 {
    v / 100.
}
pub fn deg(v: f32) -> f32 {
    v.to_radians()
}

#[derive(Clone, Copy, Debug)]
pub struct Material {
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    pub emissive: [f32; 3],
    pub double_sided: bool,
}
fn unit(v: f32) -> f32 {
    assert!(v.is_finite());
    v.clamp(0., 1.)
}
impl Material {
    pub fn hex(hex: &str) -> Self {
        let hex = hex.strip_prefix('#').unwrap_or(hex);
        assert!(hex.len() == 6 && hex.is_ascii(), "expected #rrggbb");
        let channel = |i| {
            let c = u8::from_str_radix(&hex[i..i + 2], 16).expect("expected hex") as f32 / 255.;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        Self {
            base_color: [channel(0), channel(2), channel(4), 1.],
            metallic: 0.,
            roughness: 0.6,
            emissive: [0.; 3],
            double_sided: false,
        }
    }
    pub fn metallic(mut self, v: f32) -> Self {
        self.metallic = unit(v);
        self
    }
    pub fn roughness(mut self, v: f32) -> Self {
        self.roughness = unit(v);
        self
    }
    pub fn alpha(mut self, v: f32) -> Self {
        self.base_color[3] = unit(v);
        self
    }
    pub fn emissive_rgb(mut self, r: f32, g: f32, b: f32) -> Self {
        self.emissive = [r, g, b];
        assert!(self.emissive.iter().all(|v| v.is_finite() && *v >= 0.));
        self
    }
    pub fn double_sided(mut self, v: bool) -> Self {
        self.double_sided = v;
        self
    }
}
pub fn matte(h: &str) -> Material {
    Material::hex(h).roughness(0.85)
}
pub fn metal(h: &str, r: f32) -> Material {
    Material::hex(h).metallic(1.).roughness(r)
}
pub fn plastic(h: &str, r: f32) -> Material {
    Material::hex(h).roughness(r)
}
pub fn glass(h: &str) -> Material {
    plastic(h, 0.08).alpha(0.32).double_sided(true)
}
pub fn wood(h: &str) -> Material {
    plastic(h, 0.68)
}
pub fn emissive_hex(h: &str, s: f32) -> Material {
    let m = Material::hex(h);
    let [r, g, b, _] = m.base_color;
    m.emissive_rgb(r * s, g * s, b * s)
}
