# Progress

[Home](../README.md) · [Roadmap](ROADMAP.md)

Follow [Verify the existing railway controller](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/90)
for the current review and [GitHub Issues](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues)
for outstanding work. The results below apply to their original checks.

Each row links an outcome to its guide and evidence.
**Passing** means the specified digital checks passed. **Virtual** identifies
simulated behaviour. Neither authorises physical operation.

## Backlog checks

[Explain shared backlog conflicts consistently in the Actions report](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/167)
applies the [backlog evidence rules](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/166)
to the [on-demand report](../CONTRIBUTING.md#check-the-backlog-on-demand).
[Preflight at `44f046e`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/52922378495/job/163845333341)
checked [synthetic cases](../scripts/test_backlog_report.py) for both section
orders, shared conflicts, independent holds and failed reads. These cases
do not assess the live backlog.

[Find unmapped parent and child requirements privately](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/153)
adds a [private comparison](../CONTRIBUTING.md#check-requirement-links-privately)
using the same issue reader. The [development run](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/52862052813)
checked [synthetic records](../scripts/test_requirement_coverage.py) for
separate totals, ambiguous links, failed reads and private output.
It did not assess the approved requirements.

[Check blocking dependencies and explain ticket readiness](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/152)
extends the [on-demand report](../CONTRIBUTING.md#check-the-backlog-on-demand).
[Fixed examples](../scripts/test_backlog_report.py) cover parallel work,
missing and reversed links, cycles and incomplete evidence. The
[development run](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/52844828254)
passed with synthetic GitHub responses.

## Standalone installation

[Deliver a complete standalone simulator installation](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/174)
adds the [operator guides and inputs](start.md#run-the-headless-simulation).
The [packaging regression](../scripts/test_pipeline.py)
[found all twelve inputs missing](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53058904456)
and [passed after inclusion](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53058993132).
The inventory check [exposed missing guides and build identity](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53059116331)
and [passed at `2a90ae6`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53059290814).

With replacement checksums, the former browser step
[accepted six faulty packages](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53059394796).
The [independent comparison](../scripts/check_package.py)
[rejected all six at `d0ebd92`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53059517447/job/164300813824).
The [browser path regression](../tools/gui-checks/installation.unit.mjs)
[exposed checkout fallback and mixed paths](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53060283117).
Both checks [passed at `da133c2`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53060463173).
The [reuse regression](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53064767961)
showed that identical bytes could hide a linked controller, example or
fixture directory. Check for links before reading installed checksums.
These preflight checks use synthetic builds and paths. See
[installed checks and limits](verification.md#installed-simulator) for the
separate runtime evidence required.

## Emergency-stop priority

Stage 1 of [Prevent repeated commands from producing duplicate effects](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/173)
covers [selected locomotive stops](operations.md#stop-the-selected-locomotive)
and the [layout emergency latch](protection.md#run-the-emergency-stop-drill).

The [Engine Driver regression](../tests/maryport_engine_driver_cli.rs)
[found a demand of 120 mm/tick after a stop](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53212585568/job/164784722055).
The [same case passed at `ccb83b9`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53212757126/job/164787097771)
with both encodings, separate audit decisions and byte-identical replay.
The shunter stopped under lock and the passenger departed.
At the reply limit the gateway [disconnected without applying either stop at `c27e983`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53229762534/job/164843508404).
The [same case at `1ec7e3b`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53231584923/job/164845834206)
checked both stop events before disconnect, refusal of speed and release,
standstill under lock, the reopened audit and deterministic replay.
When the final delimiter arrived after layout reset, a buffered speed
[restored 120 mm/tick at `d0cfa18`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53242187384/job/164881618238).
The [same case at `7863466`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53243015057/job/164882467453)
refused that payload and accepted a fresh frame on the original lease.

The [paired phone regressions](../src/maryport_http/phone.rs)
[exposed a lost stop behind observer requests](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53213549796/job/164787864301)
and [passed the full queue case at `ef4e0ae`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53214392248/job/164790480493).
A [queued reset could still clear a repeated stop](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53215502065/job/164798567236).
The [reset case passed at `2585465`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53217989229/job/164801887102).
The controller refused the older request and accepted a fresh reset after
verified standstill. These checks cover simulation and server receipt order.
They cannot establish handset intent, Wi-Fi timing or delivery before receipt.

Both the shunter and Class 37 [accepted power queued during a stop at `0d802bb`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53227851895/job/164833801314).
The [same test at `5e5e6e8`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53228871974/job/164837043354)
confirmed refusal without changing the railway, then accepted a fresh
request with the same lease and reproduced the session in replay.

With eight pending phone replies and an unread local display the
[listener stopped accepting connections at `c50cb0b`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53232744871/job/164852890012).
The [Rust regression passed at `63f52c3`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53234602202/job/164855610406).
The paired stop reached standstill under lock before the display client
read its full response. That revision [failed the branch coverage gate](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53234602202/job/164855610386).

The [browser regression](../tools/gui-checks/radio-coverage.spec.mjs)
[found the stop button disabled while awaiting a stop reply](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53222376802/job/164818535464).
The [same test at `5576662`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53224518765/job/164825682248)
checked that a second press reaches the same latch and that the cab shows
verified standstill with the route locks retained.
An [accepted start with its reply held at `02d1da1`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53235438166/job/164864738762)
left the stop button hidden. The regression checks both start and reset
against the running simulator before releasing either reply.
The [browser cases](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53239339119/job/164875072012)
and [writer loop with coverage](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53239339119/job/164872692069)
passed at `a8180c2`. A separate [two-cab case at `4660d5b`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53243245555/job/164885639481)
found a delayed heartbeat dispatching 65% power after the other cab had
stopped and reset the layout.
The [same case at `8665f39`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53245275803/job/164892191731)
kept power at zero and preserved the latest stop after the heartbeat
returned. The [Rust cases](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53245275803/job/164889881010)
checked fresh power on the same lease, emergency priority at the ordinary
queue deadline, unavailable audit storage and a full audit queue.

With both requests still queued, [the stop overtook the start at `ada21e8`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53286509826/job/165021214974).
The writer refused the stop in Ready and then entered Running. The
[paired phone regression](../src/maryport_http/phone.rs) requires the
earlier start to leave the railway unchanged. It checks ordinary, signal,
XO3 and AWS starts against the audit and replay. The [PR evidence](https://github.com/Richard-Gnitnub/Model-Railway-Control/pull/183)
links the tested revisions.

The [same queue order passed at `1acd9fa`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53287279879/job/165023646258).
When a phone start had already left the queue and another start waited
on the local listener, [the live endpoint reported Running at `13a371d`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53288337490/job/165026976542).
The regression requires both refusals before a fresh start, then replays
the completed timetable. A separate case puts eight local views first.

[Both dispatch cases passed at `310c27b`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53289103674/job/165029360379).
With the listeners reversed, [a waiting phone start entered Running at `ac82bf7`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53291144316/job/165035757735).
The same run exposed a queued manual goods start and a refused reset
recorded against the revision before the intervening stop. The phone
case uses loopback after the separately tested private network check.

The [local request regressions](../src/maryport_http/tests/requests.rs)
queue a start and a complete stop before the real writer runs. The session
entered Running [on the same listener](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53304630949/job/165078082232)
and [with sixteen views before the stop](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53306513406/job/165084247634).
Both cases require Ready with zero ticks, a separate audit refusal and
successful replay after a deliberate fresh start.

[Rejecting a stale stop](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53312912788/job/165104292343)
also let an earlier start run when the queue shortened. A separate
[phone reader case](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53314881776/job/165110418909)
held back the last byte and observed HTTP 200 for a competing start.
The [intake rules](protection.md) require refusal when order is uncertain.
These checks use synthetic loopback traffic. They do not measure handset
delivery or physical response time.

With a complete paired stop waiting at dispatch, [a queued reset cleared
the latch](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53327401206/job/165149997885).
The [reset regression](../src/maryport_http/phone.rs) requires HTTP 409,
the original latch and locks, and a refusal recorded at the revision
of the repeated stop. [The same case passed at `b7ca0f3`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53330319572/job/165159269824).
A fresh reset still requires verified standstill.

That run still restored a demand of 120 mm/tick
when the stop, standstill and reset occurred between WiThrottle polls.
The [gateway regression](../src/withrottle.rs) checks that only the final
delimiter arrives after reset. The buffered demand must leave power at
zero, while a fresh frame can request speed on the same lease.
[Both regressions passed at `8b080bf`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53331250053/job/165162215850).

When a cab expired between a repeated stop and refusal of an older reset,
[the audit at `4dc73ed`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53333686715/job/165170047221)
attributed the refusal to the disconnect at revision 10. The reset
must refer to the stop at revision 9. The disconnect keeps its own
ownership record. The latch and route locks remain in place.

With a complete local stop waiting behind a speed request, the shunter
[moved 19 mm before the stop took effect](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53341851013/job/165196175829).
The [loopback regression](../src/maryport_http/timeouts.rs) verifies the
stop bytes at the listener before dispatch. With one tick due before
the next read, it requires refusal of the earlier speed request, zero
movement, the original manual lease and route locks, and matching replay.
[The same case passed at `dced2ff`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53346952569/job/165212494821).
The Class 37 desk also applied the train brake with the power handle
open while a phone reader waited for input.

In that run, a local XO3 restart still replaced run 12 before the writer
handled a paired stop. Run 13 refused the stop as stale. The recovery
hold protected all five locks, but the emergency latch was absent.
The [paired stop regression](../src/maryport_http/phone.rs) requires
the writer to latch the stop in run 12 and refuse the restart. The
[PR evidence](https://github.com/Richard-Gnitnub/Model-Railway-Control/pull/183)
links the tested revisions and replay results.

## Engine Driver emergency stops

[Accept emergency stops from stock Engine Driver 2.44.237](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/181)
covers the [selected locomotive stop](operations.md#stop-the-selected-locomotive).
The [simulator regression](../tests/maryport_engine_driver_cli.rs)
[failed at `ad6f96f`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53195885223/job/164731660140)
when the gateway refused `V-1` as an invalid speed. The same case
[passed at `c46adb7`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53196166494/job/164732559837).
Each stop form alone brought the shunter to observed standstill under lock.
The passenger departed and the recording replayed byte for byte.
The [gateway cases](../src/withrottle/tests/gateway.rs) cover refusals,
repeated stops, mixed ordinary and emergency requests and a full audit queue.
Real Android delivery, timing and stopping remain open for
[#173](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/173)
and [#96](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/96).

## Cab decisions

[Preserve cab availability and audit integrity during command refusal](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/179)
keeps the recognised action in the [private decision record](operations.md#review-private-command-decisions).
The [synthetic regression at `0e44019`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53159226316)
found a different action after reopening the record. The same assertion
[passed at `8f3e6ec`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53160405252/job/164619561147).
The [cab checks](../src/maryport_http/tests/audit.rs) compare retained
decisions with independent attempts. They check that phone refusals leave
ownership, route locks and replay bytes unchanged, then exercise cab contact
and an emergency stop in simulation.

## Command inputs

[Correct command-line input guidance](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/172)
maps the [eight commands](reference.md#command-inputs) to their file and
standard input rules. The [help regression](../tests/maryport_operating_session_cli/commands.rs)
[failed at `a02401b`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53046323619)
on the blanket JSON advice and
[passed at `61d741d`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53046749672)
with the same assertions. The command rejected `-` for bench configuration
and refused a missing control flag. The [B02 test](../tests/b02_cli.rs)
[replayed the report byte for byte](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53046615746)
using standard input. The [B10 tests](../tests/b10_cli.rs)
[passed at `b951d4b`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53046960125/job/164259940330)
for all six train counts, including generation, replay and the report inside
the timing output.

The [review regression at `67fdd85`](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/53049446700)
confirmed the specific file-only diagnostic and exposed the missing
[intent line limit](bench.md#supervised-bench-authority) in help.
These checks did not operate a physical bench.

## Simulation stages

<details>
<summary>Original simulation results and their test references</summary>


| Stage | Status | Outcome | In the repository |
| --- | --- | --- | --- |
| B00 | Passing | One virtual locomotive stops at the end of a terminal block. | [Scenario](../tests/fixtures/b00.json) · [Tests](../tests/b00_cli.rs) |
| B01 | Passing | One virtual locomotive runs autonomously around a continuous loop. | [Scenario](../tests/fixtures/b01.json) · [Tests](../tests/b01_cli.rs) |
| B02 | Passing | Two trains share a passing loop under exclusive route locks. | [Scenario](../tests/fixtures/b02.json) · [Tests](../tests/b02_cli.rs) |
| B03 | Passing | A shunter reverses through a Maryport-style headshunt into a goods siding. | [Scenario](../tests/fixtures/b03.json) · [Tests](../tests/b03_cli.rs) |
| B04 | Passing | WiThrottle takeover and return to automation preserve route locks. | [Scenario](../tests/fixtures/b04.json) · [Tests](../tests/b04_cli.rs) |
| B05 | Passing | Four virtual trains run scheduled movements. | [Scenario](../tests/fixtures/b05.json) · [Tests](../tests/b05_cli.rs) |
| B06 | Passing | Conflicting double-track crossover movements run in turn. | [Scenario](../tests/fixtures/b06.json) · [Tests](../tests/b06_cli.rs) |
| B07 | Passing | Validated natural-language requests pass through the simulator's route lock and reversal checks. | [Scenario](../tests/fixtures/b07.json) · [Tests](../tests/b07_cli.rs) |
| B08 | Parked | Offline bench software verified. Physical qualification awaits construction of the layout. | [Adapter](bench.md#b08-dcc-ex-adapter) · [Pico 2 monitor](../firmware/bd4n-pico2/README.md) |
| B09 | Passing | Eight virtual trains complete a timetable on a connected railway. | [Scenario](../tests/fixtures/b09.json) · [Tests](../tests/b09_cli.rs) · [TV display](start.md#watch-the-simulation-on-a-tv) |
| B10 | Benchmarked | Fleets of 2, 4, 8, 16, 32 and 64 virtual trains complete and replay their timetables. | [Workloads](../src/benchmark_workload.rs) · [Tests](../tests/b10_cli.rs) · [Benchmark](reference.md#benchmark-timetable-scalability) |
| B11 | Passing | Passenger and goods movements share the full Maryport R12 track plan. | [Scenario](../tests/fixtures/b11.json) · [Tests](../tests/b11_cli.rs) · [Track mapping](start.md#run-the-maryport-r12-scenario) · [TV display](start.md#watch-the-simulation-on-a-tv) |
| P11 | Passing | Drive one virtual Maryport shunter from a browser cab while the TV shows live traffic and route authority. | [Live session](operations.md#operate-live-maryport) · [Controller](../src/maryport_live.rs) · [Tests](../tests/maryport_live_cli.rs) |

</details>

## Protection and goods drills

| Stage | Status | Outcome | In the repository |
| --- | --- | --- | --- |
| Maryport detector-loss drill | Passing | A passenger train stops short of the Up lift-out and keeps its route locked until fresh feedback and cab acknowledgement. | [Drill](protection.md#run-the-detector-loss-drill) · [Interlocking](../src/handover.rs) · [WiThrottle and replay tests](../tests/drill_withrottle_cli.rs) |
| Maryport restart recovery drill | Passing | A restarted simulator restores the lift-out hold and route locks. Fresh feedback and cab acknowledgement are required before motion. | [Drill](protection.md#run-the-restart-recovery-drill) · [Checkpoint](../src/maryport_checkpoint.rs) · [Process and replay tests](../tests/drill_withrottle_cli.rs) |
| Maryport braking pilot | Passing | A profiled passenger train obeys an approach speed cap and brakes short of the Up lift-out under lock. | [Pilot and TV](protection.md#run-the-braking-pilot) · [Profile](../tests/fixtures/maryport-braking-profile.json) · [Motion](../src/shunting.rs) · [WiThrottle and replay tests](../tests/drill_withrottle_cli.rs) |
| Maryport emergency-stop drill | Passing | The browser cab stops both virtual trains under lock. TV shows the latch until an operator resets it after verified standstill. | [Drill](protection.md#run-the-emergency-stop-drill) · [Interlocking](../src/handover.rs) · [WiThrottle and replay tests](../tests/drill_withrottle_cli.rs) |
| Maryport Up lift-out signal | Passing | The TV signal clears for a proved route, returns to red on detector loss, and protects the lift-out until recovery. | [Signal drill](protection.md#run-the-up-lift-out-signal-drill) · [Signal configuration](../tests/fixtures/maryport-up-liftout-signal.json) · [Interlocking](../src/handover.rs) · [WiThrottle and replay tests](../tests/drill_withrottle_cli.rs) |
| Maryport XO2 Up point-proof drill | Passing | Commanded and observed point positions appear on TV. Disagreement holds the signal at red and stops the passenger under lock. | [Point-proof drill](protection.md#run-the-xo2-up-point-proof-drill) · [Interlocking](../src/handover.rs) · [WiThrottle and replay tests](../tests/drill_withrottle_cli.rs) |
| Maryport wagon set-out | Passing | The shunter leaves a wagon in the goods siding and withdraws. The wagon keeps the siding occupied while the passenger completes its run. | [Set-out and TV](goods.md#run-the-wagon-set-out) · [Occupancy](../src/shunting.rs) · [Replay tests](../tests/drill_withrottle_cli.rs) |
| Maryport wagon set-out call | Passing | TV announces the parked wagon once the shunter stops in the headshunt and fresh siding feedback agrees with the detached wagon's position. | [Radio cue and TV](goods.md#hear-the-wagon-set-out-call) · [Cue projection](../src/maryport_live/layout_effects.rs) · [Replay tests](../tests/maryport_layout_effects_cli.rs) |
| Maryport false-clear drill | Passing | The siding detector reports clear against a parked wagon. TV shows the disagreement and the controller refuses siding entry while the passenger finishes. | [Drill and TV](goods.md#run-the-false-clear-drill) · [Interlocking](../src/handover.rs) · [Replay tests](../tests/drill_withrottle_cli.rs) |
| Maryport occupied-siding restart drill | Passing | The parked wagon and passenger route locks survive a simulator restart. Recovery requires verified standstill, fresh occupied feedback and cab acknowledgement. | [Drill and TV](goods.md#run-the-occupied-siding-restart-drill) · [Checkpoint](../src/maryport_checkpoint.rs) · [Process and replay tests](../tests/drill_withrottle_cli.rs) |
| Maryport wagon pickup | Passing | Restricted authority takes the shunter to the parked wagon at crawl speed. Coupling and withdrawal preserve the siding and point locks. | [Pickup and TV](goods.md#run-the-wagon-pickup) · [Motion](../src/shunting.rs) · [Replay tests](../tests/drill_withrottle_cli.rs) |
| Maryport train separation | Passing | A coupling failure leaves the wagon in the siding. The shunter stops under retained locks while the passenger completes its own run. | [Drill and TV](goods.md#run-the-train-separation-drill) · [Interlocking](../src/handover.rs) · [Replay tests](../tests/drill_withrottle_cli.rs) |

## Maryport track and accessories

| Stage | Status | Outcome | In the repository |
| --- | --- | --- | --- |
| Maryport R13 track display | Virtual | TV, cab and replay follow the accepted centrelines at a uniform scale. North points right. | [Track SVG](../tools/tv-display/maryport-r13.svg) · [Reading the diagram](start.md#reading-the-maryport-diagram) · [Display checks](../tools/gui-checks/displays.spec.mjs) |
| Maryport scene sliders | Virtual | Set weather, season and local time from the cab. Hold the layout clock while trains continue under their existing locks. | [Guide](effects.md#try-a-scene-in-the-cab) · [Replay](../tests/maryport_seasons.rs) · [Phone and TV](../tools/gui-checks/scene.spec.mjs) |
| R13 automatic timetable | Virtual | Up and Down sets share the platform and continue in their original directions. Automatic shunting keeps the freight reversals. | [Operation](r13-automatic.md) · [Movement and replay checks](../tests/maryport_automatic.rs) · [Cab and TV](../tools/gui-checks/r13-automatic.spec.mjs) |
| R13 five-minute timetable | Virtual | Up and Down departures repeat at five-minute intervals. The dispatcher preserves minimum dwell, freight brake proof and the complete XO3 route. | [Bookings](r13-automatic.md#five-minute-working) · [Delayed movements](../tests/maryport_five_minute.rs) · [Comparison](../src/maryport_live/automatic/tests.rs) |
| R13 stopping trial | Virtual | Trains accelerate and brake progressively. The platform markers stand 135 mm before MS31 and MS47. The XO3 observation records when the shunt clears the lead without releasing any locks. | [Signal plan](maryport-r13-automatic.svg) · [Operating guide](r13-automatic.md) · [Regression tests](../tests/maryport_automatic.rs) · [Diagram checks](../scripts/test_automatic_drawing.py) |
| R13 T2 detection and braking | Virtual study | Compare three detection sections, five approach marks and braking response on both Down departures. The original berth and six locks remain in force. | [Method](verification.md#t2-virtual-detection-sections-and-braking-sensitivity) · [Tests](../src/maryport_live/automatic/tests/stopping_accuracy/sections.rs) |
| R13 T2 final approach | Virtual study | Compare five approach speeds and finer detection with an unexpected change in final braking. A missed berth must hold the following Up. | [Method](verification.md#t2-final-approach-and-finer-detection) · [Tests](../src/maryport_live/automatic/tests/stopping_accuracy/final_approach.rs) |
| R13 staged braking | Virtual study | Compare earlier braking with a single position report on both Down departures. A late or missing report stops the train under the existing route locks. | [Method](verification.md#staged-braking-with-position-feedback-at-t2) · [Tests](../src/maryport_live/automatic/tests/stopping_accuracy/staged.rs) |
| R13 repeated observations | Virtual study | Compare 5 mm sections and timed marker crossings under placement, timing and speed uncertainty. Count exact stops separately from those predictable from the reports. | [Method](verification.md#repeated-observations-at-t2) · [Tests](../src/maryport_live/automatic/tests/stopping_accuracy/staged/repeated.rs) |
| R13 late confirmation | Virtual study | Use the spare three seconds for slower running and a separate position reading. Compare against the 219 profile and hold the following Up on a miss. | [Method](verification.md#late-position-confirmation-at-t2) · [Tests](../src/maryport_live/automatic/tests/stopping_accuracy/staged/confirmation.rs) |
| R13 detector calibration | Virtual study | Bound section alignment and sample timing. Check both departures under travel loss, combined disturbances and missing evidence. | [Method](verification.md#detector-calibration-at-t2) · [Tests](../src/maryport_live/automatic/tests/stopping_accuracy/staged/confirmation/calibration.rs) |
| R13 pelmet study | Proposed | The four views show eight Study D colour lights and two double-disc posts. The model leaves 28 mm behind the Down train at T2 and 100 mm ahead. Physical measurements are pending. Sectional release remains observation only. | [Drawing](maryport-r13-camera.svg) · [Measurement plan](camera-study.md#measuring-the-down-departure-at-t2) · [Geometry checks](../scripts/test_documentation.py) · [Signal checks](../scripts/test_automatic_drawing.py) · [Browser checks](../tools/gui-checks/maryport-study.spec.mjs) |
| R13 weather ribbon | Virtual | The automatic timetable advances three railway seconds per tick. Earlier sessions retain their original clocks and controls. | [Guide](effects.md#maryport-weather-and-daylight) · [Replay](../tests/maryport_xo3_nodes.rs) · [1080p and 4K](../tools/gui-checks/xo3.spec.mjs) |
| R13 XO3 restart during braking | Virtual | Recover at 100 mm/tick under five locks at Danger. Observe standstill, check station and occupancy, prove both ends four times and require a fresh cab acknowledgement. | [Drill](protection.md#restart-while-braking-for-xo3) · [Process restart](../tests/maryport_operating_session_cli.rs) · [Replay](../tests/maryport_xo3_nodes.rs) · [1080p and 4K](../tools/gui-checks/xo3.spec.mjs) |
| R13 XO3 proof loss after Proceed | Virtual | Stop 08317 short of the crossover under five locks. Restore both readings and require four fresh matching pairs and a new cab acknowledgement. | [Drill](protection.md#lose-xo3-proof-after-proceed) · [Replay](../tests/maryport_xo3_nodes.rs) · [Cab and TV](../tools/gui-checks/xo3.spec.mjs) |
| R13 XO3 conflicting contacts | Virtual | Both yard contacts close on reconnection. Hold 08317 at Danger under five locks until correction, four fresh matching pairs and cab acknowledgement. | [Drill](protection.md#reconnect-with-conflicting-yard-contacts) · [Replay and restart](../tests/maryport_xo3_nodes.rs) · [Cab and TV](../tools/gui-checks/xo3.spec.mjs) |
| R13 XO3 drive jam | Virtual | Hold 08317 at Danger under five locks after Wi-Fi returns. Free the yard drive, prove both ends four times and acknowledge in the cab. | [Drill](protection.md#reconnect-with-a-jammed-yard-drive) · [Replay and restart](../tests/maryport_xo3_nodes.rs) · [Cab and TV](../tools/gui-checks/xo3.spec.mjs) |
| R13 XO3 restart | Virtual | Recover with the yard offline. Hold all five locks until the train clears. Require fresh proof and cab acknowledgement to move. | [Drill](protection.md#restart-with-the-xo3-yard-node-offline) · [Process restart](../tests/maryport_operating_session_cli.rs) · [Replay](../tests/maryport_xo3_nodes.rs) · [Displays](../tools/gui-checks/xo3.spec.mjs) |
| R13 XO3 two-node interlocking | Virtual | Hold 08317 under five locks when the yard node drops out. Check both turnout positions before clearing Workington shunt. | [Drill](protection.md#prove-both-ends-of-xo3) · [Replay](../tests/maryport_xo3_nodes.rs) · [Cab and TV](../tools/gui-checks/xo3.spec.mjs) |
| Maryport accessory node | Virtual | 08317 waits for P01 and S01. Inject a jam, broken lead or node loss and watch the contacts and three route locks on TV. | [Drill](accessory-drill.md#run-the-virtual-accessory-node) · [Diagrams and bench BOM](accessories/README.md) · [Replay tests](../tests/maryport_accessory_node.rs) · [Browser checks](../tools/gui-checks/accessory.spec.mjs) |
| Maryport R13 brake retest restart | Virtual | Restart with 08317 recoupled. Both trains stay stopped under lock until fresh occupancy and a new brake pass are acknowledged. TV shows the hold at 4K and Full HD. | [Restart drill](goods.md#restart-during-the-r13-brake-retest) · [Replay tests](../tests/maryport_brake_retest.rs) · [TV checks](../tools/gui-checks/tv.spec.mjs) |
| Maryport R13 brake retest | Virtual | After recoupling, 08317 stays under lock until a new brake test passes and the cab acknowledges that attempt. The passenger can finish independently. | [Drill](goods.md#run-the-r13-brake-retest-after-recoupling) · [Brake proof](../src/handover/brake_test.rs) · [Replay](../tests/maryport_brake_retest.rs) |
| Maryport R13 brake test | Virtual | Shunter 08317 waits under lock for fresh brake application and release after coupling. TV shows progress and the cab can inject stale or failed feedback. | [Drill](goods.md#run-the-r13-brake-test-drill) · [Withdrawal check](../src/handover/brake_test.rs) · [Replay](../tests/maryport_brake_test.rs) |
| Maryport R13 and pickup call | Virtual | 08317 propels the wagon through XO3 into the siding. After collection, the crew report the whole train clear once stopped in the headshunt. | [R13](../tests/fixtures/maryport-r13.json) · [Route tests](../tests/maryport_r13.rs) · [Radio and replay](../src/maryport_live/pickup_radio.rs) · [Run](goods.md#run-the-wagon-pickup) |
| Maryport separation call | Virtual | Shunter 08317 reports a split to Maryport box once it has stopped under lock. TV highlights the speaker when a local recording plays. | [Playback](goods.md#hear-the-separation-call) · [Cue and replay](../src/maryport_live/separation_radio.rs) · [Browser checks](../tools/gui-checks/tv.spec.mjs) |
| Maryport R12 separation recovery | Passing | Fresh occupied feedback, verified standstill and confirmed contact allow recoupling. Cab acknowledgement allows withdrawal under the same locks. | [Recovery and TV](goods.md#run-the-separation-recovery-drill) · [Interlocking](../src/handover.rs) · [Replay tests](../tests/drill_withrottle_cli.rs) |

## Operating sessions and displays

| Stage | Status | Outcome | In the repository |
| --- | --- | --- | --- |
| Live Maryport operating session | Passing | Passenger services and wagon set-out and pickup share one timetable. The passenger advances during a moving shunter takeover, with route authority retained on handback. | [Live timetable and TV](operations.md#run-the-live-maryport-timetable) · [Schedule](../src/maryport_schedule.rs) · [Replay tests](../tests/maryport_operating_session_cli.rs) |
| Maryport timetable signals | Passing | Signals protect each booked route entrance and both lift-outs. A virtual proof loss stops the passenger short under lock while the shunter continues. | [Signalled timetable](operations.md#run-the-signalled-maryport-timetable) · [Signal configuration](../tests/fixtures/maryport-timetable-signals.json) · [Replay tests](../tests/maryport_timetable_signals_cli.rs) |
| Engine Driver moving handover | Passing on an Android emulator | The stock app takes and returns the moving shunter with its locks held. The passenger departs during the cab lease. | [Phone and TV rehearsal](operations.md#rehearse-moving-takeover-with-engine-driver) · [Takeover, disconnect and replay tests](../tests/maryport_engine_driver_cli.rs) |
| Maryport driving physics | Passing | Light and heavy consists accelerate and brake differently on the same grade. TV shows wheel slip, sanding and stopping distance. Automatic and manual control stop short of red under lock. | [Physics comparison and TV](operations.md#run-the-maryport-driving-physics-comparison) · [Traction model](../src/shunting/traction.rs) · [Replay tests](../tests/maryport_driving_physics_cli.rs) |
| Maryport locomotive cab | Passing | The Class 37 cab drives under a retained route and exercises AWS. A separate freight cab exercises distributed power and three braking controls. TV shows the drive state and any intervention. | [Cab and TV](operations.md#drive-the-maryport-locomotive-cab) · [Control authority](../src/handover/cab_controls.rs) · [Replay tests](../tests/maryport_locomotive_cab_cli.rs) |
| Maryport TV and phone operator station | Passing | The fullscreen TV shows live services, route locks, signal proof and cab ownership. A phone scans a pairing QR, selects a train and takes over under its existing route. Independent cab timeouts preserve authority on disconnect. | [Run the operator station](operations.md#run-the-tv-and-phone-operator-station) · [Live web server](../src/maryport_http.rs) · [Replay tests](../tests/maryport_operator_station_cli.rs) |
| Maryport layout sound, lighting and weather | Passing | The live layout follows a day and night clock, with clear, rain and fog scenes. Movement sounds and crew calls follow verified operating events. Display effects can be muted or switched off while the timetable runs. | [Run layout effects](effects.md#run-maryport-with-layout-effects) · [Cue projection](../src/maryport_live/layout_effects.rs) · [Replay tests](../tests/maryport_layout_effects_cli.rs) |
| Maryport operating date and diagram | Virtual | Pick a date in the cab. TV follows daily light times and UK clock changes. The simplified R12 panel shows north to the right. | [Calendar](../src/maryport_live/layout_effects/calendar.rs) · [Diagram](start.md#reading-the-maryport-diagram) · [Replay tests](../tests/maryport_seasons.rs) |
| Maryport displays and seasons | Virtual | TV and cab share one weather report and seasonal daylight times. The schematic stays steady as conditions change. Live screens wait for the first controller snapshot. | [Seasonal daylight](effects.md#maryport-weather-and-daylight) · [Replay and restart](../tests/maryport_seasons.rs) · [Browser checks](../tools/gui-checks/displays.spec.mjs) |
| Maryport live text and voice commands | Passing | The cab accepts typed requests and reviewed voice transcripts. Both use B07 validation and the current timetable and signal authority. Replay verifies the interpreted intent and result. | [Dispatch by text or voice](effects.md#dispatch-maryport-by-text-or-voice) · [Live validation](../src/maryport_live/live_language.rs) · [Replay tests](../tests/maryport_live_language_cli.rs) |
| Maryport whole-session recovery | Passing | A virtual fault or interrupted session stops under the retained route locks. Restart restores the trains, wagon and timetable. The cab needs fresh proof and acknowledgement to resume. | [Recover a session](protection.md#recover-a-live-maryport-session) · [Checkpoint store](../src/maryport_checkpoint.rs) · [Replay tests](../tests/maryport_operating_session_cli.rs) |
| Maryport installed virtual rehearsal | Passing | Both Afton Canyon operating sequences run from a clean virtual install. The autonomous service completes with layout effects. The phone takes and returns a moving train under the same route locks while the other service runs. | [Rehearsal procedures](verification.md#rehearse-the-reference-sequences) · [GUI regression checks](verification.md#verify-browser-guis) |
| Maryport virtual release qualification | Passing | The 10,000-case conflict corpus and eight simulated hours show zero conflicting grants. The 2–64-train benchmarks complete and replay. Upgrade and rollback recover the occupied siding and retained route authority. | [Qualification procedure](verification.md#qualify-the-virtual-release) · [Conflict and endurance checks](../tests/maryport_qualification.rs) · [Timetable benchmarks](reference.md#benchmark-timetable-scalability) |

## Regression programme

| Stage | Status | Outcome | In the repository |
| --- | --- | --- | --- |
| R02 control review | Virtual and offline checks | Faults invalidate stale proof. Lost feedback protects block entrances and route locks. Paired phones and Class 37 recovery retain separate cab authority. | [Findings and regression map](control-review.md) · [Hosted checks](verification.md#verify) |
| Mandatory coverage | Virtual | Require 95% branch coverage for dedicated interlocking and recovery modules. Reject lost tests and coverage regressions. | [Policy](verification.md#mandatory-coverage) · [Gate tests](../scripts/test_coverage_policy.py) · [Regression records](../scripts/behaviours.json) |
| Maryport protection regressions | Virtual | Signals stay red when proof fails. Emergency and station holds need separate releases. XO3 stays locked until the tail clears. Restart retains routes granted through the cab. | [Signals](../tests/maryport_timetable_signals_cli.rs) · [Emergency stops](../tests/maryport_emergency_stop.rs) · [Route locks](../tests/maryport_qualification.rs) · [Restart](../tests/maryport_recovery_integrity.rs) |
| Maryport cab disconnects | Virtual | The TV and dispatcher process cab loss between ticks. Old commands cannot renew a reconnected cab. Route locks stay held during braking. | [HTTP timeouts](../src/maryport_http/timeouts.rs) · [Reconnects](../tests/maryport_cab_disconnect.rs) · [Phone queue](../src/maryport_http/phone.rs) · [WiThrottle](../src/withrottle.rs) |
| Maryport checkpoint recovery | Virtual | Reject damaged journals before changing the railway. An interrupted write preserves the last committed session. A second restart keeps the locks and requires fresh proof. | [Corruption](../src/maryport_checkpoint/corruption.rs) · [Interrupted writes](../src/maryport_checkpoint/interruption.rs) · [Process restarts](../tests/maryport_operating_session_cli.rs) · [Evidence](control-review.md#checkpoint-recovery) |
