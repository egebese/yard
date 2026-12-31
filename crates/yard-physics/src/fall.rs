//! Body coordinates are the world as modelled. A body pose is then exactly the transform needed for replay.

use std::collections::{HashMap, HashSet};
use std::f64::consts::{FRAC_PI_2, TAU};
use std::sync::Mutex;
use std::thread;

use glam::DMat4;
use rapier3d_f64::parry::{query, shape::TriMeshFlags, transformation::vhacd::VHACDParameters};
use rapier3d_f64::prelude::*;
use yard_kernel::{Error, Piece, Result};
use yard_model::{Doc, Ended, Env, FallRequest, FallResult, Fallen, Frames, MotionKind, Push};

use crate::motion::reach;
use crate::{G, bail, chosen, pose};

const MM: f64 = 0.001;
const RATE: usize = 60;
const STEPS: usize = 4;

fn metres(p: [f64; 3]) -> Vector {
    Vector::from(p) * MM
}

fn placement(m: DMat4) -> Pose {
    let (_, rotation, translation) = m.to_scale_rotation_translation();
    Pose::from_parts(metres(translation.to_array()), Rotation::from_array(rotation.to_array()))
}

struct Part {
    centre: Vector,
    pose: Pose,
    bounds: Aabb,
    shape: SharedShape,
    mass: Option<MassProperties>,
}

fn mesh(piece: &Piece, centre: Vector, tolerance: f64) -> (Vec<Vector>, Vec<[u32; 3]>) {
    let (points, stride, indices) = if tolerance == 0.0 {
        piece.solid.to_mesh_f64()
    } else {
        piece.solid.simplify(tolerance / MM).to_mesh_f64()
    };
    let vertices = points.chunks_exact(stride).map(|v| metres([v[0], v[1], v[2]]) - centre).collect();
    let faces = indices.as_chunks::<3>().0.iter().map(|t| t.map(|i| i as u32)).collect();
    (vertices, faces)
}

fn part(piece: &Piece, pose: Pose, dynamic: bool) -> Result<Part> {
    let invalid = || Error(format!("{} has no solid shape to test", piece.id));
    let [lo, hi] = crate::bounds(&piece.solid).ok_or_else(invalid)?.map(|v| metres(v.to_array()));
    let local = Aabb::new(lo, hi);
    let centre = local.center();
    let (mut points, mut faces) = mesh(piece, centre, 0.0);
    let bounds = Aabb::from_points(points.iter().map(|v| pose * (*v + centre)));
    if !bounds.mins.is_finite() || !bounds.maxs.is_finite() || faces.is_empty() {
        return Err(invalid());
    }
    if !dynamic {
        let shape = SharedShape::trimesh_with_flags(points, faces, TriMeshFlags::FIX_INTERNAL_EDGES).map_err(|_| invalid())?;
        return Ok(Part { centre, pose, bounds, shape, mass: None });
    }

    // Signed tetrahedra of the original, even when the collision geometry is much simpler.
    let mut mass = MassProperties::from_trimesh(1.0, &points, &faces);
    let volume = mass.mass();
    if !(volume > 0.0 && volume.is_finite() && piece.kg > 0.0 && piece.kg.is_finite()) {
        return Err(invalid());
    }
    mass.set_mass(piece.kg, true);
    let shape = if volume >= local.volume() * (1.0 - 1e-10) {
        let h = local.half_extents();
        SharedShape::cuboid(h.x, h.y, h.z)
    } else {
        // Don't feed display-level tessellation into the hull searches on large imports.
        if faces.len() > 4096 {
            let reduced = mesh(piece, centre, (local.extents().max_element() / 1000.0).min(0.1 * MM));
            if !reduced.1.is_empty() {
                (points, faces) = reduced;
            }
        }
        let hull = SharedShape::convex_hull(&points).ok_or_else(invalid)?;
        if hull.mass_properties(1.0).mass() <= volume * 1.03 {
            hull
        } else {
            // VHACD uses voxels to choose the cuts but projects the hulls onto the actual triangles.
            let params = VHACDParameters { resolution: 48, concavity: 0.002, max_convex_hulls: 32, ..Default::default() };
            SharedShape::convex_decomposition_with_params(&points, &faces, &params)
        }
    };
    Ok(Part { centre, pose, bounds, shape, mass: Some(mass) })
}

fn parts(doc: &Doc, pieces: &[Piece], picked: &[usize], req: &FallRequest) -> Result<Vec<Part>> {
    let workers = thread::available_parallelism().map_or(1, usize::from).min(8);
    let chunk = pieces.len().div_ceil(workers);
    thread::scope(|scope| {
        let jobs: Vec<_> = pieces.chunks(chunk).enumerate().map(|(k, batch)| {
            scope.spawn(move || {
                batch.iter().enumerate().map(|(i, p)| {
                    let dynamic = picked.binary_search(&(k * chunk + i)).is_ok();
                    part(p, placement(pose(doc, &p.id, &req.values)), dynamic)
                }).collect::<Result<Vec<_>>>()
            })
        }).collect();
        let mut out = Vec::with_capacity(pieces.len());
        for job in jobs {
            out.extend(job.join().map_err(|_| Error("could not split the solid into convex parts".into()))??);
        }
        Ok(out)
    })
}

fn release(parts: &[Part], picked: &[usize], ground: f64, req: &FallRequest) -> Result<Pose> {
    let mut lean = Pose::IDENTITY;
    if req.lean != [0.0; 2] {
        let mut bounds = Aabb::new_invalid();
        for &i in picked {
            bounds.take_point(parts[i].bounds.mins);
            bounds.take_point(parts[i].bounds.maxs);
        }
        let [x, y] = req.lean.map(f64::to_radians);
        lean.rotation = Rotation::from_rotation_y(y) * Rotation::from_rotation_x(x);
        lean.translation = bounds.center() - lean.rotation * bounds.center();
        // Cast down from just above each support. Its bounding box alone would fill holes and gaps.
        let mut raise: f64 = 0.0;
        for &i in picked {
            let p = &parts[i];
            let start = lean * p.pose * Pose::from_translation(p.centre);
            let bottom = match p.shape.as_compound() {
                Some(parts) => parts.shapes().iter().map(|(m, s)| s.compute_aabb(&(start * m)).mins.z).fold(f64::INFINITY, f64::min),
                None => p.shape.compute_aabb(&start).mins.z,
            };
            raise = raise.max(ground - bottom);
            // A shelf and the roof over it can be the same solid. Start no higher than the
            // greatest downward displacement caused by the lean, plus a little clearance.
            let down = Vector::Z - lean.rotation.inverse() * Vector::Z;
            let drop = down.dot(p.bounds.center()) + down.abs().dot(p.bounds.half_extents()) - lean.translation.z;
            for support in parts.iter().filter(|s| s.mass.is_none() && s.bounds.mins.z < p.bounds.mins.z) {
                let height = (support.bounds.maxs.z - bottom).min(drop) + MM;
                if height <= raise {
                    continue;
                }
                let mut above = start;
                above.translation.z += height;
                let fixed = support.pose * Pose::from_translation(support.centre);
                let options = query::ShapeCastOptions::with_max_time_of_impact(height - raise);
                let hit = query::cast_shapes(&above, -Vector::Z, p.shape.as_ref(), &fixed, Vector::ZERO, support.shape.as_ref(), options);
                if let Some(hit) = hit.map_err(|_| Error("cannot find the support under the object".into()))?
                    && hit.time_of_impact > 0.0
                {
                    raise = raise.max(height - hit.time_of_impact);
                }
            }
        }
        lean.translation.z += raise;
    }
    lean.translation.z += req.lift * MM;
    Ok(lean)
}

/// Rapier sees only the angle modulo a turn. Keep a moving window of limits for longer travel.
struct WideTurn {
    handle: ImpulseJointHandle,
    angle: f64,
    limits: [f64; 2],
}

impl WideTurn {
    fn update(&mut self, world: &mut PhysicsWorld) {
        let joint = world.impulse_joints.get_mut(self.handle, false).unwrap();
        let parent = world.bodies[joint.body1()].rotation();
        let child = world.bodies[joint.body2()].rotation();
        let hinge = joint.data.as_revolute_mut().unwrap();
        let angle = hinge.angle(parent, child);
        self.angle = angle + ((self.angle - angle) / TAU).round() * TAU;
        hinge.set_limits([self.limits[0].max(self.angle - FRAC_PI_2), self.limits[1].min(self.angle + FRAC_PI_2)]);
    }
}

fn joints(world: &mut PhysicsWorld, doc: &Doc, req: &FallRequest, groups: &HashMap<Option<&str>, RigidBodyHandle>) -> Result<Vec<WideTurn>> {
    let mut wide = Vec::new();
    let env = Env::new(&doc.params)?;
    let mut fixed = None;
    for m in &doc.motions {
        let Some(&child) = groups.get(&Some(m.id.as_str())) else { continue };
        let mut carrier = m.on.as_deref();
        while carrier.is_some() && !groups.contains_key(&carrier) {
            carrier = carrier.and_then(|id| doc.motion(id)).and_then(|parent| parent.on.as_deref());
        }
        let parent = groups.get(&carrier).copied().unwrap_or_else(|| *fixed.get_or_insert_with(|| world.insert_body(RigidBodyBuilder::fixed())));
        let range = m.range(&env)?;
        let value = req.values.get(&m.id).copied().unwrap_or(0.0);
        let (mask, axis, anchor, limits) = match m.kind {
            MotionKind::Slide => (JointAxesMask::LOCKED_PRISMATIC_AXES, JointAxis::LinX, world.bodies[child].local_center_of_mass(), range.map(|v| v * MM)),
            MotionKind::Turn => (JointAxesMask::LOCKED_REVOLUTE_AXES, JointAxis::AngX, metres(m.at), range.map(f64::to_radians)),
        };
        let frame = Pose::from_parts(anchor, GenericJoint::complete_ang_frame(Vector::from(m.direction().to_array())));
        // Undo only this motion. The frame on the carrier retains the lean and any intervening motions.
        let relative = world.bodies[parent].position().inv_mul(world.bodies[child].position());
        let joint = GenericJointBuilder::new(mask)
            .local_frame1(relative * placement(m.matrix(-value)) * frame)
            .local_frame2(frame)
            .limits(axis, limits)
            .motor_velocity(axis, 0.0, 2.0);
        let handle = world.insert_impulse_joint(parent, child, joint);
        if m.kind == MotionKind::Turn && range[1] - range[0] >= 360.0 {
            wide.push(WideTurn { handle, angle: value.to_radians(), limits });
        }
    }
    Ok(wide)
}

struct Contacts {
    joined: bool,
    ignored: HashSet<(usize, usize)>,
    incoming: Mutex<Vec<(ColliderHandle, ColliderHandle, f64)>>,
}

impl PhysicsHooks for Contacts {
    fn filter_contact_pair(&self, c: &PairFilterContext) -> Option<SolverFlags> {
        let a = c.colliders[c.collider1].user_data as usize;
        let b = c.colliders[c.collider2].user_data as usize;
        if self.joined && c.rigid_body1.is_some() && c.rigid_body2.is_some() || self.ignored.contains(&(a.min(b), a.max(b))) {
            return None;
        }
        Some(SolverFlags::COMPUTE_RIGID_IMPULSES)
    }

    // Sample before the solver removes the incoming velocity. A swinging lid hits fastest at its edge.
    fn modify_solver_contacts(&self, c: &mut ContactModificationContext) {
        let Some(m) = c.rigid() else { return };
        let velocity = |body: Option<RigidBodyHandle>, point| body.map_or(Vector::ZERO, |h| c.bodies[h].velocity_at_point(point));
        let mut speed: f64 = 0.0;
        for contact in m.solver_contacts.iter().filter(|pt| pt.contact_id[0] & NEW_CONTACT_BIT != 0) {
            let relative = velocity(c.rigid_body1, contact.anchor1) - velocity(c.rigid_body2, contact.anchor2);
            speed = speed.max(relative.dot(*m.normal));
        }
        if speed > 0.0 {
            self.incoming.lock().unwrap().push((c.collider1, c.collider2, speed));
        }
    }
}

impl Contacts {
    fn record(&mut self, world: &PhysicsWorld, hits: &mut [(f64, usize)]) {
        // Speculative contacts can see through a thin shelf to the ground. Count only collisions that exerted a force.
        for (a, b, speed) in self.incoming.get_mut().unwrap().drain(..) {
            if !world.contact_pair(a, b).is_some_and(|pair| pair.total_impulse_magnitude() > 0.0) {
                continue;
            }
            let a = world.colliders[a].user_data as usize;
            let b = world.colliders[b].user_data as usize;
            for (i, other) in [(a, b), (b, a)] {
                if let Some(hit) = hits.get_mut(i) && speed > hit.0 {
                    *hit = (speed, other);
                }
            }
        }
    }
}

fn collider(shape: SharedShape, index: usize) -> ColliderBuilder {
    ColliderBuilder::new(shape).user_data(index as u128).friction(0.45).restitution(0.1)
}

struct Released {
    index: usize,
    body: RigidBodyHandle,
    collider: ColliderHandle,
    centre: Vector,
    /// From the piece as modelled to its body's coordinates: something when a held motion put it elsewhere.
    offset: Pose,
    start: Pose,
}

fn shove(world: &PhysicsWorld, released: &[Released], push: &Push) -> Result<(RigidBodyHandle, Vector, Vector, f64)> {
    let point = push.at.map(metres).unwrap_or_else(|| {
        let mut bounds = Aabb::new_invalid();
        for p in released {
            let b = world.colliders[p.collider].compute_aabb();
            bounds.take_point(b.mins);
            bounds.take_point(b.maxs);
        }
        bounds.center().with_z(bounds.maxs.z)
    });
    let direction = Vector::from(push.toward).try_normalize().ok_or_else(|| Error("give the push a direction".into()))?;
    let distance = |p: &Released| {
        let c = &world.colliders[p.collider];
        c.shape().distance_to_point(c.position(), point, true)
    };
    let (body, _) = released.iter().map(|p| (p.body, distance(p))).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
    Ok((body, point, direction * push.newtons, push.seconds))
}

fn outcome(body: &RigidBody, p: &Released, pieces: &[Piece], (hit, other): (f64, usize)) -> Result<Fallen> {
    let end = body.position() * p.offset;
    let centre = end * p.centre;
    let delta = (centre - p.start * p.centre) / MM;
    let moved = delta.length();
    let turned = end.rotation.angle_between(p.start.rotation).to_degrees();
    if !moved.is_finite() || !turned.is_finite() || !hit.is_finite() {
        bail!("the fall became unstable");
    }
    let ended = if body.velocity_at_point(centre).length() > 0.02 || body.angvel().length() > 0.2 {
        Ended::Moving
    } else if moved < 3.0 && turned < 2.0 {
        Ended::Stayed
    } else if (end.rotation * p.start.rotation.inverse() * Vector::Z).z < 0.7 {
        Ended::Toppled
    } else if delta.z < -3.0 {
        Ended::Fell
    } else {
        Ended::Moved
    };
    Ok(Fallen { id: pieces[p.index].id.clone(), moved, turned, hit, hit_with: pieces.get(other).map(|p| p.id.clone()), ended })
}

pub fn fall(doc: &Doc, pieces: &[Piece], req: &FallRequest) -> Result<(FallResult, Frames)> {
    let picked = chosen(doc, pieces, &req.ids)?;
    if !req.seconds.is_finite()
        || !req.lift.is_finite()
        || !req.lean.iter().chain(req.values.values()).all(|v| v.is_finite())
        || req.push.as_ref().is_some_and(|p| !p.newtons.is_finite() || !p.seconds.is_finite() || !p.at.iter().flatten().all(|v| v.is_finite()))
    {
        bail!("the fall needs finite numbers");
    }
    let seconds = req.seconds.clamp(0.2, 20.0);
    let count = (seconds * RATE as f64).round() as usize;
    let dt = seconds / (count * STEPS) as f64;
    let (values, stopped) = reach(doc, pieces, &req.values)?;
    let req = &FallRequest { values, ..req.clone() };
    let parts = parts(doc, pieces, &picked, req)?;
    let ground = parts.iter().filter(|p| p.mass.is_none()).map(|p| p.bounds.mins.z).fold(0.0, f64::min);
    let lean = release(&parts, &picked, ground, req)?;
    let mut world = PhysicsWorld::new();
    world.gravity = -Vector::Z * G;
    // A tenth of a millimetre of settling matters in a stack; Rapier's metre-scale defaults are too soft.
    world.integration_parameters = IntegrationParameters {
        dt,
        length_unit: 0.01,
        normalized_max_linear_velocity: 40000.0,
        normalized_prediction_distance: 0.15,
        contact_softness: SpringCoefficients::new(100.0, 5.0),
        static_contact_softness: SpringCoefficients::new(100.0, 5.0),
        num_solver_iterations: 8,
        num_internal_pgs_iterations: 3,
        num_internal_stabilization_iterations: 2,
        max_ccd_substeps: 1,
        ..Default::default()
    };
    let mut contacts = Contacts { joined: req.joined, ignored: HashSet::new(), incoming: Mutex::default() };
    let mut hits = vec![(0.0, pieces.len()); pieces.len()];
    world.insert_collider(collider(SharedShape::halfspace(Vector::Z), pieces.len()).translation(Vector::Z * ground), None);
    let mut groups = HashMap::new();
    let mut released = Vec::with_capacity(picked.len());
    for (i, p) in parts.into_iter().enumerate() {
        let Some(mass) = p.mass else {
            world.insert_collider(collider(p.shape, i).position(p.pose * Pose::from_translation(p.centre)), None);
            continue;
        };
        let start = lean * p.pose;
        // What a held motion moves is one with what carries it.
        let mut group = doc.motion_of(&pieces[i].id).filter(|_| req.joined);
        while let Some(m) = group.filter(|m| m.held) {
            group = m.on.as_deref().and_then(|id| doc.motion(id));
        }
        let origin = if req.joined { lean * placement(group.map_or(DMat4::IDENTITY, |m| doc.carry(&m.id, &req.values))) } else { start };
        let mut create = || world.insert_body(RigidBodyBuilder::dynamic().pose(origin).angular_damping(0.5).ccd_enabled(true).soft_ccd_prediction(0.005));
        let body = if req.joined {
            *groups.entry(group.map(|m| m.id.as_str())).or_insert_with(create)
        } else {
            create()
        };
        let offset = origin.inv_mul(&start);
        let shape = collider(p.shape, i).position(offset * Pose::from_translation(p.centre)).mass_properties(mass)
            .active_hooks(ActiveHooks::FILTER_CONTACT_PAIRS | ActiveHooks::MODIFY_SOLVER_CONTACTS);
        let collider = world.insert_collider(shape, Some(body));
        released.push(Released { index: i, body, collider, centre: p.centre, offset, start });
    }
    let mut wide = if req.joined {
        joints(&mut world, doc, req, &groups)?
    } else {
        // A model can have interlocking screws or glued parts embedded in one another.
        for p in &released {
            let a = &world.colliders[p.collider];
            let bounds = a.compute_aabb();
            for (_, b) in world.all_colliders() {
                let i = b.user_data as usize;
                if i == pieces.len() || (b.parent().is_some() && i <= p.index) {
                    continue;
                }
                if bounds.intersection(&b.compute_aabb()).is_some()
                    && let Ok(Some(contact)) = query::contact(a.position(), a.shape(), b.position(), b.shape(), 0.0)
                    && contact.dist < -0.1 * MM
                {
                    contacts.ignored.insert((i.min(p.index), i.max(p.index)));
                }
            }
        }
        Vec::new()
    };
    let mut push = req.push.as_ref().map(|push| shove(&world, &released, push)).transpose()?;
    let mut frames = Frames { rate: RATE as f32, bodies: picked.len(), poses: Vec::with_capacity((count + 1) * picked.len()) };
    for frame in 0..=count {
        for p in &released {
            let pos = world.bodies[p.body].position() * p.offset;
            let [x, y, z] = (pos.translation / MM).to_array();
            let [i, j, k, w] = pos.rotation.to_array();
            let pose = [x, y, z, i, j, k, w].map(|v| v as f32);
            if !pose.iter().all(|v| v.is_finite()) {
                bail!("the fall became unstable");
            }
            frames.poses.push(pose);
        }
        if frame == count {
            break;
        }
        for step in frame * STEPS..(frame + 1) * STEPS {
            for turn in &mut wide {
                turn.update(&mut world);
            }
            if let Some((body, point, force, duration)) = push {
                let rb = &mut world.bodies[body];
                rb.reset_forces(false);
                rb.reset_torques(false);
                let remaining = duration - dt * step as f64;
                if remaining > 0.0 {
                    rb.add_force_at_point(force * (remaining / dt).min(1.0), point, true);
                } else {
                    push = None;
                }
            }
            world.step_with_events(&contacts, &());
            contacts.record(&world, &mut hits);
            if !world.quarantine().is_empty() {
                bail!("the fall became unstable");
            }
        }
    }
    let bodies = released.iter().map(|p| outcome(&world.bodies[p.body], p, pieces, hits[p.index])).collect::<Result<_>>()?;
    Ok((FallResult { seconds, bodies, stopped, ..Default::default() }, frames))
}
