use glam::{Quat, Vec2, Vec3};

use crate::{Camera, Line, Overlay, Viewport, pick::segment_distance};

const RADIUS: f32 = 76.0;
const COLORS: [[f32; 3]; 3] = [[1.0, 0.31, 0.28], [0.27, 0.87, 0.49], [0.25, 0.62, 1.0]];

fn circle<const N: usize>(u: Vec3, v: Vec3) -> impl Iterator<Item = Vec3> {
    (0..=N).map(move |i| {
        let (s, c) = (std::f32::consts::TAU * i as f32 / N as f32).sin_cos();
        u * c + v * s
    })
}

fn snapped(n: f32, step: f32) -> f32 {
    if step > 0.0 { (n / step).round() * step } else { n }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GizmoMode {
    /// Arrows along the axes, squares in the planes, a dot for the bed plane (free move on x and y).
    Move,
    /// Rings about the axes.
    Rotate,
    /// Handles in the middle of the six faces of the bounding box, to resize along one axis with the other side staying put.
    Size,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// 0 x, 1 y, 2 z.
    Axis(usize),
    /// The plane square to this axis.
    Plane(usize),
    Ring(usize),
    /// Axis, and whether it is the face at the maximum.
    Face(usize, bool),
}

/// The manipulator of the selection. `min` and `max` are the bounds of the selection in the frame `rotation` about `origin`.
#[derive(Clone, Debug, PartialEq)]
pub struct Gizmo {
    pub mode: GizmoMode,
    pub origin: Vec3,
    /// The axes' frame: identity for world axes, the object's rotation for its own.
    pub rotation: Quat,
    pub min: Vec3,
    pub max: Vec3,
}

/// What a drag amounts to since it began, snapped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drag {
    /// World millimetres.
    Move(Vec3),
    /// Degrees about gizmo axis `axis`.
    Rotate { axis: usize, degrees: f32 },
    /// The box grew by `by` mm along gizmo axis `axis`, at its maximum face or its minimum face.
    Size { axis: usize, max: bool, by: f32 },
}

impl Gizmo {
    fn axes(&self, i: usize) -> [Vec3; 3] {
        std::array::from_fn(|k| self.rotation * Vec3::AXES[(i + k) % 3])
    }

    fn face(&self, i: usize, max: bool) -> Vec3 {
        let mut center = (self.min + self.max) * 0.5;
        center[i] = if max { self.max[i] } else { self.min[i] };
        self.origin + self.rotation * center
    }

    fn square(&self, u: Vec3, v: Vec3) -> [Vec3; 4] {
        [(17.,17.), (33.,17.), (33.,33.), (17.,33.)].map(|(a,b)| self.origin + a*u + b*v)
    }

    /// Adds the manipulator to `overlay`: about 90 px arms whatever the zoom, x red, y green, z blue, the hot handle brighter, others dimmed during a drag.
    pub fn draw(&self, camera: &Camera, vp: Viewport, hot: Option<Handle>, dragging: bool, overlay: &mut Overlay) {
        let scale = camera.mm_per_px(self.origin, vp);
        if scale == 0.0 { return; }
        let mut line = |a, b, color, width| overlay.lines.push(Line { a, b, color, width, on_top: true });
        let style = |handle, rgb: [f32; 3]| {
            let active = hot == Some(handle);
            let color = Vec3::from(rgb).lerp(Vec3::ONE, if active { 0.37 } else { 0.0 });
            color.extend(if dragging && !active { 0.27 } else { 1.0 }).to_array()
        };
        for (i, rgb) in COLORS.into_iter().enumerate() {
            let [n, u, v] = self.axes(i).map(|a| a * scale);
            match self.mode {
                GizmoMode::Move => {
                    let color = style(Handle::Axis(i), rgb);
                    let base = self.origin + n * 74.0;
                    let tip = self.origin + n * 91.0;
                    line(self.origin, base, color, 3.0);
                    let mut last = base + u * 6.0;
                    for p in circle::<16>(u, v).skip(1) {
                        let next = base + p * 6.0;
                        overlay.triangles.push(([last, next, tip], color));
                        overlay.triangles.push(([base, next, last], color));
                        last = next;
                    }
                    let square = self.square(u, v);
                    let mut color = style(Handle::Plane(i), rgb);
                    for j in 0..4 { line(square[j], square[(j+1)%4], color, 1.5); }
                    color[3] *= if hot == Some(Handle::Plane(i)) { 0.65 } else { 0.28 };
                    let [a,b,c,d] = square;
                    overlay.triangles.extend([([a,b,c], color), ([a,c,d], color)]);
                }
                GizmoMode::Rotate => {
                    let color = style(Handle::Ring(i), rgb);
                    let mut last = self.origin + u * RADIUS;
                    for p in circle::<96>(u, v).skip(1) {
                        let next = self.origin + p * RADIUS;
                        line(last, next, color, if hot == Some(Handle::Ring(i)) { 3.5 } else { 2.3 });
                        last = next;
                    }
                }
                GizmoMode::Size => {
                    for max in [false, true] {
                        let point = self.face(i, max);
                        let color = style(Handle::Face(i, max), rgb);
                        overlay.dots.push((point, 7.0, [0.05,0.05,0.05,color[3]]));
                        overlay.dots.push((point, 5.5, color));
                    }
                }
            }
        }
        if self.mode == GizmoMode::Move {
            let color = style(Handle::Plane(2), [0.94; 3]);
            overlay.dots.push((self.origin, 6.5, [0.05,0.05,0.05,color[3]]));
            overlay.dots.push((self.origin, 5.0, color));
        }
    }

    /// The handle under the pointer, with a few pixels to spare.
    pub fn hit(&self, camera: &Camera, vp: Viewport, at: Vec2) -> Option<Handle> {
        let project = |p| camera.project(p, vp);
        let center = project(self.origin)?;
        let scale = camera.mm_per_px(self.origin, vp);
        if self.mode == GizmoMode::Move && at.distance(center) <= 9.0 { return Some(Handle::Plane(2)); }
        let mut nearest = f32::INFINITY;
        let mut picked = None;
        let mut test = |handle, distance: f32, radius| {
            if distance <= radius && distance < nearest {
                nearest = distance;
                picked = Some(handle);
            }
        };
        for i in 0..3 {
            let [n, u, v] = self.axes(i).map(|a| a * scale);
            match self.mode {
                GizmoMode::Move => {
                    if let Some(tip) = project(self.origin + n * 91.0) {
                        let (d, t) = segment_distance(center, tip, at);
                        test(Handle::Axis(i), d, if t > 0.75 { 10.0 } else { 7.0 });
                    }
                    let square = self.square(u, v).map(project);
                    let mut low = f32::INFINITY;
                    let mut high = f32::NEG_INFINITY;
                    for j in 0..4 {
                        if let (Some(a), Some(b)) = (square[j], square[(j+1)%4]) {
                            let side = (b-a).perp_dot(at-a);
                            low = low.min(side);
                            high = high.max(side);
                            test(Handle::Plane(i), segment_distance(a,b,at).0, 4.0);
                        }
                    }
                    if square.iter().all(Option::is_some) && (low > 0.0 || high < 0.0) {
                        test(Handle::Plane(i), 0.0, 0.0);
                    }
                }
                GizmoMode::Rotate => {
                    let mut last = None;
                    for p in circle::<96>(u, v) {
                        let next = project(self.origin + p * RADIUS);
                        if let (Some(a), Some(b)) = (last, next) {
                            test(Handle::Ring(i), segment_distance(a,b,at).0, 8.0);
                        }
                        last = next;
                    }
                }
                GizmoMode::Size => {
                    for max in [false, true] {
                        if let Some(p) = project(self.face(i, max)) {
                            test(Handle::Face(i, max), p.distance(at), 11.0);
                        }
                    }
                }
            }
        }
        picked
    }

    /// The drag from `from` to `to` on `handle`, with `self` as it was when the drag began. `snap` is mm, or degrees for rings; 0 is free.
    pub fn drag(&self, camera: &Camera, vp: Viewport, handle: Handle, from: Vec2, to: Vec2, snap: f32) -> Drag {
        let [a,b] = [from,to].map(|p| camera.ray(p,vp));
        let [right,up,_] = camera.frame();
        let delta = to - from;
        let screen_move = |p| (delta.x * right - delta.y * up) * camera.mm_per_px(p,vp);
        let axis_move = |n: Vec3, p: Vec3| {
            // Plane containing the axis that faces the starting ray as directly as possible.
            let normal = a.dir - n * a.dir.dot(n);
            if normal.length_squared() > 0.01 && b.dir.dot(normal) > 0.05 * normal.length()
                && let (Some(x), Some(y)) = (a.plane(p, normal), b.plane(p, normal)) {
                return snapped((y-x).dot(n), snap);
            }
            snapped(screen_move(p).dot(n) / (1.0 - n.dot(a.dir).powi(2)).max(0.01), snap)
        };
        let plane_points = |n: Vec3| {
            let da = a.dir.dot(n);
            let db = b.dir.dot(n);
            if da.abs() < 0.06 || db.abs() < 0.06 || da * db < 0.0 { return None; }
            Some((a.plane(self.origin,n)?, b.plane(self.origin,n)?))
        };
        match handle {
            Handle::Axis(i) => {
                let n = self.axes(i)[0];
                Drag::Move(n * axis_move(n,self.origin))
            }
            Handle::Face(i,max) => {
                let d = axis_move(self.axes(i)[0], self.face(i,max));
                Drag::Size { axis: i, max, by: if max { d } else { -d } }
            }
            Handle::Plane(i) => {
                let center_dot = i == 2 && camera.project(self.origin,vp).is_some_and(|p| p.distance(from) <= 9.0);
                let [n,u,v] = if center_dot { [Vec3::Z, Vec3::X, Vec3::Y] } else { self.axes(i) };
                let d = plane_points(n).map_or_else(|| screen_move(self.origin), |(x,y)| y-x);
                Drag::Move(u * snapped(u.dot(d),snap) + v * snapped(v.dot(d),snap))
            }
            Handle::Ring(i) => {
                let n = self.axes(i)[0];
                let angle = if let Some((x,y)) = plane_points(n) {
                    let (x,y) = (x - self.origin, y - self.origin);
                    n.dot(x.cross(y)).atan2(x.dot(y))
                } else {
                    // An edge-on ring collapses to a line; drag along its front tangent.
                    screen_move(self.origin).dot(n.cross(-a.dir)) / (RADIUS * camera.mm_per_px(self.origin,vp)).max(1e-6)
                };
                Drag::Rotate { axis: i, degrees: snapped(angle.to_degrees(), snap) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snaps_in_rotated_axes_not_world_components() {
        let mut gizmo = Gizmo { mode: GizmoMode::Move, origin: Vec3::Z * 20.0, rotation: Quat::from_rotation_z(0.2), min: Vec3::splat(-20.0), max: Vec3::splat(20.0) };
        let vp = Viewport { size: Vec2::splat(800.0), dpr: 2.0 };
        for ortho in [true,false] {
            let camera = Camera { ortho, ..Default::default() };
            let at = |p| camera.project(p,vp).unwrap();
            for i in 0..3 {
                let [n,u,v] = gizmo.axes(i);
                gizmo.mode = GizmoMode::Move;
                let start = gizmo.origin + n * 16.0;
                let d = gizmo.drag(&camera,vp,Handle::Axis(i),at(start),at(start + n * 7.7),2.0);
                assert_eq!(d, Drag::Move(n * 8.0));
                let start = gizmo.origin + (u+v) * 15.0;
                let d = gizmo.drag(&camera,vp,Handle::Plane(i),at(start),at(start + u * 2.4 - v * 5.6),2.0);
                assert_eq!(d, Drag::Move(u * 2.0 - v * 6.0));
                gizmo.mode = GizmoMode::Rotate;
                let end = Quat::from_axis_angle(n, 31_f32.to_radians()) * u;
                let d = gizmo.drag(&camera,vp,Handle::Ring(i),at(gizmo.origin + u*20.0),at(gizmo.origin + end*20.0),5.0);
                assert_eq!(d, Drag::Rotate { axis:i, degrees:30.0 });
                gizmo.mode = GizmoMode::Size;
                let p = gizmo.face(i,false);
                assert_eq!(gizmo.drag(&camera,vp,Handle::Face(i,false),at(p),at(p - n*3.2),1.0), Drag::Size { axis:i,max:false,by:3.0 });
            }
        }
    }
}
