# What a print may carry: Yard's standard

`yard test load` rates a part: the weight it may carry in its use, not the weight that breaks it.

```
rated kg = kg at which a poor print first gives way  ×  time  ×  warmth  ×  safety
```

It is a rule for designing, made from the published tests below. It is no certificate: the trial it names, on the real part in its place, decides. Nothing is rated that could hurt someone.

## 1. When does it first give way?

The part is cut into about 22 000 boxes that follow its flat faces and solved as linear finite elements (`crates/yard-physics/src/load.rs`, `grid.rs`, `plastic.rs`).

- **As it is sliced.** Walls, top and bottom are solid as thick as the slicer's profile says. The rest is infill with a stiffness of its own.
- **As it lies on the bed.** Across the layers the plastic is softer and weaker. Grid infill, Bambu's standard, stands at 45° to the bed's edges: it carries upwards and along its lines, and almost nothing across them.
- **As it is held.** `screws` clamps it around its screw holes under a head twice as wide as the hole; the wall behind pushes back but does not pull. Other sides are held fast, as if glued.
- **Two ways to break.** The plastic gives way (von Mises, against the strength along the layers), or the layers part (pull and slide between them, against the strength across). Infill is judged by what its walls carry.
- **Not at a point.** The stress is the mean within 2 mm of a place, 1 mm for parting layers: the theory of critical distances, which puts that length at 2.4 mm for printed PLA [1].
- **A poor print** has the data sheet's mean strength less two standard deviations. A thin skin over infill bears less than solid plastic: 0.72 of it up to 0.87 mm, all of it from 2.4 mm.

| Plastic | Stiffness along / across, MPa | Strength along / across, MPa | Poor print | Softens | From |
| --- | --- | --- | --- | --- | --- |
| PLA | 2580 / 2060 | 35 / 31 | −23 % / −20 % | 57 °C | Bambu PLA Basic |
| PETG | 1810 / 1540 | 34 / 23 | −24 % / −35 % | 69 °C | Bambu PETG HF, the weaker of its two |
| ABS | 2200 / 1960 | 33 / 28 | −18 % / −15 % | 87 °C | Bambu ABS |
| ASA | 2450 / 2120 | 37 / 31 | −17 % / −26 % | 100 °C | Bambu ASA |
| PC | 2110 / 1450 | 62 / 56 | −7 % / −7 % | 112 °C | Bambu PC |
| Nylon | 720 / 590 | 34 / 20 | −10 % / −20 % | 70 °C | Polymaker CoPA, moist; across and softening estimated |
| TPU | 10 / 7.4 | 15 / 12 | −10 % | 60 °C | Bambu TPU 95A HF, strength cut: it stretches too far for this method |

Infill, as shares of solid plastic at density *r*, from single cells worked out in full (grid, gyroid, cubic, 10 to 80 %):

| | Along its lines | At 45° to them | Upwards |
| --- | --- | --- | --- |
| Grid at 25 % | 0.13 | 0.005 | 0.23 |
| Gyroid at 25 % | 0.09 | 0.09 | 0.09 |

## 2. How long? (`lasts`)

Plastic under a lasting load gives way at a fraction of its strength. Every tenfold of time costs about the same share.

| | Share left | Why |
| --- | --- | --- |
| `moments` | 1 | What data sheets measure |
| `hours`, up to a day | PLA 0.56, others 0.58, PC 0.67 | On the line between a minute and a year |
| `always`, a year and more | PLA 0.2, PETG, ABS, ASA, nylon 0.25, PC 0.4 | PLA loses 14 MPa of about 100 per tenfold of time: half its strength for a day, a quarter for three months [2]. ABS broke after 20 h at 27.6 MPa and 1600 h at 16.5 MPa; 10 years: 10 MPa [3]. PC stood 76 % for over three months [2]. For PETG no test to breaking was found; it creeps evenly up to half its strength [4] and is taken like ABS |
| `often`, 100 000 times | 0.17 | Printed PLA: 10 % at 2 million times, slope 5.5, for 9 of 10 parts [5]; taken for all plastics |

A lasting load also doubles the bending (`sag_later`): PLA had 56 % of its stiffness left after a week [6].

## 3. How warm? (`warmth`)

A straight line from 1 at 23 °C to 0 where it softens. Within 15 °C of that nothing that stays is rated.

## 4. What if it breaks? (`stakes`)

| | Safety factor | |
| --- | --- | --- |
| `little` | 1.5 | It is printed again |
| `normal` | 2 | A mess; makers of plastics ask for 2 at least [7] |
| `high` | 4 | Something dear, a bruise |
| `people` | not rated | Overhead, climbing, children, vehicles, lifting |

Together a solid part of PETG that always carries may be used to 9 % of its strength, or about 15 % as a bent bar is reckoned; the usual guide for plastics says 10 to 25 % for lasting loads, half that where failure matters [8].

It must not bend further than 5 % of its size either.

Slender parts that are pressed bow out sideways before the plastic gives way. Where that would happen is worked out as for perfectly straight ones (linear buckling, [12]); a third of it counts, less what warmth and time take off its stiffness. A real strut is never straight, and how crooked prints are was not measured: the third is judgement.

The weight is also tried where it could slip to: at the ends of the part each way, furthest out, and where the part bends most. `Enough` means rated for the weight at all of these places; else it is `IfItStays`, and no trial is named. They are up to six samples on rough boxes, not every place: a weak spot between them goes unseen, so a load that could plausibly get elsewhere, or pull another way, needs a test of its own. Other ways to make a part are rated where it was put and at the worst of these places on the part as it is.

## 5. The trial

Creep can be shown in a day with more weight: `proof` is the weight that, borne for 24 hours, stands for the time asked, and never less than 0.75 of the safety factor. It passes when nothing cracked, whitened or loosened and it springs back.

## How far to trust it

| Checked against | Result |
| --- | --- |
| Beams and shelves by hand | Bending within 5 %, stress within 12 %, on the surface as well |
| A column held at its foot, by Euler's formula | Bows out within 5 % of it |
| Two other finite element programs, NGSolve and scikit-fem, on a solid bar held at one end | 0.376 mm to their 0.375, which is also the textbook's |
| A third one, [GFEM](https://github.com/gokayfem/GFEM), on solid PLA printed flat, upright, on its side and tilted: a bar, an arm that twists, an L-bracket | Bends within 1.1 % of it, whichever way the layers lie; stress within 2 %, but in the bracket's sharp inner corner 5 to 7 % less than it says |
| The same, a bar with 2 mm of skin around 25 % grid, the infill as one even stuff in both | Bending and stress within 0.5 % |
| Another program that knows nothing of Yard, every wall and line of infill in place, 0.5 mm bricks: L-bracket on a bolt | 0.71 mm to its 0.69 solid; 3.43 to 3.54 at 15 % grid; same weakest place |
| The same: wall hook on two screws | 0.167 mm to 0.167 solid; 0.221 to 0.235 at 6 walls 25 %; 0.433 to 0.423 at 2 walls 15 % |
| 30 kinds of hollow PLA bars, bent to breaking [9]; only the plastic's strength taken from their solid ones | 0.91 of the measured strength on average, 0.68 to 1.25 at the extremes. The skin's 0.72 was chosen on these bars |
| Upright PLA walls pulled apart between their layers, 22.8 MPa [14] | A solid poor print is taken to hold 24.8, which is 9 % too much for that filament, and one with infill 17.9. The safety factor has room for it; another filament may still need its own number |
| PLA tube bent across its layers, 576 to 684 N [10] | Gives way at 251 to 377 N |
| PLA L-bracket on a bolt, one wall: 280 N at 15 %, 457 N at 30 % infill [11] | First gives way at 64 to 102 N in both |

So the bending is right, bars come out near, and real shapes broke at 1.5 to 7 times what was foretold: plastic yields at the busiest place and hands the load on, and their filament was stronger than ours. The error lies on the safe side in all that was found, which is little: no published test of a printed PETG part with all its sizes was found, and none of Yard's own parts has been broken yet.

**Not in it:** blows and drops, threads, inserts, glue, the wall and its anchors, snap-fits, solvents (PC and ABS crack), sun, wet nylon beyond room moisture, bad layers from a cold or moist print. Filament with fibres is taken for its plain plastic.

`crates/yard-physics/tests/tests.rs` holds these comparisons. `gfem.cjs` beside it works GFEM's numbers out again. A change of a number here needs a source and those tests.

## Making a part lighter

`yard lighten` takes plastic away from a flat printed part and keeps what the weight needs. It looks for the stiffest shape with ever less plastic: every column of boxes through the layers gets a share of its stiffness, which moves to where it does most work (density method, [13]). The weight is put at all the places of the load test at once. Around what is held and pressed, and around other holes, plastic stays.

What comes out is made into openings with smooth edges and round corners, straight through the layers, so nothing needs supports. Struts are as thick as their walls fill, 3 to 8 mm; what is left standing loose is taken away.

**The search does not judge its own work.** The lightest shapes are built in the project's CAD from the very edits the user would get, checked for printing (one piece, no wall too thin), and rated by this standard like any other part. The first that is `Enough` is the answer. If it saves less than 10 %, there is none: the walls around an opening take plastic too.

It knows this weight at these places and nothing else. A part that is also leaned on, pulled sideways or touched by others needs those tests of its own, or `--outline`.

## Does it swing?

`yard test shake` pushes the thing where it gives most, lets go, and tells how far it swings, how many times a second, and how soon a tenth of that is left. It uses the boxes, layers and infill of the load test, and the weight of everything: of the parts with their infill, and of what stands on them, with its centre of gravity where that really is. What the weight presses against the wall stays there. The ways a thing swings by itself come from Lanczos' method.

- The push is 2 N unless told, a light touch. Twice the push, twice the swing.
- Each swing loses 0.8 to 2.5 % of what would stop it at once. That was measured on bars of PLA, PETG and ABS, where it was 0.8 to 2.5 % [15][16][17]; one study of ABS found [up to 6 %](https://www.frontiersin.org/journals/mechanical-engineering/articles/10.3389/fmech.2026.1966142/full). So the time until it is still is a range.
- Below 10 swings a second it is told that steps and typing can keep it going. People step 1.8 to 2.2 times a second, and with the overtones of that floors up to 9 or 10 Hz build up a swing [18][19].

| Checked against | Result |
| --- | --- |
| A steel bar held at one end, by the textbook: up and down, sideways, and its next bend | Within 1 % |
| The same with 20 kg whose centre is 40 mm beyond its end, by hand | Within 1.5 %, how fast and how far |
| Printed bars of 150 × 15 × 3 mm, struck in the lab [15], first and second bend | PLA 3 to 8 % quicker than it was, ABS 9 to 19 %, PETG 29 to 33 % |

**Expect a real print to swing slower than this says.** The three bars, one of each plastic, were 3 to 25 % slower. Only how fast they swung and how soon they were still was measured, never how far a push moved them. If all of that comes from plastic that is softer than taken here, with the same weight swinging, the slowest would give about 1.8 times as far (1.33²): an estimate, neither a measurement nor a limit. The wall, the desk, screws and joints are taken for firm; each that gives makes it slower still. It is an estimate for comparing shapes, and for seeing early that something will wobble. TPU is not followed.

## Sources

1. Ahmed, Susmel: static assessment of notched 3D-printed PLA, [eprints.whiterose.ac.uk/138308](https://eprints.whiterose.ac.uk/id/eprint/138308/)
2. Smit et al. 2010: time-dependent failure of amorphous polylactides, [PMC2805790](https://pmc.ncbi.nlm.nih.gov/articles/PMC2805790)
3. Sudbury Neutrino Observatory 1992: creep rupture of ABS, [SNO-STR-92-055](https://sno.phy.queensu.ca/sno/str/SNO-STR-92-055.pdf)
4. Viscoelastic creep of printed PETG, [Polymers 17, 2075](https://www.mdpi.com/2073-4360/17/15/2075)
5. Ezeh, Susmel 2019: reference strengths for printed PLA, [10.1002/mdp2.45](https://onlinelibrary.wiley.com/doi/full/10.1002/mdp2.45)
6. Flexural creep of printed PLA, [arXiv 2302.11240](https://arxiv.org/abs/2302.11240)
7. Covestro / Lanxess: Part and Mold Design, [guide](https://techcenter.lanxess.com/scp/americas/en/docguard/Part_and_Mold_Design_Guide.pdf?docId=77015)
8. Designing with Plastic: The Fundamentals, table 7.01, [guide](http://toolingworld.com/sites/default/files/designing_with_plastic.pdf)
9. Buss et al. 2026: flexural strength by infill, pattern and direction, [10.3390/jmmp10010021](https://doi.org/10.3390/jmmp10010021)
10. Kuznetsov et al. 2018: strength of PLA across layers, [10.3390/polym10030313](https://doi.org/10.3390/polym10030313)
11. Noor 2026: stress-guided infill in L-brackets, [Polymers 18, 2321](https://www.mdpi.com/2073-4360/18/19/2321)
12. Ferrari, Sigmund, Guest 2021: topology optimization with linearized buckling criteria, [arXiv 2101.02973](https://arxiv.org/abs/2101.02973)
13. Sigmund and others: density methods and their filters, [TopOpt, DTU](https://www.topopt.mek.dtu.dk/apps-and-software/efficient-topology-optimization-in-matlab)
14. Perez, Celik, Karkkainen 2021: strength between the layers of printed PLA, [PMC9828590](https://pmc.ncbi.nlm.nih.gov/articles/PMC9828590/)
15. Doğanay Katı 2026: modal analysis of printed ABS, PLA and PETG beams, [10.17714/gumusfenbil.1806539](https://dergipark.org.tr/en/download/article-file/5342927)
16. He, Fan, Khan 2026: damping of printed structures by infill, [10.1177/10775463251387454](https://journals.sagepub.com/doi/full/10.1177/10775463251387454)
17. Damping of ABS cantilevers by nozzle, infill and pattern, [Polymers 15, 257](https://www.mdpi.com/2073-4360/15/2/257)
18. Steel Construction Institute: Design of floors for vibration, [SCI P354](https://www.steelconstruction.info/images/5/5a/SCI_P354.pdf)
19. Vibrations of a low-frequency floor under various loads, [10.21307/acee-2021-034](https://reference-global.com/article/10.21307/acee-2021-034)

The strengths, spreads and softening temperatures are from the makers' data sheets. The straight line for warmth, the factors for `little` and `high`, the shares of nylon and TPU, and all numbers of wood, metal, acrylic and glass are judgement.
