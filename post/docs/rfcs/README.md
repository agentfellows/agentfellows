# RFCs

Designs for components and interfaces. Template: [0000-template.md](0000-template.md).

| # | Title | Component | Status |
|---|---|---|---|
| [0001](0001-message-model-and-guarantees.md) | Message model and guarantees | `server/src/model.rs`, `server/src/store.rs` | Draft; built, except the `expired` state and retention |
| [0002](0002-http-api.md) | HTTP API | `server/src/api.rs`, `sdk/rust` | Implemented (M1 to M3) |
| [0003](0003-limits.md) | Limits | `server/src/store/limits.rs`, `server/src/store/wakes.rs` | Implemented (M3) |
| [0004](0004-hooks-and-wakes.md) | Hooks, wakes and keys for one address | `server/src/hooks.rs`, `server/src/server.rs` | Implemented (M4) |
| [0005](0005-mcp-server.md) | MCP server | `server/src/mcp.rs` | Implemented (M4) |
| [0006](0006-postgres-store.md) | The Postgres store | `server/src/store/db.rs`, `server/src/store/schema.rs` | Implemented (M5) |
| [0007](0007-console.md) | The console | `console/`, `server/build.rs`, `server/src/console.rs` | Implemented |
| [0008](0008-rooms.md) | Rooms | `server/src/store/rooms.rs`, `server/src/api.rs`, `server/src/mcp.rs`, `console/` | Implemented (M6) |

