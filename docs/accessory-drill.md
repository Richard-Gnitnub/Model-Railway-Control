# Virtual accessory node

[Home](../README.md) · [Progress](PROGRESS.md) · [Roadmap](ROADMAP.md)

Use the [Actions package](start.md#run-the-headless-simulation). Run commands
from the installation directory.

- [Run the virtual accessory node](#run-the-virtual-accessory-node)

## Run the virtual accessory node

This local exercise uses a single test site from the
[control drawings and B08 options](accessories/README.md). The Rust controller
owns the locks. Two virtual servos move the blades and arm. Four separate end
contacts report their positions. The
[R13 operating timetable](../src/maryport_schedule.rs) supplies the opening
shunter request from the Up to the goods siding. The drill maps that request
onto P01 and S01, the two test identifiers. It never grants a route on the full
layout. Engine Driver and physical B08 remain separate.

```sh
target/release/model-railway-control serve-maryport target/tv-display/index.html 127.0.0.1:8890 250 --accessory-node-drill
```

Open the [cab](http://127.0.0.1:8890/cab) and [TV](http://127.0.0.1:8890/tv) on
the same computer. This mode uses its embedded display and accepts no additional
options. Connect the TV as a second screen for Full HD or 4K.

1. Select **Request route**. Look for three locks, P01 proved Reverse and then
   S01 proved Clear. Select **Drive 08317**. The controller releases the route
   only after the tail clears and S01 proves Danger.
2. **Reset drill** after completion. Try **Jam point** before requesting the
   route, or **Cut node power** when ready. Verify the difference between
   requested position, last servo position and observed contacts. Try
   **Request conflicting route**.
3. Select **Restore feedback** or **Recover wagon** to simulate repair. After
   fresh contact readings, detector recovery and standstill, select
   **Acknowledge recovery**. If the train still has distance to run, wait for
   fresh Clear proof and select **Drive 08317** again.
4. **Download replay** before resetting. Run
   `target/release/model-railway-control replay maryport-accessory.json` to
   reconstruct the recorded actions, refusals, observations and locks. Reset
   starts a new recording.

| Case | What the [Rust checks](../tests/maryport_accessory_node.rs) and [display checks](../tools/gui-checks/accessory.spec.mjs) exercise |
| --- | --- |
| VA01 | Both servos travel in sequence. The controller rejects movement during travel and protects all three resources. |
| VA02 | Jam either linkage or make both point contacts. Missing or contradictory proof prevents departure. |
| VA03 | Drop Wi-Fi or restart the node. Keep the point in place, reject late messages and require recovery. |
| VA04 | Lose power with the arm at Clear. Show its unverified position and deny authority even with Danger requested. |
| VA05 | Break a contact lead, lose the feeder, freeze the heartbeat or detach a wagon. Hold through detector recovery and tail clearance. |
| VA06 | Reject duplicate exported IDs and altered replay evidence. Check repeatable runs with valid IDs. |

The clock pauses at operator decisions. Each servo takes four ticks, a jam times
out at six and detector recovery takes at least three. The train advances 5% per
tick with a one-tick tail delay. Faults stop simulated travel immediately. These
illustrative timings and injected network events establish no real Wi-Fi,
stopping or electrical limits. No node, DCC station, physical phone interface or
track connection is opened.
