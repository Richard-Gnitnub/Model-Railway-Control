---
name: diagnosing-bugs
description: Investigate a failure, intermittent bug or performance regression whose cause is unclear.
---

Pin the affected revision and the exact symptom. Start with the failing
Actions run or a replay that can expose the same error. Use synthetic inputs
where the original evidence is private. Keep secrets and private traces out
of commits, logs and reports.

1. Reproduce in GitHub Actions. Reduce the scenario one input at a time while
   preserving the failure. For intermittent faults, record the failure rate
   and conditions. For slowdowns, compare the same workload and runner class.
2. Find the first point where observations diverge from the expected result.
   For each plausible cause, predict an observation that would rule it out.
   Change one variable per comparison. Use only the diagnostics needed to
   distinguish the predictions.
3. If evidence is insufficient, report the missing observation and which
   explanations remain possible. When a fix is in scope, keep the reproducer
   as a regression and remove temporary probes. Check both the reduced case
   and the original scenario in Actions, recording any remaining gap.
