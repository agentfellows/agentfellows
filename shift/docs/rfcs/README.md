# RFCs

Designs for components and interfaces. Template: [0000-template.md](0000-template.md).

| # | Title | Component | Status |
|---|---|---|---|
| [0001](0001-shift-model-and-guarantees.md) | Shift model and guarantees | the model; its Go API is replaced by RFC 0002's | Accepted |
| [0002](0002-rust-core.md) | The Rust core: states, transitions and the API | the Rust crate | Accepted, implemented for M1 to M3 |

Upcoming:

- **0003 SQLite** (M5): what holds with one process and a file.
- **0004 Fairness and caps per group** (M5).
- **0004 Server mode** (later): an HTTP API over the same core.
