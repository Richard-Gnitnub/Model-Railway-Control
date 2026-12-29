---
name: improve-codebase-architecture
description: Review architecture for costly change patterns and recommend a focused redesign.
---

Scope the review to the requested subsystem or a recurring change in Git
history. Trace one real edit across callers, state and tests. If a module
disappeared, which rules would each caller have to reconstruct? Drop
candidates where the change would only move code.

Use [codebase-design](../codebase-design/SKILL.md) to compare boundaries.
For each credible candidate, cite paths, draw the current and proposed
call paths, identify the rule that becomes easier to change and give a
test that could disprove the benefit. Flag any conflict with
[ADR-001](../../../docs/architecture/ADR-001.md). Rank by observed cost
and risk. Recommend one change or explain why none earns its cost.

For a chosen candidate, use [grilling](../grilling/SKILL.md) and
[domain-modeling](../domain-modeling/SKILL.md) to resolve open choices.
Stop at the recommendation pending the owner's architecture decision.
