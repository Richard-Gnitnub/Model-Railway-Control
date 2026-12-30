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
breakdown. Workflow inputs and summaries are public. Enter only public issue
numbers and the separators shown here.

For ticket readiness, supply the **blockers** you expect for this specification
and its tickets. Write each pair as `issue=prerequisite`, separated by spaces.
Repeat the issue for multiple prerequisites. Use `none` for an approved
breakdown with no blockers. A blank field checks membership only.

For example, `86=90 147=90 148=147 149=147` means that #90 holds both #86
and #147. The parent passes its hold to all three tickets. In the report
an arrow points from work to its prerequisite. A missing direct link from
#147 to #90 still needs repair even when the parent holds #147.

In **verified**, enter only outcomes you have independently checked against
the approved work for this run. Leave it blank if none are verified. GitHub
must also show each prerequisite closed as completed. In the example,
`90` releases #147 once completed. With both completed, `90,147` lets #148
and #149 start in parallel. Never paste evidence or credentials here.

Read the run summary. The check compares those expectations with open and
closed issues and their native sub-issue links. It excludes pull requests.
Check suggested corrections against the approved work before changing any
link. Review standalone issues individually. An incomplete report retains
verified links and identifies affected reads or disputed parents. Follow the
correction beside each finding and rerun before assuming a ticket is detached.
A green workflow means only that the report ran.

**Blocked** shows an open prerequisite or a cycle. **Unverified** means
evidence or a link needs checking. Both withhold readiness. **Ready** means
the reported prerequisites are satisfied. **Completed** identifies a
verified closed ticket. The report is advisory and grants no approval.
Each run reads GitHub afresh. It does not edit issues, store another backlog
or assess requirement coverage.
