# Verification and rehearsal

[Home](../README.md) · [Progress](PROGRESS.md) · [Roadmap](ROADMAP.md)

- [Verify](#verify)
- [Rehearse the reference sequences](#rehearse-the-reference-sequences)

## Verify

All formal builds, checks, tests and qualification run in
[GitHub Actions](../.github/workflows/bootstrap.yml). The protected
**Bootstrap checks** job requires all applicable jobs to pass. Each run records
the triggering revision, tested commit and tree. A pull request tests GitHub's
merge candidate.

| Profile | Trigger | Required evidence |
| --- | --- | --- |
| Routine | Pull request, push to main and extended runs | [Committed checkout checks](../scripts/verify.sh), documentation links, Cargo formatting, check, Clippy, documentation and tests, 60 generated conflict cases, C monitor logic, RustSec and npm audits, locked release build and Chromium on the same package |
| Extended | Weekly, manual workflow dispatch, or PR changing workflows, scripts, qualification tests or the benchmark harness | Routine checks plus 10,000 conflicts, eight simulated hours, all six fleet sizes and instrumented Rust coverage |
| Physical | Parked pending approval | Separate qualified self-hosted runner and rig. Public workflows have no connection to the layout. |

The workflow retains reports for 30 days and the simulator package for seven.
Download evidence from the run summary. The Rust report rejects missing or empty
targets, unexpected deferrals and filtered tests. The browser report rejects
empty or skipped cases. [Review and evidence map](control-review.md)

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

For the compatibility check, stage the two executable and HTML packages in
separate directories. Start an isolated signalled session using
`--session-recovery --checkpoint <file>`. Stop while the wagon is parked and a
moving train holds a route. Start the next package with the same simulator
options and checkpoint. Compare wagon occupancy, train positions, timetable
progress and locks. Verify standstill, read fresh feedback and acknowledge from
the cab before moving. Repeat in reverse using a checkpoint written by the newer
package. Finish the timetable and compare both packages’ replay output with the
downloaded report. [Qualification harness](../tests/maryport_qualification.rs) ·
[Session recovery](protection.md#recover-a-live-maryport-session)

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
executable and display. The runner uses Node.js 20 or newer, the locked test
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
recovery. The paired tests use a private IPv4 interface on the host. To test an
installed binary and TV bundle, set `MARYPORT_GUI_BINARY` and
`MARYPORT_GUI_DISPLAY` to their paths. GitHub Actions runs the browser checks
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
