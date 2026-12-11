# Security policy

Report a vulnerability through [GitHub private vulnerability reporting](https://github.com/duozokker/zack/security/advisories/new), not in an issue. Please include:

- the version or commit you tested,
- what access an attacker needs,
- the steps to reproduce it, with test data,
- what an attacker could read or change.

Leave real credentials and personal information out of the report.

We handle reports for the current `main` branch and the latest desktop release. That covers the web app, sign-in, the REST API, the MCP server, the CLI, the desktop app and its installers, and the release workflow in this repository. Report problems in a dependency to its maintainers.

Test only against your own instance, for example the one `docker compose up` starts. The maintainers answer in the advisory and agree on a disclosure date with you there.
