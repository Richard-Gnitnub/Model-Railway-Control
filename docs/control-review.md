# R02 control and regression review

The baseline is [5c9d307](https://github.com/Richard-Gnitnub/Model-Railway-Control/commit/5c9d307e05933fd7906ceea5f3d3b118e518dff9). [Baseline Actions](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/49369422154) passed 186 Rust tests, seven monitor scenarios and ten browser checks. The two long Rust tests were opt-in. The baseline had no automated coverage or dependency audit.

[Five new tests failed on the unchanged controller](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/49487612207). [The first corrected run](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/49488242559) passed those cases. [The first dependency audit](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/49488532068) then rejected the existing JSON dependency. See [PR #43](https://github.com/Richard-Gnitnub/Model-Railway-Control/pull/43) for the final revision, results and artefacts.

## Findings and regression contracts

| Priority and requirement | Failure and correction | Evidence that would disprove the correction |
| --- | --- | --- |
| High · R02 §§7, 13, 21 | A simulated train could coast into an unknown block without a signal. Apply the nearest virtual entrance limit. Hold the affected route through arrival and all routes through detector restart. | [Detector and arrival cases](../src/handover.rs) fail if the protected block acquires an occupant, locks disappear early or movement cannot resume after proof. |
| High · §§7, 13, 21 | A later fault could leave earlier session proof valid. Renew the hold on a new session fault. Invalidate the relevant observation on a device fault. Preserve the sample sequence. | [Session replay](../src/maryport_live/session_recovery.rs) and [mixed device faults](../src/handover.rs) reject old hold IDs, replayed samples and local-only recovery. A fresh poll and acknowledgement must allow progress. |
| High · §§7, 13, 21 | A receive failure could close the DCC-EX writer before its protective stop. Partial single-input frames could permit release from cached clearance. Retire the observations and attempt the stop before disconnection. Require a complete frame for authority. | [Loopback station](../tests/b08_live_bench.rs) checks actual bytes on malformed feedback and end of stream, held locks, rejected release and subsequent valid clearance. |
| High · §§7, 15, 21 | Local and paired cab identities could coincide. Queued controls could outlive the response window. Separate identities and discard expired requests. Late emergency stops still need normal admission. | [HTTP lease isolation](../src/maryport_http.rs) rejects changes to ownership, locks and revision. [Phone queue](../src/maryport_http/phone.rs) checks both sides of the deadline. |
| High · §§14, 15 | RustSec reported three advisories against the locked JSON parser. Pin [serde_json 1.0.157](../Cargo.lock) and audit both lockfiles in CI. An advisory against a dependency does not establish reachability in every consumer. | The [audit job](../.github/workflows/bootstrap.yml) must pass without exceptions. [CLI parsing](../tests/b00_cli.rs) and replay cases retain the existing scenario contracts. |
| Medium · §§7, 13 | Session recovery revoked the only cab able to acknowledge AWS on a stopped train. Leave the affected locomotive suspended until a driver recovers it. | [Class 37 tests](../tests/maryport_locomotive_cab_cli.rs) require a new lease, reject stale acknowledgements and traction under brake demand, then finish and replay the timetable. |
| Medium · §§13, 21 | Ordinary CI omitted generated conflicts and rebuilt the browser package. Run a deterministic sample, reuse the hashed release package and require applicable jobs in the protected check. | [Independent lock oracle](../tests/maryport_qualification.rs) rejects a forged grant and missing turnout lock. [Evidence controls](../scripts/test_regression_report.py) reject incomplete runs. |

## Maryport protection regressions

[Two tests failed on the unchanged controller and checker](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/49493662351). Restart lost a passenger grant. Separately, the simulator kept XO3 locked correctly, but the independent checker accepted a forged early release. [PR #44](https://github.com/Richard-Gnitnub/Model-Railway-Control/pull/44) retains the reproductions and corrections.

| R02 area | Failure exercised | Required result |
| --- | --- | --- |
| [Signals](../tests/maryport_timetable_signals_cli.rs) · §§7, 13 | Invalid or duplicate protection, wrong train at a shared entrance, detector loss between proof and acknowledgement | Refuse invalid bookings. Hold red under lock until both detector and signal checks succeed. |
| [Emergency stop](../tests/maryport_emergency_stop.rs) · §§7, 15 | Station failure after standstill, repeated stop, stale reset and manual traction on wet rail | Both holds need separate releases in either order. Cut sanding, refuse power, retain the manual lease after reset and replay all nine movements after handback. |
| [Route locking](../tests/maryport_qualification.rs) · §§7, 21 | Shunter stops 40 mm inside the headshunt with the tail on the XO3 lead | Refuse the passenger until the consist clears. Check the grant, locks, destination end and occupied blocks independently. Reject forged reports even with zero speed. |
| [Restart](../tests/maryport_recovery_integrity.rs) · §§13, 15, 21 | Replay a typed or voice grant under a new run ID. Try missing locks, invalid input order, old cab commands and stale polls. | [Replay](../src/maryport_live.rs) uses the receiving run ID. Keep the original journal and locks. Reject corrupt checkpoints without changing the fresh session. Require a new poll after standstill and cab acknowledgement. |

Run these cases on every change. The extended suite applies the same lock checks to ordinary bookings across 10,000 conflicts and eight simulated hours. Restricted wagon pickup has [separate tests](../tests/drill_withrottle_cli.rs). Add a failing example for each new fault, then prove successful recovery and exact replay. Use branch coverage to locate untested decisions.

## Cab timeouts and stale commands

[PR #45](https://github.com/Richard-Gnitnub/Model-Railway-Control/pull/45) covers R02 §§7, 13, 15 and 21. [The original run](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/49497092201) showed two consequences of the same fault. Between ticks the TV missed a cab loss and a language request using the old revision reached route control. The server now polls cab deadlines independently of movement, persists a disconnect when checkpointing is enabled and checks again after reading a request. WiThrottle polling precedes each due tick.

| Condition | Regression contract |
| --- | --- |
| [HTTP reader, TV and dispatcher](../src/maryport_http/timeouts.rs) | An incomplete request times out or ends early without changing the railway. The next complete request works. Cab loss invalidates a previously valid dispatch revision, appears on the TV and survives checkpoint restore. |
| [Phone queue](../src/maryport_http/phone.rs) | Discard a late release. A delayed emergency stop still needs pairing and the current run. A lost reply cannot cancel an accepted stop. |
| [Browser leases](../tests/maryport_cab_disconnect.rs) | Renew just before expiry. Reject commands at expiry and stale commands after reacquisition. Preserve independent cabs in ordinary mode. Whole-session recovery stops both trains under lock and needs fresh proof and acknowledgement. |
| [WiThrottle](../src/withrottle.rs) | A queued heartbeat, speed and handback cannot revive a connection at its ten-second deadline. Record one disconnect, stop under lock and replay. |

The first test assumed the passenger would stop within two ticks. The [Up signal configuration](../tests/fixtures/maryport-timetable-signals.json) caps speed at 300 mm per tick and applies 120 mm per tick² of service braking. The regression checks 180, 60 and 0 mm per tick with the locks held. The live server polls cooperatively. A blocking read or checkpoint write can delay detection. These virtual tests establish no physical response bound.

## Checkpoint recovery

[PR #46](https://github.com/Richard-Gnitnub/Model-Railway-Control/pull/46) covers R02 §§7, 13 and 21. The [tests against the previous controller](https://github.com/Richard-Gnitnub/Model-Railway-Control/actions/runs/49500277948) exposed seven failures. Both existing checkpoint formats remain in use.

| Check | Required outcome |
| --- | --- |
| [Damaged files](../src/maryport_checkpoint/corruption.rs) | Refuse a broken checkpoint link, empty or truncated JSON, incompatible versions, invalid run IDs, reordered inputs, a missing event or lock and an unstarted timetable. Keep the rejected bytes intact. Retry the original on the same fresh controller. |
| [Restore integrity](../tests/maryport_recovery_integrity.rs) | Verify the detector journal and restart hold before applying any event. A rejected restore leaves the session unchanged. A timetable with existing pre-start inputs cannot receive another journal. |
| [Interrupted writes](../src/maryport_checkpoint/interruption.rs) | A partial write or failed rename leaves the destination intact. Once rename or removal succeeds, retry a failed directory sync without repeating the file operation. Linux tests force the sync error using a file descriptor that rejects it. |
| [Two process restarts](../tests/maryport_operating_session_cli.rs) | Exclude a second writer. Ignore abandoned temporary files. Preserve the parked wagon, occupancy and locks. Reject old cab requests without rewriting the checkpoint. Require new proof and acknowledgement, finish the timetable and reopen its exact replay. |
| [Cold recovery](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/170) | Check the named journal against an independent private record before replay. Refuse a missing or stale journal, redirected evidence or a conflicting first save. Compare the retained wagon and locks with the pre-interruption cab observation. |

The controller stages and syncs both files before publication. On updates it
replaces the private record first so that a failed private write leaves the
named journal intact. A failure between replacements leaves inconsistent
evidence and blocks recovery. Preserve both files for investigation.
The server stops on a storage error and withholds the reply. Directory sync
failure leaves durability uncertain even when a new file is visible. These
checks cover process interruption and injected I/O failures. They cannot
establish power-loss durability or detect rollback of both stores together.

## Architecture and retained behaviour

- [ADR-001](architecture/ADR-001.md) remains in force. The Rust writer owns route grants, occupancy, point proof, signal aspects, movement and lease epochs. [Text](../src/natural_language.rs) and [live transcripts](../src/maryport_live/live_language.rs) submit typed intents. No model or speech provider issues station commands. TV radio is a projection of verified events. Stock Engine Driver remains external.
- B00–B07 and B09–B11 retain their fixtures, input schemas, scheduled movements and replay checks. B08 remains separate. The protected branch, licence, accepted architecture, demonstration targets and operating approvals are unchanged.
- The root guidance adds the operating mode, Actions-only verification, standing authority and revision comparison. Existing instructions remain. The committed verification checkout is now on Actions. No subordinate instruction file conflicted. The prior review prompt was unavailable, so comparison used the approved repository guidance and product requirements. No product requirement was retired.
- TrackTemplate informed how the railway checks use independent expected results, challenge faulty behaviour and record the tested revision. The [verification entry point](../scripts/verify.sh) runs in the [project workflow](../.github/workflows/bootstrap.yml).

## Boundaries and follow-up

1. Keep B08 parked. The hosted runner exercises C monitor logic and simulated TCP peers. Pico image builds, live DCC-EX behaviour, independent power isolation, stopping distances and real feedback require separate evidence. The bench process starts unreconciled. Durable physical route recovery is outstanding.
2. The single-block detector drill requires a fresh clear observation. Loss underneath stationary stock stays held. Define independent occupied-block reconciliation before extending that case. The separate occupied-siding drill has its own wagon evidence. A virtual entrance limit cannot establish a physical stopping distance.
3. Strict replay may reject older recordings that depended on a now-invalid release, fault acknowledgement or cab transition. Preserve those recordings. Qualify migration and rollback on compatible packages before release. Do not force playback or automatically resume.
4. The [checkpoint store](../src/maryport_checkpoint.rs) rewrites a full journal. Repeated snapshots clone accumulated events and states. Measure long sessions with checkpointing enabled before changing the persistence format. Profile synchronous local HTTP and disk latency separately from simulation ticks.
5. Linux x86-64 is the exercised host. Cargo defines one application configuration with no optional crate features. The [mandatory coverage job](verification.md#mandatory-coverage) instruments Rust on a pinned nightly. Figures include unit tests in the source modules and exclude external browser runs and separate release workloads. Prioritise untested HTTP timeout and signal-proof branches over an aggregate percentage target. Production builds stay on the pinned stable compiler. C, JavaScript, device firmware and physical behaviour require their own checks. Browser tests use a controlled transcript. Real microphones, private Studio recordings and Android hardware remain outside hosted regression.
