# Command reference

[Home](../README.md) · [Progress](PROGRESS.md) · [Roadmap](ROADMAP.md)

Use the [Actions package](start.md#run-the-headless-simulation). Run commands
from the installation directory.

- [Run the current R13 timetable](../README.md#run-maryport-r13) · [Operating principles](r13-automatic.md)
- [Command inputs](#command-inputs) · [Maryport options](#maryport-options)
- [Benchmark timetable scalability](#benchmark-timetable-scalability)
- [Issue natural-language commands](#issue-natural-language-commands)
- [Take over with WiThrottle](#take-over-with-withrottle)

## Command inputs

Run `target/release/model-railway-control --help` or use `-h` on its own.
The table shows what follows the executable name. Where the last column
allows `-`, substitute it for the file name and send one JSON document.
Close standard input to finish the document.

| Command and arguments | Input and restrictions | Where `-` works |
| --- | --- | --- |
| `simulate scenario.json` | [Simulation scenario](start.md#run-the-headless-simulation). Writes the report to standard output. | Scenario |
| `replay report.json` | Simulation report, Maryport recording or accessory recording. A mismatch fails replay. | Report or recording |
| `benchmark-scenario count` | Train count of 2, 4, 8, 16, 32 or 64. Writes a timetable scenario. | Nowhere |
| `benchmark-timetable timetable.json` | Timetable scenario. Writes the report and timing samples. | Scenario |
| `serve-maryport display.html loopback:port tick-ms` | Matching HTML display path, numeric loopback address and 1–60,000 ms. See [options](#maryport-options). | Only the JSON argument to `--braking-profile` |
| `serve-withrottle handover.json loopback:port tick-ms` | [B04 handover scenario](#take-over-with-withrottle), numeric loopback address and positive whole milliseconds. | Scenario |
| `probe-dcc-ex monitor.json` | [Monitor configuration](bench.md#b08-dcc-ex-adapter) for read-only queries to an authorised TCP endpoint. | Monitor configuration |
| `bench-dcc-ex bench.json --enable-control` | [Bench configuration file](bench.md#supervised-bench-authority) and explicit flag required. Keep standard input open for JSON operator intents, one per line, up to 4,096 bytes including the line ending. | Nowhere |

Physical operation requires separate owner approval. Both DCC-EX commands
can connect to equipment.

## Maryport options

Put the optional WiThrottle loopback address and port immediately after
the tick interval, before any flags. The
[Engine Driver demo](operations.md#rehearse-moving-takeover-with-engine-driver)
requires this argument. Use each flag at most once.
With no options, Maryport starts the [local R12 cab](operations.md#operate-live-maryport).

Choose at most one mode from these groups.

| Mode | Flags and restrictions |
| --- | --- |
| [Operating session](operations.md#run-the-live-maryport-timetable) | `--operating-session` uses the unsignalled timetable. No checkpoint or signalled features. |
| [Signalled timetable](operations.md#run-the-signalled-maryport-timetable) | `--signalled-timetable`, `--engine-driver-demo`, `--brake-test-drill`, `--driving-physics` followed by `light`, `heavy` or `low-adhesion`, or `--locomotive-cab` followed by `class-37` or `distributed-freight`. |
| [R13 automatic](r13-automatic.md) and [earlier opposing routes](r13-archive.md) | `--r13-automatic`, `--r13-up-down`, `--r13-study-c` or `--r13-platform-loop`. Local signalled cab only. Of the signalled features below, only `--layout-effects` is available. No WiThrottle or checkpoints. |
| [Protection](protection.md) | `--signal-pilot` or `--point-proof-pilot` on R12. |
| [Wagon drills](goods.md) | `--wagon-setout`, `--false-clear-drill`, `--siding-restart-drill`, `--wagon-pickup`, `--train-separation-drill`, `--separation-recovery-drill` or `--brake-retest-drill`. |
| [Accessory drill](accessory-drill.md) | `--accessory-node-drill` must be the only option. Keep the display argument even though the drill uses embedded HTML. |

- **Signalled features.** These require a signalled timetable and select
  one if no mode is given. `--operator-station` takes a
  [private IPv4 address and port](operations.md#run-the-tv-and-phone-operator-station).
  `--layout-effects`, `--live-language` and `--session-recovery` take no values.
- **Layout.** Use `--maryport-r13` with a timetable or wagon drill. On its
  own it selects the signalled timetable. The four `--r13-*` modes,
  `--wagon-pickup`, `--brake-test-drill` and `--brake-retest-drill` already
  select R13.
- **Braking.** For the local cab, protection pilots and wagon drills,
  `--braking-profile` accepts a
  [JSON profile](protection.md#run-the-braking-pilot) from a file or `-`.
  Timetables use built-in rates.
- **Checkpoints.** Use `--new-checkpoint path` for an unused path or
  `--checkpoint path` to recover the latest committed session at the same
  path. Both take filesystem paths. Choose exactly one for
  `--siding-restart-drill` or [`--session-recovery`](protection.md#recover-a-live-maryport-session).
  Timetable checkpoints require `--session-recovery`.

## Benchmark timetable scalability

B10 scales four station profiles into connected rings. Two trains at each
station request its shared throat at tick 1. One train from each pair later
takes the link to the next station, or returns to its own station on the
two-train ring. The runs use 21 fixed tick events, train lengths of 290–420 mm
and cruise speeds of 300–450 mm per tick. All inputs and timetable priorities
are fixed.

| Trains | Stations | Blocks | Points | Scheduled movements |
| ---: | ---: | ---: | ---: | ---: |
| 2 | 1 | 6 | 4 | 3 |
| 4 | 2 | 12 | 8 | 6 |
| 8 | 4 | 24 | 16 | 12 |
| 16 | 8 | 48 | 32 | 24 |
| 32 | 16 | 96 | 64 | 48 |
| 64 | 32 | 192 | 128 | 96 |

The installed commands below generate, simulate and time a timetable without
development tools. The separate **developer benchmark** in extended Actions
runs uses the
[benchmark harness](../tools/benchmark-timetable.py) with Python 3 and GNU time
on Linux. This shorter harness example is for the source tree only.

```sh
python3 tools/benchmark-timetable.py target/release/model-railway-control \
  --output target/b10-benchmark.json
```

The harness verifies the report and replay bytes on each run. Whole-process wall
and CPU measurements include startup and JSON work. GNU time samples peak memory
in separate runs. Rust samples measure each tick through its state snapshot and
each successful route request through its virtual speed-command acknowledgement,
including interlocking work. Timetable delays are reported in simulated ticks.
At each fleet size, the defaults are five warmups and 25 samples per timing
path, plus 25 peak memory samples each for simulation and replay.

Use the generated scenario for simulation or timing. Give `replay` the
simulation report. To replay a timed run, extract its `report` field first.

```sh
target/release/model-railway-control benchmark-scenario 64 > timetable.json
target/release/model-railway-control simulate timetable.json |
  target/release/model-railway-control replay -
target/release/model-railway-control benchmark-timetable timetable.json
```

Pass `--trains 2 4 8 16 32 64` to the benchmark harness to measure the full
virtual qualification series.

## Issue natural-language commands

```sh
target/release/model-railway-control simulate tests/fixtures/b07.json > b07-report.json
target/release/model-railway-control replay b07-report.json
```

Enter one command per `command` event. For example,
`Please send train A via route double-crossover-east.` requests a configured
route, and `Reverse train A` asks to reverse a stopped train. For routes, use
`send` or `move`. The words `please`, `train` and `route` and the final period
are optional. Train and route IDs are single tokens made of ASCII letters,
digits, hyphens or underscores. Matching ignores ASCII case. The interpreter
refuses a name when more than one configured ID matches it.

A command event names a simulated operator from the scenario's allowlist and
carries the sequence of the last observed event as `observed_sequence`. Use `0`
for the initial state. The simulator rejects stale commands, including commands
based on observations from before an earlier command in the same tick. A
recognised phrase yields one typed request. The same controller used for
shunting checks route locks and occupancy and refuses reversing under an active
route. Submit a new request with fresh context after a conflict clears.

The interpreter runs offline. An `interpretation_unavailable` event models a
failed request to an interpreter and leaves railway state unchanged. Reports
record the input, typed intent when present, outcome, simulated commands and
acknowledgements, and resulting railway state. The scenario operator field
models caller identity for the headless simulation.

## Take over with WiThrottle

The handover scenario may start with automatic events only
(`reserve_routes`, `reverse` and `tick`). Use a file or `-` for its JSON.
The listener starts after those events and uses the specified tick interval.

```sh
target/release/model-railway-control serve-withrottle tests/fixtures/b04_live.json 127.0.0.1:12090 5000
```

Connect a WiThrottle 2.0 client on the same machine directly to the displayed
loopback address. The example starts with the shunter (short DCC address 3)
moving in reverse under a locked route. Acquire it, change speed within its
route, and release it after the next observation tick to return it to
automation. Acquisition and release leave the active route and speed unchanged.
Automation continues from the observed position and current speed. A dropped
connection or missed heartbeat stops the leased locomotive, retains its route
while active, and requires a new lease after the stop is observed.

The gateway exposes a virtual roster, acquire and release, speed and direction
queries, protected speed control, a per-locomotive stop, and heartbeats.
Direction changes on the manual gateway, stealing, functions, accessory control,
and discovery are outside this increment.
[WiThrottle protocol](https://www.jmri.org/help/en/package/jmri/jmrit/withrottle/Protocol.shtml).
