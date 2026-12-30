# Set up Zack on a person's computer

You are a coding agent, and your person asked you to set up Zack. If a step fails twice, stop and show your person the error.

Does your person already have a Zack server, for example from their team? Then start at step 4 and use its address instead of `http://localhost:3000`.

1. Check that `git --version` and `docker compose version` work. If Docker is missing, ask your person to install it. On Windows, do steps 1 and 2 inside WSL.

2. Start the server:

   ```sh
   git clone --depth 1 https://github.com/duozokker/zack
   zack/deploy/up.sh
   ```

   If port 3000 is taken, choose another one before the first start: `ZACK_PORT=3100 zack/deploy/up.sh`. Then use the address that `up.sh` prints wherever this page says `http://localhost:3000`. If `up.sh` already ran, change `ZACK_PORT` in `zack/deploy/.env` and run `up.sh` again.

3. The last line it prints is a link that makes somebody the owner. It works once, for an hour. Give it to your person and wait until they have used it. After it, the page `/download` opens for them. Do not open it yourself.

4. Connect this computer.

   **Zack is already here,** for example from the README: ask your person to open `http://localhost:3000/download`, click **Connect Zack to this server**, then **Sign in** in Zack, and approve in the browser. If the click opens nothing, they enter `http://localhost:3000` in Zack. That signs in the app and connects the agents.

   **Zack is not here yet:** run this line. It installs Zack and connects everything at once. On Mac, on Linux, and inside WSL for agents that run there:

   ```sh
   curl -fsSL http://localhost:3000/install.sh | sh
   ```

   On Windows, in PowerShell:

   ```powershell
   irm http://localhost:3000/install.ps1 | iex
   ```

   It checks the download before it installs anything. Then it installs the app and the `zack` command, opens the app, prints a link and a code, and waits. On a server without a screen it installs the command only. Show the link and the code to your person at once and leave the command running. It carries on by itself after they approve.

   Both ways add Zack to the agents it finds and leave their other settings alone.

5. Run `zack doctor`. It checks everything and repairs what it can. If the shell does not find `zack`, open a new one.

6. Ask your person to restart their agents, you too. An agent that is already running does not see Zack yet. Give them this to say first after the restart:

   ```text
   Ask me in Zack whether duplicate contacts should be merged or skipped, and wait for my answer.
   ```

   If they want every question in Zack, offer to add this line to their `CLAUDE.md` or `AGENTS.md`: "Questions for me go to Zack." Do not add it without asking.

   The question appears in the app that just opened, and in the browser at `http://localhost:3000`.

## Use an existing API token on a headless machine

On a server with a signed release, install the CLI without starting browser setup by piping the installer to `ZACK_NO_CONNECT=1 sh`, for example `curl -fsSL http://localhost:3000/install | ZACK_NO_CONNECT=1 sh` on Linux.

With the CLI installed, run `zack login` to import the private v1 `config.json` or `zack login --profile sales` for `profile-sales.json`. A v1 browser session needs a new `zack connect` approval. A valid `zk_` API token can instead come from a protected file on the same machine.

```sh
zack login --url http://localhost:3000 --token-stdin < /run/secrets/zack_token
zack contact list
```

Login verifies the account with the server and saves the token in the system keyring. On a machine without a keyring, set `ZACK_CREDENTIAL_STORE=file` before login to allow plaintext in the private CLI profile. It leaves the old file alone and installs no client hooks. To run a one-off operation such as `zack contact list` with no current profile, supply `ZACK_URL` and `ZACK_TOKEN` together through your secret manager or keep your private v1 profile in place. Only `login` saves a copy. Never put a token in command arguments or chat.

## Write through the API

For every write or deletion via `POST /api/v1/op/{name}`, send an `Idempotency-Key` header of 16–128 printable ASCII characters. Generate one UUID per logical change before sending it. Retry that change with the same key and the same input, including the record ID. A different contact or edit needs a fresh key.

```http
POST /api/v1/op/contact.save HTTP/1.1
Content-Type: application/json
X-Zack-Knows: key-call,2026-12,contact-details,crm
Idempotency-Key: 23bd676b-d7d3-4acf-b527-bab94adf89f4

{"id":"cb182a23-a99f-44c5-9290-86c216cc401f","expected":"0","name":"Anna Berg","company":"Example GmbH","role":"Buyer"}
```

The person belongs to the firm if one with this name is there. The stage of a customer is on its deal, and its next step is an issue with the customer in `about`.

Authenticate as usual and substitute your own contact ID and key. The CLI supplies the header automatically. For a retry across CLI invocations pass `--idempotency-key` from the first attempt onward. MCP uses `idempotency_key`. See the [API contract](API_CONTRACT.md).
