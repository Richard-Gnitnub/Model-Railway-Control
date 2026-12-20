# Maryport R13 · Automatic timetable

[Start the session](../README.md#run-maryport-r13) · [Diagram](maryport-r13-automatic.svg) · [Earlier configurations](r13-archive.md)

Select **Start Automation** in the cab. Both screens show the same MET
reading and timetable. The TV also shows the railway. Hover, focus or
tap a signal for its name, route and indication. The cab replaces the
start button with the emergency stop while trains run.

## Follow the session

The opening Up train is already in the platform. Watch 08317 take the
wagon off Up East through XO3. Its booking allows two minutes for the
shunt. The Up is due at 16:32:00 and waits if the route is still held.
Up and Down departures each repeat every five minutes. Down can start
towards MS48 before it has permission to enter the platform.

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
every three seconds of real time. A platform call requires a minimum
of 15 ticks, or 45 railway seconds. A late arrival can delay the departure.
The board retains the reason for a delayed start.

## Five-minute working

These are scheduled times. The last column gives the end of each
outbound booking at Up East or Down North.

| Passenger | Start approach | Arrive Maryport | Depart Maryport | Reach staging |
| --- | --- | --- | --- | --- |
| Opening Up | Already berthed | — | 16:32:00 | 16:33:03 |
| Down 1 | 16:32:09 | 16:33:54 | 16:34:39 | 16:35:15 |
| Up 1 | 16:35:15 | 16:36:15 | 16:37:00 | 16:38:03 |
| Down 2 | 16:37:09 | 16:38:54 | 16:39:39 | 16:40:15 |
| Up 2 | 16:40:15 | 16:41:15 | 16:42:00 | 16:43:03 |

| 08317 | Start | Finish |
| --- | --- | --- |
| Set out via XO3 | 16:30:00 | 16:32:00 |
| Withdraw to headshunt | 16:32:03 | 16:33:18 |
| Collect wagon | 16:33:33 | 16:36:21 |
| Return with wagon | 16:36:30 | 16:37:45 |

Allow 105 seconds for each Down approach, including braking under
caution. The 36-second Down exit precedes a 60-second Up approach.
Up exits have 63 seconds. If the train arrives early it waits for the
booked departure. A late train must still complete its minimum dwell.
The nine seconds between booked pickup and return allow for brake proof.
The virtual wagon applies its brakes at 16:36:27 and releases them at
16:36:30. An earlier pass could expire before departure. Late coupling
still requires two separate observations before the set can move.
A due time alone can never authorise movement.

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
| Down to platform | Green for the complete route | MS48 yellow, feather dark | Platform marker 135 mm before MS47 |
| Down with station blocked | Yellow only for the separate approach | MS48 at Stop until extension | 135 mm before MS48 if the conflict persists |
| Up to platform | Green only for the complete route | MS14 yellow, feather lit | Platform marker 135 mm before MS31 |

The two homes read to separately booked starters. Every platform call
therefore meets a yellow home. The booked stop and minimum dwell still
apply. A separate freight regression exercises MS48 with its feather lit
for Down Through and MS14 with its feather dark for Up Through. The MS14
selection is inferred. The 13-movement timetable keeps both through roads
empty.

The Down approach locks Down North, the 882 mm lift-out road and all
4,763 mm of Down East. The train can stop 3,065 mm into Down East,
leaving 1,891 mm between its rear and the deck. The locked section extends
1,563 mm beyond MS48 to XO1. The dispatcher retries the station route.
A successful extension retains every approach lock and the train's
position, speed and direction. A refusal leaves the stopping limit in
force. No lift-out exit signals are fitted.

On the Up side only 508 mm separates the deck and MS14. A 1,174 mm set
would leave 666 mm on the deck even with its leading end at the post.
The Up entry stays red until the complete platform route is proved.
Its yellow lamp remains unused in this plan.

## Stopping trial and scale speed

The 1,174 mm trains stop at the ends of the 1,250 mm platform berth.
The two square platform markers are separate from MS31 and MS47. Both
posts stand 135 mm into the adjoining 525 mm of plain line. Each starter
returns to red as the front passes the post. Up East stages 135 mm short
of the lift-out entry. Down North has just 128 mm spare. The 100 mm
setback keeps 28 mm clear behind the train. These margins assume the
leading end of the set, in the direction of travel.

At 4 mm to the foot, 135 mm represents 10.29 m. Each tick covers three
seconds on the railway clock. Divide measured mm per tick by 17.6 for
scale mph. The README uses `3000` for one tick per three wall
seconds. The faster `550` preview keeps the same MET
and movement journal. Do not use preview time to set physical speeds.

| Working | Limit (mm/tick) | Model mm/s at 1× | Scale mph | Stopping allowance (mm) |
| --- | ---: | ---: | ---: | ---: |
| Passenger into station | 300 | 100 | 17.05 | 810 |
| Up to staging | 360 | 120 | 20.45 | 1,125 |
| Down to staging (distance limited) | 312 | 104 | 17.73 | 870 |
| Opening shunt | 180 | 60 | 10.23 | 450 |
| To headshunt | 160 | 53.33 | 9.09 | 370 |
| Restricted pickup | 60 | 20 | 3.41 | 75 |

Both starters permit up to 360 mm per tick. On the 1,770 mm run to Down
North the first five steps cover 900 mm. Only 870 mm remain for braking,
so the train peaks at 312 mm per tick.

Passenger speed rises by at most 60 and falls by at most 69 mm per tick
squared in normal service. At scale that is 0.51 and 0.58 m/s². Shunting
uses 35 and 45 respectively. The allowance includes a tick at the stated
speed followed by progressively slower steps to rest. The gap from the
stop marker to the post is additional. An extended authority can interrupt
braking but cannot cancel the platform stop. Loss of proof and emergency
stop retain priority. These trial values need separate physical qualification.

## Observing XO3

The replay includes `xo3_observation` for a continuous, proved opening
shunt followed by the Up grant. It records first occupation of the lead,
Up East clearance, front and rear crossing of the siding joint, points,
booked time and actual authority. The potential saving is an upper bound
in ticks assuming immediate clearance and point proof. It cannot establish
fouling clearance. Both point locks and all three block locks stay with
the goods train until its contained stop. No sectional release is enabled.

On a punctual opening, `shunt_stop_tick` records the stop separately
from the Up booking and grant. No saving is attributed to XO3. The
position at booking is sampled before the grant changes 34B to Normal.
An interrupted shunt can leave the observation unavailable.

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
in the corresponding browser artifact. New automatic journals identify the
`five_minute` edition. Older recordings retain their original bookings.
Replay reconstructs those bookings and checks the full recorded state.
The same run retains `r13-pr72.json` for the earlier opening conflict,
with the same routes, speeds, margins and signals. It also retains
`r13-phase-5.json` for the original two-aspect working and
`r13-study-d.json` for the previous 120 mm/tick² braking and 200 mm MS48
margin, plus `r13-braking-only.json` for the Study D braking control
with the original full-route bookings. The latter is a test control
with a replayable handover journal. It is unavailable as a live mode.

The automatic session supersedes the earlier reversible bookings for
normal operation. Their flags, journals and fixtures remain available.
[Manual goods trials](r13-archive.md#drive-the-r13-goods-job),
[Engine Driver](operations.md#rehearse-moving-takeover-with-engine-driver)
and [fault drills](protection.md) have their own launches. A future
[manual takeover proposal](ROADMAP.md#manual-takeover-proposal) is deferred.
