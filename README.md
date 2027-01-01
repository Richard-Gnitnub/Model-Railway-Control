# Model Railway Control

[![Rust line coverage](https://raw.githubusercontent.com/Richard-Gnitnub/Model-Railway-Control/coverage-badges/rust.svg)](https://github.com/Richard-Gnitnub/Model-Railway-Control/tree/coverage-badges)
[![JavaScript line coverage](https://raw.githubusercontent.com/Richard-Gnitnub/Model-Railway-Control/coverage-badges/javascript.svg)](https://github.com/Richard-Gnitnub/Model-Railway-Control/tree/coverage-badges)
[![CSS line coverage](https://raw.githubusercontent.com/Richard-Gnitnub/Model-Railway-Control/coverage-badges/css.svg)](https://github.com/Richard-Gnitnub/Model-Railway-Control/tree/coverage-badges)

[How coverage is measured](docs/verification.md#coverage-badges) · [Latest verified main commit and counts](https://github.com/Richard-Gnitnub/Model-Railway-Control/tree/coverage-badges)

Watch Up and Down trains share Maryport’s platform on a
[five-minute timetable](docs/r13-automatic.md#five-minute-working) while
08317 shunts a wagon. One Rust controller runs the virtual railway, protects
routes and records each movement for replay.

## Run Maryport R13

[Install the matching simulator and display](docs/start.md#run-the-headless-simulation).
From the installation directory on Linux x86-64, run

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8902 3000 --r13-automatic
```

Open the [cab](http://127.0.0.1:8902/cab) and [TV](http://127.0.0.1:8902/tv)
on the same computer. Select **Start Automation** once in the cab.
At `3000` the railway clock runs at real time. Use `550` for a faster preview.

## Current signalling layout

![Maryport R13 Study D with stop markers, two- and three-aspect signals, right-hand feathers, ground discs and lift-out entries](docs/maryport-r13-automatic.svg)

| Passenger service | Home | Platform starter | Onward direction | Lift-out entry |
| --- | --- | --- | --- | --- |
| Up | MS14 | MS31 | Workington | East |
| Down | MS48 | MS47 | Carlisle | North |

Both services stop at the platform for at least 45 railway seconds and
continue without reversing. Only freight may use Up Through (MS18) or
Down Through (MS45). Both through starters stay at Stop in this session.
The lift-out has one entry signal per road.

In [Study D](docs/r13-automatic.md), yellow means proceed and prepare to
stop at the next signal. The right-hand feather indicates the platform
at MS14 and Down Through at MS48. The square stop markers are 135 mm
before the signals, except at the Down lift-out entry where the margin
is 100 mm.

## Documentation

- **Operations** · [Timetable and signalling](docs/r13-automatic.md) · [Goods](docs/goods.md) · [Protection and recovery](docs/protection.md) · [WiThrottle](docs/operations.md#rehearse-moving-takeover-with-engine-driver) · [Effects](docs/effects.md)
- **Layout** · [Camera study](docs/camera-study.md) · [Coverage plan](docs/maryport-r13-camera.svg) · [Study C](docs/maryport-cab-view-c.svg) · [Study B](docs/maryport-cab-view-b.svg) · [Earlier sessions](docs/r13-archive.md)
- **Engineering** · [Architecture](docs/architecture/README.md) · [Hardware](docs/accessories/README.md) · [B08 parts](docs/accessories/B08-BOM-R02.xlsx) · [Bench](docs/bench.md) · [Accessory drill](docs/accessory-drill.md)
- **Planned work** · [GitHub Issues](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues) · [Verify the existing railway controller](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/90)
- **Development** · [Agent instructions](AGENTS.md) · [Contributing](CONTRIBUTING.md) · [Checks](docs/verification.md) · [Commands](docs/reference.md) · [Progress](docs/PROGRESS.md) · [Roadmap](docs/ROADMAP.md)
- **Project** · [Security](SECURITY.md) · [Third-party notices](THIRD_PARTY_NOTICES.md) · [GPL-3.0-only](LICENSE)
