# Zack Code Mode

Connect to `/mcp/code` with the same bearer token as the grouped MCP endpoint. Use
`search` with a query such as `task.status`, `wiki edit` or `weekly time report`
to find a few operations and their signatures. Use `execute` with a `code`
string containing an async function body. Await each operation and return only
the data needed to answer the request. When you need guidance, call
`return await zack.docs.get({ name: "skill/code-mode" })`.

- From a shell, use `zack run report.ts --json` or pipe a program to `zack run - --json`.
  Code executes on your configured server with your current profile. Keep credentials
  out of the source. Use `zack types` to print the server's declarations, which can
  be saved alongside a script for editor tooling.
- For HTTP clients, POST a JSON object with `code` and optional `dryRun` to
  `/api/v1/code`. The usual bearer or browser session applies. The response data
  contains `result`, `output` (argument arrays from calls to `console.log(...)`), and failure
  information if execution stops. The API description at `/api/v1/openapi.json`
  includes response schemas generated from operation return types. Fields that
  contain arbitrary JSON, such as audit snapshots, retain their open shape.
- For application code, the workspace package `@zack/client` exports
  `connectZack(origin, token)` and the generated `Zack` interface for normal REST
  operation calls. The standalone declarations are at `/api/v1/types.d.ts`.
  Regenerate after registry changes with `bun run client:generate`.

A program may run 10 seconds in total and use 150 ms of its own CPU time, 64
operation calls, 16 KiB of source and 16 KiB of logged output. Waiting
for an operation does not count as CPU time. Split larger batches into several
programs.

Sources accept JavaScript and erasable TypeScript (annotations and type declarations).
Execution provides plain JSON values. Write sequentially and inspect `completed`
and its audit event IDs after a failure before retrying. Each operation commits
independently. A rejected operation stops the whole program even if the script
wraps its call in `try/catch`. If an operation times out after dispatch, the
response identifies the operation and flags a possible commit for writes.

`dryRun: true` (shell `--dry-run`) runs reads and stops before the first write.
`nextWrite` shows that operation and the submitted arguments. A preview is not
validation or authorization of that write. The program cannot proceed past it
because subsequent calls may depend on the actual write result. Use the existing
`/mcp/readonly` endpoint when the client should only have read tools visible.
Use `/mcp` if the client works better with enumerated actions or you want the
client to prompt for approval before each individual call.

See the [three programs](agents/skill/references/code-mode.md).
