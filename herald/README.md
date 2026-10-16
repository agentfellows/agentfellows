# agent-herald

Notices from agent systems to the people they work for: told once, at the right time, through the right channel, and never lost.

**Status:** design. Nothing here can be used yet; [RFC 0001](docs/rfcs/0001-first-version.md) proposes the first version.

## Why

Agents now run on schedules and in the background, without anyone watching. A person still has to hear when something needs them: an approval is waiting, work is stuck, a budget is nearly spent, a job failed. Applications usually send these alerts from wherever the event happens, and the same faults follow:

- **Lost:** the alert was to be sent after the change, and the process stopped first.
- **False:** the alert went out, and the change it announced was rolled back.
- **Noisy:** a loop sends the same alert a hundred times.
- **Badly timed:** a push at 3 a.m. for something that could wait, while the urgent one is buried.
- **Stuck to one channel:** moving from push to email means rewriting code.

## What it does

- **A durable outbox on your Postgres.** The application writes a notice in the same transaction as the change that caused it, so the notice exists if and only if the change committed, and it survives restarts.
- **The application says what happened; agent-herald decides how and when.** A notice has a kind, a severity, a title, a body, a link and a key. Routes, quiet hours, digests and how often one key may repeat are rules held as data.
- **Channels behind one trait.** [ntfy](https://ntfy.sh) first; email, chat apps, webhooks or an app's own push are each one more adapter.
- **Delivery with retries,** and a record of every attempt.
- **Acknowledgements,** so a notice someone has seen stops repeating.

## What it is not

- Not a push service: it uses ntfy, a mail server or a platform's push to deliver.
- Not messaging between agents: it is for an agent system telling people.

## Examples

- A support desk's agents escalate a ticket they cannot close: the on-call person gets a push now, even at night.
- A research agent's weekly run finishes: its summary goes into the morning digest.
- A spending limit is at 80%: one notice, not one per run.

## License

Apache 2.0.
