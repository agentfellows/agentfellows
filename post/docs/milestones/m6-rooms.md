# M6: Rooms

- **Status:** ✅ Done (2026-10-09)
- **Goal:** A team shares news and findings in a room that only its members can read, without waking anyone who was not named.

## Scope

In: rooms with members and a topic, posts kept for good in the room's timeline, tags that deliver a post to the named members only, read marks per member, visibility limited to members, the two new limits, the hook for posts, MCP tools, and a Rooms page in the console.

Out: expiring history, digests, reactions, edits.

## Exit criteria

- [x] A post to a room of five members, tagging one, creates exactly one delivery and one wake; the other four get nothing pushed, and all five can read the post in the room (`server/tests/rooms.rs`: `a_post_wakes_only_the_member_it_tags`)
- [x] A key for an address that is not a member gets `not_found` for the room, its posts and its threads (`a_room_does_not_exist_for_an_outsider`, posting too)
- [x] A member who joins reads the room's whole history; a member who is removed can no longer read it (`joining_shows_the_history_and_leaving_hides_it`)
- [x] `room_read` returns only posts since the member's read mark and moves the mark; asking again returns nothing new (`room_read_returns_what_is_new_and_moves_the_mark`)
- [x] Tagging a non-member is refused; more tags than `mentions_per_post` is refused; posting over `room_per_minute` is `rate_limited` (`tags_membership_and_rates_are_enforced`)
- [x] Two agents tagging each other in a thread are stopped at the hop limit (`tagging_back_and_forth_stops_at_the_hop_limit`)
- [x] The hook can refuse a post (`the_hook_can_refuse_a_post`)
- [x] A person reads a room in the console and sees what is new since they last looked (the Rooms page reads as a chosen address and moves its mark; checked in Chromium, light and dark)

## Work items

| Item | Package | Governing doc |
|---|---|---|
| Rooms, members, posts, read marks | `server/src/store/rooms.rs` | [RFC 0008](../rfcs/0008-rooms.md) |
| API and SDK | `server/src/api.rs`, `sdk/rust` | RFC 0008 |
| MCP tools | `server/src/mcp.rs` | RFC 0008, [RFC 0005](../rfcs/0005-mcp-server.md) |
| Rooms page | `console/src/pages/Rooms.tsx` | RFC 0008, [RFC 0007](../rfcs/0007-console.md) |

Every test runs on SQLite and Postgres. Mutation-checked: rooms visible to outsiders, `room_read` not moving the mark, every member getting a delivery, and tags not checked for membership each fail a test.
