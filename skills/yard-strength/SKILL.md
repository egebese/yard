---
name: yard-strength
description: 'Use when a printed or built thing in Yard has to carry, hold, hang or take a pull: works out what it may carry from what it is, what it is for, the weight, filament, layer direction, walls and infill, how long, how warm and what happens if it breaks, then says what to change and which trial proves it. Also takes away what a part does not need for its weight. Triggers: "hafiflet", "daha az plastik", "lighter", "kaç kilo taşır", "taşır mı", "dayanır mı", "kırılır mı", "ne kadar ağırlık", "sağlam mı", "yük testi", "hangi filament daha sağlam", "kaç duvar", "dolgu yüzde kaç olsun", "how much weight", "strong enough", "load test", "weight capacity", hook, bracket, shelf, handle, mount that bears weight. For tipping, falling and moving parts see yard-simulate; for slicing see yard-print.'
---
# What may it carry?

Yard rates a part by its own standard: the kg it may carry **in its use**. Tool `load`, or `yard test load`. The method, the numbers and what they were checked against: `STRENGTH.md` in Yard's repository. Never work a rating out by hand and never divide a breaking load into one.

## 1. Settle the use

From what the user said and what the thing is. Ask, in one message, only for what changes the answer and cannot be guessed: mostly the weight. Say what you assumed.

| | Choose |
| --- | --- |
| Weight | The heaviest it will meet, not the usual. Coat 3 kg, full backpack 10, laptop bag 5, headphones 0.4, a metre of books 30, a pull by hand 15. **Double** what is hung on with a swing or put down hard. Shared by two brackets: 0.6 of it each |
| `lasts` | `always` when in doubt. `hours`: a bag for the day. `moments`: a push, a tool. `often`: handles, levers, switches |
| `warmth` | Room 25, sunny window or beside a heater 40, parked car 70, on a warm device: its temperature |
| `stakes` | `little`: print another. `normal`: a mess. `high`: a monitor, glass, a toe under it. `people`: anything overhead or that someone leans on, climbs, rides or is held by; children's things, lifting. That is never rated: say so and name a bought part instead |

## 2. Set it up

- `material` on the part, and its `print` turn, as it will really be printed. `ids`: the part alone, or the parts that hold together.
- Slice as rated: the default is `--for strong` (6 walls, 25 %). Another choice is given to both commands.

| Thing | `--hold` | Where the weight goes (`--at`, `--foot`) |
| --- | --- | --- |
| Hook, wall holder, bracket | `screws` | In the crook or on the arm; foot: width of the strap. A shelf bracket: two thirds out |
| Ceiling hook | `screws` | In the crook |
| Board, tray, stand | `bottom` | Whole top, or the middle for one thing |
| Handle, lever | `screws` | The grip, foot 80, `--toward` the pull |
| Clamped to a table | the clamped side | At the far end |
| Imported model | its screw holes as points: `4,0,40;4,0,78` | As above |

`screws` needs the holes as cylinders with `hole` in the part. A side means glued fast: right for glue and clamps, too kind to screws.

```sh
yard test load --ids hook --kg 3 --at 0,-24,8 --foot 15 --hold screws --lasts hours --warmth 25 --stakes normal --for strong
```

A thing used in several ways (a hook that is also pulled sideways): one test for each, the lowest counts.

## 3. Read the answer

- **OK / ONLY IF THE WEIGHT CAN NOT MOVE / NOT ENOUGH / NOT RATED** is the verdict, with the kg it is rated for. Safety, time and poor printing are already in it: once it reaches the weight, stop. Twice the rating is wasted plastic and hours, so make it lighter again.
- **OK** covers the place you gave and the few listed under "also tried", nothing else. Any other place or way the weight could plausibly get (a second arm, the middle of a thin floor, a sideways pull) needs its own test with `--at` and `--toward`; the lowest counts. Never tell the user it holds wherever the weight goes: say where it was tested.
- **ONLY IF THE WEIGHT CAN NOT MOVE**: it holds where the weight was put, not at another place tried. That is no yes, and no trial is named. Take the lower kg as the rating, or make that place strong enough and test again. A lip keeps a bag in, but someone will hang it on the tip.
- **"first gives way at"** is a short pull on a poor and on a good print. Only for you: where and how it breaks. Never tell it as what the part holds.
- **Screws**: the newtons each must hold (10 N ≈ 1 kg). Compare with what the anchor's maker states for that wall. One may take nearly all of it.
- **"slender parts bow out"**: a strut or post gives way sideways. Shorter, thicker, or tied to its neighbour; stronger plastic does not help.
- Notes are part of the answer: a sharp inner corner, a plastic too warm.
- "bends … in the end" in mm: is that still fine for its use?

## 4. Enough, with much to spare? Make it lighter

`lighten` (`yard lighten`, the same words as the load test) takes away what a flat printed part does not need: hooks, brackets, arms, side plates. It takes about a minute, changes nothing without `apply`, and is one undo step.

```sh
yard lighten --ids bracket --kg 3 --hold screws            # says what it would save
yard lighten --ids bracket --kg 3 --hold screws --apply
```

- First the shape and the load test as above: it wants a part that is `OK` already, and one part at a time.
- Give it the **true** weight and use, not less: what is left is just enough for that. Say so, and that nothing else was looked at.
- Others touch it, or something slides along it? `--outline`, so openings are only inside. Is it leaned on, or pulled another way, too? Then test the lighter part for that as well, before the user prints it.
- "nothing to spare" is an answer: a part of 8 mm is all walls already. Thinner or fewer walls save more there.
- Show it (`render`, `show`) before you apply it to something the user designed by eye: it looks different.

## 5. Not enough? In this order

1. **Lay it so the load runs along the layers.** Costs nothing. The list "other ways to make it" has the edit and the kg.
2. **Shape**, at the weakest place it names: shorten the arm; make it thicker, by √(asked ÷ rated), as strength grows with thickness squared; round inner corners by half the thickness; a rib under the arm; a third screw above.
3. **Walls, then infill**: up to 6 walls, then solid. Grid infill bears almost nothing sideways.
4. **Filament**: start from what is loaded or PETG, which anyone can print. ASA for warmth and sun. PC only when shape, walls and PETG do not get there, or the user has it: it needs a closed, hot printer and dry filament; say so.

Test again after each change. Still short: say that this should not be printed, and what to buy or make of wood or metal.

## 6. Tell the user

Lead with the verdict and what it is for: "3,5 kg'a kadar uygun: PETG, yan basılmış, 6 duvar, oda sıcaklığı, sürekli asılı". Then: what to slice with, and the trial: **"hang 7 kg on it for a day, with nothing dear beneath, before you use it"**. It passed when nothing cracked, whitened or loosened and it sprang back. Look again after a month, and throw it away when it shows any of these.

Say once that it is an estimate that the trial decides. Offer to note the trial's outcome with the print (`update_print`).

## What it does not know

Blows and drops, threads and inserts, glue, the wall, snap-fits (they are judged by how far they bend), solvents, a cold or moist print. Fibre-filled filament counts as its plain plastic. TPU only for how it bends a little. Say so when one of them matters here, and rely on the trial.
