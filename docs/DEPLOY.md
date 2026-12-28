# Deploy Zack v2 and cut over from v1

One container plus Postgres. Migrations run at startup, then `GET /api/health` answers 200. State lives in Postgres only, so the service needs no volume. Run exactly one replica: live hints stay inside the process.

Zack v2 is live. The production import has run. The [v1 cutover](#cutover) below records the original procedure for installations still on v1.

## V2 backup and recovery

Use matching PostgreSQL tools (18 for production), an owner login with BYPASSRLS and libpq environment variables or a service file. Keep passwords out of command arguments. Set `REPO` to the absolute path of this checkout and `BACKUP_DIR` to an existing private directory. Set `SOURCE` and `EMPTY_TARGET` to the database names. These commands work from any directory.

1. Schedule a daily backup to a private directory. Copy the dump and checksum off-host together. Keep the matching vault roots and key epochs separately for the lifetime of each backup.

   ```sh
   DUMP="$BACKUP_DIR/zack-$(date -u +%Y%m%dT%H%M%SZ).dump"
   PGDATABASE="$SOURCE" "$REPO/scripts/backup-v2.sh" "$DUMP"
   ```

2. Stop writes and keep the original database. Create an empty, offline target with the same extensions available and the same roles, including `zack_runtime`. Set `DUMP` to the absolute path of the copied dump. Its `.sha256` file must be next to it. The restore refuses user tables, views and sequences in any schema.

   ```sh
   PGDATABASE="$EMPTY_TARGET" "$REPO/scripts/restore-v2.sh" "$DUMP"
   ```

   The command verifies the checksum and restores data and grants, rotates the access epoch and advances the restore counter in one transaction. For a provider snapshot, run `psql -X -1 -v ON_ERROR_STOP=1 -d "$EMPTY_TARGET" -f "$REPO/scripts/restore-epoch.sql"` before allowing any client to reconnect. Never reuse the old epoch or restore counter. A client may have seen writes beyond the backup and the same sequence numbers can later mean different writes. A changed epoch returns HTTP 410 `cursor_expired`, which makes clients load a new snapshot.

3. Check workspace IDs and row counts. Point both database URLs at the restored database and use the matching vault configuration. Start a single isolated server with public traffic still blocked. Verify its startup key check and health response.

4. A restore also rolls back sign-ins and revocations. On the isolated server, revoke again any API tokens, sessions and device grants revoked since the backup. Confirm that revoked credentials no longer work. With a valid installation, verify that an old checkpoint gets HTTP 410 and a fresh sync completes. An edit that supplies a pre-restore `If-Zack-Restore` value must also get 410 unless its receipt already exists.

5. Reopen traffic only after these checks pass. Devices that renewed since the backup can see `invalid_grant`. Have everyone reconnect and check for unsent edits before replaying them. Older clients without the restore header can still overwrite a revision that was reused. Rehearse regularly.

## Runtime database limits

Slot waits, lock waits and individual statements each have a 14-second limit. The usual operation deadline is 15 seconds across the work. Health uses one extra runtime connection with a three-second probe deadline. Sync keeps its 30-second budget across statements. A dropped query has 150 ms to drain before its connection closes. PostgreSQL checks for disconnected clients every 100 ms on supported systems. Migrations and offline root maintenance run separately.

## Variables

Names only. `BETTER_AUTH_URL`, `SLACK_*` and the other v1 names are **not** read by v2.

| v2 name | Needed | Source |
|---|---|---|
| `DATABASE_URL` | yes | Runtime login, a member of `zack_runtime` |
| `MIGRATION_DATABASE_URL` | yes | Owner login of the v2 database. Without it `DATABASE_URL` also migrates |
| `ZACK_REQUEST_SECRET_KEY` | yes | **The same value as in v1**, or no stored key can be read |
| `ZACK_PUBLIC_ORIGIN` | yes | `https://` origin people use. Replaces `BETTER_AUTH_URL` |
| `ZACK_PREVIOUS_REQUEST_SECRET_KEY` | only during a rotation in v2 | The key before the current one. **Leave it unset for the import**, see [Vault keys](#vault-keys) |
| `ZACK_KEY_EPOCH` | from the first rotation in v2 on | Number of the current key. Default 1, or 2 while a previous key is set. Keep it after the previous key is gone |
| `ZACK_WORKSPACE_ID` | yes with the runtime login | The imported workspace. Row security hides the list of workspaces, so without it the hourly sweep cannot run. The [vault key check](#vault-keys) at startup and `--rewrap-root` work on this workspace. A value that is not a UUID stops the start |
| `ZACK_TRUST_PROXY` | yes on Railway | `1` confirms that a TLS proxy is in front. Without it every request from another machine gets 403, except the health check. Never set it on a server that is reachable without that proxy |
| `ZACK_BIND_ADDR` | in a container with a `localhost` origin | IP address to listen on, with or without a port. Default: all interfaces, but only `127.0.0.1` when `ZACK_PUBLIC_ORIGIN` is a loopback address or missing. `docker-compose.yml` sets `0.0.0.0` |
| `RESEND_API_KEY`, `RESEND_FROM` | yes | Same as v1. Nobody can sign in without mail |
| `PORT` | set by Railway | Default 3000 |
| `ZACK_SLACK_SIGNING_SECRET`, `ZACK_SLACK_CLIENT_ID` | for Slack | v1: `SLACK_SIGNING_SECRET` |
| `ZACK_GITHUB_WEBHOOK_SECRET` | for GitHub | new |
| `ZACK_RELEASE_BASE_URL`, `ZACK_RELEASE_PUBLIC_KEY` | for `/install.sh` | See [Desktop and CLI releases](#desktop-and-cli-releases) |
| `RUST_LOG` | no | Default `info,sqlx=warn` |

The image sets `MIGRATIONS_DIR` and `ZACK_COMMIT`. Never set `ZACK_DEV_MODE` on a server: it prints sign-in codes and allows a public vault key.

### Vault keys

Every stored value carries the epoch of the key that sealed it.

- The import opens v1 values with the v1 key, or the one before it, and seals all of them with `ZACK_REQUEST_SECRET_KEY` as epoch 1. The v2 server therefore has to start with that key alone. With `ZACK_PREVIOUS_REQUEST_SECRET_KEY` set, it would look for epoch 1 under the wrong key and could not read any imported value.
- **The server checks its keys before it listens.** After the migrations it compares every stored key version and every one-use value that can still be received with the configured keys. If one needs an epoch that is not configured, or the key configured for an epoch does not open what is stored under it, the start fails with an error that names only the epoch. The check covers `ZACK_WORKSPACE_ID`, or every workspace the migration login can see when that is unset. If values are stored but no workspace can be found, the start fails too.

To rotate, and to retire the old key:

1. Set the new key as `ZACK_REQUEST_SECRET_KEY`, the old one as `ZACK_PREVIOUS_REQUEST_SECRET_KEY`, and raise `ZACK_KEY_EPOCH` by one (`2` the first time). Restart. New values use the new key, old ones still open.
2. Once no server with the old settings is running, run this in the container, with the same variables:

   ```sh
   zack-server --rewrap-root   # prints: rewrapped rows: <count>
   ```

   It seals all values of the workspace again under the new key, in one transaction, and commits only when the new key alone opens them. On an error nothing changes and it exits with 1. Running it again is safe and reports 0. It does not migrate the database and does not serve requests.
3. Remove `ZACK_PREVIOUS_REQUEST_SECRET_KEY`, keep `ZACK_KEY_EPOCH`, and restart. If a value still needs the old key, the server refuses to start. Then set the old key again and repeat step 2.

Sign-ins depend on the same keys. After step 3, browsers and agents that still hold a token from before step 1 have to sign in or run `zack connect` again. Browser sessions last 30 days. If the old key leaked, do not wait for them.

### Background work

The server expires due proposals, backlog entries, requests and leases on startup and then every hour. It also finishes GitHub transitions that were postponed. `SIGTERM` ends the current run before the database connections close.

Transient sweep failures and HTTP 503 responses during GitHub intake get two more attempts, after one and four seconds. The server continues a delivery if the sender hangs up. The retry lives in memory until the delivery commits. After an outage or restart, check the repository's webhook delivery history and redeliver any failures. [GitHub does not retry automatically](https://docs.github.com/en/webhooks/using-webhooks/handling-failed-webhook-deliveries). Zack deduplicates by delivery ID and compares the body digest.

`railway variable list` prints raw values. To compare names only:

```sh
railway variable list --project <id> --environment production --service web --json | jq -r 'keys[]'
```

## Run it locally

```sh
docker compose up --build -d --wait   # http://localhost:3000
docker compose logs zack              # sign-in codes
scripts/verify-all.sh                 # every gate, on a throwaway Postgres
```

## Cutover

**This is not zero downtime.** v1 writes from timers, Slack and agents, so it has to stop before the final dump. The outage lasts from step 5 to step 9. Step 4 rehearses it and gives you the number to announce. Everything before step 5 leaves v1 running and untouched.

The commands need `pg_dump` and `pg_restore` 18, for example from the `postgres:18` image. Read passwords from the environment or `~/.pgpass`, never from the command line. `V1` and `V2_COPY` below are connection strings without a password.

### Before the day

1. **Check production.** These only read:

   ```sql
   SHOW server_version;
   SELECT name, default_version FROM pg_available_extensions WHERE name IN ('vector', 'pg_trgm', 'pgcrypto');
   SELECT pg_size_pretty(pg_database_size(current_database()));
   ```

   Without `vector`, v2 starts and search works without embeddings.

2. **Create the v2 database.** Add a second Postgres 18 service, `Postgres-v2`. Do not create the v2 database inside the v1 service. As its owner:

   ```sql
   CREATE DATABASE zack_v1_copy;   -- the restored dump, read by the importer
   CREATE DATABASE zack_v2;        -- the new database
   CREATE ROLE zack_runtime NOLOGIN;
   CREATE ROLE zack_app LOGIN IN ROLE zack_runtime;
   \password zack_app
   ```

   `DATABASE_URL` uses `zack_app`, `MIGRATION_DATABASE_URL` uses the owner. Railway's `postgres` login is a superuser and ignores row security. Serving requests with it would switch off tenant isolation in the database.

3. **Create the v2 service.** Add `zack-v2` from the v2 repository, builder Dockerfile, health check `/api/health`, one replica, same region. Set the variables above, with its generated `*.up.railway.app` address as `ZACK_PUBLIC_ORIGIN`. The first start creates the schema. Set `ZACK_WORKSPACE_ID` after the import.

4. **Rehearse.** Run steps 6 to 8 with a dump of the running v1. Dumping does not block v1. Write down the time each step takes. Then drop and recreate both databases and restart `zack-v2`, so the real run starts empty.

   Rehearse the domain move too, with a spare name such as `zack-next.artesiana.de`: attach it to one service, move it to the other, and time the DNS change and certificate. I could not verify whether Railway accepts a name on the new service while the old one still holds it.

   Lower the TTL of the `zack` CNAME at Cloudflare to 60 s a day ahead.

### On the day

5. **Freeze v1.** Stop merges to `zack-internal` `main`. Disconnect the repository from `web`, so no push can restart it. Note the current deployment ID, then remove the active deployment of `web`. Keep the service, its variables, its Postgres and its volume. Confirm that no v1 connection is left:

   ```sql
   SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND pid <> pg_backend_pid();
   ```

6. **Back up and restore.** The dump is the rollback point. Store a second copy off this machine. It contains personal data.

   ```sh
   umask 077
   pg_dump -Fc --no-owner --no-acl -d "$V1" -f zack-v1-final.dump
   sha256sum zack-v1-final.dump | tee zack-v1-final.dump.sha256
   pg_restore --list zack-v1-final.dump > /dev/null
   pg_restore --exit-on-error --no-owner --no-acl -d "$V2_COPY" zack-v1-final.dump
   ```

   `V2_COPY` is `zack_v1_copy` on the **new** service. The importer never reads the live v1 database.

7. **Migrate.** Open a shell in the running container with `railway ssh --service zack-v2`, so the vault key never leaves Railway. Import with the owner login:

   ```sh
   export DATABASE_URL="$MIGRATION_DATABASE_URL"
   zack migrate-v1 --from "$V2_COPY" --dry-run > /tmp/dry-run.json; echo "status $?"; cat /tmp/dry-run.json
   # Only when the report is clean:
   zack migrate-v1 --from "$V2_COPY" --apply > /tmp/apply.json; echo "status $?"; cat /tmp/apply.json
   ```

   The target is `DATABASE_URL`, the vault key is `ZACK_REQUEST_SECRET_KEY`. If v1 has `ZACK_PREVIOUS_REQUEST_SECRET_KEY` set, export it in this shell only, not as a variable of the service.

   The report is one line of JSON without any stored value:

   | Field | Meaning |
   |---|---|
   | `blockers` | Has to be `[]`. Each entry names a table, a row and a reason |
   | `unreadable_key_versions` | Has to be 0. `verified_key_versions` counts the ones that opened |
   | `tables` | `read`, `imported`, `unchanged` and `skipped` per v1 table |
   | `excluded`, `notes` | v1 tables without a place in v2, and what was left out or changed, by reason |
   | `workspace` | The value for `ZACK_WORKSPACE_ID` |
   | `applied` | `true` only after the commit |

   Everything is written in one transaction. With any blocker `--apply` writes nothing and exits with status 1. A wrong setting exits with 2. The dry run exits with 0 even when it lists blockers, so read the report. Running `--apply` again adds nothing twice.

8. **Verify.** All of these have to hold:

   - Every `key_version` row was opened. The report shows counts only, never values.
   - Row counts match per table, and `max(num)` of the v1 tasks equals the highest v2 issue number. The next new issue gets a higher number.
   - No imported row points to something missing. `removed_login` rows arrived, so removed people stay out.
   - `/api/health` answers 200 and shows the expected commit.
   - One person signs in by mail. One old `zk_` token works against `/api/v1/ops`. One agent runs `zack connect`.
   - A member without access cannot see a private item, using the runtime login.
   - Ten pages and ten issues match v1 by eye.

9. **Switch.** Move `zack.artesiana.de` from `web` to `zack-v2`, port 3000. Update the CNAME and the verification TXT record at Cloudflare. Set `ZACK_PUBLIC_ORIGIN` to `https://zack.artesiana.de` and let the service restart. Check health on the public name, sign in again, and watch the logs for 15 minutes.

   v1 sessions and agent OAuth connections do not carry over. People sign in again and agents run `zack connect`. v1 paths that v2 does not serve, such as `/cli/*`, `/install.ps1` and `/mcp.readonly`, stop working. Tell people before step 5.

## Roll back

Decide within the first hour. Each write made in v2 after step 9 is lost on rollback, unless someone copies it over by hand.

1. Stop `zack-v2`, so no one writes there. Keep its database.
2. Redeploy the noted v1 deployment of `web`. If Railway no longer keeps that image, reconnect the repository at commit `be3b890` or the commit noted in step 5.
3. Move the domain, CNAME and TXT record back.
4. Check that `/api/health` reports v1, then sign in.

v1's database was never written to, so no restore is needed. The dump is only for the case that the v1 volume itself is lost.

Keep v1 stopped, with its database and volume, for at least 30 days. Then take a last dump before anyone removes it. Delete `zack_v1_copy` after sign-off: it holds a full copy of the v1 data.

### Back to an older build of v2

Migration 55 is a one-way door: it changes the type of `issues.position`, and a server from before it fails on every issue it reads. So stop the old server before the new one starts, and do not run both side by side during the update. Afterwards go back only to a build that contains `0055_issue_order.sql`, or restore the copy from before the update with `scripts/restore-v2.sh` and lose what was written since.

## Desktop and CLI releases

A tag `v2-desktop-<version>` that matches the workspace version runs [desktop-release.yml](../.github/workflows/desktop-release.yml) and opens a **draft** prerelease on GitHub. A person publishes it. It has no access to the v1 R2 bucket and writes no `latest.json`, so installed v1 apps cannot be updated by accident.

| File | Content |
|---|---|
| `zack-v2-<version>-<target>.tar.gz` or `.zip` | `zack-app`, plus `zack` on Linux and macOS |
| `zack-<target>` | The bare command that `/install.sh` downloads |
| `SHA256SUMS`, `SHA256SUMS.sig` | Checksums, and their Ed25519 signature when the key is set |

- **Windows has no CLI yet**, because `zack-cli` refuses to compile outside Unix. `/download` offers exactly what the workflow builds: the app for four targets, and the command for Linux x86-64 and both kinds of Mac. There is no Linux ARM64 build. A test compares the page with the workflow.
- For `/install.sh`, create an Ed25519 key of its own. Store the private half as the GitHub secret `ZACK_V2_RELEASE_PRIVATE_KEY` and set `ZACK_RELEASE_PUBLIC_KEY` on the server. `ZACK_RELEASE_BASE_URL` is the download address of one release. The files have to be public: release files of a private repository need a login.
- The app is not signed by Apple or Microsoft, so both systems warn when it opens.
