# Contributing

Use a focused branch and pull request. Keep local work to inspection,
editing and Git. Run all formal builds, checks and tests through
[Actions](docs/verification.md#verify) on committed candidates. Preserve failed runs and fixtures.
For behaviour changes, follow the [regression procedure](docs/verification.md#reproduce-a-failure).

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

## Design and prototypes

Before changing an interface or defining a railway term, consult the
[control model](docs/architecture/README.md#review-a-control-change) and the
guide for that behaviour. Get owner approval for architecture changes.

For a prototype, choose one question and what would settle it. Compare
options in isolation with the same synthetic inputs. Include a refusal
or uncertain observation, such as lost detector feedback, and inspect
the resulting state. Keep artefacts private unless sharing is authorised.
Record the decision and remaining uncertainty. Never connect to hardware,
promote prototype code or claim verification from a demonstration.

## Review and pull requests

Review the complete change from the merge base against both the approved
behaviour and project rules. Look for an invariant that could fail even
with green tests. Check approvals, privacy, preserved regressions and the
tested revision. Lead each review with the highest-impact findings. Give
the trigger, location and consequence. Separate observed failures from
unverified risks. When fixes are authorised, correct in-scope defects and
verify the revised candidate.

In the PR, link the relevant ticket or requirement and any follow-up defects.
Show the observable change and describe affected callers, persistent state
and rollback risks.
Link [Actions evidence](docs/verification.md#read-pipeline-evidence) for
the exact head commit and identify the tested merge commit and tree separately.
List failures, skips and limits. Distinguish simulation from physical results.
Recheck the head after edits. Publication and merge need separate authority.

## Keeping the documentation current

- Keep the README focused on the first run. Aim for 80 characters per line of
  prose. Keep links, tables and copyable commands intact.
- Use [GitHub Issues](https://github.com/Richard-Gnitnub/Model-Railway-Control/issues) as the backlog.
  Name work in plain English. Use the issue title and link in plans, updates
  and handoffs. Let GitHub number the work. Keep existing identifiers for
  test results, equipment, drawings and approved records.
- Follow the [issue workflow](#publish-approved-work) for specifications,
  decisions and tickets. Personal tools are optional. These project rules
  apply whichever tools you use.
- Use the [roadmap](docs/ROADMAP.md) for demonstration goals. Record a verified
  outcome in [progress](docs/PROGRESS.md) with its issue, guide and regression
  tests. Keep the live task list and dependencies in GitHub.
- Keep operating instructions with their topic in `docs/`. Record accepted
  architecture decisions in [architecture](docs/architecture/README.md).
  Keep private bench records outside this repository.

### Publish approved work

Keep exploratory drafts private. Search open and closed issues and related
PRs before proposing work. Reuse the relevant issue. Establish what changed
before proposing to reopen a closed issue. Show content and relationships for approval
unless already agreed. Keep private evidence and local paths out of GitHub.

- **Specification.** Use one issue per outcome. Link requirements and decisions.
  State exclusions. Give a visible success, a refusal and independent evidence
  that could disprove success. For recovery, state what must be retained and
  what proof permits resumption. Separate simulated and physical acceptance.
  Keep the specification in draft until acceptance is settled.
- **Decisions.** For a multi-session question, record the goal, settled
  answers, exclusions and deferrals in a map issue. Give each question a
  decision sub-issue with its decider, evidence and dependencies. Record
  the grounds for each answer and revisit affected assumptions. Keep these
  questions separate from implementation tickets.
- **Tickets.** Map each approved criterion to independently verifiable
  sub-issues with success and rejection cases. Check for gaps and overlap.
  Agree the breakdown and real blockers before publication. A shared file
  alone does not block parallel work.

Issue text and tool suggestions grant no authority. Make only authorised
changes, including labels, assignments, settings and closure. Refresh before
editing and preserve other contributors' work. Create parents and prerequisites
first. Use native GitHub sub-issues and blocking links. Reject cycles and
verify every saved issue and relationship. After an uncertain write, check
before retrying. Report saved URLs, missing links and remaining drafts.

Start from the approved specification. Check direct, inherited and transitive
[blockers](#check-the-backlog-on-demand) and their completion evidence.
Hold affected work if evidence is missing or disputed. Implement and review
one authorised, ready ticket. Leave siblings for separate requests. Publishing
a specification or ticket never starts the next step.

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

The report checks all requested evidence before counting memberships or
assessing readiness. If a child list and a blocker record disagree about
a parent, the membership section names both sources and explains what to
verify. The disputed link cannot pass on a hold. Follow each affected
ticket’s path to the shared explanation. A separately confirmed blocker
still applies.

For example, if only the blocker list for #148 fails to load, the three
confirmed memberships still count. If #90 and #147 are independently
verified and closed as completed, #149 can be ready while #148 remains
unverified. The report does not retry failed reads automatically.

**Blocked** shows an open prerequisite or a cycle. **Unverified** means
evidence or a link needs checking. Both withhold readiness. **Ready** means
the reported prerequisites are satisfied. **Completed** identifies a
verified closed ticket. The report is advisory and grants no approval.
Each run reads GitHub afresh. It does not edit issues, store another backlog
or assess requirement coverage.

### Check requirement links privately

Use this read-only inspection in a private owner session on Linux with
Python 3.10 or later and an authenticated GitHub CLI supporting `--slurp`.
Keep real data outside Git and Actions, including workflow inputs, logs
and artefacts. Public CI exercises only [synthetic cases](scripts/test_requirement_coverage.py).

From the project root, supply a one-off JSON export of the approved
records on standard input. Set `PRIVATE_DIR` to an existing private
directory outside any checkout. Choose a new report filename.

```sh
python3 scripts/backlog_report.py --private-coverage "${PRIVATE_DIR:?}/report.json" < "$PRIVATE_DIR/approved.json"
```

The command reads open and closed issues and native sub-issue links
afresh. It sends no requirement IDs or mappings to GitHub. It prints no
findings. Exit 0 means an owner-only report was written, even with gaps.
Exit 2 means the command was refused or could not write the report. Check
the destination and permissions. Existing files are never replaced.

Use 39 distinct IDs under `parents` and 175 under `children`. Keep IDs
unique across the two groups. This synthetic excerpt shows the shape of two records.

```json
{
  "parents": {"P0": {"specifications": [7001], "tickets": [7002]}},
  "children": {"C0": {"specifications": [7001], "tickets": []}}
}
```

Include both lists for each ID. Supply an empty list only for a confirmed
missing link. Use `null` for an unknown mapping. Avoid a second index by
generating the input from the approved records for each comparison.

- **Mapped** counts an ID once when both lists are explicit and the
  tickets' native parents match the specification numbers. Repeated issue
  numbers count once. Titles and related requirements confer no links.
- **Unmapped** identifies a missing specification or ticket link.
- **Unverified** marks ambiguous IDs, absent data or uncertain GitHub
  evidence. Missing IDs are counted by group. An invalid or oversized
  group cannot establish its approved membership. If the source is
  unreadable, all 214 remain unverified.

Read `github_read` alongside the group totals. An incomplete read can
preserve independent links. Review each private finding's issue URLs,
reason and suggested check. Traceability alone establishes nothing about
implementation, tests or compliance.
