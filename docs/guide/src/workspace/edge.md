# The edge

The edge is a small container that sits between the sandbox and everything else. The sandbox's network connects to the edge and to nothing else, so every connection the agent makes passes through it.

It has two doors:

- **The model door, `:8080`,** forwards model and tool calls to the gateway, adding the edge secret.
- **The proxy door, `:3128`,** connects to the hosts the session allows and turns the rest away.

The edge is `aw` itself, built for Linux, and its image holds no shell and no other program.

## What you set in the session file

```yaml
network:
  egress: deny                       # the default
  allow: [github.com, registry.npmjs.org]
```

| You write | The agent can reach |
|---|---|
| Nothing, or `egress: deny` | The model and its tools only |
| `allow: [...]` | Those hosts too |
| `egress: allow` | Any public host |

## What is always blocked

These attempts fail whatever the session file says:

| Attempt | Why it fails |
|---|---|
| A connection that ignores the proxy | The sandbox has no route out, and resolves no outside names |
| An IP address instead of a name | Rules are written with host names |
| An allowed name that points at a private address | The address is checked when connecting |
| The machine running `aw`, or a cloud metadata address | Both are private or link-local |
| The gateway, directly | It isn't on the sandbox's network, and it requires the edge secret |

## What it records

The edge records `network.allowed` and `network.blocked`, with the host, the port and the bytes each way. Blocked attempts are visible, so a session that tried to reach somewhere it shouldn't have will show it.

## What it can't see

The edge sees which host a connection goes to, but not what is sent, because HTTPS stays encrypted. Allowing `github.com` lets the agent push to any repository its credentials reach, so it helps to allow only the hosts a task needs.

The person running `aw` chooses the edge, and a session can't change it.

## Next steps

- Set the session's budget and model with [the gateway](gateway.md).
- Write the network rules in [the session file](session-file.md).
