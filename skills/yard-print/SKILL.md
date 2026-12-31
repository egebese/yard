---
name: yard-print
description: 'Use to get parts of a Yard project printed, from the check to the finished part: turn them the right way, pick tolerances, screws and inserts, slice with Bambu Studio, compare with what is in the printer, hand over to Bambu Connect, follow the print, find out why one failed, or export STL/3MF/STEP. Triggers: "yazıcı ne yapıyor", "baskı bitti mi", "baskı bozuldu", "filament yeter mi", "yazıcıya gönder", "bastır", "baskıya hazırla", "dilimle", "kaç saat sürer", "kaç gram", "print hatası", "destek gerekir mi", "will it print", "slice", "G-code", "STL/3MF ver", tolerance, overhang, support. For making or editing the parts see yard; for how strong they are see yard-strength.'
---
# Printing from Yard

## Order

1. `yard state`. Give every top-level object its `print` setting first: `{"apart":[x,y,z]}` for parts of an assembly (degrees from the part's own shape, its side with the largest flat area down), `"never"` for bought things and boards. Without it the check complains about how things stand in the scene.
2. `yard check` until nothing but notes is left, or say why a warning is fine. `--fix` applies the safe fixes: read the list before, it moves and groups objects.
3. `yard slice` for time and grams. Give the user these, not estimates of your own.
4. Look at a part the way it prints when it matters: `yard render --ids PART --overhang`.
5. In a crowded scene the user can see just the printed parts: `P`, or "Only what prints" in the Print tab. It changes the view only.

```sh
yard slicer                      # printers, materials and qualities by name
yard slice --ids a,b --for strong --copies 2
```

Say what it is for and leave the rest to Yard: `--for draft` (try a fit), `everyday`, `strong` (carries weight), `fine` (to be looked at) sets quality, infill and walls; supports and brim come on where the parts need them, and the material is the parts' own. The answer names the settings and, as notes, why. A note with "avoid it with" has edits that do away with the supports, mostly turning the part: prefer that, unless the side it lies on matters, then slice again. `--material`, `--quality`, `--infill 40`, `--walls 4`, `--supports=false`, `--brim=false` overrule it.

Each plate is listed with its time, weight and parts. A warning that parts are "not in the G-code" means the bed had no room: slice them apart. The file lands in the project's `exports/` and the next slice of the same objects replaces it: copy what the user is to keep. `--open` shows it in Bambu Studio, from where the user sends it to the printer; only when asked. One material per slice: colours are chosen in Bambu Studio.
`yard export 3mf|stl|step` when they want the model instead; STEP holds CAD bodies only.

## To the printer and back

Tools `printers`, `preflight`, `send_print`, `prints`, `update_print` (in the app, and in the Print tab for the user).

1. `printers`: what is loaded and what it is doing. No printer there: the user adds it in the Print tab with the access code from the printer's LAN page. Never ask for that code in the chat.
2. Choose the slice's material from what is loaded, or say which spool has to go in.
3. `preflight` with the slice's id and the printer's serial. `stop` items: solve them first. `look` items only the user can see (plate empty and clean, spool runs freely): ask them.
4. `send_print` only when the user asked for this print. It opens the file in Bambu Connect (or Bambu Studio); the user presses Print there. Yard reads the printer but cannot start, pause or stop it: say so instead of promising.
5. The record follows the printer by itself while Yard runs. After a print, ask how it came out when it matters, and keep the answer with `update_print`: the next slice of the same part starts from it.

**A failed print:** read the record and the printer's errors, then ask for a photo or what it looks like. Usual causes, in this order: did not stick (plate dirty, small contact, no brim), supports missing, spool tangled or empty, moist filament (PETG and nylon: strings, popping), too fast or cool for tall thin parts, warping of large flat ones. Change one thing at a time and say which.

## Rules of thumb (FDM, 0.4 mm nozzle)

- Walls 1.2 mm or more, 2–3 mm where they carry load; multiples of 0.4 print cleanest. Letters: strokes 0.8 mm or more, 0.6–1 mm raised or cut.
- Clearance per side: 0.1 press fit, 0.2 snug, 0.3 sliding, 0.4 loose. Round holes come out about 0.2 mm small.
- Up to 45° from vertical needs no support, bridges up to about 20 mm are fine. A 45° chamfer instead of a flat ledge saves the support.
- Chamfer bottom edges 0.4–0.8 mm (elephant's foot), fillet the vertical ones.
- Layers split along Z: lay the part so the load runs along them.
- Long flat parts warp: round their corners, use a brim.
- PLA creeps under steady load and softens near 55 °C. PETG for clamps, rails and anything beside a warm device, ASA outdoors.

## Screws

- Through holes: M3 3.4, M4 4.5, M5 5.5 mm. Self-tapping into plastic: thread diameter less 15 %.
- Heat-set inserts M3: 4.0 mm hole, 5–6 mm deep, 1.6 mm wall around.
- Printed threads from M6 up, `clearance` 0.4 in the hole.
- Blind holes: head side thickness + engagement must be longer than the screw, with 1 mm to spare. Work it out for every screw you list, or it bottoms out before it clamps.

## Telling the user

Which file, how many of each, material, time and grams, in a short table. A part changed after it was sliced: say that the old file is void. Nothing here was printed: say which fit to try first, and offer a small test piece for tight ones.
