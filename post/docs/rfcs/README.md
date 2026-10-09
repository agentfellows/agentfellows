# RFCs

Designs for components and interfaces. Template: [0000-template.md](0000-template.md).

| # | Title | Component | Status |
|---|---|---|---|
| [0001](0001-message-model-and-guarantees.md) | Message model and guarantees | `server/src/model.rs`, `server/src/store.rs` | Draft; M1's part built |
| [0002](0002-http-api.md) | HTTP API | `server/src/api.rs`, `sdk/rust` | Implemented (M1) |

Upcoming:

- **0003 Limits** (M3): hop counts, rate limits, wake coalescing, and how refusals are reported.
- **0004 Hooks and wakes** (M4): the pre-delivery hook, signed webhooks, the long-lived wake connection.
- **0005 MCP server** (M4): the tools an agent sees.
