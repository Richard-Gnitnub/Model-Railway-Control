# Protection and recovery

[Home](../README.md) · [Progress](PROGRESS.md) · [Roadmap](ROADMAP.md)

Use the [Actions package](start.md#run-the-headless-simulation). Run commands
from the installation directory.

- [Prove both ends of XO3](#prove-both-ends-of-xo3)
- [Lose XO3 proof after Proceed](#lose-xo3-proof-after-proceed)
- [Restart while braking for XO3](#restart-while-braking-for-xo3)
- [Reconnect with conflicting yard contacts](#reconnect-with-conflicting-yard-contacts)
- [Reconnect with a jammed yard drive](#reconnect-with-a-jammed-yard-drive)
- [Restart with the XO3 yard node offline](#restart-with-the-xo3-yard-node-offline)
- [Recover a live Maryport session](#recover-a-live-maryport-session)
- [Run the detector-loss drill](#run-the-detector-loss-drill)
- [Run the restart recovery drill](#run-the-restart-recovery-drill)
- [Run the braking pilot](#run-the-braking-pilot)
- [Run the emergency-stop drill](#run-the-emergency-stop-drill)
- [Run the Up lift-out signal drill](#run-the-up-lift-out-signal-drill)
- [Run the XO2 Up point-proof drill](#run-the-xo2-up-point-proof-drill)

## Prove both ends of XO3

Start the [R13 signalled timetable](r13-archive.md#earlier-timetable) with the
two drill flags. Choose **Start XO3 drill** in the browser cab. This
exercise uses the complete R13 route between Up East and the goods siding.
The two turnout drives are simulated independently inside the controller.

| Step | Expected on TV |
| --- | --- |
| Request the opening shunt | Both XO3 ends receive Reverse. Workington shunt stays at Danger. |
| Watch the yard link fail | The main end proves Reverse. The yard node goes offline and its position becomes Unknown. 08317 stands on Up East. |
| Select **Test stale XO3 feedback** | The cab rejects an old reading. Neither the signal nor the locks change. |
| Select **Restore yard Wi-Fi** | The controller discards both readings. Four consecutive fresh pairs and verified standstill allow acknowledgement. The signal still shows Danger. |
| Select **Acknowledge XO3** | The current proof lets 08317 proceed. The signal returns to Danger after entry. |
| Watch the passenger | The goods train clears the crossover. The main end must prove Normal before the passenger proceeds. |

The shunter holds five resources during the exercise. They are Up East, the
XO3 lead, the goods siding and both turnout ends. The controller refuses a
conflicting Up route. The train reaching the siding does not by itself prove
that the trailing vehicle has cleared the lead.

After all eight movements finish, download the recording and use
[operating-session replay](operations.md#run-the-live-maryport-timetable).
The [Rust tests](../tests/maryport_xo3_nodes.rs) challenge missing locks,
altered readings and obsolete acknowledgements. [Browser checks](../tools/gui-checks/xo3.spec.mjs)
cover the live cab and TV. The drill sends no physical Wi-Fi or DCC commands.

## Lose XO3 proof after Proceed

1. Choose **Start XO3 drill** in the [R13 cab](r13-archive.md#earlier-timetable).
   At the first hold, select **Restore yard Wi-Fi**. Wait for both ends to
   report Reverse for four consecutive ticks.
2. Choose **Acknowledge + lose proof**. Workington shunt shows Proceed and
   08317 starts propelling the wagon along Up East. The ordinary
   **Acknowledge XO3** button runs the original exercise.
3. Watch the TV as the moving train comes within 1,200 mm of the XO3 lead.
   The yard reading becomes Unknown. Workington shunt returns to Danger
   on the same tick. The controller commands zero speed immediately.
   Actual speed falls from 180 to 100, 20 and finally 0 mm per tick.
4. The train stops on Up East. Its leading end is 2,540 mm along the
   3,486 mm block, leaving 946 mm to the crossover. The passenger route
   stays blocked. All five locks remain with 08317.
5. Select **Test stale XO3 feedback**. The count stays at zero. After
   verified standstill, **Restore yard Wi-Fi** discards both old readings.
   Workington shunt stays at Danger even after four new matching pairs.
6. Choose **Acknowledge XO3**. The shunter proceeds under the same locks.
   Watch the train clear the lead and the timetable complete all eight
   movements.

These distances and speeds belong to the virtual R13 fixture. The
[replay checks](../tests/maryport_xo3_nodes.rs) challenge a missing loss
and a reused acknowledgement. The [browser checks](../tools/gui-checks/xo3.spec.mjs)
cover the cab and the 1080p and 4K displays.

## Restart while braking for XO3

Start the [installed simulator](start.md) with a new private checkpoint path.
To [resume the same run](#recover-a-live-maryport-session), replace
`--new-checkpoint` with `--checkpoint` and keep the path unchanged.

```sh
mkdir -p target/maryport-recovery
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8892 550 --maryport-r13 --signalled-timetable --session-recovery \
  --new-checkpoint target/maryport-recovery/xo3-braking.json
```

1. Open the [local cab](http://127.0.0.1:8892/cab) and [TV](http://127.0.0.1:8892/tv).
   Select **Start XO3 drill**, then **Restore yard Wi-Fi**. Wait for four
   matching pairs of Reverse readings.
2. Choose **Acknowledge + restart while braking**. The controller grants
   Proceed, then loses yard proof on approach. Workington shunt returns to
   Danger. The controller restarts automatically one tick later. The separate
   **Restart XO3** control still requires verified standstill.
3. Check **Recovery required** on both screens. Yard proof is Unknown.
   Up East, XO3 lead, goods siding, XO3 main and XO3 yard remain locked to
   08317. The passenger cannot enter. Check the date and weather persist.
4. Wait for 08317 to stop 946 mm short. **Test stale XO3 feedback** must
   leave the count at zero. Select **Restore yard Wi-Fi**. Both ends must
   report Reverse on four consecutive new ticks. The controller also checks
   observed standstill, zero station demand, occupancy and point positions.
5. At 4/4 the signal still shows Danger. Choose **Acknowledge XO3** in the
   current cab. Watch the shunter clear the lead under the original locks.
   The timetable can now finish all eight movements.

| Virtual Up East observation | Head position | Station demand | Observed speed |
| --- | ---: | ---: | ---: |
| Loss of proof | 2,420 mm | 0 mm/tick | 180 mm/tick |
| Checkpoint and restart | 2,520 mm | 0 mm/tick | 100 mm/tick |
| First new observation | 2,540 mm | 0 mm/tick | 20 mm/tick |
| Verified standstill | 2,540 mm | 0 mm/tick | 0 mm/tick |

The cab exercise replaces the controller inside the running simulator.
The [process regression](../tests/maryport_operating_session_cli.rs) also
reopens a moving checkpoint in a new process. The
[replay tests](../tests/maryport_xo3_nodes.rs) reject missing locks, false
standstill and altered events. [Display checks](../tools/gui-checks/xo3.spec.mjs)
cover the cab and both TV sizes.

Only the latest committed moving checkpoint can be restored. An older
journal that already recorded an instant stop on restart during this approach
will fail strict replay. Preserve that file for inspection.

## Reconnect with conflicting yard contacts

1. Select **Start XO3 drill** in the [R13 cab](r13-archive.md#earlier-timetable).
   Wait for the yard node to go offline and 08317 to stop on Up East.
2. Select **Reconnect with conflict**. The simulated drive completes its
   travel. The yard node reports both Normal and Reverse contacts closed.
   Check that the TV and cab show **Online**, Reverse commanded and
   **Conflict** observed. The main end proves Reverse.
3. Check Workington shunt at Danger, 08317 stopped and all five locks held.
   The controller refuses the passenger route. **Test stale XO3 feedback**
   leaves the count at 0/4. Acknowledgement remains disabled.
4. Select **Correct yard contacts**. This removes the simulated fault and
   discards both readings. Each new pair must prove Reverse at both ends
   on the same tick. A gap or contradiction resets the count.
5. At 4/4, check that Workington shunt still shows Danger. Select
   **Acknowledge XO3**. The signal can now clear. The route stays locked
   until the tail clears the crossover. All eight movements can finish.

If the server restarts from a [checkpoint](#restart-with-the-xo3-yard-node-offline)
during the fault, select **Restore yard Wi-Fi**. Fresh feedback shows the
same conflict. Correct it and repeat the four checks and acknowledgement.

## Reconnect with a jammed yard drive

1. Choose **Start XO3 drill** in the [R13 cab](r13-archive.md#earlier-timetable).
   Wait for the yard node to drop offline and 08317 to stop on Up East.
2. Choose **Reconnect with jam**. The yard node comes online with its drive
   stuck at 75% travel. Both end contacts are open. The TV shows Reverse
   commanded, Unknown observed and zero matching pairs. The main end proves
   Reverse. Workington shunt stays at Danger.
3. Choose **Test stale XO3 feedback**. The controller rejects the reading.
   All five locks still belong to 08317. The conflicting passenger route
   remains unavailable.
4. Choose **Clear yard jam** to free the simulated drive. Both readings expire.
   Watch the count rise as both ends prove Reverse on four consecutive ticks.
   A missing or mismatched pair resets the count.
5. At 4/4, check that 08317 is still stopped at Danger. Choose
   **Acknowledge XO3**. The train can now move. The controller keeps the
   route locked until the tail clears. All eight movements can finish.

If the server restarts from a [checkpoint](#restart-with-the-xo3-yard-node-offline)
during the jam, the yard node returns offline. Choose **Restore yard Wi-Fi**
to see the same blocked drive. Only fresh feedback can enable **Clear yard jam**.
The controls affect the virtual railway only.

## Restart with the XO3 yard node offline

Use a private checkpoint file for this virtual session. From the installation
directory, start the [installed simulator](start.md) with session recovery enabled.

```sh
mkdir -p target/maryport-recovery
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8892 550 --maryport-r13 --signalled-timetable --session-recovery \
  --new-checkpoint target/maryport-recovery/xo3.json
```

1. Open the [local cab](http://127.0.0.1:8892/cab) and [TV](http://127.0.0.1:8892/tv).
   Set **Rain** and **Summer** in the cab. Check that the TV shows 21 June
   with BST and all four daylight times. Choose **Start XO3 drill** and wait
   for 08317 to stop with the yard offline.
2. Select **Restart XO3** in the local cab. This reloads the saved session
   into a fresh controller. Both screens keep the same weather and operating
   date. The TV shows **Recovery required**. Workington
   shunt stays at Danger. Up East, the XO3 lead, the goods siding and both
   turnout ends stay locked to 08317. The conflicting passenger route is refused.
3. Watch the Up end prove Reverse again. The yard remains **Unknown**.
   **Test stale XO3 feedback** must leave all five locks and the hold intact.
4. Choose **Restore yard Wi-Fi**. After four consecutive fresh pairs of
   matching contacts, the controller checks standstill, station feedback
   and occupancy. Workington shunt still shows Danger.
5. Select **Acknowledge XO3**. Only the current readings permit this action.
   The signal clears under lock. The passenger waits until the wagon clears
   the crossover and the main end proves Normal. All eight moves can finish.

Both the local restart and a new process refuse a missing, damaged or
outdated journal. To rehearse a process failure, stop the simulator at step 2
and relaunch with `--checkpoint` in place of `--new-checkpoint`. Keep the
same path. Restarting during the four readings or before acknowledgement
discards the old proof. An emergency stop needs its own reset.

Before checking a local **Restart XO3** request, the writer handles stops
already queued by phone readers. A valid stop latches in the current run
and prevents the restart. The cab keeps the same run ID and route locks.
Check standstill and reset the emergency stop before requesting a restart
again. The usual recovery and checkpoint checks still apply.

[Process checks](../tests/maryport_operating_session_cli.rs) ·
[Deterministic replay](../tests/maryport_xo3_nodes.rs) ·
[TV and cab checks](../tools/gui-checks/xo3.spec.mjs)

## Recover a live Maryport session

Use the [TV bundle](start.md#watch-the-simulation-on-a-tv), then start the
signalled simulator with a private checkpoint path. `--new-checkpoint`
refuses to overwrite an existing journal or its private recovery record.

```sh
mkdir -p target/maryport-recovery
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8876 800 --session-recovery --layout-effects \
  --new-checkpoint target/maryport-recovery/session.json
```

Start from the [cab](http://127.0.0.1:8876/cab) and follow the
[TV](http://127.0.0.1:8876/tv). In the cab you can inject a detector, point or
virtual command-station fault. To rehearse a process failure, stop the simulator
while the wagon is parked or a train is moving. Restart under the same account
and change only `--new-checkpoint` to `--checkpoint`. Use the same canonical
path and state directory. Check the retained timetable, train positions,
wagon occupancy and route locks. The TV shows **Recovery required** while
the controller holds movement.

Request fresh virtual feedback from the cab. Acknowledge recovery once the cab
shows standstill and valid station, detector and point proof. Movement needs
fresh authority. Old cab leases and demands cannot resume traction. Download
the finished replay to verify the hold, proof, acknowledgement and remaining
movements.

A further session fault retires the earlier acknowledgement and its proof.
Request another sample after standstill. A detector or point disagreement also
invalidates the affected proof. If a Class 37 AWS warning or brake demand was
pending, recover the suspended cab and acknowledge AWS before applying power or
handing back. Old journals that depend on an invalid hold release can fail
strict replay. Preserve the original recording for investigation.

Only one simulator can hold the checkpoint lock. It keeps an exact copy of
the latest committed journal under `$XDG_STATE_HOME/model-railway-control/maryport`
(default `~/.local/state/model-railway-control/maryport`). Keep that directory
private and separate from checkpoint backups. On Linux the record must be
a regular file with owner-only permissions and no other links. The controller
cannot detect a simultaneous rollback of both copies.

`--checkpoint` requires both copies to match and the journal to pass replay
and configuration checks. Missing, partial, stale or unsupported data stops
startup. Leftover temporary files cannot supply proof. Preserve the originals
and inspect the error, including after an interrupted write. Never recreate
the private record from a backup. A supported legacy recording can still
replay without establishing that its state is current. Even after a successful
poll, a restart requires a fresh poll and acknowledgement.

## Run the detector-loss drill

1. Start the local simulator and open the cab and TV views as above. Choose
   **Start detector-loss drill** in the cab.
2. As the passenger approaches the Up lift-out, the TV marks the span
   **Unknown** and continues to show its route lock. The passenger stops short.
   The shunter can finish its separate movement. The simulator also enforces the
   detector boundary without a signal. Affected route locks survive arrival and
   restart until reconciliation.
3. Choose **Restore feedback** to take a fresh virtual detector sample. The cab
   and TV show that acknowledgement is pending. The passenger stays stopped and
   keeps its route.
4. Choose **Acknowledge recovery** after the cab confirms the stop. The
   passenger resumes automatically under automation. If a WiThrottle cab holds
   the passenger lease, it can now command movement or return the train to
   automation. Download the recording when the session completes.

[Engine Driver](https://github.com/JMRI/EngineDriver) is the open-source Android
WiThrottle cab for Maryport. Start the same simulator with the optional
WiThrottle listener. The browser remains the operator control for detector
recovery.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8766 650 127.0.0.1:12090
```

On an Android device connected over USB with ADB configured, run
`adb reverse tcp:12090 tcp:12090` on the simulator computer. In Engine Driver,
enter `127.0.0.1` and port `12090` manually. The roster exposes short address 3
for the shunter and short address 4 for the passenger. Both cabs share the Rust
controller's leases and route locks. The automated test drives WiThrottle over
TCP and replays the result. Android app operation awaits a device check.
[ADB port forwarding](https://developer.android.com/develop/ui/views/layout/webapps/access-local-server),
[Engine Driver connection instructions](https://enginedriver.mstevetodd.com/operation/operation.html#ip-address-and-port),
[WiThrottle protocol](https://www.jmri.org/help/en/package/jmri/jmrit/withrottle/Protocol.shtml).

## Run the restart recovery drill

Use the packaged display, then run the simulator with a checkpoint file in an
existing directory.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8770 650 127.0.0.1:12091 --new-checkpoint target/maryport-recovery.json
```

1. Open the [browser cab](http://127.0.0.1:8770/cab) and
   [TV](http://127.0.0.1:8770/tv). Choose **Start detector-loss drill**. Wait
   for the passenger to show **Stopped** and the Up lift-out to show
   **Unknown**.
2. Stop the simulator with Ctrl+C in its terminal. Restart with
   `--checkpoint` in place of `--new-checkpoint` at the same path. The
   views reconnect and show **Recovery required** with the saved positions and
   route locks. The controller invalidates the previous feedback sample and cab
   leases.
3. Choose **Restore feedback** in the browser cab, then **Acknowledge recovery**
   once the trains are stopped. Automation can resume. Stock Engine Driver can
   reconnect on port `12091` and acquire a new cab lease after acknowledgement.
4. Download the recording when the session completes. Run
   `target/release/model-railway-control replay maryport-live-report.json` to
   verify the full session, including the restart.

The checkpoint covers the active detector hold. The simulator validates the
saved history against the built-in Maryport scenario before accepting
connections. A corrupt save blocks startup. Acknowledgement removes the
checkpoint.

For Engine Driver over USB, forward this drill's port with
`adb reverse tcp:12091 tcp:12091` and enter `127.0.0.1` and port `12091` in the
app.

## Run the braking pilot

Use the packaged display. Start Maryport with a
[passenger braking profile](../tests/fixtures/maryport-braking-profile.json).

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8773 650 127.0.0.1:12092 \
  --braking-profile tests/fixtures/maryport-braking-profile.json
```

To read the profile JSON from standard input, use `--braking-profile -`
and close the stream before opening the cab. Timetable modes use built-in
braking rates and reject external profiles.

Open the [browser cab](http://127.0.0.1:8773/cab), choose
**Start braking pilot**, and watch the [TV display](http://127.0.0.1:8773/tv).
The passenger card shows requested and observed speeds. When the lift-out
becomes **Unknown**, the requested speed drops to zero, **Braking** appears, and
the train continues to slow under its route locks. Choose **Restore feedback**,
then **Acknowledge recovery** once the stop is observed. Download the completed
recording for `replay`.

The two profile rates set the speed change per simulation tick. With the example
profile, acceleration is 100 and braking is 120 mm/tick². The route via the Up
lift-out is capped at 480 mm/tick to fit one observation tick plus the braking
distance within the 1,200 mm detector-loss window. At that cap, the example
stops 89 simulated mm short. The controller applies the same limit to automation
and stock WiThrottle commands on port `12092`. For Engine Driver over USB,
forward it with `adb reverse tcp:12092 tcp:12092`.

The recording includes the profile. To run the pilot through the restart drill,
add `--new-checkpoint target/maryport-braking-recovery.json`. Restart with
`--checkpoint` at the same path and keep the same braking profile.

## Run the emergency-stop drill

Use the packaged display, then start with the passenger braking profile.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8776 800 127.0.0.1:12093 \
  --braking-profile tests/fixtures/maryport-braking-profile.json
```

1. Open the [browser cab](http://127.0.0.1:8776/cab) and
   [TV](http://127.0.0.1:8776/tv). Choose **Start session**.
2. When the passenger leaves the platform and the shunter is still moving into
   the goods siding, press **Emergency stop**. The red alert stays visible while
   both trains stop. Their block and point locks stay held.
3. Watch for verified standstill. Choose **Reset emergency stop**. Automation
   can resume where route authority permits. A train under manual control waits
   for a new throttle command. Any separate detector or restart hold still
   requires its own recovery.
4. Download the recording on completion. Use `replay` to verify the stop, held
   locks, rejected commands and reset.

You can press **Emergency stop** while waiting for a start, stop or reset
reply. If the session is still **Ready**, a valid stop cancels earlier queued
starts, including signal, XO3 and AWS drills and local manual goods.
The cab can report that the session is not running. No stop is latched.
Check the live state and send a fresh start only when you intend to run.
If the session has already started, the usual layout stop applies.

Before dispatching a start, emergency reset, positive speed or cab drive
command, the writer checks both HTTP listeners for complete stops. A valid
stop in that scan cancels earlier power demands before the next tick.
A repeat stop waiting behind a reset keeps the same latch and cancels the
earlier reset. The usual pairing, identity, run and target checks still
apply. A partial request alone cannot latch a stop or block cab braking.

**Start order is uncertain** or **Reset order is uncertain** means the
request was refused. A full listener can hide a stop, a socket inspection
can fail or a phone reader can still be identifying a request. Even a
request sent after the stop reply can be refused while the backlog drains.
Check the live state and wait for verified standstill before a fresh reset.
There is no automatic retry. Sustained traffic can prevent a start or reset
indefinitely.

The writer normally checks up to eight waiting connections per listener.
At stop and reset it can mark a ninth connection. The next check can
inspect all nine. The audit records `superseded_by_stop` for a known
earlier start or reset and `ordering_uncertain` when it cannot tell the order.
A reset overtaken by a stop refers to that stop's revision in the audit,
even if a cab disconnects before the reset is refused.
The server cannot establish when a handset sent a request.

Check the live indication even if a reply is lost. Repeating the stop keeps
the latch and cancels any earlier reset still waiting in the phone queue.
The cab sends throttle, desk power and reset without waiting for a heartbeat
reply. A late heartbeat cannot submit those commands after another cab stops.
Use the live standstill indication before resetting.

Stock WiThrottle can continue to use port `12093`. The layout-wide stop and
reset are browser cab actions. Positive speed requests, new leases and routes
are inhibited while the latch is active. For Engine Driver over USB, forward the
port with `adb reverse tcp:12093 tcp:12093`.

The latch applies to the running virtual session. If a detector checkpoint is
active at restart, the saved emergency stop remains latched and the controller
verifies standstill again.

## Run the Up lift-out signal drill

Use the packaged display, then start the signal pilot.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8780 650 127.0.0.1:12094 --signal-pilot
```

1. Open the [browser cab](http://127.0.0.1:8780/cab) and
   [TV](http://127.0.0.1:8780/tv). Choose **Start signal drill**. The Up
   lift-out signal starts red. It clears once the passenger has its route
   locked, the points align and fresh virtual feedback confirms the lift-out
   clear.
2. When detector feedback is lost on the approach, the signal returns to red and
   the passenger brakes short under its route locks.
3. Choose **Restore feedback** to take a fresh sample. The signal stays red
   until standstill and **Acknowledge recovery**. It then clears for the
   passenger and returns to red after the train passes.
4. Download the recording when the session completes. Use `replay` to check the
   signal aspects, stop and passage.

The pilot uses the example braking profile. Supply a different
[profile](#run-the-braking-pilot) with `--braking-profile <file>` or
`--braking-profile -`. Stock Engine Driver uses the standard WiThrottle listener
on port `12094`. For Android over USB, forward it with
`adb reverse tcp:12094 tcp:12094`.

## Run the XO2 Up point-proof drill

Use the packaged display, then start the point-proof pilot. It uses the Up
lift-out signal and example braking profile.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8783 650 127.0.0.1:12095 --point-proof-pilot
```

1. Open the [browser cab](http://127.0.0.1:8783/cab) and
   [TV](http://127.0.0.1:8783/tv). Choose **Start point-proof drill**. XO2 Up is
   commanded to reverse for the passenger route.
2. On the approach, the simulated point reports normal. The TV shows both
   positions and the signal goes red. The passenger brakes short with the route
   locks held.
3. Choose **Restore point feedback** to take a fresh matching sample. The signal
   stays red. After verified standstill, choose **Acknowledge point recovery**.
   The signal clears for passage when the rest of the route is proved.
4. Download the completed recording. Use `replay` to check the disagreement,
   stop, acknowledgement and passage.

Stock Engine Driver uses standard WiThrottle on port `12095`. For Android over
USB, forward it with `adb reverse tcp:12095 tcp:12095`. The browser cab provides
the point recovery controls.
