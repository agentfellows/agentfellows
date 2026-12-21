<div class="dots"><div>
<h1>A sandbox, a budget and a clock for any coding agent.</h1>
<p>Run Claude Code, OpenCode, pi, Kodelet or goose in a sandbox of its own. Your model key stays outside, and every step is recorded.</p>
<div class="cta"><a class="btn hot" href="quickstart.html">Quickstart</a><a class="btn" href="architecture.html">Architecture</a></div>
</div></div>

Agent Workspace runs an AI coding agent, such as Claude Code, OpenCode, pi, Kodelet or goose, in a sandbox of its own. You set how long the agent may run, what it may spend, which hosts it may reach and which model it may use. Your model key never enters the sandbox. A gateway outside it adds the key to each call and stops the session when the budget or the time runs out. Every step is recorded, so you can read back what the agent did and what it cost.

Run a session from the terminal with `aw`, or from an application through `aw serve`, an HTTP API with Go and Rust SDKs.

## Choose how to use it

<div class="choose">
<a href="quickstart.html"><b>Standalone</b><span>Use Agent Workspace directly in your own applications and infrastructure.</span><em>Installation guide →</em></a>
<a href="../agents.html"><b>With AgentFellows</b><span>Combine isolated execution with durable runs, governance and collaboration.</span><em>Platform integration →</em></a>
</div>

## The problem it solves

An application that gives work to a coding agent needs the same things every time: somewhere isolated to run it, a limit on what it spends and how long it runs, control over what it can reach, and a key that can't be stolen. Agents don't provide these. Each harness has its own settings, and any limit set inside the agent is one that the agent, or a prompt that misleads it, can switch off.

Agent Workspace provides these things once, outside the agent, for every harness it runs. It doesn't replace the agent, and the harness keeps its own reasoning, tools and prompts.

## How it works

<div class="flow">
<div class="app"><i>1</i><b>You or your application</b><small>A session file, and a prompt or a terminal</small></div>
<span>↓</span>
<section>
<strong>Agent Workspace, on your machine</strong>
<div class="wide"><i>2</i><b>aw</b><small>Starts the session, and holds the gateway: your key, the budget and the clock</small></div>
<div><i>3</i><b>Sandbox</b><small>The agent and its workspace, with no route out</small></div>
<div><i>4</i><b>Edge</b><small>The sandbox's only way out</small></div>
</section>
<span>↓</span><span>↓</span>
<div class="out"><b>Model</b><small>Anthropic, or Ollama and others</small></div>
<div class="out"><b>Allowed hosts</b><small>GitHub, npm and those you list</small></div>
</div>

1. **You or your application** describe the session: the workspace, the agent, the time, the budget and the network.
2. **`aw`** makes a fresh sandbox and edge for it, and runs the gateway, which holds your key.
3. **The agent** works in the sandbox, on its workspace. It has a session token, which works only through the gateway.
4. **The edge** passes model calls to the gateway and other traffic to the hosts you allowed, and turns the rest away.

When the session ends, you have the agent's output, an outcome, what it cost and a record of every step.

## What you can do

<div class="groups">
<div><div><b>Understand it</b><small>The parts and how they talk.</small></div><nav><a href="architecture.html">Architecture</a><a href="communication.html">How the agent communicates</a><a href="sessions.html">A session, start to end</a></nav></div>
<div><div><b>Limit it</b><small>What a session may do.</small></div><nav><a href="edge.html">The edge</a><a href="gateway.html">The gateway</a><a href="security.html">Security</a></nav></div>
<div><div><b>Run it</b><small>Sessions, agents and images.</small></div><nav><a href="session-file.html">The session file</a><a href="agents.html">Agents and sandboxes</a><a href="own-image.html">Your own image</a></nav></div>
<div><div><b>Build on it</b><small>Sessions for your application.</small></div><nav><a href="serve.html">For applications</a><a href="commands.html">Commands</a></nav></div>
</div>

## Status

Agent Workspace is built from source until its first release, and the API and the session file may change before 1.0. It runs on macOS and Linux, and it has been tested there with real agents. Sessions run on one machine. Its code is at [github.com/agentfellows/agent-workspace](https://github.com/agentfellows/agent-workspace), under the Apache License 2.0. [AgentFellows](../introduction.md) runs its agents on it.

## Next steps

- Run a first session with the [Quickstart](quickstart.md).
- See where it fits beside other tools in [How it compares](compared.md).
