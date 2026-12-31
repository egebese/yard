struct Frame {
    vp: mat4x4f,
    eye: vec4f,       // w: orthographic
    back: vec4f,
    screen: vec4f,    // device pixels, DPR, overhang normal threshold (-2 disables)
    bed: vec4f,       // w: wireframe
    clip: vec4f,
    top: vec4f,
    bottom: vec4f,
    plate: vec4f,
    grid: vec4f,
    edge: vec4f,
    accent: vec4f,
    agent: vec4f,
    warning: vec4f,
    ramp: array<vec4f, 7>,   // from nothing to the top of a field's scale
}
struct Object {
    model: mat4x4f,
    normals: mat4x4f,
    color: vec4f,     // w: 0 solid, 1 hole, 2 ghost
    flags: vec4f,     // selected, hovered, flash; 1: vertex colors, 2: a field, its values in them
    field: vec4f,     // x: what the values are multiplied by
}
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<uniform> obj: Object;
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var linear_sampler: sampler;

fn clipped(world: vec3f) -> bool {
    return dot(frame.clip.xyz, world) > frame.clip.w;
}

struct Screen {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
}
@vertex fn screen_vs(@builtin(vertex_index) i: u32) -> Screen {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Screen(vec4f(uv * vec2f(2,-2) + vec2f(-1,1), 0, 1), uv);
}
@fragment fn background_fs(s: Screen) -> @location(0) vec4f {
    return mix(frame.top, frame.bottom, s.uv.y);
}

struct Surface {
    @builtin(position) position: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
    @location(2) color: vec3f,
    @location(3) bary: vec3f,
}
@vertex fn mesh_vs(@location(0) p: vec3f, @location(1) n: vec3f, @location(2) color: vec4f,
                   @builtin(vertex_index) i: u32) -> Surface {
    let world = obj.model * vec4f(p, 1);
    let normal = (obj.normals * vec4f(n, 0)).xyz;
    let bary = vec3f(vec3u(i % 3u) == vec3u(0,1,2));
    return Surface(frame.vp * world, world.xyz, normal, color.rgb, bary);
}

// Colours of a field as its legend has them, with a line at every tenth of the scale.
fn mapped(value: f32) -> vec3f {
    let at = clamp(value, 0.0, 1.0) * 6.0;
    let i = min(u32(at), 5u);
    let step = value * 10.0;
    let width = max(fwidth(step), 0.000001);
    let px = abs(fract(step + 0.5) - 0.5) / width;
    // None where they would run into each other, along the zero line or past the end of the scale.
    let line = (1.0 - smoothstep(0.35*frame.screen.z, 0.35*frame.screen.z + 0.9, px)) * (1.0 - smoothstep(0.12, 0.3, width))
             * smoothstep(0.3, 0.6, step) * (1.0 - smoothstep(10.2, 10.5, step));
    return mix(frame.ramp[i].rgb, frame.ramp[i + 1u].rgb, at - f32(i)) * (1.0 - 0.42*line);
}

@fragment fn mesh_fs(s: Surface, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let geometric = normalize(cross(dpdy(s.world), dpdx(s.world)));
    let bary_px = s.bary / max(fwidth(s.bary), vec3f(0.000001));
    let is_field = obj.flags.w > 1.5;
    // The two bytes of a value blend across a triangle like the value itself.
    let field = mapped(dot(s.color.rg, vec2f(65280.0, 255.0)) / 65535.0 * obj.field.x);
    if clipped(s.world) { discard; }
    let dpr = frame.screen.z;
    let look = obj.color.a;
    let flash = obj.flags.z;
    if frame.bed.w > 0.5 {
        let d = min(min(bary_px.x, bary_px.y), bary_px.z);
        let alpha = 1.0 - smoothstep(0.0, 0.65*dpr + 0.35, d);
        let tint = mix(obj.color.rgb, frame.agent.rgb, flash);
        return vec4f(tint, alpha * select(0.25, 0.78, front));
    }
    if look > 0.0 && !front && all(frame.clip.xyz == vec3f(0)) { discard; }
    let view = normalize(select(frame.eye.xyz - s.world, frame.back.xyz, frame.eye.w > 0.5));
    let n = normalize(s.normal);
    let key = normalize(vec3f(-0.46, -0.65, 0.81));
    let fill = normalize(vec3f(0.86, 0.26, 0.35));
    let sky = 0.5 + 0.5*n.z;
    let ambient = mix(vec3f(0.36,0.34,0.33), vec3f(0.62,0.65,0.71), sky);
    let lighting = ambient + 0.44 * max(0.0, (dot(n,key) + 0.18)/1.18)
                           + 0.19 * max(0.0, (dot(n,fill) + 0.12)/1.12);
    let gloss = pow(max(0.0, dot(normalize(view + key), n)), 25.0);
    let rim = pow(1.0 - clamp(dot(n,view), 0.0, 1.0), 3.5) * (0.06 + 0.18*sky);
    let base = select(obj.color.rgb, s.color, obj.flags.w > 0.5);
    let bounce = 0.90 + 0.10 * smoothstep(0.0, 12.0, abs(s.world.z));
    var color = base * lighting * bounce + 0.12 * gloss + rim * vec3f(0.84,0.92,1.0);
    if is_field {
        // Lit just enough to read the shape: the colours are to be found in the legend.
        color = field * mix(vec3f(1), lighting * bounce, 0.42) + 0.05 * gloss + 0.25 * rim;
    }
    if geometric.z < frame.screen.w && abs(s.world.z) > 0.015 {
        color = frame.warning.rgb * (0.9 + 0.1*sky);
    }
    if !front { color = select(obj.color.rgb, vec3f(0.6), is_field) * 0.39; }
    var opacity = 1.0;
    if look == 1.0 {
        let phase = fract((s.position.x + s.position.y) / (12.0*dpr));
        let stripe = 1.0 - smoothstep(0.16, 0.25, abs(phase - 0.5));
        color = mix(color, vec3f(0.95,0.97,1.0), 0.25 + stripe * 0.52);
        opacity = 0.23 + stripe * 0.33;
    } else if look == 2.0 {
        opacity = 0.31 + rim;
    }
    return vec4f(mix(color, frame.agent.rgb * lighting + 0.06, 0.80*flash), opacity);
}

// A depth-independent, channel-wise union of selected, hovered and flashing silhouettes.
struct Mask {
    @builtin(position) position: vec4f,
    @location(0) world: vec3f,
}
@vertex fn mask_vs(@location(0) p: vec3f) -> Mask {
    let world = obj.model * vec4f(p, 1);
    return Mask(frame.vp * world, world.xyz);
}
@fragment fn mask_fs(s: Mask) -> @location(0) vec4f {
    if clipped(s.world) { discard; }
    return vec4f(obj.flags.xyz,1);
}
fn sample_at(uv: vec2f) -> vec3f {
    return textureSampleLevel(image, linear_sampler, uv, 0).rgb;
}
@fragment fn outline_fs(s: Screen) -> @location(0) vec4f {
    let pixel = frame.screen.z / frame.screen.xy;
    let center = sample_at(s.uv);
    var lo = center;
    var hi = center;
    var glow = 0.0;
    for (var i = 0; i < 8; i++) {
        let t = f32(i) * 0.78539816;
        let offset = pixel * vec2f(cos(t),sin(t));
        let tap = sample_at(s.uv + offset * 1.1);
        lo = min(lo,tap);
        hi = max(hi,tap);
        if frame.back.w > 0.0 {
            glow += 0.65 * sample_at(s.uv + offset * 3.5).z + 0.35 * sample_at(s.uv + offset * 7.0).z;
        }
    }
    let edge = hi - lo;
    let focus = max(edge.x, max(hi.y - center.y, 0.45 * edge.y) * 0.80);
    let pulse = max(edge.z, glow * 0.125 * (1.0 - center.z));
    return vec4f(mix(frame.agent.rgb, frame.accent.rgb, focus), max(focus,pulse));
}

// Oblique projection onto the bed. Near surfaces cast a dense contact shadow;
// high surfaces contribute a lighter, displaced footprint.
@vertex fn shadow_vs(@location(0) p: vec3f) -> Mask {
    let world = obj.model * vec4f(p,1);
    let xy = (world.xy + world.z * vec2f(0.18,0.22)) * 2.0 / frame.bed.xy;
    return Mask(vec4f(xy,0,1), world.xyz);
}
@fragment fn shadow_fs(s: Mask) -> @location(0) vec4f {
    if clipped(s.world) || s.world.z < -0.01 { discard; }
    return vec4f(0.78 / (1.0 + s.world.z * 0.055));
}
fn blur(uv: vec2f, step: vec2f) -> vec4f {
    var sum = sample_at(uv).r * 0.16;
    for (var i = 1; i <= 6; i++) {
        let delta = f32(i)*step;
        let weight = 0.16 * exp(-0.08*f32(i*i));
        sum += (sample_at(uv+delta).r + sample_at(uv-delta).r) * weight;
    }
    return vec4f(sum);
}
@fragment fn blur_x_fs(s: Screen) -> @location(0) vec4f {
    return blur(s.uv, vec2f(0.8/frame.bed.x,0));
}
@fragment fn blur_y_fs(s: Screen) -> @location(0) vec4f {
    return blur(s.uv, vec2f(0,0.8/frame.bed.y));
}

@vertex fn bed_vs(@builtin(vertex_index) i: u32) -> Screen {
    let uv = vec2f(f32(i & 1u), f32(i >> 1u));
    let xy = (uv - 0.5) * frame.bed.xy * vec2f(1,-1);
    return Screen(frame.vp * vec4f(xy,0,1),uv);
}
fn line_pair(distance: vec2f, width: f32) -> vec2f {
    return clamp(vec2f(0.5 + 0.5 * width) - distance, vec2f(0.0), vec2f(min(1.0,width)));
}
fn grid_lines(p: vec2f, footprint: vec2f, spacing: f32, width: f32) -> f32 {
    let nearest = abs(fract(p/spacing + 0.5) - 0.5) * spacing;
    let fade = 1.0 - smoothstep(vec2f(0.11),vec2f(0.30),footprint / spacing);
    let lines = line_pair(nearest / footprint, width) * fade;
    return max(lines.x,lines.y);
}
@fragment fn bed_fs(s: Screen) -> @location(0) vec4f {
    let p = (s.uv - 0.5) * frame.bed.xy * vec2f(1,-1);
    let footprint = max(sqrt(dpdx(p)*dpdx(p) + dpdy(p)*dpdy(p)),vec2f(0.000001));
    let w = frame.screen.z;
    let fine = grid_lines(p,footprint,1.0,0.72*w);
    let major = grid_lines(p,footprint,10.0,0.95*w);
    let axis = line_pair(abs(p)/footprint,1.15*w);
    let border = line_pair((0.5*frame.bed.xy - abs(p))/footprint,2.6*w);
    var color = mix(frame.plate.rgb,frame.grid.rgb,max(0.28*fine,0.69*major));
    color = mix(color,vec3f(0.70,0.29,0.28),0.58*axis.y);
    color = mix(color,vec3f(0.26,0.59,0.39),0.58*axis.x);
    color = mix(color,frame.grid.rgb * 1.2,max(border.x,border.y));
    let shadow = select(sample_at(s.uv).r,0.0,frame.bed.w > 0.5 || frame.eye.z < 0.0);
    return vec4f(color * (1.0-shadow), select(1.0,0.31,frame.eye.z < 0.0));
}

// A segment instance expands into a screen-space capsule. A zero-length segment is a dot.
struct Stroke {
    @builtin(position) position: vec4f,
    @location(0) color: vec4f,
    @location(1) @interpolate(flat) endpoints: vec4f,
    @location(2) @interpolate(flat) radius: f32,
}
fn stroke(i: u32, start: vec3f, end: vec3f, color: vec4f, width: f32) -> Stroke {
    var a = frame.vp * vec4f(start,1);
    var b = frame.vp * vec4f(end,1);
    if a.z < 0.0 && b.z < 0.0 { return Stroke(vec4f(0,0,-1,1),color,vec4f(0),0); }
    if a.z < 0.0 { a = mix(a,b,a.z/(a.z-b.z)); }
    if b.z < 0.0 { b = mix(b,a,b.z/(b.z-a.z)); }
    let half_screen = frame.screen.xy * vec2f(0.5,-0.5);
    let p = a.xy/a.w * half_screen;
    let q = b.xy/b.w * half_screen;
    let dir = select(vec2f(1,0),normalize(q-p),distance(p,q)>0.0001);
    let radius = width * frame.screen.z * 0.5;
    let side = vec2f(f32(i & 1u), f32(i >> 1u)) * 2.0 - 1.0;
    let offset = (dir*side.x + vec2f(-dir.y,dir.x)*side.y) * (radius+0.75);
    let clip = select(a,b,side.x > 0.0);
    let xy = clip.xy + offset/half_screen * clip.w;
    let pos = vec4f(xy, max(0.0,clip.z - 0.000009 * clip.w), clip.w);
    return Stroke(pos,color,vec4f(p,q),radius);
}
@vertex fn edge_vs(@builtin(vertex_index) i: u32, @location(0) start: vec3f, @location(1) end: vec3f) -> Stroke {
    var a = (obj.model * vec4f(start,1)).xyz;
    var b = (obj.model * vec4f(end,1)).xyz;
    let da = dot(frame.clip.xyz,a)-frame.clip.w;
    let db = dot(frame.clip.xyz,b)-frame.clip.w;
    if da > 0.0 && db > 0.0 { return Stroke(vec4f(0,0,-1,1),vec4f(0),vec4f(0),0); }
    if da > 0.0 { a = mix(a,b,da/(da-db)); }
    if db > 0.0 { b = mix(b,a,db/(db-da)); }
    var color = vec4f(frame.edge.rgb,0.86);
    if frame.bed.w > 0.5 { color = vec4f(mix(obj.color.rgb,vec3f(1),0.26),1); }
    if obj.color.a > 0.0 { color = vec4f(mix(obj.color.rgb,vec3f(1),0.4),0.55); }
    return stroke(i,a,b,color,1.25);
}
@vertex fn line_vs(@builtin(vertex_index) i: u32, @location(0) a: vec3f, @location(1) b: vec3f,
                   @location(2) color: vec4f, @location(3) width: f32) -> Stroke {
    return stroke(i,a,b,color,width);
}
@fragment fn stroke_fs(s: Stroke) -> @location(0) vec4f {
    let p = s.position.xy - frame.screen.xy*0.5 - s.endpoints.xy;
    let d = s.endpoints.zw - s.endpoints.xy;
    let t = clamp(dot(p,d)/max(dot(d,d),0.00001),0.0,1.0);
    let coverage = clamp(0.5 + s.radius - length(p - t*d),0.0,1.0);
    return vec4f(s.color.rgb, s.color.a*coverage);
}

struct Paint {
    @builtin(position) position: vec4f,
    @location(0) color: vec4f,
}
@vertex fn paint_vs(@location(0) point: vec3f, @location(1) color: vec4f) -> Paint {
    return Paint(frame.vp * vec4f(point,1),color);
}
@fragment fn paint_fs(s: Paint) -> @location(0) vec4f { return s.color; }

// A line of plastic: an instance expands into the upper half of a tube `width` wide and one layer high,
// lying from `ends.xy` to `ends.zw` under the layer's top. Lower layers and neighbours hide what is left open.
struct Bead {
    @builtin(position) position: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
    @location(2) @interpolate(flat) color: vec3f,
    @location(3) @interpolate(flat) across: vec2f,
}
@vertex fn bead_vs(@builtin(vertex_index) i: u32, @location(0) ends: vec4f, @location(1) size: vec3f,
                   @location(2) color: vec4f) -> Bead {
    let run = ends.zw - ends.xy;
    let length = length(run);
    let along = select(vec2f(1,0), run / max(length, 0.000001), length > 0.00001);
    let across = vec2f(-along.y, along.x);
    let half = 0.5 * size.z;
    // Five points over the arch, left to right.
    let turn = f32(i >> 1u) * 0.78539816;
    let side = -cos(turn);
    let up = sin(turn);
    // Ends reach a little past the line, as the plastic does, so corners close.
    let at = select(ends.xy - along * 0.5 * half, ends.zw + along * 0.5 * half, (i & 1u) == 1u);
    let world = vec3f(at + across * side * half, size.x - size.y + up * size.y);
    let normal = vec3f(across * side * size.y, up * half);
    return Bead(frame.vp * vec4f(world,1), world, normal, color.rgb, across);
}
@fragment fn bead_fs(s: Bead) -> @location(0) vec4f {
    var n = normalize(s.normal);
    let turn = fwidth(n);
    if clipped(s.world) { discard; }
    let view = normalize(select(frame.eye.xyz - s.world, frame.back.xyz, frame.eye.w > 0.5));
    // Seen from inside the arch: in its own shadow.
    let inside = dot(n,view) < 0.0;
    if inside { n = -n; }
    // A bead thinner than a few pixels is lit as the whole of what shows of it: sampled point by point, its roundness would beat against the pixels.
    let whole = vec3f(s.across * dot(view.xy, s.across), max(view.z, 0.0)) + vec3f(0,0,0.0001);
    n = normalize(mix(n, normalize(whole), smoothstep(0.7, 2.0, length(turn))));
    let key = normalize(vec3f(-0.46, -0.65, 0.81));
    let fill = normalize(vec3f(0.86, 0.26, 0.35));
    let sky = 0.5 + 0.5*n.z;
    let ambient = mix(vec3f(0.36,0.34,0.33), vec3f(0.62,0.65,0.71), sky);
    let lighting = ambient + 0.44 * max(0.0, (dot(n,key) + 0.18)/1.18)
                           + 0.19 * max(0.0, (dot(n,fill) + 0.12)/1.12);
    let gloss = pow(max(0.0, dot(normalize(view + key), n)), 25.0);
    let color = s.color * lighting + 0.10 * gloss;
    return vec4f(select(color, s.color * 0.5, inside), 1);
}
