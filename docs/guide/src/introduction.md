<div class="dots"><div>
<h1>The open-source backend for agent apps.</h1>
<p>Run your choice of agent harness with isolated execution, durable state, memory and governance through a single API. On your own infrastructure.</p>
<div class="cta"><a class="btn hot" href="quickstart.html">Quickstart</a><a class="btn" href="tutorial.html">Tutorial</a></div>
</div></div>

AgentFellows is an open-source backend for applications that run AI agents. Your application starts agent runs through one API, and AgentFellows runs each agent in its harness inside a sandbox, keeps its state and memory, and enforces approvals, budgets and an audit log.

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

Agent workspace is a project of its own, and it also runs without AgentFellows. You can read more in [Agent Workspace](workspace/introduction.md).

## What you can do

<div class="groups">
<div><div><b>Execute</b><small>Start work, now or later.</small></div><nav><a href="agents.html">Sandboxed agents</a><a href="durable-runs.html">Durable runs</a><a href="runs-at-once.html">Concurrent runs</a></nav></div>
<div><div><b>Govern</b><small>Set what agents may do.</small></div><nav><a href="credentials.html">Credential broker</a><a href="approvals.html">Approvals</a><a href="budgets.html">Budgets</a><a href="audit-log.html">Audit trail</a><a href="keys-and-passkeys.html">Access control</a></nav></div>
<div><div><b>Equip</b><small>Give them what they need.</small></div><nav><a href="tools.html">Tools &amp; MCP</a><a href="memory.html">Memory</a><a href="files.html">Files</a></nav></div>
<div><div><b>Collaborate</b><small>Bring people and agents together.</small></div><nav><a href="rooms-and-briefs.html">Rooms &amp; briefs</a><a href="notifications.html">Notifications</a><a href="people-and-teams.html">People &amp; teams</a></nav></div>
<div><div><b>Ecosystem</b><small>Open source, and usable alone.</small></div><nav><a href="workspace/introduction.html">Agent Workspace</a><a href="agent-top.html">agent-top</a><a href="tuff.html">Tuff</a></nav></div>
</div>

## Where to go next

- **New here?** The [Quickstart](quickstart.md) gets an agent answering on your machine in a few minutes.
- **Ready to build?** The [tutorial](tutorial.md) walks you through a small app, step by step.
- **Want the big picture first?** The [core concepts](concepts.md) explain the ideas the guide uses.

## Status

AgentFellows is early, and its API may still change between releases; each release's notes say what changed. `fella up` runs on macOS and Linux, and starting at login works on macOS.
