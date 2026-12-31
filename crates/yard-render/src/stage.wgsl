// A design standing in a place: light in linear space with a soft sun shadow, a contact shadow where it stands,
// materials drawn from one small noise texture, haze, and a tone curve at the end.

struct Frame {
    vp: mat4x4f,
    light: array<mat4x4f, 2>,   // world to shadow map: around the design, and the whole set
    contact: mat4x4f,           // world to the contact map; z runs from 1 on the plane to 0 at its reach
    eye: vec4f,
    sun: vec4f,                 // towards the light; w: its soft edge in the near map
    sun_color: vec4f,           // w: the soft edge in the far map
    sky: vec4f,                 // light from above; w: exposure
    ground: vec4f,              // light from below; w: haze per mm
    haze: vec4f,                // w: reach of the contact map, mm
    plane: vec4f,               // what the design stands on or hangs at: normal and offset
    misc: vec4f,                // height at which contact halves, offset along the normal in the near and far map, where haze begins; mm
    unproject: mat4x4f,         // clip space back to the world
    nook: vec4f,                // how far a corner darkens, mm; the angle of a pixel; how much
    bias: vec4f,                // depth a shadow is held back by, and the steepest slope followed, near and far
}
@group(0) @binding(0) var<uniform> frame: Frame;
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var linear_sampler: sampler;
@group(1) @binding(2) var shadow_map: texture_depth_2d;
@group(1) @binding(3) var shadow_sampler: sampler_comparison;
@group(1) @binding(4) var detail: texture_2d<f32>;
@group(1) @binding(5) var tile: sampler;
@group(2) @binding(0) var seen: texture_depth_2d;

// What a surface is made of, in `color.a`.
const PLAIN: i32 = 0;
const CONCRETE: i32 = 1;
const WOOD: i32 = 2;
const CARD: i32 = 3;
const WALL: i32 = 4;
const SHEET: i32 = 5;
const FIGURE: i32 = 6;
const METAL: i32 = 7;
const GLOW: i32 = 8;
const PLANKS: i32 = 9;
const MATTE: i32 = 10;
const SHADE: i32 = 20;
const LINE: i32 = 21;

struct In {
    @location(0) p: vec3f,
    @location(1) n: vec3f,
    @location(2) tint: vec4f,
    @location(3) r0: vec4f,
    @location(4) r1: vec4f,
    @location(5) r2: vec4f,
    @location(6) color: vec4f,
    @location(7) params: vec4f,   // roughness, seed, mm per tile of texture, one more of the material's own
}
struct Surface {
    @builtin(position) position: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
    @location(2) local: vec3f,    // mm along the object's own axes
    @location(3) axis: vec3f,     // the normal along them
    @location(4) tint: vec4f,
    @location(5) @interpolate(flat) color: vec4f,
    @location(6) @interpolate(flat) params: vec4f,
    @location(7) @interpolate(flat) size: vec3f,
    @location(8) @interpolate(flat) along: vec3f,   // where the object's x points
}

fn placed(in: In) -> vec3f {
    let p = vec4f(in.p, 1);
    return vec3f(dot(in.r0, p), dot(in.r1, p), dot(in.r2, p));
}

@vertex fn mesh_vs(in: In) -> Surface {
    let world = placed(in);
    let x = vec3f(in.r0.x, in.r1.x, in.r2.x);
    let y = vec3f(in.r0.y, in.r1.y, in.r2.y);
    let z = vec3f(in.r0.z, in.r1.z, in.r2.z);
    // The cofactors turn normals rightly under any stretch; a mirrored object turns them back.
    let normal = (cross(y, z) * in.n.x + cross(z, x) * in.n.y + cross(x, y) * in.n.z) * sign(dot(x, cross(y, z)));
    let size = vec3f(length(x), length(y), length(z));
    return Surface(frame.vp * vec4f(world, 1), world, normal, in.p * size, in.n, in.tint, in.color, in.params, size, x / max(size.x, 0.000001));
}

struct Flat {
    @builtin(position) position: vec4f,
    @location(0) depth: f32,
}
@vertex fn near_vs(in: In) -> @builtin(position) vec4f {
    return frame.light[0] * vec4f(placed(in), 1);
}
@vertex fn far_vs(in: In) -> @builtin(position) vec4f {
    return frame.light[1] * vec4f(placed(in), 1);
}
@vertex fn eye_vs(in: In) -> @builtin(position) vec4f {
    return frame.vp * vec4f(placed(in), 1);
}
@vertex fn contact_vs(in: In) -> Flat {
    let at = frame.contact * vec4f(placed(in), 1);
    return Flat(at, at.z);
}
// Dense where the design touches, lighter the higher it stands over the plane.
@fragment fn contact_fs(s: Flat) -> @location(0) vec4f {
    let height = (1.0 - s.depth) * frame.haze.w;
    return vec4f(1.0 / (1.0 + height / frame.misc.x));
}

struct Screen {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
}
@vertex fn screen_vs(@builtin(vertex_index) i: u32) -> Screen {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Screen(vec4f(uv * vec2f(2, -2) + vec2f(-1, 1), 0, 1), uv);
}
fn smear(uv: vec2f, step: vec2f) -> vec4f {
    var sum = textureSampleLevel(image, linear_sampler, uv, 0).r * 0.16;
    for (var i = 1; i <= 6; i++) {
        let delta = f32(i) * step;
        let weight = 0.16 * exp(-0.08 * f32(i * i));
        sum += (textureSampleLevel(image, linear_sampler, uv + delta, 0).r + textureSampleLevel(image, linear_sampler, uv - delta, 0).r) * weight;
    }
    return vec4f(sum);
}
@fragment fn smear_x_fs(s: Screen) -> @location(0) vec4f {
    return smear(s.uv, vec2f(2.0 / 256.0, 0));
}
@fragment fn smear_y_fs(s: Screen) -> @location(0) vec4f {
    return smear(s.uv, vec2f(0, 2.0 / 256.0));
}

fn lin(c: vec3f) -> vec3f {
    return pow(max(c, vec3f(0)), vec3f(2.2));
}
// Khronos' neutral tone curve: colours keep their hue up to the highlights, which a design shown in its own colours needs.
fn toned(c_in: vec3f) -> vec3f {
    var c = c_in;
    let low = min(c.r, min(c.g, c.b));
    c -= select(0.04, low - 6.25 * low * low, low < 0.08);
    let peak = max(c.r, max(c.g, c.b));
    if peak >= 0.76 {
        let room = 1.0 - 0.76;
        let pressed = 1.0 - room * room / (peak + room - 0.76);
        c *= pressed / peak;
        c = mix(c, vec3f(pressed), 1.0 - 1.0 / (0.15 * (peak - pressed) + 1.0));
    }
    return c;
}
fn shown(c: vec3f, pixel: vec2f) -> vec3f {
    let out = pow(toned(c * frame.sky.w), vec3f(1.0 / 2.2));
    // A little noise keeps the long gradients of walls and haze from banding in eight bits.
    return out + (fract(sin(dot(pixel, vec2f(12.9898, 78.233))) * 43758.5453) - 0.5) / 255.0;
}
fn hash(p: vec2f) -> f32 {
    return fract(sin(dot(p, vec2f(127.1, 311.7))) * 43758.5453);
}

@fragment fn back_fs(s: Screen) -> @location(0) vec4f {
    return vec4f(shown(frame.haze.rgb * mix(1.04, 0.92, s.uv.y), s.position.xy), 1);
}

// How depth in a shadow map changes along a surface, from how its place in the map changes across the screen:
// with it every tap of a wide shadow edge is compared at the surface's own depth there, and the shadow can begin where things touch.
fn lie(dx: vec3f, dy: vec3f, steepest: f32) -> vec2f {
    let det = dx.x * dy.y - dx.y * dy.x;
    let slope = vec2f(dy.y * dx.z - dx.y * dy.z, dx.x * dy.z - dy.x * dx.z) / (det + select(-1e-12, 1e-12, det >= 0.0));
    return clamp(slope, vec2f(-steepest), vec2f(steepest));
}
fn pcf(at: vec3f, slope: vec2f, side: f32, radius: f32, held: f32, turn: f32) -> f32 {
    let uv = vec2f(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5);
    var sum = 0.0;
    for (var i = 0; i < 16; i++) {
        let angle = f32(i) * 2.39996323 + turn;
        let aside = sqrt((f32(i) + 0.5) / 16.0) * radius * vec2f(cos(angle), sin(angle));
        let tap = clamp(uv + aside, vec2f(0.001), vec2f(0.999));
        let depth = at.z + dot(slope, vec2f(2.0 * aside.x, -2.0 * aside.y)) - held;
        sum += textureSampleCompareLevel(shadow_map, shadow_sampler, vec2f((tap.x + side) * 0.5, tap.y), depth);
    }
    return sum / 16.0;
}
fn outside(at: vec3f) -> f32 {
    return max(max(abs(at.x), abs(at.y)), abs(at.z * 2.0 - 1.0));
}
// How much of the sun reaches a point: the map around the design where it reaches, the set's beyond.
fn sunlit(near_at: vec3f, far_at: vec3f, near_lie: vec2f, far_lie: vec2f, n: vec3f, turn: f32) -> f32 {
    let near = near_at + (frame.light[0] * vec4f(n * frame.misc.y, 0)).xyz;
    let edge = outside(near);
    var lit = 1.0;
    if edge < 1.0 {
        lit = pcf(near, near_lie, 0.0, frame.sun.w, frame.bias.x, turn);
    }
    if edge > 0.8 {
        let far = far_at + (frame.light[1] * vec4f(n * frame.misc.z, 0)).xyz;
        var wide = 1.0;
        if outside(far) < 1.0 {
            wide = pcf(far, far_lie, 1.0, frame.sun_color.w, frame.bias.z, turn);
        }
        lit = mix(lit, wide, smoothstep(0.8, 1.0, edge));
    }
    return lit;
}
// How open a point is to the light of the room: what the picture's own depth shows standing over the surface around it darkens it.
fn open_to_room(world: vec3f, n: vec3f, pixel: vec2f, far: f32, turn: f32) -> f32 {
    let size = vec2f(textureDimensions(seen));
    let radius = clamp(frame.nook.x / (far * frame.nook.y), 2.0, 90.0);
    let reach = radius * far * frame.nook.y;
    var sum = 0.0;
    for (var i = 0; i < 10; i++) {
        let angle = f32(i) * 2.39996323 + turn;
        let at = clamp(pixel + sqrt((f32(i) + 0.5) / 10.0) * radius * vec2f(cos(angle), sin(angle)), vec2f(0.5), size - 0.5);
        let depth = textureLoad(seen, vec2i(at), 0);
        let there = frame.unproject * vec4f(at.x / size.x * 2.0 - 1.0, 1.0 - at.y / size.y * 2.0, depth, 1);
        let to = there.xyz / there.w - world;
        let away = length(to) + 0.0001;
        sum += max(dot(n, to) / away - 0.12, 0.0) * (1.0 - smoothstep(0.4 * reach, 1.3 * reach, away));
    }
    return clamp(1.0 - frame.nook.z * sum / 10.0, 0.0, 1.0);
}

fn weave(uv: vec2f) -> vec4f {
    return textureSample(detail, tile, uv);
}

@fragment fn mesh_fs(s: Surface) -> @location(0) vec4f {
    let kind = i32(s.color.a + 0.5);
    let pixel = s.position.xy;
    let unit = s.local / max(s.size, vec3f(0.000001));
    let width = fwidth(s.local);
    var facing = normalize(cross(dpdx(s.world), dpdy(s.world)));
    let border = 0.5 - max(abs(unit.x), abs(unit.y));
    let rim = fwidth(border);
    // Floorboards: every board is its own piece of wood.
    let row = floor(s.local.y / 140.0);
    let board = floor((s.local.x + hash(vec2f(row, 3.0)) * 1500.0) / 1500.0);
    let planks = f32(kind == PLANKS);
    let seed = s.params.y + planks * hash(vec2f(row, board));
    let q = s.local / s.params.z + seed * vec3f(7.31, 3.17, 5.71);
    let weight = pow(abs(s.axis), vec3f(4.0)) / dot(pow(abs(s.axis), vec3f(4.0)), vec3f(1.0));
    let fine = weave(q.yz) * weight.x + weave(q.xz) * weight.y + weave(q.xy) * weight.z;
    let b = q * 0.137;
    let broad = weave(b.yz) * weight.x + weave(b.xz) * weight.y + weave(b.xy) * weight.z;
    let near_at = (frame.light[0] * vec4f(s.world, 1)).xyz;
    let far_at = (frame.light[1] * vec4f(s.world, 1)).xyz;
    let near_lie = lie(dpdx(near_at), dpdy(near_at), frame.bias.y);
    let far_lie = lie(dpdx(far_at), dpdy(far_at), frame.bias.w);

    let to_eye = frame.eye.xyz - s.world;
    let far = length(to_eye);
    let v = to_eye / far;
    // Haze begins behind what is looked at: the design stays clear, the room falls back.
    let fog = 1.0 - exp(-max(far - frame.misc.w, 0.0) * frame.ground.w);
    if dot(facing, v) < 0.0 { facing = -facing; }
    var n = normalize(s.normal);
    if dot(n, facing) < 0.0 { n = -n; }
    // How many pixels from where the surface turns out of sight: the figure's outline is drawn by it.
    let grazing = abs(dot(n, v));
    let brink = grazing / max(fwidth(grazing), 0.00001);

    var albedo = lin(s.color.rgb * s.tint.rgb);
    var rough = s.params.x;
    var metal = 0.0;
    var alpha = 1.0;
    switch kind {
        case CONCRETE {
            albedo *= mix(0.80, 1.12, broad.r) * mix(0.92, 1.06, fine.g) * (1.0 - 0.10 * fine.a);
            rough = mix(0.42, 0.72, fine.r);
            // Cuts in the slab every six metres.
            let cut = (0.5 - abs(fract(s.local.xy / 6000.0) - 0.5)) * 6000.0;
            let joint = 1.0 - smoothstep(vec2f(3.0), vec2f(4.0) + width.xy, cut);
            albedo *= 1.0 - 0.45 * max(joint.x, joint.y) / (1.0 + 0.02 * max(width.x, width.y));
        }
        case WOOD {
            albedo *= mix(0.90, 1.06, fine.b) * mix(0.94, 1.05, broad.b) * mix(0.97, 1.02, fine.g);
            rough = mix(rough - 0.05, rough + 0.07, fine.b);
        }
        case PLANKS {
            albedo *= mix(0.84, 1.10, fine.b) * mix(0.93, 1.05, broad.b) * mix(0.86, 1.08, hash(vec2f(board, row)));
            rough = mix(rough - 0.06, rough + 0.10, fine.b);
            let side = (0.5 - abs(fract(s.local.y / 140.0) - 0.5)) * 140.0;
            let end = (0.5 - abs(fract((s.local.x + hash(vec2f(row, 3.0)) * 1500.0) / 1500.0) - 0.5)) * 1500.0;
            let gap = max(1.0 - smoothstep(0.5, 1.1 + width.y, side), 1.0 - smoothstep(0.5, 1.1 + width.x, end));
            albedo *= 1.0 - 0.6 * gap / (1.0 + 0.2 * max(width.x, width.y));
        }
        case CARD {
            albedo *= mix(0.90, 1.07, fine.g) * mix(0.93, 1.05, broad.r);
            let top = step(0.5, s.axis.z);
            let end = step(0.5, abs(s.axis.x)) * step(s.size.z * 0.5 - 70.0, s.local.z);
            // Tape over the flaps and a little down both ends.
            let tape = (1.0 - smoothstep(24.0, 24.0 + width.y, abs(s.local.y))) * max(top, end);
            albedo = mix(albedo, albedo * 1.22 + 0.02, tape * 0.8);
            rough = mix(rough, 0.32, tape);
            // A shipping label on the long faces.
            let face = step(0.5, abs(s.axis.y));
            let at = vec2f(s.local.x * sign(s.axis.y) + s.size.x * 0.18, s.local.z - s.size.z * 0.08);
            let label = face * (1.0 - smoothstep(55.0, 55.0 + width.x, abs(at.x))) * (1.0 - smoothstep(38.0, 38.0 + width.z, abs(at.y)));
            let lines = step(abs(at.x), 44.0) * step(0.55, fract(at.y / 13.0)) * step(abs(at.y), 30.0) / (1.0 + 0.6 * width.z);
            albedo = mix(albedo, vec3f(0.80 - 0.5 * lines), label * 0.92);
        }
        case WALL {
            albedo *= mix(0.985, 1.012, fine.g) * mix(0.975, 1.02, broad.r);
        }
        case SHEET {
            // Trapezoid ribs along the sheet, as a tilt of the normal: flat, rise, flat, fall.
            let t = fract(s.local.x / s.params.w);
            let rise = (smoothstep(0.18, 0.30, t) - smoothstep(0.68, 0.80, t));
            let tilt = (step(0.18, t) * step(t, 0.30) - step(0.68, t) * step(t, 0.80)) / (1.0 + 4.0 * width.x / s.params.w);
            n = normalize(n - s.along * tilt * 0.9);
            albedo *= mix(0.90, 1.0, rise) * mix(0.95, 1.04, broad.r);
        }
        case METAL {
            metal = 1.0;
            rough = mix(rough * 0.8, rough * 1.2, fine.g);
        }
        case MATTE {
            albedo *= mix(0.93, 1.05, fine.g);
        }
        case LINE {
            // Floor paint, worn where the concrete is rough.
            albedo *= mix(0.86, 1.06, fine.g);
            alpha = 0.92 * smoothstep(0.16, 0.42, fine.r + 0.25 * broad.g) * (1.0 - 0.5 * fine.a);
            alpha *= smoothstep(0.0, rim + 0.000001, border);
        }
        case PLAIN {
            albedo *= mix(1.0 - s.params.w, 1.0 + s.params.w * 0.5, fine.g);
        }
        default {}
    }
    if kind == SHADE {
        // A soft dark patch under something of the set: a rounded rectangle whose inner part is `params.w` of it.
        let reach = max(abs(unit.xy) * 2.0 - s.params.w, vec2f(0)) / (1.0 - s.params.w);
        let soft = 1.0 - smoothstep(0.0, 1.0, length(reach));
        return vec4f(0, 0, 0, s.params.x * soft * soft * (1.0 - fog));
    }
    if kind == GLOW {
        return vec4f(shown(mix(albedo * s.params.w, frame.haze.rgb, fog), pixel), 1);
    }

    let l = frame.sun.xyz;
    let ndl = dot(n, l);
    let ndv = max(dot(n, v), 0.001);
    let turn = 6.2831853 * fract(52.9829189 * fract(dot(pixel, vec2f(0.06711056, 0.00583715))));
    var sun = 0.0;
    if ndl > 0.0 {
        sun = ndl * sunlit(near_at, far_at, near_lie, far_lie, facing, turn);
    }
    // Corners and what stands close darken each other; and the design darkens what it stands on, for the set alone.
    var open = s.tint.a * open_to_room(s.world, facing, pixel, far, turn);
    let over = abs(dot(frame.plane.xyz, s.world) - frame.plane.w);
    let c = frame.contact * vec4f(s.world, 1);
    let cuv = vec2f(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5);
    if kind != PLAIN && all(cuv > vec2f(0)) && all(cuv < vec2f(1)) {
        let touch = textureSampleLevel(image, linear_sampler, cuv, 0).r;
        open *= 1.0 - touch * (1.0 - smoothstep(0.0, frame.misc.x * 3.0, over)) * max(dot(n, frame.plane.xyz), 0.0);
    }

    let h = normalize(v + l);
    let a = rough * rough;
    let a2 = a * a;
    let ndh = max(dot(n, h), 0.0);
    let lobe = ndh * ndh * (a2 - 1.0) + 1.0;
    let k = (rough + 1.0) * (rough + 1.0) / 8.0;
    let seen = 1.0 / ((max(ndl, 0.0) * (1.0 - k) + k) * (ndv * (1.0 - k) + k));
    let f0 = mix(vec3f(0.04), albedo, metal);
    let fresnel = f0 + (1.0 - f0) * pow(1.0 - max(dot(h, v), 0.0), 5.0);
    let gloss = fresnel * (a2 / (lobe * lobe) * seen * 0.25);
    let body = albedo * (1.0 - metal);
    // Contact takes most from the light of the room and a little from the sun.
    var color = (body * (1.0 - fresnel) + gloss) * frame.sun_color.rgb * sun * mix(1.0, open, 0.4);
    let up = 0.5 + 0.5 * n.z;
    // A weak light from the side the sun is not on gives shape to what lies in shadow.
    let fill = pow(0.5 - 0.5 * dot(n, normalize(vec3f(l.xy, -0.25))), 2.0);
    color += body * (mix(frame.ground.rgb, frame.sky.rgb, up) + frame.sky.rgb * 0.22 * fill) * open;
    let r = reflect(-v, n);
    let room = mix(frame.ground.rgb, frame.sky.rgb, smoothstep(-0.35, 0.45, r.z));
    let sheen = f0 + (max(vec3f(1.0 - rough), f0) - f0) * pow(1.0 - ndv, 5.0);
    color += room * sheen * open * mix(1.0, 0.45, rough);
    if kind == FIGURE {
        // A stand-in for a person, not a person: white and grey, with a thin outline drawn.
        color = mix(color, vec3f(0.03), (1.0 - smoothstep(1.2, 2.6, brink)) * 0.9);
    }
    return vec4f(shown(mix(color, frame.haze.rgb, fog), pixel), alpha);
}
