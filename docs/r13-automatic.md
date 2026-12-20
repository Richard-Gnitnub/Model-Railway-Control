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

## Study D signalling

The automatic session keeps the platform starters MS31 and MS47 red/green.
The homes MS14 and MS48, through starters MS18 and MS45 and both lift-out
entries have red, yellow and green lamps. These are model choices. The
period diagram does not establish every colour combination.

A single yellow permits movement under the proved route. Prepare to stop
at the next signal. The controller proves the route, train, points and
current clear feedback before displaying a proceed indication. A yellow
does not release another train’s locks. The right-hand junction indicator
(position 4 or “feather”) lights only for its selected route.

| Approach | At the entry | At the home | Stopping point |
| --- | --- | --- | --- |
| Down to platform | Green for the complete route | MS48 yellow, feather dark | MS47 at Stop |
| Down with station blocked | Yellow only for the separate approach | MS48 at Stop until extension | 200 mm before MS48 if the conflict persists |
| Up to platform | Green only for the complete route | MS14 yellow, feather lit | MS31 at Stop |

The two homes read to separately booked starters. Every platform call
therefore meets a yellow home. The booked stop and minimum dwell still
apply. A separate freight regression exercises MS48 with its feather lit
for Down Through and MS14 with its feather dark for Up Through. The MS14
selection is inferred. The 13-movement timetable keeps both through roads
empty.

The Down approach locks Down North, the 882 mm lift-out road and all
4,763 mm of Down East. The train can stop 3,000 mm into Down East,
leaving 1,826 mm between its rear and the deck. The locked section extends
1,563 mm beyond MS48 to XO1. The dispatcher retries the station route.
A successful extension retains every approach lock and the train's
position, speed and direction. A refusal leaves the stopping limit in
force. No lift-out exit signals are fitted.

On the Up side only 508 mm separates the deck and MS14. A 1,174 mm set
would leave 666 mm on the deck even with its leading end at the post.
The Up entry stays red until the complete platform route is proved.
Its yellow lamp remains unused in this plan.

Passenger stops use a service braking rate of 120 mm per tick squared.
From 300 mm per tick the stopping allowance is 540 mm including the first
tick. From 360 it is 720 mm. The controller reduces speed to fit the
remaining distance and verifies standstill before releasing the route.
The two staging stops and signal positions use virtual track coordinates.
Physical stopping margins and overlaps require separate qualification.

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
in the corresponding browser artifact. The same run retains
`r13-phase-5.json` for the original two-aspect working and
`r13-braking-only.json` for an isolated comparison with the same service
braking and original full-route bookings. The latter is a test control
with a replayable handover journal. It is unavailable as a live mode.

The automatic session supersedes the earlier reversible bookings for
normal operation. Their flags, journals and fixtures remain available.
[Manual goods trials](r13-archive.md#drive-the-r13-goods-job),
[Engine Driver](operations.md#rehearse-moving-takeover-with-engine-driver)
and [fault drills](protection.md) have their own launches. A future
[manual takeover proposal](ROADMAP.md#manual-takeover-proposal) is deferred.
