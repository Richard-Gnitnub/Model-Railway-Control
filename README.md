# Model Railway Control

An open-source model railway controller for headless simulation, manual throttles and automated operation. British Rail practice is the first reference for operating rules. The common control model supports separate operating policies.

[Roadmap to the Afton Canyon demonstrations](#roadmap-to-the-afton-canyon-demonstrations)

## Progress

| Stage | Status | Outcome | In the repository |
| --- | --- | --- | --- |
| B00 | Passing | One virtual locomotive stops at the end of a terminal block. | [Scenario](tests/fixtures/b00.json) · [Tests](tests/b00_cli.rs) |
| B01 | Passing | One virtual locomotive runs autonomously around a continuous loop. | [Scenario](tests/fixtures/b01.json) · [Tests](tests/b01_cli.rs) |
| B02 | Passing | Two trains share a passing loop under exclusive route locks. | [Scenario](tests/fixtures/b02.json) · [Tests](tests/b02_cli.rs) |
| B03 | Passing | A shunter reverses through a Maryport-style headshunt into a goods siding. | [Scenario](tests/fixtures/b03.json) · [Tests](tests/b03_cli.rs) |
| B04 | Passing | WiThrottle takeover and return to automation preserve route locks. | [Scenario](tests/fixtures/b04.json) · [Tests](tests/b04_cli.rs) |
| B05 | Passing | Four virtual trains run scheduled movements. | [Scenario](tests/fixtures/b05.json) · [Tests](tests/b05_cli.rs) |
| B06 | Passing | Conflicting double-track crossover movements run in turn. | [Scenario](tests/fixtures/b06.json) · [Tests](tests/b06_cli.rs) |
| B07 | Passing | Validated natural-language requests pass through the simulator's route lock and reversal checks. | [Scenario](tests/fixtures/b07.json) · [Tests](tests/b07_cli.rs) |
| B08 | Parked | Offline bench software verified. Physical qualification awaits construction of the layout. | [Adapter](#b08-dcc-ex-adapter) · [Pico 2 monitor](firmware/bd4n-pico2/README.md) |
| B09 | Passing | Eight virtual trains complete a timetable on a connected railway. | [Scenario](tests/fixtures/b09.json) · [Tests](tests/b09_cli.rs) · [TV display](#watch-the-simulation-on-a-tv) |
| B10 | Benchmarked | Fleets of 2, 4, 8, 16, 32 and 64 virtual trains complete and replay their timetables. | [Workloads](src/benchmark_workload.rs) · [Tests](tests/b10_cli.rs) · [Benchmark](#benchmark-timetable-scalability) |
| B11 | Passing | Passenger and goods movements share the full Maryport R12 track plan. | [Scenario](tests/fixtures/b11.json) · [Tests](tests/b11_cli.rs) · [Track mapping](#run-the-maryport-r12-scenario) · [TV display](#watch-the-simulation-on-a-tv) |
| P11 | Passing | Drive one virtual Maryport shunter from a browser cab while the TV shows live traffic and route authority. | [Live session](#operate-live-maryport) · [Controller](src/maryport_live.rs) · [Tests](tests/maryport_live_cli.rs) |
| Maryport detector-loss drill | Passing | A passenger train stops short of the Up lift-out and keeps its route locked until fresh feedback and cab acknowledgement. | [Drill](#run-the-detector-loss-drill) · [Interlocking](src/handover.rs) · [WiThrottle and replay tests](tests/drill_withrottle_cli.rs) |
| Maryport restart recovery drill | Passing | A restarted simulator restores the lift-out hold and route locks. Fresh feedback and cab acknowledgement are required before motion. | [Drill](#run-the-restart-recovery-drill) · [Checkpoint](src/maryport_checkpoint.rs) · [Process and replay tests](tests/drill_withrottle_cli.rs) |
| Maryport braking pilot | Passing | A profiled passenger train obeys an approach speed cap and brakes short of the Up lift-out under lock. | [Pilot and TV](#run-the-braking-pilot) · [Profile](tests/fixtures/maryport-braking-profile.json) · [Motion](src/shunting.rs) · [WiThrottle and replay tests](tests/drill_withrottle_cli.rs) |
| Maryport emergency-stop drill | Passing | The browser cab stops both virtual trains under lock. TV shows the latch until an operator resets it after verified standstill. | [Drill](#run-the-emergency-stop-drill) · [Interlocking](src/handover.rs) · [WiThrottle and replay tests](tests/drill_withrottle_cli.rs) |
| Maryport Up lift-out signal | Passing | The TV signal clears for a proved route, returns to red on detector loss, and protects the lift-out until recovery. | [Signal drill](#run-the-up-lift-out-signal-drill) · [Signal configuration](tests/fixtures/maryport-up-liftout-signal.json) · [Interlocking](src/handover.rs) · [WiThrottle and replay tests](tests/drill_withrottle_cli.rs) |
| Maryport XO2 Up point-proof drill | Passing | Commanded and observed point positions appear on TV. Disagreement holds the signal at red and stops the passenger under lock. | [Point-proof drill](#run-the-xo2-up-point-proof-drill) · [Interlocking](src/handover.rs) · [WiThrottle and replay tests](tests/drill_withrottle_cli.rs) |
| Maryport wagon set-out | Passing | The shunter leaves a wagon in the goods siding and withdraws. The wagon keeps the siding occupied while the passenger completes its run. | [Set-out and TV](#run-the-wagon-set-out) · [Occupancy](src/shunting.rs) · [Replay tests](tests/drill_withrottle_cli.rs) |
| Maryport wagon set-out call | Passing | TV announces the parked wagon once the shunter stops in the headshunt and fresh siding feedback agrees with the detached wagon's position. | [Radio cue and TV](#hear-the-wagon-set-out-call) · [Cue projection](src/maryport_live/layout_effects.rs) · [Replay tests](tests/maryport_layout_effects_cli.rs) |
| Maryport false-clear drill | Passing | The siding detector reports clear against a parked wagon. TV shows the disagreement and the controller refuses siding entry while the passenger finishes. | [Drill and TV](#run-the-false-clear-drill) · [Interlocking](src/handover.rs) · [Replay tests](tests/drill_withrottle_cli.rs) |
| Maryport occupied-siding restart drill | Passing | The parked wagon and passenger route locks survive a simulator restart. Recovery requires verified standstill, fresh occupied feedback and cab acknowledgement. | [Drill and TV](#run-the-occupied-siding-restart-drill) · [Checkpoint](src/maryport_checkpoint.rs) · [Process and replay tests](tests/drill_withrottle_cli.rs) |
| Maryport wagon pickup | Passing | Restricted authority takes the shunter to the parked wagon at crawl speed. Coupling and withdrawal preserve the siding and point locks. | [Pickup and TV](#run-the-wagon-pickup) · [Motion](src/shunting.rs) · [Replay tests](tests/drill_withrottle_cli.rs) |
| Maryport train separation | Passing | A coupling failure leaves the wagon in the siding. The shunter stops under retained locks while the passenger completes its own run. | [Drill and TV](#run-the-train-separation-drill) · [Interlocking](src/handover.rs) · [Replay tests](tests/drill_withrottle_cli.rs) |
| Maryport R13 track display | Virtual | TV, cab and replay follow the accepted centrelines at a uniform scale. North points right. | [Track SVG](tools/tv-display/maryport-r13.svg) · [Reading the diagram](#reading-the-maryport-diagram) · [Display checks](tools/gui-checks/displays.spec.mjs) |
| Maryport accessory node | Virtual | 08317 waits for P01 and S01. Inject a jam, broken lead or node loss and watch the contacts and three route locks on TV. | [Drill](#run-the-virtual-accessory-node) · [Diagrams and bench BOM](docs/accessories/README.md) · [Replay tests](tests/maryport_accessory_node.rs) · [Browser checks](tools/gui-checks/accessory.spec.mjs) |
| Maryport R13 brake retest restart | Virtual | Restart with 08317 recoupled. Both trains stay stopped under lock until fresh occupancy and a new brake pass are acknowledged. TV shows the hold at 4K and Full HD. | [Restart drill](#restart-during-the-r13-brake-retest) · [Replay tests](tests/maryport_brake_retest.rs) · [TV checks](tools/gui-checks/tv.spec.mjs) |
| Maryport R13 brake retest | Virtual | After recoupling, 08317 stays under lock until a new brake test passes and the cab acknowledges that attempt. The passenger can finish independently. | [Drill](#run-the-r13-brake-retest-after-recoupling) · [Brake proof](src/handover/brake_test.rs) · [Replay](tests/maryport_brake_retest.rs) |
| Maryport R13 brake test | Virtual | Shunter 08317 waits under lock for fresh brake application and release after coupling. TV shows progress and the cab can inject stale or failed feedback. | [Drill](#run-the-r13-brake-test-drill) · [Withdrawal check](src/handover/brake_test.rs) · [Replay](tests/maryport_brake_test.rs) |
| Maryport R13 and pickup call | Virtual | 08317 propels the wagon through XO3 into the siding. After collection, the crew report the whole train clear once stopped in the headshunt. | [R13](tests/fixtures/maryport-r13.json) · [Route tests](tests/maryport_r13.rs) · [Radio and replay](src/maryport_live/pickup_radio.rs) · [Run](#run-the-wagon-pickup) |
| Maryport separation call | Virtual | Shunter 08317 reports a split to Maryport box once it has stopped under lock. TV highlights the speaker when a local recording plays. | [Playback](#hear-the-separation-call) · [Cue and replay](src/maryport_live/separation_radio.rs) · [Browser checks](tools/gui-checks/tv.spec.mjs) |
| Maryport R12 separation recovery | Passing | Fresh occupied feedback, verified standstill and confirmed contact allow recoupling. Cab acknowledgement allows withdrawal under the same locks. | [Recovery and TV](#run-the-separation-recovery-drill) · [Interlocking](src/handover.rs) · [Replay tests](tests/drill_withrottle_cli.rs) |
| Live Maryport operating session | Passing | Passenger services and wagon set-out and pickup share one timetable. The passenger advances during a moving shunter takeover, with route authority retained on handback. | [Live timetable and TV](#run-the-live-maryport-timetable) · [Schedule](src/maryport_schedule.rs) · [Replay tests](tests/maryport_operating_session_cli.rs) |
| Maryport timetable signals | Passing | Signals protect each booked route entrance and both lift-outs. A virtual proof loss stops the passenger short under lock while the shunter continues. | [Signalled timetable](#run-the-signalled-maryport-timetable) · [Signal configuration](tests/fixtures/maryport-timetable-signals.json) · [Replay tests](tests/maryport_timetable_signals_cli.rs) |
| Engine Driver moving handover | Passing on an Android emulator | The stock app takes and returns the moving shunter with its locks held. The passenger departs during the cab lease. | [Phone and TV rehearsal](#rehearse-moving-takeover-with-engine-driver) · [Takeover, disconnect and replay tests](tests/maryport_engine_driver_cli.rs) |
| Maryport driving physics | Passing | Light and heavy consists accelerate and brake differently on the same grade. TV shows wheel slip, sanding and stopping distance. Automatic and manual control stop short of red under lock. | [Physics comparison and TV](#run-the-maryport-driving-physics-comparison) · [Traction model](src/shunting/traction.rs) · [Replay tests](tests/maryport_driving_physics_cli.rs) |
| Maryport locomotive cab | Passing | The Class 37 cab drives under a retained route and exercises AWS. A separate freight cab exercises distributed power and three braking controls. TV shows the drive state and any intervention. | [Cab and TV](#drive-the-maryport-locomotive-cab) · [Control authority](src/handover/cab_controls.rs) · [Replay tests](tests/maryport_locomotive_cab_cli.rs) |
| Maryport TV and phone operator station | Passing | The fullscreen TV shows live services, route locks, signal proof and cab ownership. A phone scans a pairing QR, selects a train and takes over under its existing route. Independent cab timeouts preserve authority on disconnect. | [Run the operator station](#run-the-tv-and-phone-operator-station) · [Live web server](src/maryport_http.rs) · [Replay tests](tests/maryport_operator_station_cli.rs) |
| Maryport layout sound, lighting and weather | Passing | The live layout follows a day and night clock, with clear, rain and fog scenes. Movement sounds and crew calls follow verified operating events. Display effects can be muted or switched off while the timetable runs. | [Run layout effects](#run-maryport-with-layout-effects) · [Cue projection](src/maryport_live/layout_effects.rs) · [Replay tests](tests/maryport_layout_effects_cli.rs) |
| Maryport operating date and diagram | Virtual | Pick a date in the cab. TV follows daily light times and UK clock changes. The simplified R12 panel shows north to the right. | [Calendar](src/maryport_live/layout_effects/calendar.rs) · [Diagram](#reading-the-maryport-diagram) · [Replay tests](tests/maryport_seasons.rs) |
| Maryport displays and seasons | Virtual | TV and cab share one weather report and seasonal daylight times. The schematic stays steady as conditions change. Live screens wait for the first controller snapshot. | [Seasonal daylight](#maryport-weather-and-daylight) · [Replay and restart](tests/maryport_seasons.rs) · [Browser checks](tools/gui-checks/displays.spec.mjs) |
| Maryport live text and voice commands | Passing | The cab accepts typed requests and reviewed voice transcripts. Both use B07 validation and the current timetable and signal authority. Replay verifies the interpreted intent and result. | [Dispatch by text or voice](#dispatch-maryport-by-text-or-voice) · [Live validation](src/maryport_live/live_language.rs) · [Replay tests](tests/maryport_live_language_cli.rs) |
| Maryport whole-session recovery | Passing | A virtual fault or interrupted session stops under the retained route locks. Restart restores the trains, wagon and timetable. The cab needs fresh proof and acknowledgement to resume. | [Recover a session](#recover-a-live-maryport-session) · [Checkpoint store](src/maryport_checkpoint.rs) · [Replay tests](tests/maryport_operating_session_cli.rs) |
| Maryport installed virtual rehearsal | Passing | Both Afton Canyon operating sequences run from a clean virtual install. The autonomous service completes with layout effects. The phone takes and returns a moving train under the same route locks while the other service runs. | [Rehearsal procedures](#rehearse-the-reference-sequences) · [GUI regression checks](#verify-browser-guis) |
| Maryport virtual release qualification | Passing | The 10,000-case conflict corpus and eight simulated hours show zero conflicting grants. The 2–64-train benchmarks complete and replay. Upgrade and rollback recover the occupied siding and retained route authority. | [Qualification procedure](#qualify-the-virtual-release) · [Conflict and endurance checks](tests/maryport_qualification.rs) · [Timetable benchmarks](#benchmark-timetable-scalability) |
| R02 control review | Virtual and offline checks | Faults invalidate stale proof. Lost feedback protects block entrances and route locks. Paired phones and Class 37 recovery retain separate cab authority. | [Findings and regression map](docs/control-review.md) · [Hosted checks](#verify) |
| Maryport protection regressions | Virtual | Signals stay red when proof fails. Emergency and station holds need separate releases. XO3 stays locked until the tail clears. Restart retains routes granted through the cab. | [Signals](tests/maryport_timetable_signals_cli.rs) · [Emergency stops](tests/maryport_emergency_stop.rs) · [Route locks](tests/maryport_qualification.rs) · [Restart](tests/maryport_recovery_integrity.rs) |
| Maryport cab disconnects | Virtual | The TV and dispatcher process cab loss between ticks. Old commands cannot renew a reconnected cab. Route locks stay held during braking. | [HTTP timeouts](src/maryport_http/timeouts.rs) · [Reconnects](tests/maryport_cab_disconnect.rs) · [Phone queue](src/maryport_http/phone.rs) · [WiThrottle](src/withrottle.rs) |
| Maryport checkpoint recovery | Virtual | Reject damaged journals before changing the railway. An interrupted write preserves the last committed session. A second restart keeps the locks and requires fresh proof. | [Corruption](src/maryport_checkpoint/corruption.rs) · [Interrupted writes](src/maryport_checkpoint/interruption.rs) · [Process restarts](tests/maryport_operating_session_cli.rs) · [Evidence](docs/control-review.md#checkpoint-recovery) |

## Roadmap to the Afton Canyon demonstrations

The goal is to run the two Afton Canyon demonstrations on Maryport. First, watch a complete passenger and goods session run itself with working signals, sound and lighting. Then take over one moving train from a phone, drive it under signal and speed supervision, and hand it back while the rest of the railway keeps running where routes permit. [Autonomous railway](https://www.youtube.com/watch?v=bvgdUng6Tgg&t=75s) · [Sound and environment](https://www.youtube.com/watch?v=bvgdUng6Tgg&t=170s) · [Layout operation](https://www.youtube.com/watch?v=bvgdUng6Tgg&t=257s) · [Phone handover](https://www.youtube.com/watch?v=47D3Tf7XDhg&t=131s).

The [signalled Maryport timetable](#run-the-signalled-maryport-timetable) brings the R12 track plan, goods drills and movement protection into one continuous session. The [Engine Driver rehearsal](#rehearse-moving-takeover-with-engine-driver) covers moving handover from the stock Android app. The [browser locomotive cab](#drive-the-maryport-locomotive-cab) adds driving controls to the [load, grade and adhesion model](#run-the-maryport-driving-physics-comparison). The [TV and phone operator station](#run-the-tv-and-phone-operator-station) shows the timetable to observers and paired cabs. [Layout effects](#run-maryport-with-layout-effects) add a clock, weather and event-driven audio. [Live text and voice commands](#dispatch-maryport-by-text-or-voice) let a dispatcher request a booked move. [Whole-session recovery](#recover-a-live-maryport-session) restores the timetable and retains authority after a restart. The [installed rehearsal](#rehearse-the-reference-sequences) covers both reference sequences. [Virtual release qualification](#qualify-the-virtual-release) covers generated conflicts, endurance, scalability and compatibility.

### Virtual Maryport

| Order | Outcome | What earns a pass | Starting point |
| --- | --- | --- | --- |
| 1 | Live Maryport operating session (passing) | Start one timetable on the full R12 plan with at least two virtual trains. The passenger stops at the platform and continues its circuit. The goods job sets out and later collects its wagon. Take over and return the moving shunter in the existing browser cab. On TV, see why a conflicting train waits, see the passenger advance on its own route, and see both jobs finish. Replay reproduces the session and handover. | [Live timetable and TV](#run-the-live-maryport-timetable) · [Schedule](src/maryport_schedule.rs) · [Live controller](src/maryport_live.rs) |
| 2 | Working signals and movement protection (passing) | Signals protect each booked route entrance and both lift-outs. TV shows aspects, point proof and approach limits. An excessive cab demand is refused, and a signal at danger triggers braking short under lock. Signals return to danger after passage, and route locks release after verified train-tail clearance. | [Signalled timetable](#run-the-signalled-maryport-timetable) · [Configuration](tests/fixtures/maryport-timetable-signals.json) · [Replay tests](tests/maryport_timetable_signals_cli.rs) |
| 3 | Moving takeover on stock Engine Driver (passing on an emulator) | Connect the stock Android app and take one moving train. Both ownership changes preserve speed, direction and route locks until the next valid driving command. See the other train depart while the lease is held. Return the train from its observed position and speed, then watch it complete its next scheduled leg. TCP tests contest the lease and drop a cab connection under retained locks. | [Phone and TV rehearsal](#rehearse-moving-takeover-with-engine-driver) · [WiThrottle gateway](src/withrottle.rs) · [Handover and replay tests](tests/maryport_engine_driver_cli.rs) |
| 4 | Driving physics for load, grade and adhesion (passing) | Drive light and heavy consists over the same grade. Recorded acceleration and stopping distance differ with mass. A low-adhesion run shows wheel slip. Reduce demand and apply sand to recover grip. Automatic and manual control stop short of red under route locks. | [Physics comparison](#run-the-maryport-driving-physics-comparison) · [Presets](tests/fixtures/maryport-driving-physics.json) · [Replay tests](tests/maryport_driving_physics_cli.rs) |
| 5 | Locomotive cab with realistic controls (passing) | Drive the Class 37 from an original browser desk with a reverser, power, two brakes, horn and AWS. Use the separate freight consist to compare local and remote traction, automatic and independent air brakes, and dynamic braking. Both cabs show observed speed and the protected limit. | [Drive the cab](#drive-the-maryport-locomotive-cab) · [Traction model](src/shunting/traction.rs) · [Replay tests](tests/maryport_locomotive_cab_cli.rs) |
| 6 | Fullscreen TV and phone operator station (passing) | A shared TV shows current and next services, occupancy, point and signal state, route authority, cab owner and holds. A paired phone can select and take over an authorised train. A disconnected TV marks its state stale and resynchronises. A disconnected cab stops only its own train under the existing locks. | [TV and phone operator station](#run-the-tv-and-phone-operator-station) · [Live web server](src/maryport_http.rs) · [Replay tests](tests/maryport_operator_station_cli.rs) |
| 7 | Layout sound, lighting and weather (passing) | Hear train movement sounds, follow the day and night clock and select a weather scene. The driver reports an unexpected stop at danger after verified standstill. The crew requests a brake test after verified coupling. | [Run layout effects](#run-maryport-with-layout-effects) · [Cue projection](src/maryport_live/layout_effects.rs) · [Replay tests](tests/maryport_layout_effects_cli.rs) |
| 8 | Live text and voice operation (passing) | Submit a named booked movement as text or a reviewed speech transcript. See the interpreted intent and interlocking decision. Refuse ambiguous or stale requests, and let the opening passenger service depart automatically if no request succeeds. | [Dispatch by text or voice](#dispatch-maryport-by-text-or-voice) · [Live intent replay](tests/maryport_live_language_cli.rs) |
| 9 | Whole-session fault and restart recovery (passing) | Rehearse detector and point faults, cab and command-station loss, and an interrupted freight job. Restore train positions, detached stock, timetable state and route locks. Require fresh evidence and acknowledgement before movement resumes. Replay rejects reordered or duplicate proof. | [Live recovery](#recover-a-live-maryport-session) · [Checkpoints](src/maryport_checkpoint.rs) · [Replay tests](tests/maryport_operating_session_cli.rs) |
| 10 | Installed virtual rehearsal (passing) | Run the autonomous timetable and moving phone handover on a clean install. Retain TV and phone captures and replay reports for that build. Exercise the operator interfaces in browser regression checks. | [Rehearsal procedures](#rehearse-the-reference-sequences) · [GUI regression checks](#verify-browser-guis) |
| 11 | Virtual release qualification (passing) | Run 10,000 generated conflict scenarios and eight simulated hours under an independent lock audit. Measure event and command latency, CPU and memory at six fleet sizes. Restore an active checkpoint in both directions between compatible packages. | [Qualification procedure](#qualify-the-virtual-release) · [Timetable benchmark](#benchmark-timetable-scalability) |

### Physical Maryport after B08 approval

B08 remains parked while the layout is unbuilt. Procurement and any powered test require owner approval. The virtual roadmap can run in parallel with layout construction.

| Order | Outcome | What earns a pass | Starting point |
| --- | --- | --- | --- |
| 12 | Qualify the isolated bench | Record the actual command station, turnout feedback, BD4N and Pico 2 wiring, and independent cut-out during cold checks. After approval, pass the no-stock test, then measure one locomotive's stopping response and set the operating limits from those measurements. | [B08 adapter and supervised authority](#b08-dcc-ex-adapter) · [Pico 2 monitor](firmware/bd4n-pico2/README.md) |
| 13 | Commission Maryport a route at a time | Verify layout topology, both lift-out spans, turnout end positions, detectors and signals. Prove that the actual shunter and wagon can be detected through set-out, pickup and tail clearance. Record observed speeds and stop margins before placing two trains under automatic control. | [Maryport R12 mapping](#run-the-maryport-r12-scenario) · [Wagon pickup](#run-the-wagon-pickup) · [B08 authority](#supervised-bench-authority) |
| 14 | Run both demonstrations on the layout | Film a full autonomous passenger and goods session with physical signals, sound and lighting. In a second run, take one moving train on the phone, show a supervised stop, hand back, and finish the timetable. Capture the TV, cab and layout together so ownership, signal changes and independent traffic are visible. Record the software revision, layout configuration and observed limits for owner acceptance before any beta release. | [Live TV and cab](#operate-live-maryport) · [WiThrottle](#take-over-with-withrottle) · [Repository verification](#verify) |

## System architecture

The simulation stages use the virtual railway. The B08 adapter targets EX-CommandStation directly over native DCC-EX TCP. JMRI remains an optional integration target.

```mermaid
flowchart LR
  subgraph SIM["B00–B07, B09–B11 and live Maryport · Simulation"]
    Scenario["Scenario"] --> Sim["Rust simulation controller"]
    Dialogue["Text or reviewed speech transcript"] -->|Validated booked movement request| Sim
    Sim <--> Virtual["Virtual station and observations"]
    Sim --> Replay["Deterministic report and replay"]
    Sim <-->|Detector hold or operating journal| Checkpoint["Restart checkpoint"]
    Replay --> Display["Local TV display"]
    Cab["Local or paired phone cab"] -->|Selected train lease and commands| Sim
    EngineDriver["Engine Driver"] -->|WiThrottle lease and speed requests| Sim
    Sim -->|Live state| Display
    Sim -->|Verified events and virtual clock| Effects["Layout sound, lighting and weather"]
    Effects --> Display
  end
  subgraph BENCH["B08 · Supervised physical bench"]
    Operator["On-site operator"] -->|Typed intents and physical confirmation| Authority["Rust route authority"]
    Authority -->|Approved speed, point and stop requests| Adapter["Native DCC-EX TCP adapter"]
    Adapter -->|Commands| Station["EX-CommandStation"]
    Station -->|Status and sensor reports| Adapter
    Adapter -->|Mapped occupancy and point feedback| Authority
    Station -->|Traction and point outputs| Rig["Isolated bench"]
    Rig --> Monitor["BD4N and independent DCC power monitor"]
    Monitor -->|Supervised inputs| Station
    Operator --> Cutout["Independent physical power cut-out"]
    Cutout -->|Interrupts traction power| Rig
  end
  Authority -.-> Future["JMRI · possible future backend"]
```

## Run the virtual accessory node

This local exercise uses a single test site from the [control drawings and B08 options](docs/accessories/README.md). The Rust controller owns the locks. Two virtual servos move the blades and arm. Four separate end contacts report their positions. The [R13 operating timetable](src/maryport_schedule.rs) supplies the opening shunter request from the Up to the goods siding. The drill maps that request onto P01 and S01, the two test identifiers. It never grants a route on the full layout. Engine Driver and physical B08 remain separate.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html 127.0.0.1:8890 250 --accessory-node-drill
```

Open the [cab](http://127.0.0.1:8890/cab) and [TV](http://127.0.0.1:8890/tv) on the same computer. This mode uses its embedded display and accepts no additional options. Connect the TV as a second screen for Full HD or 4K.

1. Select **Request route**. Look for three locks, P01 proved Reverse and then S01 proved Clear. Select **Drive 08317**. The controller releases the route only after the tail clears and S01 proves Danger.
2. **Reset drill** after completion. Try **Jam point** before requesting the route, or **Cut node power** when ready. Verify the difference between requested position, last servo position and observed contacts. Try **Request conflicting route**.
3. Select **Restore feedback** or **Recover wagon** to simulate repair. After fresh contact readings, detector recovery and standstill, select **Acknowledge recovery**. If the train still has distance to run, wait for fresh Clear proof and select **Drive 08317** again.
4. **Download replay** before resetting. Run `target/release/model-railway-control replay maryport-accessory.json` to reconstruct the recorded actions, refusals, observations and locks. Reset starts a new recording.

| Case | What the [Rust checks](tests/maryport_accessory_node.rs) and [display checks](tools/gui-checks/accessory.spec.mjs) exercise |
| --- | --- |
| VA01 | Both servos travel in sequence. The controller rejects movement during travel and protects all three resources. |
| VA02 | Jam either linkage or make both point contacts. Missing or contradictory proof prevents departure. |
| VA03 | Drop Wi-Fi or restart the node. Keep the point in place, reject late messages and require recovery. |
| VA04 | Lose power with the arm at Clear. Show its unverified position and deny authority even with Danger requested. |
| VA05 | Break a contact lead, lose the feeder, freeze the heartbeat or detach a wagon. Hold through detector recovery and tail clearance. |
| VA06 | Reject duplicate exported IDs and altered replay evidence. Check repeatable runs with valid IDs. |

The clock pauses at operator decisions. Each servo takes four ticks, a jam times out at six and detector recovery takes at least three. The train advances 5% per tick with a one-tick tail delay. Faults stop simulated travel immediately. These illustrative timings and injected network events establish no real Wi-Fi, stopping or electrical limits. No node, DCC station, physical phone interface or track connection is opened.

## Run the headless simulation

For Linux x86-64, download the `maryport-<commit>` artefact from a successful [verification run](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/workflows/bootstrap.yml) on trusted `main`. Use the matching source checkout for the examples and fixtures. Extract the downloaded ZIP, then unpack `maryport.tar` in the repository root. It contains the executable and offline TV tested together by Actions. Keep any customised TV bundle in a separate directory before unpacking.

The examples below run the simulator. The [verification workflow](#verify) compiles it using [rustup](https://rustup.rs/) and the [pinned toolchain](rust-toolchain.toml).

```sh
target/release/model-railway-control simulate tests/fixtures/b09.json > b09-report.json
target/release/model-railway-control replay b09-report.json
```

The B03 fixture follows the Workington throat of Maryport R12 with synthetic lengths. The shunter runs from the Up main via the XO3 crossover lead into the headshunt under one route lock. It stops clear of the points, reverses, and runs back through the yard turnout into the goods siding. The reversal changes which end leads while the train stays in place. Each tick samples its position and occupied blocks. Locked resources stay held through a contained stop. The points and train observations are simulated.

The B05 timetable gives each movement a locomotive, route and earliest departure tick. On each tick the dispatcher records arrivals at confirmed contained stops, then tries the departures that are due. A route conflict or occupied block makes that train wait. Other trains can leave on clear, disjoint routes. Ties use timetable row order. An onward movement waits for the train's preceding movement to complete. Reports include each reservation decision, actual departure and arrival ticks, and movements still waiting at the end of the run.

In the B06 fixture, train A runs east from the upper track through the west crossover, along the lower track, and back to the upper track through the east crossover. Train B requests a westbound route through the same west point in its normal setting. It waits through A's contained stop, including ticks when B's destination is visibly clear but the point is still locked. B departs on tick 9 and stops on tick 11. The straight routes on each track can run in parallel.

B09 uses a connected four-station ring with 24 blocks, 16 points and 12 routes. Eight initial services compete for four station throats. Four onward services use the links between stations. Train lengths range from 290 to 420 mm and cruise speeds from 300 to 450 mm per tick. The fixture uses 21 explicit ticks with no random inputs. All 12 services finish by tick 19.

The same commands accept the simulation fixtures in the progress table. Reports contain the input scenario, initial state and per-event state. Each tick reports position in millimetres and speed in millimetres per tick. Replay rebuilds the report from a fresh simulation and exits nonzero if it differs. Use `-` in place of either input filename to read JSON from standard input.

## Run the Maryport R12 scenario

```sh
target/release/model-railway-control simulate tests/fixtures/b11.json > b11-report.json
target/release/model-railway-control replay b11-report.json
```

B11 represents both running circuits, the Down platform line through T1 and T2, the Workington and Carlisle crossovers XO1 and XO2, and the XO3 goods siding and headshunt. The two north-east lift-out tracks are separate blocks. Fixed joins describe the rail connections at the span boundaries. Routes lock the blocks on both sides of a join and keep the real points locked until the train stops with its tail clear.

The shunter reaches the headshunt before a stopped reversal into the goods siding. The passenger train waits for conflicting authority to clear, leaves the platform via XO1, crosses the Up lift-out span and returns to the Down line via XO2. It crosses the Down span on its way back to the 1,250 mm platform berth. Block lengths use rounded dimensions from the plan. The lift-out is installed for this simulation. The TV diagram is schematic.

## Watch the simulation on a TV

Use the standalone display from the [Actions package](#run-the-headless-simulation). The workflow generates it with Python 3 from the release executable and replay fixtures.

Open `target/tv-display/index.html` in a browser. Choose **Fullscreen** on the computer connected to the TV. For a 4K TV, select 3840 × 2160 on the connected computer and start with 100% browser zoom. The live TV view scales the controls and track labels for UHD. For larger desktop controls, try 200% display scaling with the same 4K video output. Full HD at 1920 × 1080 also works. The diagram resizes automatically. Maryport R13 opens first. Use the scenario selector for the B11 Maryport R12 replay, B03 Maryport shunt, B05 four-train timetable, B06 double-track crossover or B09 eight-train timetable. The display shows block occupancy, route locks, train status and recorded dispatch decisions. The [generator](tools/tv-display/build-data.py) verifies the Rust replay before embedding the frames. The HTML runs offline.

### Reading the Maryport diagram

The TV and cab select the schematic for the running plan. Both diagrams turn the layout 90° clockwise. **North points right**, towards Carlisle. Workington is on the left. The platform runs across the top. The siding follows the inside of the Workington bend and the two lift-out spans curve around the lower right. Each plan has 19 blocks, eight points and six fixed joins.

The [R13 display SVG](tools/tv-display/maryport-r13.svg) traces the accepted plan. Each line follows one block from A to B. The drawing uses millimetres with north along the horizontal axis and east down the screen. TV, cab and replay fit both axes at the same scale. The platform, lift-out, turnouts, stock and signals share this frame. Only the historical R12 schematic widens the track spacing.

The simulator places stock by distance along each block. The headshunt ends at the stopping berth, about 12 mm before the buffer shown on the drawing. The short extension carries no movement authority.

On [R13](tests/fixtures/maryport-r13.json) the common legs of XO3 are the east section of the Up main and the deep goods siding. The shunter propels through the crossover into the siding, stops clear of the yard turnout and reverses to reach the headshunt. A direct crossover-to-headshunt move is impossible. The 1,126 mm simulated headshunt block includes the approach and shared track. The nominal stopping berth is only 280 mm for the 260 mm consist. All distances are rounded model inputs pending physical checks.

Use `--wagon-pickup` for R13 or `--maryport-r13 --layout-effects` for its eight-movement signalled timetable with radio. Add `--maryport-r13` to the other wagon drills to use the revised route. Existing B11 and unflagged historical timetable and separation demonstrations retain R12 geometry and timings. Recorded sessions replay against their own plan.

Pale lines show clear track, cyan marks a locked route, amber marks occupancy and purple dashes indicate unknown feedback. Where a train occupies a locked block, cyan edges remain visible. **Details** adds block names and point indications without changing the train positions or issuing a command. Smaller screens show fewer labels. Faults, signal aspects and the lock list remain available in both views.

## Operate live Maryport

Start the [packaged simulator](#run-the-headless-simulation) from the repository root.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html 127.0.0.1:8766 650
```

Open the [browser cab](http://127.0.0.1:8766/cab) on the computer. Open the [live TV view](http://127.0.0.1:8766/tv) on its TV output and choose **Fullscreen**. Both views follow the same virtual railway. The TV shows live positions, occupancy, point settings and route locks. The cab also shows who controls the shunter and its requested and observed speeds.

Start a session in the cab. Wait for the shunter to clear the headshunt and start moving into the goods siding. Take control, change speed and wait for the cab to show the observed speed before returning to automation. The shunter keeps its route authority throughout the handover. The passenger follows its available routes while the cab is in use. After six seconds without a cab heartbeat, the simulator requests a stop and retains route authority. Reacquire the stopped shunter from a cab to resume.

Download the recording from the completed session and verify it with `target/release/model-railway-control replay maryport-live-report.json`. The recording contains the applied events, observations and ownership transitions. The loopback simulator uses the virtual command station.

## Run the live Maryport timetable

Use the [local TV bundle](#watch-the-simulation-on-a-tv), then start the operating session.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8812 650 --operating-session
```

Open the [browser cab](http://127.0.0.1:8812/cab) and the [TV view](http://127.0.0.1:8812/tv). Start the timetable in the cab. The passenger waits while the opening shunt holds the shared route. Watch the timetable show the reason and the actual departure once the route clears.

Take over the moving shunter as it leaves the headshunt for the goods siding. Watch the passenger run on its separate route. Return the shunter to automation while it is moving. Both transfers preserve the current speed, direction and route locks. Automation sets out the wagon, later returns at crawl speed to collect it, and clears the siding once the wagon tail passes. The passenger stops at the platform and runs its next scheduled leg.

Use **Download replay** after both jobs finish. The recording includes timetable results, cab inputs, dispatch decisions and the resulting railway state. The Rust replay runs the timetable again from the original R12 starting state.

```sh
target/release/model-railway-control replay maryport-operating-session.json
```

## Run the signalled Maryport timetable

Use the [local TV bundle](#watch-the-simulation-on-a-tv), then start the signalled operating session.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8814 550 --signalled-timetable
```

Open the [cab](http://127.0.0.1:8814/cab) and [TV](http://127.0.0.1:8814/tv). Start the normal timetable or choose the signal protection drill. The [seven signals](tests/fixtures/maryport-timetable-signals.json) cover all five booked route entrances and the two lift-out spans. The TV shows the signal aspects, commanded and observed points, and speed limits. Green requires the matching route locks, aligned points and fresh clear feedback. A booked wagon pickup has a separate crawl indication while the siding signal stays red and the known wagon occupies the block.

In the drill, watch the Up lift-out signal return to red as the passenger approaches. The passenger brakes to a stop before the lift-out and keeps its route locks. The goods job can still use its separate route. From the cab, restore feedback after verified standstill, then acknowledge the signal proof. The passenger resumes under its original authority. After it passes, the signal returns to red.

The browser cab uses the active route's speed limit. An excessive demand is refused and appears on TV. Once the timetable finishes, download the recording and run `target/release/model-railway-control replay maryport-operating-session.json` to verify the signal decisions, movement and locks.

## Rehearse moving takeover with Engine Driver

Use the [local TV bundle](#watch-the-simulation-on-a-tv) and start the signalled timetable with its WiThrottle listener. This timetable books the passenger departure at tick 17, giving the phone cab a window to take the shunter while it is moving into the siding.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8816 900 127.0.0.1:12104 --engine-driver-demo
```

On a USB-connected Android device with ADB configured, run `adb -d reverse tcp:12104 tcp:12104` on the simulator computer. Enter `127.0.0.1` and port `12104` in the stock app. In an Android emulator, use `adb -e reverse tcp:12104 tcp:12104` for a single running emulator. [Engine Driver downloads](https://enginedriver.mstevetodd.com/downloads/index.html) · [ADB port forwarding](https://developer.android.com/develop/ui/views/layout/webapps/access-local-server#set-up-reverse-port-forwarding-with-adb).

1. In Engine Driver, enable **Show Advanced Preferences?**. Under **Select Loco Preferences**, enable **Allow loco select while moving?** and disable **Stop on Release?** for this rehearsal. The app's default stop-on-release setting sends an explicit stop command. [Engine Driver preferences](https://enginedriver.mstevetodd.com/configuration/preferences.html#select-loco-preferences).
2. Connect the app. Open its server roster. In the [browser cab](http://127.0.0.1:8816/cab), choose **Start Engine Driver timetable**. Keep the [TV view](http://127.0.0.1:8816/tv) visible.
3. When the shunter moves from the headshunt into the siding, select **shunter** (short address 3) in the app. The TV shows **WiThrottle cab** and the route locks. Change speed within the shown limit and watch the passenger depart while the phone still holds the shunter.
4. Open locomotive selection and release the shunter while it is moving. TV shows the return to automation and the next goods movement. If the phone loses its connection, the controller stops the train under lock. Reconnect and select the stopped train to resume.
5. After both jobs finish, download the recording from the browser cab. Verify it with `target/release/model-railway-control replay maryport-operating-session.json`. The recording includes the cab commands, passenger departure and retained authority.

The moving handover was exercised with stock Engine Driver 2.44.237 on an Android 9 emulator. The repository tests exercise loss of the TCP connection and recovery, plus refusal of a second cab while the original lease is held.

## Run the Maryport driving physics comparison

Use the [local TV bundle](#watch-the-simulation-on-a-tv), then start one preset. Use `heavy` or `low-adhesion` in place of `light` for the other runs.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8818 550 --driving-physics light
```

1. Open the [cab](http://127.0.0.1:8818/cab) and [TV](http://127.0.0.1:8818/tv), then choose **Start signalled timetable**. Compare the 120 t light and 240 t heavy passenger consists on the same 8‰ grade. The TV shows demand and observed speed, signed gradient and acceleration, requested and applied tractive effort, and stop distance once measured.
2. In the low-adhesion preset, watch for **Wheel slip** as the passenger accelerates. Take over the passenger in the cab, reduce the speed demand and apply **Sand**. The TV shows the sanding state and whether the available grip meets demand.
3. Choose **Start signal protection drill** from a fresh session to stop the passenger at red. It stops short of the Up lift-out under its route locks even if the passenger has a manual cab lease. Restore signal proof after standstill, acknowledge recovery and return the train to automation to finish the timetable.

Download the finished recording from the cab and run `target/release/model-railway-control replay maryport-operating-session.json`. Replay checks the selected preset, cab commands, traction readings, stopping distance and route locks. The [preset values](tests/fixtures/maryport-driving-physics.json) and displayed distances belong to the virtual layout.

## Drive the Maryport locomotive cab

Use the [local TV bundle](#watch-the-simulation-on-a-tv), then start the Class 37 timetable.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8822 1000 --locomotive-cab class-37
```

Open the [cab](http://127.0.0.1:8822/cab) and [TV](http://127.0.0.1:8822/tv). Start the timetable and take over the moving Class 37. Set power, train brake or locomotive brake, then apply the controls. Try coasting with power and brakes released. Select the reverser at verified standstill with power off. The controller permits traction only in the direction of the locked route. The gauges use the virtual layout's speed units.

Choose **Start AWS drill** from a fresh session and take over before the Up lift-out approach. Enable cab audio to hear the warning or watch the AWS indicator. Acknowledge within three simulation ticks to clear the warning. Let the warning time out to practise recovery. Set power to zero, wait for standstill, acknowledge, then issue a fresh drive demand. The signal protection drill separately proves that the Up lift-out can stay red with the train stopped under lock. The cab layout and AWS sequence draw on Class 37 and RAIB references. [Class 37 cab guide](https://www.armstrongpowerhouse.com/free_download/manuals/APC37V2_Manual.pdf#page=17) · [RAIB AWS background](https://assets.publishing.service.gov.uk/media/5729a636e5274a036700000f/R082016_160505_Wootton_Bassett_Jn.pdf#page=86)

Use `--locomotive-cab distributed-freight` to drive the separate 240 t virtual freight consist over the same booked main-line paths. Compare lead and remote power, then compare the train brake, independent locomotive brake and speed-dependent dynamic brake with power released. The TV and cab show the applied forces. Finish the timetable under automation and download the replay. Run `target/release/model-railway-control replay maryport-operating-session.json` to verify controls, interlocking evidence and the timetable together.

## Run the TV and phone operator station

Use the [local TV bundle](#watch-the-simulation-on-a-tv). Use the simulator computer's private IPv4 address for the second listener. The example uses `192.168.1.20`.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8830 700 --operator-station 192.168.1.20:8831 --locomotive-cab class-37
```

1. On the simulator computer, open the [TV display](http://127.0.0.1:8830/tv) and select **Fullscreen**. Choose **Pair phone** and scan the QR with a phone on the same network. The QR is available on the simulator computer's TV view.
2. Start the timetable from the [local cab](http://127.0.0.1:8830/cab). On the phone, select **Shunter** or **Passenger**, wait for the booked movement, then choose **Take over**. Return the train to automation before selecting another. The TV shows the selected train's current and next services, cab owner and locked route.
3. Other screens on the same network can watch `/tv` at the second listener's address. If TV polling drops, the display marks the last state stale and refreshes on reconnect.

After six seconds without valid cab contact, the simulator requests a stop under the existing route locks. It checks for cab loss between movement ticks and before responding to the TV or accepting dispatch requests. Normally the other cab keeps its own authority. With `--session-recovery`, both cabs lose control and the whole timetable holds. Wait for standstill, then [recover the session](#recover-a-live-maryport-session). Reconnecting requires a new lease.

HTTP headers and body share a 250 ms read deadline. An incomplete request has no effect. After a timeout, refresh the cab state before retrying. A complete command may already have taken effect if only its reply was lost.

The optional listener uses local HTTP for the virtual simulator on a trusted private network. The simulator computer's loopback listener remains available for local operation. The second listener requires a paired credential for commands. When enabled, it reserves phone identities for paired clients. Ordinary phone requests expire after two seconds in the queue. Emergency stops still require a paired client and current run ID even if delayed.

## Run Maryport with layout effects

Use the [local TV bundle](#watch-the-simulation-on-a-tv) and start the signalled virtual timetable with layout effects.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8850 700 --layout-effects
```

Open the [TV display](http://127.0.0.1:8850/tv) and turn on layout sound. Start the timetable from the [cab](http://127.0.0.1:8850/cab). The clock starts at 16:30 and advances ten layout minutes per simulation tick.

### Maryport weather and daylight

Choose **Operating date** in the live cab with `--layout-effects`. Select any day from 2000 through 2099. New sessions start on 21 March 2026. Changing the date keeps the current local time. Midnight advances to the next day and recalculates the four light times. **Season** jumps to the corresponding 2026 preset below. The displayed season follows the meteorological months.

**Weather** sets one simulated condition for the whole layout. The cab and TV share the same clock and daylight phase. The map stays still through rain, fog and changes of light. Turning off **Scene effects** hides the weather icon and mutes layout sound. Date and weather changes have no effect on movement, locks, signals or braking.

The [Rust calendar](src/maryport_live/layout_effects/calendar.rs) applies the [UK clock rules](https://www.gov.uk/when-do-the-clocks-change) independently of the computer's clock and time zone. To see spring forward, select 28 March 2026 and start the timetable. After midnight on 29 March, 00:50 GMT advances to 02:00 BST. In October the repeated hour runs twice. Edits into a missing hour are refused. An edit to a different date with an ambiguous time chooses its first occurrence. The banner identifies the time zone of the light events if it differs from the current clock.

First and last light use [civil twilight](https://aa.usno.navy.mil/faq/RST_defs). Outside the four reference dates below, the controller estimates events offline for [Maryport](https://www.geonames.org/2642927) using [USNO solar coordinates](https://aa.usno.navy.mil/faq/sun_approx) and the [solar hour angle](https://gml.noaa.gov/grad/solcalc/solareqns.PDF). Times are rounded to the nearest minute. The simulation changes phase on the first ten-minute tick at or after each event.

| Season | Reference day in 2026 | First light | Sunrise | Sunset | Last light |
| --- | --- | ---: | ---: | ---: | ---: |
| Spring | [21 March](https://sunrisealmanac.com/uk/england/maryport/2026/march/) GMT | 05:38 | 06:14 | 18:29 | 19:05 |
| Summer | [21 June](https://sunrisealmanac.com/uk/england/maryport/2026/june/) BST | 03:39 | 04:37 | 21:55 | 22:52 |
| Autumn | [21 September](https://sunrisealmanac.com/uk/england/maryport/2026/september/) BST | 06:21 | 06:58 | 19:15 | 19:51 |
| Winter | [21 December](https://sunrisealmanac.com/uk/england/maryport/2026/december/) GMT | 07:50 | 08:35 | 15:49 | 16:34 |

Date and season changes replay and survive restart. Older recordings keep their original fixed or repeating seasonal times and omit unsupported controls. Keep the original checkpoint for rollback. Older executables can reject dated sessions.

### Layout sound and radio

Movement sounds follow observed departures, block entries and arrivals. In the signal protection drill, the driver calls Maryport box after stopping under lock at the Up lift-out with proof lost. Routine signal changes stay visible on the TV. The crew requests a brake test after verified coupling at standstill. The TV keeps the track map in place as calls and timetable details change. Weather, cues and their evidence replay with the timetable. [RSSB Rule Book S4 on trains detained at signals](https://www.rssb.co.uk/standards-catalogue/CatalogueItem/GERT8000-S4-Iss-5)

Use `--radio-voices /path/to/exports` when building the TV bundle to install your own dialogue recordings. Export each conversation from ElevenLabs Studio as one WAV or MP3. Use the base names `signal_at_danger`, `brake_test`, `wagon_set_out`, `train_separation` and `wagon_pickup`. Supply only one format per cue. The first two have bundled fallback voices. The set-out, separation and pickup calls need local recordings for speech. Keep named voice exports in your local voice directory. [ElevenLabs WAV and MP3 export](https://elevenlabs.io/docs/help-center/product/core-capabilities/text-to-speech/how-do-i-download-generated-files-from-text-to-speech)

Add the optional [phone operator station](#run-the-tv-and-phone-operator-station) to drive from a paired phone during the same session.

### Generate ElevenLabs crew voices

Studio is the preferred recording workflow. Keep private recordings and the resulting custom HTML out of public CI. To use your Studio exports for playback, put them in your local voice directory and run the TV builder with the downloaded simulator.

```sh
voice_dir="$HOME/.local/share/maryport/radio-voices"
python3 tools/tv-display/build-data.py target/release/model-railway-control tests/fixtures \
  --html target/tv-display/index.html --radio-voices "$voice_dir"
```

The existing optional API script covers the original two calls. Choose the driver and ground crew voices in ElevenLabs **My Voices** and copy their voice IDs. Use an API key restricted to **Text to Speech**. Replace the two voice ID placeholders below. The generator prompts privately for the key when run in a terminal, or reads `ELEVENLABS_API_KEY` from the local environment. It requests only the missing clips in the chosen directory. [Find voice IDs](https://elevenlabs.io/docs/help-center/technical/how-do-i-find-the-voice-id-of-my-voices-via-the-website-and-api) · [API authentication](https://elevenlabs.io/docs/api-reference/authentication)

```sh
voice_dir="$HOME/.local/share/maryport/radio-voices"
python3 tools/tv-display/sound/generate-elevenlabs-cues.py "$voice_dir" \
  --driver-voice DRIVER_VOICE_ID --ground-crew-voice CREW_VOICE_ID
```

After optional API generation, run the same TV builder command. Restart the simulator with the rebuilt bundle. Playback uses the local clips even when offline. Cab microphone recognition is a separate browser feature.

## Dispatch Maryport by text or voice

Use the [local TV bundle](#watch-the-simulation-on-a-tv), then start a signalled session with live language enabled.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8870 800 --live-language --layout-effects
```

Open the [cab](http://127.0.0.1:8870/cab) and [TV](http://127.0.0.1:8870/tv). Start the timetable. In the cab, send **Send passenger via Up main** once the opening shunt clears the route. The request window lasts 20 simulation ticks. If no request succeeds, the timetable requests that service automatically at the end of the window.

On localhost or HTTPS, choose **Speak command** in a browser that supports speech recognition. Where offered, **Install offline speech** downloads the browser’s British English pack. Without a local pack the browser may use its online speech service. Review or edit the transcript, then choose **Send command**. The paired phone cab also accepts typed requests over private HTTP. [Browser speech recognition](https://developer.mozilla.org/en-US/docs/Web/API/SpeechRecognition)

The cab shows the recognised train and route alongside the result. Both inputs use the B07 parser and the current timetable, lease and interlocking checks. The interpreter accepts a single named movement, such as **Send passenger via Up main** or **Move passenger via Down main**. Maryport records submitted text, source, context and outcome in replay. Microphone audio stays outside the controller.

## Recover a live Maryport session

Use the [TV bundle](#watch-the-simulation-on-a-tv), then start the signalled simulator with a private checkpoint path.

```sh
mkdir -p target/maryport-recovery
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8876 800 --session-recovery --layout-effects \
  --checkpoint target/maryport-recovery/session.json
```

Start from the [cab](http://127.0.0.1:8876/cab) and follow the [TV](http://127.0.0.1:8876/tv). In the cab you can inject a detector, point or virtual command-station fault. To rehearse a process failure, stop the simulator while the wagon is parked or a train is moving, then run the same command. The checkpoint restores the timetable, train positions, wagon occupancy and route locks. The TV shows **Recovery required** while movement is held.

Request fresh virtual feedback from the cab. Acknowledge recovery once the cab shows standstill and valid station, detector and point proof. The timetable resumes from its retained progress. Download the finished replay to verify the hold, proof, acknowledgement and remaining movements. Keep the checkpoint with the same simulator options when restarting.

A further session fault retires the earlier acknowledgement and its proof. Request another sample after standstill. A detector or point disagreement also invalidates the affected proof. If a Class 37 AWS warning or brake demand was pending, recover the suspended cab and acknowledge AWS before applying power or handing back. Old journals that depend on an invalid hold release can fail strict replay. Preserve the original recording for investigation.

If the simulator refuses a checkpoint, preserve the file and check the startup error. Only one simulator can hold the checkpoint lock. The simulator reads the named file and ignores leftover temporary files. A missing file starts a new session. An unreadable or inconsistent file stops startup. If you restart after a successful poll, the new cab still needs a fresh poll and acknowledgement.

## Run the detector-loss drill

1. Start the local simulator and open the cab and TV views as above. Choose **Start detector-loss drill** in the cab.
2. As the passenger approaches the Up lift-out, the TV marks the span **Unknown** and continues to show its route lock. The passenger stops short. The shunter can finish its separate movement. The simulator also enforces the detector boundary without a signal. Affected route locks survive arrival and restart until reconciliation.
3. Choose **Restore feedback** to take a fresh virtual detector sample. The cab and TV show that acknowledgement is pending. The passenger stays stopped and keeps its route.
4. Choose **Acknowledge recovery** after the cab confirms the stop. The passenger resumes automatically under automation. If a WiThrottle cab holds the passenger lease, it can now command movement or return the train to automation. Download the recording when the session completes.

[Engine Driver](https://github.com/JMRI/EngineDriver) is the open-source Android WiThrottle cab for Maryport. Start the same simulator with the optional WiThrottle listener. The browser remains the operator control for detector recovery.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8766 650 127.0.0.1:12090
```

On an Android device connected over USB with ADB configured, run `adb reverse tcp:12090 tcp:12090` on the simulator computer. In Engine Driver, enter `127.0.0.1` and port `12090` manually. The roster exposes short address 3 for the shunter and short address 4 for the passenger. Both cabs share the Rust controller's leases and route locks. The automated test drives WiThrottle over TCP and replays the result. Android app operation awaits a device check. [ADB port forwarding](https://developer.android.com/develop/ui/views/layout/webapps/access-local-server), [Engine Driver connection instructions](https://enginedriver.mstevetodd.com/operation/operation.html#ip-address-and-port), [WiThrottle protocol](https://www.jmri.org/help/en/package/jmri/jmrit/withrottle/Protocol.shtml).

## Run the restart recovery drill

Use the packaged display, then run the simulator with a checkpoint file in an existing directory.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8770 650 127.0.0.1:12091 --checkpoint target/maryport-recovery.json
```

1. Open the [browser cab](http://127.0.0.1:8770/cab) and [TV](http://127.0.0.1:8770/tv). Choose **Start detector-loss drill**. Wait for the passenger to show **Stopped** and the Up lift-out to show **Unknown**.
2. Stop the simulator with Ctrl+C in its terminal. Rerun the same command. The views reconnect and show **Recovery required** with the saved positions and route locks. The controller invalidates the previous feedback sample and cab leases.
3. Choose **Restore feedback** in the browser cab, then **Acknowledge recovery** once the trains are stopped. Automation can resume. Stock Engine Driver can reconnect on port `12091` and acquire a new cab lease after acknowledgement.
4. Download the recording when the session completes. Run `target/release/model-railway-control replay maryport-live-report.json` to verify the full session, including the restart.

The checkpoint covers the active detector hold. The simulator validates the saved history against the built-in Maryport scenario before accepting connections. A corrupt save blocks startup. Acknowledgement removes the checkpoint.

For Engine Driver over USB, forward this drill's port with `adb reverse tcp:12091 tcp:12091` and enter `127.0.0.1` and port `12091` in the app.

## Run the braking pilot

Use the packaged display. Start Maryport with a [passenger braking profile](tests/fixtures/maryport-braking-profile.json).

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8773 650 127.0.0.1:12092 \
  --braking-profile tests/fixtures/maryport-braking-profile.json
```

Open the [browser cab](http://127.0.0.1:8773/cab), choose **Start braking pilot**, and watch the [TV display](http://127.0.0.1:8773/tv). The passenger card shows requested and observed speeds. When the lift-out becomes **Unknown**, the requested speed drops to zero, **Braking** appears, and the train continues to slow under its route locks. Choose **Restore feedback**, then **Acknowledge recovery** once the stop is observed. Download the completed recording for `replay`.

The two profile rates set the speed change per simulation tick. With the example profile, acceleration is 100 and braking is 120 mm/tick². The route via the Up lift-out is capped at 480 mm/tick to fit one observation tick plus the braking distance within the 1,200 mm detector-loss window. At that cap, the example stops 89 simulated mm short. The controller applies the same limit to automation and stock WiThrottle commands on port `12092`. For Engine Driver over USB, forward it with `adb reverse tcp:12092 tcp:12092`.

The recording includes the profile. To run the pilot through the restart drill, add `--checkpoint target/maryport-braking-recovery.json` and use the same profile when restarting.

## Run the emergency-stop drill

Use the packaged display, then start with the passenger braking profile.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8776 800 127.0.0.1:12093 \
  --braking-profile tests/fixtures/maryport-braking-profile.json
```

1. Open the [browser cab](http://127.0.0.1:8776/cab) and [TV](http://127.0.0.1:8776/tv). Choose **Start session**.
2. When the passenger leaves the platform and the shunter is still moving into the goods siding, press **Emergency stop**. The red alert stays visible while both trains stop. Their block and point locks stay held.
3. Watch for verified standstill. Choose **Reset emergency stop**. Automation can resume where route authority permits. A train under manual control waits for a new throttle command. Any separate detector or restart hold still requires its own recovery.
4. Download the recording on completion. Use `replay` to verify the stop, held locks, rejected commands and reset.

Stock WiThrottle can continue to use port `12093`. The layout-wide stop and reset are browser cab actions. Positive speed requests, new leases and routes are inhibited while the latch is active. For Engine Driver over USB, forward the port with `adb reverse tcp:12093 tcp:12093`.

The latch applies to the running virtual session. If a detector checkpoint is active at restart, the saved emergency stop remains latched and the controller verifies standstill again.

## Run the Up lift-out signal drill

Use the packaged display, then start the signal pilot.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8780 650 127.0.0.1:12094 --signal-pilot
```

1. Open the [browser cab](http://127.0.0.1:8780/cab) and [TV](http://127.0.0.1:8780/tv). Choose **Start signal drill**. The Up lift-out signal starts red. It clears once the passenger has its route locked, the points align and fresh virtual feedback confirms the lift-out clear.
2. When detector feedback is lost on the approach, the signal returns to red and the passenger brakes short under its route locks.
3. Choose **Restore feedback** to take a fresh sample. The signal stays red until standstill and **Acknowledge recovery**. It then clears for the passenger and returns to red after the train passes.
4. Download the recording when the session completes. Use `replay` to check the signal aspects, stop and passage.

The pilot uses the example braking profile. Supply `--braking-profile <file>` to use different rates. Stock Engine Driver uses the standard WiThrottle listener on port `12094`. For Android over USB, forward it with `adb reverse tcp:12094 tcp:12094`.

## Run the XO2 Up point-proof drill

Use the packaged display, then start the point-proof pilot. It uses the Up lift-out signal and example braking profile.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8783 650 127.0.0.1:12095 --point-proof-pilot
```

1. Open the [browser cab](http://127.0.0.1:8783/cab) and [TV](http://127.0.0.1:8783/tv). Choose **Start point-proof drill**. XO2 Up is commanded to reverse for the passenger route.
2. On the approach, the simulated point reports normal. The TV shows both positions and the signal goes red. The passenger brakes short with the route locks held.
3. Choose **Restore point feedback** to take a fresh matching sample. The signal stays red. After verified standstill, choose **Acknowledge point recovery**. The signal clears for passage when the rest of the route is proved.
4. Download the completed recording. Use `replay` to check the disagreement, stop, acknowledgement and passage.

Stock Engine Driver uses standard WiThrottle on port `12095`. For Android over USB, forward it with `adb reverse tcp:12095 tcp:12095`. The browser cab provides the point recovery controls.

## Run the wagon set-out

Use the packaged display, then start the wagon set-out pilot.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8786 650 127.0.0.1:12096 --wagon-setout
```

1. Open the [browser cab](http://127.0.0.1:8786/cab) and [TV](http://127.0.0.1:8786/tv). Choose **Start wagon set-out**. Automation brings the shunter and coupled wagon into the headshunt, reverses, then propels the wagon into the goods siding.
2. Once the controller verifies standstill and full placement inside the siding, it uncouples the wagon. Watch the shunter withdraw to the headshunt while the wagon stays visible in the occupied siding.
3. Download the completed recording and run `replay <recording.json>`. It records the shunter clearing the siding and releasing the withdrawal route, the following request being refused with `BlockOccupied`, and the passenger completing its run at the down platform.

Stock Engine Driver uses standard WiThrottle on port `12096`. For Android over USB, forward it with `adb reverse tcp:12096 tcp:12096`.

### Hear the wagon set-out call

Start the [signalled virtual timetable with layout effects](#run-maryport-with-layout-effects). The TV shows the call once the shunter stands in the headshunt with zero speed demand and a fresh **Occupied** detector report confirms the detached wagon is still in the goods siding. Stale or contradictory feedback keeps the call silent.

Put a local `wagon_set_out.mp3` or `wagon_set_out.wav` in the directory supplied to the TV builder's `--radio-voices` option. Use one format for this cue. The same directory can hold the existing brake-test and stop-at-danger recordings.

## Run the false-clear drill

Use the packaged display, then start the false-clear drill.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8789 650 127.0.0.1:12097 --false-clear-drill
```

1. Open the [browser cab](http://127.0.0.1:8789/cab) and [TV](http://127.0.0.1:8789/tv). Choose **Start false-clear drill**.
2. After the shunter sets out the wagon and clears the siding, the virtual detector reports **Clear**. TV shows the disagreement with the occupied siding. The controller refuses the following siding route. The passenger continues to the down platform.
3. Choose **Restore siding feedback** when the passenger finishes. A fresh **Occupied** sample clears the disagreement. The parked wagon still occupies the siding, so the next entry request is also refused.
4. Download the recording. Run `replay <recording.json>` to verify both refusals, the fresh feedback and the passenger's arrival.

Stock Engine Driver uses standard WiThrottle on port `12097`. For Android over USB, forward it with `adb reverse tcp:12097 tcp:12097`.

## Run the occupied-siding restart drill

Use the packaged display. Start the controller with a dedicated checkpoint file.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8798 650 127.0.0.1:12098 \
  --checkpoint target/maryport-siding-recovery.json --siding-restart-drill
```

1. Open the [browser cab](http://127.0.0.1:8798/cab) and [TV](http://127.0.0.1:8798/tv). Choose **Start occupied-siding restart drill**. Automation sets out the wagon, then stops the passenger under its own route while the siding detector disagrees. If a cab has the passenger, stop it under that route before restarting.
2. When the cab shows the checkpoint is ready, stop the controller process and run the same command again. TV shows **Recovery required**, the parked wagon and the retained passenger route locks.
3. **Test stale feedback** submits an old sample and leaves recovery latched. **Restore siding feedback** takes a fresh **Occupied** sample. After standstill is verified, choose **Acknowledge siding recovery** to let the passenger finish.
4. Download the recording. Run `replay <recording.json>` to verify the retained locks, stale sample refusal, recovery and the siding request still blocked by the wagon.

Stock Engine Driver uses standard WiThrottle on port `12098`. For Android over USB, forward it with `adb reverse tcp:12098 tcp:12098`.

## Run the wagon pickup

Use the packaged display and start the R13 pickup pilot. Choose **Layout sound** on TV before departure for locally installed speech.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8802 500 127.0.0.1:12099 --wagon-pickup
```

1. Open the [browser cab](http://127.0.0.1:8802/cab) and [TV](http://127.0.0.1:8802/tv). Choose **Start wagon pickup**. The shunter sets out the wagon and clears the goods siding. Ordinary entry is then refused because the wagon is still there.
2. The controller grants the shunter restricted pickup authority. TV shows the crawl limit of 60 simulated mm/tick, verified standstill at the wagon, and coupling under lock.
3. Watch the shunter draw the coupled wagon into the headshunt. The siding stays occupied until the wagon's tail clears. The passenger completes its own run.
4. Download the recording and run `replay <recording.json>` to verify the route refusal, contact, coupling and tail clearance.

The [pickup call](src/maryport_live/pickup_radio.rs) uses the authorised coupling, locked withdrawal and a fresh movement tick showing the complete train clear at standstill. The earlier parked-wagon sample cannot prove clearance. A separation, missing occupancy, detector hold in the yard or contradictory feedback suppresses the call. The radio cannot grant authority.

| Speaker | TV dialogue |
| --- | --- |
| Nick, driver of 08317 | Maryport yard, driver of zero eight three one seven. Wagon’s coupled. We’re stopped in the headshunt, clear of the goods siding. |
| Derek, Maryport yard | Received. Shunter and wagon clear of the goods siding. |

Use `wagon_pickup.mp3` or `wagon_pickup.wav` and an optional `wagon_pickup.reply_ms` containing the start of Derek’s reply in milliseconds. TV shows the dialogue even without a recording.

Stock Engine Driver uses standard WiThrottle on port `12099`. For Android over USB, forward it with `adb reverse tcp:12099 tcp:12099`.

## Run the R13 brake-test drill

Start the eight-movement signalled timetable with virtual brake feedback controlled from the cab. The drill selects Maryport R13 and enables layout effects. It needs no hardware.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8886 250 --brake-test-drill
```

1. Open the [TV](http://127.0.0.1:8886/tv) and enable **Layout sound**. Choose **Start brake-test drill** in the [cab](http://127.0.0.1:8886/cab). Derek asks Nick for a brake test once 08317 couples at verified standstill. The cab buttons simulate wagon feedback. Neither the recording nor its duration grants movement.
2. At **Awaiting application**, check that the siding, XO3 yard and headshunt remain locked. Choose **Apply brakes**, then **Test stale feedback**. The test must stay at **Awaiting release**. The passenger can complete its own booked movements.
3. Choose **Simulate failure**. The test stays failed with both requested and observed speed at zero. Choose **Retry brake test**, then **Apply brakes** and **Release brakes**. Only a fresh application and release for that attempt can pass. The locks transfer directly to the return route. The siding-clear report waits for the whole train to stop clear.
4. Download the replay and run `target/release/model-railway-control replay <recording.json>`. Replay includes refused samples, the test result and the lock transfer.

To practise a restart, add `--session-recovery --checkpoint target/r13-brakes.json` from the start. Restart the same command while the test is held. Complete session recovery and retry with a new pair of readings. A pass can be used only once, on the current or next simulation tick. A restart before transfer invalidates it. A retry has a new test ID and starts with sample 1 again.

New automatic R13 pickups simulate application and release on successive ticks through the same [authority check](src/handover/brake_test.rs). Older journals retain their original replay rules. Start a fresh checkpoint for the new R13 session. The private Studio recording uses the existing `brake_test.mp3` slot. An optional `brake_test.reply_ms` gives Nick’s start in milliseconds. Captions work with sound off.

## Run the R13 brake retest after recoupling

Start the virtual drill with the packaged display.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8887 200 --brake-retest-drill
```

1. Enable **Layout sound** on the [TV](http://127.0.0.1:8887/tv). In the [cab](http://127.0.0.1:8887/cab), choose **Start brake-retest drill**. The initial pickup passes its automatic test. When the coupling fails at the headshunt, that pass is discarded. Shunter 08317 stops with the goods siding, XO3 yard and headshunt locked.
2. At verified standstill choose **Restore siding feedback**, **Check coupler contact** and **Recouple wagon**. TV shows **Brake retest required**. Derek asks for the test and Nick confirms standstill. The [local recording](#generate-elevenlabs-crew-voices) uses the same `brake_test.mp3` and optional `brake_test.reply_ms` as the pickup drill. The call plays once per recoupling. Repeated observations and retries do not replay it. Captions work with sound off.
3. Choose **Apply brakes**. Try **Test stale feedback**, then **Simulate failure**. The old reading cannot prove release and failure holds the route. Choose **Retry brake test** to start a new attempt, then **Apply brakes** and **Release brakes**.
4. Leave **Brake retest passed** on screen. The passenger can finish, but 08317 stays stopped. Choose **Acknowledge separation recovery** to resume the original withdrawal. Watch the tail clear the siding before the route releases.
5. Download the replay. Run `target/release/model-railway-control replay <recording.json>` to reproduce the split, retest, rejected inputs, acknowledgement and withdrawal.

The same protection applies to `--maryport-r13 --separation-recovery-drill`. Unlike the automatic transfer at pickup, the retest waits for a person. The pass stays valid only for the same attempt while standstill, route locks, attachment and fresh Occupied proof remain intact. An emergency stop or loss of proof interrupts the test. After restoring protection, retry and acknowledge the new pass. Earlier journals replay with their recorded rules.

## Restart during the R13 brake retest

Run the [brake retest](#run-the-r13-brake-retest-after-recoupling) with a dedicated checkpoint file. The simulator saves each change from recoupling until the cab acknowledges the current pass. A fresh session needs a new file name. Use the same path to recover an existing hold.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8889 200 --brake-retest-drill --checkpoint target/r13-retest.json
```

1. Open the [TV](http://127.0.0.1:8889/tv) and [cab](http://127.0.0.1:8889/cab). Start the drill, restore siding feedback, check contact, recouple, apply and release the brakes. Wait for **Brake retest passed**. Leave the acknowledgement pending.
2. Stop the simulator with Ctrl+C. Run the same command again. Refresh both views. The TV shows **Recovery required**. Both trains keep their positions and route locks. The saved pass is invalid. The coupling call stays silent.
3. Wait for **Standstill verified**. Try **Test stale feedback**. The old reading cannot clear the hold. Choose **Restore siding feedback** to confirm the wagon still occupies the siding.
4. Choose **Retry brake test**, **Apply brakes** and **Release brakes**. The new pass alone cannot move 08317. Choose **Acknowledge separation recovery** for this attempt. The original withdrawal continues under the goods siding, XO3 yard and headshunt locks. The simulator removes the checkpoint on acknowledgement.
5. Download the completed recording from the cab. Replay includes the restart and the rejected readings. A second restart before acknowledgement requires fresh proof again.

This checkpoint covers the recoupled hold. Use [whole-session recovery](#recover-a-live-maryport-session) for timetable sessions.

## Run the train-separation drill

Use the packaged display, then start the separation drill.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8805 500 127.0.0.1:12100 --train-separation-drill
```

1. Open the [browser cab](http://127.0.0.1:8805/cab) and [TV](http://127.0.0.1:8805/tv). Choose **Start train-separation drill**. The shunter sets out the wagon, picks it up, and starts withdrawing it.
2. The coupling fails as the shunter's front enters the headshunt. The simulator holds the detached wagon at its last position in the siding and stops the shunter. TV shows **Train separated**, the occupied siding and the retained route locks.
3. A stale **Clear** report and a conflicting siding request are refused. The passenger runs independently and can finish while the separated vehicles stay protected.
4. Download the recording. Run `replay <recording.json>` to verify the separation, stop, refusals and passenger arrival.

Stock Engine Driver uses standard WiThrottle on port `12100`. For Android over USB, forward it with `adb reverse tcp:12100 tcp:12100`.

### Hear the separation call

The [separation drill](#run-the-train-separation-drill) and [recovery drill](#run-the-separation-recovery-drill) show both turns on TV. No extra flags are needed. For speech, [build the TV with a local recording](#generate-elevenlabs-crew-voices) named `train_separation.mp3` or `train_separation.wav`. Select **Layout sound** on TV before starting the drill. Without a recording, TV shows **Captions only**.

Nick identifies shunter 08317 and reports the detached wagon. John North tells him to stay where he is. To time the speaker highlight, put the start of John's reply in `train_separation.reply_ms` beside the recording, as a whole number of milliseconds from the start of the file. Without a usable offset, the highlight switches at 80% of the recording.

The call requires a confirmed split, a subsequent observation of zero actual and requested speed in the headshunt, the detached wagon occupying the goods siding and the original locks on both blocks and XO3. A planned set-out cannot trigger it. Repeated observations keep the same cue ID. Recoupling clears the call. The cue comes from the existing replay events and grants no authority to move.

## Run the separation recovery drill

This command uses Maryport R12. For a new R13 session use the [brake retest after recoupling](#run-the-r13-brake-retest-after-recoupling).

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8809 500 127.0.0.1:12101 --separation-recovery-drill
```

1. Open the [browser cab](http://127.0.0.1:8809/cab) and [TV](http://127.0.0.1:8809/tv). Choose **Start separation recovery**. The shunter sets out and retrieves the wagon before the simulated separation. TV shows **Awaiting recovery** while the passenger runs independently.
2. After verified standstill, choose **Restore siding feedback** to take a fresh **Occupied** sample. Choose **Check coupler contact** to verify the two coupling points still meet under the retained route.
3. Choose **Recouple wagon**. TV shows **Recoupled** and the withdrawal remains held. Choose **Acknowledge separation recovery** to let the shunter resume on its original route.
4. Watch the siding clear after the wagon's tail leaves it. Download the recording and run `replay <recording.json>` to verify the evidence, acknowledgement and route release.

Stock Engine Driver uses standard WiThrottle on port `12101`. For Android over USB, forward it with `adb reverse tcp:12101 tcp:12101`.

## Benchmark timetable scalability

B10 scales four station profiles into connected rings. Two trains at each station request its shared throat at tick 1. One train from each pair later takes the link to the next station, or returns to its own station on the two-train ring. The runs use 21 fixed tick events, train lengths of 290–420 mm and cruise speeds of 300–450 mm per tick. All inputs and timetable priorities are fixed.

| Trains | Stations | Blocks | Points | Scheduled movements |
| ---: | ---: | ---: | ---: | ---: |
| 2 | 1 | 6 | 4 | 3 |
| 4 | 2 | 12 | 8 | 6 |
| 8 | 4 | 24 | 16 | 12 |
| 16 | 8 | 48 | 32 | 24 |
| 32 | 16 | 96 | 64 | 48 |
| 64 | 32 | 192 | 128 | 96 |

Extended Actions runs use the [benchmark harness](tools/benchmark-timetable.py) with Python 3 and GNU time on Linux. The following command documents the shorter B10 series.

```sh
python3 tools/benchmark-timetable.py target/release/model-railway-control \
  --output target/b10-benchmark.json
```

The harness verifies the report and replay bytes on each run. Whole-process wall and CPU measurements include startup and JSON work. GNU time samples peak memory in separate runs. Rust samples measure each tick through its state snapshot and each successful route request through its virtual speed-command acknowledgement, including interlocking work. Timetable delays are reported in simulated ticks. At each fleet size, the defaults are five warmups and 25 samples per timing path, plus 25 peak memory samples each for simulation and replay.

Use `benchmark-scenario 64` to emit an ordinary timetable scenario for `simulate` and `replay`. Use `benchmark-timetable <scenario.json>` to obtain the same report with timing samples in a separate envelope.

Pass `--trains 2 4 8 16 32 64` to the benchmark harness to measure the full virtual qualification series.

## Issue natural-language commands

```sh
target/release/model-railway-control simulate tests/fixtures/b07.json > b07-report.json
target/release/model-railway-control replay b07-report.json
```

Enter one command per `command` event. For example, `Please send train A via route double-crossover-east.` requests a configured route, and `Reverse train A` asks to reverse a stopped train. For routes, use `send` or `move`. The words `please`, `train` and `route` and the final period are optional. Train and route IDs are single tokens made of ASCII letters, digits, hyphens or underscores. Matching ignores ASCII case. The interpreter refuses a name when more than one configured ID matches it.

A command event names a simulated operator from the scenario's allowlist and carries the sequence of the last observed event as `observed_sequence`. Use `0` for the initial state. The simulator rejects stale commands, including commands based on observations from before an earlier command in the same tick. A recognised phrase yields one typed request. The same controller used for shunting checks route locks and occupancy and refuses reversing under an active route. Submit a new request with fresh context after a conflict clears.

The interpreter runs offline. An `interpretation_unavailable` event models a failed request to an interpreter and leaves railway state unchanged. Reports record the input, typed intent when present, outcome, simulated commands and acknowledgements, and resulting railway state. The scenario operator field models caller identity for the headless simulation.

## Take over with WiThrottle

```sh
target/release/model-railway-control serve-withrottle tests/fixtures/b04_live.json 127.0.0.1:12090 5000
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
target/release/model-railway-control probe-dcc-ex monitor.json
```

The control API requires a configured TrackManager output, per-cab step limits and explicit arming. A nonzero step also requires a recent power-on report for that output. A point command disarms the session and discards that point's previous end-position samples. Reconcile fresh reports before rearming. The railway controller owns route locks. The adapter's command set covers movement, points and stopping. Power remains under physical operator control.

TCP write success means the request bytes were sent. Cab, turnout and power reports describe command-station state. Block state comes from configured detector inputs, and a turnout position requires complementary physical end-sensor inputs. Host receipt age bounds the snapshot. The bench must establish the detectors' physical freshness and coverage, including the ability to prove train-tail clearance. Disconnects and malformed frames invalidate feedback and end the session. The adapter leaves reconnection and recovery to the caller.

The protocol implementation was checked against the published 5.6.6 production source and exercised with controlled local TCP transcripts. Select and record the actual bench firmware and equipment before live qualification. [DCC-EX native protocol](https://dcc-ex.com/reference/developers/api.html), [command reference](https://dcc-ex.com/reference/software/command-summary-consolidated.html) and [firmware release](https://github.com/DCC-EX/CommandStation-EX/releases/tag/v5.6.6-Prod).

### Supervised bench authority

For an authorised session, `bench-dcc-ex <bench.json> --enable-control` accepts one JSON intent per line on standard input and emits newline-delimited audit records. The controller supports one held route at a time. It locks the origin, point zone, destination and turnout before sending a point command. A bad or stale observation blocks starting. An occupied destination detector triggers a service stop. The controller keeps the route locked until independent operator confirmation and detector evidence show the consist stopped and contained. The movement deadline remains active while awaiting that confirmation. A fault withdraws authority and retains the hold. After a receive failure while moving or stopping, the writer attempts one emergency stop before dropping the connection. The audit records the write outcome. A successful write cannot prove delivery or physical standstill. Both feedback profiles reject incomplete frames for new authority and release.

The configuration adds `track`, `poll_ms`, `max_run_ms`, `cabs` and `routes` to the monitor's fields. Each cab has `id`, `address` and `max_step`. Each route has `id`, ordered `blocks` from origin through the point zone to destination, `turnout`, `position` and `direction`. Record those bindings against the approved rig. Set the destination detector so that its actual trigger, braking distance and train length allow the entire consist to stop within the protected track.

For supervised BD4N inputs, replace the top-level single-input `blocks` list with `bd4n`. Its `validity_sensor` proves the feedback monitor and independent DCC waveform check. Its `heartbeat_sensor` changes level while the monitor is updating. Each `bd4n.blocks` entry contains `block`, `clear_sensor` and `occupied_sensor`. Use unique DCC-EX sensor IDs across these inputs and the turnout end contacts. The paired assertions use normal DCC-EX sensor reports. Exactly one assertion must be active for a block to be known.

The writer requests one `<s><#>` status exchange at a time. It accepts a complete set of mapped inputs between the status banner and the slot-count reply. A changing heartbeat must be observed in complete, timely exchanges. The station reports cached sensor levels, so qualify the monitor timing, detector transitions and firmware against the physical rig. Unsolicited changes cannot qualify new authority or release a lock. A positive destination pulse may trigger a service stop. Loss of monitor validity immediately withdraws authority even while the command station reports power on. Bad sensor pairs, incomplete polls and stale evidence inhibit control. In supervised mode, `feedback_current` indicates whether the observations are usable for new authority. [DCC-EX 5.6.6 parser](https://github.com/DCC-EX/CommandStation-EX/blob/v5.6.6-Prod/DCCEXParser.cpp), [sensor reporting](https://github.com/DCC-EX/CommandStation-EX/blob/v5.6.6-Prod/Sensors.cpp).

The operator uses `reconcile` after checking the bench and stopped stock, then `reserve` with `locomotive` and `route` after confirming the named train at the origin. `start` takes the approved native `step`. `status` shows authority and observations. `stop` requests a service stop, `emergency_stop` sends a station stop and `release_stopped` confirms physical standstill and containment. `reconnect` opens a new transport after loss while retaining the writer's holds. Recovery requires fresh observations, explicit confirmation and a fresh reservation. Use `quit` for controlled shutdown. A new process starts unreconciled.

The [Pico 2 BD4N monitor firmware](firmware/bd4n-pico2/README.md) qualifies the four analogue feedback inputs, verifies an alternating DCC waveform and publishes complementary block assertions, validity and a heartbeat. The monitor runs separately from EX-CommandStation and the Rust route writer. Its offline tests are part of repository verification.

Use a dedicated command station for the isolated test district. The configured output selects the power report used to gate starts. Native cab requests address the decoder, and emergency stop applies to the station. Keep the independent physical cut-out available in case software or transport fails. Physical qualification requires the approved equipment, measured limits and explicit permission to power the bench. [DCC-EX command scope](https://dcc-ex.com/reference/software/command-summary-consolidated.html#cab-loco-commands) and [HSE electrical safety guidance](https://www.hse.gov.uk/electricity/introduction.htm).

## Verify

All formal builds, checks, tests and qualification run in [GitHub Actions](.github/workflows/bootstrap.yml). The protected **Bootstrap checks** job requires all applicable jobs to pass. Each run records the triggering revision, tested commit and tree. A pull request tests GitHub's merge candidate.

| Profile | Trigger | Required evidence |
| --- | --- | --- |
| Routine | Pull request, push to main and extended runs | [Committed checkout checks](scripts/verify.sh), Cargo formatting, check, Clippy, documentation and tests, 60 generated conflict cases, C monitor logic, RustSec and npm audits, locked release build and Chromium on the same package |
| Extended | Weekly, manual workflow dispatch, or PR changing workflows, scripts, qualification tests or the benchmark harness | Routine checks plus 10,000 conflicts, eight simulated hours, all six fleet sizes and instrumented Rust coverage |
| Physical | Parked pending approval | Separate qualified self-hosted runner and rig. Public workflows have no connection to the layout. |

The workflow retains reports for 30 days and the simulator package for seven. Download evidence from the run summary. The Rust report rejects missing or empty targets, unexpected deferrals and filtered tests. The browser report rejects empty or skipped cases. [Review and evidence map](docs/control-review.md)

### Qualify the virtual release

The generated corpus varies train profiles, request order and contention. The endurance workload runs two continuously dispatched virtual trains on the R12 track through 28,800 one-second simulation ticks, including holds and recovery. An independent check reconstructs expected block and point locks from the track plan. The ordinary test suite challenges that check with a forged grant and a missing point lock.

```sh
cargo test --release --locked --test maryport_qualification -- --include-ignored --nocapture --test-threads=1
python3 tools/benchmark-timetable.py target/release/model-railway-control \
  --trains 2 4 8 16 32 64 --output target/evidence/benchmark.json
```

For the compatibility check, stage the two executable and HTML packages in separate directories. Start an isolated signalled session using `--session-recovery --checkpoint <file>`. Stop while the wagon is parked and a moving train holds a route. Start the next package with the same simulator options and checkpoint. Compare wagon occupancy, train positions, timetable progress and locks. Verify standstill, read fresh feedback and acknowledge from the cab before moving. Repeat in reverse using a checkpoint written by the newer package. Finish the timetable and compare both packages’ replay output with the downloaded report. [Qualification harness](tests/maryport_qualification.rs) · [Session recovery](#recover-a-live-maryport-session)

### Verify browser GUIs

The [display suite](tools/gui-checks/displays.spec.mjs) captures the simulator viewport for replay, TV, desktop cab and a phone-sized cab. The browser artefact includes PNGs and the XML test report. It excludes pairing details. The checks compare the map background across weather and light changes, verify all four seasons and midnight rollover into BST on both screens, and reject offline replay positions during a live connection failure. They check R13 landmarks, both train names and equal horizontal and vertical scale at 1920 × 1080, 1600 × 900, 1280 × 720 and 412 × 844. The [retest restart checks](tools/gui-checks/tv.spec.mjs) restart the process, verify the retained locks and capture the recovery hold at 1920 × 1080 and 3840 × 2160, including 200% desktop scaling. The display checks verify turnout direction and a live crossing under lock, preserve R12 orientation and bend continuity, toggle Details on a paused frame and verify alerts and locks during signal failure.

The browser job checks the package hashes and runs Playwright against the same executable and display. The runner uses Node.js 20 or newer, the locked test dependencies and Chromium. The commands below document the test entry points.

```sh
npm --prefix tools/gui-checks ci --ignore-scripts
npm --prefix tools/gui-checks exec -- playwright install chromium
npm --prefix tools/gui-checks test
```

The checks cover offline replay, fullscreen TV, narrow display geometry, connection loss and emergency-stop status. They verify that the Signals and Route locks sections stay in place through a proof loss and that longer proof details remain accessible by keyboard. They also cover pairing, moving phone handover, both locomotive desks, the reviewed speech transcript and session recovery. The paired tests use a private IPv4 interface on the host. To test an installed binary and TV bundle, set `MARYPORT_GUI_BINARY` and `MARYPORT_GUI_DISPLAY` to their paths. GitHub Actions runs the browser checks separately from the Rust checks. [TV checks](tools/gui-checks/tv.spec.mjs) · [Cab checks](tools/gui-checks/cab.spec.mjs)

## Rehearse the reference sequences

Use a clean Actions checkout and install the verified package in a fresh directory. Keep the package hashes, the source commit, screen recordings and completed session reports together.

1. Run the [signalled timetable with layout effects](#run-maryport-with-layout-effects). Watch on a fullscreen TV with the paired phone available. Let automation finish all nine movements. Check the passenger run, wagon set-out and pickup, lighting changes and the brake-test cue.
2. Run the [phone operator station](#run-the-tv-and-phone-operator-station) with `--locomotive-cab distributed-freight`. Take the moving train, exercise distributed power and braking, and hand it back while moving. Verify the same route locks at both ownership changes and watch the other service continue. Repeat moving handover with [stock Engine Driver](#rehearse-moving-takeover-with-engine-driver) using an Android emulator or phone.
3. Download each finished recording. Use the installed executable's `replay` command and compare its output byte for byte with the download. Record the device or emulator and browser used for each capture.

See the [accepted architecture](docs/architecture/ADR-001.md), [contributing guidance](CONTRIBUTING.md), [private vulnerability reporting](SECURITY.md) and [third-party notices](THIRD_PARTY_NOTICES.md).

Original project material is licensed under [GNU GPL version 3 only](LICENSE).
