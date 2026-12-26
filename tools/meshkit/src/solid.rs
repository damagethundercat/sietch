use crate::Mesh;
use glam::{Quat, Vec2, Vec3};
use std::f32::consts::{FRAC_PI_2, TAU};
fn positive(xs: &[f32]) {
    assert!(
        xs.iter().all(|v| v.is_finite() && *v > 0.),
        "expected positive finite dimensions"
    )
}
fn ring(n: usize) -> impl Iterator<Item = Vec2> {
    assert!(n >= 3);
    (0..n).map(move |i| Vec2::from_angle(TAU * i as f32 / n as f32))
}
#[derive(Clone, Debug)]
pub struct Profile2D(Vec<Vec2>);
impl Profile2D {
    pub fn polygon(pts: Vec<[f32; 2]>) -> Self {
        let mut p: Vec<_> = pts.into_iter().map(Vec2::from).collect();
        p.dedup();
        if p.first() == p.last() {
            p.pop();
        }
        assert!(p.len() >= 3 && p.iter().all(|v| v.is_finite()));
        let area: f32 = p
            .iter()
            .enumerate()
            .map(|(i, v)| v.perp_dot(p[(i + 1) % p.len()]))
            .sum();
        assert!(area.abs() > 0.);
        if area < 0. {
            p.reverse()
        }
        Self(p)
    }
    pub fn rect(w: f32, h: f32) -> Self {
        positive(&[w, h]);
        let (x, y) = (w / 2., h / 2.);
        Self::polygon(vec![[-x, -y], [x, -y], [x, y], [-x, y]])
    }
    pub fn circle(r: f32, n: usize) -> Self {
        positive(&[r]);
        Self(ring(n).map(|v| v * r).collect())
    }
    pub fn regular_polygon(sides: usize, r: f32) -> Self {
        Self::circle(r, sides)
    }
    pub fn rounded_rect(w: f32, h: f32, r: f32, segs: usize) -> Self {
        if r == 0. {
            return Self::rect(w, h);
        }
        positive(&[w, h, r]);
        assert!(segs > 0 && r <= w.min(h) / 2.);
        let center = Vec2::new(w, h) / 2. - Vec2::splat(r);
        let mut pts = vec![];
        for (i, sign) in [[1., 1.], [-1., 1.], [-1., -1.], [1., -1.]]
            .into_iter()
            .enumerate()
        {
            for j in 0..=segs {
                let a = if j == 0 {
                    [Vec2::X, Vec2::Y, -Vec2::X, -Vec2::Y][i]
                } else if j == segs {
                    [Vec2::Y, -Vec2::X, -Vec2::Y, Vec2::X][i]
                } else {
                    Vec2::from_angle(FRAC_PI_2 * (i as f32 + j as f32 / segs as f32))
                };
                pts.push((center * Vec2::from(sign) + r * a).to_array())
            }
        }
        Self::polygon(pts)
    }
    fn level(&self, y: f32, inset: f32) -> Vec<[f32; 3]> {
        let p = &self.0;
        let n = p.len();
        p.iter()
            .enumerate()
            .map(|(i, &v)| {
                let a = (v - p[(i + n - 1) % n]).normalize().perp();
                let b = (p[(i + 1) % n] - v).normalize().perp();
                let q = v + inset * (a + b) / (1. + a.dot(b));
                [q.x, y, q.y]
            })
            .collect()
    }
}
fn cap(m: &mut Mesh, r: &[Vec3], out: Vec3) {
    let u = out.any_orthonormal_vector();
    let v = out.cross(u);
    let xy: Vec<_> = r
        .iter()
        .flat_map(|p| [p.dot(u) as f64, p.dot(v) as f64])
        .collect();
    for t in earcutr::earcut(&xy, &[], 2)
        .expect("simple cap polygon")
        .as_chunks::<3>()
        .0
    {
        let (a, b, c) = (r[t[0]], r[t[1]], r[t[2]]);
        if (b - a).cross(c - a).dot(out) > 0. {
            m.tri(a, b, c)
        } else {
            m.tri(a, c, b)
        }
    }
}
fn face_normal(r: &[Vec3]) -> Vec3 {
    (0..r.len())
        .map(|i| (r[i] - r[0]).cross(r[(i + 1) % r.len()] - r[0]))
        .sum::<Vec3>()
        .normalize()
}
impl Mesh {
    pub fn loft(rings: &[Vec<[f32; 3]>], closed_caps: bool) -> Self {
        assert!(rings.len() >= 2);
        let n = rings[0].len();
        assert!(n >= 3 && rings.iter().all(|r| r.len() == n));
        let rs: Vec<Vec<_>> = rings
            .iter()
            .map(|r| r.iter().copied().map(Vec3::from).collect())
            .collect();
        let mut m = Self::default();
        let dir: Vec3 = rs[1].iter().zip(&rs[0]).map(|(b, a)| b - a).sum();
        let reversed = face_normal(&rs[0]).dot(dir) > 0.;
        for pair in rs.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            for i in 0..n {
                let j = (i + 1) % n;
                m.quad(a[i], b[i], b[j], a[j])
            }
        }
        if reversed {
            m.flip();
            for v in &mut m.normals {
                *v = -*v
            }
        }
        if closed_caps {
            let sign = if reversed { -1. } else { 1. };
            let last = rs.last().unwrap();
            cap(&mut m, &rs[0], sign * face_normal(&rs[0]));
            cap(&mut m, last, -sign * face_normal(last))
        }
        m
    }
    pub fn extrude(p: &Profile2D, h: f32) -> Self {
        positive(&[h]);
        Self::loft(&[p.level(-h / 2., 0.), p.level(h / 2., 0.)], true)
    }
    /// The bevel must fit inside the polygon without crossing adjacent edges.
    pub fn extrude_beveled(p: &Profile2D, h: f32, b: f32, n: usize) -> Self {
        if b == 0. {
            return Self::extrude(p, h);
        }
        positive(&[h, b]);
        assert!(n > 0 && b <= h / 2.);
        let mut rings = vec![];
        for i in 0..=n {
            if i == n {
                rings.push(p.level(-h / 2. + b, 0.));
                continue;
            }
            let a = i as f32 / n as f32 * FRAC_PI_2;
            rings.push(p.level(-h / 2. + b * (1. - a.cos()), b * (1. - a.sin())))
        }
        for i in (0..=n).rev() {
            let mut r = rings[i].clone();
            for v in &mut r {
                v[1] = -v[1]
            }
            rings.push(r)
        }
        rings.dedup();
        Self::loft(&rings, true).with_smooth_normals(60.)
    }
    pub fn box_size(w: f32, h: f32, d: f32) -> Self {
        Self::extrude(&Profile2D::rect(w, d), h)
    }
    pub fn rounded_box(w: f32, h: f32, d: f32, r: f32, n: usize) -> Self {
        if r == 0. {
            return Self::box_size(w, h, d);
        }
        positive(&[w, h, d, r]);
        let half = Vec3::new(w, h, d) / 2.;
        assert!(r <= half.min_element() && n > 0);
        let inner = half - Vec3::splat(r);
        let mut m = Self::default();
        // Sample six cube faces, projecting the border bands onto the fillet.
        for k in 0..3 {
            let i = (k + 1) % 3;
            let j = (k + 2) % 3;
            let axis = |l: usize| {
                let mut xs: Vec<_> = (0..=n)
                    .map(|s| inner[l] + r * s as f32 / n as f32)
                    .collect();
                let mut v: Vec<_> = xs.iter().rev().map(|x| -x).collect();
                v.append(&mut xs);
                v.dedup();
                v
            };
            for sign in [-1., 1.] {
                let point = |x, y| {
                    let mut p = Vec3::ZERO;
                    p[k] = half[k] * sign;
                    p[i] = x;
                    p[j] = y;
                    p
                };
                let ys = axis(j);
                for x in axis(i).windows(2) {
                    for y in ys.windows(2) {
                        let [a, b, c, d] = [
                            point(x[0], y[0]),
                            point(x[1], y[0]),
                            point(x[1], y[1]),
                            point(x[0], y[1]),
                        ];
                        if sign > 0. {
                            m.quad(a, b, c, d)
                        } else {
                            m.quad(a, d, c, b)
                        }
                    }
                }
            }
        }
        for (p, v) in m.positions.iter_mut().zip(&mut m.normals) {
            let q = p.clamp(-inner, inner);
            *v = (*p - q).normalize();
            *p = q + r * *v
        }
        m
    }
    /// Trace the outside bottom to top, then return along the inside for a shell.
    pub fn revolve(ry: &[[f32; 2]], n: usize) -> Self {
        assert!(
            ry.len() >= 2
                && ry
                    .iter()
                    .all(|[r, y]| *r >= 0. && r.is_finite() && y.is_finite())
        );
        let angles: Vec<_> = ring(n).collect();
        let mut m = Self::default();
        let point = |[r, y]: [f32; 2], i: usize| {
            let v = angles[i] * r;
            Vec3::new(v.x, y, v.y)
        };
        let area: f32 = ry
            .windows(2)
            .map(|t| (t[0][0] + t[1][0]) * (t[1][1] - t[0][1]))
            .sum();
        for t in ry.windows(2) {
            let (a, b) = if area < 0. {
                (t[1], t[0])
            } else {
                (t[0], t[1])
            };
            for i in 0..n {
                let j = (i + 1) % n;
                m.quad(point(a, i), point(b, i), point(b, j), point(a, j))
            }
        }
        m.with_smooth_normals(48.)
    }
    pub fn cylinder(r: f32, h: f32, n: usize) -> Self {
        positive(&[r]);
        Self::frustum(r, r, h, n)
    }
    pub fn frustum(a: f32, b: f32, h: f32, n: usize) -> Self {
        positive(&[h, a.max(b)]);
        let y = h / 2.;
        Self::revolve(&[[0., -y], [a, -y], [b, y], [0., y]], n)
    }
    pub fn tube(a: f32, b: f32, h: f32, n: usize) -> Self {
        positive(&[b, h]);
        assert!(a > b);
        let y = h / 2.;
        Self::revolve(&[[b, -y], [a, -y], [a, y], [b, y], [b, -y]], n)
    }
    pub fn sphere(r: f32, n: usize) -> Self {
        Self::capsule(r, 2. * r, n)
    }
    pub fn capsule(r: f32, h: f32, n: usize) -> Self {
        positive(&[r, h]);
        assert!(h >= 2. * r);
        let k = n.div_ceil(4).max(2);
        let mut pts = vec![[0., -h / 2.]];
        for i in 1..=k {
            let a = FRAC_PI_2 * i as f32 / k as f32;
            pts.push([r * a.sin(), -h / 2. + r * (1. - a.cos())])
        }
        pts[k] = [r, -h / 2. + r];
        for i in (0..=k).rev() {
            let [x, y] = pts[i];
            pts.push([x, -y])
        }
        let mut m = Self::revolve(&pts, n);
        let y = h / 2. - r;
        for (p, v) in m.positions.iter().zip(&mut m.normals) {
            *v = (*p - Vec3::Y * p.y.clamp(-y, y)).normalize()
        }
        m
    }
    pub fn torus(major: f32, minor: f32, n: usize, k: usize) -> Self {
        positive(&[minor]);
        assert!(major > minor);
        let mut pts: Vec<_> = ring(k)
            .map(|v| [major + minor * v.x, minor * v.y])
            .collect();
        pts.push(pts[0]);
        let mut m = Self::revolve(&pts, n);
        for (p, v) in m.positions.iter().zip(&mut m.normals) {
            *v = (*p - Vec3::new(p.x, 0., p.z).normalize() * major).normalize()
        }
        m
    }
    pub fn sweep_tube(path: &[[f32; 3]], r: f32, n: usize) -> Self {
        positive(&[r]);
        let mut path: Vec<_> = path.iter().copied().map(Vec3::from).collect();
        path.dedup();
        assert!(path.len() >= 2);
        let directions: Vec<_> = path.windows(2).map(|p| (p[1] - p[0]).normalize()).collect();
        let mut prev = directions[0];
        let mut u = prev.any_orthonormal_vector();
        let mut rings = vec![];
        for (i, p) in path.iter().enumerate() {
            let t = (directions[i.saturating_sub(1)] + directions[i.min(directions.len() - 1)])
                .normalize();
            assert!(t.is_finite(), "path cannot reverse at a single point");
            u = Quat::from_rotation_arc(prev, t) * u;
            let v = t.cross(u).normalize();
            u = v.cross(t);
            prev = t;
            rings.push(
                ring(n)
                    .map(|a| (*p + r * (u * a.x + v * a.y)).to_array())
                    .collect(),
            )
        }
        Self::loft(&rings, true).with_smooth_normals(65.)
    }
}
