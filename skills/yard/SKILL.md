---
name: yard
description: 'Use to open, design or edit anything in Yard, the parametric 3D editor for macOS: parts, enclosures, brackets, stands, threads, whole assemblies, or going back to an earlier version. Triggers: "Yard", "yard aç", "3D baskı", "parça tasarla", "geri al", "önceki sürüm", a message ending in "[Yard: …]". A new thing that must fit something real (box, hook, holder): yard-make. Printing and slicing: yard-print. Things that carry weight: yard-strength. Things that move or could tip: yard-simulate. Boards, cut lists and technical drawings: yard-workshop. Sculpted shapes from words or a picture: yard-generate. Changing Yard itself: yard-dev. Not for game assets, film renders or Blender scenes.'
---
# Yard

A parametric CAD scene shared live with the user: they drag and draw in the editor, you edit with the `yard` command, both see every change at once and share one undo history. Answer in the user's language, in plain words; they look at the editor, not at commands.

**MCP or command:** when Yard's MCP tools are there (`state`, `help`, `edit`, `check`, `render`, `show` … on the server `yard`), use those: inside the Yard app always. Otherwise use the `yard` command. Both do the same things: `yard do` is the tool `edit`, `yard help-ops` is `help`, `yard show ID` is `object`, `yard point` is `show`, `yard test load|tip|fall` are `load`, `tip`, `fall`; the rest have one name. The skills write the commands.

```sh
yard open            # shows the editor in the Yard app; starts everything that is needed
yard state           # objects, sizes, errors, parameters, what the user has selected
yard help-ops        # every shape, change and edit, with examples: read it before the first edit
yard do '[…]'        # edit; prints the resulting sizes and any error
yard check           # will it print?
yard render -o /tmp/yard.png --view iso   # then read the picture
yard render -o /tmp/place.png --place auto   # the design standing on a desk, or in a warehouse beside a person: to show its size
```

## Working

1. `yard state` first, every time: the user may have changed things since you last looked. Their selection and picked edges are listed; "this", "bunu", "şu kenar" mean those. Work in the open project; `yard new "Name"` only for a new, unrelated thing.
2. Settle the dimensions that must fit something real. Use the ones given; look up the maker's data for bought things (phones, monitors, bolts, bearings); ask only for a measurement nobody but the user can take. Say which sizes are looked up, which are read off pictures and which are assumed, and have the user measure those before anything is cut or printed.
3. Put the dimensions that matter into parameters (`width`, `wall`, `clearance`) and build from them, so the user can turn them later. Give objects meaningful ids and names, in the user's language.
4. **Let the user watch it grow.** They sit before the editor, which plays every edit list step by step as it arrives. So send each part as soon as it is settled, one `yard do` list with a `--label` per part, in the order one would build it: body first, then holes, then edges. Not the whole design at the end of a long think. Say in a few words what comes next before you send it. Each list is one undo step. Change existing objects with `set`; don't delete and rebuild what the user has touched, and leave objects you weren't asked about alone.
5. Read the printed sizes and `!` errors. Then look: `yard render` from iso and from the side that matters, `--clip x:0` to see inside, `yard geometry ID` for exact edges and faces.
6. More than about 50 edits: write a script that prints the JSON list, keep it beside the project, and pipe it into `yard do`. Rebuilding is then one command.

7. Show what you talk about: `yard point` (tool `show`) selects and frames objects, opens a panel, hides what is not printed or moves a drawer in the user's editor, without changing the project. To show how something looks in use or how big it is, `--place desk|wall|warehouse|auto` opens the Scene view, a furnished place at true size: never model a wall or a table for that. Use it once per answer at most, when it helps them see it; otherwise leave their view alone.

Don't switch projects unasked, and don't export unasked.

## Putting things together

A scene that shows several parts, some bought, some made:

- Bought things and scenery: `"print":"never"` and a `weight`; `locked` if they are only surroundings.
- Parts that print by themselves: `"print":{"apart":[x,y,z]}`. Boards and metal: `material` and `"print":"never"`.
- Parts made of several shapes: `union` groups. Things that belong together but stay separate: `assembly` groups.
- Leave real gaps: 0.2–0.4 mm between parts that slide, and no overlaps. Two parts that overlap as modelled are not checked for collisions, and `yard simulate` warns about them.
- Screws from both sides of a thin board must not meet inside it: stagger them.

## Undo, earlier versions

`yard undo` and `yard redo` take back anyone's last step, the user's too: only when asked, or for your own last step. Steps survive closing the project and the server (the last 200).
`yard versions` lists the versions Yard keeps by itself, one per 20 minutes of work; `yard restore ID` goes back to one, and undo brings the present scene back. Say which version you mean by its age before restoring.

## When it does not answer

- "Connection lost" in the editor: any `yard` command starts the server again and the editor reconnects by itself; else reload it (⌘R).
- `yard stop` stops the server. The project is saved after every change.
- Projects are folders in `~/Yard`: `scene.json`, `assets/`, `exports/`, and `.history/`, which must not be touched. A `scene-damaged-….json` beside them means Yard went on from the latest version it had: tell the user.
