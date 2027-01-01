# Goods operations

[Home](../README.md) · [Progress](PROGRESS.md) · [Roadmap](ROADMAP.md)

Use the [Actions package](start.md#run-the-headless-simulation). Run commands
from the installation directory.

- [Run the wagon set-out](#run-the-wagon-set-out)
- [Run the false-clear drill](#run-the-false-clear-drill)
- [Run the occupied-siding restart drill](#run-the-occupied-siding-restart-drill)
- [Run the wagon pickup](#run-the-wagon-pickup)
- [Run the R13 brake-test drill](#run-the-r13-brake-test-drill)
- [Run the R13 brake retest after recoupling](#run-the-r13-brake-retest-after-recoupling)
- [Restart during the R13 brake retest](#restart-during-the-r13-brake-retest)
- [Run the train-separation drill](#run-the-train-separation-drill)
- [Run the separation recovery drill](#run-the-separation-recovery-drill)

## Run the wagon set-out

Use the packaged display, then start the wagon set-out pilot.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8786 650 127.0.0.1:12096 --wagon-setout
```

1. Open the [browser cab](http://127.0.0.1:8786/cab) and
   [TV](http://127.0.0.1:8786/tv). Choose **Start wagon set-out**. Automation
   brings the shunter and coupled wagon into the headshunt, reverses, then
   propels the wagon into the goods siding.
2. Once the controller verifies standstill and full placement inside the siding,
   it uncouples the wagon. Watch the shunter withdraw to the headshunt while the
   wagon stays visible in the occupied siding.
3. Download the completed recording and run `replay <recording.json>`. It
   records the shunter clearing the siding and releasing the withdrawal route,
   the following request being refused with `BlockOccupied`, and the passenger
   completing its run at the down platform.

Stock Engine Driver uses standard WiThrottle on port `12096`. For Android over
USB, forward it with `adb reverse tcp:12096 tcp:12096`.

### Hear the wagon set-out call

Start the
[signalled virtual timetable with layout effects](effects.md#run-maryport-with-layout-effects).
The TV shows the call once the shunter stands in the headshunt with zero speed
demand and a fresh **Occupied** detector report confirms the detached wagon is
still in the goods siding. Stale or contradictory feedback keeps the call
silent.

Put a local `wagon_set_out.mp3` or `wagon_set_out.wav` in the directory supplied
to the TV builder's `--radio-voices` option. Use one format for this cue. The
same directory can hold the existing brake-test and stop-at-danger recordings.

## Run the false-clear drill

Use the packaged display, then start the false-clear drill.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8789 650 127.0.0.1:12097 --false-clear-drill
```

1. Open the [browser cab](http://127.0.0.1:8789/cab) and
   [TV](http://127.0.0.1:8789/tv). Choose **Start false-clear drill**.
2. After the shunter sets out the wagon and clears the siding, the virtual
   detector reports **Clear**. TV shows the disagreement with the occupied
   siding. The controller refuses the following siding route. The passenger
   continues to the down platform.
3. Choose **Restore siding feedback** when the passenger finishes. A fresh
   **Occupied** sample clears the disagreement. The parked wagon still occupies
   the siding, so the next entry request is also refused.
4. Download the recording. Run `replay <recording.json>` to verify both
   refusals, the fresh feedback and the passenger's arrival.

Stock Engine Driver uses standard WiThrottle on port `12097`. For Android over
USB, forward it with `adb reverse tcp:12097 tcp:12097`.

## Run the occupied-siding restart drill

Use the packaged display. Start the controller with a dedicated
[checkpoint path](protection.md#recover-a-live-maryport-session).

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8798 650 127.0.0.1:12098 \
  --new-checkpoint target/maryport-siding-recovery.json --siding-restart-drill
```

1. Open the [browser cab](http://127.0.0.1:8798/cab) and
   [TV](http://127.0.0.1:8798/tv). Choose
   **Start occupied-siding restart drill**. Automation sets out the wagon, then
   stops the passenger under its own route while the siding detector disagrees.
   If a cab has the passenger, stop it under that route before restarting.
2. When the cab shows the checkpoint is ready, stop the controller process and
   restart with `--checkpoint` in place of `--new-checkpoint`. Keep the same
   path and account. TV shows **Recovery required**, the parked wagon and
   the retained passenger route locks.
3. **Test stale feedback** submits an old sample and leaves recovery latched.
   **Restore siding feedback** takes a fresh **Occupied** sample. After
   standstill is verified, choose **Acknowledge siding recovery** to let the
   passenger finish.
4. Download the recording. Run `replay <recording.json>` to verify the retained
   locks, stale sample refusal, recovery and the siding request still blocked by
   the wagon.

Stock Engine Driver uses standard WiThrottle on port `12098`. For Android over
USB, forward it with `adb reverse tcp:12098 tcp:12098`.

## Run the wagon pickup

Use the packaged display and start the R13 pickup pilot. Choose **Layout sound**
on TV before departure for locally installed speech.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8802 500 127.0.0.1:12099 --wagon-pickup
```

1. Open the [browser cab](http://127.0.0.1:8802/cab) and
   [TV](http://127.0.0.1:8802/tv). Choose **Start wagon pickup**. The shunter
   sets out the wagon and clears the goods siding. Ordinary entry is then
   refused because the wagon is still there.
2. The controller grants the shunter restricted pickup authority. TV shows the
   crawl limit of 60 simulated mm/tick, verified standstill at the wagon, and
   coupling under lock.
3. Watch the shunter draw the coupled wagon into the headshunt. The siding stays
   occupied until the wagon's tail clears. The passenger completes its own run.
4. Download the recording and run `replay <recording.json>` to verify the route
   refusal, contact, coupling and tail clearance.

The [pickup call](../src/maryport_live/pickup_radio.rs) uses the authorised
coupling, locked withdrawal and a fresh movement tick showing the complete train
clear at standstill. The earlier parked-wagon sample cannot prove clearance. A
separation, missing occupancy, detector hold in the yard or contradictory
feedback suppresses the call. The radio cannot grant authority.

| Speaker | TV dialogue |
| --- | --- |
| Nick, driver of 08317 | Maryport yard, driver of zero eight three one seven. Wagon’s coupled. We’re stopped in the headshunt, clear of the goods siding. |
| Derek, Maryport yard | Received. Shunter and wagon clear of the goods siding. |

Use `wagon_pickup.mp3` or `wagon_pickup.wav` and an optional
`wagon_pickup.reply_ms` containing the start of Derek’s reply in milliseconds.
TV shows the dialogue even without a recording.

Stock Engine Driver uses standard WiThrottle on port `12099`. For Android over
USB, forward it with `adb reverse tcp:12099 tcp:12099`.

## Run the R13 brake-test drill

Start the eight-movement signalled timetable with virtual brake feedback
controlled from the cab. The drill selects Maryport R13 and enables layout
effects. It needs no hardware.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8886 250 --brake-test-drill
```

1. Open the [TV](http://127.0.0.1:8886/tv) and enable **Layout sound**. Choose
   **Start brake-test drill** in the [cab](http://127.0.0.1:8886/cab). Derek
   asks Nick for a brake test once 08317 couples at verified standstill. The cab
   buttons simulate wagon feedback. Neither the recording nor its duration
   grants movement.
2. At **Awaiting application**, check that the siding, XO3 yard and headshunt
   remain locked. Choose **Apply brakes**, then **Test stale feedback**. The
   test must stay at **Awaiting release**. The passenger can complete its own
   booked movements.
3. Choose **Simulate failure**. The test stays failed with both requested and
   observed speed at zero. Choose **Retry brake test**, then **Apply brakes**
   and **Release brakes**. Only a fresh application and release for that attempt
   can pass. The locks transfer directly to the return route. The siding-clear
   report waits for the whole train to stop clear.
4. Download the replay and run
   `target/release/model-railway-control replay <recording.json>`. Replay
   includes refused samples, the test result and the lock transfer.

To practise a restart, add
`--session-recovery --new-checkpoint target/r13-brakes.json` from the start.
While the test is held, restart with `--checkpoint` in place of
`--new-checkpoint`. Keep the path unchanged. Complete session recovery and retry
with a new pair of readings. A pass can be used only once, on the current or
next simulation tick. A restart before transfer invalidates it. A retry has a
new test ID and starts with sample 1 again.

New automatic R13 pickups simulate application and release on successive ticks
through the same [authority check](../src/handover/brake_test.rs). Older
journals retain their original replay rules. Start a fresh checkpoint for the
new R13 session. The private Studio recording uses the existing `brake_test.mp3`
slot. An optional `brake_test.reply_ms` gives Nick’s start in milliseconds.
Captions work with sound off.

## Run the R13 brake retest after recoupling

Start the virtual drill with the packaged display.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8887 200 --brake-retest-drill
```

1. Enable **Layout sound** on the [TV](http://127.0.0.1:8887/tv). In the
   [cab](http://127.0.0.1:8887/cab), choose **Start brake-retest drill**. The
   initial pickup passes its automatic test. When the coupling fails at the
   headshunt, that pass is discarded. Shunter 08317 stops with the goods siding,
   XO3 yard and headshunt locked.
2. At verified standstill choose **Restore siding feedback**,
   **Check coupler contact** and **Recouple wagon**. TV shows
   **Brake retest required**. Derek asks for the test and Nick confirms
   standstill. The [local recording](effects.md#generate-elevenlabs-crew-voices)
   uses the same `brake_test.mp3` and optional `brake_test.reply_ms` as the
   pickup drill. The call plays once per recoupling. Repeated observations and
   retries do not replay it. Captions work with sound off.
3. Choose **Apply brakes**. Try **Test stale feedback**, then
   **Simulate failure**. The old reading cannot prove release and failure holds
   the route. Choose **Retry brake test** to start a new attempt, then
   **Apply brakes** and **Release brakes**.
4. Leave **Brake retest passed** on screen. The passenger can finish, but 08317
   stays stopped. Choose **Acknowledge separation recovery** to resume the
   original withdrawal. Watch the tail clear the siding before the route
   releases.
5. Download the replay. Run
   `target/release/model-railway-control replay <recording.json>` to reproduce
   the split, retest, rejected inputs, acknowledgement and withdrawal.

The same protection applies to `--maryport-r13 --separation-recovery-drill`.
Unlike the automatic transfer at pickup, the retest waits for a person. The pass
stays valid only for the same attempt while standstill, route locks, attachment
and fresh Occupied proof remain intact. An emergency stop or loss of proof
interrupts the test. After restoring protection, retry and acknowledge the new
pass. Earlier journals replay with their recorded rules.

## Restart during the R13 brake retest

Run the [brake retest](#run-the-r13-brake-retest-after-recoupling) with a
dedicated checkpoint file. The simulator saves each change from recoupling until
the cab acknowledges the current pass. A fresh session needs a new file name.
Use the same path to recover an existing hold.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8889 200 --brake-retest-drill --new-checkpoint target/r13-retest.json
```

1. Open the [TV](http://127.0.0.1:8889/tv) and [cab](http://127.0.0.1:8889/cab).
   Start the drill, restore siding feedback, check contact, recouple, apply and
   release the brakes. Wait for **Brake retest passed**. Leave the
   acknowledgement pending.
2. Stop the simulator with Ctrl+C. Restart with `--checkpoint` in place of
   `--new-checkpoint`. Refresh both views. The TV shows **Recovery required**.
   Both trains keep their positions and route locks. The saved pass is
   invalid. The coupling call stays silent.
3. Wait for **Standstill verified**. Try **Test stale feedback**. The old
   reading cannot clear the hold. Choose **Restore siding feedback** to confirm
   the wagon still occupies the siding.
4. Choose **Retry brake test**, **Apply brakes** and **Release brakes**. The new
   pass alone cannot move 08317. Choose **Acknowledge separation recovery** for
   this attempt. The original withdrawal continues under the goods siding, XO3
   yard and headshunt locks. The simulator removes the checkpoint on
   acknowledgement.
5. Download the completed recording from the cab. Replay includes the restart
   and the rejected readings. A second restart before acknowledgement requires
   fresh proof again.

This checkpoint covers the recoupled hold. Use
[whole-session recovery](protection.md#recover-a-live-maryport-session) for
timetable sessions.

## Run the train-separation drill

Use the packaged display, then start the separation drill.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8805 500 127.0.0.1:12100 --train-separation-drill
```

1. Open the [browser cab](http://127.0.0.1:8805/cab) and
   [TV](http://127.0.0.1:8805/tv). Choose **Start train-separation drill**. The
   shunter sets out the wagon, picks it up, and starts withdrawing it.
2. The coupling fails as the shunter's front enters the headshunt. The simulator
   holds the detached wagon at its last position in the siding and stops the
   shunter. TV shows **Train separated**, the occupied siding and the retained
   route locks.
3. A stale **Clear** report and a conflicting siding request are refused. The
   passenger runs independently and can finish while the separated vehicles stay
   protected.
4. Download the recording. Run `replay <recording.json>` to verify the
   separation, stop, refusals and passenger arrival.

Stock Engine Driver uses standard WiThrottle on port `12100`. For Android over
USB, forward it with `adb reverse tcp:12100 tcp:12100`.

### Hear the separation call

The [separation drill](#run-the-train-separation-drill) and
[recovery drill](#run-the-separation-recovery-drill) show both turns on TV. No
extra flags are needed. For speech,
[build the TV with a local recording](effects.md#generate-elevenlabs-crew-voices)
named `train_separation.mp3` or `train_separation.wav`. Select **Layout sound**
on TV before starting the drill. Without a recording, TV shows
**Captions only**.

Nick identifies shunter 08317 and reports the detached wagon. John North tells
him to stay where he is. To time the speaker highlight, put the start of John's
reply in `train_separation.reply_ms` beside the recording, as a whole number of
milliseconds from the start of the file. Without a usable offset, the highlight
switches at 80% of the recording.

The call requires a confirmed split, a subsequent observation of zero actual and
requested speed in the headshunt, the detached wagon occupying the goods siding
and the original locks on both blocks and XO3. A planned set-out cannot trigger
it. Repeated observations keep the same cue ID. Recoupling clears the call. The
cue comes from the existing replay events and grants no authority to move.

## Run the separation recovery drill

This command uses Maryport R12. For a new R13 session use the
[brake retest after recoupling](#run-the-r13-brake-retest-after-recoupling).

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html \
  127.0.0.1:8809 500 127.0.0.1:12101 --separation-recovery-drill
```

1. Open the [browser cab](http://127.0.0.1:8809/cab) and
   [TV](http://127.0.0.1:8809/tv). Choose **Start separation recovery**. The
   shunter sets out and retrieves the wagon before the simulated separation. TV
   shows **Awaiting recovery** while the passenger runs independently.
2. After verified standstill, choose **Restore siding feedback** to take a fresh
   **Occupied** sample. Choose **Check coupler contact** to verify the two
   coupling points still meet under the retained route.
3. Choose **Recouple wagon**. TV shows **Recoupled** and the withdrawal remains
   held. Choose **Acknowledge separation recovery** to let the shunter resume on
   its original route.
4. Watch the siding clear after the wagon's tail leaves it. Download the
   recording and run `replay <recording.json>` to verify the evidence,
   acknowledgement and route release.

Stock Engine Driver uses standard WiThrottle on port `12101`. For Android over
USB, forward it with `adb reverse tcp:12101 tcp:12101`.
