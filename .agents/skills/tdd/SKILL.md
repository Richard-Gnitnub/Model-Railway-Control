---
name: tdd
description: Use test-driven development for a feature or bug fix, one observable behaviour at a time.
---

Choose an interface that exposes the promised outcome. Derive the expected
result from a requirement or an independently worked example. Identify what
must stay true when the request is refused.

1. Write the smallest test that distinguishes the missing behaviour. Confirm
   in GitHub Actions that the assertion fails for the intended reason. A
   missing fixture, build error or skipped test leaves that evidence open.
2. Make the smallest change that satisfies the case. Confirm in Actions that
   the same test now passes with its original expectation.
3. Repeat for the next case. Include a plausible invalid input and check for
   unintended effects. For example, a refused route must leave existing locks
   intact even if the refusal message looks correct.

Use the [regression records](../../../docs/verification.md#regression-records)
to connect the cases and replay. Keep both run links and tested revisions.
