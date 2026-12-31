# Settings of the server

Everything the server reads from its environment. With `up.sh` all of it is in `deploy/.env`: change a line and run `up.sh` again. A value that is empty counts as not set.

If you start Zack with `up.sh`, only the first two tables matter to you.

## In `deploy/.env`

`up.sh` writes this file once and makes the secrets.

| Name | Default | What it does |
| --- | --- | --- |
| `ZACK_DOMAIN` | empty | The domain people open. Empty: only this computer |
| `ZACK_PORT` | `3000` | The port on this computer |
| `ZACK_NAME` | `zack` | The name of this Zack in Docker, and of its database. Do not change it later |
| `ZACK_IMAGE` | the latest release | Another image, or a fixed version such as `ghcr.io/duozokker/zack:1.0.0` |
| `DB_PASSWORD` | made at the first start | The password of the database. Do not change it |
| `ZACK_REQUEST_SECRET_KEY` | made at the first start | Opens every stored key. Change it only [step by step](host.md#change-the-vault-key) |
| `COMPOSE_PROFILES` | set by `up.sh` | Which containers run besides Zack and its database. Leave it to `up.sh` |

## What you can add

| Name | Default | What it does |
| --- | --- | --- |
| `SMTP_HOST`, `SMTP_FROM` | none | Your [mail server](host.md#email) and sender for sign-in codes, invitations and the morning mail. Takes precedence over Resend |
| `SMTP_PORT` | `587` | The port of your mail server |
| `SMTP_SECURITY` | `tls` on port 465, otherwise `starttls` | Start with TLS or require STARTTLS before sending anything private. Both check the certificate |
| `SMTP_USER`, `SMTP_PASSWORD` | none | Login for your mail server. Set both or neither |
| `RESEND_API_KEY`, `RESEND_FROM` | none | [Mail](host.md#email) through Resend when SMTP is unset. Without either service people use links |
| `ZACK_MAIL_DOMAIN`, `ZACK_MAIL_WEBHOOK_SECRET` | none | [Mails of customers](mail-in.md): the domain they arrive at, and the secret of Resend's webhook. It also needs `RESEND_API_KEY` |
| `ZACK_WEB_URL` | `http://web:7317` where Docker has 3.5 GB of memory or more, else empty | [Web access](host.md#web-access) for agents. Empty: none |
| `ZACK_WEB_TOKEN` | made by `up.sh` | The token for it |
| `ZACK_WEB_BROWSER` | empty | `1`: also [a browser for agents](host.md#a-browser-for-agents). It wants a server with 8 GB |
| `SONDE_FALLBACK_PROXY` | none | A proxy for sites that turn your server away |
| `SONDE_BRAVE_API_KEY` | none | Brave search, if the other search engines turn your server away |
| `ZACK_SLACK_SIGNING_SECRET`, `ZACK_SLACK_CLIENT_ID`, `ZACK_SLACK_CLIENT_SECRET` | none | [Slack](slack.md). All three are under **Basic Information** of your Slack app |
| `ZACK_SLACK_DELIVERY` | none, nothing is sent | Who gets messages in Slack: their IDs in Zack, separated by commas. `/slack` on your server shows everybody their own |
| `ZACK_GITHUB_WEBHOOK_SECRET` | none | Only for a webhook you set up by hand. [Connect GitHub](github.md) needs no setting |

Gmail, Google Drive and other [services](services.md) are set up in the browser. Notifications on phones need no setting.

## If you run the image yourself

`up.sh` sets these for you. See [Run the image yourself](DEPLOY.md).

| Name | Default | What it does |
| --- | --- | --- |
| `DATABASE_URL` | required | The login that serves requests, a member of the role `zack_runtime` |
| `MIGRATION_DATABASE_URL` | `DATABASE_URL` | The login that owns the database and changes its tables at the start |
| `ZACK_REQUEST_SECRET_KEY` | required | 32 random bytes in base64: `openssl rand -base64 32` |
| `ZACK_PUBLIC_ORIGIN` | `http://127.0.0.1:` and the port | The address people open. Outside this computer it has to start with `https://` |
| `PORT` | `3000` | The port the server listens on |
| `ZACK_BIND_ADDR` | all interfaces, or only `127.0.0.1` if the address people open is this computer | The IP address it listens on, with or without a port |
| `ZACK_TRUST_PROXY` | off | `1` says that a proxy with TLS is in front. Without it, requests from other machines get 403. Never set it if somebody can reach the server without that proxy |
| `ZACK_LOCAL_ONLY` | off | `1` says that the port is open on `127.0.0.1` only, as in `deploy/compose.yml`. Never set it if the port is open to the network |
| `ZACK_WORKSPACE_ID` | the one that has people | Only if the database holds several workspaces |
| `ZACK_KEY_EPOCH` | `1`, or `2` while a previous key is set | The number of the current vault key. Raise it with each new key |
| `ZACK_PREVIOUS_REQUEST_SECRET_KEY` | none | The vault key before the current one, only while you [change it](DEPLOY.md#change-the-vault-key) |
| `ZACK_SEARCH_MODEL_DIR` | `/app/model` | The folder of the [search model](DEPLOY.md#search-by-meaning). `off`: search by words only |
| `ZACK_SLACK_BOT_TOKEN` | none | Connects Slack with a token instead of the button at `/slack` |
| `ZACK_GITHUB_URL`, `ZACK_GITHUB_API_URL` | github.com | Another address for GitHub. Made for tests, not tried with GitHub Enterprise |
| `ZACK_RELEASE_BASE_URL`, `ZACK_RELEASE_PUBLIC_KEY` | set in the image | Where `/install.sh` and `/install.ps1` get the app, and the key that signed it |
| `ZACK_RELEASE_NOTARIZED` | off | `1` takes the note about the warning of macOS off `/download`. Only for a release that Apple has checked |
| `RUST_LOG` | `info,sqlx=warn` | How much the server logs |
| `MIGRATIONS_DIR`, `ZACK_COMMIT` | set in the image | Leave them |

Never set `ZACK_DEV_MODE` on a server. It prints sign-in codes and uses a vault key that everybody knows.

## On a person's computer

Nobody has to set these.

| Name | Default | What it does |
| --- | --- | --- |
| `ZACK_HOME` | `~/.config/zack`, on Windows `%APPDATA%\zack` | The folder where the app and `zack` keep their sign-in |
| `ZACK_BIN_DIR` | `~/.local/bin` | Where `install.sh` puts the command |
| `ZACK_NO_CONNECT` | off | `1`: the install line only installs and connects nothing |
