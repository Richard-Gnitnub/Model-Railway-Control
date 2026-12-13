# Project guidance

- Start with the README, applicable requirements and the current project status. Run `./scripts/verify.sh` before reporting bootstrap verification.
- Keep the railway control model independent of operating rules, external protocols and AI providers. Treat these boundaries as design requirements during discovery.
- For a behaviour change, identify affected requirements, expected outcomes, invariants, rejection cases and evidence that could disprove the result. Review the complete change and retain test scope, candidate revision and skipped checks.
- Preserve failure evidence and accepted fixtures. Use an independent expected outcome for claims about railway behaviour.
- Use focused branches and pull requests. Keep credentials, host paths, private specifications and private validation material out of the public repository.
- Obtain owner acceptance before committing to an architecture, making a licensing decision beyond the bootstrap, exercising live layouts or publishing a beta. Use simulation for routine checks.
