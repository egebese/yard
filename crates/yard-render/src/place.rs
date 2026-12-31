//! Places a design can be shown in, at its true size: where the set stands around it, how it is lit, and where the camera may go.
//! The sets themselves are built in `sets.rs` and drawn in `stage.rs`.

use glam::Vec3;

use crate::{Camera, Ray, Viewport};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    /// On a wooden desk among everyday things.
    Desk,
    /// Its back, the +y side, against a painted wall.
    Wall,
    /// On the floor of a warehouse, a person beside it.
    Warehouse,
}

impl Place {
    pub const ALL: [Place; 3] = [Place::Desk, Place::Wall, Place::Warehouse];

    pub fn name(self) -> &'static str {
        match self {
            Place::Desk => "desk",
            Place::Wall => "wall",
            Place::Warehouse => "warehouse",
        }
    }

    pub fn parse(name: &str) -> Option<Place> {
        Place::ALL.into_iter().find(|p| p.name() == name)
    }

    /// Where something of these bounds reads best: up to about 600 mm on the desk, larger in the warehouse.
    pub fn for_size(lo: Vec3, hi: Vec3) -> Place {
        if (hi - lo).max_element() <= 600.0 { Place::Desk } else { Place::Warehouse }
    }
}

/// A design standing in a place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Staged {
    pub place: Place,
    /// The figure for scale, 1.75 m tall. Only the warehouse has one.
    pub person: bool,
    /// World bounds of the design when it was put there. The set stays around them while the design changes.
    pub anchor: [Vec3; 2],
}

/// How a place is lit.
pub(crate) struct Light {
    /// Towards the sun, window or lamps.
    pub dir: Vec3,
    pub color: Vec3,
    pub sky: Vec3,
    pub ground: Vec3,
    pub haze: Vec3,
    /// Haze per millimetre.
    pub density: f32,
    pub exposure: f32,
    /// How wide the edge of a shadow is, mm: near the design and far from it.
    pub soft: [f32; 2],
    /// How far a corner darkens what lies in it, mm.
    pub nook: f32,
}

/// A set around one design. Sets are built in their own coordinates: the floor or desk top at z = 0, the wall at y = 0,
/// the design in the middle of x.
pub(crate) struct Layout {
    /// The set's origin in the world.
    pub origin: Vec3,
    /// Half the design's size.
    pub half: Vec3,
    /// How high the design's lowest point is over the set's z = 0.
    pub lift: f32,
    /// Where the eye may be.
    pub room: [Vec3; 2],
    /// What a pointer finds besides the design: floor, desk and walls as boxes.
    pub solids: Vec<[Vec3; 2]>,
    /// The plane the design touches, facing it: normal and a point's distance along it, in the world.
    pub plane: (Vec3, f32),
    pub light: Light,
}

/// The desk top from its front left to its back right corner, for a design of this half size.
pub(crate) fn desk(half: Vec3) -> [Vec3; 2] {
    let clear = half.x.max(half.y) + 40.0;
    let wide = (clear + 420.0).max(800.0);
    let front = -(half.y + 200.0).max(240.0);
    let back = (front + 800.0).max(monitor(half) + 170.0);
    [Vec3::new(-wide, front, -30.0), Vec3::new(wide, back, 0.0)]
}

/// How far behind the design's middle the screen stands.
pub(crate) fn monitor(half: Vec3) -> f32 {
    (half.y + 270.0).max(340.0)
}

/// The floor under the desk.
pub(crate) const DESK_FLOOR: f32 = -750.0;

/// How high over the floor a design of this height hangs: a hook where a hand reaches it, something tall on the floor.
pub(crate) fn hang(height: f32) -> f32 {
    if height >= 1100.0 { 0.0 } else { 1300.0 - height / 2.0 }
}

/// The middle of the light switch beside a design at the wall, in the set: 80 mm that everybody knows.
pub(crate) fn switch(half: Vec3) -> Vec3 {
    Vec3::new(half.x + 96.0, 0.0, 1250.0)
}

/// The coin lying before a design on the desk, in the set: 23 mm across.
pub(crate) fn coin(half: Vec3) -> Vec3 {
    Vec3::new(half.x + 24.0, -half.y - 15.0, 0.0)
}

/// What the wall's opening view shows of the wall around a design of this half size: lowest and highest point over its middle,
/// and the height of the picture. The set keeps what it cannot show whole out of it.
pub(crate) fn wall_view(half: Vec3) -> (f32, f32, f32) {
    let height = 2.0 * half.z;
    let middle = hang(height) + half.z;
    // The design and the switch, and around them enough wall that a small design is a third of the picture's height.
    let (low, high) = ((middle - half.z).min(switch(half).z - 41.0), (middle + half.z).max(switch(half).z + 41.0));
    let pad = ((2.6 * height - (high - low)) / 2.0).max(0.12 * height + 20.0);
    let (low, high) = (low - pad - middle, high + pad - middle);
    (low, high, (high - low) / 0.86)
}

/// The two rows of racks: the y of the front of the one behind the design and of the one across the aisle, and half their length.
pub(crate) fn racks(half: Vec3) -> (f32, f32, f32) {
    ((half.y + 2600.0).max(3000.0), -(half.y + 3800.0).max(4500.0), 6.5 * BAY)
}

/// From one rack upright to the next.
pub(crate) const BAY: f32 = 2800.0;
pub(crate) const RACK_DEPTH: f32 = 1100.0;

impl Staged {
    pub(crate) fn layout(&self) -> Layout {
        let [lo, hi] = self.anchor;
        let (middle, half) = ((lo + hi) / 2.0, (hi - lo) / 2.0);
        let slab = |lo: Vec3, hi: Vec3| [lo, hi];
        match self.place {
            Place::Desk => {
                let [a, b] = desk(half);
                Layout {
                    origin: Vec3::new(middle.x, middle.y, 0.0),
                    half,
                    lift: lo.z,
                    room: [Vec3::new(-2500.0, a.y - 2400.0, 12.0), Vec3::new(2900.0, b.y + 1500.0, 1600.0)],
                    solids: vec![slab(a, b), slab(Vec3::new(-2600.0, a.y - 2600.0, DESK_FLOOR - 50.0), Vec3::new(3000.0, b.y + 1700.0, DESK_FLOOR))],
                    plane: (Vec3::Z, 0.0),
                    light: Light {
                        dir: Vec3::new(-0.52, -0.38, 0.76).normalize(),
                        color: Vec3::new(1.0, 0.94, 0.85) * 1.05,
                        sky: Vec3::new(0.60, 0.64, 0.72) * 0.60,
                        ground: Vec3::new(0.44, 0.36, 0.28) * 0.42,
                        haze: Vec3::new(0.80, 0.78, 0.75),
                        density: 1.0 / 3400.0,
                        exposure: 1.0,
                        soft: [(half.max_element() * 0.05).clamp(2.5, 9.0), 16.0],
                        nook: (half.max_element() * 0.5).clamp(14.0, 45.0),
                    },
                }
            }
            Place::Wall => {
                let lift = hang(hi.z - lo.z);
                Layout {
                    origin: Vec3::new(middle.x, hi.y, lo.z - lift),
                    half,
                    lift,
                    room: [Vec3::new(-3800.0, -4300.0, 40.0), Vec3::new(3800.0, -25.0, 2620.0)],
                    solids: vec![slab(Vec3::new(-4000.0, 0.0, 0.0), Vec3::new(4000.0, 150.0, 2700.0)), slab(Vec3::new(-4000.0, -4500.0, -50.0), Vec3::new(4000.0, 0.0, 0.0))],
                    plane: (-Vec3::Y, -hi.y),
                    light: Light {
                        dir: Vec3::new(-0.50, -0.60, 0.62).normalize(),
                        color: Vec3::new(1.0, 0.95, 0.87) * 1.0,
                        sky: Vec3::new(0.62, 0.64, 0.68) * 0.62,
                        ground: Vec3::new(0.46, 0.38, 0.30) * 0.45,
                        haze: Vec3::new(0.80, 0.79, 0.77),
                        density: 1.0 / 9000.0,
                        exposure: 1.0,
                        soft: [(half.max_element() * 0.06).clamp(3.0, 14.0), 22.0],
                        nook: (half.max_element() * 0.5).clamp(16.0, 60.0),
                    },
                }
            }
            Place::Warehouse => {
                let (behind, across, length) = racks(half);
                Layout {
                    origin: Vec3::new(middle.x, middle.y, 0.0),
                    half,
                    lift: lo.z,
                    room: [Vec3::new(-length - 900.0, across + 250.0, 60.0), Vec3::new(length + 900.0, behind - 250.0, 7600.0)],
                    solids: vec![slab(Vec3::new(-length - 1500.0, across - RACK_DEPTH - 600.0, -200.0), Vec3::new(length + 1500.0, behind + RACK_DEPTH + 600.0, 0.0))],
                    plane: (Vec3::Z, 0.0),
                    light: Light {
                        dir: Vec3::new(-0.20, -0.24, 0.95).normalize(),
                        color: Vec3::new(1.0, 0.98, 0.95) * 0.78,
                        sky: Vec3::new(0.70, 0.72, 0.75) * 0.60,
                        ground: Vec3::new(0.50, 0.49, 0.47) * 0.42,
                        haze: Vec3::new(0.74, 0.76, 0.78),
                        density: 1.0 / 110000.0,
                        exposure: 1.0,
                        soft: [(half.max_element() * 0.025).clamp(8.0, 28.0), 70.0],
                        nook: 260.0,
                    },
                }
            }
        }
    }

    /// Where the figure stands in the world, when there is one: from its feet to the top of its head.
    pub(crate) fn person(&self) -> Option<[Vec3; 2]> {
        let at = self.person_at()?;
        Some([at - Vec3::new(330.0, 250.0, 0.0), at + Vec3::new(330.0, 250.0, 1750.0)])
    }

    /// The point between the figure's feet.
    pub(crate) fn person_at(&self) -> Option<Vec3> {
        if !self.person || self.place != Place::Warehouse {
            return None;
        }
        let l = self.layout();
        Some(l.origin + Vec3::new(l.half.x + 620.0, -l.half.y * 0.25, 0.0))
    }

    /// The view a place opens with: the design in the middle, with enough around it to read its size.
    pub fn camera(&self, vp: Viewport) -> Camera {
        let [mut lo, mut hi] = self.anchor;
        let reach = (hi - lo).length() / 2.0;
        let (yaw, pitch) = match self.place {
            Place::Desk => {
                // Something tiny is seen close, with the coin and the pencil's tip; from a hand's size on, everything on the desk is in the picture.
                let around = (reach * 0.8).max(((hi - lo).max_element() * 1.2).clamp(24.0, 150.0));
                let coin = self.layout().origin + coin((hi - lo) / 2.0);
                lo = lo.min(coin - Vec3::new(12.0, 12.0, 0.0)) - Vec3::new(around, around, 0.0);
                hi = hi.max(coin + Vec3::new(12.0, 12.0, 0.0)) + Vec3::new(around, around, around * 0.25);
                (28.0, 21.0)
            }
            Place::Wall => {
                let l = self.layout();
                let (low, high, _) = wall_view(l.half);
                let (middle, switch) = ((lo.z + hi.z) / 2.0, l.origin + switch(l.half));
                let side = 0.2 * (hi.z - lo.z) + 25.0;
                (lo, hi) = (Vec3::new(lo.x - side, lo.y, middle + low), Vec3::new(hi.x.max(switch.x + 41.0) + side, hi.y, middle + high));
                (22.0, 4.0)
            }
            Place::Warehouse => {
                if let Some([a, b]) = self.person() {
                    (lo, hi) = (lo.min(a), hi.max(b));
                }
                let around = (reach * 0.45).max(500.0);
                lo -= Vec3::new(around, around, 0.0);
                hi += Vec3::new(around, around, around * 0.3);
                (30.0, 13.0)
            }
        };
        let mut camera = Camera { yaw, pitch, ortho: false, ..Camera::default() };
        camera.fit(lo, hi, vp);
        self.confine(&mut camera);
        camera
    }

    /// Keeps the eye inside the place: over the floor or the desk top and before the walls.
    pub fn confine(&self, camera: &mut Camera) {
        let l = self.layout();
        let [lo, hi] = l.room.map(|p| p + l.origin);
        camera.ortho = false;
        camera.target = camera.target.clamp(lo, hi);
        camera.distance = camera.distance.max(1.0);
        // Turning low, the view stops at the floor instead of coming closer.
        let lowest = ((lo.z - camera.target.z) / camera.distance).clamp(-1.0, 1.0).asin().to_degrees();
        camera.pitch = camera.pitch.max(lowest);
        let back = camera.frame()[2];
        let wall = (0..3).map(|i| if back[i] > 1e-6 { (hi[i] - camera.target[i]) / back[i] } else if back[i] < -1e-6 { (lo[i] - camera.target[i]) / back[i] } else { f32::INFINITY }).fold(f32::INFINITY, f32::min);
        camera.distance = camera.distance.min(wall.max(1.0));
    }

    /// Where a viewing ray meets the set: its floor, desk top or wall.
    pub fn hit(&self, ray: &Ray) -> Option<Vec3> {
        let l = self.layout();
        l.solids.iter().filter_map(|[lo, hi]| ray.enter(*lo + l.origin, *hi + l.origin)).min_by(|a, b| a.distance_squared(ray.origin).total_cmp(&b.distance_squared(ray.origin)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec2;

    #[test]
    fn the_eye_stays_over_the_floor_and_inside_the_walls() {
        let vp = Viewport { size: Vec2::new(900.0, 600.0), dpr: 1.0 };
        for place in Place::ALL {
            for size in [40.0, 500.0, 1500.0] {
                let staged = Staged { place, person: true, anchor: [Vec3::new(-size / 2.0, -size / 4.0, 0.0), Vec3::new(size / 2.0, size / 4.0, size)] };
                let l = staged.layout();
                let inside = |c: &Camera| c.eye().cmpge(l.room[0] + l.origin - 0.5).all() && c.eye().cmple(l.room[1] + l.origin + 0.5).all();
                let mut camera = staged.camera(vp);
                assert!(inside(&camera), "{place:?} {size}: opens inside");
                let middle = (staged.anchor[0] + staged.anchor[1]) / 2.0;
                assert!(camera.project(middle, vp).is_some_and(|p| p.cmpgt(vp.size * 0.1).all() && p.cmplt(vp.size * 0.9).all()), "{place:?} {size}: the design is in view");
                for turn in 0..40 {
                    camera.orbit(Vec2::new(37.0, if turn < 20 { -31.0 } else { 23.0 }));
                    camera.zoom(1.3, vp.size / 2.0, vp);
                    staged.confine(&mut camera);
                    assert!(inside(&camera), "{place:?} {size}: stays inside");
                }
            }
        }
    }

    #[test]
    fn a_pointer_finds_what_the_design_stands_on() {
        let staged = Staged { place: Place::Desk, person: false, anchor: [Vec3::new(10.0, 10.0, 0.0), Vec3::new(90.0, 60.0, 40.0)] };
        let down = |x: f32, y: f32| staged.hit(&Ray { origin: Vec3::new(x, y, 500.0), dir: Vec3::NEG_Z }).map(|p| p.z);
        assert_eq!(down(200.0, 35.0), Some(0.0), "the desk top");
        assert_eq!(down(200.0, -900.0), Some(DESK_FLOOR), "the floor before the desk");
    }
}
