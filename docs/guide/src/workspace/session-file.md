# The session file

You describe a session in a YAML file, and `aw manifest validate FILE` checks it.

```yaml
version: 1
name: debug-checkout-service
duration: 75m

workspace:
  repository: https://github.com/acme/checkout-service
  commit: 918af23
  setup: ["npm ci"]

agent:
  harnesses: [claude-code]
  model: claude-sonnet-5-5
  permissions:
    mode: full

budget:
  tokens: 250000
  cost_usd: 5.00

network:
  egress: deny
  allow: [registry.npmjs.org]
```

## Fields

| Field | What it sets |
|---|---|
| `version`, `name` | `version` is always `1`, and `name` is a name for the session |
| `duration` | How long the agent may run, such as `15m` or `2h`. The clock starts after setup |
| `workspace.repository`, `commit` | A repository to clone, at a commit. When there is none, the workspace starts empty |
| `workspace.name` | Keeps the workspace under this name, for the next session that names it |
| `workspace.image` | The sandbox image. Each harness has a default |
| `workspace.setup` | Commands that run in the workspace before the clock starts |
| `agent.harnesses` | The agents allowed. The first one is used unless `--harness` picks another |
| `agent.model`, `small_model` | The models the gateway allows |
| `agent.effort` | `low`, `medium`, `high`, `xhigh` or `max` |
| `agent.permissions` | `mode: full` lets the agent act without asking, and it needs a sandbox. `allow` and `deny` list the harness's own tools |
| `budget.tokens`, `cost_usd` | Limits for the whole session |
| `network.egress`, `allow` | See [The edge](edge.md) |
| `tools.services` | Your application's MCP servers: a name, a URL and a token for each |
| `inputs`, `skills` | Files fetched before the session, mounted read-only at `/inputs` and `/skills` |

The agent's permissions are the harness's own rules, applied inside the sandbox. They shape what the agent does, while the sandbox, the edge and the gateway form the actual boundary.

The full description is in [RFC 0001](https://github.com/agentfellows/agent-workspace/blob/main/docs/rfcs/0001-session-manifest.md).

## Examples

The repository's `examples/manifests/` holds `hello.yaml` (the smallest session), `headless.yaml` (a prompt in, a result out), `local.yaml` (a local model), `persistent.yaml` (a workspace kept between sessions) and `checkout.yaml` (a repository and setup).

## Next steps

- Choose a harness and a sandbox in [Agents and sandboxes](agents.md).
- Run sessions from your application with [aw serve](serve.md).
