---
name: yard-simulate
description: 'Use to make things in a Yard scene move and to test them: drawers, lids, hinges, arms and sliders, what they hit, how far they open, whether something tips over, falls, slides, or wobbles when touched. Triggers: "sallanır mı", "titrer mi", "titreşim", "wobble", "vibration", "natural frequency", "simülasyon", "nasıl açılıyor", "çarpıyor mu", "sığıyor mu", "devrilir mi", "düşer mi", "hareket ettir", collision, tipping, drop test. How much weight something carries: yard-strength. For modelling the parts see yard.'
---
# Moving and testing in Yard

The user sees all of this under Simulate in the editor: sliders, Play all, and the tests. Put the motions into the project so they can try them.

## Motions

```json
{"op":"motion","motion":{"id":"drawer","name":"Drawer","ids":["tray","front"],"kind":"slide","axis":[0,-1,0],"from":0,"to":230}}
{"op":"motion","motion":{"id":"lid","name":"Lid","ids":["lid"],"kind":"turn","axis":[-1,0,0],"at":[0,60,40],"from":0,"to":110}}
```

0 is as modelled and lies between `from` and `to`. `at` is a point on the hinge's axis; the right-hand rule tells the way (this lid is hinged at its back and opens upwards). Look at a pose before trusting the sign. `"on":"mast"` lets another motion carry this one; `"held":true` for joints a knob or tight fit keeps in place. Everything that moves along belongs in `ids`: the drawer's front, its screws, what lies in it.

`yard simulate` answers per motion how far it gets, what it hits and what it passes closely. Then look: `yard render --pose drawer:120,lid:45`.

- "hits X at 189 mm": decide with the user whether X gives way (a keyboard is moved aside) or the design changes. To see beyond, hide X, simulate, show it again.
- "overlap as modelled, NOT looked for": a real collision between these two goes unseen. Pull them apart in the model by the true gap.
- Each motion is tried with the others at rest. `yard simulate drawer:120` puts one elsewhere first: try the combinations that matter, like the screen lowered while a drawer is open.

## Tests

```sh
yard test tip --ids shelf,side-l,side-r,drawer --pose drawer:180 --kg 3 --at 0,-250,60
yard test fall --push 20 --toward 0,1,0 --at 0,0,400
```

Before the first: every board and bought thing has its `material` or `weight`, else it counts as the printer's plastic. `locked` objects are the surroundings.

- **Load**, what something may carry, has its own skill: yard-strength.
- **Shake** (tool `shake`, `yard test shake`) tells how a thing swings when it is pushed and let go: how far, how many times a second, how soon it is still. For monitor arms, camera and phone holders, lamps, shelves. Give what it carries (`kg`), where that is fixed (`at`, `foot`), and its centre of gravity (`centre`): a camera's is above its mount, a screen's in front of its arm, and that lever counts as much as the weight. `hold` as for the load test.

```sh
yard test shake --ids arm --kg 0.6 --at 0,-120,80 --foot 30 --centre 0,-120,115 --hold screws
```

  Below 10 swings a second, steps and typing keep it going. What helps, best first: bring the weight nearer to what holds it, brace it across the way it swings (`towards`), make it thicker that way (twice as thick: eight times as stiff), a stiffer plastic (PLA before PETG). More infill hardly changes the pace, as it adds weight too. Test again and compare: the comparison is surer than the numbers. Three printed bars measured in a lab swung 3 to 25 % slower; how far prints sway was not measured, so give `sway` as an estimate that may well be exceeded, never as a limit. The wall or desk gives as well: say so. It says nothing about strength: that is the load test.
- **Tip** treats `ids` as one rigid thing standing on its lowest points. Name the `ids`: leave out what stands beside it and brackets that reach below its feet. Test the worst pose, full drawers included (`--kg`, `--at`), not only the tidy one. A motion that can't get to the pose is taken as far as it goes and a warning says so: quote that number.
- **Fall** lets things go. Joined, they hold together and move only by their motions; `--loose` lets every part fall by itself, bolts and glue do not exist then.

## Telling the user

Lead with the answer ("opens 179 mm, then meets the keyboard"). Give the pose and weights a number belongs to. Say that it is an estimate and which real thing to check. With anything near people, screens or dear things, advise a trial of the real thing and a fixing to the wall or desk.
