# Maryport operating sessions

[Home](../README.md) · [Progress](PROGRESS.md) · [Roadmap](ROADMAP.md)

For current operation, use the [automatic R13 timetable](r13-automatic.md).
The sessions below retain their original controls and operating rules.

Use the [Actions package](start.md#run-the-headless-simulation). Run commands
from the installation directory.

- [Operate live Maryport](#operate-live-maryport)
- [Review private command decisions](#review-private-command-decisions)
- [Run the live Maryport timetable](#run-the-live-maryport-timetable)
- [Run the signalled Maryport timetable](#run-the-signalled-maryport-timetable)
- [Rehearse moving takeover with Engine Driver](#rehearse-moving-takeover-with-engine-driver)
- [Run the Maryport driving physics comparison](#run-the-maryport-driving-physics-comparison)
- [Drive the Maryport locomotive cab](#drive-the-maryport-locomotive-cab)
- [Run the TV and phone operator station](#run-the-tv-and-phone-operator-station)

## Operate live Maryport

Start the [packaged simulator](start.md#run-the-headless-simulation) from the
installation directory.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html 127.0.0.1:8766 650
```

Open the [browser cab](http://127.0.0.1:8766/cab) on the computer. Open the
[live TV view](http://127.0.0.1:8766/tv) on its TV output and choose
**Fullscreen**. Both views follow the same virtual railway. The TV shows live
positions, occupancy, point settings and route locks. The cab also shows who
controls the shunter and its requested and observed speeds.

Start a session in the cab. Wait for the shunter to clear the headshunt and
start moving into the goods siding. Take control, change speed and wait for the
cab to show the observed speed before returning to automation. The shunter keeps
its route authority throughout the handover. The passenger follows its available
routes while the cab is in use. After six seconds without a cab heartbeat, the
simulator requests a stop and retains route authority. Reacquire the stopped
shunter from a cab to resume.

Download the recording from the completed session and verify it with
`target/release/model-railway-control replay maryport-live-report.json`. The
recording contains the applied events, observations and ownership transitions.
The loopback simulator uses the virtual command station.

## Review private command decisions

For [#171](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/171),
use a private Linux account and a state directory outside the checkout and
delivery tree. Live servers write under `$XDG_STATE_HOME/model-railway-control/audit`
or `$HOME/.local/state/model-railway-control/audit`. Keep both files private.
Never attach them to an issue, a CI report or a distribution.

Find the cab's run ID in `/api/state`. Standalone WiThrottle prints
`Audit session <session>` after the listener address. Compare the requested
and observed speeds in `motion` for the selected locomotive.
Reopen `<session>.jsonl` and compare the decisions with the
attempts you recorded independently. Each line gives the time in microseconds
since the Unix epoch, sequence, source, verified phone identity or `unknown`,
action, target, decision, reason and controller revision. In the accessory
drill the revision counts replay steps, including ticks between commands.
Check old and new owners and lease epochs against the handover. A grant
records a controller decision. Check movement and locks separately in the
railway replay.

An existing stop latch or verified throttle lease can link a repeat to the
first decision via `duplicate_of`. Matching text or timing cannot prove that
two requests came from one press. Every stop still goes to the controller.

Before ending a run, allow the writer to finish. Check that `<session>.count`
matches the expected number of rows and that each sequence from 1 through
that number occurs exactly once. Include automatic ownership changes. Treat
any missing file, partial row, gap, mismatch or audit warning on standard
error as incomplete evidence. The writer runs off the command path with a
bounded queue. A stalled disk or abrupt exit can lose pending records.
The count cannot detect simultaneous loss of both files. Keep the independent
attempt list and verify the original replay separately.

## Run the live Maryport timetable

Use the [local TV bundle](start.md#watch-the-simulation-on-a-tv), then start the
operating session.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8812 650 --operating-session
```

Open the [browser cab](http://127.0.0.1:8812/cab) and the
[TV view](http://127.0.0.1:8812/tv). Start the timetable in the cab. The
passenger waits while the opening shunt holds the shared route. Watch the
timetable show the reason and the actual departure once the route clears.

Take over the moving shunter as it leaves the headshunt for the goods siding.
Watch the passenger run on its separate route. Return the shunter to automation
while it is moving. Both transfers preserve the current speed, direction and
route locks. Automation sets out the wagon, later returns at crawl speed to
collect it, and clears the siding once the wagon tail passes. The passenger
stops at the platform and runs its next scheduled leg.

Use **Download replay** after both jobs finish. The recording includes timetable
results, cab inputs, dispatch decisions and the resulting railway state. The
Rust replay runs the timetable again from the original R12 starting state.

```sh
target/release/model-railway-control replay maryport-operating-session.json
```

## Run the signalled Maryport timetable

Use the [local TV bundle](start.md#watch-the-simulation-on-a-tv), then start the
signalled operating session.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8814 550 --signalled-timetable
```

Open the [cab](http://127.0.0.1:8814/cab) and [TV](http://127.0.0.1:8814/tv).
Start the normal timetable or choose the signal protection drill. The
[seven signals](../tests/fixtures/maryport-timetable-signals.json) cover all
five booked route entrances and the two lift-out spans. The TV shows the signal
aspects, commanded and observed points, and speed limits. Green requires the
matching route locks, aligned points and fresh clear feedback. A booked wagon
pickup has a separate crawl indication while the siding signal stays red and the
known wagon occupies the block.

In the drill, watch the Up lift-out signal return to red as the passenger
approaches. The passenger brakes to a stop before the lift-out and keeps its
route locks. The goods job can still use its separate route. From the cab,
restore feedback after verified standstill, then acknowledge the signal proof.
The passenger resumes under its original authority. After it passes, the signal
returns to red.

The browser cab uses the active route's speed limit. An excessive demand is
refused and appears on TV. Once the timetable finishes, download the recording
and run
`target/release/model-railway-control replay maryport-operating-session.json` to
verify the signal decisions, movement and locks.

## Rehearse moving takeover with Engine Driver

Use the [local TV bundle](start.md#watch-the-simulation-on-a-tv) and start the
signalled timetable with its WiThrottle listener. This timetable books the
passenger departure at tick 17, giving the phone cab a window to take the
shunter while it is moving into the siding.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8816 900 127.0.0.1:12104 --engine-driver-demo
```

On a USB-connected Android device with ADB configured, run
`adb -d reverse tcp:12104 tcp:12104` on the simulator computer. Enter
`127.0.0.1` and port `12104` in the stock app. In an Android emulator, use
`adb -e reverse tcp:12104 tcp:12104` for a single running emulator.
[Engine Driver downloads](https://enginedriver.mstevetodd.com/downloads/index.html)
·
[ADB port forwarding](https://developer.android.com/develop/ui/views/layout/webapps/access-local-server#set-up-reverse-port-forwarding-with-adb).

1. In Engine Driver, enable **Show Advanced Preferences?**. Under
   **Select Loco Preferences**, enable **Allow loco select while moving?** and
   disable **Stop on Release?** for this rehearsal. The app's default
   stop-on-release setting sends an explicit stop command.
   [Engine Driver preferences](https://enginedriver.mstevetodd.com/configuration/preferences.html#select-loco-preferences).
2. Connect the app. Open its server roster. In the
   [browser cab](http://127.0.0.1:8816/cab), choose
   **Start Engine Driver timetable**. Keep the
   [TV view](http://127.0.0.1:8816/tv) visible.
3. When the shunter moves from the headshunt into the siding, select **shunter**
   (short address 3) in the app. The TV shows **WiThrottle cab** and the route
   locks. Change speed within the shown limit and watch the passenger depart
   while the phone still holds the shunter.
4. Open locomotive selection and release the shunter while it is moving. TV
   shows the return to automation and the next goods movement. If the phone
   loses its connection, the controller stops the train under lock. Reconnect
   and select the stopped train to resume.
5. After both jobs finish, download the recording from the browser cab. Verify
   it with
   `target/release/model-railway-control replay maryport-operating-session.json`.
   The recording includes the cab commands, passenger departure and retained
   authority.

The moving handover was exercised with stock Engine Driver 2.44.237 on an
Android 9 emulator. The repository tests exercise loss of the TCP connection and
recovery, plus refusal of a second cab while the original lease is held.

### Stop the selected locomotive

The simulator accepts WiThrottle `X` and the exact `V-1` sent by
[Engine Driver 2.44.237](https://github.com/JMRI/EngineDriver/releases/tag/release-2.44.237)
as emergency stops for the locomotive on that throttle. Both require the
current lease and leave the route locked while the train stops. Other
negative speed values are invalid. Ordinary `V0` and idle `I` remain
zero-speed requests in the [decision record](#review-private-command-decisions).

The `V0` reply confirms zero demand. Check the observed speed on the TV.
After `X` or `V-1`, wait for standstill and release the locomotive to hand
control back to automation. The gateway refuses positive speed on that
selection even after an ordinary zero, a query or another selection of the
same locomotive. A stock speed frame carries no proof that the driver sent
it after the stop. An ordinary zero by itself does not impose this hold.
Other trains can keep moving. Only the
[browser cab emergency stop](protection.md#run-the-emergency-stop-drill)
latches the whole layout.

If the reply buffer overflows, the gateway checks complete stops in the
current bounded read before disconnecting. It refuses further speed and
release requests in that read. A disconnect can stop a train without
proving that the gateway received the stop frame. Check the audit record.
The gateway rejects positive speed buffered across a layout stop, even
when the stop and reset both occur between gateway polls. A fresh frame
still needs a valid selection and lease. The gateway cannot date a frame
that first reaches it after reset.

## Run the Maryport driving physics comparison

Use the [local TV bundle](start.md#watch-the-simulation-on-a-tv), then start one
preset. Use `heavy` or `low-adhesion` in place of `light` for the other runs.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8818 550 --driving-physics light
```

1. Open the [cab](http://127.0.0.1:8818/cab) and [TV](http://127.0.0.1:8818/tv),
   then choose **Start signalled timetable**. Compare the 120 t light and 240 t
   heavy passenger consists on the same 8‰ grade. The TV shows demand and
   observed speed, signed gradient and acceleration, requested and applied
   tractive effort, and stop distance once measured.
2. In the low-adhesion preset, watch for **Wheel slip** as the passenger
   accelerates. Take over the passenger in the cab, reduce the speed demand and
   apply **Sand**. The TV shows the sanding state and whether the available grip
   meets demand.
3. Choose **Start signal protection drill** from a fresh session to stop the
   passenger at red. It stops short of the Up lift-out under its route locks
   even if the passenger has a manual cab lease. Restore signal proof after
   standstill, acknowledge recovery and return the train to automation to finish
   the timetable.

Download the finished recording from the cab and run
`target/release/model-railway-control replay maryport-operating-session.json`.
Replay checks the selected preset, cab commands, traction readings, stopping
distance and route locks. The
[preset values](../tests/fixtures/maryport-driving-physics.json) and displayed
distances belong to the virtual layout.

## Drive the Maryport locomotive cab

Use the [local TV bundle](start.md#watch-the-simulation-on-a-tv), then start the
Class 37 timetable.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8822 1000 --locomotive-cab class-37
```

Open the [cab](http://127.0.0.1:8822/cab) and [TV](http://127.0.0.1:8822/tv).
Start the timetable and take over the moving Class 37. Set power, train brake or
locomotive brake, then apply the controls. Try coasting with power and brakes
released. Select the reverser at verified standstill with power off. The
controller permits traction only in the direction of the locked route. The
gauges use the virtual layout's speed units.

Choose **Start AWS drill** from a fresh session and take over before the Up
lift-out approach. Enable cab audio to hear the warning or watch the AWS
indicator. Acknowledge within three simulation ticks to clear the warning. Let
the warning time out to practise recovery. Set power to zero, wait for
standstill, acknowledge, then issue a fresh drive demand. The signal protection
drill separately proves that the Up lift-out can stay red with the train stopped
under lock. The cab layout and AWS sequence draw on Class 37 and RAIB
references.
[Class 37 cab guide](https://www.armstrongpowerhouse.com/free_download/manuals/APC37V2_Manual.pdf#page=17)
·
[RAIB AWS background](https://assets.publishing.service.gov.uk/media/5729a636e5274a036700000f/R082016_160505_Wootton_Bassett_Jn.pdf#page=86)

Use `--locomotive-cab distributed-freight` to drive the separate 240 t virtual
freight consist over the same booked main-line paths. Compare lead and remote
power, then compare the train brake, independent locomotive brake and
speed-dependent dynamic brake with power released. The TV and cab show the
applied forces. Finish the timetable under automation and download the replay.
Run
`target/release/model-railway-control replay maryport-operating-session.json` to
verify controls, interlocking evidence and the timetable together.

## Run the TV and phone operator station

Use the [local TV bundle](start.md#watch-the-simulation-on-a-tv). Use the
simulator computer's private IPv4 address for the second listener. The example
uses `192.168.1.20`.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8830 700 --operator-station 192.168.1.20:8831 --locomotive-cab class-37
```

1. On the simulator computer, open the [TV display](http://127.0.0.1:8830/tv)
   and select **Fullscreen**. Choose **Pair phone** and scan the QR with a phone
   on the same network. The QR is available on the simulator computer's TV view.
2. Start the timetable from the [local cab](http://127.0.0.1:8830/cab). On the
   phone, select **Shunter** or **Passenger**, wait for the booked movement,
   then choose **Take over**. Return the train to automation before selecting
   another. The TV shows the selected train's current and next services, cab
   owner and locked route.
3. Other screens on the same network can watch `/tv` at the second listener's
   address. If TV polling drops, the display marks the last state stale and
   refreshes on reconnect.

After six seconds without valid cab contact, the simulator requests a stop under
the existing route locks. It checks for cab loss between movement ticks and
before responding to the TV or accepting dispatch requests. Normally the other
cab keeps its own authority. With `--session-recovery`, both cabs lose control
and the whole timetable holds. Wait for standstill, then
[recover the session](protection.md#recover-a-live-maryport-session).
Reconnecting requires a new lease.

HTTP headers and body share a 250 ms read deadline. An incomplete request has no
effect. After a timeout, refresh the cab state before retrying. A complete
command may already have taken effect if only its reply was lost.

The optional listener uses local HTTP for the virtual simulator on a trusted
private network. The simulator computer's loopback listener remains available
for local operation. The second listener requires a paired credential for
commands. When enabled, it reserves phone identities for paired clients.
Ordinary phone requests expire after two seconds in the queue. Decoded
emergency stops have a separate queue and still require a paired client
and the current run ID even if the reply times out. A stop takes priority
over queued demands. If the cab reports that a stop superseded a reset,
check the live state and wait for verified standstill before resetting.
Only send a new manual throttle or cab drive demand after reset. The
server refuses older demands even if the lease is still current.
Pending replies do not occupy phone readers. Up to eight slow HTTP
writes can finish in the background. If these slots fill, a reply can
be incomplete even when the command took effect.
