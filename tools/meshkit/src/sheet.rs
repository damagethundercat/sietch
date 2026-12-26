use crate::{Material, Result, Scene, deg, scene::create};
use font8x8::{BASIC_FONTS, UnicodeFonts};
use glam::{Vec2, Vec3};
use rayon::prelude::*;
use std::{io::BufWriter, path::Path};

#[derive(Clone, Copy, Debug)]
pub struct SheetOptions {
    pub width: u32,
    pub height: u32,
    pub wireframe: bool,
}
impl Default for SheetOptions {
    fn default() -> Self {
        Self {
            width: 1600,
            height: 1200,
            wireframe: false,
        }
    }
}

fn shade(n: Vec3, v: Vec3, m: Material) -> Vec3 {
    let [r, g, b, _] = m.base_color;
    let base = Vec3::new(r, g, b);
    let f0 = Vec3::splat(0.04).lerp(base, m.metallic);
    let rough = m.roughness.max(0.18);
    let a2 = rough.powi(4);
    let k = (rough + 1.).powi(2) / 8.;
    let nv = n.dot(v).max(0.001);
    let diffuse = base * (1. - m.metallic);
    let reflected = n * (2. * nv) - v;
    // Broad studio cards reflected in polished surfaces.
    let card = (1. - (reflected.y - 0.42).abs() * 1.8).clamp(0., 1.);
    let mut light = diffuse * (0.19 + 0.105 * n.y) + f0 * (0.14 + 0.1 * n.y + card * card * 0.86);
    for (l, color) in [
        (Vec3::new(-0.54, 0.73, 0.42), Vec3::new(1.2, 1.13, 1.02)),
        (Vec3::new(0.74, 0.31, 0.59), Vec3::new(0.37, 0.45, 0.59)),
        (Vec3::new(0.32, 0.56, -0.76), Vec3::new(1.05, 1.13, 1.26)),
    ] {
        let l = l.normalize();
        let nl = n.dot(l).max(0.);
        if nl <= 0. {
            continue;
        }
        let h = (l + v).normalize();
        let nh = n.dot(h).max(0.);
        let vh = v.dot(h).max(0.);
        let d = a2 / (1. + nh * nh * (a2 - 1.)).powi(2);
        let f = f0 + (Vec3::ONE - f0) * (1. - vh).powi(5);
        let spec = f * (0.25 * d / ((nv * (1. - k) + k) * (nl * (1. - k) + k)));
        light += (diffuse * (Vec3::ONE - f) + spec) * color * nl
    }
    let c = light + Vec3::from(m.emissive);
    let mapped = (c * (2.51 * c + Vec3::splat(0.03)))
        / (c * (2.43 * c + Vec3::splat(0.59)) + Vec3::splat(0.14));
    mapped.clamp(Vec3::ZERO, Vec3::ONE).powf(1. / 2.2) * 255.
}
fn label(buf: &mut [u8], w: usize, x: usize, y: usize, text: &str, s: usize, col: [u8; 3]) {
    for (i, c) in text.chars().enumerate() {
        let left = x + i * 9 * s;
        if left + 8 * s > w {
            break;
        }
        if let Some(g) = BASIC_FONTS.get(c) {
            for (row, bits) in g.iter().enumerate() {
                for bit in 0..8 {
                    if bits & (1 << bit) != 0 {
                        for dy in 0..s {
                            for dx in 0..s {
                                let k = ((y + row * s + dy) * w + left + bit * s + dx) * 3;
                                if k + 3 <= buf.len() {
                                    buf[k..k + 3].copy_from_slice(&col)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
fn rgb(c: Vec3) -> [u8; 3] {
    c.to_array().map(|v| v.round() as u8)
}
const BG: Vec3 = Vec3::new(24., 24., 27.);
impl Scene {
    fn panel(&self, id: usize, width: usize, height: usize, wire: bool) -> Vec<u8> {
        let (w, h) = (width * 2, height * 2);
        let (sy, cy) = deg(35.).sin_cos();
        let (sp, cp) = deg(24.).sin_cos();
        let v = [Vec3::new(sy * cp, sp, cy * cp), Vec3::Z, Vec3::X, Vec3::Y][id];
        let right = if id == 3 {
            Vec3::X
        } else {
            Vec3::Y.cross(v).normalize()
        };
        let up = v.cross(right);
        let b = self.bounds();
        let center = b.center();
        let radius = b.size().length().max(1e-6) / 2.;
        let distance = 3.6 * radius;
        let project = |p: Vec3| {
            let q = p - center;
            let z = q.dot(v);
            let f = if id == 0 {
                distance / (distance - z)
            } else {
                1.
            };
            Vec3::new(q.dot(right) * f, -q.dot(up) * f, z * f)
        };
        let extent = crate::Bounds3::of(
            self.parts
                .iter()
                .flat_map(|(_, m, _)| m.positions.iter().copied().map(project)),
        );
        let usable_height = if id >= 2 {
            h as f32 - if width >= 500 { 88. } else { 52. }
        } else {
            h as f32
        };
        let scale = (w as f32 * 0.86 / extent.size().x.max(1e-8))
            .min(usable_height * 0.81 / extent.size().y.max(1e-8));
        let offset =
            Vec2::new(w as f32 * 0.5, usable_height * 0.535) - extent.center().truncate() * scale;
        let mut image = vec![BG; w * h];
        let mut depth = vec![f32::NEG_INFINITY; w * h];
        // Intersect viewing rays with the floor. Side elevations show the horizon.
        let step = 10f32.powf((radius / 3.).log10().round());
        let ground = project(Vec3::ZERO).y * scale + offset.y;

        // Prefer the actual support surface. A cable touching the ground at
        // individual vertices should not stretch a solid base shadow.
        let touches = |p: &Vec3| p.y.abs() < radius * 1e-5;
        let mut footprint = crate::Bounds3::of(
            self.parts
                .iter()
                .flat_map(|(_, m, _)| m.faces())
                .filter(|f| f.iter().all(touches))
                .flatten(),
        );
        if footprint.size() == Vec3::ZERO {
            footprint = crate::Bounds3::of(
                self.parts
                    .iter()
                    .flat_map(|(_, m, _)| m.positions.iter().copied())
                    .filter(touches),
            );
        }
        for y in 0..h {
            let dy = (offset.y - y as f32) / scale;
            if id == 1 || id == 2 {
                if (y as f32 - ground).abs() < 1.2 {
                    image[y * w..(y + 1) * w].fill(BG + Vec3::splat(16.))
                }
                continue;
            }
            let base = center + up * dy;
            let denom = if id == 0 {
                v.y - dy * up.y / distance
            } else {
                v.y
            };
            if denom <= 0.01 {
                continue;
            }
            let t = base.y / denom;
            let factor = if id == 0 { 1. + t / distance } else { 1. };
            if factor <= 0. {
                continue;
            }
            let origin = center + up * dy * factor - v * t;
            for x in 0..w {
                let p = origin + right * ((x as f32 - offset.x) / scale * factor);
                let q = Vec2::new(p.x, p.z);
                let line = (q - (q / step).round() * step).abs().min_element() * scale / factor;
                let fade = (1. - (p - center).length() / (radius * 2.5)).clamp(0., 1.);
                let grid = (2. - line).clamp(0., 1.) * 14. * fade;
                let delta = (p - footprint.center())
                    / (footprint.size() * 0.58 + Vec3::splat(radius * 0.04));
                let shade = if b.min.y.abs() < radius * 0.04 {
                    (1.2 - delta.length_squared()).clamp(0., 1.) * 14.
                } else {
                    0.
                };
                image[y * w + x] += Vec3::splat(grid - shade)
            }
        }
        let mut glow = vec![];
        let mut parts: Vec<_> = self.parts.iter().collect();
        parts.sort_by_key(|(_, _, m)| (m.base_color[3] < 1., m.emissive != [0.; 3]));
        for (_, mesh, mat) in parts {
            let points: Vec<_> = mesh
                .positions
                .iter()
                .map(|p| {
                    let a = project(*p);
                    (a.truncate() * scale + offset, a.z)
                })
                .collect();
            let mut lit_min = Vec2::splat(f32::INFINITY);
            let mut lit_max = -lit_min;
            for tri in mesh.indices.as_chunks::<3>().0 {
                let ids = [tri[0], tri[1], tri[2]].map(|i| i as usize);
                let [(a, za), (b, zb), (c, zc)] = ids.map(|i| points[i]);
                let ab = b - a;
                let ac = c - a;
                let area = ab.perp_dot(ac);
                if area.abs() < 1e-6 || (!mat.double_sided && area > 0.) {
                    continue;
                }
                let min = a.min(b).min(c).floor().max(Vec2::ZERO);
                let max = a.max(b).max(c).ceil().min(Vec2::new(w as f32, h as f32));
                let [na, nb, nc] = ids.map(|i| mesh.normals[i]);
                let du = -ac.perp() / area;
                let dv = ab.perp() / area;
                let edges = if wire {
                    Vec3::new((du + dv).length(), du.length(), dv.length()) * 1.4
                } else {
                    Vec3::ZERO
                };
                for y in min.y as usize..max.y as usize {
                    for x in min.x as usize..max.x as usize {
                        let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                        let q = p - a;
                        let u = q.dot(du);
                        let t = q.dot(dv);
                        let s = 1. - u - t;
                        if u < -1e-5 || t < -1e-5 || s < -1e-5 {
                            continue;
                        }
                        let z = za * s + zb * u + zc * t;
                        let i = y * w + x;
                        if z <= depth[i] {
                            continue;
                        }
                        depth[i] = z;
                        let normal = if id == 0 {
                            na * (s * (distance + za))
                                + nb * (u * (distance + zb))
                                + nc * (t * (distance + zc))
                        } else {
                            na * s + nb * u + nc * t
                        };
                        let view = if id == 0 {
                            let xy = (p - offset) / scale;
                            (v * distance - right * xy.x + up * xy.y).normalize()
                        } else {
                            v
                        };
                        let n = normal.normalize_or_zero() * -area.signum();
                        let mut color = shade(n, view, *mat);
                        if wire && (s < edges.x || u < edges.y || t < edges.z) {
                            color *= 0.36
                        }
                        image[i] = image[i].lerp(color, mat.base_color[3]);
                        if mat.emissive != [0.; 3] {
                            lit_min = lit_min.min(p);
                            lit_max = lit_max.max(p)
                        }
                    }
                }
            }
            if lit_min.is_finite() {
                glow.push((
                    (lit_min + lit_max) * 0.5,
                    (lit_max - lit_min).length(),
                    Vec3::from(mat.emissive).normalize_or_zero(),
                ))
            }
        }
        let mut out = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            for x in 0..width {
                let i = 2 * y * w + 2 * x;
                let mut color = (image[i] + image[i + 1] + image[i + w] + image[i + w + 1]) * 0.25;
                for &(center, r, tint) in &glow {
                    let d = (Vec2::new(x as f32, y as f32) * 2. - center).length_squared()
                        / r.max(1.).powi(2);
                    color += tint * (46. / (1. + 5. * d).powi(2))
                }
                out.extend(rgb(color))
            }
        }
        label(
            &mut out,
            width,
            16,
            15,
            ["3/4 HERO", "FRONT +Z", "RIGHT +X", "TOP +Y"][id],
            if width >= 640 { 2 } else { 1 },
            [178, 180, 188],
        );
        out
    }
    pub fn render_sheet(&self, path: impl AsRef<Path>, opts: SheetOptions) -> Result<()> {
        self.render_png(path.as_ref(), opts)
    }
    fn render_png(&self, path: &Path, opts: SheetOptions) -> Result<()> {
        let (w, h) = (opts.width as usize, opts.height as usize);
        anyhow::ensure!(
            w >= 128 && h >= 128 && w * h <= 32_000_000,
            "invalid sheet size"
        );
        let footer = if w >= 1000 { 44 } else { 26 };
        let pw = w / 2;
        let ph = h / 2;
        let panels: Vec<_> = (0..4usize)
            .into_par_iter()
            .map(|i| self.panel(i, pw, ph, opts.wireframe))
            .collect();
        let mut out = vec![0; w * h * 3];
        for (i, p) in out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (x, y) = (i % w, i / w);
            if y >= h - footer {
                p.copy_from_slice(&[24, 24, 27])
            } else if x == pw || y == ph || y == h - footer - 1 || x >= 2 * pw {
                p.copy_from_slice(&[44, 44, 49])
            } else {
                let k = ((y % ph) * pw + x % pw) * 3;
                p.copy_from_slice(&panels[y / ph * 2 + x / pw][k..k + 3])
            }
        }
        let report = self.report();
        let [x, y, z] = report.size.map(|v| v * 1000.);
        let info = format!(
            "{}   /   {x:.1} x {y:.1} x {z:.1} mm   /   {} TRIANGLES",
            self.name, report.triangles
        );
        let size = if w > info.len() * 18 + 40 && footer > 30 {
            2
        } else {
            1
        };
        label(
            &mut out,
            w,
            16,
            h - footer / 2 - 4 * size,
            &info,
            size,
            [195, 196, 203],
        );
        let mut enc = png::Encoder::new(BufWriter::new(create(path)?), opts.width, opts.height);
        enc.set_color(png::ColorType::Rgb);
        enc.set_compression(png::Compression::Fast);
        enc.set_filter(png::FilterType::Sub);
        let mut writer = enc.write_header()?;
        writer.write_image_data(&out)?;
        writer.finish()?;
        Ok(())
    }
}
