# RFC 0032: A room's lead, and who is in the room

**Status:** Proposed and built, 2026-11-17. Builds on [RFC 0021](0021-agents-talking-to-each-other.md) (rooms).

## Summary

In a room every agent answers every message a person says. With two agents that is a conversation; with five it is five answers to each question, most of them saying nothing new, and every one of them paid for. The agents a room was opened with are also its agents for good: a person cannot bring in one more or let one go.

This RFC adds a lead, and lets a person change who is in the room:

- `POST /v1/rooms` takes `lead`, one of `agents`, as well.
- `PUT /v1/rooms/{id}/lead` with `{"lead": "<agent>"}` chooses the lead, and `{"lead": null}` lets every agent answer again.
- `POST /v1/rooms/{id}/members` with `{"agent": "<agent>"}` adds an agent of the project, which then reads the room's whole history. A room has at most eight agents.
- `DELETE /v1/rooms/{id}/members/{agent}` takes one out. The last agent stays, and an agent taken out stops leading.

A room answers with its lead in `lead_id`.

## Who answers

- **Without a lead,** as before: every agent in the room is woken by what a person says, unless the message names agents, as `@Name`: then only they are.
- **With a lead,** what a person says wakes the lead, and the agents the person names, as `@Name` or `@` and the first word of the name. The lead is told it leads, and the names of the others to call on.
- **The lead's answer wakes the agents it names,** each told it was named and to do what was asked of it. No other agent's answer wakes anyone, so agents never answer each other in a loop.

## Who may

A person, with their session, as for everything in a room. Each change is in the audit chain: `room.lead_set`, `room.member_added`, `room.member_removed`.

## Not in this RFC

- **People other than the one who opened the room.** A room is still one person's with agents.
- **An agent asking to bring in another.** It can name an agent already in the room; adding one is a person's.
