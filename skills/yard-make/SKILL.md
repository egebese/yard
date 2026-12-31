---
name: yard-make
description: 'Use when someone wants a useful printed thing that must fit something real and has not designed it yet: a box with a lid, a hook, a holder, stand, clip or bracket for a thing they own, from a sentence or a photo to STL/3MF. Asks for the sizes that matter, starts from tested recipes, checks, offers a small fit test. Triggers: "kutu yap", "kapaklı kutu", "askı", "kanca", "tutucu", "şuna göre bir şey yap", "ölçülü parça", "bunu duvara asmak istiyorum", "box for", "hook", "holder for". For editing what is already in the scene see yard; for figures and ornaments see yard-generate.'
---
# From a wish to a printed part that fits

Everything is drawn with Yard's own shapes: no fal, no credits. Read `yard` for how to edit and `yard-print` for tolerances.

## Order

1. **Understand.** Say in one sentence what you are going to make and how it is used: what goes in or on it, how heavy, where it stands or hangs, indoors, warm or wet.
2. **Sizes.** Ask once, in one message, for the few sizes only the user can take, and say how to take each ("the widest place, with a ruler or caliper"). A photo tells the shape, never a size, unless something of known size lies beside it in the same plane; even then the user confirms. Bought things: look up the maker's data. Choose everything else yourself and say what you chose.
3. **Draw** in a new project, or in the open one when it belongs there. Start from a recipe when one is near, else from nothing. Send it in a few steps with a `--label` each, so the user sees it grow in the editor. Every size that must fit is a parameter with a note.
4. **Check** with `yard check` until only notes are left, look at it with `yard render`, and slice for time and grams (`--for strong` when it carries weight). Something that carries weight: read yard-strength and rate it for that weight before you call it done. Something that opens: `yard simulate`.
5. **Fit test.** Offer the small piece first when a fit matters: a slice of the real part at its real size, a few grams. The user prints it, tries it and says "tight", "right" or "loose"; change the gap parameter by 0.1 mm per side and print the part.
6. **Hand over.** `yard export 3mf` (or `stl`) once the user says it is right, with `--ids` for the parts without the fit test. Say which way up it prints: the file has it right already.

Without an answer to a size that matters, draw with a usual one, call it assumed, and do not call the part ready.

## Recipes

Lists of edits in `recipes/` beside this file, every size a parameter: `yard do --label "Box" < recipes/box.json`, or read the file and pass its list to the tool `edit`. Then set the parameters, rename the objects in the user's language, and change what this case needs. They stand at the origin: `move` the finished groups apart when more than one is in a scene.

| Recipe | Ask for | Gives |
| --- | --- | --- |
| `box.json` | what goes in: `box_w`, `box_d`, `box_h` inside, with 1 mm to spare | Box with a push-on lid, a notch to open it, the rim as fit test (try the real lid on it) |
| `hook.json` | what hangs: its thickness for `hook_gap`, its weight | Wall hook for two countersunk 4 mm screws; prints on its side, so the load runs along the layers |
| `holder.json` | the thing's widest diameter `item_d`, how deep it should sit `cup_h` | Wall cup for something round, with a drain, two screws, a ring as fit test |

- Hook and holder: rate them held by their `screws` (yard-strength), like `yard test load --ids hook --kg 3 --at 0,-24,8 --foot 15 --hold screws`. As drawn, 20 mm wide of PETG and sliced `--for strong`, the hook is rated for 3.5 kg that always hang in its crook but 1.7 at its tip: call it a hook for 1.7 kg. Wider, thicker or solid for more.
- Then show it where it will be: `yard point --place wall` for a hook or a wall holder, `--place desk` for a box (tool `show`, field `place`).
- Something square in the holder: replace the cup and the bore with boxes that have `r`, keep the plate and the screws.
- PLA creeps under steady load: give hooks `"material":"petg"` and slice them `--for strong`. Fit tests: `--for draft`.
- Keep `box_r` at least `box_wall + 2.5`, or the lid's corners have no room.

Another kind of thing that worked out well and will be wanted again: offer to keep it as a recipe.
