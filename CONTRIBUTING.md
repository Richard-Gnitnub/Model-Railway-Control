# Contributing

Use a focused branch and pull request. Describe the behaviour or requirement affected, the checks you ran and any failure case or environment you could not exercise. Push the committed candidate and use [GitHub Actions](.github/workflows/bootstrap.yml) for all formal builds, checks and tests. Link the run and tested revision in the PR. The workflow runs `./scripts/verify.sh` on the committed checkout. Preserve failed runs and existing fixtures. Add a regression for the failure before changing the behaviour where practical.

Keep test inputs, credentials, workstation details and unpublished research out of commits unless they are suitable for public distribution. Before importing third-party material, record its source, version, licence and attribution and obtain review of the proposed use.

Use the [security policy](SECURITY.md) for sensitive vulnerability reports.
