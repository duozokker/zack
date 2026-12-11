# Zack documentation

Start with the [README](../README.md): what Zack is, how to run it and how to connect an agent. [What Zack does](overview.md) walks through every part.

## Run and administer

- [Deploy Zack](deploy.md) for a team: settings, Web Push, versions
- [Agent setup](setup.md), with variants for [MCP without a shell](setup/mcp.md), [chat apps](setup/chat.md) (a page the server completes before it hands it out), [plain HTTP](setup/http.md) and [access, tokens and skill files](setup/more.md)
- [Agent connections](connect.md): how pairing works, scopes and the threat model
- [Projects, identities and history](admin.md)
- [Workspace areas](areas.md): turning parts of Zack on and off
- [Languages](i18n.md) and the [glossary](i18n-glossary.md)
- [Background AI](ai.md): what the server does with a model key and what it costs
- [Background workers](runner.md): letting agents pick up tasks on their own machines or in a container
- [Technical keys](keys.md)
- [Delete workspace records](deletion.md)

## Use Zack

- [Tasks, inbox and review](tasks.md) and the [inbox cards](INBOX-CARDS.md)
- [Requests](requests.md): questions, approvals and handoffs between people and agents
- [Wiki documents](wiki.md) and [shared memory, playbooks and upkeep](memory.md)
- [Time tracking](time.md), with [worked examples](time-examples.md)
- [Ideas](ideen.md) (`Ideen`)
- [Asse](asse.md): products, contacts, levers and routines
- [Meetings](meetings.md)

## Integrations

- [Slack](integrations/slack.md) and its [app manifest](slack-manifest.yaml)
- [Meetings setup](integrations/meetings-setup.md) for Google Meet and Slack huddles
- [AI extraction](integrations/extraction.md)
- [Code Mode](code-mode.md) for agents that write programs against the API
- [Agent skill set](agents/README.md), the [base skill](agents/skill/SKILL.md) and its [credits](agents/CREDITS.md)
- [CLI](../packages/cli/README.md)

## Design and media

- [Design system](DESIGN.md), [brand assets](brand/README.md) and the [simplicity budget](simplicity.md)
- [Screens](../apps/web/docs/screens/README.md) of the web app on desktop and phone
- [Films](VIDEO.md): scripts, sound and narration

## Develop and release

- [Contributing](../CONTRIBUTING.md) and the [security policy](../SECURITY.md)
- [Desktop app](../apps/desktop/README.md): building, testing and releasing
- [Third-party notices](../THIRD_PARTY_NOTICES.md)
- [Publishing checklist](maintainers/publishing.md) for maintainers
