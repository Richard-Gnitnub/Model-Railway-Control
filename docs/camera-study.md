# Maryport R13 · Pelmet camera study

[Home](../README.md) · [Open the SVG](maryport-r13-camera.svg) · [R13 track](../tools/tv-display/maryport-r13.svg) · [Bench proposal](accessories/README.md)

Four proposed pelmet cameras cover most of the
[Study D railway](maryport-r13-automatic.svg). The layout is still at the
planning stage. All distances below come from the model. Physical work
remains [parked](bench.md).

![Maryport pelmet views A to D with the Study D signals, blind return and T2 stopping margins](maryport-r13-camera.svg)

Open the SVG directly and use Tab or hover to highlight a camera view.
Yellow rings and pink lines show the 13 proposed spots and six sampled
lengths. Mint diamonds mark survey references. They add no sensor channels.

## Reading the Study D signals

Follow each leader to the rail for the signal position. White triangles
point **towards the approaching driver**. The open arrows on the East
roads show train movement. The heads stay upright so you can read them
as a driver would. Hover over a head for its name and purpose, or use
Tab to highlight its triangle. The drawing shows all signals at Stop.

| Signal | Faces trains approaching from | Equipment and route |
| --- | --- | --- |
| MS48 · A1 | Down East | Three aspects. Right-hand feather for Down Through. |
| MS14 · C2 | Up North | Three aspects. Right-hand feather for the platform. This selection is inferred. |
| MS31 | Platform towards Workington | Red and green. The post is the white dot 135 mm beyond B1. |
| MS47 | Platform towards Carlisle | Red and green. The post is the mint diamond 135 mm beyond B2. |
| MS18 · A6 | Up Through | Three aspects. Freight towards Workington at XO1. |
| MS45 · C1 | Down Through | Three aspects. Freight towards Carlisle at T2. |
| Down entry · C3 | Down North | Three aspects. Protects entry to the lift-out. |
| Up entry · D1 | Up East | Three aspects. The current working uses only red and green. |
| 34A · A3 | Up siding | Top 36 to the headshunt. Bottom 33 to the Up Main towards Workington. |
| 34B · A2 | Up Main | Top 32 towards the station. Bottom 35 to the Up siding. |

The [Study D working](r13-automatic.md#study-d-signalling) keeps both
feathers dark until their indicated route is proved. The restricted
pickup from the headshunt has separate protection. The camera labels
refer to existing spots. The signal layer adds no detectors.

## Measuring the Down departure at T2

Follow the mint line from the Down platform stop towards Carlisle. The
strip below the map straightens the route at a uniform scale. Measure along
the track centreline from B2, including the curve.

| View | Mark | From B2 | Observation |
| --- | --- | ---: | --- |
| B | B2 | 0 mm | Record first movement from the platform stop. |
| B | MS47 | 135 mm | Record the front passing the starter. |
| C | C1 at T2 | 525 mm | Start timing the leading edge. |
| C | E | 568 mm | Watch the rear pass the far end of the 43 mm link into Down North. |
| C | M | 1,025 mm | Time the same leading edge 500 mm beyond C1. |
| C | Front stop | 1,770 mm | Record both ends at sustained rest. |
| C | C3 | 1,870 mm | The Down lift-out entry lies 100 mm beyond the stop. |

A 1,174 mm set clears E only when its front travels **beyond 1,742 mm**.
At the proposed stop the rear is at 596 mm, just **28 mm clear**. The
[stopping trial](r13-automatic.md#stopping-trial-and-scale-speed) uses all
1,302 mm of Down North for the rear margin, the train and the front margin.
Stopping 28 mm early would put the rear on E. The
[stopping accuracy trials](verification.md#stopping-accuracy-at-t2) check
both ends and the following Up service for each millimetre of error.

For a future trial, synchronise both views to one clock. Divide the surveyed
C1–M distance by elapsed seconds for mean speed in mm/s. Survey the physical
fouling point and detector exit separately. Record when the rear crosses
each, when the last pickup leaves detection and when the controller receives
clear feedback. Use independent reference footage if testing the camera
itself. Allow for overhang, stopping variation and measurement uncertainty.

**Sectional release remains observation only at T2 and XO3.** Neither a
camera sighting nor elapsed time releases a lock. The
[combined trials](verification.md#combined-running-time-and-detector-trials)
retain the full route until standstill, containment and fresh proof.

## What could be left out

Six **optional infrared indications** are candidates for a camera trial.
These are possible savings in a future installation. There is no inventory
of six installed sensors and no approval to remove protective equipment.

| Spots | Camera observation | What it might replace |
| --- | --- | --- |
| A1 at MS48 and C2 at MS14 | Leading end past each home signal | Two passage detectors used for display and replay |
| B1 and B2, 135 mm before MS31 and MS47 respectively | Passenger at the two ends of the platform | Two platform position indicators |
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
2. **Goods first.** A current detector can miss an unpowered wagon after
   08317 withdraws into the headshunt. Compare A2, A3, L1 and L2 with
   independent observations at the marked fouling limit. Place the wagon
   across the limit, then wholly inside the siding. Verify B3 still detects
   it after the shunter leaves. Repeat with a short wagon between sample
   points, tall stock on the next road, changing light and a camera restart.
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
