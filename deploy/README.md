# Running AgentFellows on a server

The ways to run a whole system somewhere other than a laptop, as [RFC 0002](../docs/rfcs/0002-running-on-a-server.md) plans them. On a laptop, `fella init` and `fella up` remain the way.

## Images

| Image | Holds | Runs as |
|---|---|---|
| `ghcr.io/agentfellows/agentfellows` | `fella-server`, `fella-broker`, `fella-fs` and `git` | A user of its own, in `/data` |
| `ghcr.io/agentfellows/aw` | agent-workspace's `aw` and the Docker client | root, since it drives the host's Docker |

Each release pushes both, for `linux/amd64` and `linux/arm64`, tagged with its version. The command chooses the program: `fella-server serve` (the default), `fella-broker serve`, `fella-server migrate`.

To build them on Linux from a checkout, beside one of agent-workspace:

```sh
scripts/package.sh x86_64-unknown-linux-gnu ../agent-workspace
scripts/images.sh local
```

## Still to come

The compose file, the Helm chart, and the Railway and Render templates, in that order.
