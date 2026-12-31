use glam::{Mat4, Vec2, Vec3};
use yard_model::MeshData;

use crate::{Camera, Ray, Viewport};

/// A mesh prepared for fast ray hits (a BVH). Build once per mesh hash.
pub struct Pickable {
    nodes: Vec<Node>,
    triangles: Vec<Triangle>,
}

struct Triangle {
    a: Vec3,
    b: Vec3,
    c: Vec3,
    index: u32,
    face: u32,
}

struct Node {
    lo: Vec3,
    hi: Vec3,
    // Leaves point into the triangle array. Branches point to two consecutive children.
    first: u32,
    count: u32,
}

/// Nearest picked surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// Distance along the world ray.
    pub distance: f32,
    /// World.
    pub point: Vec3,
    /// World, facing the ray, unit length.
    pub normal: Vec3,
    /// Which of `MeshData::triangles` it is, and its `MeshData::faces`.
    pub triangle: u32,
    pub face: u32,
}

impl Pickable {
    /// Builds a balanced hierarchy, splitting at the median along the widest dimension.
    pub fn new(mesh: &MeshData) -> Pickable {
        let triangles = mesh.triangles.iter().enumerate().map(|(i, ids)| {
            let [a, b, c] = ids.map(|j| Vec3::from(mesh.positions[j as usize]));
            Triangle { a, b, c, index: i as u32, face: mesh.faces[i] }
        }).collect();
        let mut pick = Self { nodes: Vec::with_capacity(mesh.triangles.len() / 3), triangles };
        if !pick.triangles.is_empty() {
            pick.nodes.push(Node::leaf(0, &pick.triangles));
            pick.split(0);
        }
        pick
    }

    fn split(&mut self, index: usize) {
        let node = &mut self.nodes[index];
        if node.count <= 8 { return; }
        let axis = (node.hi - node.lo).max_position();
        let first = node.first as usize;
        let count = node.count as usize;
        let tris = &mut self.triangles[first..first + count];
        let center = |t: &Triangle| t.a[axis] + t.b[axis] + t.c[axis];
        tris.select_nth_unstable_by(count / 2, |a, b| center(a).total_cmp(&center(b)));
        let (left, right) = tris.split_at(count / 2);
        let child = self.nodes.len();
        self.nodes[index].first = child as u32;
        self.nodes[index].count = 0;
        self.nodes.push(Node::leaf(first, left));
        self.nodes.push(Node::leaf(first + left.len(), right));
        self.split(child);
        self.split(child + 1);
    }

    /// Nearest hit of a world ray on the mesh placed by `matrix`. Both sides of a triangle count.
    pub fn hit(&self, ray: &Ray, matrix: Mat4) -> Option<Hit> {
        let root = self.nodes.first()?;
        let inv = matrix.inverse();
        // Do not normalise: local ray parameters are still world millimetres.
        let origin = inv.transform_point3(ray.origin);
        let dir = inv.transform_vector3(ray.dir);
        // Keep parallel slabs finite even when the ray is exactly on their boundary.
        let reciprocal = dir.recip().clamp(Vec3::splat(-1e30), Vec3::splat(1e30));
        let mut best = (f32::INFINITY, None);
        if root.entry(origin, reciprocal).is_finite() {
            self.visit(root, origin, dir, reciprocal, &mut best);
        }
        let (distance, tri) = best;
        let tri = tri?;
        let n = (tri.b - tri.a).cross(tri.c - tri.a);
        let normal = inv.transpose().transform_vector3(n).normalize();
        Some(Hit {
            distance,
            point: ray.origin + ray.dir * distance,
            normal: if normal.dot(ray.dir) > 0.0 { -normal } else { normal },
            triangle: tri.index,
            face: tri.face,
        })
    }

    fn visit<'a>(&'a self, node: &Node, origin: Vec3, dir: Vec3, reciprocal: Vec3, best: &mut (f32, Option<&'a Triangle>)) {
        let first = node.first as usize;
        if node.count != 0 {
            for tri in &self.triangles[first..first + node.count as usize] {
                if let Some(distance) = tri.intersect(origin, dir) && distance < best.0 {
                    *best = (distance, Some(tri));
                }
            }
            return;
        }
        let mut a = &self.nodes[first];
        let mut b = &self.nodes[first + 1];
        let mut ta = a.entry(origin, reciprocal);
        let mut tb = b.entry(origin, reciprocal);
        if ta > tb {
            std::mem::swap(&mut a, &mut b);
            std::mem::swap(&mut ta, &mut tb);
        }
        if ta < best.0 { self.visit(a, origin, dir, reciprocal, best); }
        if tb < best.0 { self.visit(b, origin, dir, reciprocal, best); }
    }
}

impl Node {
    fn leaf(first: usize, tris: &[Triangle]) -> Self {
        let mut lo = Vec3::INFINITY;
        let mut hi = Vec3::NEG_INFINITY;
        for t in tris {
            lo = lo.min(t.a).min(t.b).min(t.c);
            hi = hi.max(t.a).max(t.b).max(t.c);
        }
        Self { lo, hi, first: first as u32, count: tris.len() as u32 }
    }

    fn entry(&self, origin: Vec3, reciprocal: Vec3) -> f32 {
        let a = (self.lo - origin) * reciprocal;
        let b = (self.hi - origin) * reciprocal;
        let near = a.min(b).max_element().max(0.0);
        if near <= a.max(b).min_element() { near } else { f32::INFINITY }
    }
}

impl Triangle {
    fn intersect(&self, origin: Vec3, dir: Vec3) -> Option<f32> {
        let ab = self.b - self.a;
        let ac = self.c - self.a;
        let p = dir.cross(ac);
        let det = ab.dot(p);
        if det == 0.0 { return None; }
        let offset = origin - self.a;
        let u = offset.dot(p) / det;
        if !(0.0..=1.0).contains(&u) { return None; }
        let q = offset.cross(ab);
        let v = dir.dot(q) / det;
        if v < 0.0 || u + v > 1.0 { return None; }
        let t = ac.dot(q) / det;
        (t >= 0.0).then_some(t)
    }
}

pub(crate) fn segment_distance(a: Vec2, b: Vec2, at: Vec2) -> (f32, f32) {
    let ab = b - a;
    let t = ((at - a).dot(ab) / ab.length_squared().max(1e-12)).clamp(0.0, 1.0);
    (at.distance(a + ab * t), t)
}

/// The CAD edge within `radius` pixels of `at` that is nearest on screen and not hidden behind `occluder` (distance of the surface hit there).
/// Answers its id (`MeshData::edge_ids`) and a point on it in the mesh's own space, the middle of the whole edge by length.
pub fn edge_near(mesh: &MeshData, matrix: Mat4, camera: &Camera, vp: Viewport, at: Vec2, radius: f32, occluder: Option<f32>) -> Option<(u32, Vec3)> {
    let transform = camera.view_proj(vp) * matrix;
    let screen = |p: glam::Vec4| (p.truncate().truncate() / p.w * Vec2::new(1.0, -1.0) + Vec2::ONE) * vp.size * 0.5;
    let ray = camera.ray(at, vp);
    let mut nearest = radius;
    let mut depth = f32::INFINITY;
    let mut picked = None;
    for (seg, &id) in mesh.edges.iter().zip(&mesh.edge_ids) {
        let [a, b] = seg.map(Vec3::from);
        let mut p = transform * a.extend(1.0);
        let mut q = transform * b.extend(1.0);
        if p.z < 0.0 && q.z < 0.0 { continue; }
        let mut start = 0.0;
        let mut end = 1.0;
        if p.z < 0.0 {
            start = p.z / (p.z - q.z);
            p = p.lerp(q, start);
        } else if q.z < 0.0 {
            end = p.z / (p.z - q.z);
            q = p.lerp(q, end);
        }
        let (d, t) = segment_distance(screen(p), screen(q), at);
        if d > nearest { continue; }
        // Interpolate in homogeneous space, not linearly in pixels.
        let u = t * p.w / (q.w * (1.0 - t) + t * p.w);
        let world = matrix.transform_point3(a.lerp(b, start + (end - start) * u));
        let z = (world - ray.origin).dot(ray.dir);
        if d == nearest && z >= depth { continue; }
        if let Some(limit) = occluder && z > limit + 0.001 + d * camera.mm_per_px(world, vp) { continue; }
        nearest = d;
        depth = z;
        picked = Some(id);
    }
    let id = picked?;
    let segments = mesh.edges.iter().zip(&mesh.edge_ids).filter(|&(_, &i)| i == id).map(|(seg, _)| {
        let [a, b] = seg.map(Vec3::from);
        (a, b, a.distance(b))
    });
    let mut left = segments.clone().map(|(_, _, len)| len).sum::<f32>() * 0.5;
    for (a, b, len) in segments {
        if left <= len { return Some((id, a.lerp(b, left / len.max(f32::MIN_POSITIVE)))); }
        left -= len;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;

    #[test]
    fn bvh_agrees_with_world_space_scan() {
        let mut state = 17_u32;
        let mut random = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            state as f32 / u32::MAX as f32 - 0.5
        };
        let mut vector = || Vec3::new(random(), random(), random());
        let mut mesh = MeshData::default();
        for i in 0..1000 {
            let center = vector() * 40.0;
            for _ in 0..3 { mesh.positions.push((center + vector() * 7.0).into()); }
            mesh.triangles.push([3*i, 3*i+1, 3*i+2]);
            mesh.faces.push(i + 100);
        }
        let matrix = Mat4::from_scale_rotation_translation(Vec3::new(1.2, 0.8, 2.0), Quat::from_rotation_y(0.8), Vec3::Y * 5.0);
        let bvh = Pickable::new(&mesh);
        for _ in 0..100 {
            let ray = Ray { origin: vector() * 50.0, dir: vector().normalize() };
            let brute = mesh.triangles.iter().zip(&mesh.faces).filter_map(|(ids, &face)| {
                let [a, b, c] = ids.map(|i| matrix.transform_point3(mesh.positions[i as usize].into()));
                Triangle { a, b, c, index: 0, face }.intersect(ray.origin, ray.dir).map(|d| (d, face))
            }).min_by(|a, b| a.0.total_cmp(&b.0));
            let hit = bvh.hit(&ray, matrix);
            assert_eq!(hit.map(|h| h.face), brute.map(|b| b.1));
            if let Some(h) = hit {
                assert!((h.distance - brute.unwrap().0).abs() < 0.001);
                assert!(h.normal.is_normalized() && h.normal.dot(ray.dir) <= 0.0);
            }
        }
    }

    #[test]
    fn edge_respects_occlusion_and_returns_local_half_length() {
        let mesh = MeshData {
            edges: vec![[[0.,0.,0.], [3.,0.,0.]], [[3.,0.,0.], [3.,7.,0.]]],
            edge_ids: vec![7,7], ..Default::default()
        };
        let camera = Camera::default();
        let vp = Viewport { size: Vec2::splat(800.0), dpr: 1.0 };
        let at = vp.size * 0.5;
        let pick = |depth| edge_near(&mesh, Mat4::from_translation(camera.target - Vec3::X), &camera, vp, at, 5.0, Some(depth));
        assert_eq!(pick(camera.distance - 1.0), None);
        assert_eq!(pick(camera.distance), Some((7, Vec3::new(3.0, 2.0, 0.0))));
    }
}
