# Deploy Zack v2 and cut over from v1

One container plus Postgres. Migrations run at startup, then `GET /api/health` answers 200. State lives in Postgres only, so the service needs no volume. Run exactly one replica: live hints stay inside the process.

Zack v2 is live. The production import has run. The [v1 cutover](#cutover) below records the original procedure for installations still on v1. What the first released importer left behind follows with [`zack migrate-v1-rest`](#complete-an-earlier-import).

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
| `ZACK_WORKSPACE_ID` | only with several workspaces | When it starts, the server takes the workspace that has people, or makes one. With several in use it does not start until this names one. `--rewrap-root` with the runtime login needs it too. A value that is not a UUID stops the start |
| `ZACK_TRUST_PROXY` | yes on Railway | `1` confirms that a TLS proxy is in front. Without it every request from another machine gets 403, except the health check. Never set it on a server that is reachable without that proxy |
| `ZACK_BIND_ADDR` | in a container with a `localhost` origin | IP address to listen on, with or without a port. Default: all interfaces, but only `127.0.0.1` when `ZACK_PUBLIC_ORIGIN` is a loopback address or missing. `docker-compose.yml` sets `0.0.0.0` |
| `RESEND_API_KEY`, `RESEND_FROM` | for sign-in codes | Same as v1. [Links](#people) work without mail. A second device, or the same one after 30 days, needs a code |
| `PORT` | set by Railway | Default 3000 |
| `ZACK_SLACK_SIGNING_SECRET`, `ZACK_SLACK_CLIENT_ID` | for Slack | v1: `SLACK_SIGNING_SECRET` |
| `ZACK_GITHUB_WEBHOOK_SECRET` | for GitHub | new |
| `ZACK_RELEASE_BASE_URL`, `ZACK_RELEASE_PUBLIC_KEY` | for `/install.sh` | See [Desktop and CLI releases](#desktop-and-cli-releases) |
| `ZACK_RELEASE_NOTARIZED` | once Apple notarized the release | `1` makes the Mac download the main button. Until then `/download` leads with the command, which opens without a warning |
| `RUST_LOG` | no | Default `info,sqlx=warn` |

The image sets `MIGRATIONS_DIR` and `ZACK_COMMIT`. Never set `ZACK_DEV_MODE` on a server: it prints sign-in codes and allows a public vault key.

### People

- **The first owner.** While nobody is here, every start prints one link to the log. Whoever opens it and types a name and an address is the owner. It works once, for one hour. Keep the log private until then.
- **Colleagues.** An owner opens `/people`, types a name, picks a role and sends the link. It works once, for 7 days, and whoever holds it gets in. With an address and mail set up, Zack mails it too. Work can be assigned to the person right away.
- **Removing** somebody ends their sessions, their agents and what waited for them at once, for good. What they shared stays under their name. What only they could see stays closed for everybody, and so does a key collection that only they could open. The last owner cannot be removed.
- **Inviting them again** makes a new person, also with the same address. That person sees nothing the old one kept private.
- **Locked out**, because no code by mail arrives? On the machine of the server, `zack-server --sign-in-link ADDRESS` prints a link that signs in whoever has this address. With Docker: `docker compose exec zack zack-server --sign-in-link ADDRESS`. It works once, for one hour, and shows up in the history.
- Only an owner in a browser can invite, promote or remove. There is no operation for it, so no agent and no token can.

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

3. **Create the v2 service.** Add `zack-v2` from the v2 repository, builder Dockerfile, health check `/api/health`, one replica, same region. Set the variables above, with its generated `*.up.railway.app` address as `ZACK_PUBLIC_ORIGIN`. The first start creates the schema and prints a link for a first owner. Do not use it when you import. Restart the server after the import, so it finds the imported workspace.

4. **Rehearse.** Run steps 6 to 8 with a dump of the running v1. Dumping does not block v1. Write down the time each step takes. Then drop and recreate both databases and restart `zack-v2`, so the real run starts empty.

   Rehearse the domain move too, with a spare name such as `zack-next.example.com`: attach it to one service, move it to the other, and time the DNS change and certificate. I could not verify whether Railway accepts a name on the new service while the old one still holds it.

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
   | `excluded`, `notes` | v1 tables that stay behind, and what was left out or changed, by reason. Each v1 column with content that v2 has no field for is named here |
   | `rest` | What came over in another shape and what only the archive keeps, see [below](#complete-an-earlier-import) |
   | `workspace` | The imported workspace. The server finds it at the next start |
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

9. **Switch.** Move `zack.example.com` from `web` to `zack-v2`, port 3000. Update the CNAME and the verification TXT record at Cloudflare. Set `ZACK_PUBLIC_ORIGIN` to `https://zack.example.com` and let the service restart. Check health on the public name, sign in again, and watch the logs for 15 minutes.

   v1 sessions and agent OAuth connections do not carry over. People sign in again and agents run `zack connect`. v1 paths that v2 does not serve, such as `/cli/*`, `/install.ps1` and `/mcp.readonly`, stop working. Tell people before step 5.

## Complete an earlier import

The first released importer gave every old version and name of a page the audience the page has today. In v1 pages could begin as drafts, and nothing in the imported rows proves which of the old ones were ever published. It also left behind contacts and what v2 keeps in another shape. The release with migrations `0009` and `0025` repairs the first, a command the second.

The commands need the `zack` of the release that is deployed. Its image has the importer built in, other builds of `zack` say that they have no database access. Before the deployment, build that image from the release commit and run it from there. `V2_COPY` is the v1 copy the workspace was imported from, `SCRATCH` and `LIVE` are the owner logins of the two v2 databases, with the passwords in `~/.pgpass`. The helpers need `bash`, `jq` and `psql`. Keep one shell open for all steps:

```sh
docker build -t zack-release .          # in a checkout of the release commit
name_of() { psql -XAt "$1" -c "SELECT current_database()||'@'||system_identifier FROM pg_control_system()"; }
counts() {   # rows of the tables that have to be the same after the deployment
  psql -qXAt -v ON_ERROR_STOP=1 "$1" -c "SET row_security=off" -c "SELECT t, (xpath('/row/n/text()', query_to_xml(format('SELECT count(*) AS n FROM %I', t), false, true, '')))[1]
    FROM unnest(ARRAY['workspaces','actors','issues','comments','pages','page_versions','memory_facts','requests','proposals','audit_events','secret_versions','migration_map']) t"
}
rest() {     # rest <name of the database> [options]
  docker run --rm --network host --user "$(id -u)" -v "$HOME/.pgpass:/pgpass:ro" -e PGPASSFILE=/pgpass -e DATABASE_URL \
    zack-release zack migrate-v1-rest --from "$V2_COPY" --target "$@"
}
same() { [ -s "$1" ] && diff "$1" "$2" || { echo "STOP: $1 and $2 are not the same"; false; }; }
clean() { jq -e '.blockers == []' "$1" > /dev/null || { echo "STOP: $1 is empty or has blockers"; false; }; }
numbers() { jq -S '{workspace,copy,kinds,archive,held_back,not_possible,removed_secrets}' "$1"; }
```

**Without `GO` or `DONE` at the end of a step, stop there.**

0. Name both databases, once, and read what it prints. Every later run gets the name it is meant for, prints server, database and workspace, and refuses any other database:

   ```sh
   SCRATCH_DB=$(name_of "$SCRATCH"); LIVE_DB=$(name_of "$LIVE"); echo "scratch $SCRATCH_DB, live $LIVE_DB"
   [ -n "$SCRATCH_DB" ] && [ -n "$LIVE_DB" ] && [ "$SCRATCH_DB" != "$LIVE_DB" ] && echo GO || { echo "STOP: one is missing or both are the same"; false; }
   ```

1. Stop writes, count, back up, and save the numbers that the later steps are compared with. For that, restore this backup into the scratch database:

   ```sh
   export DATABASE_URL="$SCRATCH"       # never the live database, this locks everything until it is done
   counts "$LIVE" > before.txt && counts "$SCRATCH" > scratch.txt && same before.txt scratch.txt &&
     rest "$SCRATCH_DB" --before-deploy > rest-before.json && clean rest-before.json && echo GO
   ```

   This runs the migrations the command needs and the whole work in one transaction and takes everything back. `newly_held_back` is what `0009` takes from other people, `kinds` and `archive` are what the command adds, `not_possible` is what reaches nobody. Read them, and keep `rest-before.json`. Without `GO`, do not deploy: nothing has happened yet. You can try this days before with an older backup, but only the numbers from after the write stop can be the same later.
2. Deploy, then count again. The rows have to be the same:

   ```sh
   archived() { psql -qXAt "$LIVE" -c "SET row_security=off" -c "SELECT count(*) FROM legacy_records"; }
   counts "$LIVE" > after.txt && same before.txt after.txt &&
     { [ "$(archived)" = 0 ] || { echo "STOP: there is no empty legacy_records, so this is not the new release"; false; }; } && echo GO
   ```

   A line in the `diff` means that somebody wrote after the backup, or that a migration did something it should not. Do not go on before you know which.

   `0009` leaves other people only what an imported page says in public today: versions with its current name, title and text, and its current name. Of a page that is private today they keep nothing. Everything else goes back to the owner of the page, who still reads all of it. Nothing somebody wrote is deleted, and nothing gives these rows back to others later. Text links that use a former name lead nowhere for others until somebody writes the current one. Facts keep the audience of their page.

   Each migration waits at most two seconds for a lock, and the start tries again for about a minute. If somebody holds a table longer, it says `migration lock contention persisted` and the new container stops. The migrations commit one by one, so the database can be left between them, for example with the old texts held back by `0009` and without the `legacy_records` of `0025`. Nothing is lost or half written. Keep the write stop and start **the same release** again, it goes on with the migration that failed. Do not start the old image: once one new migration is in, it refuses to start. The command below refuses to run until all it needs are in.
3. Run the command. Look first, still without writes. The report has to be clean and to have the numbers of step 1:

   ```sh
   export DATABASE_URL="$LIVE"
   rest "$LIVE_DB" > rest-dry.json && clean rest-dry.json && diff <(numbers rest-before.json) <(numbers rest-dry.json) && echo GO
   ```

   Without `GO`, stop here. A status other than 0 or a blocker means that the run could not even be tried. A line in the `diff` means that the database or the v1 copy is not the one from step 1. Find out which before anything is written, or do step 1 again with a new backup.

   Then apply. `apply_with` stands for this copy of v1, this database and this workspace, so a preview of another one is refused:

   ```sh
   rest "$LIVE_DB" --apply "$(jq -r .apply_with rest-dry.json)" > rest.json && clean rest.json &&
     diff <(numbers rest-dry.json) <(numbers rest.json) && echo DONE
   jq '[.archive[].written] | add' rest.json      # the same as: SELECT count(*) FROM legacy_records
   ```

   Without `DONE`, look at `rest.json`. With blockers, nothing was written. **If the report is missing or cut off, nobody knows whether the work was kept.** Never apply again on a guess, look again first:

   ```sh
   rest "$LIVE_DB" > rest-check.json && clean rest-check.json && jq '[(.kinds[].taken_over), (.archive[].written)] | add' rest-check.json
   ```

   `0` means that it was kept and is done. The numbers of `rest-dry.json` (`diff <(numbers rest-dry.json) <(numbers rest-check.json)`) mean that nothing was written, so apply with `apply_with` of `rest-check.json`. Anything else: stop. Let people write again when this is through.

Without `--apply` it does all the work and takes it back, so the counts are the real ones. A preview of `migrate-v1`, the import itself, does not do that work and says `not known in the preview` for these counts. Everything is one transaction: a run that stops writes nothing, and a second run finds nothing left to do. Other writes to the workspace wait while it runs and can time out, so choose a quiet time. It needs no vault key.

Three comparisons stand before the first write, and each stops the run:

- The digest covers the name of the source database and the columns, the number and the content of the rows of every table. Together with the database and the workspace it makes `apply_with`, which has to be the one of the preview.
- A workspace that was completed once takes nothing from another copy: `already repaired from copy ...`.
- Ids and digests of everything the first import recorded have to match the copy, in both directions. Contacts are not compared, they may come from a newer v1 with `migrate-v1 --contacts`. The ones that are there stay as v2 has them. It recorded nothing about questions, page suggestions, history and the other tables that only the archive keeps. That these are the ones of the import, only the dump the copy was made from can show.

| v1 | v2 |
|---|---|
| Done date, resolved mark | A comment on the issue, dated and signed as in v1 |
| Parent page | A link `part of` from the page to its parent, unless somebody placed the page in v2 |
| Verified on | A note among the facts of the page |
| Open question | A pending request with its deadline |
| Pending page suggestion | A proposal to the same reviewer, for shared pages. It expires after seven days |
| Contact and what was said | A contact of the project with its notes. A next step that is still a draft is not linked |
| Everything else, such as history, time entries, clients and sources | `legacy_records` |

`legacy_records` is an archive with row security. It says no by default. A row is for all owners of the workspace only if everything it names is proven to be shared in v1 and not private in v2 today, and for one person if everything private in it belongs to them: the owner of a private page, draft or meeting, the person asked, the people a list of readers names. What concerns a page itself always goes to the owner of the page. A row that names private things of two people, that does not say whose it is, that tells of a kind of thing the importer does not know, or whose person left v1 or v2, is left out and counted under `not_possible`. A request belongs to those who take part in it, also on a shared issue, so a v1 request between two people is counted there too. Nobody stands in. A private page without a known owner stops the preview with a blocker. Agents read nothing. Of the tables that were imported it keeps every column that v2 does not hold itself, with NULL, 0 and empty values as they were. A value that the import had to cut, trim, reorder or replace is there as it was too, for example a title over 180 characters or the old name of a key collection. No screen or operation shows the archive yet. Sessions, tokens and stored keys, with everything about them but the name and purpose of a collection, stay in v1, and anything that looks like a token or a password is cut out of the texts.

| Field | Meaning |
|---|---|
| `blockers` | Has to be `[]`. Anything here stops the run, for example a v1 copy other than the imported one |
| `target` | Server and database the run worked on |
| `apply_with` | What `--apply` has to name. Not there with `--before-deploy`, whose numbers are only to compare with |
| `copy` | Database, tables, rows and a digest of the v1 copy |
| `kinds` | Per kind `found`, `taken_over`, `already_there`, `changed_in_v2` (somebody changed the record, left or moved it, so it is left alone) and `archive_only` with the reason |
| `held_back` | Old versions, names, facts and links that only the owner of their page reads |
| `newly_held_back` | Only with `--before-deploy`: how many of them the migrations add |
| `archive` | `found`, `written` and `already_there` per v1 table |
| `not_possible` | What stays in v1 on purpose, by reason and table or `table.column` |
| `removed_secrets` | Values cut out of archived texts |

### Facts

v1 showed the accepted facts of a page to every member and agent who opened it, and had no mark for one person on a fact. So an imported fact has the audience of its page: everybody on a shared page, the owner on a private one, and it follows the page when that changes. Facts that were never accepted are only in the archive of the page's owner.

A fact can be older than the publication of its page. These are the imported facts that others read and that the page itself does not say word for word, for a later decision about them:

```sql
SELECT f.id, f.page_id, f.owner_id FROM memory_facts f
JOIN migration_map m ON m.workspace_id=f.workspace_id AND m.source_table='doc_entry' AND m.source_id=f.id::text
JOIN pages p ON p.workspace_id=f.workspace_id AND p.id=f.page_id
WHERE p.scope='workspace' AND f.scope='workspace' AND strpos(p.markdown,f.text)=0;
```

### Back to an older image

An older image does not start on this database: it refuses migrations it has no file for. Never delete rows from `_sqlx_migrations` and never drop tables to get around that. The next deployment would run those migrations again on tables that already have them. Either:

- **Build the old code with the new migrations.** In a separate checkout of the commit that ran before, take only the folder `migrations/` from the commit that was deployed (`git checkout <deployed commit> -- migrations`) and build that image. It starts, finds everything applied and changes nothing. What `0009` holds back stays held back.
- **Restore the backup.** Follow [V2 backup and recovery](#v2-backup-and-recovery): stop the service first, so nobody writes, restore into a new database, compare the row counts, point the service there and start the old image. Everything written since the backup is lost.

## Roll back

Decide within the first hour. Each write made in v2 after step 9 is lost on rollback, unless someone copies it over by hand.

1. Stop `zack-v2`, so no one writes there. Keep its database.
2. Redeploy the noted v1 deployment of `web`. If Railway no longer keeps that image, reconnect the repository at commit `be3b890` or the commit noted in step 5.
3. Move the domain, CNAME and TXT record back.
4. Check that `/api/health` reports v1, then sign in.

v1's database was never written to, so no restore is needed. The dump is only for the case that the v1 volume itself is lost.

Keep v1 stopped, with its database and volume, for at least 30 days. Then take a last dump before anyone removes it. Delete `zack_v1_copy` after sign-off: it holds a full copy of the v1 data.

## Desktop and CLI releases

A tag `v2-desktop-<version>` that matches the workspace version runs [desktop-release.yml](../.github/workflows/desktop-release.yml) and opens a **draft** prerelease on GitHub. A person publishes it. The workflow has no access to the v1 R2 bucket, and v1 apps read another feed with another key.

| File | Content |
|---|---|
| `Zack.dmg` | macOS 13 or newer, Apple silicon and Intel. `Zack.app` and a link to Applications |
| `Zack-macos.zip` | The same `Zack.app`, for `/install.sh` and for updates |
| `Zack-linux-x64.tar.gz` | `Zack/bin`, `Zack/share`. `Zack/bin/zack-app --install-linux` installs it for one person in `~/.local/lib/zack-app/app`, `--uninstall-linux` removes it. `/install.sh` uses this archive |
| `Zack-linux-x64.AppImage` | The app in one file |
| `Zack-linux-x64.tar.zst`, `latest.json` | For the updater only |
| `zack-<target>` | The bare command, which `/install.sh` uses on a Linux machine without a screen |
| `SHA256SUMS` | Checksums of all of them |
| `SHA256SUMS.sig`, `SHA256SUMS.sshsig` | Their Ed25519 signature when the key is set, for OpenSSL 3 and for `ssh-keygen`, because a stock Mac has no OpenSSL that knows Ed25519 |

Publish a release with these files before you deploy a server whose pages name them.

The names carry no version, so links and scripts stay the same. Every push that touches the app also runs [desktop.yml](../.github/workflows/desktop.yml): it installs and uses the packages on a real Mac and a real Windows, and keeps pictures of both. Windows is not part of the release yet: its package is built and tested there and published with a later version.

### Secrets of the release workflow

Settings › Secrets and variables › Actions. Each one is optional. What is missing is named as a warning in the run.

| Name | Kind | What it is |
|---|---|---|
| `ZACK_V2_RELEASE_PRIVATE_KEY` | secret | Ed25519 key in PEM. Signs `SHA256SUMS` for `/install.sh` |
| `ZACK_V2_UPDATE_PRIVATE_KEY` | secret | Ed25519 seed, base64. Signs `latest.json`. Its public half is [update-key.pub](../scripts/desktop/update-key.pub) in the repository |
| `ZACK_DEFAULT_ORIGIN` | **variable** | Address of the server a fresh app offers |
| `APPLE_CERTIFICATE_P12` | secret | "Developer ID Application" certificate with its private key, exported as `.p12`, then base64 |
| `APPLE_CERTIFICATE_PASSWORD` | secret | The password of that `.p12` |
| `APPLE_SIGN_IDENTITY` | secret | `Developer ID Application: <name> (<team id>)` |
| `APPLE_NOTARY_KEY_P8` | secret | App Store Connect API key, the text of the `.p8` file. Role: Developer |
| `APPLE_NOTARY_KEY_ID` | secret | Its key id |
| `APPLE_NOTARY_ISSUER_ID` | secret | The issuer id shown above the list of keys |

```sh
cargo install --locked --git https://github.com/anomalyco/rune --rev <rev in Cargo.toml> rune-update --bin rune-update-sign --features manifest-sign
rune-update-sign keygen --out update.seed      # prints the public key, for update-key.pub
base64 -i certificate.p12 | tr -d '\n'         # APPLE_CERTIFICATE_P12
```

- **Keep the update key.** An installed app trusts only the key it was built with. Lose it, and every person has to install Zack again by hand. So the public half is a line in `scripts/desktop/update-key.pub`, and that line never changes once an app with it is out. Before anything is built the workflow compares the secret with it and stops if they do not belong together. If one of the two is missing, updates are off in that build, the app says so when asked, and the release notes say it too.
- **To turn updates on, once:** run `rune-update-sign keygen --out update.seed`, commit the printed key as the line in `update-key.pub`, store the content of `update.seed` as `ZACK_V2_UPDATE_PRIVATE_KEY`, and keep a copy where you keep the vault key.
- **Publishing is the whole release.** [desktop-publish.yml](../.github/workflows/desktop-publish.yml) then checks `latest.json`: all four targets, their signatures against `update-key.pub`, and every download byte for byte. It refuses a version or a sequence that is not higher than the one before, and changes nothing if it cannot read that one. Then it switches the file in the release `app-updates`, reads it back from the address the app is built with, and fails if that does not name Zack and the new version. It makes no difference whether the release is marked as a prerelease or as the latest one. Installed apps look every four hours. If the workflow is red, they have not heard of the version: run it again with the tag.
- **Never delete, rename or publish anything else in the release `app-updates`.** Installed apps look there and cannot be told another address. The first publication creates it. If you turn on [immutable releases](https://docs.github.com/en/code-security/supply-chain-security/understanding-your-software-supply-chain/immutable-releases), do it after that: only releases published later are frozen, and a frozen channel can never carry an update. The workflow says so if it happens.
- **Zack updates, replaces and removes only what it brought.** On Linux an installation keeps a list of its files with their digests, `zack-files.json`. On macOS that list is the signature of `Zack.app`. A copy with a file that is not on the list, or with one that somebody changed, does not update itself: it says "Download update" and names the first such file. An uninstall takes the files on the list and nothing else.
- **A copy that cannot replace itself**, such as the AppImage, a portable folder or a place without write access, says "Download update" and opens the release instead.
- **A draft that broke off** while its files were uploaded is never continued. Delete the draft, keep the tag, and run the failed job again.
- Without the Apple secrets the app is signed ad hoc. macOS then blocks the first start of a copy that a browser downloaded, and offers System Settings › Privacy & Security › Open Anyway.

- `/download` offers exactly what the workflow builds: the app for Mac and Linux, and the command for Linux x86-64 and both kinds of Mac. It says that Windows comes with the next version. There is no Linux ARM64 build. A test compares the page with the workflow. `zack-cli` refuses to compile outside Unix, so Windows gets the app first.
- For `/install.sh`, create an Ed25519 key of its own. Store the private half as the GitHub secret `ZACK_V2_RELEASE_PRIVATE_KEY` and set `ZACK_RELEASE_PUBLIC_KEY` on the server. `ZACK_RELEASE_BASE_URL` is the download address of one release. The files have to be public: release files of a private repository need a login.
- On Linux the app needs glibc 2.39 or newer (Ubuntu 24.04, Debian 13, Fedora 40) and, on X11, `libxkbcommon-x11`.
