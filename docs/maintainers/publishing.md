# Publishing Zack

Development happens in a private repository; the public repository receives exported commits of it. This page describes how a reviewed commit becomes the public repository, and how later changes follow. The public repository starts from a single commit that `bun run publish:export` writes and audits. Steps that concern only the development repository live in its own notes and are not part of the public tree.

Run the commands in Bash with `jq` installed and `gh` signed in as the repository owner. Set these variables in the shell that will run the checklist.

```bash
set -euo pipefail
owner=duozokker
public=$owner/zack
```

Each numbered command block runs in a subshell with `set -euo pipefail`. Stop at the first failed block.

## What the tools do

- [`scripts/publication/manifest.json`](../../scripts/publication/manifest.json) is the reviewed list of which workflow files the public tree gets instead of the development ones (`publicVariants`) and of what the audit accepts: exact hosts and e-mail domains, licences (including the platform builds that are not installed where the audit runs), files reviewed by hash, large files. The development repository's copy also lists the paths that stay there (`privateOnly`) and where each public workflow comes from (`from`). The manifest is itself published, so it holds nothing that reveals something by being written down: such markers are entries of the private list (below).
- `bun run publish:export <new-dir> [--commit <rev>] [--require-names]` refuses a dirty checkout, writes the tracked files of the commit without the private-only paths into a temporary directory next to `<new-dir>`, puts the public workflow variants in place, writes the manifest without `privateOnly` and without the variants' `from` (on every export, in the public repository too), and audits the result. A manifest with a key twice in one object is refused by the key's position, not its text: a JSON reader keeps only the last one. Only when the audit finds nothing is the directory renamed to `<new-dir>`; otherwise nothing is left there and the command exits non-zero. In the public repository the same command exports the commit as it is. A tree counts as public only when every public workflow begins with its `# Public variant of` header and no workflow source and no private-only path is in it; any other tree is treated as the development repository.
- `bun run publish:audit [dir] [--show] [--json <file>]` runs the audit alone. Without a directory it exports `HEAD` to a temporary directory first, or, in the public repository, audits the clean checkout in place. It checks secrets (gitleaks), the private list (below), text in every image, animation frame and rendered SVG (OCR), metadata in images and sound, e-mail addresses and hosts outside the allow-list (in text, OCR output and metadata), home paths of real accounts, a manifest that still lists `privateOnly` or a variant's `from`, mentions of and links to private-only files, files no reader understands, dependency licences, assets without a notice, stale notices, large files, and the workflows (actionlint, and no `self-hosted` runner anywhere under `.github/`). A file reviewed by hash in the manifest only no longer counts as one no reader understands: every reader that applies to it still runs. Neither the private list nor OCR can be exempted. Run from the development repository, it takes the private-only paths from that checkout's manifest, so an exported tree is checked against them although its own manifest no longer names them. It never writes into the tree it audits.
- `bun run publish:strip-images` removes metadata from every tracked image. `bun run publish:notices` regenerates the licence texts of the JavaScript and Rust dependencies after `bun.lock` or `apps/desktop/Cargo.lock` changes.

The audit needs `gitleaks`, `tesseract`, `ffmpeg`, `resvg`, `actionlint` and `cargo`, and `bun install --frozen-lockfile` in a checkout of the audited commit. A missing tool is a finding, not a silent pass.

The private list is a text file outside Git with one entry per line: every name that must not appear (people, organisations, products, places, hosts), and `re:<pattern>` lines for markers whose spelling would itself reveal something, such as labels that belong to the development setup, or a name in spellings a pattern would use (with brackets or backslashes between its letters). A marker like that never goes into the manifest or the code, which are published. Point `ZACK_PUBLICATION_NAMES` at the list (several files are separated by `:`); a list that lies, itself or through a link, inside the checkout, the audited tree or the export target is refused. A list that is not valid UTF-8 is refused with its file name and line number. Findings name the file, the line and the entry number, never the entry: a path, a detail or the audited directory's name that holds an entry shows `[private list entry N]` in place of every stretch that holds one (overlapping entries together), printed and in the `--json` report. `--show` prints the matched text and the paths as they are, so keep that output on your machine.

How entries are searched:

- Text is every file that decodes as UTF-8, or as UTF-16 in either byte order when its bytes look like it, and OCR output, image and sound metadata and file names. Each text is read as it is and once more with JSON and JavaScript escapes, HTML entities and URL encoding undone; an invalid percent escape becomes a space, so it neither stops the others nor sticks to the next word. Both views go through the same expression per entry and through every `re:` pattern. Each entry has its own expression, so an entry that stands inside another is reported as well.
- A literal entry is found across case, accents, umlaut spellings, typographic dashes and apostrophes, line breaks and comment leaders. Its words may be joined by any run of spaces, `-`, `_`, `.`, `/`, `+` and apostrophes, or by nothing: `Dr. Name`, `dr.  name`, `firstname-lastname`, `FirstnameLastname`, `firstnamelastname`. camelCase is read split and unsplit, and an entry of four or more letters may touch digits (`lastname93`). Every entry is also found followed by `s` or `es`. An entry of two or more words is also found reversed with a comma (`Lastname, Firstname`, `Lastname, F.`) and with the first word's initial and a dot (`F. Lastname`); without the dot (`F Lastname`, `FLastname` in camelCase) only where initial and last word stand on one line, an escaped line break counting as one. An initial that touches a digit, before camelCase is split, is a house number or a code (`17B`) and does not count. These forms find some text that is not the entry, such as another name that is an entry plus `s`: the audit reports it, and a person excuses it (below).
- An entry of five or more letters is searched everywhere in the text. An entry of fewer letters is not searched inside runs that look like hashes or base64 (32 or more letters and digits, mixed case with digits, or hexadecimal), where two or three letters turn up by chance; a piece of such a run that reads as words is still searched. This is the one place where a short entry can go unseen: inside an identifier or a path segment that looks random, such as `aB3xQX9z…`.
- In the raw bytes of every file that is not text (images, fonts, sound, binaries), whether reviewed by hash or not: every `re:` pattern, line by line, in the bytes read as Latin-1, and every literal entry of five or more letters in its own, folded and transliterated spellings, as UTF-8 and as UTF-16 in both byte orders, with `s` or `es` after it. There a pattern's match counts only with five or more letters, and shorter literal entries are not searched: two or three letters turn up in compressed data by chance. Text inside such a file in another encoding, and compressed text, is not read; OCR reads what an image shows.
- No exemption in the manifest and no `allow.paths` entry applies to the private list. Only a chance hit can be excused (below).

The matcher still cannot link a nickname or another transliteration with a name, an entry broken by a hyphen at the end of a line, or a short entry with a number after it in an e-mail address (`ab12@`): add each alias like that as its own entry. Every entry must be usable: a name with a letter or digit in each word, or a pattern that compiles and does not match empty text. Exports and audits of the development repository refuse to start without a readable list of usable entries (`--allow-missing-names` lifts that for a rehearsal; this checklist never uses it), and `--require-names` asks for the list in the public repository too. A public audit without the list says that the name check was skipped.

OCR reads every frame three times, each below 1600 px wide at twice its size: in colour with tesseract's global threshold, and twice in greyscale with a local threshold, once as it is and once inverted. The greyscale passes read noise and icons as short words and allowed hosts one letter off, so in them only the private list counts: for found text of five or more letters, and for an entry of fewer letters only as a whole word in the line read, between non-letters or at a camelCase boundary; hosts and e-mail addresses come from the colour pass. A frame that could only be read at its own size, because the enlarged image could not be made or read, is reported as read at reduced coverage. Measured with a ten-letter invented word in rendered sans-serif type on dark, light, mid-grey and gradient grounds, at brightness differences from the ground of 6 to 100 of 255 levels: at 11 px and above the three passes find 177 of 180 words, down to a difference of 6 levels; at 9 and 10 px two in three, at 8 px one in three, at 7 px and below almost none. The colour pass alone, which is all the audit had before, found nothing at 8 px and below, and above that only words that differ from the ground by 35 levels or more (50 at 9 and 10 px). Still not found: type below 11 px, hosts in dim text (they need about 35 levels), text over pictures or busy patterns, rotated or very thin type. Look at every image yourself before publishing, small and dimmed type first; the audit narrows what to look for, it does not replace that look.

A finding of the private list that is not the entry, such as an OCR misreading or another word that happens to have the entry's form, is excused in `publication-excuses.txt` in the same directory as the list, never in Git. Write an excuse only after a person has looked at the frame or the line and found that it is not the entry; when in doubt, change the file instead. One line per excuse:

- `<sha256 of the file> <frame> <the exact entry>` for OCR, frame 1 for a still image;
- `<sha256 of the file> line <line> <the exact entry>` for text.

An excuse covers one occurrence of that one entry in that frame or on that line of that version of the file. When the entry is found there more often than it is excused, the surplus is reported with both counts. Once the file changes, or the hit is gone, the audit reports the excuse as stale. Without the list it is never read.

Every build that `bun.lock` marks for one operating system or CPU needs its licence in `licenses.platformPackages`, whether or not it is installed where the audit runs. The audit names each one; take the licence from the registry entry of that exact version (`curl -s https://registry.npmjs.org/<name>/<version> | jq .license`) and review it like any other licence.

## Before the day

- [ ] Review the private reporting links in `CODE_OF_CONDUCT.md`, the release reviewer and tag permissions in step 5, and the first commit's no-reply identity in step 1.
- [ ] The repository name `duozokker/zack` is free: the development repository uses another name.
- [ ] `main` is green. Step 1 can be run on any day as a rehearsal; it creates nothing outside a temporary directory.

## On the day

### 1. Write and check the public tree

```bash
( set -euo pipefail
  export ZACK_PUBLICATION_NAMES=/path/outside/git/publication-names.txt
  git fetch origin
  git switch --detach origin/main
  bun install --frozen-lockfile
  dir="$(mktemp -d)/zack-public"
  bun run publish:export "$dir" --commit origin/main --require-names
  cd "$dir"
  git init -q -b main
  git add -A
  email=$(gh api user | jq -er --arg owner "$owner" '
    select(.login == $owner and (.id | type == "number" and . > 0 and . == floor))
    | "\(.id)+\(.login)@users.noreply.github.com"')
  version=$(jq -er '.version | strings | select(length > 0)' package.json)
  GIT_AUTHOR_NAME="$owner" GIT_AUTHOR_EMAIL="$email" \
  GIT_COMMITTER_NAME="$owner" GIT_COMMITTER_EMAIL="$email" \
    git commit -q -m "Zack $version"
  count=$(git rev-list --count HEAD)
  root=$(git rev-list --max-parents=0 HEAD)
  head=$(git rev-parse HEAD)
  refs=$(git for-each-ref --format='%(refname)')
  changes=$(git status --porcelain --untracked-files=all)
  test "$count" = 1
  test "$root" = "$head"
  test "$refs" = refs/heads/main
  test -z "$changes"
  gitleaks git --redact=100 .
  echo "$dir" )
```

Keep the printed directory for step 4 (`dir=...`).

### 2. Create the repository with Actions switched off

Create it private and empty, and switch Actions off before anything is pushed. Actions stay off until step 7, after every setting is in place and checked.

```bash
( set -euo pipefail
  gh repo create "$public" --private \
    --description "Tasks, wiki and time tracking for a small team and its AI agents, in one place every agent can read."
  gh api --method PUT "repos/$public/actions/permissions" -F enabled=false
  gh api "repos/$public/actions/permissions" | jq -e '.enabled == false' >/dev/null )
```

### 3. Settings that work on a private repository on any plan

In the checklist shell, set `release_public_key` to the lowercase hex public key generated for this repository as described under “Releases” in the desktop README.

```bash
( set -euo pipefail
  [[ $release_public_key =~ ^[0-9a-f]{64}$ ]]
  gh api --method PUT "repos/$public/actions/permissions/workflow" \
    -f default_workflow_permissions=read -F can_approve_pull_request_reviews=false
  gh api --method PATCH "repos/$public" -F has_wiki=false >/dev/null
  gh api --method PUT "repos/$public/topics" --input - >/dev/null <<'JSON'
{"names":["task-management","wiki","time-tracking","mcp","ai-agents","desktop-app","self-hosted"]}
JSON
  # Leave ZACK_DEFAULT_URL unset: the app then asks for the server address at sign-in.
  gh variable set ZACK_DOWNLOADS_URL --repo "$public" \
    --body "https://github.com/$public/releases/latest/download"
  gh variable set ZACK_UPDATE_PUBLIC_KEY --repo "$public" --body "$release_public_key" )
```

Public releases get an update key of their own that no other build shares. Keep the private half offline with the owner; step 5 puts it into the environment secret, which a job sees only after a reviewer approved it.

### 4. Push

```bash
( set -euo pipefail
  cd "$dir"
  git remote add origin "git@github.com:$public.git"
  git push -u origin main )
```

Actions are off, so the push starts nothing.

### 5. Make it public, then the settings that need a public repository

- [ ] Upload the social preview (`docs/brand/banner.png`) under **Settings → General → Social preview**.
- [ ] Look through the repository on github.com once more: README, films, screenshots.

Which settings a private repository can have depends on the plan. On GitHub Free, environments with their secrets and tag policies, rulesets, secret scanning and private vulnerability reporting exist only for public repositories; Pro and Team add environments and rulesets on private repositories, and required reviewers on a private repository need Enterprise. This step sets all of them after the switch, with Actions still off, so it works on every plan:

```bash
( set -euo pipefail
  # Verify access before changing visibility. Step 6 checks the inventories.
  gh api "repos/$public/actions/runners" | jq -e '(.runners | type) == "array"' >/dev/null
  gh repo edit "$public" --visibility public --accept-visibility-change-consequences
  gh api "repos/$public" | jq -e '.private == false' >/dev/null
  gh api --method PUT "repos/$public/actions/permissions/fork-pr-contributor-approval" \
    -f approval_policy=all_external_contributors
  reviewer=$(gh api "users/$owner" | jq -e --arg owner "$owner" '
    select(.login == $owner) | .id | numbers | select(. > 0 and . == floor)')
  jq -n --argjson id "$reviewer" '{
    prevent_self_review: false,
    reviewers: [{type:"User", id:$id}],
    deployment_branch_policy: {protected_branches:false, custom_branch_policies:true}
  }' | gh api --method PUT "repos/$public/environments/desktop-release" --input - >/dev/null
  gh api --method POST "repos/$public/environments/desktop-release/deployment-branch-policies" \
    -f name='desktop-v*' -f type=tag >/dev/null
  gh secret set ZACK_UPDATE_PRIVATE_KEY --repo "$public" --env desktop-release < zack-update-private.pem
  gh api "repos/$public/environments/desktop-release" | jq -e --argjson id "$reviewer" '
    .deployment_branch_policy == {protected_branches:false, custom_branch_policies:true}
    and [.protection_rules[] | select(.type == "required_reviewers") |
      {prevent_self_review, reviewers: [.reviewers[] | {type, id: .reviewer.id}]}]
    == [{prevent_self_review:false, reviewers:[{type:"User", id:$id}]}]' >/dev/null
  gh api "repos/$public/environments/desktop-release/deployment-branch-policies" |
    jq -e '.total_count == 1 and [.branch_policies[] | .type + ":" + .name] == ["tag:desktop-v*"]' >/dev/null
  gh api "repos/$public/environments/desktop-release/secrets" |
    jq -e '.total_count == 1 and [.secrets[].name] == ["ZACK_UPDATE_PRIVATE_KEY"]' >/dev/null
  # Only repository admins create release tags. Nobody moves or deletes them.
  jq -n '{
    name: "Only maintainers create desktop tags", target: "tag", enforcement: "active",
    bypass_actors: [{actor_type:"RepositoryRole", actor_id:5, bypass_mode:"always"}],
    conditions: {ref_name: {include:["refs/tags/desktop-v*"], exclude:[]}},
    rules: [{type:"creation"}]
  }' | gh api --method POST "repos/$public/rulesets" --input - >/dev/null
  jq -n '{
    name: "Keep desktop tags fixed", target: "tag", enforcement: "active",
    conditions: {ref_name: {include:["refs/tags/desktop-v*"], exclude:[]}},
    rules: [{type:"update"}, {type:"deletion"}]
  }' | gh api --method POST "repos/$public/rulesets" --input - >/dev/null
  # A single maintainer can merge their own PR after both GitHub Actions checks (app 15368) pass.
  jq -n '{
    name: "Protect main", target: "branch", enforcement: "active",
    conditions: {ref_name: {include:["refs/heads/main"], exclude:[]}},
    rules: [
      {type:"deletion"}, {type:"non_fast_forward"},
      {type:"pull_request", parameters:{
        required_approving_review_count:0, dismiss_stale_reviews_on_push:true,
        require_code_owner_review:false, require_last_push_approval:false,
        required_review_thread_resolution:true}},
      {type:"required_status_checks", parameters:{
        strict_required_status_checks_policy:true,
        required_status_checks:[
          {context:"check", integration_id:15368},
          {context:"desktop", integration_id:15368}]}}
    ]
  }' | gh api --method POST "repos/$public/rulesets" --input - >/dev/null
  # Each ruleset read back in full: enforced, on the right refs, with the right
  # rules and bypass. Anything else, or any further ruleset, stops here.
  rulesets() { local ids id
    ids=$(gh api --paginate --slurp "repos/$public/rulesets" |
      jq -er --arg t "$1" '
        if type == "array" and all(.[]; type == "array") and
           all(.[][]; (.target | IN("branch","tag")) and (.id | type == "number" and . > 0 and . == floor))
        then .[][] | select(.target == $t) | .id else error("unexpected ruleset listing") end') || return 1
    for id in $ids; do gh api "repos/$public/rulesets/$id" || return 1; done; }
  rulesets tag | jq -s -e '
    map({name, target, enforcement, ref: .conditions.ref_name, rules: ([.rules[].type] | sort),
         bypass: .bypass_actors}) | sort_by(.rules) == [
      {name:"Only maintainers create desktop tags", target:"tag", enforcement:"active", ref:{include:["refs/tags/desktop-v*"], exclude:[]}, rules:["creation"],
       bypass:[{actor_type:"RepositoryRole", actor_id:5, bypass_mode:"always"}]},
      {name:"Keep desktop tags fixed", target:"tag", enforcement:"active", ref:{include:["refs/tags/desktop-v*"], exclude:[]}, rules:["deletion","update"],
       bypass:[]}]' >/dev/null
  rulesets branch | jq -s -e 'length == 1 and (.[0] |
    .name == "Protect main" and .target == "branch" and .enforcement == "active"
    and .conditions.ref_name == {include:["refs/heads/main"], exclude:[]}
    and .bypass_actors == []
    and ([.rules[].type] | sort) == ["deletion","non_fast_forward","pull_request","required_status_checks"]
    and (.rules[] | select(.type == "pull_request") | .parameters |
      .required_approving_review_count == 0 and .dismiss_stale_reviews_on_push
      and .require_code_owner_review == false
      and .require_last_push_approval == false and .required_review_thread_resolution)
    and (.rules[] | select(.type == "required_status_checks") | .parameters |
      .strict_required_status_checks_policy and
      ([.required_status_checks[] | "\(.context):\(.integration_id)"] | sort) == ["check:15368","desktop:15368"]))' >/dev/null
  gh api --method PATCH "repos/$public" --input - >/dev/null <<'JSON'
{"security_and_analysis": {
  "secret_scanning": {"status": "enabled"},
  "secret_scanning_push_protection": {"status": "enabled"}}}
JSON
  gh api "repos/$public" | jq -e '.security_and_analysis |
    .secret_scanning.status == "enabled" and .secret_scanning_push_protection.status == "enabled"' >/dev/null
  gh api --method PUT "repos/$public/private-vulnerability-reporting"
  gh api "repos/$public/private-vulnerability-reporting" | jq -e '.enabled == true' >/dev/null )
```

Allowing `duozokker` to approve their own release is weaker than using two independent reviewers, and is accepted because Zack has a single maintainer.

In **Settings → Environments → desktop-release**, turn off **Allow administrators to bypass configured protection rules** and save. GitHub’s [environment REST endpoint](https://docs.github.com/en/rest/deployments/environments#create-or-update-an-environment) omits this setting from its request and response schemas. The release job always signs, so without the environment secret no release is published.

### 6. Check what the repository can reach

A personal repository has no organisation runner groups, secrets or variables. Verify that it has zero self-hosted runners and zero repository secrets, and that its only repository variables are the two configured in step 3. The signing secret belongs to the release environment checked in step 5.

```bash
( set -euo pipefail
  gh api "repos/$public/actions/permissions" | jq -e '.enabled == false' >/dev/null
  gh api "repos/$public/actions/permissions/fork-pr-contributor-approval" |
    jq -e '.approval_policy == "all_external_contributors"' >/dev/null
  gh api "repos/$public/actions/permissions/workflow" |
    jq -e '.default_workflow_permissions == "read" and .can_approve_pull_request_reviews == false' >/dev/null
  gh api "repos/$public" | jq -e '.has_wiki == false' >/dev/null
  gh api "repos/$public/topics" | jq -e '(.names | sort) ==
    ["ai-agents","desktop-app","mcp","self-hosted","task-management","time-tracking","wiki"]' >/dev/null
  [[ $release_public_key =~ ^[0-9a-f]{64}$ ]]
  for resource in runners secrets variables; do
    gh api "repos/$public/actions/$resource?per_page=100" |
      jq -e --arg key "$resource" --arg signing "$release_public_key" \
        --arg feed "https://github.com/$public/releases/latest/download" '
        (.total_count | type == "number") and (.[$key] | type == "array") and
        .total_count == (.[$key] | length) and
        (if $key == "variables" then
          ([.variables[] | {name,value}] | sort_by(.name)) == [
            {name:"ZACK_DOWNLOADS_URL", value:$feed}, {name:"ZACK_UPDATE_PUBLIC_KEY", value:$signing}]
         else .total_count == 0 end)' >/dev/null
  done )
```

If a check fails, inspect the repository's **Settings → Actions → Runners** and **Secrets and variables → Actions**, correct the unexpected entry, and repeat the block.

### 7. Switch Actions on, last

```bash
( set -euo pipefail
  read -r -p "Verify admin bypass is disabled in $public → desktop-release. Type 'bypass disabled' to enable Actions: " confirmation
  test "$confirmation" = 'bypass disabled'
  gh api --method PUT "repos/$public/actions/permissions" -F enabled=true -f allowed_actions=all
  gh api "repos/$public/actions/permissions" | jq -e '.enabled == true and .allowed_actions == "all"' >/dev/null
  gh workflow run ci.yml --repo "$public" --ref main
  sleep 10
  run=$(gh run list --repo "$public" --workflow ci.yml --limit 1 --json databaseId | jq -e '.[0].databaseId')
  gh run watch --repo "$public" --exit-status "$run" )
```

The release workflow runs only on a `desktop-v*` tag, which only the repository admin can create, or a manual start, which builds and publishes nothing.

### 8. Check from outside

- [ ] Open a pull request from a fork with a test account. The `check` and `desktop` jobs wait for approval, run on GitHub-hosted runners, and their token is read-only.
- [ ] Start **Desktop release** manually on `main`. It builds and tests all three platforms and does not publish.
- [ ] Private vulnerability reporting opens the advisory form under **Security → Report a vulnerability**.

## Releasing a desktop version

The version lives in `package.json` (and the files `bun run release` keeps in step with it). A release is a tag on `main` whose name is `desktop-v` plus that version:

1. In the development repository, `bun run release <patch|minor|major>` bumps the versions and adds a `CHANGELOG.md` section; it does not tag. Merge that change, and bring it to the public repository with the next update (below).
2. In the public repository, a maintainer tags the merged commit and pushes the tag:

```bash
( set -euo pipefail
  git fetch origin
  git switch --detach origin/main
  version=$(jq -er .version package.json)
  git tag -a "desktop-v$version" -m "Zack desktop $version" origin/main
  git push origin "desktop-v$version" )
```

The workflow checks that the tag matches `package.json` and sits on `main`, builds and tests natively on Linux, Windows and macOS, and then waits: the publish job starts only after `duozokker` approves it. After approval it checks that all three builds carry the update key it signs for (a re-run after a key change stops there), signs `latest.json` (without the key the release stops there) and creates a GitHub Release with the three archives, `latest.json` and the Rust licence notices.

The public macOS build is ad-hoc signed, not notarised: macOS asks for confirmation on first start. Windows builds are unsigned.

## Later updates

Each update reaches the public repository as one exported commit:

```bash
( set -euo pipefail
  export ZACK_PUBLICATION_NAMES=/path/outside/git/publication-names.txt
  base="$(mktemp -d)"
  bun run publish:export "$base/tree" --commit origin/main --require-names
  git clone -q "git@github.com:$public.git" "$base/public"
  cd "$base/public"
  git switch -c "sync/$(date +%Y-%m-%d)"
  git rm -rq .
  cp -a "$base/tree"/. .
  git add -A
  git commit -q -m "Update $(date +%Y-%m-%d)"
  bun install --frozen-lockfile
  bun run publish:audit
  git push -u origin HEAD )
```

Then open a pull request from that branch. A change from a public pull request is applied to the development repository with `git format-patch` and `git am` on a branch there, reviewed like any other change, and comes back with the next update.
