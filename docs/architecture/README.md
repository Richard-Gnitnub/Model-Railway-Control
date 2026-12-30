# Maryport control paths

[Home](../../README.md) · [ADR-001](ADR-001.md) · [Hardware drawings and BOM](../accessories/README.md)

![Maryport control paths from cab and timetable through the Rust controller to the virtual railway, parked bench and proposed accessory nodes](system.svg)

Solid lines show the virtual system. Dashed lines show the parked bench and
proposed expansion. One command station supplies the rails. Local nodes would
drive the 9 g servos and read independent position switches. JMRI is optional.

[Hardware drawings](../accessories/README.md) · [Editable B08 BOM](../accessories/B08-BOM-R02.xlsx)

## One authority per railway

Each active railway has one Rust writer. It owns the route, the locks and the
observations used to permit movement. A driver can hold a throttle lease
without owning a route. Taking over or returning that throttle leaves the
locks in place. British Rail practice is the first operating policy.

### Review a control change

Use [ADR-001](ADR-001.md) even when only the virtual adapter exists.
Trace a real change through callers, state and tests. Show what the caller
must supply, the order and retry rules, and what it can observe on refusal.
Check retained locks independently. A command, its acknowledgement and
observed proof are separate facts.

For a redesign, compare the current and proposed paths using the same
success and failure. Identify the rule that becomes easier to change and
a test that could disprove the benefit. Recommend retaining the existing
design if a move only shifts complexity. Stop for the owner's decision.

Define agreed terms in the relevant topic guide. Test each meaning against
a concrete example and counterexample. Refer conflicting definitions to
the owner. Record accepted architectural trade-offs alongside ADR-001,
preserve earlier decisions and link any successor.

### Virtual operation

```mermaid
flowchart LR
    Book["Scenario or timetable"] --> Control
    Driver["Engine Driver"] -->|WiThrottle| Control
    Cab["Browser or paired phone"] -->|Cab lease| Control
    Speech["Text or reviewed transcript"] --> Validate["Booked move validation"]
    Validate --> Control
    Control["Rust route authority"] -->|Permitted command| Plant["Virtual railway"]
    Plant -->|Observation| Control
    Control --> Journal["Deterministic event log"]
    Journal --> Replay["Replay"]
    Control <-->|Save and recover| Checkpoint["Checkpoint"]
    Control -->|Live state| TV["TV display"]
    Replay --> TV
    Control -->|Verified events and clock| Effects["Sound, lighting and weather"]
    Effects --> TV
```

The [operating session](../operations.md) uses the selected track plan.
The [XO3 drill](../protection.md#prove-both-ends-of-xo3) runs two virtual
turnout nodes on the actual R13 route. Both observations feed the Workington
shunt signal. Only the yard node loses its simulated link. The
[restart drill](../protection.md#restart-with-the-xo3-yard-node-offline)
reloads the verified journal into a new controller. It keeps the route locks,
invalidates both sets of contacts and requires new feedback before cab
acknowledgement.

The [accessory exercise](../accessory-drill.md) takes one R13 booking and
runs a smaller test site. It cannot grant movement on another railway.
[Recovery](../protection.md) reconstructs a session from its journal.
An audio cue never counts as an observation.

## Hardware concept

![EX-CSB1 traction and distributed accessory sites](../accessories/01-architecture.svg)

| Function | Proposed equipment | What the controller needs |
| --- | --- | --- |
| Traction | One EX-CSB1 command station | Native DCC-EX TCP commands and reports. JMRI is an optional future backend. |
| Local accessories | Additional CSB1 boards or motorless ESP32 nodes over Wi-Fi | Unique device IDs, restart identity and current independent observations. |
| Motion | Existing positional 9 g servos if compatible | A pulse target for each drive and a separate motor supply sized from measurements. |
| Position | Two contacts per point or semaphore | One end made and the other released. Missing or contradictory proof inhibits movement. |
| Occupancy | Four BD4N channels, Pico 2 and independent track-power observation | Supervised signals, a changing heartbeat and separate evidence that the tail cleared. |

A high or low input can represent a switch. A servo needs timed pulses.
The controller distinguishes the requested position, actual travel and
observed end contacts. The semaphore can remain physically clear during
a power loss even after the controller has requested Danger.

The [servo drawing and input allocation](../accessories/README.md#one-point-and-one-semaphore)
show the local interface. The [parts comparison](../accessories/B08-BOM-R02.xlsx)
includes open hardware options. No replacement detector or wireless firmware
has been qualified. The separate accessory boards would have no connection
from their track outputs to the rails.

## B08 bench boundary

The [bench adapter](../bench.md) targets a single station and local I²C.
Distributed accessory nodes are a later design option. The first no-stock
case inhibits turnout movement. Physical trials remain parked.

```mermaid
flowchart TB
    Operator["On-site operator"] -->|Intent and confirmation| Authority
    Authority["Rust route authority"] -->|Permitted request| Adapter
    Adapter["Native DCC-EX TCP adapter"] --> Station["EX-CSB1"]
    Station -->|Reports| Adapter
    Adapter -->|Mapped observations| Authority
    Supply["DC supply"] --> Cutout["Independent physical cut-out"]
    Operator -->|Direct action| Cutout
    Cutout --> Station
    Station -->|Track A| Detector["BD4N · four sections"]
    Detector --> Track["One isolated district"]
    Detector -->|Detector leads| Monitor["Pico 2"]
    Track -->|Independent waveform monitor| Monitor
    Monitor -->|Supervised inputs| Station
    Points["Point end contacts"] -->|Local inputs| Station
```

See the [bench drawing](../accessories/03-bench.svg) for the detection paths,
[monitor firmware](../../firmware/bd4n-pico2/README.md) for the current logic
and [bench options](../accessories/README.md#bench-options) for the alternatives.
The operator can interrupt traction independently of the computer and Wi-Fi.
An unpowered or silent detector cannot establish a clear section.
