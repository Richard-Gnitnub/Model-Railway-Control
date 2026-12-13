# Model Railway Control

An open-source model railway controller for headless simulation, manual throttles and automated operation. British Rail practice is the first reference for operating rules. The common control model supports separate operating policies.

B00 runs one virtual locomotive in a terminal block, where it stops at the far boundary. B01 runs one virtual locomotive autonomously around a continuous loop. The simulated command station acknowledges speed commands. Each explicit tick produces a position and speed observation. Speed is expressed in millimetres per tick.

## Run the headless simulation

Install [rustup](https://rustup.rs/) and use the pinned toolchain in [rust-toolchain.toml](rust-toolchain.toml). Run from the repository root on Linux.

```sh
cargo run --locked --quiet -- simulate tests/fixtures/b01.json > b01-report.json
cargo run --locked --quiet -- replay b01-report.json
```

The B01 configuration lists blocks in running order. The last block connects to the first. The cruise speed must be within every block's limit. The first tick sends the automatic speed command and advances the locomotive. Each tick samples the final position, occupied block, speed and completed lap count. A tick can cross several blocks between samples.

The same commands accept the [B00 fixture](tests/fixtures/b00.json). The report contains the input scenario, initial state, and one decision and state per input event. Replay rebuilds the report from a fresh simulation and exits nonzero if it differs. Use `-` in place of either input filename to read JSON from standard input. The simulator has no live command station connection.

## Verify

From a committed checkout run `./scripts/verify.sh` for the repository checks, Rust formatting, Clippy, tests and release build. GitHub Actions uses the same command. Once dependencies are cached, run `cargo test --locked --offline` to exercise B00 and B01 without network access.

See the [accepted architecture](docs/architecture/ADR-001.md), [contributing guidance](CONTRIBUTING.md), [private vulnerability reporting](SECURITY.md) and [third-party notices](THIRD_PARTY_NOTICES.md).

Original project material is licensed under [GNU GPL version 3 only](LICENSE).
