---
name: yard-workshop
description: 'Use when a Yard design is made of boards, plywood, MDF, metal or acrylic that someone cuts, and for technical drawings of any part: furniture, shelves, desk setups, cut lists, screw lists, dimensioned PDF, DXF for laser or CNC. Triggers: "ahşap", "kontrplak", "kestireceğim", "kesim listesi", "marangoz", "mobilya", "raf", "teknik çizim", "ölçülü çizim", "vida listesi", "AutoCAD", "DXF", drawing. For printed parts see yard-print.'
---
# Boards, cut lists and drawings from Yard

## Designing

- Ask for or assume the stock first, and make its thickness a parameter: Turkish and European plywood is mostly 9, 12, 15 and 18 mm, and the real sheet is often 0.2–0.5 mm thinner.
- Few parts, straight cuts, repeated sizes. Every notch costs money at the saw. Inside corners from a router have a radius: draw them with `r` 4 or more.
- Screws into the edge of plywood: 4×40, drilled first, 60 mm or more from the corner. Into its face from one side: length at most thickness − 3 mm plus what is fastened. Two sides of one board: stagger by 15 mm or more.
- 3 mm around things that already exist (a monitor's foot, a cable), 1–2 mm per side for drawers.
- Set each board's `material` (`birch-plywood`, `mdf`, `pine`, `oak`, `steel`, `aluminium`, `acrylic`) and `"print":"never"`. Test shelves with `yard test load` (yard-strength), tall or front-heavy things with `yard test tip` (yard-simulate).

## Drawings

One sheet per different board, flat, with every cut dimensioned:

```sh
yard do '{"op":"dim","dim":{"id":"notch","view":"top","a":[-45,120,100],"b":[45,120,100],"offset":8}}'
yard drawing pdf --ids shelf --views top,front --sheet a3 --no-hidden
yard drawing dxf --ids shelf --views top      # true size, for the saw or laser
```

- Outer sizes and hole diameters come by themselves; notches, hole positions and slots need a `dim` each, between two world points, in the view that shows them in true size. Dimensions belong to the document and show on every sheet of that view: with several boards make a separate project ("… çizimler"), one board at a time, so the scene the user works in stays clean, and switch back afterwards.
- Chain dimensions so they add up to the outer size, and check that they do.
- The sheet's name and material come from the board. `--scale 0.25` is 1:4.
- The path printed at the end is in the project's `exports/`; the next drawing of the same thing replaces it, so copy each one to the user's folder under a clear name.
- Look at every sheet before handing it over: turn the PDF into a picture (`sips -s format png in.pdf --out out.png`) and read it.

## The lists

Yard has no list of its own: `yard state` gives the sizes. Write them out:

| Part | Size, mm | Pieces | Cuts |
| --- | --- | --- | --- |

Length × width × thickness, the grain along the first. Count mirrored parts as one only when turning the board over really gives the other. Then the hardware: what, how many, where. Work out each screw's length from what it goes through, and leave none out.

## Before anyone cuts

Say in one short list which real things the user has to measure first, with the number you assumed, and what changes if it differs. A design that replaces an earlier one: say which old drawings are void. Ask before deleting them.
