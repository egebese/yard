//! The 3D view: camera, meshes, picking and every drag. It lives outside the reactive graph, reads the store when it draws
//! and draws only when something asked for a frame.

mod ghost;
mod input;
pub mod place;
mod probe;
mod resize;
mod sim;
pub mod sketch;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use glam::{Mat4, Vec2, Vec3};
use leptos::{prelude::*, task::spawn_local};
use wasm_bindgen::{JsCast, prelude::Closure};
use web_sys::HtmlCanvasElement;
use yard_model::{MeshData, State, Toolpaths, View};
use yard_render::{Camera, Gizmo, GizmoMode, Handle, Hit, Item, Look, Overlay, Pickable, Renderer, Scene, Shading, Theme, Viewport};

pub use ghost::{SHAPES, default_shape};
pub use input::{Drag, add_shape};
pub use sim::Map;

use crate::{
    net,
    store::{Shade, Tool, store},
};

pub const ACCENT: [f32; 4] = [1.0, 0.416, 0.122, 1.0];
pub const ACCENT_HI: [f32; 4] = [1.0, 0.62, 0.38, 1.0];
pub const WHITE: [f32; 4] = [0.93, 0.93, 0.93, 1.0];

thread_local! {
    static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) };
    static FRAME: Closure<dyn FnMut(f64)> = Closure::new(|now: f64| {
        with(|e| e.frame(now));
    });
}

/// Runs `f` on the 3D view, if there is one and it is not already busy.
pub fn with<R>(f: impl FnOnce(&mut Engine) -> R) -> Option<R> {
    ENGINE.with(|e| e.try_borrow_mut().ok()?.as_mut().map(f))
}

pub fn now() -> f64 {
    web_sys::window().and_then(|w| w.performance()).map_or(0.0, |p| p.now())
}

struct Anim {
    from: Camera,
    to: Camera,
    start: f64,
}

/// An object as the view shows it.
pub struct Drawn {
    pub id: String,
    pub mesh: String,
    pub matrix: Mat4,
    pub color: [f32; 3],
    pub look: Look,
    /// Can be pointed at: in the group being worked in, and not locked.
    pub live: bool,
    /// Lights up with what the pointer would take hold of.
    pub lit: bool,
}

pub struct Engine {
    pub canvas: HtmlCanvasElement,
    renderer: Option<Renderer>,
    pub vp: Viewport,
    pub camera: Camera,
    anim: Option<Anim>,
    pub meshes: HashMap<String, Rc<MeshData>>,
    pickables: HashMap<String, Pickable>,
    loading: HashSet<String>,
    /// Per object, the mesh that is loaded and the matrix it belongs with: stays until a newer mesh has arrived.
    shown: HashMap<String, (String, Mat4)>,
    /// Matrices of objects being dragged, until the server's state has caught up.
    pub preview: HashMap<String, Mat4>,
    preview_rev: Option<u64>,
    /// The gizmo as the drag left it, while `preview` is in charge.
    pub hold: Option<Gizmo>,
    pub drag: Drag,
    pub hot: Option<Handle>,
    flashes: HashMap<String, f64>,
    /// Objects a step of the agent's brought, and when each began to come in: `None` until its mesh is there.
    arriving: HashMap<String, Option<f64>>,
    /// When the user last moved the camera himself.
    pub(super) steered: f64,
    pub ghost: Option<(&'static str, Mat4)>,
    pub space: bool,
    /// W, A, S, D as they are held down, each by the physical key that pressed it.
    pub held: [Option<String>; 4],
    /// When the held keys last moved the view.
    panned: f64,
    pub sketch: Option<sketch::Sketch>,
    /// The drag just finished, whose readout can still be corrected by typing.
    pub last: Option<input::Xform>,
    pub probe: probe::Probe,
    /// World bounds of the sliced plate on the GPU.
    plate: Option<[Vec3; 2]>,
    /// Where the model was looked at from before the layer preview.
    before: Option<Camera>,
    sim: sim::Sim,
    /// The Scene view, while it is on.
    place: place::Staging,
    raf: bool,
    dirty: bool,
    fitted: bool,
}

/// Starts the view on `canvas`. The GPU arrives a moment later; until then frames are skipped.
pub fn mount(canvas: HtmlCanvasElement) {
    let engine = Engine {
        canvas: canvas.clone(),
        renderer: None,
        vp: Viewport { size: Vec2::new(canvas.client_width().max(1) as f32, canvas.client_height().max(1) as f32), dpr: device_pixel_ratio() },
        camera: Camera::default(),
        anim: None,
        meshes: HashMap::new(),
        pickables: HashMap::new(),
        loading: HashSet::new(),
        shown: HashMap::new(),
        preview: HashMap::new(),
        preview_rev: None,
        hold: None,
        drag: Drag::None,
        hot: None,
        flashes: HashMap::new(),
        arriving: HashMap::new(),
        steered: f64::NEG_INFINITY,
        ghost: None,
        space: false,
        held: Default::default(),
        panned: 0.0,
        sketch: None,
        last: None,
        probe: probe::Probe::default(),
        plate: None,
        before: None,
        sim: sim::Sim::default(),
        place: place::Staging::default(),
        raf: false,
        dirty: false,
        fitted: false,
    };
    ENGINE.with(|e| *e.borrow_mut() = Some(engine));
    spawn_local(async move {
        match Renderer::for_canvas(canvas).await {
            Ok(mut renderer) => {
                with(|e| {
                    for (key, mesh) in &e.meshes {
                        renderer.upload(key, mesh);
                    }
                    e.renderer = Some(renderer);
                    e.invalidate();
                });
            }
            Err(e) => store().gpu_error.set(Some(e.to_string())),
        }
    });
}

/// Whether the view shows a sliced plate's layers instead of the scene.
fn previewing() -> bool {
    let s = store();
    s.previewing.get_untracked() && s.plate.with_untracked(Option::is_some)
}

fn device_pixel_ratio() -> f32 {
    web_sys::window().map_or(1.0, |w| w.device_pixel_ratio() as f32)
}

pub fn mat(m: &[f32; 16]) -> Mat4 {
    Mat4::from_cols_array(m)
}

fn rgb(hex: &str) -> [f32; 3] {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0xc9ccd1);
    [(v >> 16) & 255, (v >> 8) & 255, v & 255].map(|c| c as f32 / 255.0)
}

/// Milliseconds an object the agent added takes to come in, and the size it starts from.
const ARRIVE: f64 = 300.0;
const SMALL: f32 = 0.85;
/// The camera is not taken anywhere this long after the user moved it himself.
const HANDS_OFF: f64 = 4000.0;

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

impl Engine {
    /// Asks for a frame.
    pub fn invalidate(&mut self) {
        self.dirty = true;
        if !self.raf {
            self.raf = true;
            FRAME.with(|f| {
                let _ = web_sys::window().expect("a window").request_animation_frame(f.as_ref().unchecked_ref());
            });
        }
    }

    pub fn resize(&mut self) {
        let size = Vec2::new(self.canvas.client_width().max(1) as f32, self.canvas.client_height().max(1) as f32);
        let vp = Viewport { size, dpr: device_pixel_ratio() };
        // Hidden behind the drawing, the canvas has no size: keep the last one.
        if self.canvas.client_width() > 0 && vp != self.vp {
            self.vp = vp;
            self.invalidate();
        }
    }

    fn frame(&mut self, now: f64) {
        self.raf = false;
        let mut again = false;
        if let Some(a) = &self.anim {
            let t = ((now - a.start) / 260.0).clamp(0.0, 1.0) as f32;
            self.camera = a.from.lerp(&a.to, ease(t));
            if t >= 1.0 {
                self.anim = None;
            } else {
                again = true;
            }
        }
        again |= self.pan_held(now);
        again |= self.sim_tick(now);
        again |= self.place_tick(now);
        self.flashes.retain(|_, start| now - *start < 1500.0);
        again |= !self.flashes.is_empty();
        self.arriving.retain(|_, start| start.is_none_or(|start| now - start < ARRIVE));
        again |= self.arriving.values().any(Option::is_some);
        if (self.dirty || again) && self.canvas.client_width() > 0 {
            self.dirty = false;
            self.draw(now);
        }
        if again {
            self.invalidate();
        }
    }

    /// Starts moving the view with one of W, A, S, D until it is let go.
    pub fn hold_pan(&mut self, key: usize, code: String) {
        if self.held.iter().all(Option::is_none) {
            self.panned = now();
            self.reach(self.vp.size / 2.0);
        }
        self.held[key] = Some(code);
        self.invalidate();
    }

    /// Moves the view by what the held keys ask for since the last frame; `true` while any is down.
    fn pan_held(&mut self, now: f64) -> bool {
        if self.held.iter().all(Option::is_none) {
            return false;
        }
        let seconds = ((now - self.panned) / 1000.0).clamp(0.0, 0.05) as f32;
        (self.panned, self.steered) = (now, now);
        let [w, a, s, d] = self.held.each_ref().map(|k| k.is_some() as u8 as f32);
        // An object or a sketch point being dragged stays under the pointer.
        if !matches!(self.drag, Drag::Xform(_) | Drag::Sketch | Drag::Pull(_)) {
            self.anim = None;
            // One view a second, and up to two close up, where a view is only a few millimetres.
            let speed = (60.0 / self.camera.distance).sqrt().clamp(1.0, 2.0);
            self.camera.pan(Vec2::new(a - d, w - s).normalize_or_zero() * self.vp.size.min_element() * speed * seconds, self.vp);
        }
        true
    }

    /// Takes the depth of what is seen at `at` for the moves that follow; `false` when nothing is there.
    pub(super) fn reach(&mut self, at: Vec2) -> bool {
        let ray = self.camera.ray(at, self.vp);
        let seen = match self.plate.filter(|_| previewing()) {
            Some([lo, hi]) => ray.enter(lo, hi),
            None => self.pick(at).map(|(_, hit)| hit.point),
        };
        let bed = store().peek(|s| Vec3::from(s.doc.printer.bed.map(|v| v as f32)) / 2.0).unwrap_or_default();
        let seen = match &self.place.staged {
            // In a place there is no bed, and its floor, desk or wall is seen as well.
            Some(staged) => seen.or_else(|| staged.hit(&ray)),
            None => seen.or_else(|| self.bed_point(at).filter(|p| p.truncate().abs().cmple(bed.truncate()).all())),
        };
        if let Some(p) = seen {
            self.camera.reach(p);
        }
        seen.is_some()
    }

    /// Zooms on what is seen at `at`. Over nothing there is no surface to stop at, so it stops where the view still shows a part.
    pub(super) fn zoom(&mut self, factor: f32, at: Vec2) {
        let least = if self.reach(at) { 0.0 } else { (25.0 / self.camera.distance).min(1.0) };
        self.camera.zoom(if factor < 1.0 { factor.max(least) } else { factor }, at, self.vp);
    }

    /// Where the camera is heading: the end of a move under way, else where it is.
    pub(super) fn heading(&self) -> Camera {
        self.anim.as_ref().map_or_else(|| self.camera.clone(), |a| a.to.clone())
    }

    /// Moves the camera there smoothly.
    pub fn fly(&mut self, to: Camera) {
        self.anim = Some(Anim { from: self.camera.clone(), to, start: now() });
        self.invalidate();
    }

    pub fn look(&mut self, view: View) {
        let mut to = self.heading();
        to.look(view);
        self.fly(to);
    }

    pub fn set_ortho(&mut self, on: bool) {
        self.camera.ortho = on;
        if let Some(a) = &mut self.anim {
            a.to.ortho = on;
            a.from.ortho = on;
        }
        store().ortho.set(on);
        self.invalidate();
    }

    /// World bounds of objects, from the server's measurements.
    pub fn bounds(&self, ids: &[String]) -> Option<[Vec3; 2]> {
        store()
            .peek(|s| {
                let mut all: Option<[Vec3; 2]> = None;
                for ev in ids.iter().filter_map(|id| s.eval.get(id)).filter(|ev| ev.mesh.is_some()) {
                    let (lo, hi) = (Vec3::from(ev.min.map(|v| v as f32)), Vec3::from(ev.max.map(|v| v as f32)));
                    all = Some(all.map_or([lo, hi], |[a, b]| [a.min(lo), b.max(hi)]));
                }
                all
            })
            .flatten()
    }

    /// A camera that frames these objects, or everything when there are none.
    fn fit_target(&self, mut ids: Vec<String>) -> Option<Camera> {
        // What is left out of the view is not framed.
        store().unseen.with_untracked(|unseen| ids.retain(|id| !unseen.contains(id)));
        if ids.is_empty() {
            ids = self.drawn().into_iter().filter(|d| d.look != Look::Ghost).map(|d| d.id).collect();
        }
        let [lo, hi] = self.bounds(&ids)?;
        let mut to = self.heading();
        to.fit(lo, hi, self.vp);
        // Room around it for the gizmo and the toolbars; a small part does not fill the view.
        to.distance = (to.distance * 1.5).max(90.0);
        Some(to)
    }

    /// Frames the selection, or else everything.
    pub fn fit(&mut self) {
        // In the layer preview, the plate.
        let plate = self.plate.filter(|_| previewing()).map(|[lo, hi]| {
            let mut to = self.heading();
            to.fit(lo, hi, self.vp);
            to.distance = (to.distance * 1.4).max(90.0);
            to
        });
        let to = plate.or_else(|| self.fit_target(store().sel.get_untracked())).unwrap_or_default();
        self.fly(to);
    }

    /// Frames these objects, or everything that is drawn when there are none.
    pub fn fit_to(&mut self, ids: Vec<String>) {
        if let Some(to) = self.fit_target(ids) {
            self.fly(to);
        }
    }

    /// Entering the layer preview frames the plate; leaving returns to where the model was looked at from.
    pub fn preview(&mut self, on: bool) {
        if on {
            self.before = Some(self.heading());
            self.fit();
        } else if let Some(to) = self.before.take() {
            self.fly(to);
        }
    }

    /// Puts a sliced plate's lines on the GPU for the layer preview, in place of the one before; `None` frees them.
    pub fn set_plate(&mut self, paths: Option<&Toolpaths>) {
        self.plate = paths.and_then(|p| {
            let top = p.layers.last()?.z;
            let (lo, hi) = p.lines.iter().flat_map(|l| [l.from, l.to]).fold((glam::Vec2::INFINITY, glam::Vec2::NEG_INFINITY), |(lo, hi), p| (lo.min(p.into()), hi.max(p.into())));
            lo.is_finite().then(|| [lo.extend(0.0), hi.extend(top)])
        });
        if paths.is_none() {
            self.before = None;
        }
        if let Some(r) = &mut self.renderer {
            r.set_toolpaths(paths);
        }
        self.invalidate();
    }

    /// Looks closely at a place.
    pub fn zoom_to(&mut self, at: Vec3, size: f32) {
        let mut to = self.heading();
        to.target = at;
        to.distance = (size * 3.0).clamp(30.0, 400.0);
        self.fly(to);
    }

    /// Another project: forget what belonged to the last.
    pub fn reset(&mut self) {
        self.fitted = false;
        self.anim = None;
        self.preview.clear();
        self.preview_rev = None;
        self.hold = None;
        self.last = None;
        self.sketch = None;
        self.drag = Drag::None;
        self.flashes.clear();
        self.sim_leave();
        self.place_stale();
        let s = store();
        s.hud.set(None);
        s.sketch.set(None);
    }

    pub fn flash(&mut self, ids: &[String]) {
        let start = now();
        for id in ids {
            self.flashes.insert(id.clone(), start);
        }
        self.invalidate();
    }

    /// What a step of the agent's brought: `new` objects grow into their place with its glow, each as soon as its mesh is there; `changed` ones glow.
    pub fn arrive(&mut self, new: Vec<String>, changed: &[String]) {
        self.flash(changed);
        // Asked for less motion, they are just there.
        if place::calm() {
            return self.flash(&new);
        }
        let start = now();
        for id in new {
            let there = self.shown.contains_key(&id);
            if there {
                self.flashes.insert(id.clone(), start);
            }
            self.arriving.insert(id, there.then_some(start));
        }
    }

    /// The agent's steps are over: nothing waits to come in any more.
    pub fn arrived(&mut self) {
        self.arriving.retain(|_, start| start.is_some());
    }

    /// Whether every mesh of the state that is shown is there.
    pub fn ready(&self) -> bool {
        self.loading.is_empty()
    }

    /// Whether the pointer holds something of the model.
    pub fn holding(&self) -> bool {
        matches!(self.drag, Drag::Xform(_) | Drag::Sketch | Drag::Pull(_))
    }

    /// Goes to where something will be, once and smoothly: unless all of it is in view already, or the view is the user's just now.
    pub fn look_toward(&mut self, [lo, hi]: [Vec3; 2]) {
        if now() - self.steered < HANDS_OFF || !matches!(self.drag, Drag::None) || self.place.staged.is_some() || previewing() {
            return;
        }
        let to = self.heading();
        let seen = (0..8).all(|i| {
            let corner = Vec3::new(if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z });
            to.project(corner, self.vp).is_some_and(|p| p.cmpge(Vec2::ZERO).all() && p.cmple(self.vp.size).all())
        });
        if !seen {
            let mut to = to;
            to.fit(lo, hi, self.vp);
            to.distance = (to.distance * 1.5).max(90.0);
            self.fly(to);
        }
    }

    /// A request failed or ended: nothing is being waited for any more.
    pub fn settle(&mut self) {
        self.preview.clear();
        self.preview_rev = None;
        self.hold = None;
        // The readout of a drag that did not go through has nothing left to correct.
        if !matches!(self.drag, Drag::Xform(_)) && self.last.take().is_some() {
            store().hud.set(None);
        }
        self.invalidate();
    }

    /// Takes in a new state: fetches meshes it does not have, and lets go of previews the server has caught up with.
    pub fn sync(&mut self) {
        let s = store();
        let mut wanted = vec![];
        let preview_rev = self.preview_rev;
        let start = now();
        s.peek(|st: &State| {
            let caught_up = preview_rev.is_some_and(|rev| st.rev > rev);
            for (id, ev) in &st.eval {
                match &ev.mesh {
                    Some(hash) if self.meshes.contains_key(hash) => {
                        self.shown.insert(id.clone(), (hash.clone(), mat(&ev.matrix)));
                        // What the agent added comes in now that it can be seen.
                        if let Some(began @ None) = self.arriving.get_mut(id) {
                            *began = Some(start);
                            self.flashes.insert(id.clone(), start);
                        }
                        if caught_up {
                            self.preview.remove(id);
                        }
                    }
                    Some(hash) => {
                        if self.loading.insert(hash.clone()) {
                            wanted.push(hash.clone());
                        }
                    }
                    None => {
                        self.shown.remove(id);
                        self.preview.remove(id);
                    }
                }
            }
            self.shown.retain(|id, _| st.eval.contains_key(id));
            self.preview.retain(|id, _| st.eval.contains_key(id));
            self.arriving.retain(|id, _| st.eval.contains_key(id));
            let used: HashSet<&String> = self.shown.values().map(|(hash, _)| hash).collect();
            self.meshes.retain(|hash, _| used.contains(hash) || hash.starts_with("ghost:"));
            self.pickables.retain(|hash, _| used.contains(hash));
            if let Some(r) = &mut self.renderer {
                r.retain(|hash| used.contains(&hash.to_owned()) || hash.starts_with("ghost:") || hash.starts_with(sim::FIELD));
            }
        });
        if self.preview.is_empty() && self.preview_rev.is_some() && !matches!(self.drag, Drag::Xform(_)) {
            self.preview_rev = None;
            self.hold = None;
        }
        for hash in wanted {
            spawn_local(async move {
                let mesh = net::get_bytes(&format!("/api/mesh/{hash}")).await.ok().and_then(|bytes| MeshData::decode(&bytes));
                with(|e| {
                    e.loading.remove(&hash);
                    if let Some(mesh) = mesh {
                        if let Some(r) = &mut e.renderer {
                            r.upload(&hash, &mesh);
                        }
                        e.meshes.insert(hash, Rc::new(mesh));
                        e.sync();
                    }
                });
            });
        }
        if !self.fitted && self.loading.is_empty() && s.peek(|_| ()).is_some() {
            self.fitted = true;
            // An empty project shows its whole bed.
            self.camera = self.fit_target(vec![]).unwrap_or_else(|| {
                let bed = s.peek(|st| Vec3::from(st.doc.printer.bed.map(|v| v as f32))).unwrap_or(Vec3::splat(256.0)) / 2.0;
                let mut to = Camera { ortho: self.camera.ortho, ..Camera::default() };
                to.fit(Vec3::new(-bed.x, -bed.y, 0.0), Vec3::new(bed.x, bed.y, 0.0), self.vp);
                to
            });
        }
        self.probe_check();
        self.invalidate();
    }

    /// What is drawn, and so can be pointed at, measured to and framed.
    pub fn drawn(&self) -> Vec<Drawn> {
        // The layer preview shows the plate alone: nothing of the scene to draw or point at.
        if previewing() {
            return Vec::new();
        }
        let mut drawn = if sim::simulating() { self.sim_drawn() } else { self.scene_drawn() };
        // While only what prints is shown, the rest is not there at all.
        store().unseen.with_untracked(|unseen| {
            if !unseen.is_empty() {
                drawn.retain(|d| !unseen.contains(&d.id));
            }
        });
        drawn
    }

    /// The scene as modelled, in outline order: the members of the group being worked in, and the rest as ghosts around them.
    fn scene_drawn(&self) -> Vec<Drawn> {
        let s = store();
        let scope = s.scope.get_untracked();
        let inside = scope.last();
        let outer = &scope[..scope.len().saturating_sub(1)];
        let sketched = self.sketch.as_ref().and_then(|k| k.node.as_ref());
        s.peek(|st| {
            let mut out = Vec::new();
            for n in st.doc.nodes.iter().filter(|n| !n.hidden) {
                let member = n.parent.as_ref() == inside;
                let around = !member && inside.is_some() && !scope.contains(&n.id) && n.parent.as_ref().is_none_or(|p| outer.contains(p));
                let Some((mesh, matrix)) = self.shown.get(&n.id).filter(|_| member || around) else { continue };
                let ghost = around || sketched == Some(&n.id);
                out.push(Drawn {
                    id: n.id.clone(),
                    mesh: mesh.clone(),
                    matrix: self.preview.get(&n.id).copied().unwrap_or(*matrix),
                    color: rgb(&n.color),
                    look: if ghost {
                        Look::Ghost
                    } else if n.hole {
                        Look::Hole
                    } else {
                        Look::Solid
                    },
                    live: member && !ghost && !n.locked,
                    lit: false,
                });
            }
            out
        })
        .unwrap_or_default()
    }

    /// The nearest object under a screen position.
    pub fn pick(&mut self, at: Vec2) -> Option<(Drawn, Hit)> {
        self.pick_of(at, |_| true)
    }

    /// The same among the objects whose id passes `of`.
    fn pick_of(&mut self, at: Vec2, of: impl Fn(&str) -> bool) -> Option<(Drawn, Hit)> {
        let ray = self.camera.ray(at, self.vp);
        let clip = self.clip();
        let mut best: Option<(Drawn, Hit)> = None;
        for d in self.drawn().into_iter().filter(|d| d.live && of(&d.id)) {
            let Some(mesh) = self.meshes.get(&d.mesh) else { continue };
            let pickable = self.pickables.entry(d.mesh.clone()).or_insert_with(|| Pickable::new(mesh));
            let Some(hit) = pickable.hit(&ray, d.matrix) else { continue };
            if clip.is_some_and(|(n, at)| n.dot(hit.point) > at) {
                continue;
            }
            if best.as_ref().is_none_or(|(_, b)| hit.distance < b.distance) {
                best = Some((d, hit));
            }
        }
        best
    }

    fn clip(&self) -> Option<(Vec3, f32)> {
        store().clip.get_untracked().map(|(axis, at)| (Vec3::AXES[axis], at))
    }

    /// Mesh and matrix of an object as shown now; none for one the view leaves out.
    pub fn shown(&self, id: &str) -> Option<(Rc<MeshData>, Mat4, String)> {
        if store().unseen.with_untracked(|unseen| unseen.contains(id)) {
            return None;
        }
        let (hash, matrix) = self.shown.get(id)?;
        Some((self.meshes.get(hash)?.clone(), self.preview.get(id).copied().unwrap_or(*matrix), hash.clone()))
    }

    /// The manipulator of the selection for the current tool.
    pub fn gizmo(&self) -> Option<Gizmo> {
        let s = store();
        let mode = match s.tool.get_untracked() {
            Tool::Move => GizmoMode::Move,
            Tool::Rotate => GizmoMode::Rotate,
            Tool::Size => GizmoMode::Size,
            _ => return None,
        };
        // Posed parts are only looked at: nothing moves them for good.
        if self.sketch.is_some() || previewing() || sim::simulating() {
            return None;
        }
        if let Some(hold) = &self.hold {
            return (hold.mode == mode).then(|| hold.clone());
        }
        let ids = s.sel.get_untracked();
        if ids.is_empty() || s.peek(|st| ids.iter().any(|id| st.doc.node(id).is_none_or(|n| n.locked || n.hidden))).unwrap_or(true) {
            return None;
        }
        // Nothing to take hold of floats where an object is not drawn.
        if s.unseen.with_untracked(|unseen| ids.iter().any(|id| unseen.contains(id))) {
            return None;
        }
        if mode == GizmoMode::Size {
            let [id] = &ids[..] else { return None };
            let (mesh, matrix, _) = self.shown(id)?;
            let [lo, hi] = mesh.bounds()?.map(Vec3::from);
            let (scale, rotation, origin) = matrix.to_scale_rotation_translation();
            return Some(Gizmo { mode, origin, rotation, min: lo * scale, max: hi * scale });
        }
        let [lo, hi] = self.bounds(&ids)?;
        let origin = (lo + hi) / 2.0;
        Some(Gizmo { mode, origin, rotation: glam::Quat::IDENTITY, min: lo - origin, max: hi - origin })
    }

    fn draw(&mut self, now: f64) {
        let Some(mut renderer) = self.renderer.take() else { return };
        let s = store();
        let simulating = sim::simulating();
        let mut drawn = self.drawn();
        if simulating {
            self.sim_upload(&mut renderer, now, self.place.staged.is_some());
            drawn.retain(|d| !self.sim_replaced(&d.id));
        }
        // What the agent just added grows into its place, round its own middle.
        for d in drawn.iter_mut().filter(|_| !self.arriving.is_empty()) {
            if let Some(Some(start)) = self.arriving.get(&d.id)
                && let Some([lo, hi]) = self.bounds(std::slice::from_ref(&d.id))
            {
                let size = SMALL + (1.0 - SMALL) * ease(((now - start) / ARRIVE).clamp(0.0, 1.0) as f32);
                let middle = (lo + hi) / 2.0;
                d.matrix = Mat4::from_translation(middle) * Mat4::from_scale(Vec3::splat(size)) * Mat4::from_translation(-middle) * d.matrix;
            }
        }
        let sel = s.sel.get_untracked();
        let hover = s.hover.get_untracked();
        let mut overlay = Overlay::default();
        renderer.show_layers(if previewing() { s.layer.get_untracked() } else { 0 });
        if let Some(g) = self.gizmo() {
            let dragging = matches!(self.drag, Drag::Xform(_));
            g.draw(&self.camera, self.vp, self.hot, dragging, &mut overlay);
        }
        self.probe_draw(&mut overlay);
        if let Some(k) = &self.sketch {
            k.draw(self, &mut overlay);
        }
        if simulating {
            self.sim_draw(&mut overlay);
        }
        let flash = |id: &str| self.flashes.get(id).map_or(0.0, |start| (1.0 - (now - start) / 1500.0).clamp(0.0, 1.0) as f32);
        // What the agent changed inside a group shows on the group.
        let flashes: Vec<f32> = s
            .peek(|st| drawn.iter().map(|d| self.flashes.keys().filter(|id| st.doc.is_within(id, &d.id)).map(|id| flash(id)).fold(0.0, f32::max)).collect())
            .unwrap_or_default();
        // A selected assembly shows on the pieces it is taken apart into.
        let apart: Vec<bool> = if simulating { s.peek(|st| drawn.iter().map(|d| sel.iter().any(|id| st.doc.is_within(&d.id, id))).collect()).unwrap_or_default() } else { Vec::new() };
        let mut items: Vec<Item> = drawn
            .iter()
            .zip(&flashes)
            .enumerate()
            .map(|(i, (d, flash))| Item {
                mesh: &d.mesh,
                matrix: d.matrix,
                color: d.color,
                look: d.look,
                selected: sel.contains(&d.id) || apart.get(i).is_some_and(|on| *on),
                hovered: d.lit || (d.live && hover.as_ref() == Some(&d.id)),
                flash: *flash,
            })
            .collect();
        if let Some(key) = self.sim_field().filter(|_| simulating) {
            items.push(Item { mesh: key, matrix: Mat4::IDENTITY, color: [1.0; 3], look: Look::Solid, selected: false, hovered: false, flash: 0.0 });
        }
        if let Some((key, matrix)) = &self.ghost {
            if !renderer.has(key) {
                renderer.upload(key, &ghost::mesh(key));
            }
            items.push(Item { mesh: key, matrix: *matrix, color: [1.0, 0.416, 0.122], look: Look::Ghost, selected: false, hovered: false, flash: 0.0 });
        }
        let (bed, overhang) = s.peek(|st| (Vec3::from(st.doc.printer.bed.map(|v| v as f32)), st.doc.printer.overhang as f32)).unwrap_or((Vec3::splat(256.0), 45.0));
        let scene = Scene {
            camera: &self.camera,
            items: &items,
            bed,
            show_grid: s.grid.get_untracked(),
            shading: match s.shade.get_untracked() {
                Shade::Shaded => Shading::Shaded,
                Shade::Smooth => Shading::Smooth,
                Shade::Wire => Shading::Wireframe,
                Shade::Overhang => Shading::Overhang(overhang),
            },
            clip: self.clip(),
            overlay: &overlay,
            theme: Theme::default(),
            place: self.place.staged,
        };
        if let Err(e) = renderer.render(&scene, self.vp) {
            leptos::logging::error!("render: {e}");
        }
        self.renderer = Some(renderer);
    }

    /// Canvas position of a pointer event.
    pub fn at(&self, client_x: f64, client_y: f64) -> Vec2 {
        let rect = self.canvas.get_bounding_client_rect();
        Vec2::new((client_x - rect.left()) as f32, (client_y - rect.top()) as f32)
    }

    pub fn inside(&self, at: Vec2) -> bool {
        at.cmpge(Vec2::ZERO).all() && at.cmple(self.vp.size).all()
    }

    /// Where a pointer position lands on the bed.
    pub fn bed_point(&self, at: Vec2) -> Option<Vec3> {
        self.camera.ray(at, self.vp).plane(Vec3::ZERO, Vec3::Z)
    }
}
