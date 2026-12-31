use glam::{Mat4, Vec2, Vec3};
use yard_model::View;

use crate::Viewport;

const FOV: f32 = 40_f32.to_radians();
const POLE: f32 = 89.9;
/// The nearest a zoom comes to what it goes for, mm.
const CLOSEST: f32 = 2.0;

/// An orbit camera around `target`.
#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    pub target: Vec3,
    /// Degrees about Z; 0 looks from the front (-y).
    pub yaw: f32,
    /// Degrees above the bed, -89.9..=89.9.
    pub pitch: f32,
    pub distance: f32,
    pub ortho: bool,
}

/// A viewing ray in world space.
#[derive(Clone, Copy, Debug)]
pub struct Ray {
    pub origin: Vec3,
    /// Unit length.
    pub dir: Vec3,
}

impl Ray {
    /// Where the ray meets the plane through `point`, in front of the origin.
    pub fn plane(&self, point: Vec3, normal: Vec3) -> Option<Vec3> {
        let d = self.dir.dot(normal);
        if d.abs() < 1e-7 { return None; }
        let t = (point - self.origin).dot(normal) / d;
        (t >= 0.0).then(|| self.origin + self.dir * t)
    }

    /// Where the ray enters a box from outside.
    pub fn enter(&self, lo: Vec3, hi: Vec3) -> Option<Vec3> {
        let (a, b) = ((lo - self.origin) / self.dir, (hi - self.origin) / self.dir);
        let (near, far) = (a.min(b).max_element(), a.max(b).min_element());
        (near >= 0.0 && near <= far).then(|| self.origin + self.dir * near)
    }
}

impl Default for Camera {
    fn default() -> Self {
        Camera { target: Vec3::new(0.0, 0.0, 20.0), yaw: 35.0, pitch: 28.0, distance: 320.0, ortho: false }
    }
}

impl Camera {
    // Derive right from yaw, not a cross with world Z: plan views can be exactly vertical.
    pub(crate) fn frame(&self) -> [Vec3; 3] {
        let (s, c) = self.yaw.to_radians().sin_cos();
        let (z, r) = if self.pitch.abs() >= POLE { (self.pitch.signum(), 0.0) } else { self.pitch.to_radians().sin_cos() };
        let right = Vec3::new(c, s, 0.0);
        let back = Vec3::new(s * r, -c * r, z);
        [right, back.cross(right), back]
    }

    /// World position of the camera.
    pub fn eye(&self) -> Vec3 {
        self.target + self.frame()[2] * self.stand()
    }

    /// How far before the target the eye is. Without perspective that changes nothing in the picture, so it stands clear of the model however close the view is.
    fn stand(&self) -> f32 {
        if self.ortho { self.far() } else { self.distance }
    }

    fn far(&self) -> f32 {
        (self.distance * 32.0).max(2000.0)
    }

    /// World to wgpu clip space.
    pub fn view_proj(&self, vp: Viewport) -> Mat4 {
        self.view_proj_within(vp, self.distance * 0.005, self.far())
    }

    /// The same with its own nearest and farthest depth in perspective: a place around the model reaches further than the model.
    pub(crate) fn view_proj_within(&self, vp: Viewport, near: f32, far: f32) -> Mat4 {
        let [right, up, back] = self.frame();
        let half = vp.size.max(Vec2::ONE) * (pixel_angle(vp) * 0.5);
        let x = right.extend(-right.dot(self.target)) / half.x;
        let y = up.extend(-up.dot(self.target)) / half.y;
        let depth = (-back).extend(self.stand() + back.dot(self.target));
        let w = glam::Vec4::W;
        if self.ortho {
            Mat4::from_rows(x / self.distance, y / self.distance, depth / (2.0 * self.far()), w)
        } else {
            Mat4::from_rows(x, y, (depth - w * near) * (far / (far - near)), depth)
        }
    }

    /// Viewing ray through a CSS pixel.
    pub fn ray(&self, at: Vec2, vp: Viewport) -> Ray {
        let [right, up, back] = self.frame();
        let delta = (at - vp.size * 0.5) * pixel_angle(vp);
        let offset = right * delta.x - up * delta.y;
        let eye = self.eye();
        if self.ortho {
            Ray { origin: eye + offset * self.distance, dir: -back }
        } else {
            Ray { origin: eye, dir: (offset - back).normalize() }
        }
    }

    /// Screen position of a world point; `None` behind the camera.
    pub fn project(&self, p: Vec3, vp: Viewport) -> Option<Vec2> {
        let [right, up, back] = self.frame();
        let v = p - self.target;
        let depth = self.stand() - v.dot(back);
        if depth <= 0.0 { return None; }
        let scale = if self.ortho { self.distance } else { depth } * pixel_angle(vp);
        Some(vp.size * 0.5 + Vec2::new(v.dot(right), -v.dot(up)) / scale)
    }

    /// Millimetres one pixel covers at `p`: sizes things that stay the same on screen.
    pub fn mm_per_px(&self, p: Vec3, vp: Viewport) -> f32 {
        let depth = if self.ortho { self.distance } else { self.distance - (p - self.target).dot(self.frame()[2]) };
        depth.max(0.0) * pixel_angle(vp)
    }

    /// Rotates the view by a pointer delta in pixels.
    pub fn orbit(&mut self, by: Vec2) {
        self.yaw = (self.yaw - by.x * 0.35).rem_euclid(360.0);
        self.pitch = (self.pitch + by.y * 0.35).clamp(-POLE, POLE);
    }

    /// Moves the view with the pointer: what is under it at the target's depth stays under it.
    pub fn pan(&mut self, by: Vec2, vp: Viewport) {
        let [right, up, _] = self.frame();
        self.target += (up * by.y - right * by.x) * (pixel_angle(vp) * self.distance);
    }

    /// Moves the target to the depth of `p` and leaves the picture as it is. Zoom, pan and orbit go by the target's depth, so this makes them fit what is looked at.
    pub fn reach(&mut self, p: Vec3) {
        let back = self.frame()[2];
        let nearer = (p - self.target).dot(back);
        if !self.ortho {
            if nearer >= self.distance { return; }
            self.distance -= nearer;
        }
        self.target += back * nearer;
    }

    /// `factor` below 1 comes closer; the point under `at` stays there.
    pub fn zoom(&mut self, factor: f32, at: Vec2, vp: Viewport) {
        let distance = (self.distance * factor).clamp(CLOSEST.min(self.distance), 1e6);
        self.pan((at - vp.size * 0.5) * (distance / self.distance - 1.0), vp);
        self.distance = distance;
    }

    /// Frames world bounds, keeping the direction.
    pub fn fit(&mut self, min: Vec3, max: Vec3, vp: Viewport) {
        self.target = (min + max) * 0.5;
        let [right, up, back] = self.frame();
        let extent = vp.size.max(Vec2::ONE) * (pixel_angle(vp) * 0.43);
        let mut distance = 1.0_f32;
        for x in [min.x, max.x] {
            for y in [min.y, max.y] {
                for z in [min.z, max.z] {
                    let v = Vec3::new(x, y, z) - self.target;
                    let d = (Vec2::new(right.dot(v), up.dot(v)).abs() / extent).max_element();
                    let depth = back.dot(v);
                    distance = distance.max(depth * 1.02).max(if self.ortho { d } else { d + depth });
                }
            }
        }
        self.distance = distance;
    }

    /// Turns to a standard view, keeping target and distance.
    pub fn look(&mut self, view: View) {
        let (back, _) = view.frame();
        self.yaw = if back.z.abs() == 1.0 { 0.0 } else { back.x.atan2(-back.y).to_degrees() as f32 };
        self.pitch = (back.z.asin().to_degrees() as f32).clamp(-POLE, POLE);
    }

    /// A camera part of the way (`t` 0..1) from this one to `to`, turning the short way: for animated moves.
    pub fn lerp(&self, to: &Camera, t: f32) -> Camera {
        if t >= 1.0 { return to.clone(); }
        let turn = (to.yaw - self.yaw + 180.0).rem_euclid(360.0) - 180.0;
        Camera {
            target: self.target.lerp(to.target, t),
            yaw: self.yaw + turn * t,
            pitch: self.pitch + (to.pitch - self.pitch) * t,
            distance: self.distance + (to.distance - self.distance) * t,
            ortho: self.ortho,
        }
    }
}

/// The angle one CSS pixel is seen under, for small angles.
pub(crate) fn pixel_angle(vp: Viewport) -> f32 {
    2.0 * (FOV * 0.5).tan() / vp.size.y.max(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_matches_gpu_rays_and_pointer_zoom() {
        let vp = Viewport { size: Vec2::new(913.0, 628.0), dpr: 2.0 };
        for ortho in [false, true] {
            for view in View::ALL {
                let mut c = Camera { ortho, ..Camera::default() };
                c.look(view);
                let p = Vec3::new(58.0, -32.0, 61.0);
                let at = c.project(p, vp).unwrap();
                let clip = c.view_proj(vp).project_point3(p);
                let gpu = (clip.truncate() * Vec2::new(1.0, -1.0) + Vec2::ONE) * vp.size * 0.5;
                assert!(gpu.distance(at) < 0.001);
                let ray = c.ray(at, vp);
                assert!(ray.plane(p, ray.dir).unwrap().distance(p) < 0.001);
                c.zoom(0.56, at, vp);
                assert!(c.project(p, vp).unwrap().distance(at) < 0.001);
            }
        }
    }

    #[test]
    fn zooming_stops_in_front_of_what_it_goes_for() {
        let vp = Viewport { size: Vec2::new(900.0, 600.0), dpr: 1.0 };
        // The front corner of a big part, far before the target in its middle.
        let (corner, behind) = (Vec3::new(20.0, -100.0, 60.0), Vec3::new(-40.0, 90.0, 0.0));
        for ortho in [false, true] {
            let mut c = Camera { ortho, ..Camera::default() };
            let (at, other) = (c.project(corner, vp).unwrap(), c.project(behind, vp).unwrap());
            c.reach(corner);
            assert!(c.project(corner, vp).unwrap().distance(at) < 0.01 && c.project(behind, vp).unwrap().distance(other) < 0.01, "the picture stays");
            for _ in 0..200 {
                c.reach(corner);
                c.zoom(0.8, at, vp);
            }
            assert!(c.project(corner, vp).unwrap().distance(at) < 1.0);
            let z = c.view_proj(vp).project_point3(corner).z;
            assert!((0.0..1.0).contains(&z), "still in view: {z}");
            assert!(c.mm_per_px(corner, vp) < 0.01, "and close");
        }
    }

    #[test]
    fn a_ray_enters_a_box_only_from_outside() {
        let ray = |z| Ray { origin: Vec3::new(0.0, 0.0, z), dir: Vec3::NEG_Z };
        let (lo, hi) = (Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 5.0));
        assert_eq!(ray(9.0).enter(lo, hi), Some(Vec3::new(0.0, 0.0, 5.0)));
        assert_eq!(ray(3.0).enter(lo, hi), None);
        assert_eq!(Ray { origin: Vec3::new(3.0, 0.0, 9.0), dir: Vec3::NEG_Z }.enter(lo, hi), None);
    }
}
