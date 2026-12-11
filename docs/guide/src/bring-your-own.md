# Bring your own layer (BYOL)

AgentFellows works with the models, tools and pages you have.

| Part | How to bring it |
|---|---|
| Model | A local model through Ollama, or any provider with an API compatible with Anthropic's. See the [quickstart](quickstart.md#2-make-a-system) |
| Harness | Set `harness` in the [agent's settings](agents.md#choose-a-harness) |
| Tools | A [webhook](tools.md#add-a-tool) in your application, or an MCP server |
| Skills | Folders with a `SKILL.md`, in the project's [skill library](agents.md#skills) |
| Pages | Your own, with the [SDK](sdk.md) and [AG-UI events](show-runs.md) |
| Key store | A file, the macOS Keychain or Google Cloud. See [the credential broker](credentials.md#where-keys-are-kept) |
| Database | Any Postgres. Set `FELLA_DATABASE_URL` |

## Use several models

A provider profile names the service that runs an agent. Each agent chooses a profile and a model, so one project can use several providers:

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

Put the key in `env/agent-workspace` and restart the system.
