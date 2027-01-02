// Where the numbers of `layered_parts_bend_as_another_program_says` come from: the same parts worked out by GFEM
// (https://github.com/gokayfem/GFEM, MIT), with its own bricks of 20 points and its own solver.
// git clone https://github.com/gokayfem/GFEM && node gfem.cjs GFEM
const path = require("node:path");
const from = (p) => require(path.resolve(process.argv[2], p));
const { solve } = from("src/mechanics/elements");
const { create } = from("src/mesh/mesh-tools");
const wasm = from("src/models/model").getGFEM();

// PLA as in crates/yard-model/src/physics.rs, MPa along and across the layers.
const [ALONG, ACROSS, NU] = [2580, 2060, 0.33];
const shear = (e) => e / (2 * (1 + NU));
const solid = [ALONG, ALONG, ACROSS, NU, NU, NU, shear(ALONG), shear(ACROSS), shear(ACROSS)];

// A grid infill of share r, x and y along its walls: `sparse` in plastic.rs, turned from stiffnesses into moduli.
function grid(r) {
  const plate = 1 / (1 - NU * NU);
  const [side, up, pair] = [0.5 * r * plate * ALONG, 0.92 * r * plate * ACROSS, NU * 0.46 * r * plate * ACROSS];
  const det = up - (2 * pair * pair) / side;
  const own = side / (1 + (pair * pair) / side / det);
  return [own, own, det, -own * ((pair * pair) / (side * side * det)), (own * pair) / side / det, (own * pair) / side / det, 0.2 * r ** 3 * shear(1) * plate * ALONG, 0.5 * r * shear(ACROSS), 0.5 * r * shear(ACROSS)];
}

// The shortest turn from z to `up`, then the infill's 45° about it: columns are the material's axes.
function axes(up) {
  const l = Math.hypot(...up), [x, y, z] = up.map((v) => v / l), k = 1 / (1 + z);
  const turn = [[1 - k * x * x, -k * x * y, x], [-k * x * y, 1 - k * y * y, y], [-x, -y, z]];
  const s = Math.SQRT1_2;
  return turn.flatMap(([a, b, c]) => [s * (a + b), s * (b - a), c]);
}

// GFEM's points between the corners, in the order of Gmsh.
const EDGES = [[0, 1], [0, 3], [0, 4], [1, 2], [1, 5], [2, 3], [2, 6], [3, 7], [4, 5], [4, 7], [5, 6], [6, 7]];

// The stress near a point as Yard judges it: the mean of the solid plastic within 2 mm of it, von Mises.
// GFEM gives each brick's stresses at 3 x 3 x 3 inner points, z fastest; in between they are interpolated.
function around(m, r, p) {
  const at = [-Math.sqrt(0.6), 0, Math.sqrt(0.6)];
  const share = (t, i) => at.reduce((w, v, j) => (j === i ? w : (w * (t - v)) / (at[i] - v)), 1);
  const bricks = m.elements.map((e, i) => ({ lo: m.nodes[e.nodes[0]], hi: m.nodes[e.nodes[6]], solid: e.props.orthotropic[0] === ALONG, samples: r.results[i].samples }));
  const near = bricks.filter((b) => b.solid && p.every((v, i) => b.lo[i] < v + 2 && b.hi[i] > v - 2));
  const [sum, step] = [[0, 0, 0, 0, 0, 0], 0.2];
  let count = 0;
  for (let x = step / 2 - 2; x < 2; x += step)
    for (let y = step / 2 - 2; y < 2; y += step)
      for (let z = step / 2 - 2; z < 2; z += step) {
        const q = [p[0] + x, p[1] + y, p[2] + z];
        const b = Math.hypot(x, y, z) <= 2 && near.find((b) => q.every((v, i) => b.lo[i] <= v && v < b.hi[i]));
        if (!b) continue;
        const t = q.map((v, i) => (2 * (v - b.lo[i])) / (b.hi[i] - b.lo[i]) - 1);
        count++;
        b.samples.forEach((s, n) => {
          const w = share(t[0], Math.floor(n / 9)) * share(t[1], Math.floor(n / 3) % 3) * share(t[2], n % 3);
          for (let i = 0; i < 6; i++) sum[i] += w * s[i];
        });
      }
  const [a, b, c, d, e, f] = sum.map((v) => v / count);
  return Math.sqrt(((a - b) ** 2 + (b - c) ** 2 + (c - a) ** 2) / 2 + 3 * (d * d + e * e + f * f));
}

function run({ boxes, up, core, planes, look, middle: half }, size) {
  const force = half ? 2.5 : 5;
  const m = create({ size, planes, boxes: boxes.map(([min, max], i) => ({ id: `B${i}`, min, max })) });
  const between = new Map();
  const centre = (a, b) => {
    const key = a < b ? `${a},${b}` : `${b},${a}`;
    if (!between.has(key)) between.set(key, m.nodes.push(m.nodes[a].map((v, i) => (v + m.nodes[b][i]) / 2)) - 1);
    return between.get(key);
  };
  const turn = axes(up);
  delete m.materials;
  m.props = { E: ALONG, nu: NU };
  for (const e of m.elements) {
    const at = [0, 1, 2].map((i) => e.nodes.reduce((sum, n) => sum + m.nodes[n][i], 0) / 8);
    const inside = core && at.every((v, i) => v > core.box[0][i] && v < core.box[1][i]);
    e.type = "Hex20";
    delete e.material;
    e.props = { orthotropic: [...(inside ? grid(core.share) : solid), ...turn] };
    e.nodes = [...e.nodes, ...EDGES.map(([a, b]) => centre(e.nodes[a], e.nodes[b]))];
  }
  const low = Math.min(...m.nodes.map((n) => n[0]));
  const faces = Object.values(m.groups).flat();
  const on = (test) => faces.filter((f) => f.every((n) => test(m.nodes[n])));
  const flat = (f) => f.every((n) => m.nodes[n][2] === m.nodes[f[0]][2]);
  const top = faces.filter((f) => flat(f) && !m.elements.some((e) => f.every((n) => e.nodes.slice(0, 8).includes(n)) && e.nodes.slice(0, 8).some((n) => m.nodes[n][2] > m.nodes[f[0]][2])));
  const whole = (f) => [...f, ...[0, 1, 2, 3].map((i) => centre(f[i], f[(i + 1) % 4]))];
  m.groups = { held: on((n) => n[0] === low).map(whole), top: top.map(whole), middle: on((n) => n[1] === half).map(whole) };
  m.supports = [{ group: "held", values: [0, 0, 0] }];
  if (half) m.supports.push({ group: "middle", values: [null, 0, null] });
  m.loads = [{ kind: "force", group: "top", vector: [0, 0, -force] }];
  const r = solve(m, wasm);
  const sag = Math.max(...r.U.map((u) => Math.hypot(u[0], u[1], u[2])));
  const balance = r.R.reduce((sum, v) => sum + v[2], 0);
  if (Math.abs(balance - force) > 1e-6) throw Error(`holds ${balance} N of ${force}`);
  return { boxes: m.elements.length, sag, stress: around(m, r, look) };
}

const bar = [[[0, 0, 0], [100, 10, 10]]];
const thick = [[[0, 0, 0], [100, 20, 20]]];
// An arm with another across its end: it twists.
const crank = [[[0, 0, 0], [80, 10, 10]], [[70, 10, 0], [80, 50, 10]]];
// 20 mm wide, of which the half up to the middle is worked out: GFEM takes no more bricks than that.
const bracket = [[[0, 0, 0], [8, 10, 60]], [[8, 0, 32], [64, 10, 40]]];
const core = (share) => ({ share, box: [[2, 2, 2], [98, 18, 18]] });
const skins = [[2, 98], [2, 18], [2, 18]];
const ups = { flat: [0, 0, 1], upright: [1, 0, 0], side: [0, 1, 0], tilted: [1, 0, 1], oblique: [1, 2, 3] };
const cases = [];
for (const [way, up] of Object.entries(ups)) {
  cases.push([`bar ${way}`, { boxes: bar, up, look: [50, 5, 10] }, 2.5]);
  cases.push([`crank ${way}`, { boxes: crank, up, look: [40, 5, 10] }, 2.5]);
  // The two halves are alike only with layers that are, too.
  if (way !== "oblique") cases.push([`bracket ${way}`, { boxes: bracket, up, look: [8, 10, 40], middle: 10 }, 2]);
}
for (const way of ["flat", "upright", "side"]) cases.push([`infill ${way}`, { boxes: thick, up: ups[way], core: core(0.25), planes: skins, look: [50, 10, 20] }, 5.4]);

for (const [name, part, size] of cases) {
  const [rough, fine] = [2 * size, size].map((s) => run(part, s));
  console.log(name.padEnd(18), String(fine.boxes).padStart(5), fine.sag.toFixed(4), fine.stress.toFixed(4), `(${[rough.sag / fine.sag, rough.stress / fine.stress].map((v) => (100 * (v - 1)).toFixed(1)).join(" and ")} % with boxes twice as big)`);
}
