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
- Use [GitHub Issues](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues) as the backlog.
  Name work in plain English. Use the issue title and link in plans, updates
  and handoffs. Let GitHub number the work. Keep existing identifiers for
  test results, equipment, drawings and approved records.
- Use `$to-spec` for one outcome, its visible result and what would disprove it.
  Use `$to-tickets` for independently checkable sub-issues. Mark real blockers
  in GitHub. Check for existing work and follow the [publication rules](.agents/skills/to-spec/references/github-issues.md).
- Start with the approved specification and check its open tickets and blockers.
  For an authorised change, use `$implement` on one ready ticket. Link the
  ticket in the PR with the exact commit, run evidence, limits and follow-up
  defects. A ticket alone grants no authority to act.
- Use the [roadmap](docs/ROADMAP.md) for demonstration goals. Record a verified
  outcome in [progress](docs/PROGRESS.md) with its issue, guide and regression
  tests. Keep the live task list and dependencies in GitHub.
- Keep operating instructions with their topic in `docs/`. Record accepted
  architecture decisions in [architecture](docs/architecture/README.md).
  Keep private bench records outside this repository.

### Check the backlog on demand

Open **Actions**, select **Backlog membership report** and choose **Run
workflow** on `main`. Supply the approved public issue numbers for one
specification and its tickets. For example, `86=147,148,149` checks the
[Maryport announcements](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues/86)
breakdown. Enter numbers only. Workflow inputs and summaries are public.

Read the run summary. The check compares those expectations with open and
closed issues and their native sub-issue links. It excludes pull requests.
Check suggested corrections against the approved work before changing any
link. Review standalone issues individually. An incomplete report retains
verified links and identifies affected reads or disputed parents. Follow the
correction beside each finding and rerun before assuming a ticket is detached.
A green workflow means only that the report ran.

The report is advisory. Each run reads GitHub afresh. It does not edit
issues or store another backlog. Membership alone cannot establish readiness
or requirement coverage.
