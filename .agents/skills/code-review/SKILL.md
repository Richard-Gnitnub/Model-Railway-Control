---
name: code-review
description: Review a pull request, branch or work in progress against its intended behaviour and repository rules.
---

Identify the requested base and candidate. For a pull request, inspect the
full change from the merge base. For local work, account for staged, unstaged
and relevant untracked files. Report an unresolved base or empty change
before drawing conclusions.

Review the same change in two passes.

- **Behaviour.** Trace the request through callers, observable results and
  failure paths. Look for omissions, unintended changes and a case that
  could break an invariant while the tests still pass. If the requirement
  is missing, identify what cannot be judged.
- **Repository rules.** Check applicable decisions and contribution rules.
  Match Actions evidence to the tested revision, including any merge
  candidate. Flag lost checks, private material or missing approvals without
  reproducing sensitive content.

Lead with concrete findings by impact. Give each a location, triggering
condition and consequence. Separate unverified risks from observed defects.
If there are no findings, state the scope and any gaps in coverage.
