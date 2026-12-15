# Contributing

Use a focused branch and pull request. Describe the behaviour or requirement affected, the checks you ran and any failure case or environment you could not exercise. Push the committed candidate and use [GitHub Actions](.github/workflows/bootstrap.yml) for all formal builds, checks and tests. Link the run and tested revision in the PR. The workflow runs `./scripts/verify.sh` on the committed checkout. Preserve failed runs and existing fixtures. Add a regression for the failure before changing the behaviour where practical.

For each feature or confirmed defect, append a record to the
[behaviour register](scripts/behaviours.json). Name a passing case, a
rejection case and the relevant deterministic replay. Include the reproducer
for a defect. Use exact test IDs. Preserve existing cases and fixtures.
Reviewers check the assertions and the [coverage report](docs/verification.md#mandatory-coverage).
Classify new interlocking and recovery files in the policy when adding them.
Record any proposed reduction, its justification and owner decision in a
separate policy review. There is no per-PR override.

For display changes, exercise the documented launch and check existing controls
alongside the new behaviour. Keep [the browser regression list](scripts/required-browser-tests.txt)
in step with the Playwright cases. Actions checks the suite and title of each
required case, so an unrelated passing test cannot mask a lost check.

Keep test inputs, credentials, workstation details and unpublished research out of commits unless they are suitable for public distribution. Before importing third-party material, record its source, version, licence and attribution and obtain review of the proposed use.

Use the [security policy](SECURITY.md) for sensitive vulnerability reports.

## Keeping the documentation current

- Keep the README focused on the first run. Aim for 80 characters per line of
  prose. Keep links, tables and copyable commands intact.
- Record each planned outcome once in the [roadmap](docs/ROADMAP.md). Include a
  visible result and the failure that should prevent it. Link any tracking issue.
- When the outcome passes, move it into the [progress table](docs/PROGRESS.md).
  Link the operator guide and regression tests. Put exact commits, run evidence,
  limitations and follow-up defects in the pull request.
- Keep operating instructions with their topic in `docs/`. Record accepted
  architecture decisions in [architecture](docs/architecture/README.md).
  Keep private bench records outside this repository.
