---
name: codebase-design
description: Design or compare a module interface, its dependencies and observable tests.
---

Name the caller's job, the invariant and one refusal. Show the smallest
call that achieves the job, the data the caller must already know and
what it can observe when the request fails. Include ordering and retry
rules that callers would otherwise have to guess.

When a boundary is unclear, sketch two distinct interfaces for the same
success and failure cases. Compare how many callers must change when a
rule changes, where state lives and how to exercise it with virtual input.
Prefer the interface that hides the most real complexity at the lowest
cost to callers.

For example, a cab can submit an intent and display its outcome. Only the
[authoritative writer](../../../docs/architecture/ADR-001.md) can grant
movement. Keep I/O in adapters. Test the public decision and retained
locks with independent expectations. Preserve existing regression cases.
