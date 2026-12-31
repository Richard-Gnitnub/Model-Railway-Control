# B08 bench reference

[Home](../README.md) · [Progress](PROGRESS.md) · [Roadmap](ROADMAP.md)

**Parked.** Purchase, power and physical operation require separate owner
approval. See the [hardware proposal](accessories/README.md) before reviewing
the bench.

- [B08 DCC-EX adapter](#b08-dcc-ex-adapter)

## B08 DCC-EX adapter

The Rust `dcc_ex::Adapter` uses the DCC-EX native TCP protocol. `probe-dcc-ex`
opens a read-only session, sends status and sensor queries, and prints received
events with the detector snapshot. Use the monitor with an authorised endpoint.
Supply the monitor configuration as a JSON file or use `-` to read it from
standard input. This example uses a local test server and sample detector IDs.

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

The control API requires a configured TrackManager output, per-cab step limits
and explicit arming. A nonzero step also requires a recent power-on report for
that output. A point command disarms the session and discards that point's
previous end-position samples. Reconcile fresh reports before rearming. The
railway controller owns route locks. The adapter's command set covers movement,
points and stopping. Power remains under physical operator control.

TCP write success means the request bytes were sent. Cab, turnout and power
reports describe command-station state. Block state comes from configured
detector inputs, and a turnout position requires complementary physical
end-sensor inputs. Host receipt age bounds the snapshot. The bench must
establish the detectors' physical freshness and coverage, including the ability
to prove train-tail clearance. Disconnects and malformed frames invalidate
feedback and end the session. The adapter leaves reconnection and recovery to
the caller.

The protocol implementation was checked against the published 5.6.6 production
source and exercised with controlled local TCP transcripts. Select and record
the actual bench firmware and equipment before live qualification.
[DCC-EX native protocol](https://dcc-ex.com/reference/developers/api.html),
[command reference](https://dcc-ex.com/reference/software/command-summary-consolidated.html)
and
[firmware release](https://github.com/DCC-EX/CommandStation-EX/releases/tag/v5.6.6-Prod).

### Supervised bench authority

`bench-dcc-ex <bench.json> --enable-control` requires a JSON configuration
file followed by the explicit `--enable-control` flag. Physical operation
still requires separate owner approval. The command rejects `-` for the
configuration because standard input carries operator intents, one JSON
object per line. It writes one JSON audit record per line to standard output.

Name the intent in the `type` field, for example `{"type":"status"}`. Each
line may contain at most 4,096 bytes including the line ending. Keep standard
input open until `{"type":"quit"}`. An oversized line or end of input triggers
shutdown and can discard queued intents.

The controller supports one held route at a time. It locks the origin,
point zone, destination and turnout before sending a point command. A bad or
stale observation blocks starting. An occupied destination detector triggers a
service stop. The controller keeps the route locked until independent operator
confirmation and detector evidence show the consist stopped and contained. The
movement deadline remains active while awaiting that confirmation. A fault
withdraws authority and retains the hold. After a receive failure while moving
or stopping, the writer attempts one emergency stop before dropping the
connection. The audit records the write outcome. A successful write cannot prove
delivery or physical standstill. Both feedback profiles reject incomplete frames
for new authority and release.

The configuration adds `track`, `poll_ms`, `max_run_ms`, `cabs` and `routes` to
the monitor's fields. Each cab has `id`, `address` and `max_step`. Each route
has `id`, ordered `blocks` from origin through the point zone to destination,
`turnout`, `position` and `direction`. Record those bindings against the
approved rig. Set the destination detector so that its actual trigger, braking
distance and train length allow the entire consist to stop within the protected
track.

For supervised BD4N inputs, replace the top-level single-input `blocks` list
with `bd4n`. Its `validity_sensor` proves the feedback monitor and independent
DCC waveform check. Its `heartbeat_sensor` changes level while the monitor is
updating. Each `bd4n.blocks` entry contains `block`, `clear_sensor` and
`occupied_sensor`. Use unique DCC-EX sensor IDs across these inputs and the
turnout end contacts. The paired assertions use normal DCC-EX sensor reports.
Exactly one assertion must be active for a block to be known.

The writer requests one `<s><#>` status exchange at a time. It accepts a
complete set of mapped inputs between the status banner and the slot-count
reply. A changing heartbeat must be observed in complete, timely exchanges. The
station reports cached sensor levels, so qualify the monitor timing, detector
transitions and firmware against the physical rig. Unsolicited changes cannot
qualify new authority or release a lock. A positive destination pulse may
trigger a service stop. Loss of monitor validity immediately withdraws authority
even while the command station reports power on. Bad sensor pairs, incomplete
polls and stale evidence inhibit control. In supervised mode, `feedback_current`
indicates whether the observations are usable for new authority.
[DCC-EX 5.6.6 parser](https://github.com/DCC-EX/CommandStation-EX/blob/v5.6.6-Prod/DCCEXParser.cpp),
[sensor reporting](https://github.com/DCC-EX/CommandStation-EX/blob/v5.6.6-Prod/Sensors.cpp).

The operator uses `reconcile` after checking the bench and stopped stock, then
`reserve` with `locomotive` and `route` after confirming the named train at the
origin. `start` takes the approved native `step`. `status` shows authority and
observations. `stop` requests a service stop, `emergency_stop` sends a station
stop and `release_stopped` confirms physical standstill and containment.
`reconnect` opens a new transport after loss while retaining the writer's holds.
Recovery requires fresh observations, explicit confirmation and a fresh
reservation. Use `quit` for controlled shutdown. A new process starts
unreconciled.

The [Pico 2 BD4N monitor firmware](../firmware/bd4n-pico2/README.md) qualifies
the four analogue feedback inputs, verifies an alternating DCC waveform and
publishes complementary block assertions, validity and a heartbeat. The monitor
runs separately from EX-CommandStation and the Rust route writer. Its offline
tests are part of repository verification.

Use a dedicated command station for the isolated test district. The configured
output selects the power report used to gate starts. Native cab requests address
the decoder, and emergency stop applies to the station. Keep the independent
physical cut-out available in case software or transport fails. Physical
qualification requires the approved equipment, measured limits and explicit
permission to power the bench.
[DCC-EX command scope](https://dcc-ex.com/reference/software/command-summary-consolidated.html#cab-loco-commands)
and
[HSE electrical safety guidance](https://www.hse.gov.uk/electricity/introduction.htm).
