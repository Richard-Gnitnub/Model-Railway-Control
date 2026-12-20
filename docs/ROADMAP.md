# Roadmap

[Home](../README.md) · [Progress](PROGRESS.md)

## What comes next

The [two-node XO3 drill](protection.md#prove-both-ends-of-xo3) covers a lost
yard connection. The [restart drill](protection.md#restart-with-the-xo3-yard-node-offline)
preserves the route through a controller restart during that outage. The
[drive jam drill](protection.md#reconnect-with-a-jammed-yard-drive) holds
08317 at Danger when the yard node reconnects with both contacts open.
The [contact conflict drill](protection.md#reconnect-with-conflicting-yard-contacts)
holds the same route when both contacts close together. The
[proof loss drill](protection.md#lose-xo3-proof-after-proceed) drops the yard
link after Proceed and stops 08317 short of the crossover under five locks.
The [braking restart drill](protection.md#restart-while-braking-for-xo3)
interrupts that stop while 08317 is still moving. It requires fresh evidence
and a new cab acknowledgement before movement resumes.

| Priority | Outcome | Acceptance |
| --- | --- | --- |
| Parked | [B08 bench](bench.md) | Review the actual equipment and wiring. Obtain separate approval before procurement or power. |

The [progress table](PROGRESS.md) links completed work to its tests. The reference
sequence below records the demonstration goals and the physical acceptance steps.

## Manual takeover proposal

First qualify the [automatic R13 timetable](r13-automatic.md). Keep the
existing WiThrottle and Engine Driver exercises available separately.
Defer changes to manual takeover until the automated session is accepted.

For a future manual drive, retain the current train's authority, occupied
blocks and route locks. Delay only services that need a conflicting route.
Allow independent services to run. Keep booked order among waiting services
that compete for a resource. When it clears, recheck route availability,
point and detector proof, dwell and train ownership before granting movement.
Keep the original times and report the reason and accumulated lateness.

Test a manual shunt that holds XO3, an independent service that can still
run, and two conflicting departures. Verify their order and lateness after
release. Include a lost connection and an emergency stop under retained locks.

## Roadmap to the Afton Canyon demonstrations

The goal is to run the two Afton Canyon demonstrations on Maryport. First, watch
a complete passenger and goods session run itself with working signals, sound
and lighting. Then take over one moving train from a phone, drive it under
signal and speed supervision, and hand it back while the rest of the railway
keeps running where routes permit.
[Autonomous railway](https://www.youtube.com/watch?v=bvgdUng6Tgg&t=75s) ·
[Sound and environment](https://www.youtube.com/watch?v=bvgdUng6Tgg&t=170s) ·
[Layout operation](https://www.youtube.com/watch?v=bvgdUng6Tgg&t=257s) ·
[Phone handover](https://www.youtube.com/watch?v=47D3Tf7XDhg&t=131s).

The
[signalled Maryport timetable](operations.md#run-the-signalled-maryport-timetable)
brings the R12 track plan, goods drills and movement protection into one
continuous session. The
[Engine Driver rehearsal](operations.md#rehearse-moving-takeover-with-engine-driver)
covers moving handover from the stock Android app. The
[browser locomotive cab](operations.md#drive-the-maryport-locomotive-cab) adds
driving controls to the
[load, grade and adhesion model](operations.md#run-the-maryport-driving-physics-comparison).
The
[TV and phone operator station](operations.md#run-the-tv-and-phone-operator-station)
shows the timetable to observers and paired cabs.
[Layout effects](effects.md#run-maryport-with-layout-effects) add a clock,
weather and event-driven audio.
[Live text and voice commands](effects.md#dispatch-maryport-by-text-or-voice)
let a dispatcher request a booked move.
[Whole-session recovery](protection.md#recover-a-live-maryport-session) restores
the timetable and retains authority after a restart. The
[installed rehearsal](verification.md#rehearse-the-reference-sequences) covers
both reference sequences.
[Virtual release qualification](verification.md#qualify-the-virtual-release)
covers generated conflicts, endurance, scalability and compatibility.

### Virtual Maryport

| Order | Outcome | What earns a pass | Starting point |
| --- | --- | --- | --- |
| 1 | Live Maryport operating session (passing) | Start one timetable on the full R12 plan with at least two virtual trains. The passenger stops at the platform and continues its circuit. The goods job sets out and later collects its wagon. Take over and return the moving shunter in the existing browser cab. On TV, see why a conflicting train waits, see the passenger advance on its own route, and see both jobs finish. Replay reproduces the session and handover. | [Live timetable and TV](operations.md#run-the-live-maryport-timetable) · [Schedule](../src/maryport_schedule.rs) · [Live controller](../src/maryport_live.rs) |
| 2 | Working signals and movement protection (passing) | Signals protect each booked route entrance and both lift-outs. TV shows aspects, point proof and approach limits. An excessive cab demand is refused, and a signal at danger triggers braking short under lock. Signals return to danger after passage, and route locks release after verified train-tail clearance. | [Signalled timetable](operations.md#run-the-signalled-maryport-timetable) · [Configuration](../tests/fixtures/maryport-timetable-signals.json) · [Replay tests](../tests/maryport_timetable_signals_cli.rs) |
| 3 | Moving takeover on stock Engine Driver (passing on an emulator) | Connect the stock Android app and take one moving train. Both ownership changes preserve speed, direction and route locks until the next valid driving command. See the other train depart while the lease is held. Return the train from its observed position and speed, then watch it complete its next scheduled leg. TCP tests contest the lease and drop a cab connection under retained locks. | [Phone and TV rehearsal](operations.md#rehearse-moving-takeover-with-engine-driver) · [WiThrottle gateway](../src/withrottle.rs) · [Handover and replay tests](../tests/maryport_engine_driver_cli.rs) |
| 4 | Driving physics for load, grade and adhesion (passing) | Drive light and heavy consists over the same grade. Recorded acceleration and stopping distance differ with mass. A low-adhesion run shows wheel slip. Reduce demand and apply sand to recover grip. Automatic and manual control stop short of red under route locks. | [Physics comparison](operations.md#run-the-maryport-driving-physics-comparison) · [Presets](../tests/fixtures/maryport-driving-physics.json) · [Replay tests](../tests/maryport_driving_physics_cli.rs) |
| 5 | Locomotive cab with realistic controls (passing) | Drive the Class 37 from an original browser desk with a reverser, power, two brakes, horn and AWS. Use the separate freight consist to compare local and remote traction, automatic and independent air brakes, and dynamic braking. Both cabs show observed speed and the protected limit. | [Drive the cab](operations.md#drive-the-maryport-locomotive-cab) · [Traction model](../src/shunting/traction.rs) · [Replay tests](../tests/maryport_locomotive_cab_cli.rs) |
| 6 | Fullscreen TV and phone operator station (passing) | A shared TV shows current and next services, occupancy, point and signal state, route authority, cab owner and holds. A paired phone can select and take over an authorised train. A disconnected TV marks its state stale and resynchronises. A disconnected cab stops only its own train under the existing locks. | [TV and phone operator station](operations.md#run-the-tv-and-phone-operator-station) · [Live web server](../src/maryport_http.rs) · [Replay tests](../tests/maryport_operator_station_cli.rs) |
| 7 | Layout sound, lighting and weather (passing) | Hear train movement sounds, follow the day and night clock and select a weather scene. The driver reports an unexpected stop at danger after verified standstill. The crew requests a brake test after verified coupling. | [Run layout effects](effects.md#run-maryport-with-layout-effects) · [Cue projection](../src/maryport_live/layout_effects.rs) · [Replay tests](../tests/maryport_layout_effects_cli.rs) |
| 8 | Live text and voice operation (passing) | Submit a named booked movement as text or a reviewed speech transcript. See the interpreted intent and interlocking decision. Refuse ambiguous or stale requests, and let the opening passenger service depart automatically if no request succeeds. | [Dispatch by text or voice](effects.md#dispatch-maryport-by-text-or-voice) · [Live intent replay](../tests/maryport_live_language_cli.rs) |
| 9 | Whole-session fault and restart recovery (passing) | Rehearse detector and point faults, cab and command-station loss, and an interrupted freight job. Restore train positions, detached stock, timetable state and route locks. Require fresh evidence and acknowledgement before movement resumes. Replay rejects reordered or duplicate proof. | [Live recovery](protection.md#recover-a-live-maryport-session) · [Checkpoints](../src/maryport_checkpoint.rs) · [Replay tests](../tests/maryport_operating_session_cli.rs) |
| 10 | Installed virtual rehearsal (passing) | Run the autonomous timetable and moving phone handover on a clean install. Retain TV and phone captures and replay reports for that build. Exercise the operator interfaces in browser regression checks. | [Rehearsal procedures](verification.md#rehearse-the-reference-sequences) · [GUI regression checks](verification.md#verify-browser-guis) |
| 11 | Virtual release qualification (passing) | Run 10,000 generated conflict scenarios and eight simulated hours under an independent lock audit. Measure event and command latency, CPU and memory at six fleet sizes. Restore an active checkpoint in both directions between compatible packages. | [Qualification procedure](verification.md#qualify-the-virtual-release) · [Timetable benchmark](reference.md#benchmark-timetable-scalability) |

### Physical Maryport after B08 approval

B08 remains parked while the layout is unbuilt. Procurement and any powered test
require owner approval. The virtual roadmap can run in parallel with layout
construction.

| Order | Outcome | What earns a pass | Starting point |
| --- | --- | --- | --- |
| 12 | Qualify the isolated bench | Record the actual command station, turnout feedback, BD4N and Pico 2 wiring, and independent cut-out during cold checks. After approval, pass the no-stock test, then measure one locomotive's stopping response and set the operating limits from those measurements. | [B08 adapter and supervised authority](bench.md#b08-dcc-ex-adapter) · [Pico 2 monitor](../firmware/bd4n-pico2/README.md) |
| 13 | Commission Maryport a route at a time | Verify layout topology, both lift-out spans, turnout end positions, detectors and signals. Prove that the actual shunter and wagon can be detected through set-out, pickup and tail clearance. Record observed speeds and stop margins before placing two trains under automatic control. | [Maryport R12 mapping](start.md#run-the-maryport-r12-scenario) · [Wagon pickup](goods.md#run-the-wagon-pickup) · [B08 authority](bench.md#supervised-bench-authority) |
| 14 | Run both demonstrations on the layout | Film a full autonomous passenger and goods session with physical signals, sound and lighting. In a second run, take one moving train on the phone, show a supervised stop, hand back, and finish the timetable. Capture the TV, cab and layout together so ownership, signal changes and independent traffic are visible. Record the software revision, layout configuration and observed limits for owner acceptance before any beta release. | [Live TV and cab](operations.md#operate-live-maryport) · [WiThrottle](reference.md#take-over-with-withrottle) · [Repository verification](verification.md#verify) |
