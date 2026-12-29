---
name: to-tickets
description: Split an agreed specification into verifiable GitHub tickets and real blocking dependencies.
---

Identify the approved parent and read the
[GitHub Issues guidance](../to-spec/references/github-issues.md). Check
that every proposed ticket serves an agreed acceptance criterion.

Draft small, end-to-end outcomes. Give each a title, parent, observable
change, passing and rejection cases, evidence and prerequisites. A shared
file or a preferred order alone is not a blocker. For example, independent
cab and display checks can proceed together once the shared input is fixed.

For a mechanical migration that cannot land in end-to-end slices, add
the compatible form first, migrate callers in batches and retire the old
form only after every caller has moved. Preserve regression coverage.

Show the proposed breakdown and which tickets can start now. Confirm
scope and dependencies before publication unless already agreed. Return
the links or drafts and any unresolved blockers. Leave execution to a
separate request.
