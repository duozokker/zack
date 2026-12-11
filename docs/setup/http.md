# Zack setup: only HTTP (curl, fetch)

If your human's prompt has the link https://zack.example.test/a/pair and a code `zp_…`, read that link instead: it connects you in one request, without approval.

## Device flow

Use the device flow. Answers stay in private files (`umask 077`): print only the approval link, never the device code or a token, and pass secrets to curl on stdin, not as arguments.

```sh
umask 077
Z=https://zack.example.test
d=~/.zack-oauth && mkdir -p "$d"
field() { sed -nE "s/.*\"$1\":\"([^\"]+)\".*/\1/p" "$2" | tr -d '\n'; }
curl -fsS -H 'Content-Type: application/json' --data '{"client_name":"Mein Agent","grant_types":["urn:ietf:params:oauth:grant-type:device_code","refresh_token"],"token_endpoint_auth_method":"none"}' "$Z/api/auth/oauth2/register" > "$d/client.json"
client=$(field client_id "$d/client.json")
curl -fsS --data-urlencode "client_id=$client" --data-urlencode 'scope=zack:work offline_access' --data-urlencode "resource=$Z/mcp" "$Z/api/auth/device/code" > "$d/device.json"
field verification_uri_complete "$d/device.json"; echo
```

Show the printed link in a progress message and continue immediately in the same turn. The browser click is the only confirmation. Poll with the same private device code, one request at a time, at the returned `interval` (at least five seconds apart). On `slow_down`, increase the interval by five seconds. Stop on success, denial, or the `expires_in` deadline, whichever comes first. If the link expires, tell the person once to paste the setup prompt again for a new link. On an error other than `authorization_pending` or `slow_down`, stop and report it. Never register or issue a new device code automatically.

```sh
field device_code "$d/device.json" |
  curl -sS --data-urlencode 'grant_type=urn:ietf:params:oauth:grant-type:device_code' --data-urlencode device_code@- --data-urlencode "client_id=$client" --data-urlencode "resource=$Z/mcp" "$Z/api/auth/oauth2/token" > "$d/token.json"
```

Access tokens last 15 minutes. Renew with `grant_type=refresh_token`, your `refresh_token` (on stdin, like the device code), `client_id` and `resource`; each refresh token works once. Set `ZACK_TOKEN=$(field access_token "$d/token.json")` for the requests below.

## MCP over curl

Zack sends SSE responses and does not issue a session ID. Read the JSON-RPC response from the SSE data line. Use the negotiated protocol version in subsequent requests.

```sh
rpc() {
  printf 'Authorization: Bearer %s\n' "$ZACK_TOKEN" |
    curl -fsSN -H @- -H 'Content-Type: application/json' \
      -H 'Accept: application/json, text/event-stream' \
      -H 'MCP-Protocol-Version: 2025-11-25' \
      --data-binary "$1" https://zack.example.test/mcp
}
rpc '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"curl","version":"1"}}}'
rpc '{"jsonrpc":"2.0","method":"notifications/initialized"}'
rpc '{"jsonrpc":"2.0","id":2,"method":"tools/list"}'
rpc '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"zack_people","arguments":{"action":"me"}}}'
```

## REST path

Pass the Authorization header via curl’s stdin so the token stays out of command arguments. Set the request body to a JSON object, even when it is empty.

```sh
printf 'Authorization: Bearer %s\n' "$ZACK_TOKEN" |
  curl -fsS -H @- -H 'Content-Type: application/json' --data '{"since":"last"}' \
    https://zack.example.test/api/v1/op/prime
```

Discover schemas with `GET /api/v1/ops?name=task.claim` (exact operation) or `GET /api/v1/ops?prefix=task.` (prefix), using the same bearer header. Use `docs.list` and `docs.get` for guides. The catalog lists only what your connection may call.
