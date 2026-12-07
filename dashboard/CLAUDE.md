# The dashboard

The pages `fella-server` serves at `/` (control-plane RFC 0060). Part of the control plane: commit scope `control-plane`, designs in `control-plane/docs/rfcs/`.

## Rules

- **Only `/v1`.** The pages call the public API with a person's session, as any application would. A page that needs something the API lacks waits for the API to have it.
- **Plain JavaScript modules,** no framework, no dependencies, no build step. Types in JSDoc comments, checked by `tsc -p dashboard` in CI.
- **No markup from text.** Elements are built with `h()` and text nodes, never `innerHTML`, so nothing the server holds becomes markup.
- **The policy holds:** no inline script or style, no `style` attribute, nothing loaded from another origin.
- **A new file** is listed in `control-plane/server/src/dashboard.rs`, which builds it into the server.
- **The session** stays in `sessionStorage`. Nothing secret goes in `localStorage`.
