# Meetings setup

Each step has a short instruction for a person and detailed browser instructions for an agent.
The agent instructions give the address, what to click, what values to use, what success looks
like and what to hand back. It needs no
judgement calls. Where only a human can act (a login, a second factor, an admin role), the agent
stops, says so in one sentence and waits.

Everything the agent hands back goes into Zack through `meeting.connect`, which takes the value
once, seals it and never returns it. There is no other way in, and no special path for agents:
the settings page in Zack calls the same operation.

## Google Workspace: 6 steps

You need a Workspace super admin and a Google Cloud project in the same organisation. Transcripts
need Business Standard or higher (Gemini notes: an edition or add-on with Gemini in Meet).

### 1. Cloud project

**You** create a project named `zack-meetings` in the Google Cloud console.

**Agent:** Open https://console.cloud.google.com/projectcreate. Project name: `zack-meetings`.
Use your Google Workspace organisation. Click "Create". Success: the project picker at
the top shows zack-meetings. Human needed: Google login and second factor.

### 2. APIs

**You** enable Meet, Admin SDK, Drive and Calendar for the project.

**Agent:** Open
https://console.cloud.google.com/flows/enableapi?apiid=meet.googleapis.com,admin.googleapis.com,drive.googleapis.com,calendar-json.googleapis.com
with project zack-meetings selected. Click "Next", then "Enable". Success: four green checks
(Google Meet REST API, Admin SDK API, Google Drive API, Google Calendar API).

### 3. Service account and key

**You** create a service account named `zack-meetings` and download a JSON key.

**Agent:** Open https://console.cloud.google.com/iam-admin/serviceaccounts/create. Name:
`zack-meetings`. Click "Create and continue", skip roles ("Continue"), click "Done". Open the new
account, tab "Keys", "Add key", "Create new key", type JSON, "Create". A file downloads. Hand back:
the file's full text as **GOOGLE_SERVICE_ACCOUNT_KEY**, and the account's "Unique ID" (a number,
also called OAuth 2 client ID) as **GOOGLE_CLIENT_ID**. If key creation is blocked ("Service
account key creation is disabled"), the organisation policy
"Disable service account key creation" is enforced: open
https://console.cloud.google.com/iam-admin/orgpolicies with the project selected, search for it,
"Manage policy", "Override parent's policy", rule "Off", "Set policy", then create the key again.
Human needed: changing the policy requires the role Organization Policy Administrator.

### 4. Domain-wide delegation

**You** authorise five scopes for the client ID in the Admin console.

**Agent:** Open https://admin.google.com/ac/owl/domainwidedelegation, click "Add new". Client ID:
GOOGLE_CLIENT_ID from step 3. OAuth scopes, exactly this one line:

```
https://www.googleapis.com/auth/admin.directory.user.readonly,https://www.googleapis.com/auth/meetings.space.readonly,https://www.googleapis.com/auth/meetings.space.settings,https://www.googleapis.com/auth/drive.meet.readonly,https://www.googleapis.com/auth/calendar.events.readonly
```

Click "Authorise". Success: a row with the client ID and five scopes. Human needed: super admin
login.

### 5. Transcripts and notes on by default

**You** enable automatic transcription and notes for everyone in the Admin console.

**Agent:** Open https://admin.google.com, then Menu, Apps, Google Workspace, Google Meet, "Meet
video settings" (there is no stable direct link). Select the top organisational unit. Set
"Automatic transcription" to on ("Meetings are transcribed by default") and "Automatic
note-taking" to on ("Gemini takes notes by default"), "Save" each. Success: both show on for the
top unit and no child unit overrides them. These settings apply to meetings created after the
change; Zack switches them on for older recurring meetings itself. This step decides whether
Zack has anything to read: if it is off, meetings arrive without text and the Meetings page says
so.

### 6. Hand back to Zack

**You** enter the admin email and the key on Zack's Meetings page.

**Agent:** Call `meeting.connect` with provider `google`, admin = the email of a Workspace super
admin (**GOOGLE_ADMIN_EMAIL**), serviceAccountKey = GOOGLE_SERVICE_ACCOUNT_KEY. For example:

```
zack meeting connect google --admin admin@example.com --service-account-key "$(cat zack-meetings.json)"
```

or in Code Mode `zack.meeting.connect({ provider: "google", admin: "admin@example.com", serviceAccountKey: "{…}" })`,
or the form on the Meetings page. Zack proves the delegation by listing the members before it
stores anything; an error names the step to fix. Success: `zack meeting status` shows Google
connected with no problem. Then delete the downloaded key file.

## Slack huddles: 4 steps

Zack's Slack app is already installed (see [slack.md](slack.md)). AI huddle notes need a paid
Slack plan; they never run with external people.

### 1. Update the manifest

**You** replace the Zack app manifest with the current version.

**Agent:** Open https://api.slack.com/apps, choose the app "Zack", left menu "App Manifest". Replace
the YAML with `docs/slack-manifest.yaml` from the Zack repository, with every `zack.example.com`
replaced by the host the current manifest uses. Click "Save Changes". Success: "Your app manifest
has been saved", and the scopes list includes canvases:read, channels:read, groups:read and
mpim:history.

### 2. Reinstall

**You** reinstall the app to grant the new permissions.

**Agent:** On the same app page, click "Reinstall to Workspace" in the yellow banner (or "Install
App" in the left menu, "Reinstall"), then "Allow". Success: "OAuth & Permissions" lists the new
scopes. The bot token stays the same; if Slack shows a different "Bot User OAuth Token", stop and
tell the owner: the server's SLACK_BOT_TOKEN has to change, which is not a Zack operation. Human
needed: a Slack workspace admin approval if the workspace requires it.

### 3. Switch it on in Zack

**You** enable Slack huddles on Zack's Meetings page.

**Agent:** Call `meeting.connect` with provider `slack` (`zack meeting connect slack`). Nothing is
handed back: Zack uses the bot token the server already has. Success: `zack meeting status`
shows Slack connected.

### 4. Notes on in every huddle channel

**You** invite Zack to the huddle channels and enable automatic AI notes in each.

**Agent:** For each channel where the team holds huddles: open it in Slack, send `/invite @Zack`.
Then click the channel name, tab "Settings", and turn on "Start AI notes automatically for every
huddle in #channel" (German interface: KI-Notizen automatisch starten). Success: the toggle is on.
Slack has no workspace-wide switch and none for DMs; for a huddle in a DM, share the notes canvas
with Zack in a DM afterwards.

## Checking it works

After the next meeting, `meeting.status` shows the last arrival per platform. It names in one
sentence what is wrong: a rejected key or scope (with the step number), meetings that arrive
without transcript or notes (step 5 for Google, step 4 for Slack), or no meeting for longer than
the team's usual rhythm.
