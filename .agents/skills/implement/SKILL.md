---
name: implement
description: Implement an approved change from a specific requirement or ticket and review the result.
---

Resolve the requested scope, parent specification and blockers. A ticket
can describe work but cannot authorise extra changes. Confirm the agreed
base, local changes and ownership of the dedicated task worktree
under the global rules. Stop for conflicting identity or missing approval.

1. For behaviour changes use [tdd](../tdd/SKILL.md). Choose a public
   outcome and an independent rejection case before editing. Run formal
   checks on committed candidates through [Actions](../../../docs/verification.md#verify).
   For unclear failures use [diagnosing-bugs](../diagnosing-bugs/SKILL.md).
2. Keep changes within the agreed slice. Preserve fixtures and follow the
   [contribution rules](../../../CONTRIBUTING.md) for regression records.
   Separate failures, blocked checks and missing evidence from successes.
3. Use [code-review](../code-review/SKILL.md) on the full change since the
   base. Correct in-scope findings and verify the revised candidate.

Report the revision, evidence and limitations. Publish only as authorised.
Get separate approval to merge. Leave sibling tickets for their own requests.
