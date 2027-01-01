# Verification and rehearsal

[Home](../README.md) · [Progress](PROGRESS.md) · [Roadmap](ROADMAP.md)

- [Verify](#verify)
- [Mandatory coverage](#mandatory-coverage)
- [Coverage badges](#coverage-badges)
- [Rehearse the reference sequences](#rehearse-the-reference-sequences)

## Verify

All formal builds, checks, tests and qualification run in
[GitHub Actions](../.github/workflows/bootstrap.yml). The protected
**Bootstrap checks** job requires all applicable jobs to pass. Each run records
the triggering revision, tested commit and tree. A pull request tests GitHub's
merge candidate.

| Profile | Trigger | Required evidence |
| --- | --- | --- |
| Routine | Pull request, push to main and extended runs | [Committed checkout checks](../scripts/verify.sh), documentation links, Cargo formatting, check, Clippy, documentation and tests, 60 generated conflict cases, C monitor logic, RustSec and npm audits, locked release build, Chromium on that package and [mandatory Rust coverage](#mandatory-coverage) |
| Extended | Weekly, manual workflow dispatch, or PR changing workflows, scripts, qualification tests or the benchmark harness | Routine checks plus 10,000 conflicts, eight simulated hours and all six fleet sizes |
| Physical | Parked pending approval | Separate qualified self-hosted runner and rig. Public workflows have no connection to the layout. |

The workflow retains reports for 30 days and the simulator package for seven.
Download evidence from the run summary. The Rust report rejects missing or empty
targets, unexpected deferrals and filtered tests. The browser report rejects
empty or skipped cases. [Review and evidence map](control-review.md)

### Development checks

Before opening a PR, push a development branch. [Development checks](../.github/workflows/development.yml)
runs preflight, then the B02 route locking and replay tests on that commit.
For another integration suite select **Development checks** in Actions,
choose **Run workflow**, select the branch and enter the tracked Rust test
target without its directory or extension. Run these commands through Actions
only. The entry point has three profiles.

| Profile | Command | Evidence |
| --- | --- | --- |
| Quick | `./scripts/verify.sh quick` | Committed inputs, licence, whitespace, documentation, guidance, backlog, drawings, reporting and coverage policy tests, Rust formatting |
| Focused | `./scripts/verify.sh focused b02_cli` | One complete Rust integration target. Unknown, empty, skipped or filtered targets fail |
| Full offline | `./scripts/verify.sh` or `./scripts/verify.sh full` | Existing offline build and regression. Repository verification also checks the reports, dependencies, coverage and browser package |

Preflight also checks the job graph and challenges the protected gate with
failed, missing, cancelled and skipped results. In repository verification,
preflight must pass before regression, dependency audit and instrumented
coverage start in parallel. The browser job waits for the packaged build.
The evidence upload must finish before **Bootstrap checks** can pass. A successful
development run cannot replace verification of the PR merge candidate.
Newer commits supersede older PR runs. Keep the failed and corrected run
links in the review. Hardware stays on its separately approved path.

### Read pipeline evidence

Open **Record pipeline evidence** in the Actions summary. Download
`pipeline-<commit>-<attempt>` for the same JSON evidence for 30 days.
Use its job links for individual tests, tool versions, reports and exclusions.
For simulator downloads check the [delivery record](start.md#run-the-headless-simulation)
separately. A recorded build hash alone cannot establish delivery.

Actions uploads the report before checking its `complete` flag. Missing,
duplicate, unsuccessful or untimed required results, a wrong run or source,
a missing attempt or missing package identity in repository verification
block **Bootstrap checks** and delivery. A cancelled workflow may end before
upload. Use the original Actions record and leave unavailable measurements
unknown.

Preflight time runs from the first runner start through preflight. The
development report also names the focused target and measures its step.
Elapsed time spans verification jobs executed in the current attempt.
Runner time adds their durations, including parallel work. Both exclude
initial queueing, skipped jobs, reporting and subsequent finalisation.
On partial retries, GitHub can copy a job with its original times under
a new ID. Rows marked **carried** retain that result without adding time,
meeting targets or counting another failure. Prior failures remain visible,
including failed uploads and Bootstrap checks. Each further execution of
the same job that fails or times out counts as a repeat. Check the linked
step to distinguish installation, check and evidence failures.

A RustSec database fetch or load error is a setup failure. An advisory
finding is a check failure. Both block verification. When upgrading
`cargo-audit`, check its database diagnostics against the
[pipeline tests](../scripts/test_pipeline.py). On retry, failures reading
Actions jobs, generating the report, uploading it or checking completeness
appear as evidence failures.

Compare matching profiles and triggers. First feedback measures time from
the first runner start to the first completed verification job. That was
the dependency audit on both baselines. Preflight now finishes first.

| Baseline | First result | Elapsed through browser completion | Runner time | Repeat failures |
| --- | --- | --- | --- | --- |
| [Routine main push](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/52787457621) | [22 s](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/52787457621/job/163391738291) | 1,026 s | 1,877 s | 0 |
| [Extended PR](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/52783641430) | [21 s](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/52783641430/job/163378919572) | 1,177 s | 1,849 s | 0 |

Compare repeat failures across attempts and durations only for complete
first attempts. A cancelled preflight or failed setup cannot meet the
feedback target. Compare the one-minute preflight, three-minute focused
and ten-minute routine goals with observed results. Keep slower runs
visible and preserve all mandatory checks.

### Mandatory coverage

**Bootstrap checks** requires **Instrumented Rust coverage** on every run.
A missing, skipped or failed coverage job blocks the merge. GitHub Actions
measures the candidate and a separate export of the base using the same pinned
nightly, LLVM tools and locked dependencies. The release uses stable Rust.

- A pull request compares the proposed merge with its first parent. GitHub's
  reported base must match that parent.
- A push to main compares with the previous main commit. Scheduled and manual
  runs on main use its first parent. A manual branch run uses the common
  ancestor with main.
- The [policy](../scripts/coverage_policy.py) compares exact counts before
  rounding. It rejects a decrease in repository line or branch coverage.
  Each critical file must also preserve both measures.

| Scope | Required branch coverage | Files |
| --- | --- | --- |
| Interlocking | 95% per file and across the group | [Passing loop](../src/passing_loop.rs), [route signals](../src/handover/route_signals.rs), [XO3](../src/handover/xo3.rs), [route locks](../src/route_locking.rs), [running signals](../src/handover/running.rs), [approach locks and braking](../src/shunting/approach.rs) |
| Recovery | 95% per file and across the group | [Recovery checks](../src/handover/session_recovery.rs), [live session](../src/maryport_live/session_recovery.rs), [checkpoints](../src/maryport_checkpoint.rs) |

Both Study D modules require measured lines and at least 95% branch
coverage from their first pull request. A dash in the base column means
no earlier measurement exists. For these modules the policy permits that
only when the file is also absent from the archived base tree. The original
interlocking group and the expanded group must each preserve the original
branch percentage. Once a module exists, missing base measurements or a
decrease in either its line or branch coverage blocks the change.

The lock map has no instrumented decisions today. Its line coverage still
has to hold. Its first measured branch will be subject to the same 95% rule.
Six shared modules cover handover, shunting, live operation, both brake-test
layers and the virtual accessory node. Their existing whole-file branch
percentages cannot decrease. New or modified conditions in each file must
reach 95% across the affected outcomes. The check counts a condition once
per source location, including when several binaries exercise it. These
files appear separately from the two critical groups in the report.

The workflow records exact revisions, trees, raw counts, test logs and branch
locations in the coverage artifact. Use the step summary to find the file
that failed. Compare its missed outcomes in `coverage-detail.json` with the
requirement and exercise the missing condition. Keep any failure evidence.
Neither a rounded figure nor a PR description can waive the gate.

### Reproduce a failure

Pin the revision and symptom. Reproduce in Actions using synthetic inputs
for private traces. Reduce one input at a time until you can show the first
divergence. For intermittent faults, report the conditions and failure rate.
For performance changes, compare the same workload and runner class.
If the evidence cannot distinguish causes, name the missing observation.

For each behaviour change, derive the expected public result independently
from the requirement or a worked example. Check the state a refusal must
preserve, such as existing route locks. Where observations interact, vary
them independently and together. A disputed prerequisite affects every
dependent ticket even if other tickets remain verifiable.

1. Show the intended assertion failing in Actions before the fix. A build
   error, missing fixture or skipped test leaves the case unproven.
2. Make the smallest correction. Show the same assertion passing unchanged.
   Keep both run links and tested revisions.
3. Keep the reproducer as a regression. Remove temporary probes, repeat the
   original and reduced cases, and record any remaining gaps with the replay.

### Regression records

Changes under `src/` or `tools/tv-display/` require a new entry in the
[behaviour register](../scripts/behaviours.json). For each feature or confirmed
defect, record a distinct acceptance case, rejection case and a relevant Rust
replay. A replay can also serve as one of the two cases. At least one of the
two cases must be new. Keep the reproducer for each defect permanently.

The gate checks executed Rust test IDs against the base. The browser job
checks the [required browser IDs](../scripts/required-browser-tests.txt)
against executed cases. Removing a case, renaming it without retaining the
original ID or changing a previous record fails the check. The browser job
requires both 1920 × 1080 and 3840 × 2160 captures of the offline hold,
restart, jam, conflicting contacts, proof loss after Proceed and the
[restart during braking](protection.md#restart-while-braking-for-xo3).
Reviewers check that the assertions
exercise the stated behaviour, including the failed condition and its repair.

### Cab, command and recovery failures

The [command tests](../tests/maryport_operating_session_cli/commands.rs)
start the real executable. A missing display, a busy port or incompatible
options must cause a diagnostic and a failed exit before a cab address is
announced. The [checkpoint test](../tests/maryport_operating_session_cli.rs)
takes the journal directory offline after a successful route grant. The
server must close without acknowledging the next command. Restoring the
directory and reopening the saved session must preserve the locks and
occupancy under a new recovery hold.

For [checkpoint freshness](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/170),
retain a valid journal before the wagon parks. Record the later occupancy,
wagon position and locks from the cab independently of the saved file.
Substitute only the earlier journal. Startup must fail without altering the
evidence or announcing a service. Restore the current journal at the same
path and compare it with the cab observations under a fresh recovery hold.
Challenge missing or mismatched evidence, including an interrupted write.
Process interruption cannot establish behaviour after physical power loss.

The [WiThrottle tests](../src/withrottle/tests/gateway.rs) use loopback
sockets and advance the railway clock explicitly. They check the replies
on the wire and the resulting ownership, speed requests and route locks.
The [siding tests](../src/maryport_live/tests/siding.rs) replay the false
clear and restart drills. Even after feedback recovers, the parked wagon
still prevents entry. All of these checks use the simulator.

### Automatic R13 evidence

The [R13 movement tests](../tests/maryport_automatic.rs) observe both passenger
sets and the freight train on each step. They check direction, through-road
occupancy, dwell, locks, signal replacement, replay and emergency recovery.
Actions requires separate journals for the earlier eight-movement exercise
and the current 13 movements in the regression artifact. Compare
`r13-pr72.json` with `r13-running-session.json` for the two operating
sessions on identical infrastructure. The former reproduces the opening
conflict. The latter uses five-minute bookings. Compare scheduled starts,
actual grants, platform arrivals, dwell and completion separately.
[Delay regressions](../tests/maryport_five_minute.rs) challenge the same
routes after an interrupted shunt and an interrupted Down departure.

The [drawing checks](../scripts/test_automatic_drawing.py) pin the README
launch, platform routes and entry signals to the reviewed R13 geometry.
They reject displaced posts, a swapped disc, a stale timetable, incorrect
aspect counts and missing, reversed or misassigned junction indicators.
The [browser tests](../tools/gui-checks/r13-automatic.spec.mjs) run the
same timetable from the cab and compare the displayed times with the live
controller. The `r13-review-<sha>` artifact contains the plan, screenshots
and completed timetable. The comparison view uses the retained platform
loop mode from the same build.

### Running time trials at XO3 and T2

The [running time tests](../src/maryport_live/automatic/tests/running_times.rs)
exercise 86 complete runs of the five-minute timetable. After a route grant the test
can request a lower speed through the existing automatic controller.
The shunt starts from Up East. Each Down exit starts under MS47.
The test leaves the clock, bookings, speed limits, acceleration, brakes,
detectors, dwell and lock release rules unchanged.

| Movement | Requested speeds in mm per three-second tick |
| --- | --- |
| Set out over XO3 | 180, 174, 168, 162, 144, 140, 137, 126, 108 |
| Down exit over T2 | 360, 240, 200, 168, 144, 132, 120, 90 |

The 72 combinations include the unchanged control. Another 14 trials
slow only one of the two Down exits at a time. These are selected
sensitivity tests. Their frequency says nothing about how often a
physical train will run late. The normal Down exit peaks at 312 even
when the requested speed is 360.

The independent timing check sums the distance available on each
moving tick, bounded by acceleration from rest, requested speed and
braking to rest. It includes the final standstill sample. Compare the
6,065 mm shunt with its 40 ticks and the 1,770 mm Down exit with its
12 ticks. A late departure can consume the next working's allowance.
Check both cycles and the final berth separately.

Actions writes `r13-running-times.json` in the regression artifact.
Each entry includes the demands, XO3 observation, two MS48 and T2
measurements and all 13 booked and actual movements. Times are ticks
from 16:30. Each handover replays its speed events. A normal operating
replay rejects injected speed changes. These test cases add no cab
commands or live settings. Sectional release stays disabled.

### Detector response trials at XO3 and T2

The [detector tests](../src/maryport_live/automatic/tests/detector_latency.rs)
run 100 five-minute sessions. Keep the PR #74 control demands of 180 and
360 mm per tick. Check the moving train, position, speed and demand at
every moving tick against the control. A following service can still
brake for a red signal.

Start a timer when the rear clears each previously occupied section.
Only the clear indication is delayed. Times use railway milliseconds
from the sampled transition. A response due exactly on a three-second
tick is available for that tick. The controller can first release on
the later of the contained stop and the first tick with clear proof.

| Passage | Clear tick in control | Stopped | Following Up booked | Response with no Up delay |
| --- | ---: | ---: | ---: | ---: |
| 08317 clears `xo3-lead` | 25 | 39 | 40 | 45 s |
| First Down clears `down-t2-xo2` | 103 | 104 | 105 | 6 s |
| Second Down clears `down-t2-xo2` | 203 | 204 | 205 | 6 s |

With proof due by standstill the run must match the unchanged journal.
For later proof the test marks the detector unknown at the last moving
sample, once the demand is already zero. It supplies fresh feedback and
acknowledges it just before the first eligible tick. This uses the
existing detector hold as a simulation of unavailable proof. No extra
operator reaction time is assumed. Live recovery still requires
acknowledgement. Every route lock remains in force. A detector hold at
XO3 suppresses the sectional release estimate. No estimate controls a
movement.

The matrix crosses nine XO3 delays with nine T2 delays repeated on both
exits. Sixteen runs isolate individual exits. Three use different delays
on all three passages. Millisecond cases either side of a boundary test
event ordering. The long delays are stress cases. These are neither
physical sensor measurements nor a pass rate for equipment.

In the regression artifact, `r13-detector-latency.json` records the
response in milliseconds, rear clearance, proof due, physical standstill,
unlock and the complete timetable in ticks from 16:30. Arrival in that
timetable records confirmed completion. Compare the unlock with the
equivalent longer journey in `r13-running-times.json`. A late start can
consume the next train's allowance.

### Combined running time and detector trials

The [combined tests](../src/maryport_live/automatic/tests/detector_latency/combined.rs)
pair the 86 speed settings from the running time study with 12 response
profiles from the detector study. Each of the 1,032 sessions runs the
same 13 movements. The first speed setting and the first response
profile serve as controls.

| Feedback case | XO3 lead (ms) | First T2 (ms) | Second T2 (ms) |
| --- | ---: | ---: | ---: |
| Immediate | 0 | 0 | 0 |
| Short, unequal | 100 | 500 | 1,000 |
| Normal stop boundary | 42,000 | 3,000 | 3,000 |
| Just beyond normal stop | 42,001 | 3,001 | 3,001 |
| Normal Up booking | 45,000 | 6,000 | 6,000 |
| Just beyond normal booking | 45,001 | 6,001 | 6,001 |
| Repeated delay | 48,001 | 9,001 | 9,001 |
| Longest selected responses | 66,001 | 15,001 | 15,001 |
| First T2 only | 0 | 12,001 | 0 |
| Second T2 only | 0 | 0 | 12,001 |
| Longer first response at T2 | 45,001 | 9,001 | 3,001 |
| Longer second response at T2 | 48,001 | 6,001 | 12,001 |

The response clock starts again at each observed rear clearance.
Independently, the test sums the distance travelled in the matching
speed-only run. The rear must travel beyond 4,045 mm at XO3. The Down
head must travel beyond 1,742 mm to clear the T2 section with its full
1,174 mm train. The time left until standstill varies with speed.
Only proof still outstanding after that interval adds a hold.
For example, 08317 at 174 mm per tick clears the lead at tick 26 and
stops at tick 40. Feedback at 42 seconds is just in time. Another
millisecond costs the opening Up one three-second tick.

Each trial checks the moving samples against its speed-only run, the
full route locks, signal aspects, dwell, freight brake proof and final
berth. The second T2 timer follows its own route grant even if the
first service ran late. Sectional release remains observation only.

In the regression artifact, compare `r13-combined-delays.json` with
`r13-running-times.json` by `shunt` and `exits`, and with
`r13-detector-latency.json` by the three `response_ms` values.
Use `unlock` minus `standstill` to isolate waiting for proof.
All ticks are three railway seconds from 16:30. The selected cases
describe sensitivity to timing. They do not estimate hardware response
or how frequently disruption occurs.

### Stopping accuracy at T2

The [stopping trials](../src/maryport_live/automatic/tests/stopping_accuracy.rs)
vary one Down departure at a time. The first leaves B2 at tick 93 and the
second at 193. The five-minute timetable runs to its normal end at tick
260. Each departure gets 141 trials, from 40 mm short to 100 mm long in
1 mm steps. These are deliberate errors, with no assumed distribution or
claim about a physical locomotive.

After MS47 clears, the test shifts only the service braking target. The
train runs under the existing acceleration and braking limits. The booked
berth stays at 1,770 mm from B2. Moving that berth would also change the
initial staging position and the condition for releasing the route.
Bookings, detector response, speed demands and all protection rules stay
unchanged. The longest trial ends at C3. No trial enters the deck beyond it.

Read the [pelmet drawing](camera-study.md#measuring-the-down-departure-at-t2)
along the rails. The 1,174 mm set has 128 mm spare in Down North. For a
signed error in mm, the rear clearance past E is `28 + error` and the
distance remaining to C3 is `100 - error`.

| Stop error | Rear past E | Short of C3 | Meaning |
| ---: | ---: | ---: | --- |
| −28 mm | 0 mm | 128 mm | Rear on E, T2 link still occupied |
| −27 mm | 1 mm | 127 mm | First whole millimetre clear |
| 0 mm | 28 mm | 100 mm | Booked berth |
| +1 mm | 29 mm | 99 mm | Front margin reduced |
| +99 mm | 127 mm | 1 mm | Last whole millimetre before C3 |
| +100 mm | 128 mm | 0 mm | Front on C3 |

Both clearances are positive from −27 through +99 mm. Keeping the full
100 mm front setback narrows that range to −27 through 0 mm. **Only the
booked stop confirms arrival.** The controls must reproduce the complete
13 movements, release at ticks 104 and 204 and allow the next Up at ticks
105 and 205. Every displaced stop must retain all six locks with both
lift-out entries red and the following Up waiting through tick 260.
Sectional release remains observation only at T2 and XO3.

Actions writes `r13-t2-stopping.json` in the regression artifact. The test
sums observed speeds once per tick and checks the T2 occupation and final
position separately. Times are ticks from 16:30. A null clearance, unlock
or grant means the event was absent through the observation window. A
missed stop has no measured recovery time. Ordinary replay must reject
the unrecorded error. The test replays selected cases with the same error
and rejects changed errors and invented releases.

### T2 virtual detection sections and braking sensitivity

The [Phase 6A tests](../src/maryport_live/automatic/tests/stopping_accuracy/sections.rs)
observe both departures from MS47. Down North remains one locked block.
The observations are read from completed runs. They cannot change a speed,
grant a movement or release a section. Study D, the 135 mm platform margins
and the booked stop 100 mm before C3 remain in force.

#### Can smaller sections distinguish a missed stop?

Measure along the [track from B2](camera-study.md#measuring-the-down-departure-at-t2).
Divide Down North into three virtual lengths. Count a strip as occupied
when the body of the train overlaps a positive length of it.

| From B2 (mm) | Length (mm) | At the booked stop |
| --- | ---: | --- |
| 568 to 596 | 28 | Clear behind the train |
| 596 to 1,770 | 1,174 | Occupied by the whole set |
| 1,770 to 1,870 | 100 | Clear ahead of the train |

These are ideal observations of the entire body. Wheel pickups may see
less. The existing T2 link still counts a rear exactly on E as occupied.
Repeat the 282 stopping cases with the existing protections. Move each
inner observation boundary independently by −1, 0 and +1 mm. Count the
nine combinations that give the nominal pattern at each stop. A short
or long stop can look correct. Missing observations are unknown. Only
the original arrival checks confirm the berth.

#### When could a report inform a braking decision?

The [braking study](../src/maryport_live/automatic/tests/stopping_accuracy/sections/braking.rs)
changes the known braking rate for one Down departure at a time, from
30 to 69 mm/tick² in whole steps. Acceleration stays at 60 mm/tick².
These 80 simulations include two controls at 69. Each keeps the same
booking and records the following Up grant and the full timetable finish.
An independent speed envelope checks the journey time. Replay supplies the
same external rate at the grant. No live control exposes this setting.

For each run, take the last sample before braking first limits the next
speed below free acceleration. Compare this decision tick with the first
sample where the front reaches or passes C1 (525 mm), E (568 mm), the
600 and 900 mm marks and M (1,025 mm). Count feedback available on the
decision tick as just in time. Report lead in ticks for zero, one and two
ticks of delay and sample each mark 1 mm either side. A negative lead
means late. A missing mark has no lead. A timely reading only gives an
opportunity to observe the approach. It cannot predict a later fault.

#### What if the actual braking differs from the plan?

A separate calculation starts at 900 mm and commits to the nominal next
step of 312 mm. Subtract 61 to 73 mm/tick² on subsequent ticks until rest,
without further speed adjustments. Compare the resulting distance with
the 1,770 mm berth. These projections never move a train. The rate range
covers both short and long stops inside the earlier displacement study.
No physical braking distribution, recovery or new tolerance is assumed.

Actions retains `r13-t2-sections.json` in the regression artifact. In
`profiles`, `speeds` starts one tick after `depart` and ends at standstill.
The other times are ticks from 16:30, except the three relative `lead`
values. In `stops`, `ambiguous` marks a displaced stop that can imitate
the nominal pattern. Compare `projections` against the 69 mm/tick² control.

### T2 final approach and finer detection

The [Phase 6B trials](../src/maryport_live/automatic/tests/stopping_accuracy/final_approach.rs)
repeat both MS47 departures separately. Down North remains one protected
block. Keep Study D, the 135 mm platform margins, the 1,770 mm berth from
B2, 28 mm behind the set and 100 mm ahead. Only the exact berth at rest
permits release. Sectional release at T2 and XO3 remains observation only.

#### How does a slower approach affect an unexpected brake change?

Request a speed cap at departure using the ordinary automatic speed
command. The decision precedes the first speed step below free acceleration
under that cap. Commit to that step with the original 69 mm/tick² brake.
The five examples have exact nominal braking distances. They include both
sides of the following Up booking and allow a direct comparison without
a rounding adjustment in the remaining moving steps.

| Demand cap (mm/tick) | Decision from B2 (mm) | Committed step (mm) | Remaining nominal moving steps (mm) |
| ---: | ---: | ---: | --- |
| 360 | 900 | 312 | 243, 174, 105, 36 |
| 260 | 1,380 | 199 | 130, 61 |
| 240 | 1,320 | 216 | 147, 78, 9 |
| 219 | 1,455 | 174 | 105, 36 |
| 200 | 1,560 | 139 | 70, 1 |

After commitment, apply zero demand and hold it through standstill. Only
then does the test station use the realised braking rate, from 61 through
73 mm/tick². No approach decision sees that rate. This models one final
brake application without further traction or recovery. The time and
position of the change depend on the approach. The tests do not model
an adhesion fault at a fixed point on the rails.

Ordinary simulation limits each step to fit the service stop. This would
hide an overrun. For a weak brake the [test station](../src/handover/running/tests.rs)
injects the excess coasting distance as a service stopping fault after
commitment. The booked berth, destination margin, signal barriers and
release rule stay fixed. A separate check subtracts the realised rate
from each measured speed down to zero. It rejects any clipped step,
reapplication of power or premature unlock. Clean runs without injection
must reproduce the nominal motion and timing for each speed cap.

Run 130 cases. Confirm position from both the measured speeds and block
coordinates. Check the T2 link, all six locks, lift-out signals and the
following Up. A missed berth must keep the route locked through tick 260.
An absent release or grant gives no measured recovery time. Replay must
reproduce each step with the external setting and reject an altered rate
or fabricated release.

#### What can faster detection resolve?

The [sampling study](../src/maryport_live/automatic/tests/stopping_accuracy/final_approach/sampling.rs)
uses nine latched front crossings. Travel within a measured three-second
step is assumed uniform. Sample from departure at intervals of 3,000,
1,000, 500, 250 and 100 ms. Repeat each mark 1 mm either side. An exact
boundary counts immediately. A front at 1,742 mm still leaves the rear
on E. A missing observation is unknown. These readings cannot change
the three-second controller clock, speed, signals or movement authority.

Actions retains `r13-t2-final-approach.json` with the regression results.
Each row gives absolute ticks from 16:30, observed displacement per tick
through the first zero, both clearances and the signed error. The three
marker arrays use milliseconds from departure in `periods_ms` order.
Null indicates no crossing, unlock, grant or completion by the cutoff.
No physical performance or new tolerance is inferred.

### Staged braking with position feedback at T2

The [Phase 6C trials](../src/maryport_live/automatic/tests/stopping_accuracy/staged.rs)
compare earlier braking at the two lower demands from Phase 6B and at the
current 360 mm/tick demand. All three staged profiles are experimental.
The accepted five-minute service is a separate, unchanged reference.

Keep Study D, the platform margins of 135 mm and all six Down route locks.
The 1,174 mm train must stop exactly 1,770 mm from B2, leaving 28 mm past E
and 100 mm before C3. Down North stays one protected block. Sectional
release at T2 and XO3 remains observation only. The experiment changes
neither the service stop nor the booked berth.

#### How is the final speed chosen?

One tick lasts three railway seconds. Starting at the MS47 grant, maintain
the selected demand for the stated number of ticks. Then issue the staged
demands in order. Each number is a speed request in mm/tick. Actual speed
depends on the available braking. The final column gives the next request
while the position report travels to the controller.

| Cap | Initial ticks | Staged demands through sample | Sample time | Next demand |
| ---: | ---: | --- | ---: | ---: |
| 260 | 6 | 180, 168, 135 | 27 s | 100 |
| 219 | 7 | 217, 146 | 27 s | 110 |
| 360 | 5 | 295, 220 | 21 s | 174 |

The [feedback calculation](../src/maryport_live/automatic/tests/stopping_accuracy/staged/feedback.rs)
receives a range of possible front positions. It uses the furthest
possible position plus the distance covered by the next demand. For 260
and 219, request the remaining distance in one step. For 360, use two
steps. From 174, the first must cover at least 113 mm and leave at most
61 mm for the second. These limits use the weakest brake in this study.
Finally hold zero demand to standstill. A separate fixed control uses the
same initial stages and the weakest-brake plan without position feedback.

Each calibrated virtual section identifies a range of whole millimetres.
A 1 mm section gives an ideal exact reading. A 5 mm section at 1,610 mm
reports 1,610 through 1,614 mm. With uncertain 1 mm edges, repeat the
measurement with the grid displaced by −1, 0 and +1 mm. Expand both ends
of the reported interval by 1 mm in every case. The planner never sees
the actual displacement, train position, brake rate or fault location.

The usual report arrives after 250 ms. Delivery after 3,000 ms counts as
just in time. At 3,001 ms, or if the report is lost, immediately demand
zero at the decision and keep it latched. Never resume on late arrival.
The train still needs distance to stop. Only existing interlocking
checks can release the route.

#### How are the cases compared?

Vary one Down departure at a time. Sweep realised braking from 61 through
73 mm/tick², starting from 69. Apply the new rate on the first tick
boundary with the front at or beyond 900, 1,300 or 1,600 mm from B2, or
after the final positive demand is chosen and before its step. These
four cases use ideal 1 mm feedback. At 900 mm also compare both deadline
cases, a lost report, the three uncertain placements, the 5 mm grid
and the fixed control. This gives 936 cases, each repeated from its
external inputs. The selected rates are a sensitivity range only.

The [motion checks](../src/maryport_live/automatic/tests/stopping_accuracy/staged/evidence.rs)
independently integrate the demands with 60 mm/tick² acceleration and
the realised braking limit. They reject a speed clipped to fit the berth.
Every positive step after the feedback decision must achieve its demand.
Check measured block coordinates, link occupancy, red lift-out signals,
locks and all bookings. A miss must withhold the Up through tick 260.
An exact stop must preserve all 13 starts and complete the timetable.
The [controls](../src/maryport_live/automatic/tests/stopping_accuracy/staged/controls.rs)
include hand-calculated traces, indistinguishable reports and altered
feedback, commands and locks.

Actions retains `r13-t2-staged.json`. Times are ticks from 16:30 except
the reporting delay in milliseconds. The change tick precedes the first
affected step. A null trigger selects the final demand case. A null
reading records missing feedback or the separate fixed control. A null
grant, unlock or finish means no such event was observed by the cutoff.
No recovery movement or physical performance is qualified.

### Repeated observations at T2

In the [Phase 6D trials](../src/maryport_live/automatic/tests/stopping_accuracy/staged/repeated.rs),
can a second observation distinguish two fronts in the same 5 mm section?
Keep the 360 and 219 mm/tick staged profiles above. Neither is in passenger
service. Only the virtual station and test instruments vary. The 135 mm
platform setbacks, 28 mm rear and 100 mm front gaps, Study D signals and
all six locks remain mandatory. T2 and XO3 sectional release stays
observation only. Down North remains one protected block.

Vary one Down departure at a time. As in Phase 6C, change the braking rate
from 69 to one of 61–73 mm/tick² on the first boundary at or beyond 900 mm.
The transfer step starts after 21 s at 360 and 27 s at 219. The respective
front positions at that point must be in 1,417–1,429 or 1,599–1,609 mm
from B2. These bounds follow from the demands and brake limits, without
knowing which rate the station used.

#### Which observations reach the speed decision?

The [virtual detectors](../src/maryport_live/automatic/tests/stopping_accuracy/staged/repeated/detectors.rs)
assume uniform movement within the measured transfer step. This assumption
permits fractional crossing times. The railway clock still advances by
three seconds. Use one of two instruments.

- Read the lower edge of the occupied 5 mm section at 0 ms, at 0 and
  1,500 ms, or at 0, 330, 660, 990 and 1,320 ms. The five readings deliberately
  span all five whole-millimetre offsets modulo 5 under nominal motion.
  A 110 mm step advances 55 mm in half a tick, so a half-tick pair can
  repeat exactly the same uncertainty.
- Time crossings of two fixed markers. At 360 place them 1,450 and
  1,550 mm from B2. At 219 use 1,620 and 1,680 mm. Round each crossing
  up to a whole millisecond before adding any timestamp error.

Normal delivery is 250 ms after the last observation. Require a complete
and consistent set by 3,000 ms inclusive. Receipt constrains whether an
observation could have arrived in time. The planner cannot assume a known
network latency to reconstruct a crossing. If observations are missing,
late or impossible, latch zero demand. Never resume on a late report.

| Conditions | Variations | Count |
| --- | --- | ---: |
| Section sampling | One, two or five calibrated observations | 3 |
| Grid placement | Five readings with a shared ±1 mm bound, realised at −1, 0 or +1 mm | 3 |
| Grid delivery | Complete at 3,000 or 3,001 ms, or final reading lost | 3 |
| Grid with uncertain travel | Five readings, nominal travel or 1 mm short | 2 |
| Marker crossings | Calibrated reference, then uncertain travel at both values | 3 |
| Marker placement | Independent ±1 mm bounds, both early or both late | 2 |
| Timestamp error | Independent ±10 ms bounds, all four combinations of endpoints including shared clock shifts | 4 |
| Marker loss | Second crossing report missing | 1 |
| Combined marker errors | Offsets −1 and +1 mm, timestamp errors +10 and −10 ms, both travel values | 2 |

#### Which stops can the reports establish?

Enumerate starts and travel distances consistent with every observation.
Use the furthest compatible front to plan the final demands. The station
normally covers 174 or 110 mm. In uncertain travel cases it can also cover
173 or 109 mm respectively, with the original command still recorded.
This is a one-sided sensitivity test. At 360 with the weakest brake,
1,429 + 175 + 114 + 53 would reach 1,771 mm. The existing service limit
would clip that motion. The [controls](../src/maryport_live/automatic/tests/stopping_accuracy/staged/repeated/controls.rs)
reject that assumption. At 219 keep the last demand at or below 61 even
when the remaining distance is 62 mm.

Both departures, two profiles, 13 rates and 23 conditions give 1,196
trials. Recreate each from its external inputs. Check measured motion,
occupancy, signals, locks, stopping gaps and the complete timetable
against the same checks as Phase 6C. Only an exact stop at rest can
release the route. Every miss must hold the following Up through tick 260.

Actions retains `r13-t2-repeated.json`. The `reports` array holds section
edges in mm or crossing times in ms since the transfer began. A missing
report is null. The `low` and `high` values bound the front at the decision.
They are null when no valid estimate exists. The `proven` field requires
all compatible positions to give the exact berth under the modelled
final steps. A measured exact stop can occur without that prediction.
Neither the prediction nor a clear link authorises a release. These
selected cases give no physical accuracy or failure probability estimate.

### Late position confirmation at T2

The [Phase 6E study](../src/maryport_live/automatic/tests/stopping_accuracy/staged/confirmation.rs)
uses the three seconds spare under the experimental 360 profile. Can a
slower final approach and an independent reading improve the evidence
for the exact berth before the following Up? Keep the staged 219 profile
as the comparison. The five-minute service and Study D remain unchanged.
The 135 mm platform setbacks, 28 mm rear and 100 mm front gaps, six Down
locks and both lift-out protections stay in force. Down North remains one
protected block. Sectional release at T2 and XO3 remains observation only.

#### Final approach

Vary one Down departure at a time. Use the Phase 6D brake change at the
first tick boundary at or beyond 900 mm from B2. Retain the initial
demands and the 61–73 mm/tick² braking range.

| Cap (mm/tick) | Observations and demands |
| ---: | --- |
| 360 | Keep the 174 demand from 21 to 24 s and the 1,450 and 1,550 mm crossings. Require both reports before continuing. Demand 113 and then 53. Time a second pair of crossings at 1,725 and 1,744 mm during the 53 step. |
| 219 | Keep the 110 demand from 27 to 30 s and the 1,620 and 1,680 mm crossings. |

Both profiles now make the last speed choice at 30 s. Use the furthest
compatible front to choose the remaining distance in one step, capped
at 61 mm to permit a stop under the weakest brake. Demand zero until
standstill. An exact stop takes 36 s, using the full interval before
the next Up. A missed berth must hold all six locks and withhold the Up
through tick 260. A prediction alone never releases anything.

#### Independent reading

The [instruments](../src/maryport_live/automatic/tests/stopping_accuracy/staged/confirmation/instruments.rs)
observe measured steps. The first and second halves can run at different
speeds. Moving the midpoint forward or back by 1 mm preserves both
endpoints. Crossing times round up to a whole millisecond. All marker
timestamps in the trial share one possible clock error. The independent
section uses a separate, exact sample clock 2,650 ms into the last
observation step. It reports the lower edge of the section containing
the front. Normal delivery takes 250 ms.

The [estimator](../src/maryport_live/automatic/tests/stopping_accuracy/staged/confirmation/estimate.rs)
uses only readings and declared bounds. It enumerates whole-mm starts,
travel and placement, half-mm midpoint changes and whole-ms clock shifts.
At 360 it carries every possible position and clock shift from the first
pair to the second. All observations within one step must agree with
the same motion. Each marker can move independently within its placement
bound. The section can have its own alignment uncertainty. Reject missing,
contradictory or late required reports and latch zero demand. Marker-only
trials are separate controls and never a fallback.

#### Trial grid

Each of the first eleven conditions runs twice, with markers alone and
with a 1 mm confirmation section. Compare only like conditions.

| Conditions | Realisations |
| --- | --- |
| Calibrated reference and travel loss | Nominal travel, then 1 mm less than demanded on each observed step |
| Uneven motion | Midpoint 1 mm ahead or behind |
| Clock | All marker timestamps 10 ms ahead or behind |
| Marker displacement | Both markers of each pair 1 mm early or late |
| Shared displacement | All markers and the section 1 mm late, each subject to a ±1 mm bound |
| Combined errors | First marker 1 mm early, second 1 mm late, clock 10 ms behind, midpoint 1 mm ahead, nominal travel. Reverse the signs and lose 1 mm per observed step in the second case. |

Repeat both combined cases with a calibrated 5 mm section, then with a
1 mm section displaced 1 mm early or late respectively within a ±1 mm
bound. Four further cases use 1 mm confirmation. Deliver it at 3,000 or
3,001 ms, lose it entirely, or lose the second crossing of the first
required pair. That last loss stops the 360 plan at its 24 s decision
and the 219 plan at 30 s. Braking still takes time.

These 30 cases across both departures, both profiles and 13 brake rates
give 1,560 trials. Each is repeated from external inputs. The
[controls](../src/maryport_live/automatic/tests/stopping_accuracy/staged/confirmation/controls.rs)
include hand-summed motion, a loss confined to the later step, shared
alignment ambiguity, inconsistent clocks and fabricated evidence.

Actions retains `r13-t2-confirmation.json`. Pitch zero denotes markers
alone. Times are ticks from 16:30, except observation and delivery times
in milliseconds from the relevant step start. Bounds before and after
confirmation are distances from B2. Null means unavailable or inapplicable.
An exact stop is predictable only if every compatible position reaches
the berth under the chosen demand. The simulator still checks actual
motion and the full timetable. No physical accuracy or recovery movement
is qualified.

### Detector calibration at T2

The [Phase 6F study](../src/maryport_live/automatic/tests/stopping_accuracy/staged/confirmation/calibration.rs)
tests how accurately the 1 mm section must be aligned and timed. It
retains the slower 360 approach and the 219 comparison from Phase 6E.
Keep Study D, automatic operation, 135 mm platform setbacks, both
lift-out protections and all six locks. Down North remains one block.
T2 and XO3 sectional release remains observation only.

#### What the section can establish alone

The [calculation](../src/maryport_live/automatic/tests/stopping_accuracy/staged/confirmation/calibration/windows.rs)
uses a whole-mm front at the end of a three-second step. During the
second half the train moves at a constant rate. The rate, expressed
in mm per full tick, equals actual step travel minus twice the midpoint
displacement. The following bounds include all permitted combinations.

| Model | Travel loss | Midpoint displacement | Rate at 360 | Rate at 219 |
| --- | --- | --- | --- | --- |
| Uniform | None | None | 53 | 110 |
| Bounded | 0 or 1 mm | ±1 mm | 50–55 | 107–112 |
| Wide | 0 or 1 mm | ±2 mm | 48–57 | 105–114 |

Let `d` be the milliseconds remaining at the nominal sample, `j` the
maximum sample error in ms and `a` the maximum grid displacement in µm.
A positive displacement means the physical edge is further along the
track than its label. In units of 1/3,000 mm, remaining travel plus
displacement ranges from `slow × (d − j) − 3a` to `fast × (d + j) + 3a`.
If the whole range lies in `(3000 × (k − 1), 3000 × k]`, adding `k` mm
to the reported edge gives the exact front at the decision. A front
exactly on an edge belongs to the section beginning there.

Scan every whole ms from 1,500 to 2,750. Keep the earliest sample in
the second half and allow 250 ms after the latest sample for delivery.
For each of the 7,506 rows, find the largest symmetric alignment error
at ±5 ms and the largest symmetric timing error at ±50 µm, separately.
Null means even zero error in the varied quantity fails that bound.
Check each boundary against the forward instrument and try one unit
further. A missing common offset leaves the timed markers available
to narrow the range when all required readings arrive.

At 2,685 ms, ±5 ms and ±50 µm, the bounded model gives 15,350–17,750
scaled units at 360 and 33,020–35,990 at 219. These imply offsets of
6 and 12 mm respectively. This is why the second sample is 35 ms later
than the original 2,650 ms. These are virtual assumptions.

#### Timetable trials

Compare the two sample times under identical disturbances. Keep both
Down departures, 13 brake rates and the change at or beyond 900 mm.
The controller sees only declared bounds and received reports. Its
[estimator](../src/maryport_live/automatic/tests/stopping_accuracy/staged/confirmation/estimate.rs)
allows independent ±1 mm placement for each marker, one shared marker
clock error and separate section timing and alignment errors. It
intersects the possible positions with the reported section. A sample
cannot be later than receipt. Normal receipt is fixed at 2,950 ms to
separate sampling from delivery. The sweep above uses fixed latency.

| Case | Applied disturbance |
| --- | --- |
| Aligned | Move every marker 1 mm early or late. Keep the section aligned and its sample exact. |
| Position | Same markers. Displace the section 200 µm in the same direction. |
| Time | Same markers. Sample 12 ms later for early markers and 12 ms earlier for late markers. |
| Common | Move all markers and the section together by −1 or +1 mm. |
| Combined | Use the bounded motion model, ±10 ms marker clock, ±50 µm grid displacement and ±5 ms sample error. |
| Wide | Same combinations with twice the midpoint displacement. |
| Delivery | Undisturbed motion and instruments. Receive at 3,000 ms, at 3,001 ms or never. |

For combined and wide cases, early markers have a clock 10 ms behind,
an early grid and a late sample. Motion is ahead at the last midpoint
and behind at the first. Reverse the signs for late markers. Vary
1 mm loss independently on each observed step. There are two steps
at 360 and one at 219. The estimator considers independent motion on
each step. The selected trials exercise both extremes. They do not
give failure probabilities.

This gives 27 cases at 360 and 19 at 219 per departure, rate and sample
time. Run each of the 2,392 trials twice from external inputs. The
[controls](../src/maryport_live/automatic/tests/stopping_accuracy/staged/confirmation/calibration/controls.rs)
include changed readings, loss of a lock and separate travel losses.
A unique position can still require more than the final 61 mm limit.
Require the exact 1,770 mm berth at rest, leaving 28 mm behind and
100 mm ahead. Exact stops must preserve all 13 booked starts. Both
profiles use all 36 seconds. A miss holds all six locks and the
following Up through tick 260. No recovery movement is attempted.

Actions retains `r13-t2-calibration.json`. The `windows` array reports
the two separate limits and the offset at ±5 ms and ±50 µm. The
`trials` array retains the Phase 6E measurements and adds nominal sample,
actual shift, displacement, declared bounds, marker direction, clock
shift, final midpoint displacement in half-mm units and both losses.
Only a predictable stop reaches the berth from every compatible front.
Release always depends on the actual stop.

### Coverage badges

The [README](../README.md) shows three line coverage percentages. Select
any badge to see [the measured commit, run and line counts](https://github.com/Richard-Gnitnub/Model-Railway-Control/tree/coverage-badges).
Each percentage divides covered lines by total lines for that language
and rounds once to one decimal place.

| Badge | What the run measures |
| --- | --- |
| Rust | LLVM counts instrumented lines exercised by Rust tests across the repository. The [coverage policy](#mandatory-coverage) also checks branches. |
| JavaScript | Monocart merges V8 execution ranges from Chromium for the TV, cab, phone, replay, layout audio and accessory drill. |
| CSS | Monocart counts lines in styles Chromium used across the same browser tests. A used rule can still render incorrectly. |

The [collector](../tools/gui-checks/coverage-sources.mjs) matches inline
scripts and styles to the checked-in sources. It strips generated audio
data and discards session URLs, pairing details and replay data. Shared
sources count once across views. Standalone SVG studies have
their own browser assertions and contribute no runtime code.

The [report](../tools/gui-checks/coverage-report.mjs) must account for every
runtime test in the browser XML and all five UI sources. Missing, duplicate
or invalid results block **Bootstrap checks**. UI coverage has no percentage
floor. Open `index.html` from the run’s `ui-coverage-<sha>` artifact to inspect
individual files and missed lines. Actions retains that report, its JSON
summary and the `badges-<sha>` preview for 30 days.

Pull requests show their proposed merge results in the Actions summary.
After merge, Actions measures `main` again. Browser scheduling can change
which lines run. The public badges always use the **PR measurements**
and keep the second set in `summary.json` under `post_merge_lines`.

The [read-only check](../scripts/pr_coverage.py) finds the successful PR run,
matches the tested parents and Git tree, checks the artifact digest and
reads only the line counts from its JSON summary. It regenerates all three
SVGs on `main`. A missing or expired preview, mismatched tree or failed
check leaves the previous badges in place.

Only a successful push run at the current tip of `main` can update
`coverage-badges`. The final job publishes the SVGs and both sets of
evidence together. It uses the built-in GitHub token and runs no project
scripts. GitHub may briefly cache the images.

### Qualify the virtual release

The generated corpus varies train profiles, request order and contention. The
endurance workload runs two continuously dispatched virtual trains on the R12
track through 28,800 one-second simulation ticks, including holds and recovery.
An independent check reconstructs expected block and point locks from the track
plan. The ordinary test suite challenges that check with a forged grant and a
missing point lock.

```sh
cargo test --release --locked --test maryport_qualification -- --include-ignored --nocapture --test-threads=1
python3 tools/benchmark-timetable.py target/release/model-railway-control \
  --trains 2 4 8 16 32 64 --output target/evidence/benchmark.json
```

Establish the [supported release history](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/90)
independently for each system. Unknown history blocks the affected checks.
For a proven first supported release, verify clean installation, preservation,
backup, restoration and recovery from interrupted installation and corruption.

For an upgrade, stage both executable and HTML
packages separately. Start an isolated signalled session on the immediately
preceding supported release using its documented creation command. For a
package with explicit creation, use `--session-recovery --new-checkpoint <file>`.
Stop while the wagon is parked and a moving train holds a route. Start the
next package with `--session-recovery --checkpoint <file>`, the same account,
canonical path, trusted state directory and simulator settings. Preserve any
refusal. Never create missing evidence from the journal to force a pass.

Compare wagon occupancy, train positions, timetable progress and locks.
Verify standstill, read fresh feedback, reconcile and acknowledge from the
cab. Require fresh authority before moving. Repeat in reverse using a fresh
checkpoint written by the newer package and the predecessor’s recovery
command. Finish the timetable and compare both packages’ replay output with the
downloaded report. [Qualification harness](../tests/maryport_qualification.rs) ·
[Session recovery](protection.md#recover-a-live-maryport-session)

### Installed simulator

For [the standalone package](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/174),
the browser job compares the downloaded tar with the build job’s digest
before extraction. It checks the [expected inventory](../scripts/check_package.py),
file types, permissions, identity and checksums. The binary and HTML must
match the hashes taken before packaging. Inputs and guides come from the
tested Git tree. Operator links stay local. Other project links point to
that commit. Only the successful trusted main run can provide the separate
[delivery record](start.md#run-the-headless-simulation).

On hosted Ubuntu 24.04 x86-64, the [installed examples](../scripts/test_installed.py)
run outside the checkout while its source, tools and fixtures are absent.
The simulator has a fresh home and an empty command search path. Compare
each simulation with replay, check the six generated fleet sizes and
connect to the B04 live roster on loopback. The checkout then supplies the
browser harness, coverage sources and separate custom audio checks.
The [braking pilot](../tools/gui-checks/coverage-journeys.spec.mjs) uses the
installed profile, checks the stop under lock and compares the downloaded
cab report with the installed executable’s replay byte for byte.

Retain the run, attempt, tar hash, file checks, commands, startup, service
state and replay results separately for each [clean installation](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/95).
Keep exact environment details private. A hosted runner still has development
tools. Clean Ubuntu and matching Linux Mint installations, release history
and the [device and interface demonstrations](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/96)
require separate evidence. Leave unavailable cases unverified. A branch
run cannot deliver a verified release.

### Verify browser GUIs

The [display suite](../tools/gui-checks/displays.spec.mjs) captures the
simulator viewport for replay, TV, desktop cab and a phone-sized cab. The
browser artefact includes PNGs and the XML test report. It excludes pairing
details. The checks compare the map background across weather and light changes,
verify all four seasons and midnight rollover into BST on both screens, and
reject offline replay positions during a live connection failure. They check R13
landmarks, both train names and equal horizontal and vertical scale at 1920 ×
1080, 1600 × 900, 1280 × 720 and 412 × 844. The
[retest restart checks](../tools/gui-checks/tv.spec.mjs) restart the process,
verify the retained locks and capture the recovery hold at 1920 × 1080 and 3840
× 2160, including 200% desktop scaling. The display checks verify turnout
direction and a live crossing under lock, preserve R12 orientation and bend
continuity, toggle Details on a paused frame and verify alerts and locks during
signal failure.

The browser job checks the package hashes and runs Playwright against the same
executable and display. The runner uses Node.js 22.18 or newer, the locked test
dependencies and Chromium. The commands below document the test entry points.

```sh
npm --prefix tools/gui-checks ci --ignore-scripts
npm --prefix tools/gui-checks exec -- playwright install chromium
npm --prefix tools/gui-checks test
```

The checks cover offline replay, fullscreen TV, narrow display geometry,
connection loss and emergency-stop status. They verify that the Signals and
Route locks sections stay in place through a proof loss and that longer proof
details remain accessible by keyboard. They also cover pairing, moving phone
handover, both locomotive desks, the reviewed speech transcript and session
recovery. The paired tests use a private IPv4 interface on the host.
For installed checks set `MARYPORT_GUI_ROOT` to the absolute path of the
fresh, verified installation in the runner's temporary directory. Create
a new private sibling directory named `maryport-home` with mode 700 for
state. The controller runs from the installation with no tool search path.
The older `MARYPORT_GUI_BINARY` and `MARYPORT_GUI_DISPLAY` settings also
select this directory using their standard paths under `target/`. Mixed
paths fail before launch. GitHub Actions runs the browser checks
separately from the Rust checks. [TV checks](../tools/gui-checks/tv.spec.mjs) ·
[Cab checks](../tools/gui-checks/cab.spec.mjs)

## Rehearse the reference sequences

Use a clean Actions checkout and install the verified package in a fresh
directory. Keep the package hashes, the source commit, screen recordings and
completed session reports together.

1. Run the
   [signalled timetable with layout effects](effects.md#run-maryport-with-layout-effects).
   Watch on a fullscreen TV with the paired phone available. Let automation
   finish all nine movements. Check the passenger run, wagon set-out and pickup,
   lighting changes and the brake-test cue.
2. Run the
   [phone operator station](operations.md#run-the-tv-and-phone-operator-station)
   with `--locomotive-cab distributed-freight`. Take the moving train, exercise
   distributed power and braking, and hand it back while moving. Verify the same
   route locks at both ownership changes and watch the other service continue.
   Repeat moving handover with
   [stock Engine Driver](operations.md#rehearse-moving-takeover-with-engine-driver)
   using an Android emulator or phone.
3. Download each finished recording. Use the installed executable's `replay`
   command and compare its output byte for byte with the download. Record the
   device or emulator and browser used for each capture.
