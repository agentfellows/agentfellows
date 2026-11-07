# RFC 0014: Conversations

**Status:** Accepted, 2026-11-02. Steps 1, 2 and 3 built. Builds on agent-lore's RFC 0001 (the memory pack) and this server's runs and labels.

## Summary

A run is short-lived: a new sandbox, one task. When a person talks to an agent in a thread, each message is a new run, and today the earlier messages reach it only through the memory pack, as "notes, not instructions", mixed with lessons chosen for relevance. A follow-up such as "try now" then reads as a task with nothing in it. This RFC gives a run that continues a conversation the conversation itself: the recent exchanges verbatim, placed before the new message as a conversation, with older ones folded into a summary. Memory keeps its own job, notes chosen by relevance.

## How others do it

Agent platforms keep two kinds of memory apart. Short-term is the conversation: AWS AgentCore keeps each session's events and gives back the last turns; LangGraph keeps a checkpoint per thread; a coding harness keeps the whole session as its context and summarises older parts when it grows ("compaction"). Long-term is what is worth keeping across conversations: facts, preferences and summaries extracted in the background and found by relevance (AgentCore's long-term memory, LangGraph's store, Letta's archive), with a small block always in the prompt (Letta's core memory, a coding harness's memory files). The conversation is given as a conversation; memory as notes.

## The design

```mermaid
flowchart TB
    subgraph prompt["A run's prompt"]
        i["Instructions"]
        m["Memory: relevant notes, never the conversation's own episodes"]
        c["The conversation: a summary of earlier, then the latest exchanges verbatim"]
        t["The newest message: the task"]
    end
    i --> m --> c --> t
```

1. **A conversation is the runs of one agent with the same `thread:` label,** in time order, the application choosing the label as it does today. Nothing new is stored for step 1: each exchange is a run's task and its answer.
2. **It ends after a quiet gap,** six hours with no run in it by default. A run after the gap begins a new one.
3. **The latest exchanges are given verbatim,** newest kept first within a budget (6,000 characters by default, each answer cut at 1,500), at most six, under "The conversation so far", each as what was asked and what the agent answered. Then "The newest message", the task.
4. **The memory pack leaves the conversation out:** while a run has a conversation, the pack's thread part is not built, so the same exchange is not given twice, once as a note.
5. **Trust carries over.** An answer from a run that read outside content may carry an instruction a stranger wrote; such an exchange is marked as drawing on outside content, and the run is treated as having read outside content, as an untrusted note in its pack is today.
6. **Summaries (step 2).** When a conversation outgrows the budget, the exchanges that fall out are folded into a running summary kept with the conversation, written by the project's cheapest model after a run ends, never during one. When the conversation ends, its summary becomes one episode in agent-lore.
7. **Core notes (step 3).** A short block of the agent's own, always in its prompt, which the agent and a person may edit: a person's preferences, the current focus.

## Why not keep the harness's session

Keeping one harness session open across runs, as a coding tool does, ties memory to one harness and one sandbox, grows the cost of every run, and keeps outside text in context for good. The server keeps the transcript instead, with a summary checkpoint: the same continuity, any harness or model, and the server chooses what is kept.

## Steps

1. **The conversation, verbatim.** The runs of the same agent and thread since the last quiet gap, within the budget, before the task; the pack's thread part left out while there is one; trust carried over. Exit: a person asks for something, the agent answers, the person says "try now", and the run's prompt holds the first exchange as conversation.
2. **Summaries.** Built: when a run of a conversation ends with exchanges fallen out of the budget and not yet folded, the server asks for a summary run of the same agent, labelled `summary:<thread>`, on the project's lowest compute tier if it has one, else the agent's own model, given its task alone, with no tools, memory, core notes or conversation, and counted in the agent's budget. Its answer, at most 2,000 characters, is the conversation's summary, given to later runs before the exchanges still verbatim, marked outside if anything it folded was. A summary run that fails or is refused leaves the summary as it was, for the next run to ask again. Each run already leaves its own episode in memory, so an ended conversation needs no other.
3. **Core notes.** Built: at most 2,000 characters an agent, after its instructions in every run but a summary run; written by a person with `PUT /v1/agents/{id}/core-notes`, or by the agent with the library tool `core_notes_set`, refused from a run that read outside content; recorded as `core_notes.set` with sizes, never text.

## Not in this RFC

A conversation inside one run, a person replying while the agent works; conversations between agents, which agent-post carries.
