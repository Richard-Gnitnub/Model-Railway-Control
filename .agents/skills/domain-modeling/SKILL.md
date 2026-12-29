---
name: domain-modeling
description: Clarify railway terminology, domain boundaries and the meaning of a proposed decision.
---

Start with the [control model](../../../docs/architecture/ADR-001.md)
and the guide that owns the behaviour. Find where the code or tests use the
term. Check it against a concrete case and a counterexample. A driver can
own the throttle while the interlocking still refuses a competing route.

Name the actor, resource, observation and time. Distinguish a request from
its acknowledgement and from observed proof. If two records disagree,
show the conflict and keep the term unsettled pending an owner decision.

When documentation is requested, record each agreed meaning in its
existing home and link to it elsewhere. Propose a decision record only
for a consequential trade-off that future readers would otherwise miss.
Preserve accepted decisions and their history. Seek owner approval for
architecture and requirement changes.
