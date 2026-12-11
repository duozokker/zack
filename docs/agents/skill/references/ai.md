# Background AI

Use this when a source says the model could not run, or when you were handed a source to evaluate yourself.

| Job | CLI | MCP |
| --- | --- | --- |
| Read a source handed to you | `zack source get 0b8c0f9e-6a51-4d3c-9a7e-2f4b1c6d8e90 --text` | `zack_source` with `{"action":"get","id":"0b8c0f9e-6a51-4d3c-9a7e-2f4b1c6d8e90","text":true}` |

A task titled "Quelle ohne KI auswerten" or "Sprachnotiz ohne KI auswerten" means the model was unavailable. Take the source ID from the task body, read the text, and file drafts that quote it as evidence; for a voice note, complete the task the body names. Budget and models are the owner's settings; never ask the owner for the API key in chat.

Read `zack docs get ai` or call `zack_docs` with `{"action":"get","name":"ai"}` for tiers, the budget rule and the measurement.
