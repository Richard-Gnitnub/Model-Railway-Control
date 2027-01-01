# Install and run

[Home](../README.md) · [Progress](PROGRESS.md) · [Roadmap](ROADMAP.md)

- [Run the headless simulation](#run-the-headless-simulation)
- [Run the Maryport R12 scenario](#run-the-maryport-r12-scenario)
- [Watch the simulation on a TV](#watch-the-simulation-on-a-tv)

## Run the headless simulation

For Linux x86-64, open **Verified simulator for review** in a successful
[verification run](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/workflows/bootstrap.yml)
on trusted `main`. Download the linked `maryport-<commit>` artefact within
seven days. An upload alone can precede browser checks. This package is for
simulation review only. Use a private Linux account, the standard archive and
checksum tools and a browser. No compiler or source files are needed.

1. Get the separate `delivery-<commit>` record from the same run. Match the
   repository, package link, commit, tree, run and attempt to the successful
   verification. Extract the ZIP. Before unpacking the tar, compare
   `sha256sum maryport.tar` with both `tar_sha256` in the record and the
   digest in the run summary.
2. From the directory containing the verified tar, install in a **new** empty
   directory. Keep earlier installations, recordings and private state separate.

   ```sh
   mkdir -m 700 maryport &&
     tar -xf maryport.tar -C maryport &&
     cd maryport &&
     sha256sum --check --strict target/evidence/SHA256SUMS &&
     cat target/evidence/BUILD.json
   ```

3. Compare the printed version, target, repository, commit, tree, run and
   attempt with the delivery record. All checksums must pass. Stop on a
   mismatch, missing evidence or failed command. For an expired package or
   partial retry without matching evidence, request a fresh complete run.
   Never fill gaps from another installation. Keep the original verified tar.

Before reuse, repeat step 1. From the directory containing the verified tar,
check that the installation contains only directories and regular files
without links. A link to a development file can pass a checksum today and
change later. Compare the installed checksum list with the verified copy.
Continue only when all commands succeed and every file reports `OK`.
Otherwise stop, preserve private sessions and use a fresh installation.

```sh
unsafe=$(find -P maryport ! -type d \( ! -type f -o -links +1 \) -print -quit) &&
  test -z "$unsafe" &&
  test -x maryport/target/release/model-railway-control &&
  tar -xOf maryport.tar target/evidence/SHA256SUMS | cmp - maryport/target/evidence/SHA256SUMS &&
  cd maryport &&
  sha256sum --check --strict target/evidence/SHA256SUMS
```

Run the examples from this installation directory. It contains the controller,
the offline TV, this guide and the [command reference](reference.md).
Engineering links open the corresponding sources online. Live servers need
private writable [state storage](operations.md#review-private-command-decisions).

For normal operation, return to [Run Maryport R13](../README.md#run-maryport-r13)
after unpacking. The live cab starts the automatic timetable. The standalone
HTML file opens the historical replay viewer.

For a quick check, run the eight-train timetable. A successful comparison
prints nothing. A difference or failed replay invalidates the result.

```sh
target/release/model-railway-control simulate tests/fixtures/b09.json > b09-report.json &&
  target/release/model-railway-control replay b09-report.json > b09-replay.json &&
  cmp b09-report.json b09-replay.json
```

The B03 fixture follows the Workington throat of Maryport R12 with synthetic
lengths. The shunter runs from the Up main via the XO3 crossover lead into the
headshunt under one route lock. It stops clear of the points, reverses, and runs
back through the yard turnout into the goods siding. The reversal changes which
end leads while the train stays in place. Each tick samples its position and
occupied blocks. Locked resources stay held through a contained stop. The points
and train observations are simulated.

The B05 timetable gives each movement a locomotive, route and earliest departure
tick. On each tick the dispatcher records arrivals at confirmed contained stops,
then tries the departures that are due. A route conflict or occupied block makes
that train wait. Other trains can leave on clear, disjoint routes. Ties use
timetable row order. An onward movement waits for the train's preceding movement
to complete. Reports include each reservation decision, actual departure and
arrival ticks, and movements still waiting at the end of the run.

In the B06 fixture, train A runs east from the upper track through the west
crossover, along the lower track, and back to the upper track through the east
crossover. Train B requests a westbound route through the same west point in its
normal setting. It waits through A's contained stop, including ticks when B's
destination is visibly clear but the point is still locked. B departs on tick 9
and stops on tick 11. The straight routes on each track can run in parallel.

B09 uses a connected four-station ring with 24 blocks, 16 points and 12 routes.
Eight initial services compete for four station throats. Four onward services
use the links between stations. Train lengths range from 290 to 420 mm and
cruise speeds from 300 to 450 mm per tick. The fixture uses 21 explicit ticks
with no random inputs. All 12 services finish by tick 19.

Use `simulate` with `tests/fixtures/b00.json` through `b07.json`, `b09.json`
or `b11.json`. Two other files in the same directory serve specific commands.
Use `b04_live.json` for [WiThrottle](reference.md#take-over-with-withrottle)
and `maryport-braking-profile.json` for the
[braking pilot](protection.md#run-the-braking-pilot).
Reports contain the input scenario, initial state and per-event state.
Each tick reports position in millimetres and speed in millimetres per tick.
Replay rebuilds the report from a fresh simulation and exits nonzero if it
differs. Both commands accept `-` for JSON on standard input. For example,
pipe the B02 report straight to replay.

```sh
target/release/model-railway-control simulate - < tests/fixtures/b02.json |
  target/release/model-railway-control replay -
```

Replay prints the same report. See [command inputs](reference.md#command-inputs)
for other commands and their file requirements.

## Run the Maryport R12 scenario

```sh
target/release/model-railway-control simulate tests/fixtures/b11.json > b11-report.json
target/release/model-railway-control replay b11-report.json
```

B11 represents both running circuits, the Down platform line through T1 and T2,
the Workington and Carlisle crossovers XO1 and XO2, and the XO3 goods siding and
headshunt. The two north-east lift-out tracks are separate blocks. Fixed joins
describe the rail connections at the span boundaries. Routes lock the blocks on
both sides of a join and keep the real points locked until the train stops with
its tail clear.

The shunter reaches the headshunt before a stopped reversal into the goods
siding. The passenger train waits for conflicting authority to clear, leaves the
platform via XO1, crosses the Up lift-out span and returns to the Down line via
XO2. It crosses the Down span on its way back to the 1,250 mm platform berth.
Block lengths use rounded dimensions from the plan. The lift-out is installed
for this simulation. The TV diagram is schematic.

## Watch the simulation on a TV

Use the standalone display from the
[Actions package](#run-the-headless-simulation). The workflow generates it with
Python 3 from the release executable and replay fixtures.

Open `target/tv-display/index.html` in a browser. Choose **Fullscreen** on the
computer connected to the TV. For a 4K TV, select 3840 × 2160 on the connected
computer and start with 100% browser zoom. The live TV view scales the controls
and track labels for UHD. For larger desktop controls, try 200% display scaling
with the same 4K video output. Full HD at 1920 × 1080 also works. The diagram
resizes automatically. Maryport R13 opens first. Use the scenario selector for
the B11 Maryport R12 replay, B03 Maryport shunt, B05 four-train timetable, B06
double-track crossover or B09 eight-train timetable. The display shows block
occupancy, route locks, train status and recorded dispatch decisions. The
[generator](../tools/tv-display/build-data.py) verifies the Rust replay before
embedding the frames. The HTML runs offline.

### Reading the Maryport diagram

The TV selects the schematic for the running plan. Historical cabs also
display the track. Both diagrams turn the layout 90° clockwise.
**North points right**, towards Carlisle. Workington is on
the left. The platform runs across the top. The siding follows the inside of the
Workington bend and the two lift-out spans curve around the lower right. Each
plan has 19 blocks, eight points and six fixed joins.

The [R13 display SVG](../tools/tv-display/maryport-r13.svg) traces the accepted
plan. Each line follows one block from A to B. The drawing uses millimetres with
north along the horizontal axis and east down the screen. TV, cab and replay fit
both axes at the same scale. The platform, lift-out, turnouts, stock and signals
share this frame. Only the historical R12 schematic widens the track spacing.

The simulator places stock by distance along each block. The headshunt ends at
the stopping berth, about 12 mm before the buffer shown on the drawing. The
short extension carries no movement authority.

On [R13](../tests/fixtures/maryport-r13.json) the common legs of XO3 are the
east section of the Up main and the deep goods siding. The shunter propels
through the crossover into the siding, stops clear of the yard turnout and
reverses to reach the headshunt. A direct crossover-to-headshunt move is
impossible. The 1,126 mm simulated headshunt block includes the approach and
shared track. The nominal stopping berth is only 280 mm for the 260 mm consist.
All distances are rounded model inputs pending physical checks.

Use `--r13-automatic` for [current operation](r13-automatic.md).
Use `--wagon-pickup` for R13 or `--maryport-r13 --layout-effects` for the
earlier eight-movement signalled timetable with radio. Add `--maryport-r13` to the other
wagon drills to use the revised route. Existing B11 and unflagged historical
timetable and separation demonstrations retain R12 geometry and timings.
Recorded sessions replay against their own plan.

Pale lines show clear track, cyan marks a locked route, amber marks occupancy
and purple dashes indicate unknown feedback. Where a train occupies a locked
block, cyan edges remain visible. In the earlier displays, **Details** adds
block names and point indications without changing the train positions or
issuing a command. Smaller screens show fewer labels. The automatic TV
retains named signal indications. The cab reports delays in the timetable.
