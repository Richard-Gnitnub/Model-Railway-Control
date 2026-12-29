---
name: to-spec
description: Turn settled decisions into a reviewable specification for one GitHub issue.
---

Read the agreed decisions, affected requirements and current behaviour.
Follow the [GitHub Issues guidance](references/github-issues.md) before
drafting or publishing. Keep one specification per agreed outcome.

- Describe the operator's problem, intended behaviour, exclusions and
  relevant requirements. Link existing decisions. Identify any new
  approval needed rather than presenting a proposal as settled.
- Name the observable boundary and invariants. Give a passing case, a
  refusal and an independent observation that would disprove success.
  For recovery, include state retained during failure and proof required
  before resumption. Distinguish simulation from physical qualification.
- If an unresolved choice changes acceptance, flag it and keep the
  specification in draft. Otherwise return the draft or verified issue URL.

Keep implementation tasks separate. Publishing a specification does not
start ticket creation or development.
