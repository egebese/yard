//! How a thing swings once it is pushed and let go: the ways it swings by itself, from the equations of the load test and the weight of everything.
//! `STRENGTH.md` has the method and what it was checked against.

use std::f64::consts::{LN_10, TAU};

use faer::prelude::Solve;
use faer::{Col, Mat, Side};
use glam::{DMat3, DVec3};
use yard_kernel::{Piece, Result};
use yard_model::{Doc, LoadField, LoadRequest, Printing, ShakeRequest, ShakeResult, Swing};

use crate::load::{BOXES, Bent, FEWER, Model, SKETCH, Test, failed, surface};
use crate::plastic::grams;
use crate::{G, bail};

/// How much of its swing a print loses each time, as a share of what would stop it at once: measured on PLA, PETG and ABS bars (`STRENGTH.md`).
const LOSES: [f64; 2] = [0.025, 0.008];
/// Steps and typing, with their overtones, shake what is around them up to this many times a second.
const STEPS: f64 = 10.0;
/// Ways it swings that are told and shown.
const TOLD: usize = 3;

/// A thing that moves with the nodes around where it stands: how far each of them takes its centre along.
struct Rider {
    at: DVec3,
    /// An unknown's start, and what its three numbers do to the centre.
    takes: Vec<(usize, DMat3)>,
}

/// What `v × x` is, as a matrix on x.
fn crossed(v: DVec3) -> DMat3 {
    DMat3::from_cols(DVec3::new(0.0, v.z, -v.y), DVec3::new(-v.z, 0.0, v.x), DVec3::new(v.y, -v.x, 0.0))
}

impl Rider {
    /// Something whose centre is at `centre` and that stands on all within `wide / 2` of `at`.
    fn new(model: &Model, at: DVec3, wide: f64, centre: DVec3) -> Result<Rider> {
        let point = |n: usize| model.grid.point(model.nodes[n]);
        let mut under: Vec<usize> = (0..model.nodes.len()).filter(|n| point(*n).distance(at) <= wide / 2.0).collect();
        // Narrower than the boxes: the nearest of them.
        let nearest = (0..model.corners.len()).filter(|i| model.reached[*i]).min_by(|a, b| {
            let off = |i: usize| at.distance_squared(model.corners[i].iter().map(|n| point(*n)).sum::<DVec3>() / 8.0);
            off(*a).total_cmp(&off(*b))
        });
        let Some(nearest) = nearest else { return Err(failed()) };
        let [lo, hi] = [0, 7].map(|n| point(model.corners[nearest][n]));
        if under.is_empty() && at.distance(at.clamp(lo, hi)) > wide / 2.0 + 2.0 * model.step {
            bail!("nothing that is held is near `at`: put it on the surface of what is tested, pick what that stands on too, or hold another side");
        }
        for n in model.corners[nearest] {
            if !under.contains(&n) {
                under.push(n);
            }
        }
        let share = 1.0 / under.len() as f64;
        let middle = under.iter().map(|n| point(*n)).sum::<DVec3>() * share;
        // As they turn about their middle, so does it: the turn that fits them best.
        let spread = under.iter().map(|n| -(crossed(point(*n) - middle) * crossed(point(*n) - middle))).fold(DMat3::ZERO, |sum, m| sum + m) * share;
        let turned = crossed(middle - centre) * spread.inverse() * share;
        let takes = under.iter().filter_map(|n| Some((model.unknown[*n]?, DMat3::from_diagonal(DVec3::splat(share)) + turned * crossed(point(*n) - middle)))).collect();
        Ok(Rider { at: centre, takes })
    }

    /// How far its centre goes as the model moves so.
    fn goes(&self, moves: &Col<f64>) -> DVec3 {
        self.takes.iter().map(|(i, m)| *m * DVec3::new(moves[*i], moves[i + 1], moves[i + 2])).sum()
    }

    /// Adds what a force on its centre does to the model.
    fn push(&self, force: DVec3, to: &mut Col<f64>) {
        for (i, m) in &self.takes {
            let f = m.transpose() * force;
            (0..3).for_each(|k| to[i + k] += f[k]);
        }
    }
}

/// kg at each node, of the parts themselves.
fn weights(model: &Model, parts: &[&Piece], doc: &Doc, printing: &Printing) -> Vec<f64> {
    // What an object weighs is known better than its boxes do: they only say where.
    let full = |i: usize| {
        let cell = &model.grid.cells[i];
        cell.filled * model.stuffs[cell.piece].full(cell.skin as f64 / crate::grid::EIGHTHS as f64) * model.grid.size(cell.at).element_product()
    };
    let mut boxes = vec![0.0; parts.len()];
    (0..model.grid.cells.len()).for_each(|i| boxes[model.grid.cells[i].piece] += full(i));
    let kg: Vec<f64> = parts
        .iter()
        .map(|p| match p.bed.filter(|_| p.material.layers.is_some() && doc.node(&p.id).is_none_or(|n| n.weight.is_none())) {
            Some(bed) => grams(&p.solid, &p.material, bed, printing) / 1000.0,
            None => p.kg,
        })
        .collect();
    let mut out = vec![0.0; model.nodes.len()];
    for i in (0..model.grid.cells.len()).filter(|i| model.reached[*i]) {
        let piece = model.grid.cells[i].piece;
        model.corners[i].iter().for_each(|n| out[*n] += kg[piece] * full(i) / boxes[piece] / 8.0);
    }
    out
}

pub fn shake(doc: &Doc, pieces: &[Piece], req: &ShakeRequest, printing: &Printing) -> Result<(ShakeResult, Vec<LoadField>)> {
    if !(req.kg.is_finite() && req.kg >= 0.0 && req.foot.is_finite() && req.foot > 0.0 && req.push.is_finite() && req.push > 0.0) {
        bail!("the weight in kg must be 0 or more, the width of its foot and the push in newtons above 0");
    }
    if req.centre.is_some() && req.at.is_none() {
        bail!("`centre` is that of the thing that stands `at` a place: give both");
    }
    let like = LoadRequest { ids: req.ids.clone(), kg: 1.0, at: req.at, foot: req.foot, hold: req.hold.clone(), print: req.print.clone(), ..LoadRequest::default() };
    let test = Test::new(doc, pieces, &like)?;
    let made = test.made(printing);
    let down = DVec3::NEG_Z;

    let set = |model: &Model| -> Result<(Vec<f64>, Option<Rider>)> {
        let mut weights = weights(model, &test.parts, doc, printing);
        let rider = req.at.map(|at| Rider::new(model, at.into(), req.foot, req.centre.unwrap_or(at).into())).transpose()?;
        if rider.is_none() && req.kg > 0.0 {
            if let Some(loose) = model.open.iter().find(|i| !model.reached[**i]) {
                let name = doc.node(&test.parts[model.grid.cells[*loose].piece].id).map_or("a part", |n| &n.name);
                bail!("the weight rests on {name}, which nothing holds: pick what it stands on too, or hold another side");
            }
            // Books along a shelf: each place carries its own.
            let size = |i: usize| model.grid.size(model.grid.cells[i].at);
            let whole: f64 = model.open.iter().map(|i| size(*i).x * size(*i).y).sum();
            for i in &model.open {
                model.corners[*i][4..].iter().for_each(|n| weights[*n] += req.kg * size(*i).x * size(*i).y / whole / 4.0);
            }
        }
        Ok((weights, rider))
    };
    let weigh = |model: &Model, weights: &[f64], rider: &Option<Rider>| {
        let mut force = Col::<f64>::zeros(model.unknown.iter().flatten().count() * 3);
        for (kg, at) in weights.iter().zip(&model.unknown) {
            if let Some(at) = at {
                force[at + 2] -= kg * G;
            }
        }
        if let Some(rider) = rider {
            rider.push(down * (req.kg * G), &mut force);
        }
        force
    };
    let rest = |boxes: f64, like: Option<&Bent>| {
        let model = test.model(&made, boxes)?;
        let (weights, rider) = set(&model)?;
        let rests = model.settle(&weigh(&model, &weights, &rider), like)?;
        Ok::<_, yard_kernel::Error>((model, weights, rider, rests))
    };
    // What its weight presses against the wall stays there while it swings a little. Rough boxes tell in a moment about where.
    let mut like = None;
    for boxes in [SKETCH, FEWER].into_iter().filter(|_| test.may_lean()) {
        like = rest(boxes, like.as_ref()).ok().map(|r| r.3).or(like);
    }
    let (model, weights, rider, rests) = rest(BOXES, like.as_ref())?;
    let Some(solver) = rests.solver else { return Err(failed()) };

    // Newtons, mm and seconds go with tonnes.
    let heavy = |moves: &Col<f64>| {
        let mut out = Col::<f64>::zeros(moves.nrows());
        for (kg, at) in weights.iter().zip(&model.unknown) {
            if let Some(at) = at {
                (0..3).for_each(|k| out[at + k] = kg / 1000.0 * moves[at + k]);
            }
        }
        if let Some(rider) = rider.as_ref().filter(|_| req.kg > 0.0) {
            rider.push(rider.goes(moves) * (req.kg / 1000.0), &mut out);
        }
        out
    };
    let found = model.lanczos(&solver.factor, heavy, 40)?;
    let size = found.diagonal.len();
    let small = Mat::from_fn(size, size, |i, j| match i.abs_diff(j) {
        0 => found.diagonal[i],
        1 => found.beside[i.min(j)],
        _ => 0.0,
    });
    let eigen = small.self_adjoint_eigen(Side::Lower).map_err(|_| failed())?;
    // Slowest first, each way of swinging as long as its stiffness makes it: 1 N·mm of work.
    let mut swings: Vec<(f64, Col<f64>)> = Vec::new();
    for n in (0..size).rev().take(TOLD) {
        let slow = eigen.S()[n];
        if slow <= 1e-14 {
            break;
        }
        let mut moves = Col::<f64>::zeros(model.unknown.iter().flatten().count() * 3);
        found.moves.iter().enumerate().for_each(|(i, m)| moves += faer::Scale(eigen.U()[(i, n)]) * m);
        swings.push((1.0 / (slow.sqrt() * TAU), moves));
    }
    let Some((_, first)) = swings.first() else { bail!("nothing here can swing: everything is held still") };

    // Pushed where the thing is that it carries; without one, where it swings furthest.
    let hand = match rider {
        Some(rider) => rider,
        None => {
            let shift = model.shift(first)?;
            let far = (0..shift.len()).max_by(|a, b| shift[*a].length_squared().total_cmp(&shift[*b].length_squared())).unwrap_or(0);
            let at = model.grid.point(model.nodes[far]);
            Rider::new(&model, at, req.foot, at)?
        }
    };
    // How far 1 N moves it, each way: it is pushed the way it gives most.
    let gives = DMat3::from_cols_array(&{
        let mut all = [0.0; 9];
        for (k, axis) in DVec3::AXES.into_iter().enumerate() {
            let mut force = Col::<f64>::zeros(first.nrows());
            hand.push(axis, &mut force);
            all[k * 3..k * 3 + 3].copy_from_slice(&hand.goes(&solver.factor.solve(&force)).to_array());
        }
        all
    });
    let ways = Mat::from_fn(3, 3, |i, j| gives.col(j)[i]);
    let ways = ways.self_adjoint_eigen(Side::Lower).map_err(|_| failed())?;
    let (sway, mut toward) = (ways.S()[2] * req.push, DVec3::from_array(std::array::from_fn(|i| ways.U()[(i, 2)])));
    if toward[crate::load::axis_of(toward)] < 0.0 {
        toward = -toward;
    }
    if !(sway.is_finite() && sway > 0.0) {
        return Err(failed());
    }

    let still = |hz: f64| LOSES.map(|loses| LN_10 / (TAU * hz * loses)).map(|s| (s * 100.0).round() / 100.0);
    let order: Vec<usize> = (0..test.parts.len()).collect();
    let mut told = Vec::new();
    let mut fields = Vec::new();
    for (hz, moves) in &swings {
        let goes = hand.goes(moves);
        let shift = model.shift(moves)?;
        let far = shift.iter().map(|s| s.length()).fold(0.0, f64::max);
        if far <= 0.0 {
            return Err(failed());
        }
        // Shown a millimetre far at most; how far it is in truth is only known for the push.
        let shown: Vec<DVec3> = shift.iter().map(|s| *s / far).collect();
        fields.push(surface(&test.parts, &order, &model, &shown, |n, _| Some([shown[n].length(), 0.0]), 15_000.0));
        let most = shift.iter().copied().max_by(|a, b| a.length_squared().total_cmp(&b.length_squared())).unwrap_or_default();
        told.push(Swing { id: String::new(), hz: *hz, way: most.normalize_or_zero().into(), share: goes.dot(toward).powi(2) * req.push / sway, still: still(*hz) });
    }
    let main = (0..told.len()).max_by(|a, b| told[*a].share.total_cmp(&told[*b].share)).unwrap_or(0);

    let mut notes = Vec::new();
    if told[0].hz < STEPS {
        notes.push(format!("It swings slower than {STEPS} times a second: footsteps and typing nearby can set it going and keep it going. Shorter, thicker or braced across the way it swings, or less weight further in, makes it quicker."));
    }
    if made.materials.iter().any(|m| m.layers.is_none()) {
        notes.push("How soon it is still was measured on printed bars: wood takes about as long, metal and glass longer.".into());
    }
    if made.materials.iter().any(|m| m.id == "tpu") {
        notes.push("TPU is softer the slower it moves and stills far sooner: take its numbers as a first guess.".into());
    }
    let layered = test.parts.iter().any(|p| p.material.layers.is_some() && p.bed.is_some());
    let result = ShakeResult {
        rev: 0,
        kg: req.kg,
        own: weights.iter().sum::<f64>() - if req.at.is_none() { req.kg } else { 0.0 },
        hz: told[main].hz,
        push: req.push,
        sway,
        toward: toward.into(),
        at: hand.at.into(),
        still: told[main].still,
        swings: told,
        parts: test.parts.iter().map(|p| p.id.clone()).collect(),
        printing: layered.then_some(*printing),
        notes,
    };
    Ok((result, fields))
}
