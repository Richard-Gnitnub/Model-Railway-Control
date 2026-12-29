---
name: pr
description: Draft or revise a pull request title and description, including evidence and merge risk.
---

Read the actual diff and commits from the merge base. Confirm the issue,
target branch and submitted head. For an unpushed draft, mark unavailable
evidence explicitly. Keep the description useful to a railway reviewer.

- **Change.** Lead with the observable result and requirement. Show the
  shortest before and after example that explains it, such as a request
  refused with all route locks retained.
- **Evidence.** Link the reproducer and [Actions runs](../../../docs/verification.md#verify).
  Distinguish the PR head from the tested merge commit and tree. Give
  check scope, failures, skips and outstanding limits. Separate simulation
  from any physical results.
- **Risk.** Identify affected callers, persistent state and reversibility.
  Say what would make rollback difficult or require owner review.

Exclude private material. Return draft text unless publication was requested.
For an authorised revision, preserve unrelated edits and recheck the head.
Drafting neither changes issue state nor authorises a merge.
