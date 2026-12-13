# Model Railway Control

An open-source model railway controller for headless simulation, manual throttles and automated operation. British Rail practice is the first reference for operating rules. The common control model supports separate operating policies.

B00 runs one virtual locomotive in a terminal block, where it stops at the far boundary. B01 runs one virtual locomotive autonomously around a continuous loop. B02 runs two virtual locomotives through a passing loop with two points and exclusive route locking. The simulated command station acknowledges speed commands. Each explicit tick produces a position and speed observation. Speed is expressed in millimetres per tick.

## Run the headless simulation

Install [rustup](https://rustup.rs/) and use the pinned toolchain in [rust-toolchain.toml](rust-toolchain.toml). Run from the repository root on Linux.

```sh
cargo run --locked --quiet -- simulate tests/fixtures/b02.json > b02-report.json
cargo run --locked --quiet -- replay b02-report.json
```

The B02 fixture requests two routes into the same road in one batch. Requests are considered in recorded order. The first grant locks the approach block, destination block and point together. The other locomotive takes the alternate road. On each tick the simulator reports head position and holds source occupancy until the tail clears. The whole route stays locked until the locomotive stops fully inside the destination. The fixture then sends both trains to the opposite approaches. Points and observations are virtual.

The same commands accept the [B00 terminal block](tests/fixtures/b00.json) and [B01 autonomous loop](tests/fixtures/b01.json) fixtures. Reports contain the input scenario, initial state and per-event state. Replay rebuilds the report from a fresh simulation and exits nonzero if it differs. Use `-` in place of either input filename to read JSON from standard input.

## Verify

From a committed checkout run `./scripts/verify.sh` for the repository checks, Rust formatting, Clippy, tests and release build. GitHub Actions uses the same command. Once dependencies are cached, run `cargo test --locked --offline` to exercise B00 through B02 without network access.

See the [accepted architecture](docs/architecture/ADR-001.md), [contributing guidance](CONTRIBUTING.md), [private vulnerability reporting](SECURITY.md) and [third-party notices](THIRD_PARTY_NOTICES.md).

Original project material is licensed under [GNU GPL version 3 only](LICENSE).
