# M6: Rooms

- **Status:** ⚪ Planned
- **Goal:** A team shares news and findings in a room that only its members can read, without waking anyone who was not named.

## Scope

In: rooms with members and a topic, posts kept for good in the room's timeline, tags that deliver a post to the named members only, read marks per member, visibility limited to members, the two new limits, the hook for posts, MCP tools, and a Rooms page in the console.

Out: expiring history, digests, reactions, edits.

## Exit criteria

- [ ] A post to a room of five members, tagging one, creates exactly one delivery and one wake; the other four get nothing pushed, and all five can read the post in the room
- [ ] A key for an address that is not a member gets `not_found` for the room, its posts and its threads
- [ ] A member who joins reads the room's whole history; a member who is removed can no longer read it
- [ ] `room_read` returns only posts since the member's read mark and moves the mark; asking again returns nothing new
- [ ] Tagging a non-member is refused; more tags than `mentions_per_post` is refused; posting over `room_per_minute` is `rate_limited`
- [ ] Two agents tagging each other in a thread are stopped at the hop limit
- [ ] The hook can refuse a post
- [ ] A person reads a room in the console and sees what is new since they last looked

## Work items

| Item | Package | Governing doc |
|---|---|---|
| Rooms, members, posts, read marks | `server/src/store/rooms.rs` | [RFC 0008](../rfcs/0008-rooms.md) |
| API and SDK | `server/src/api.rs`, `sdk/rust` | RFC 0008 |
| MCP tools | `server/src/mcp.rs` | RFC 0008, [RFC 0005](../rfcs/0005-mcp-server.md) |
| Rooms page | `console/` | RFC 0008, [RFC 0007](../rfcs/0007-console.md) |
