# agent-herald

Notices from agent systems to the people they work for: each one told once, at the right time, through the right channel, and kept safe until it is delivered. If your agents run in the background and a person needs to hear when something needs them, agent-herald is the part that tells them.

**Status:** the first version ([RFC 0001](docs/rfcs/0001-first-version.md)) is built and tested. The API will change before v0.1.0, and agent-herald isn't published yet.

## Why

Agents now run on schedules and in the background, without anyone watching. A person still has to hear when something needs them: an approval is waiting, work is stuck, a budget is nearly spent, a job failed. Applications usually send these alerts from wherever the event happens, and the same faults tend to follow:

- **Lost:** the alert was to be sent after the change, and the process stopped before it could.
- **False:** the alert went out, and the change it announced was rolled back.
- **Noisy:** a loop sends the same alert a hundred times.
- **Badly timed:** a push at 3 a.m. for something that could wait, while the urgent one gets buried.
- **Stuck to one channel:** moving from push to email means rewriting code.

## What it does

- **A durable outbox on your Postgres.** The application writes a notice in the same transaction as the change that caused it, so the notice exists if and only if the change committed, and it survives restarts.
- **The application says what happened; agent-herald decides how and when.** A notice has a kind, a severity, a title, a body, a link and a key. Routes, quiet hours, digests and how often one key may repeat are rules held as data.
- **Recipients as data.** A person is a name the application gives; agent-herald keeps their time zone, quiet hours, digest time and channels.
- **Channels behind one trait.** The first is a feed the application's own clients read ([ADR 0004](docs/decisions/0004-a-feed-channel-first.md)); [ntfy](https://ntfy.sh), email, chat apps, webhooks or a platform's push are each one more adapter.
- **Delivery with retries,** and a record of every attempt.
- **Acknowledgements,** so a notice someone has seen stops repeating.

## What it is not

- It isn't a push service. It delivers through ntfy, a mail server or a platform's push.
- It doesn't wake agents. An agent that has to act is started by the application's scheduler.
- It doesn't carry messages between agents. It is for an agent system telling people.

## Examples

- A support desk's agents escalate a ticket they cannot close: the on-call person gets a push right away, even at night.
- A research agent's weekly run finishes: its summary goes into the morning digest.
- A spending limit is at 80%: one notice goes out, instead of one per run.

## Using it

```rust
use agent_herald::{Config, FEED, Mode, Notice, Recipient, Rule, Severity, Worker};

// Once, in the migration step, as the owning role:
agent_herald::migrate(&mut owner).await?;
owner.batch_execute(&agent_herald::grant_sql("app")).await?;
// Or agent_herald::migrate_in(&tx) inside your own migration's transaction.

// Settings, which the application can let people edit:
agent_herald::put_recipient(&client, &Recipient::new("on-call")).await?;
agent_herald::set_channel(&client, "on-call", FEED, "").await?;
agent_herald::set_rules(&client, &[
    Rule::new(Mode::Now).severity(Severity::Urgent),
    Rule::new(Mode::Digest).severity(Severity::Info),
    Rule::new(Mode::Held),
]).await?;

// In the application's own transaction:
agent_herald::notify(&tx, &Notice::new("ticket.escalated", Severity::Urgent, "Ticket 812 needs you")
    .link("https://desk.example.com/tickets/812")
    .key("ticket-812")).await?;

// On its runtime:
let worker = Worker::new(pool, Config::new("on-call"));
tokio::spawn(async move { worker.run().await });

// In the API its clients read:
let messages = agent_herald::feed(&client, "on-call", after, 50).await?;
```

## Testing

`docker compose up -d --wait` starts Postgres on 127.0.0.1:5437; `cargo test` creates a database of its own for each test.

## License

Apache 2.0.
