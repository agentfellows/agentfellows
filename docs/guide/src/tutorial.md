# Tutorial: your first agent app

In this tutorial you build a small application that talks to an agent, step by step. By the end, your app gives the agent a question, follows its work as it happens, asks a follow-up in the same conversation and reads what each answer cost. It takes about fifteen minutes.

You can write it in TypeScript or in Python. Each step shows both, and the switch above an example changes them all.

## Before you start

This tutorial carries on from the [Quickstart](quickstart.md), so you'll need its system:

- `fella` running, started with `fella up -c ~/my-desk/fella.toml`.
- The settings file `~/my-desk/app.env`, which `fella init` wrote. It holds the server's address and the path to your application's key.
- [Node](https://nodejs.org) 24 or later, or [uv](https://docs.astral.sh/uv/) for Python.

## 1. Make a folder for your app

Make a new folder and add the [SDK](sdk.md), the client library for the AgentFellows API:

```sh,ts
mkdir desk && cd desk
echo '{ "type": "module" }' > package.json
npm install @agentfellows/sdk
```

```sh,python
mkdir desk && cd desk
```

With Python, `uv` adds the SDK when it runs the file, so there is nothing to install yet.

## 2. Connect to your server

Make a file called `desk.ts`, or `desk.py`, and start it with a client. The client reads the server's address and your application's key from the settings that `fella init` wrote:

```ts
import { readFileSync } from "node:fs";
import { createClient, orThrow } from "@agentfellows/sdk";

/** A setting `fella init` wrote to app.env. */
function setting(name: string): string {
  const value = process.env[name];
  if (!value) throw new Error(`${name} is not set: run with --env-file=PATH/app.env`);
  return value;
}

const fella = createClient({
  baseUrl: setting("FELLA_URL"),
  key: readFileSync(setting("FELLA_KEY_FILE"), "utf8").trim(),
});
```

```python
import os
import sys
from pathlib import Path

from agentfellows import ApiError, Client


def setting(name: str) -> str:
    """A setting `fella init` wrote to app.env."""
    value = os.environ.get(name)
    if not value:
        raise SystemExit(f"{name} is not set: run with --env-file PATH/app.env")
    return value


fella = Client(
    base_url=setting("FELLA_URL"),
    key=Path(setting("FELLA_KEY_FILE")).read_text().strip(),
)
```

Your application's key stays on your machine and in your backend. A page in a browser talks to your backend, which then calls the server, so the key never reaches the browser.

## 3. Make your agent

An agent is a [member](concepts.md) of your project with settings: its instructions, the model it thinks with, its harness and a daily budget. This step makes an agent called Ada the first time the app runs, and finds her again after that.

Ada uses the `talk` harness, which answers in words and needs no sandbox. That keeps this first app quick to run. Later, you can give an agent a sandbox and [tools](tools.md).

```ts
/** Ada's id, making her the first time. */
async function ada(): Promise<string> {
  const { members } = await orThrow(fella.GET("/v1/members"));
  let agent = members.find((m) => m.kind === "agent" && m.name === "Ada");
  if (!agent) {
    const { groups } = await orThrow(fella.GET("/v1/groups"));
    const group =
      groups[0] ?? (await orThrow(fella.POST("/v1/groups", { body: { name: "Desk" } })));
    agent = await orThrow(
      fella.POST("/v1/members", {
        body: { kind: "agent", name: "Ada", group_id: group.id },
      }),
    );
  }
  const settings = await fella.GET("/v1/agents/{id}", {
    params: { path: { id: agent.id } },
  });
  if (settings.response.status !== 404) return agent.id;

  // The model is reached through agent-workspace, with the key the server holds.
  const { profiles } = await orThrow(fella.GET("/v1/profiles"));
  const profile =
    profiles.find((p) => p.name === "Local") ??
    (await orThrow(
      fella.POST("/v1/profiles", {
        body: {
          name: "Local",
          kind: "compatible",
          service_url: setting("FELLA_AW_URL"),
          key_env: "FELLA_AW_KEY",
        },
      }),
    ));
  await orThrow(
    fella.PUT("/v1/agents/{id}/settings", {
      params: { path: { id: agent.id } },
      body: {
        instructions: "Answer in a few plain sentences.",
        profile_id: profile.id,
        model: setting("FELLA_MODEL"),
        harness: "talk",
        daily_budget_usd: 1,
        tools: [],
      },
    }),
  );
  return agent.id;
}
```

```python
def ada() -> str:
    """Ada's id, making her the first time."""
    members = fella.list_members()["members"]
    agent = next((m for m in members if m["kind"] == "agent" and m["name"] == "Ada"), None)
    if agent is None:
        groups = fella.list_groups()["groups"]
        group = groups[0] if groups else fella.create_group(name="Desk")
        agent = fella.add_member(kind="agent", name="Ada", group_id=group["id"])
    try:
        fella.get_agent(agent["id"])
        return agent["id"]
    except ApiError as error:
        # 404 means the member has no settings yet.
        if error.status != 404:
            raise

    # The model is reached through agent-workspace, with the key the server holds.
    profiles = fella.list_profiles()["profiles"]
    profile = next((p for p in profiles if p["name"] == "Local"), None)
    if profile is None:
        profile = fella.create_profile(
            name="Local",
            kind="compatible",
            service_url=setting("FELLA_AW_URL"),
            key_env="FELLA_AW_KEY",
        )
    fella.revise_agent(
        agent["id"],
        instructions="Answer in a few plain sentences.",
        profile_id=profile.get("id"),
        model=setting("FELLA_MODEL"),
        harness="talk",
        daily_budget_usd=1,
        tools=[],
    )
    return agent["id"]
```

The daily budget of $1 is the most Ada can spend in a day. You can read more about limits in [Budgets](budgets.md).

## 4. Ask a question and follow the run

A run is one piece of work by one agent, from a task to an answer. You start one with the agent and the task. This app also gives each run two things:

- **A label, `thread:desk`.** Runs that share a `thread:` label form one conversation, so the agent remembers what was said before.
- **A budget for the run, `budget_usd`.** This run can spend at most this much.

While the run works, the server describes it as a stream of [run events](show-runs.md). The app prints each event's type as it arrives, then the answer and what the run cost:

```ts
/** Asks Ada one question in the conversation, and prints what happens. */
async function ask(agentId: string, task: string): Promise<void> {
  const started = await orThrow(
    fella.POST("/v1/runs", {
      body: { agent_id: agentId, task, labels: ["thread:desk"], budget_usd: 0.5 },
    }),
  );

  // Each request waits up to 20 seconds for new events.
  let known = 0;
  for (let ended = false; !ended; ) {
    const page = await orThrow(
      fella.GET("/v1/runs/{id}/ag-ui", {
        params: { path: { id: started.id }, query: { known, wait: 20 } },
      }),
    );
    // An event is an AG-UI object: its `type`, then fields that depend on the type.
    for (const { event } of page.events.slice(known)) {
      console.log("event:", (event as { type: string }).type);
    }
    known = page.events.length;
    ended = page.ended;
  }

  const run = await orThrow(
    fella.GET("/v1/runs/{id}", { params: { path: { id: started.id } } }),
  );
  if (run.outcome !== "done") throw new Error(`The run ended ${run.outcome}: ${run.reason}`);
  console.log(`\n${run.answer}\n\nThis answer cost $${(run.cost_usd ?? 0).toFixed(4)}.\n`);
}
```

```python
def ask(agent_id: str, task: str) -> None:
    """Asks Ada one question in the conversation, and prints what happens."""
    started = fella.request_run(
        agent_id=agent_id, task=task, labels=["thread:desk"], budget_usd=0.5
    )

    # Each request waits up to 20 seconds for new events.
    known = 0
    ended = False
    while not ended:
        page = fella.run_ag_ui(started["id"], known=known, wait=20)
        for item in page["events"][known:]:
            print("event:", item["event"]["type"])
        known = len(page["events"])
        ended = page["ended"]

    run = fella.get_run(started["id"])
    if run["outcome"] != "done":
        raise SystemExit(f"The run ended {run['outcome']}: {run['reason']}")
    print(f"\n{run['answer']}\n\nThis answer cost ${run.get('cost_usd') or 0:.4f}.\n")
```

## 5. Ask a follow-up in the same conversation

Finish the file by making Ada, then asking her two questions. The second refers to the first, which works because both runs share the `thread:desk` label:

```ts
const agentId = await ada();
await ask(agentId, "What is a message queue?");
await ask(agentId, "When would I choose one over calling a service directly?");
```

```python
agent_id = ada()
ask(agent_id, "What is a message queue?")
ask(agent_id, "When would I choose one over calling a service directly?")
```

## 6. Run it

```sh,ts
node --env-file="$HOME/my-desk/app.env" desk.ts
```

```sh,python
uv run --env-file "$HOME/my-desk/app.env" --with agentfellows desk.py
```

You'll see each run's events as they arrive, starting with `RUN_STARTED` and ending with `RUN_FINISHED`, then Ada's answer. Her second answer builds on the first one.

With the local model from the Quickstart, each answer costs $0.0000, because the price table sets that model's price to zero. With an API provider, you'll see what each answer really cost.

## See it in the console

The [console](console.md) shows the same runs, with what each cost, and every step in the audit log. It comes with the server, and the console's page explains how the first person signs in.

## What you built

Your app now does the things every agent app needs: it makes an agent once, starts runs with a budget, follows each run as it works, keeps a conversation going and reads what each answer cost.

## Next steps

- Give Ada [tools](tools.md), so she can act on the world, and require a person's [approval](approvals.md) for the sensitive ones.
- Show runs on a page as they happen, with [run events](show-runs.md).
- Set spending limits for a whole project or team with [budgets](budgets.md).
- Read the [core concepts](concepts.md) for the words the guide uses.
