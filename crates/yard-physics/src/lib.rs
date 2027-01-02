//! What happens to a scene when things move, are loaded, pushed or let go. Works on `yard_kernel::Piece`s, away from the project.

mod fall;
mod grid;
mod lighten;
mod load;
mod motion;
mod plastic;
mod shake;
mod tip;

use glam::{DMat4, DVec3};
use manifold3d::Manifold;
use yard_kernel::{Error, Piece, Result};
use yard_model::{Doc, Values};

pub use fall::fall;
pub use lighten::{Tried, lighten};
pub use load::load;
pub use motion::simulate;
pub use shake::shake;
pub use tip::tip;

macro_rules! bail {
    ($($t:tt)*) => { return Err(yard_kernel::Error(format!($($t)*))) };
}
pub(crate) use bail;

/// Newtons per kg.
pub(crate) const G: f64 = 9.81;

fn moved(solid: &Manifold, m: DMat4) -> Manifold {
    if m == DMat4::IDENTITY {
        return solid.clone();
    }
    let c = m.to_cols_array_2d();
    solid.transform(&std::array::from_fn(|i| c[i / 3][i % 3]))
}

/// What the motions at `values` put in front of a piece's own place.
fn pose(doc: &Doc, id: &str, values: &Values) -> DMat4 {
    doc.motion_of(id).map_or(DMat4::IDENTITY, |m| doc.carry(&m.id, values))
}

fn bounds(solid: &Manifold) -> Option<[DVec3; 2]> {
    let b = solid.bounding_box()?;
    Some([DVec3::from(b.min()), DVec3::from(b.max())])
}

/// The pieces that `ids` name, or that hold or are held by them; with no ids, every one that is not locked.
fn chosen(doc: &Doc, pieces: &[Piece], ids: &[String]) -> Result<Vec<usize>> {
    if let Some(id) = ids.iter().find(|id| doc.node(id).is_none()) {
        return Err(Error(format!("no object `{id}`")));
    }
    let picked = |p: &Piece| if ids.is_empty() { !p.locked } else { ids.iter().any(|id| doc.is_within(&p.id, id) || doc.is_within(id, &p.id)) };
    let out: Vec<usize> = (0..pieces.len()).filter(|i| picked(&pieces[*i])).collect();
    if out.is_empty() {
        bail!("nothing to test: no visible solid object{}", if ids.is_empty() { " that is not locked" } else { " is picked" });
    }
    Ok(out)
}
