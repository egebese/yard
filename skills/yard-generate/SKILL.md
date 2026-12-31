---
name: yard-generate
description: 'Use to turn words or a picture into a printable 3D model in Yard with fal: figures, animals, ornaments, sculpted or organic shapes, then clean it up and combine it with exact parts. Costs fal credits. Triggers: "bundan 3D model yap", "resimden model", "figür", "heykel", "biblo", "generate a model", "image to 3D". Not for anything with exact dimensions (see yard), and not for images or models outside Yard (see genmedia).'
---
# Models from words and pictures in Yard

```sh
yard image "a chubby cat sitting, simple forms"      # a picture made to be modelled
yard image "make it stand on a round base" --from cat-1a2b3c.png
yard model cat-1a2b3c.png --height 60                # tripo; or --engine hunyuan / trellis
```

Both spend the user's fal credits. Run them only when the user asked for a generated picture or model, one at a time, and show the picture before making the model unless they asked for the whole way. Their own photo works as well: `yard model photo.jpg --height 80`.

A good picture shows one whole object from slightly above, chunky, with a flat base and nothing thin or loose; Yard adds that to the prompt unless `--plain`. Fix the picture before paying for the model: a model never gets better than its picture.

`yard state` shows a running job. If the user opened another project meanwhile, the result waits in the assets of the one that asked. A failed job says why; don't repeat it unchanged.

## Afterwards

The model arrives as a solid mesh at the height given.

1. `yard render` from all sides: the back is made up.
2. `yard check`. Small contact with the bed: `--fix` slices a flat foot. Overhangs under chins and arms: print with supports, or lean it back.
3. Combine it with CAD objects in a group: a flat base, a bore, a slot, a name plate. Fillets and chamfers work on CAD bodies only, so round those before joining.
4. Slice as in yard-print; `--supports` is usual here.
