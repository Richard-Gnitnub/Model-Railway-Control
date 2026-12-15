# Maryport accessory control and B08 options

[Home](../../README.md) · [Control paths](../architecture/README.md) · [Virtual drill](../accessory-drill.md)

[Control drawings and parts review](Maryport-Control-and-B08-R02.pdf) · [Editable bill of materials](B08-BOM-R02.xlsx)

These drawings document the design proposed on 15 December 2026. The bench stays parked. The prices are planning figures. Hardware selection, wiring, purchasing and powering require separate review.

## One command authority

![Rust, command station and two possible accessory sites](01-architecture.svg)

[ADR-001](../architecture/ADR-001.md) gives the Rust controller sole authority to reserve routes and reconcile commands with observations. The cab, timetable and dialogue can request a move. An accessory node executes a target and returns evidence. A radio line, command echo or shared turnout state cannot grant movement.

The [current bench adapter](../bench.md#b08-dcc-ex-adapter) targets [DCC-EX 5.6.6](https://github.com/DCC-EX/CommandStation-EX/releases/tag/v5.6.6-Prod). It uses one station and local I²C. The distributed diagram shows a possible expansion. [Development firmware](https://github.com/DCC-EX/CommandStation-EX/blob/f5106c5aa350ccea3c4a3bba11616d7519c69f73/Release_Notes/Nodes/nodes.md) describes [multicast between nodes](https://github.com/DCC-EX/CommandStation-EX/blob/f5106c5aa350ccea3c4a3bba11616d7519c69f73/Release_Notes/Nodes/implementation-notes.md). [Remote sensor sharing](https://github.com/DCC-EX/CommandStation-EX/blob/f5106c5aa350ccea3c4a3bba11616d7519c69f73/Release_Notes/Nodes/nodes_cookbook_sensors.md) is evolving. Check the exact station and node builds for reboot behaviour, unique exported identifiers and end-to-end freshness. Keep a separate observation path if they cannot provide independent proof.

Compare an extra CSB1 with a motorless [open ESP32 board](https://www.olimex.com/Products/IoT/ESP32/ESP32-DevKit-Lipo/open-source-hardware) per site. Keep accessory track outputs isolated. A booster needs [wired RailSync](https://dcc-ex.com/ex-commandstation/rtr-booster.html) and a separately protected district. Never parallel independent DCC outputs.

## One point and one semaphore

![Two positional servo drives and four independent contacts](02-accessories.svg)

Each 9 g servo needs [timed pulses](https://www.pololu.com/blog/17/servo-control-interface-in-detail) and a suitable motor supply. Confirm the model, logic level, travel and stall current. Separate the [PCA9685 logic and motor supplies](https://learn.adafruit.com/16-channel-pwm-servo-driver/pinouts). A compatible motorless node can use [ServoESP](https://github.com/DCC-EX/CommandStation-EX/blob/f5106c5aa350ccea3c4a3bba11616d7519c69f73/Release_Notes/Nodes/README_IO_ServoESP.md) after qualifying its startup behaviour. Prevent unintended movement on reset. Sense the actual blades and arm. An unpowered arm may still show Clear.

| Input budget | Proposed MCP23017 allocation |
| --- | --- |
| Four pairs of Clear and Occupied assertions | GPA0/1, GPA2/3, GPA4/5 and GPB0/1 |
| Validity and changing heartbeat | GPA6 and GPB2 |
| Point Normal and Reverse | GPB3 and GPB4 |
| Optional semaphore Danger and Clear | GPB5 and GPB6 |

[Microchip excludes GPA7 and GPB7 from input service](https://support.microchip.com/s/article/GPA7---GPB7-Cannot-Be-Used-as-Inputs-In-MCP23017). This leaves 14 inputs. Check contact load and input margins against the selected switches and pull-ups. The two signal inputs belong to a later trial.

## Bench options

![Four sections, physical cut-out and alternative detector interfaces](03-bench.svg)

Preserve one isolated district, independent cut-out, waveform proof, supervised detector leads and tail checks. The first no-stock case uses the [BD4N monitor](../../firmware/bd4n-pico2/README.md) and inhibits turnout movement. The [ATOM](https://docs.iascaled.com/ATOM%20Block%20Detector/manual/) and [open two-channel detector](https://github.com/bazauto/block-detection) need a different receiver, new firmware and revised qualification.

The ATOM has complementary open-collector outputs. Its internal pull-ups go to detector supply voltage. Qualify a 3.3 V interface separately. An inactive broken lead can remain hidden until the next transition. Loss of track power can look like no current. Include the 0.4 s detection and 2.5 s release delays in the protection budget. A current detector can miss detached unpowered stock. Require independent clearance evidence.

The original UK estimate includes delivery and excludes track, mounting, wiring, instruments and stock. Servo reuse depends on compatibility. The open alternative keeps retained UK goods and US detector prices separate until the receiver, shipping and import costs are known.
