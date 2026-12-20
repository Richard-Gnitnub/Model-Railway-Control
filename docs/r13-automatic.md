# Maryport R13 · Automatic timetable

[Start the session](../README.md#run-maryport-r13) · [Diagram](maryport-r13-automatic.svg) · [Earlier configurations](r13-archive.md)

Select **Start Automation** in the cab. Both screens show the same MET
reading and timetable. The TV also shows the railway. Hover, focus or
tap a signal for its name, route and indication. The cab replaces the
start button with the emergency stop while trains run.

## Follow the session

The opening Up train is already in the platform. Watch 08317 take the
wagon off Up East through XO3. The first Up departure must wait for that
route to clear. The Down train can enter the station only when the
platform and its approach are available.

| Working | Arrival road | Stop | Departure road |
| --- | --- | --- | --- |
| Up towards Workington | Up lift-out from East, MS14, XO2, T2 | Platform, facing Workington | MS31, T1, XO1, Up East |
| Down towards Carlisle | Down lift-out from North, MS48, T1 | Platform, facing Carlisle | MS47, T2, Down North |

There are two separate passenger sets. Each makes two complete station
calls in addition to the opening Up departure. Up East and Down North are
the staging limits on the continuous model. The same set returns from
its staging block in its original direction. Neither train changes ends.
At the close both sets are clear of the platform. Up Through and Down
Through are reserved for freight. This session books no through freight,
so MS18 and MS45 stay at Stop.

The board combines each arrival and onward departure in a single row.
Five passenger rows and four goods rows represent 13 movements. Scheduled
times stay fixed. Actual times come from route dispatch and confirmed
stops. A denied route leaves the train waiting. The dispatcher retries on
subsequent ticks, checks the preceding movement and holds the train for
the full dwell after actual arrival. Independent work can continue.

This is a model timetable. The clock starts at 16:30. One tick represents
three railway seconds. The cab command in the README advances one tick
every 550 milliseconds of real time. A platform call requires a minimum
of 15 ticks, or 45 railway seconds. A late arrival can delay the departure.
The board retains the reason for a delayed start.

## Goods and signal protection

1. Disc 35 at 34B protects the propelling move from Up East into the goods siding.
2. Uncouple at rest and withdraw under disc 36 at 34A into the headshunt.
3. Return under separate restricted authority at no more than 60 mm per tick.
   Stop at the parked wagon before coupling.
4. Prove brake application and release on separate ticks before drawing the
   wagon back under disc 36. Complete with the whole consist clear of the siding.

The shunter can legitimately reverse. Disc 32 at 34B and disc 33 at 34A
remain at Stop. Both lift-out roads have entry protection only. MS48
stands 3,200 mm along Down East. A passed signal returns to Stop behind
the leading vehicle. The train retains its authority until clear.
The [cab study](maryport-cab-view-c.svg) records the historical filming
train. Its displayed aspects describe that journey.

## Emergency stop and replay

An emergency stop cuts traction on all three trains and retains locks.
The cab requires verified standstill and the current stop identifier
before reset. A stale reset cannot release a newer hold. A lost connection
makes the last received times stale. Reconnect to obtain fresh state.

After completion, save the replay in the cab or start a new session.
The [movement tests](../tests/maryport_automatic.rs) compare the occupied
blocks, facing, route locks, post passages and dwell against the working
plan and replay the event stream. Actions retains the journal in
`regression-<sha>/r13-running-session.json` and the browser timetable and captures
in the corresponding browser artifact.

The automatic session supersedes the earlier reversible bookings for
normal operation. Their flags, journals and fixtures remain available.
[Manual goods trials](r13-archive.md#drive-the-r13-goods-job),
[Engine Driver](operations.md#rehearse-moving-takeover-with-engine-driver)
and [fault drills](protection.md) have their own launches. A future
[manual takeover proposal](ROADMAP.md#manual-takeover-proposal) is deferred.
