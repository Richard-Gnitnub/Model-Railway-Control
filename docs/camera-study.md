# Maryport R13 · Pelmet camera study

[Home](../README.md) · [Open the SVG](maryport-r13-camera.svg) · [R13 track](../tools/tv-display/maryport-r13.svg) · [Bench proposal](accessories/README.md)

Start with the goods job. When 08317 withdraws into the headshunt, the
wagon should still be visible in the siding. A current detector can miss
that wagon if it draws no power. Can the cameras show the driver where
the wagon is and whether it still fouls the crossover?

![Proposed camera views A to D with thirteen spots, six sampled lines and a blind stretch of both return roads](maryport-r13-camera.svg)

Open the SVG directly to highlight each view with the mouse or Tab.
Hover over a spot or line for its purpose. The study uses the
[platform-loop timetable](r13-archive.md#passenger-stops-in-the-platform-loop)
and the cab's original curves, platform and lift-out. The colours show
the proposed fields of view. Only the marked spots and lines are sampled.

## What could be left out

Six **optional infrared indications** are candidates for a camera trial.
These are possible savings in a future installation. There is no inventory
of six installed sensors and no approval to remove protective equipment.

| Spots | Camera observation | What it might replace |
| --- | --- | --- |
| A1 at MS48 and C2 at MS14 | Leading end past each home signal | Two passage detectors used for display and replay |
| B1 at MS31 and B2 at MS47 | Passenger at the two ends of the platform | Two platform position indicators |
| A4 in the headshunt and B3 at the wagon berth | Shunter approaching the end and stock remaining in the siding | Two local presence indicators |

Retain current sensing, independent tail and fouling checks, turnout
contacts, lift-out seating and locking proof, and any detector needed for
braking or route release. The Rust controller retains [movement authority](architecture/ADR-001.md).
A train passing a signal and its last vehicle clearing the points are
different events. The initial camera trial would only log observations.

## Positions for the pelmet model

Coordinates are millimetres from the top left of the 3,340 × 2,750 mm
cab drawing. Positive x runs right towards Carlisle and positive y runs
down towards the east. Each centre is the vertical projection of the lens
onto the rail plane. Treat these as targets when modelling the pelmet.

| View | Lens centre x, y | Assumed bounds x, y | Purpose |
| --- | --- | --- | --- |
| A · Portrait | 675, 1150 | 0–1350, 250–2050 | A2 and A3 mark 34B and 34A on XO3. A5 and A6 watch T1 and the Up end of XO1. L1 follows the siding throat and L3 the headshunt. |
| B · Landscape | 1670, 675 | 770–2570, 0–1350 | L2 overlaps L1 and continues to the buffers. L4 follows the platform between B1 and B2. B3 lies about 50 mm inside the siding end, under the simulated 80 mm wagon. |
| C · Portrait | 2665, 1150 | 1990–3340, 250–2050 | C1 marks T2, C2 the Up end of XO2 and C3 the Down lift-out entry from North. |
| D · Landscape | 2440, 2075 | 1540–3340, 1400–2750 | D1 marks the Up entry from East. L5 follows the Down deck road and L6 the Up road. |

The drawing assumes four vertical lenses **1,000 mm above rail level**.
The [EX-SensorCAM manual, appendix K](https://dcc-ex.com/mkdocs-test/products/ex-sensorcam/ex-sensor-manual/)
reports a measured 86.9° horizontal field for one fixed OV2640 lens sold
as 120°. At height *h* the ideal long side is `2 × h × tan(86.9° / 2)`,
about 1,895 mm here. A 4∶3 image gives about 1,421 mm on the short side.
The drawn 1,800 × 1,350 mm crop leaves a small allowance at the edges.
At 800 mm height the same lens would cover only about 1,516 × 1,137 mm
before cropping. The standard 54° lens would cover about 1,019 × 764 mm
at 1,000 mm. Either change requires a new layout of the views.

Check that the pelmet spans each centre. Model its lip, lighting strips,
brackets and scenery against the sightlines to both rails and the tops of
the vehicles. Keep the lift-out free to move. If a proposed centre falls
in open space, relocate it and plot the resulting field before drilling.
Wide-angle distortion, mounting tolerances and rolling stock can reduce
the usable view. The drawing cannot establish physical coverage.

## Blind areas and trial sequence

1. **Workington return.** The hatch marks both roads outside the four
   crops. Keep conventional detection here. If visual continuity proves
   useful, trial a fifth landscape view centred at (900, 2075) with the
   same height and lens. No fifth camera is included in the drawing.
2. **Goods first.** Compare A2, A3, L1 and L2 with independent observations
   at the marked fouling limit. Place an unpowered wagon across the limit,
   then wholly inside the siding. Verify B3 still detects it after the
   shunter leaves. Repeat with a short wagon between sample points, tall
   stock on the next road, changing light and a camera restart.
3. **Passenger and lift-out.** Compare both platform directions. Check
   for masking between deck roads. Record missed vehicles, false changes
   and detection delay against independent observations. Retain both
   entry signals. Check deck presence and locking independently.
4. **Loss of evidence.** Cover the lens, interrupt feedback and restart
   with the siding occupied. A blocked view, stale reading or uncertain
   reference leaves the observation unknown. Preserve existing holds.

The [manufacturer's guide](https://dcc-ex.com/ex-commandstation/accessories/sensors/which-sensor-type.html#video-sensors)
lists up to 80 spots or 10 lines per camera. Lines consume banks of
individual samples. Gaps between samples along the pink curves can hide
a wagon. Calibrate the spacing against the shortest vehicle. The
[manual](https://dcc-ex.com/mkdocs-test/products/ex-sensorcam/ex-sensor-manual/)
describes a startup background capture and response delays up to half a
second. A stationary wagon can become part of that background. A spot
does not identify a vehicle or prove standstill.

This is a drawing study only. Physical work remains [parked](bench.md).
