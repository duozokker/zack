# Security policy

Report a vulnerability through [GitHub private vulnerability reporting](https://github.com/duozokker/zack/security/advisories/new), not in an issue. Please include:

- the version or commit you tested,
- what access an attacker needs,
- the steps to reproduce it, with test data,
- what an attacker could read or change.

Leave real credentials and personal information out of the report.

We handle reports for the current `main` branch and the latest desktop release. That covers the web app, sign-in, the REST API, the MCP server, the CLI, the desktop app and its installers, and the release workflow in this repository. Report problems in a dependency to its maintainers.

## Sign-ins on a computer

`zack` and the app keep their sign-ins as files with mode 0600 in a folder with mode 0700, `~/.config/zack`. Other users of the computer cannot read them. Every program that runs as the same user can, also a coding agent, and with the file of the app it can act as the person. That is how most command line tools keep a sign-in, and a report about it is not news to us. We will use the keychain of the Mac once the app is signed with an Apple Developer ID, because without one the Mac asks for the password after every update.

`zack disconnect` ends the sign-ins of a computer at the server, so a copied file stops working too. You can also sign a computer or an agent out from anywhere, on the start page of your server.

Test only against your own instance, for example the one `docker compose up` starts. The maintainers answer in the advisory and agree on a disclosure date with you there.
