# rickover-mcp

Rickover's MCP tools as a library. `platform-mcp` mounts them beside the other apps' tools.

| Tool                     | Does                                                          |
|--------------------------|---------------------------------------------------------------|
| `rickover_alerts`        | the alerts raised now                                         |
| `rickover_acknowledge`   | says the user found an alert's cause (only when they ask)     |
| `rickover_qualification` | the user's qualification per standard                         |
| `rickover_results`       | the user's drill results                                      |
| `rickover_drill`         | the drill the user must respond to now, if any                |
| `rickover_oncall`        | who is on call and the next shifts                            |

Scheduling drills and changing the on-call rota are not tools: they are outward-facing and stay in the web app.

`RickoverTools::new(api_url, api_key)` takes the API URL (`DEFAULT_API_URL`) and the user's API key. The tools call
`{api_url}/mcp/v1/rickover/...`.

```bash
cargo test
```
