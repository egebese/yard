//! Meshes as the server sends them and the renderer draws them.

use bytemuck::{Pod, cast_slice, pod_collect_to_vec};

const MAGIC: u32 = u32::from_le_bytes(*b"YRD1");

/// A tessellated object in its own space.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshData {
    pub positions: Vec<[f32; 3]>,
    /// One per position; vertices are split where the surface has a crease.
    pub normals: Vec<[f32; 3]>,
    /// Vertex colours (sRGB) of an imported model; empty when it has none.
    pub colors: Vec<[u8; 4]>,
    pub triangles: Vec<[u32; 3]>,
    /// One per triangle: triangles with the same number are the same CAD face.
    pub faces: Vec<u32>,
    /// Line segments of the feature edges, as pairs of points.
    pub edges: Vec<[[f32; 3]; 2]>,
    /// One per segment: segments with the same number are the same CAD edge.
    pub edge_ids: Vec<u32>,
}

impl MeshData {
    pub fn encode(&self) -> Vec<u8> {
        let head = [MAGIC, self.positions.len() as u32, self.colors.len() as u32, self.triangles.len() as u32, self.edges.len() as u32];
        let mut out = Vec::with_capacity(20 + self.positions.len() * 28 + self.triangles.len() * 16 + self.edges.len() * 28);
        out.extend_from_slice(cast_slice(&head));
        out.extend_from_slice(cast_slice(&self.positions));
        out.extend_from_slice(cast_slice(&self.normals));
        out.extend_from_slice(cast_slice(&self.colors));
        out.extend_from_slice(cast_slice(&self.triangles));
        out.extend_from_slice(cast_slice(&self.faces));
        out.extend_from_slice(cast_slice(&self.edges));
        out.extend_from_slice(cast_slice(&self.edge_ids));
        out
    }

    /// `None` when `bytes` is not a complete mesh.
    pub fn decode(bytes: &[u8]) -> Option<MeshData> {
        fn take<T: Pod>(rest: &mut &[u8], n: u32) -> Option<Vec<T>> {
            let len = (n as usize).checked_mul(size_of::<T>())?;
            let (head, tail) = rest.split_at_checked(len)?;
            *rest = tail;
            Some(pod_collect_to_vec(head))
        }
        let mut rest = bytes;
        let head: Vec<u32> = take(&mut rest, 5)?;
        let [MAGIC, vertices, colors, triangles, edges] = head[..] else { return None };
        Some(MeshData {
            positions: take(&mut rest, vertices)?,
            normals: take(&mut rest, vertices)?,
            colors: take(&mut rest, colors)?,
            triangles: take(&mut rest, triangles)?,
            faces: take(&mut rest, triangles)?,
            edges: take(&mut rest, edges)?,
            edge_ids: take(&mut rest, edges)?,
        })
    }

    pub fn bounds(&self) -> Option<[[f32; 3]; 2]> {
        let first = *self.positions.first()?;
        Some(self.positions.iter().fold([first, first], |[lo, hi], p| [std::array::from_fn(|i| lo[i].min(p[i])), std::array::from_fn(|i| hi[i].max(p[i]))]))
    }
}
