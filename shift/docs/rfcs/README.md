# RFCs

Designs for components and interfaces. Template: [0000-template.md](0000-template.md).

| # | Title | Component | Status |
|---|---|---|---|
| [0001](0001-shift-model-and-guarantees.md) | Shift model and guarantees | the model; its Go API is replaced by RFC 0002's | Accepted |
| [0002](0002-rust-core.md) | The Rust core: states, transitions and the API | the Rust crate | Accepted, implemented for M1 to M3 |
| [0003](0003-lanes-and-limits.md) | Lanes and keyed limits | wakes, the claim, the records | Accepted; lanes and keyed limits implemented, the `Store` seam next |

Upcoming:

- **0004 SQLite** (M5): what holds with one process and a file, behind the `Store` seam of RFC 0003.
- **0005 Server mode** (later): an HTTP API over the same core.
