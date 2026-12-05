# The edge

The edge is a small container that sits between the sandbox and everything else. The sandbox's network connects to the edge and to nothing else, so every connection the agent makes passes through it.

It has two doors:

- **The model door, `:8080`**, forwards model and tool calls to the gateway, adding the edge secret.
- **The proxy door, `:3128`**, connects to the hosts the session allows, and refuses the rest.

The edge is `aw` itself, built for Linux, with no shell and no other program in its image.

## What you write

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

## What is always refused

Whatever the session file says:

| Attempt | Why it fails |
|---|---|
| A connection that ignores the proxy | The sandbox has no route out, and resolves no outside names |
| An IP address instead of a name | Rules name hosts |
| An allowed name that points at a private address | The address is checked when connecting |
| The machine running `aw`, or a cloud metadata address | Both are private or link-local |
| The gateway, directly | It is not on the sandbox's network, and demands the edge secret |

## What it records

`network.allowed` and `network.blocked`, with the host, the port and the bytes each way. Refused attempts are visible, so a session that tried to reach somewhere it should not have shows it.

## What it does not do

The edge sees which host a connection goes to, not what is sent: HTTPS stays encrypted. Allowing `github.com` allows the agent to push to any repository its credentials reach. Allow only the hosts a task needs.

The edge is chosen by the person running `aw`, never by a session.
