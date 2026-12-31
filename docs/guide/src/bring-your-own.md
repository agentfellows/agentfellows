# Bring your own layer

AgentFellows works with the models, tools and pages you already have, so you can swap any one part without changing the rest. We call this bring your own layer, or BYOL. Here is where each part plugs in.

| Part | How to bring it |
|---|---|
| Model | Any provider with an API compatible with Anthropic's, or a local model through Ollama. The [quickstart](quickstart.md#another-model) shows how |
| Harness | Set `harness` in the [agent's settings](agents.md#choose-a-harness) |
| Tools | A [webhook](tools.md#add-a-webhook-tool) in your application, or an MCP server |
| Skills | Folders with a `SKILL.md`, in the project's [skill library](skills.md#save-it-to-the-library) |
| Pages | Your own, with the [SDK](sdk.md) and [AG-UI events](show-runs.md) |
| Key store | A file, the macOS Keychain or Google Cloud. [The credential broker](credentials.md#choose-where-keys-are-kept) explains each |
| Database | Any Postgres, through `FELLA_DATABASE_URL` |

## Use several model providers

A provider profile names the service that runs an agent's model calls. Each agent chooses a profile and a model, so one project can use several providers, for example a local model for drafts and a hosted one for reviews.

A system made with `fella init` starts with one profile, named after the provider you chose there. A new agent in the console starts with that provider and the model you chose, and you can change both in the agent's settings at any time. The console's Models page lists your providers, and you can add more there whenever you need them.

A profile's fields:

| Field | What it is |
|---|---|
| `kind` | `anthropic`, or `compatible` for a provider with an API compatible with Anthropic's |
| `service_url` | The Agent Workspace service that runs the agents, such as the one in `FELLA_AW_URL` |
| `key_env` | The environment variable that holds the service's key. The key itself is never stored |
| `models` | The models to offer in the console, the first being the one a new agent starts with. An agent may use any other model the provider has |
| `upstream` | Which provider that service sends the model calls to, from its `aw/upstreams.toml`. Empty uses the service's default |

Here is how to add a second one:

```ts
const profile = await orThrow(
  fella.POST("/v1/profiles", {
    body: {
      name: "Second provider",
      kind: "compatible",
      service_url: process.env.FELLA_AW_URL!,
      key_env: "FELLA_AW_KEY",
      upstream: "deepseek",
    },
  }),
);
```

```python
profile = fella.create_profile(
    name="Second provider",
    kind="compatible",
    service_url=os.environ["FELLA_AW_URL"],
    key_env="FELLA_AW_KEY",
    upstream="deepseek",
)
```

`upstream` names a provider in `aw/upstreams.toml`, in your system's folder:

```toml
[upstream.deepseek]
kind = "compatible"
base_url = "https://api.deepseek.com/anthropic"
key_env = "DEEPSEEK_API_KEY"
```

Give the key to `agent-workspace` as its `key_env` variable: in `fella.toml`, name it under that process's `secrets`, with a service of your choice, and keep it there with your Mac's Keychain (`security add-generic-password -s SERVICE -a NAME -w`) or your desktop's keyring (`secret-tool store --label SERVICE service SERVICE account NAME`). Or set it in the environment where you start `fella`. Then restart the system.

The console's Models page shows every profile, and an admin can add or change one there.

## Next steps

- Choose each agent's harness and model in [Create and run agents](agents.md#choose-a-harness).
- Keep model keys in the store you prefer with [Connect outside services](credentials.md#choose-where-keys-are-kept).
