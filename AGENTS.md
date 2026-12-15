# Project guidance

- Start with the README, applicable requirements and the current project status. Run `./scripts/verify.sh` from a committed checkout before reporting verification.
- Keep the railway control model independent of operating rules, external protocols and AI providers. Follow the accepted architecture in `docs/architecture/ADR-001.md`.
- For a behaviour change, identify affected requirements, expected outcomes, invariants, rejection cases and evidence that could disprove the result. Review the complete change and retain test scope, candidate revision and skipped checks.
- Preserve failure evidence and accepted fixtures. Use an independent expected outcome for claims about railway behaviour.
- Use focused branches and pull requests. Keep credentials, host paths, private specifications and private validation material out of the public repository.
- Obtain owner acceptance before committing to an architecture, making a licensing decision beyond the bootstrap, exercising live layouts or publishing a beta. Use simulation for routine checks.

## Mandatory agent operating mode

**Caveman Ultra is always enabled within this repository.**

All AI agents must explicitly activate `$caveman ultra` at the beginning of every session and task, including new sessions, resumed sessions, delegated tasks and code reviews.

This instruction applies throughout the repository, including all Rust crates, supporting tools, documentation, workflows and tests.

Minimise token consumption, repetitive analysis, unnecessary context loading and duplicated work.

Token efficiency must never compromise code quality, engineering assurance, functional correctness, security, documentation or regression testing.

If the skill is unavailable, report the limitation and apply equivalent token-efficient working practices.

## Verification and standing authority

- Run all formal compilation, formatting checks, analysis, testing, validation, qualification and regression through GitHub Actions. The committed checkout for `./scripts/verify.sh` above is the Actions checkout. Use the workstation for inspection, editing and Git operations.
- Routine development, defect correction, regression testing and CI execution within agreed scope are authorised. Use focused pull requests. Preserve branch protection, mandatory checks and security controls. Never bypass a failure or publish an unverified release.
- Obtain owner approval for changes to scope, architecture, licensing, hardware spending, operational safeguards or established requirements. The live layout and beta approvals above still apply. Keep physical testing separate from simulation and use an approved self-hosted Actions runner for hardware qualification.
- Diff revised instructions against the preceding approved version. Record additions, changes, removals and conflicts. Preserve requirements unless the owner authorises a change. Link each material change to its requirement, independent regression evidence, exact tested revision and outstanding limitations. Add a permanent regression for each confirmed defect where feasible.
