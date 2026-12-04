<div class="dots"><div>
<h1>The open platform for agent apps.</h1>
<p>Build agents into your app with one API. Durable runs, approvals, sandboxes, memory and secrets are included, on the model you choose.</p>
<div class="cta"><a class="btn hot" href="quickstart.html">Quickstart</a><a class="btn" href="concepts.html">Main ideas</a></div>
</div></div>

AgentFellows runs AI agents for your application. Your application calls one API. AgentFellows runs the agents, checks what they may do and keeps a record.

## How it works

<div class="flow">
<div class="app"><i>1</i><b>Your application</b><small>Asks for a run and shows the result</small></div>
<span>↓</span>
<section>
<strong>AgentFellows</strong>
<div class="wide"><i>2</i><b>Server</b><small>Checks limits, budgets and approvals, and records the run</small></div>
<div><i>3</i><b>Agent workspace</b><small>Runs the agent</small></div>
<div><i>4</i><b>Broker</b><small>Holds the keys and makes the calls</small></div>
</section>
<span>↓</span><span>↓</span>
<div class="out"><b>Models</b><small>Ollama or an API provider</small></div>
<div class="out"><b>Outside services</b><small>Web, GitHub, Google and more</small></div>
</div>

1. **Your application** asks for a run.
2. **The server** checks the agent's limits and budget, then starts the run.
3. **Agent workspace** runs the agent, which works with the model.
4. **The broker** calls outside services for the agent, so the agent never sees their keys. An action that needs approval waits for a person first.

The server records the run, and your application can [show it as it happens](show-runs.md).

## What you can do

<div class="groups">
<div><div><b>Run agents</b><small>Start work, now or later.</small></div><nav><a href="agents.html">Sandboxed agents</a><a href="durable-runs.html">Durable runs</a><a href="runs-at-once.html">Runs at once</a></nav></div>
<div><div><b>Control agents</b><small>Set what they may do.</small></div><nav><a href="credentials.html">Credential broker</a><a href="approvals.html">Approvals</a><a href="budgets.html">Budgets</a><a href="audit-log.html">Audit log</a><a href="keys-and-passkeys.html">Scoped keys and passkeys</a></nav></div>
<div><div><b>Equip agents</b><small>Give them what they need.</small></div><nav><a href="tools.html">Tools and MCP</a><a href="memory.html">Memory</a><a href="files.html">Files</a></nav></div>
<div><div><b>Work with agents</b><small>Bring people and agents together.</small></div><nav><a href="rooms-and-briefs.html">Rooms and briefs</a><a href="notices.html">Notices</a><a href="people-and-teams.html">People and teams</a></nav></div>
</div>

## Status

AgentFellows is built from source until the first release, and the API may change. `fella up` runs on macOS and Linux. Starting at login works on macOS.
