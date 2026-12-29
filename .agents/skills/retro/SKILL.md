---
name: retro
description: Run a retrospective on a coding session and propose improvements backed by evidence.
---

Reconstruct the requested session from its decisions, diff, failed and
passing runs and review comments. Separate observed errors from guesses.
For each recurring problem, identify the earliest point when the evidence
could have changed the outcome. Check whether an existing check was
missing, skipped or too weak.

Choose the smallest durable correction. For example, if a forged release
escaped a checker, propose an independent rejection test. If an agent
missed an existing rule, use [writing-for-agents](../writing-for-agents/SKILL.md)
to improve the pointer at the decision point instead of repeating the rule.

Return the highest-value proposals, each with a source, affected file or
workflow, cost and a way to show the problem is fixed. Keep private session
details out of public records. Stop at proposals unless edits were requested.
