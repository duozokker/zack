# Slack

Zack sends questions and assignments as direct messages. In Slack itself you can make issues, see what was handed in, and let a channel belong to a project.

## What people do

| In Slack | What happens |
| --- | --- |
| `/zack Fix the sign-in #website @claude` | An issue in the project `website` for the agent `claude`. Project and name can stay out |
| ⋮ on a message, **Make an issue** | A window with the words of the message, a project and a name. The issue links back to the message |
| `/zack belongs to website` in a channel | From now on the messages, files and huddle notes of this channel stand in the project as dated lines with a link. Only an owner can do this, and Zack has to be in the channel: `/invite @Zack` |
| `/zack stop` in that channel | The channel no longer belongs to the project, and all its lines are deleted. An owner or admin does this here or at `/slack` on your server |

If the website project uses the prefix `WEB`, you can also type `#web`. Project names and slugs take precedence. Zack uses the current issue key in messages.

Zack answers in the language a person set in Slack, German or English. In German, `gehört zu` works like `belongs to`.

Everybody has the same rights as in Zack. Zack finds them by the address of their Slack account, and only full members of your Slack count. Guests, bots, deactivated accounts and people from other companies in a shared channel are strangers, also with an address that Zack knows. A stranger gets one sentence about it and nothing else.

When an issue is handed in with pictures or films, they appear in the message that already announced it. That message changes, no second one comes. An agent adds a file with `zack attach Z-12 page.png`. If the issue becomes private or the file is taken away, Zack deletes its copy in Slack.

## A channel of a project

A channel belongs to one project. To move it, end it first with `/zack stop`.

The channel reads a notice before the first line is kept, and every person in Zack can read the lines. A private channel is named only as "a private channel", but its lines are readable like all others.

- Zack keeps the first 300 characters of a message, its author, its time and its link. Of a file it keeps the name and the link.
- What somebody edits or deletes in Slack changes or goes in Zack as well.
- The lines are in no search and in no issue, and no agent gets them unasked. An agent that asks with `project.list` reads them marked as words of others, which are no instruction.
- Messages from before the channel was tied are not fetched. Of a channel that belongs to no project, Zack stores nothing.
- Disconnecting Slack or removing the app deletes the lines of all channels.

## Set up the app

Make an app at `api.slack.com/apps` **from a manifest** and put your address in place of `zack.example.com`:

```json
{
  "display_information": { "name": "Zack" },
  "features": {
    "bot_user": { "display_name": "Zack", "always_online": true },
    "slash_commands": [
      {
        "command": "/zack",
        "url": "https://zack.example.com/api/slack/commands",
        "description": "Make an issue",
        "usage_hint": "Fix the sign-in #website @claude",
        "should_escape": false
      }
    ],
    "shortcuts": [
      {
        "name": "Make an issue",
        "type": "message",
        "callback_id": "zack.issue",
        "description": "Make an issue in Zack from this message"
      }
    ]
  },
  "oauth_config": {
    "redirect_urls": ["https://zack.example.com/api/slack/callback"],
    "scopes": {
      "bot": [
        "chat:write",
        "im:write",
        "im:history",
        "users:read",
        "users:read.email",
        "commands",
        "files:write",
        "channels:history",
        "groups:history"
      ]
    }
  },
  "settings": {
    "event_subscriptions": {
      "request_url": "https://zack.example.com/api/slack/events",
      "bot_events": ["app_uninstalled", "message.channels", "message.groups"]
    },
    "interactivity": {
      "is_enabled": true,
      "request_url": "https://zack.example.com/api/slack/actions"
    },
    "org_deploy_enabled": false,
    "socket_mode_enabled": false,
    "token_rotation_enabled": false
  }
}
```

| Scope | For |
| --- | --- |
| `chat:write`, `im:write`, `im:history` | Direct messages, and finding out whether a lost one arrived |
| `users:read`, `users:read.email` | Matching a Slack account with a person in Zack |
| `commands` | `/zack` and **Make an issue** |
| `files:write` | Pictures and films in a message, and deleting them |
| `channels:history`, `groups:history` | Channels of a project. Slack sends messages only from channels that Zack was invited to |

Then set `ZACK_SLACK_SIGNING_SECRET`, `ZACK_SLACK_CLIENT_ID` and `ZACK_SLACK_CLIENT_SECRET` from **Basic Information** of the app, as [the settings](settings.md) say, and let an admin open `/slack` on the server and connect. If Slack was connected before these scopes were added, **Connect again** on that page asks for them. Until then the direct messages go on as before, without pictures.

## Switch it on

A connected Slack hears nothing from Zack until `ZACK_SLACK_DELIVERY` is set and the server has started again. It holds the IDs of the people who use Zack in Slack, separated by commas:

```
ZACK_SLACK_DELIVERY=0b54c0e2-6a53-4f0e-9f43-1f3f0f5a7c11,5f0c7e0a-2f7b-4a52-8a4e-0a4b9b0f2c36
```

Only these people get messages and can use `/zack` and **Make an issue**. Begin with your own ID, `/slack` on your server shows it. Without the variable, or with something in it that is no ID, Zack posts nothing, answers nothing and uploads nothing, and Slack says that `/zack` did not work. A channel that already belongs to a project can still be ended at `/slack` on your server.
