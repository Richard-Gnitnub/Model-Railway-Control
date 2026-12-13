# Model Railway Control

An open-source model railway controller for headless simulation, manual throttles and automated operation. British Rail practice is the first reference for operating rules. The common control model supports separate operating policies.

B00 runs one virtual locomotive in a terminal block, where it stops at the far boundary. B01 runs one virtual locomotive autonomously around a continuous loop. B02 runs two virtual locomotives through a passing loop with exclusive route locking. B03 adds the Maryport-style goods siding and headshunt. The simulated command station acknowledges speed commands. Each explicit tick produces a position and speed observation. Speed is expressed in millimetres per tick.

## Run the headless simulation

Install [rustup](https://rustup.rs/) and use the pinned toolchain in [rust-toolchain.toml](rust-toolchain.toml). Run from the repository root on Linux.

```sh
cargo run --locked --quiet -- simulate tests/fixtures/b03.json > b03-report.json
cargo run --locked --quiet -- replay b03-report.json
```

The B03 fixture follows the Workington throat of Maryport R12 with synthetic lengths. The shunter runs from the Up main via the XO3 crossover lead into the headshunt under one route lock. It stops clear of the points, reverses, and runs back through the yard turnout into the goods siding. The reversal changes which end leads while the train stays in place. Each tick samples its position and occupied blocks. Locked resources stay held through a contained stop. The points and train observations are simulated.

The same commands accept the [B00 terminal block](tests/fixtures/b00.json), [B01 autonomous loop](tests/fixtures/b01.json), and [B02 passing loop](tests/fixtures/b02.json) fixtures. Reports contain the input scenario, initial state and per-event state. Replay rebuilds the report from a fresh simulation and exits nonzero if it differs. Use `-` in place of either input filename to read JSON from standard input.

## Verify

From a committed checkout run `./scripts/verify.sh` for the repository checks, Rust formatting, Clippy, tests and release build. GitHub Actions uses the same command. Once dependencies are cached, run `cargo test --locked --offline` to exercise B00 through B03 without network access.

See the [accepted architecture](docs/architecture/ADR-001.md), [contributing guidance](CONTRIBUTING.md), [private vulnerability reporting](SECURITY.md) and [third-party notices](THIRD_PARTY_NOTICES.md).

Original project material is licensed under [GNU GPL version 3 only](LICENSE).
