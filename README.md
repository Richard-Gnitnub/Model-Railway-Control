# Model Railway Control

An open-source model railway controller for headless simulation, manual throttles and automated operation. British Rail practice is the first reference for operating rules. The common control model supports separate operating policies.

B00 runs one virtual locomotive in a terminal block, where it stops at the far boundary. B01 runs one virtual locomotive autonomously around a continuous loop. B02 runs two virtual locomotives through a passing loop with exclusive route locking. B03 adds the Maryport-style goods siding and headshunt. B04 adds a WiThrottle gateway for manual takeover of a moving virtual locomotive. B05 dispatches four virtual trains from a timetable. B06 exercises conflicting junction movements on double track with two crossovers. B07 accepts validated natural-language route and reversal commands in the simulator. The simulated command station acknowledges speed commands. Each explicit tick produces a position and speed observation. Speed is expressed in millimetres per tick.

## Run the headless simulation

Install [rustup](https://rustup.rs/) and use the pinned toolchain in [rust-toolchain.toml](rust-toolchain.toml). Run from the repository root on Linux.

```sh
cargo run --locked --quiet -- simulate tests/fixtures/b06.json > b06-report.json
cargo run --locked --quiet -- replay b06-report.json
```

The B03 fixture follows the Workington throat of Maryport R12 with synthetic lengths. The shunter runs from the Up main via the XO3 crossover lead into the headshunt under one route lock. It stops clear of the points, reverses, and runs back through the yard turnout into the goods siding. The reversal changes which end leads while the train stays in place. Each tick samples its position and occupied blocks. Locked resources stay held through a contained stop. The points and train observations are simulated.

The B05 timetable gives each movement a locomotive, route and earliest departure tick. On each tick the dispatcher records arrivals at confirmed contained stops, then tries the departures that are due. A route conflict or occupied block makes that train wait. Other trains can leave on clear, disjoint routes. Ties use timetable row order. An onward movement waits for the train's preceding movement to complete. Reports include each reservation decision, actual departure and arrival ticks, and movements still waiting at the end of the run.

In the B06 fixture, train A runs east from the upper track through the west crossover, along the lower track, and back to the upper track through the east crossover. Train B requests a westbound route through the same west point in its normal setting. It waits through A's contained stop, including ticks when B's destination is visibly clear but the point is still locked. B departs on tick 9 and stops on tick 11. The straight routes on each track can run in parallel.

The same commands accept the [B00 terminal block](tests/fixtures/b00.json), [B01 autonomous loop](tests/fixtures/b01.json), [B02 passing loop](tests/fixtures/b02.json), [B03 shunting](tests/fixtures/b03.json), [B04 handover](tests/fixtures/b04.json), and [B05 timetable](tests/fixtures/b05.json) fixtures. Reports contain the input scenario, initial state and per-event state. Replay rebuilds the report from a fresh simulation and exits nonzero if it differs. Use `-` in place of either input filename to read JSON from standard input.

## Issue natural-language commands

```sh
cargo run --locked --quiet -- simulate tests/fixtures/b07.json > b07-report.json
cargo run --locked --quiet -- replay b07-report.json
```

Enter one command per `command` event. For example, `Please send train A via route double-crossover-east.` requests a configured route, and `Reverse train A` asks to reverse a stopped train. For routes, use `send` or `move`. The words `please`, `train` and `route` and the final period are optional. Train and route IDs are single tokens made of ASCII letters, digits, hyphens or underscores. Matching ignores ASCII case. The interpreter refuses a name when more than one configured ID matches it.

A command event names a simulated operator from the scenario's allowlist and carries the sequence of the last observed event as `observed_sequence`. Use `0` for the initial state. The simulator rejects stale commands, including commands based on observations from before an earlier command in the same tick. A recognised phrase yields one typed request. The same controller used for shunting checks route locks and occupancy and refuses reversing under an active route. Submit a new request with fresh context after a conflict clears.

The interpreter runs offline. An `interpretation_unavailable` event models a failed request to an interpreter and leaves railway state unchanged. Reports record the input, typed intent when present, outcome, simulated commands and acknowledgements, and resulting railway state. The scenario operator field models caller identity for the headless simulation.

## Take over with WiThrottle

```sh
cargo run --locked --quiet -- serve-withrottle tests/fixtures/b04_live.json 127.0.0.1:12090 5000
```

Connect a WiThrottle 2.0 client on the same machine directly to the displayed loopback address. The example starts with the shunter (short DCC address 3) moving in reverse under a locked route. Acquire it, change speed within its route, and release it after the next observation tick to return it to automation. Acquisition and release leave the active route and speed unchanged. Automation continues from the observed position and current speed. A dropped connection or missed heartbeat stops the leased locomotive, retains its route while active, and requires a new lease after the stop is observed.

The gateway exposes a virtual roster, acquire and release, speed and direction queries, protected speed control, a per-locomotive stop, and heartbeats. Direction changes on the manual gateway, stealing, functions, accessory control, and discovery are outside this increment. [WiThrottle protocol](https://www.jmri.org/help/en/package/jmri/jmrit/withrottle/Protocol.shtml).

## B08 DCC-EX adapter

The Rust `dcc_ex::Adapter` uses the DCC-EX native TCP protocol. `probe-dcc-ex` opens a read-only session, sends status and sensor queries, and prints received events with the detector snapshot. Use the monitor with an authorised endpoint. This configuration illustrates a local test server and example detector IDs.

```json
{
  "endpoint": "127.0.0.1:2560",
  "timeout_ms": 1000,
  "max_feedback_age_ms": 2000,
  "blocks": [
    {"block": "approach", "sensor": 10, "occupied_when_active": true}
  ],
  "points": [
    {"id": 20, "normal": 11, "reverse": 12}
  ]
}
```

```sh
cargo run --locked --quiet -- probe-dcc-ex monitor.json
```

The control API requires a configured TrackManager output, per-cab step limits and explicit arming. A nonzero step also requires a recent power-on report for that output. A point command disarms the session and discards that point's previous end-position samples. Reconcile fresh reports before rearming. The API has no track-power-on command. The railway controller supplies movement authority and owns route locks. The simulation commands continue to use the virtual station.

TCP write success means the request bytes were sent. Cab, turnout and power reports describe command-station state. Block state comes from configured detector inputs, and a turnout position requires complementary physical end-sensor inputs. Host receipt age bounds the snapshot. The bench must establish the detectors' physical freshness and coverage, including the ability to prove train-tail clearance. Disconnects and malformed frames invalidate feedback and end the session. The adapter leaves reconnection and recovery to the caller.

The protocol implementation was checked against the published 5.6.6 production source and exercised with controlled local TCP transcripts. Select and record the actual bench firmware and equipment before live qualification. [DCC-EX native protocol](https://dcc-ex.com/reference/developers/api.html), [command reference](https://dcc-ex.com/reference/software/command-summary-consolidated.html) and [firmware release](https://github.com/DCC-EX/CommandStation-EX/releases/tag/v5.6.6-Prod).

## Verify

From a committed checkout run `./scripts/verify.sh` for the repository checks, Rust formatting, Clippy, tests and release build. GitHub Actions uses the same command. Once dependencies are cached, run `cargo test --locked --offline` to exercise B00 through B07 and the B08 loopback adapter checks without external network access.

See the [accepted architecture](docs/architecture/ADR-001.md), [contributing guidance](CONTRIBUTING.md), [private vulnerability reporting](SECURITY.md) and [third-party notices](THIRD_PARTY_NOTICES.md).

Original project material is licensed under [GNU GPL version 3 only](LICENSE).
