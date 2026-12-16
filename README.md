# Model Railway Control

[![Rust line coverage](https://raw.githubusercontent.com/Richard-Gnitnub/Model-Railway-Control/coverage-badges/rust.svg)](https://github.com/Richard-Gnitnub/Model-Railway-Control/tree/coverage-badges)
[![JavaScript line coverage](https://raw.githubusercontent.com/Richard-Gnitnub/Model-Railway-Control/coverage-badges/javascript.svg)](https://github.com/Richard-Gnitnub/Model-Railway-Control/tree/coverage-badges)
[![CSS line coverage](https://raw.githubusercontent.com/Richard-Gnitnub/Model-Railway-Control/coverage-badges/css.svg)](https://github.com/Richard-Gnitnub/Model-Railway-Control/tree/coverage-badges)

[How coverage is measured](docs/verification.md#coverage-badges) · [Latest verified main commit and counts](https://github.com/Richard-Gnitnub/Model-Railway-Control/tree/coverage-badges)

Run passenger and goods trains on a virtual Maryport railway. Watch the
timetable on a TV, take over a moving train and hand it back to automation.
The Rust controller keeps the route locked when the driver changes.

[Progress and tests](docs/PROGRESS.md) · [What’s next](docs/ROADMAP.md) · [System architecture](#system-architecture) · [Hardware concept](docs/accessories/README.md) · [R13 cameras](docs/camera-study.md)

## Run Maryport R13

### Passenger stops in the platform loop

Use the matching simulator and display package for this timetable.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8901 550 --r13-platform-loop
```

Open the [cab](http://127.0.0.1:8901/cab) and [TV](http://127.0.0.1:8901/tv).
Choose **Start manual goods** to drive 08317. The passenger and all
Study C signals operate automatically. **Start signalled timetable**
also automates the four goods moves.

Both Up trips leave under MS31 and return via MS14, XO2 and the reverse
road at T2 into the platform loop. Both Down trips leave under MS47 and
return via MS48 and T1 to the same platform. MS45 and MS18 stay at Stop.
Allow three ticks for each platform turnround. The passenger changes
ends only at rest in the platform.

Each passenger trip uses two separately locked routes. The train stops
fully inside Up East or Down North before the lift-out. The controller
then requests the onward route in the same direction and waits for entry
proof. The timetable records a single trip ending at the platform. This
preserves both lift-out entry signals and avoids visiting a block twice
under one authority. Older recordings keep their original routes and times.

### Earlier Study C timetable

To reproduce the earlier Down Through reversal, use

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8896 550 --r13-study-c
```

Open the [Study C cab](http://127.0.0.1:8896/cab) or [TV](http://127.0.0.1:8896/tv).
Choose **Start manual goods** to drive 08317. **Start signalled timetable**
also automates the goods job. Both choices run the passenger automatically.
The simulated passenger changes ends at rest at Down West and the platform.
The trial uses the original track geometry and assumes a reversible train.

Hover, tap or focus a signal for its name, route and current indication.
The six running signals, four ground discs and two lift-out entries follow
the controller. A horizontal red stripe means Stop. A diagonal stripe
authorises a shunt on that disc's route.

Watch where the signal stem meets the rail. The signal returns to Stop
on the first tick after the leading end passes that point. A propelling
move counts from the front of the wagon. The other disc on a double
post stays at Stop. The train keeps its route lock as it continues.

| Movement | Signals in running order |
| --- | --- |
| Up from the platform | MS31, Up lift-out entry from East, MS14 at the Carlisle end of the station |
| Down from Down West | MS45, Down lift-out entry from North, MS48 on the approach from Workington |
| Set out the wagon | Bottom disc 35 at 34B into the Up siding |
| Withdraw with or without the wagon | Top disc 36 at 34A into the headshunt |
| Return to collect the wagon | The panel shows a separate restricted pickup into the occupied siding |

MS18 on the Up Through, MS47 at the Down end of the platform and discs
32 and 33 stay at Stop. This timetable never requests those four routes.
Both lift-out roads have entry protection only. The homes protect the
station approaches beyond the lift-out. R13 uses two running aspects and
retains its own point settings and speed limits.

On the Study C diagram, look just below discs 32 and 35 at 34B for
MS48 on the outer Down line. It returns to red as the front of the train
passes the post, 3,200 mm into Down East in the model. The train continues
under its existing route lock. If proof is lost before the post the train
stops short of MS48. If proof is lost between MS48 and XO1 the train stops
short of XO1. Older recordings replay with the original change at XO1.

Compare the model with [Maryport cab study C](docs/maryport-cab-view-c.svg).
It follows the Carlisle-bound train past the station and shows which
signals face the cab. Select a timestamp in the SVG to see the footage.
Hover over a ground disc or tab through the four shunts to trace each route.
At 34B, 32 continues along the Up Main and 35 crosses to the Up siding.
At 34A, 36 leads to the headshunt and 33 crosses to the Up Main.
These lever assignments follow our reading of the [1992 box diagram](https://www.flickr.com/photos/ingythewingy/55212596867/).
[Study B](docs/maryport-cab-view-b.svg) preserves the earlier positions.

### Previous Up and Down trial

Use `127.0.0.1:8895 550 --r13-up-down` in the launch command for the
earlier [seven-signal plan](docs/maryport-r13-signals.svg). Hover over a
signal in the SVG or use Tab to trace its route. Numbers 01–07 are drawing
references. Recordings retain the plan used for that run.

### Earlier timetable

On Linux x86-64, [install the simulator and TV bundle](docs/start.md) from a
successful build of `main`. From the repository root, run

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8814 550 --maryport-r13 --signalled-timetable
```

Open the [cab](http://127.0.0.1:8814/cab) and [TV](http://127.0.0.1:8814/tv)
on the same computer. Start the timetable in the cab. Watch 08317 propel
the wagon through XO3 before the passenger takes the Up main.
The [weather ribbon](docs/effects.md#maryport-weather-and-daylight) shows the
cab’s operating date, weather and daylight times. Open [Sliders](docs/effects.md#try-a-scene-in-the-cab)
to set the scene or hold the clock while trains run. Add `--layout-effects`
for sound.

Choose [Start XO3 drill](docs/protection.md#prove-both-ends-of-xo3) instead
to practise a lost yard connection. Reconnect with
[conflicting contacts](docs/protection.md#reconnect-with-conflicting-yard-contacts)
or a [jammed drive](docs/protection.md#reconnect-with-a-jammed-yard-drive).
You can also [restart with the yard offline](docs/protection.md#restart-with-the-xo3-yard-node-offline),
[lose proof after Proceed](docs/protection.md#lose-xo3-proof-after-proceed)
or [restart while 08317 brakes](docs/protection.md#restart-while-braking-for-xo3).

### Drive the R13 goods job

Use the matching simulator and TV package from a successful run.
Launch the [platform timetable](#run-maryport-r13) with `--r13-platform-loop`.
In the local cab select **Start manual goods**. The passenger follows
the timetable. The signals and interlocking remain automatic. Each goods
order needs an operator request. Use the local cab without the phone station,
checkpoint recovery or a separate drill.

| Goods leg | Orders at standstill | Throttle step for the comparison |
| --- | --- | ---: |
| Propel via XO3 | Reverse towards the siding and request the XO3 route. | 95 |
| Withdraw | Uncouple, reverse towards the headshunt and request withdrawal. | 84 |
| Collect | Reverse towards the wagon and request pickup. The occupied siding permits a restricted crawl only. | 32 |
| Return | Couple at contact and request the brake test and return. Wait for both brake observations and the locked reversal. | 84 |

For each locked route choose **Take cab**, select the step and press
**Set throttle**. You can adjust the speed or stop during the movement.
The simulator stops at the route end or wagon contact. Choose **Release cab**
at standstill. This leaves the shunter stopped until you command it again.
Wait for any booked dwell before giving the next order. Keep the cab open
for its heartbeat. Download the replay once all eight movements finish.

### Read the R13 signals

Hover over a signal on the diagram, tap it or use Tab to see its name,
route and current indication. Press Escape to dismiss the tooltip.
The small chevron beside each signal shows its direction of approach.
Use the aspect and the cab instructions for the movement. Cyan dashes
mark locked track. One entrance signal can cover several locked points.

| Approach | Indication |
| --- | --- |
| Up East via XO3 | Disc 35 returns to Stop behind 08317. While propelling in the siding, the cab shows the distance from the leading wagon to its booked stop. If you pause early, finish this move before uncoupling. |
| Goods siding towards headshunt | Look for a diagonal stripe on disc 36. Disc 33 stays horizontal. |
| Headshunt towards siding | The pickup indication in the panel shows a restricted call-on to collect the parked wagon. |
| Up lift-out entry | The Up train enters from East and leaves at North. |
| Down lift-out entry | The Down train enters from North and leaves at East. |

In the previous Up and Down trial the [ground position light](https://railsigns.uk/sect4page4.html)
shows red and white for Stop and two diagonal whites for a shunt.
Study C and that trial both reject missing, crossed or extra signals on
the span. The earlier
`--maryport-r13 --signalled-timetable` comparison retains both East
entries and the two fixed North stops. Existing recordings keep their
original route directions.

## System architecture

![Maryport control paths from cab and timetable through the Rust controller to the virtual railway, parked bench and proposed accessory nodes](docs/architecture/system.svg)

Solid lines show the virtual system. Dashed lines show the parked bench and
proposed expansion. One command station supplies the rails. Local nodes would
drive the 9 g servos and read independent position switches. JMRI is optional.

[Control paths](docs/architecture/README.md) · [Hardware drawings](docs/accessories/README.md) · [Editable B08 BOM](docs/accessories/B08-BOM-R02.xlsx)

### Pelmet cameras at Maryport

The [R13 coverage plan](docs/maryport-r13-camera.svg) shows four proposed
camera positions and a blind stretch of the Workington return. The
[detector guide](docs/camera-study.md) identifies six places where video
could save an infrared sensor and explains which checks stay independent.

## Operator guides

| I want to | Open |
| --- | --- |
| Watch, drive or use a phone | [Operating sessions](docs/operations.md) |
| Change weather, radio or voice commands | [Layout effects](docs/effects.md) |
| Practise stops and restarts | [Protection and recovery](docs/protection.md) |
| Set out, collect or brake-test a wagon | [Goods operations](docs/goods.md) |
| Try a jam or loss of Wi-Fi | [Virtual accessory drill](docs/accessory-drill.md) |
| Run other scenarios or benchmarks | [Command reference](docs/reference.md) |
| Check a build or rehearse the demos | [Verification](docs/verification.md) |

**B08 remains parked.** [Bench notes](docs/bench.md) cover the offline work.
Purchasing and powering equipment require separate owner approval.

[Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Third-party notices](THIRD_PARTY_NOTICES.md) · [GPL-3.0-only](LICENSE)
