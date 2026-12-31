//! The Scene view: the design standing in a place. While it is on it has the view's camera, so every way of moving the view
//! works there as well, and the 3D view gets its own back as it was.

use std::cell::Cell;

use glam::Vec3;
use leptos::prelude::*;
use wasm_bindgen::{JsCast, prelude::Closure};
use web_sys::PointerEvent;
use yard_render::{Camera, Look, Place, Staged};

use super::{Drag, Engine};

/// What the Scene view's bar shows and sets.
#[derive(Clone, Copy)]
pub struct Controls {
    /// The place asked for; none leaves it to the design's size.
    pub chosen: RwSignal<Option<Place>>,
    /// The place that is shown.
    pub shown: RwSignal<Place>,
    pub person: RwSignal<bool>,
    /// The view turns slowly about the design.
    pub turning: RwSignal<bool>,
}

thread_local! {
    static CONTROLS: Cell<Option<Controls>> = const { Cell::new(None) };
}

/// The bar's signals. They belong to whoever asks first, which is the view itself.
pub fn controls() -> Controls {
    CONTROLS.with(|c| {
        c.get().unwrap_or_else(|| {
            let made = Controls { chosen: RwSignal::new(None), shown: RwSignal::new(Place::Desk), person: RwSignal::new(true), turning: RwSignal::new(false) };
            c.set(Some(made));
            made
        })
    })
}

/// The same for the engine, which must not be the first to ask.
fn bar() -> Option<Controls> {
    CONTROLS.with(Cell::get)
}

/// Whether the user has asked the system for less motion.
pub fn calm() -> bool {
    let window = window();
    let asked = |name: &str, of: &wasm_bindgen::JsValue| js_sys::Reflect::get(of, &name.into()).ok();
    asked("matchMedia", &window)
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
        .and_then(|f| f.call1(&window, &"(prefers-reduced-motion: reduce)".into()).ok())
        .and_then(|list| asked("matches", &list))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// The Scene view's part of the engine.
#[derive(Default)]
pub struct Staging {
    /// The design in its place while the Scene view is on.
    pub staged: Option<Staged>,
    /// The 3D view's camera, kept for when it comes back.
    before: Option<Camera>,
    /// Another project was opened: the place has to be set up again for it.
    stale: bool,
    /// How far away the view was asked to be. A wall may hold it nearer for a while, not for good.
    wanted: f32,
    /// How far away it was drawn.
    drawn: f32,
    /// When the turntable last moved, and which way it swings before a wall.
    turned: f64,
    swing: f32,
}

/// Degrees a second: once around in three quarters of a minute.
const TURN: f32 = 8.0;

impl Engine {
    /// Bounds of what the Scene view shows; an empty project gets room for something small.
    fn place_bounds(&self) -> [Vec3; 2] {
        let ids: Vec<String> = self.drawn().into_iter().filter(|d| d.look == Look::Solid).map(|d| d.id).collect();
        self.bounds(&ids).unwrap_or([Vec3::new(-40.0, -40.0, 0.0), Vec3::new(40.0, 40.0, 60.0)])
    }

    /// Turns the Scene view on or off, or changes its place or the figure.
    pub fn place_show(&mut self, on: bool) {
        let Some(c) = bar() else { return };
        if !on {
            if self.place.staged.take().is_some() {
                c.turning.set(false);
                self.anim = None;
                let before = self.place.before.take();
                if std::mem::take(&mut self.place.stale) {
                    // The camera kept is of the project before: the 3D view frames this one anew.
                    self.fitted = false;
                    self.sync();
                } else if let Some(before) = before {
                    self.camera = before;
                }
                self.invalidate();
            }
            return;
        }
        // Between two projects there is nothing to put anywhere yet: the next frame after the new one has arrived does it.
        if self.place.stale {
            return;
        }
        let bounds = self.place_bounds();
        let place = c.chosen.get_untracked().unwrap_or_else(|| Place::for_size(bounds[0], bounds[1]));
        let person = c.person.get_untracked();
        if self.place.staged.as_ref().is_some_and(|s| s.place == place) {
            // Only the figure came or went: the view stays.
            self.place.staged = Some(Staged { place, person, anchor: self.place.staged.map_or(bounds, |s| s.anchor) });
        } else {
            if self.place.staged.is_none() {
                self.place.before = Some(self.heading());
                self.drag = Drag::None;
            }
            let put = Staged { place, person, anchor: bounds };
            self.anim = None;
            self.camera = put.camera(self.vp);
            self.place.staged = Some(put);
            self.place.swing = 1.0;
        }
        if c.shown.get_untracked() != place {
            c.shown.set(place);
        }
        self.invalidate();
    }

    /// Sets the place around the design as it is now and goes back to the view it opens with.
    pub fn place_reset(&mut self) {
        if self.place.staged.is_none() {
            return;
        }
        self.place_touch();
        let bounds = self.place_bounds();
        let Some(staged) = &mut self.place.staged else { return };
        staged.anchor = bounds;
        let to = staged.camera(self.vp);
        self.fly(to);
    }

    /// Frames the design as it is now, in the place as it stands.
    pub fn place_frame(&mut self) {
        let Some(staged) = self.place.staged else { return };
        self.place_touch();
        let mut to = Staged { anchor: self.place_bounds(), ..staged }.camera(self.vp);
        staged.confine(&mut to);
        self.fly(to);
    }

    /// Another project: its design wants its own place and its own view of it.
    pub(super) fn place_stale(&mut self) {
        self.place.stale = self.place.staged.is_some();
        if let Some(c) = bar() {
            c.chosen.set(None);
        }
    }

    /// Before every frame: turns the turntable and keeps the eye inside the place. `true` while it turns.
    pub(super) fn place_tick(&mut self, now: f64) -> bool {
        if self.place.staged.is_none() {
            return false;
        }
        // The new project has arrived and the 3D view has framed it: that camera is the one to give back.
        if self.place.stale && self.fitted {
            self.place.stale = false;
            self.place.before = Some(self.camera.clone());
            self.place.staged = None;
            self.place_show(true);
        }
        let Some(staged) = self.place.staged else { return false };
        let turning = bar().is_some_and(|c| c.turning.get_untracked());
        if turning {
            let seconds = ((now - self.place.turned) / 1000.0).clamp(0.0, 0.05) as f32;
            if staged.place == Place::Wall {
                // Before a wall the view swings from side to side.
                let side = (self.camera.yaw + 180.0).rem_euclid(360.0) - 180.0;
                if side.abs() > 55.0 {
                    self.place.swing = -side.signum();
                }
            } else {
                self.place.swing = 1.0;
            }
            self.camera.yaw = (self.camera.yaw + self.place.swing * TURN * seconds).rem_euclid(360.0);
        }
        self.place.turned = now;
        // Something moved the view nearer or further: that is what is wanted now. Else a wall that held it near lets it back out.
        if self.camera.distance != self.place.drawn {
            self.place.wanted = self.camera.distance;
        } else {
            self.camera.distance = self.place.wanted;
        }
        staged.confine(&mut self.camera);
        self.place.drawn = self.camera.distance;
        turning
    }

    /// Starts or stops the turntable. Where less motion is asked for, each press turns the view an eighth instead.
    pub fn place_turn(&mut self) {
        let Some(c) = bar().filter(|_| self.place.staged.is_some()) else { return };
        if calm() {
            let mut to = self.heading();
            to.yaw = (to.yaw + 45.0).rem_euclid(360.0);
            self.anim = None;
            self.camera = to;
        } else {
            c.turning.update(|on| *on = !*on);
            self.place.turned = super::now();
        }
        self.invalidate();
    }

    /// A touch of the view stops the turntable.
    pub fn place_touch(&mut self) {
        if let Some(c) = bar().filter(|c| c.turning.get_untracked()) {
            c.turning.set(false);
        }
    }

    /// In the Scene view the pointer only moves the view: nothing is picked, dragged or lit.
    pub fn place_down(&mut self, ev: &PointerEvent) {
        self.place_touch();
        let at = self.at(ev.client_x() as f64, ev.client_y() as f64);
        let _ = self.canvas.set_pointer_capture(ev.pointer_id());
        self.anim = None;
        self.drag = if ev.button() == 0 && (self.space || ev.shift_key()) {
            self.reach(at);
            Drag::Pan { last: at }
        } else {
            Drag::Orbit { last: at }
        };
    }

    pub fn place_move(&mut self, ev: &PointerEvent) {
        if matches!(self.drag, Drag::Orbit { .. } | Drag::Pan { .. }) {
            self.pointer_move(ev);
        }
    }

    /// Draws what is seen at up to twice its pixels and hands the picture to `then` as a PNG. `false` when there is nothing to take one of.
    pub fn place_picture(&mut self, then: impl FnOnce(Option<web_sys::Blob>) + 'static) -> bool {
        let Some(limit) = self.renderer.as_ref().map(|r| r.largest()) else { return false };
        if self.place.staged.is_none() {
            return false;
        }
        let vp = self.vp;
        // Twice the screen's pixels, as far as the GPU and a sensible file go.
        let longest = (vp.size.max_element() * vp.dpr).max(1.0);
        self.vp.dpr = vp.dpr * (limit.min(6000) as f32 / longest).min(2.0);
        self.draw(super::now());
        self.vp = vp;
        // The canvas holds the frame until this task ends; the next frame is drawn at the screen's size again.
        let then = Closure::once_into_js(move |blob: wasm_bindgen::JsValue| then(blob.dyn_into().ok()));
        let taken = self.canvas.to_blob(then.unchecked_ref()).is_ok();
        self.invalidate();
        taken
    }
}
