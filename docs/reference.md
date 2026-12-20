# Command reference

[Home](../README.md) · [Progress](PROGRESS.md) · [Roadmap](ROADMAP.md)

Use the [Actions package](start.md#run-the-headless-simulation). Run commands
from the repository root.

- [Run the current R13 timetable](../README.md#run-maryport-r13) · [Operating principles](r13-automatic.md)
- [Benchmark timetable scalability](#benchmark-timetable-scalability)
- [Issue natural-language commands](#issue-natural-language-commands)
- [Take over with WiThrottle](#take-over-with-withrottle)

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

Extended Actions runs use the
[benchmark harness](../tools/benchmark-timetable.py) with Python 3 and GNU time
on Linux. The following command documents the shorter B10 series.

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

Use `benchmark-scenario 64` to emit an ordinary timetable scenario for
`simulate` and `replay`. Use `benchmark-timetable <scenario.json>` to obtain the
same report with timing samples in a separate envelope.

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
