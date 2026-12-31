# Editing a Yard scene

`yard do '<edit>'` or `yard do '[<edit>, …]'`: JSON, applied completely or not at all, one undo step. Long lists go through standard input (`yard do <<'E'`).
Millimetres and degrees. Z is up, the bed is z = 0, x is right, y is back; the bed's middle is the origin.
Every dimension takes a number or an expression over parameters: `"wall*2 + 0.4"`. Operators `+ - * / % ^`, functions `min max abs sqrt floor ceil round sin cos tan asin acos atan` (degrees), `pi`.

## Edits

```json
{"op":"param","name":"wall","value":2.4,"note":"six 0.4 mm lines"}
{"op":"add","node":{"id":"base","name":"Base","shape":{"kind":"box","size":[60,40,"wall"]},"pos":[0,0,0]}}
{"op":"set","id":"base","patch":{"shape":{"size":[70,40,"wall"]},"color":"#4a90d9"}}
{"op":"group","ids":["base","hole-1"],"id":"plate","mode":"union"}
```

| op | fields |
| --- | --- |
| `add` | `node`: `id`? `name`? `parent`? (a group's id) `pos`? `rot`? `scale`? `hole`? `print`? `material`? `weight`? `color`? `shape` `mods`? |
| `set` | `id`, `patch`: a JSON merge patch on the node (`yard show ID`); arrays replace whole, `null` resets; also `hidden`, `locked` |
| `remove` | `ids` |
| `duplicate` | `ids`, `by` [x,y,z] |
| `move` | `ids`, `by`, in world directions |
| `rotate` | `ids`, `axis` "x"/"y"/"z", `deg`, `about`? world point (default: their middle) |
| `group` | `ids`, `id`? `name`? `mode`? `union` (default), `intersect` or `assembly` (parts stay separate, each in its own colour) |
| `ungroup` | `id` |
| `reparent` | `id`, `parent` (group or null), `index`? |
| `align` | `ids`, `axis`, `to` "min"/"center"/"max": lines the others up with the first |
| `drop` | `ids`: sets them down on the bed |
| `param` | `name`, `value` (null deletes), `note`? |
| `dim` | `dim`: `{"id":"d1","view":"front","a":[x,y,z],"b":[x,y,z],"offset":8}`: a dimension on the drawing between two world points |
| `remove_dim` | `id` |
| `motion` | `motion`: how something moves, see Motion; replaces the one with its id |
| `remove_motion` | `id` |
| `printer` | `patch`: `name bed[x,y,z] nozzle layer overhang material density` |
| `rename` | `name` of the project |

A node is built in this order: `shape`, `mods` in list order, `scale`, `rot` (about X, then Y, then Z), `pos`.
**Holes**: a node with `"hole": true` is cut out of the group it is in, after the group's solids are fused. So: add the solid, add the hole shapes, group them. Let holes poke 1 mm out of the faces they open. Groups nest.
**Printing**: a top-level object is printed where it stands on the bed. When the scene shows something put together, say so per object: `"print":{"apart":[180,0,0]}` prints it by itself, set down on the bed and turned by these degrees about X, Y, Z from its own shape (its `rot` in the scene does not matter); `"print":"never"` is for bought parts and scenery. `yard check`, `yard slice` and STL/3MF export follow it; `null` goes back.
**Motion**: drawers, lids and arms, without changing the scene: `{"op":"motion","motion":{"id":"pull","name":"Drawer","ids":["tray","front"],"kind":"slide","axis":[0,-1,0],"from":0,"to":230}}`. A `turn` has `at`, a point on its axis, and degrees. 0 is as modelled and lies between `from` and `to`. Each object belongs to one motion; `"on":"lift"` lets another motion carry this one, `"held":true` is for joints that stay where they are put (a knob, a tight fit). Objects inside a group move by themselves only if the group is an `assembly`. `yard simulate` tells how far each gets and what it hits, `yard render --pose pull:120` shows it.
**Material and weight**: `"material":"birch-plywood"` (`pla petg abs asa nylon pc tpu birch-plywood mdf pine oak aluminium steel acrylic glass`; default: the group's, else the printer's) and `"weight":2.5` in kg for bought things. `yard test load|tip|fall` use them. `locked` objects are scenery in the tests.

## Shapes

Centred on x = y = 0, standing on z = 0, unless noted.

| kind | fields |
| --- | --- |
| `box` | `size` [x,y,z], `r`? vertical corner radius |
| `cylinder` | `d`, `h` |
| `cone` | `d1` bottom, `d2` top, `h` |
| `tube` | `od`, `id`, `h` |
| `sphere` | `d` |
| `torus` | `d` centre line, `t` thickness |
| `prism` | `sides`, `flats` (across flats), `h` |
| `wedge` | `size`: full height at -y, zero at +y |
| `extrude` | `sketch`, `h` |
| `revolve` | `sketch` (x = radius ≥ 0, y = height), `angle`? |
| `sweep` | `sketch`, `path` [[x,y,z],…], `bend` corner radius |
| `loft` | `sections` [{`z`,`sketch`},…] bottom up, one outline each, `ruled`? |
| `text` | `text`, `size` capital height, `h`, `font`? file path |
| `thread` | `d`, `pitch`, `h`, `clearance`? (as a hole for FDM: 0.4): M3 0.5, M4 0.7, M5 0.8, M6 1, M8 1.25, M10 1.5 |
| `mesh` | `asset`, `stretch` [x,y,z] (use `yard import`) |
| `step` | `asset` (use `yard import`) |

A `sketch` is `{"loops":[…]}`; an outline inside another is a hole in it. Outlines:

```json
{"type":"rect","at":[0,0],"size":[40,20],"r":3}
{"type":"circle","at":[10,0],"d":5}
{"type":"polygon","sides":6,"flats":8,"rot":30}
{"type":"slot","at":[0,0],"len":20,"d":5,"rot":90}
{"type":"path","pts":[{"x":0,"y":0},{"x":30,"y":0,"r":4},{"x":30,"y":20},{"x":0,"y":20,"via":[15,28]}]}
```

A path closes by itself. `r` rounds a corner between straight lines; `via` makes the segment arriving at the point an arc through it.

## Changes (`mods`)

```json
{"type":"fillet","r":2,"edges":"vertical"}
{"type":"chamfer","d":0.6,"edges":"bottom"}
{"type":"shell","t":2,"open":"top"}
{"type":"array","count":4,"step":[20,0,0]}
{"type":"polar","count":6,"axis":"z","angle":360}
{"type":"mirror","axis":"x"}
{"type":"trim","axis":"z","at":10,"above":true}
```

Edges: `all`, `vertical`, `top`, `bottom`, or `{"near":[[x,y,z],…]}`: the edge closest to each point, in the object's own space (`yard geometry ID` lists them; the user's picks are in `yard state`). Faces for `shell`: `top bottom left right front back none` or `near`.
Fillets, chamfers and shells need CAD bodies, not meshes. Fillet a group (after its holes are cut) rather than its parts. `polar` turns about the node's own origin: give the shape an offset by putting it in a group first.
