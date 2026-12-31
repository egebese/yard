//! Pictures of the scene for the agent, drawn by the editor's own renderer.

use std::collections::BTreeSet;
use std::sync::MutexGuard;

use anyhow::{Result, anyhow, bail};
use glam::{Mat4, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use yard_model::{Axis, Node, NodeEval, Values, View};
use yard_render::{Camera, Item, Look, Overlay, Place, Renderer, Scene, Shading, Staged, Theme, Viewport};

use crate::project::Project;

/// The query of `GET /api/render.png`.
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct RenderOptions {
    /// Camera direction: iso (default), front, back, left, right, top or bottom.
    #[schemars(with = "String")]
    pub view: View,
    /// Width in pixels (64 to 4096).
    #[schemars(range(min = 64, max = 4096))]
    pub w: u32,
    /// Height in pixels (64 to 4096).
    #[schemars(range(min = 64, max = 4096))]
    pub h: u32,
    /// Comma-separated objects to show and frame; empty shows every visible one.
    pub ids: String,
    /// Colours what overhangs.
    pub overhang: bool,
    /// `x:12.5` hides everything beyond x = 12.5.
    pub clip: String,
    /// `pull:120,swing:30` shows the motions there.
    pub pose: String,
    /// Shows the design standing in a place at true size, lit as it would be there: desk, wall (its back, the +y side, against it), warehouse, or auto (desk up to about 600 mm, else warehouse). Not with clip or overhang.
    pub place: String,
    /// In the warehouse, a figure of 1.75 m beside the design (default true).
    pub person: bool,
}

impl Default for RenderOptions {
    fn default() -> Self {
        RenderOptions { view: View::Iso, w: 1200, h: 900, ids: String::new(), overhang: false, clip: String::new(), pose: String::new(), place: String::new(), person: true }
    }
}

pub fn png(renderer: &mut Option<Renderer>, project: MutexGuard<'_, Project>, o: &RenderOptions) -> Result<Vec<u8>> {
    if !(64..=4096).contains(&o.w) || !(64..=4096).contains(&o.h) {
        bail!("pictures are 64 to 4096 pixels wide and high");
    }
    let ids: Vec<&str> = o.ids.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    let state = project.state(false);
    if let Some(id) = ids.iter().find(|id| state.doc.node(id).is_none()) {
        bail!("no object `{id}`");
    }
    let pose = o.pose.split(',').filter(|s| !s.trim().is_empty());
    let pose = pose.map(|s| s.split_once(':').and_then(|(id, v)| Some((id.trim().to_owned(), v.trim().parse().ok()?))).ok_or_else(|| anyhow!("a pose is motions and values, like pull:120"))).collect::<Result<Values>>()?;
    if let Some(id) = pose.keys().find(|id| state.doc.motion(id).is_none()) {
        bail!("no motion `{id}`");
    }
    // `None` shows the bed; `Some(None)` leaves the place to the design's size.
    let place = match o.place.as_str() {
        "" => None,
        "auto" => Some(None),
        name => Some(Some(Place::parse(name).ok_or_else(|| anyhow!("a place is desk, wall, warehouse or auto"))?)),
    };
    if place.is_some() && (o.overhang || !o.clip.is_empty()) {
        bail!("a place shows the design whole: leave out clip and overhang");
    }
    let nodes: Vec<&Node> = match (ids.is_empty(), pose.is_empty()) {
        (false, _) => state.doc.nodes.iter().filter(|n| ids.contains(&n.id.as_str())).collect(),
        (true, true) => state.doc.children(None).filter(|n| !n.hidden).collect(),
        (true, false) => state.doc.pieces(|_| false),
    };
    let shown: Vec<_> = nodes.into_iter().filter_map(|n| Some((n, state.eval.get(&n.id)?))).filter(|(_, e)| e.mesh.is_some()).collect();
    let moved = |id: &str| state.doc.motion_of(id).map_or(Mat4::IDENTITY, |m| state.doc.carry(&m.id, &pose).as_mat4());
    let keep: BTreeSet<&str> = shown.iter().filter_map(|(_, e)| e.mesh.as_deref()).collect();
    let mut uploads = Vec::new();
    for &key in &keep {
        if !renderer.as_ref().is_some_and(|r| r.has(key)) {
            uploads.push((key, project.mesh(key).ok_or_else(|| anyhow!("mesh {key} is gone"))?));
        }
    }
    // Keep the meshes alive, not the project lock, while waiting on the GPU.
    drop(project);
    let r = match renderer {
        Some(r) => r,
        None => renderer.insert(pollster::block_on(Renderer::headless())?),
    };
    r.retain(|k| keep.contains(k));
    for (key, mesh) in uploads {
        r.upload(key, &mesh);
    }
    let items: Vec<Item> = shown
        .iter()
        .map(|(n, e)| Item { mesh: e.mesh.as_deref().unwrap_or_default(), matrix: moved(&n.id) * Mat4::from_cols_array(&e.matrix), color: rgb(&n.color), look: if n.hole { Look::Hole } else { Look::Solid }, selected: false, hovered: false, flash: 0.0 })
        .collect();
    let vp = Viewport { size: Vec2::new(o.w as f32, o.h as f32), dpr: 1.0 };
    let (lo, hi) = extent(shown.iter().map(|(_, e)| *e));
    let staged = place.map(|p| Staged { place: p.unwrap_or_else(|| Place::for_size(lo, hi)), person: o.person, anchor: [lo, hi] });
    let camera = match &staged {
        // The place frames the design itself; another view turns that camera as far as the walls allow.
        Some(staged) => {
            let mut camera = staged.camera(vp);
            if o.view != View::Iso {
                camera.look(o.view);
                staged.confine(&mut camera);
            }
            camera
        }
        None => {
            let mut camera = Camera { ortho: o.view != View::Iso, ..Default::default() };
            camera.look(o.view);
            camera.fit(lo, hi, vp);
            camera
        }
    };
    let clip = match o.clip.split_once(':') {
        None if o.clip.is_empty() => None,
        Some((axis, at)) => {
            let axis: Axis = serde_json::from_value(axis.into()).map_err(|_| anyhow!("clip is an axis and a position, like z:10"))?;
            Some((axis.vec().as_vec3(), at.parse()?))
        }
        None => bail!("clip is an axis and a position, like z:10"),
    };
    let shading = if o.overhang { Shading::Overhang(state.doc.printer.overhang as f32) } else { Shading::Shaded };
    let bed = Vec3::from(state.doc.printer.bed.map(|v| v as f32));
    let scene = Scene { camera: &camera, items: &items, bed, show_grid: true, shading, clip, overlay: &Overlay::default(), theme: Theme::default(), place: staged };
    let pixels = r.image(&scene, vp)?;
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, o.w, o.h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&pixels)?;
    Ok(out)
}

fn extent<'a>(evals: impl Iterator<Item = &'a NodeEval>) -> (Vec3, Vec3) {
    let v = |p: [f64; 3]| Vec3::from(p.map(|v| v as f32));
    let (lo, hi) = evals.fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), e| (lo.min(v(e.min)), hi.max(v(e.max))));
    if lo.is_finite() { (lo, hi) } else { (Vec3::new(-50.0, -50.0, 0.0), Vec3::new(50.0, 50.0, 50.0)) }
}

fn rgb(hex: &str) -> [f32; 3] {
    let c = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0xc9ccd1);
    [16, 8, 0].map(|s| ((c >> s) & 255) as f32 / 255.0)
}
