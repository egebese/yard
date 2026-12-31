//! Draws a Yard scene with wgpu: on a canvas in the browser editor, and headless for the pictures the agent looks at.
//!
//! This file is the contract between the renderer and the editor. All coordinates are millimetres with Z up;
//! screen positions are CSS pixels from the top left of the canvas.

mod camera;
mod gizmo;
mod pick;
mod place;
mod renderer;
mod sets;

pub use camera::{Camera, Ray};
pub use gizmo::{Drag, Gizmo, GizmoMode, Handle};
pub use pick::{Hit, Pickable, edge_near};
pub use place::{Place, Staged};
pub use renderer::{RAMP, Renderer, feature_color, ramp};

use glam::{Mat4, Vec2, Vec3};

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct Error(pub String);

/// One frame.
pub struct Scene<'a> {
    pub camera: &'a Camera,
    pub items: &'a [Item<'a>],
    /// The print volume: a plate from (-x/2, -y/2) to (x/2, y/2) with a millimetre grid (10 mm lines stronger), and its height as faint corner posts.
    pub bed: Vec3,
    pub show_grid: bool,
    pub shading: Shading,
    /// Hides everything on the positive side of this plane (`normal · p > d`) and caps nothing: insides show in a flat darker tone.
    pub clip: Option<(Vec3, f32)>,
    /// Lines, triangles and dots on top of the model: the gizmo, measurements, sketches being drawn.
    pub overlay: &'a Overlay,
    pub theme: Theme,
    /// Stands the solid items in a place, lit as they would be there, instead of on the bed:
    /// grid, print volume, outlines, clip and overlay are left out.
    pub place: Option<Staged>,
}

/// An uploaded mesh drawn once.
pub struct Item<'a> {
    /// Key given to `Renderer::upload`.
    pub mesh: &'a str,
    pub matrix: Mat4,
    pub color: [f32; 3],
    pub look: Look,
    /// An outline in the accent colour that stays visible through other objects.
    pub selected: bool,
    pub hovered: bool,
    /// 0..1: a glow in the agent colour, for what the agent just changed.
    pub flash: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Solid,
    /// Diagonally striped and translucent.
    Hole,
    /// Translucent: what a drag will become, or a group's surroundings while editing inside it.
    Ghost,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Shading {
    /// Lit, with soft contact shadow on the bed and dark feature edges.
    #[default]
    Shaded,
    /// Lit without feature edges; vertex colours of imported models show.
    Smooth,
    /// Feature edges and triangles only.
    Wireframe,
    /// Faces steeper than this many degrees from vertical, and not on the bed, in the warning colour.
    Overhang(f32),
}

#[derive(Clone, Debug, Default)]
pub struct Overlay {
    pub lines: Vec<Line>,
    pub triangles: Vec<([Vec3; 3], [f32; 4])>,
    /// Centre, radius in pixels, colour.
    pub dots: Vec<(Vec3, f32, [f32; 4])>,
}

#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub a: Vec3,
    pub b: Vec3,
    pub color: [f32; 4],
    /// Pixels.
    pub width: f32,
    /// Drawn over the model instead of hidden by it.
    pub on_top: bool,
}

/// Colours as linear-light-agnostic sRGB 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub background_top: [f32; 3],
    pub background_bottom: [f32; 3],
    pub plate: [f32; 3],
    pub grid: [f32; 3],
    pub edge: [f32; 3],
    pub accent: [f32; 3],
    pub agent: [f32; 3],
    pub warning: [f32; 3],
}

impl Default for Theme {
    /// Thingyard's neutral dark stage and orange.
    fn default() -> Self {
        Theme {
            background_top: [0.165, 0.165, 0.165],
            background_bottom: [0.075, 0.075, 0.075],
            plate: [0.13, 0.13, 0.13],
            grid: [0.30, 0.30, 0.30],
            edge: [0.04, 0.04, 0.04],
            accent: [1.0, 0.416, 0.122],
            agent: [0.40, 0.62, 1.0],
            warning: [0.95, 0.33, 0.35],
        }
    }
}

/// Canvas size in CSS pixels, and device pixels per CSS pixel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub size: Vec2,
    pub dpr: f32,
}
