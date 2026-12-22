# Before you say it is done

Do each step and report its result. If one cannot be done here, say which and why.

1. **Install.** `npm install` (or `uv sync`). No errors.
2. **Type-check** a TypeScript app: `npx tsc --noEmit` when it has a tsconfig, or at least start it once.
3. **Webhook tools reachable:** if the agent has webhook tools, the system's `fella.toml` lists the app's address in `FELLA_PRIVATE_ADDRESSES` (see the skill). Otherwise every tool call fails as unreachable.
4. **Start the server** in the background with `app.env`, and wait for its "Server on ..." line. If it fails, read its error: most often the system is not running (`fella status -c DIR/fella.toml`) or a setting is missing.
5. **One real run** through the server, as the page would make it:

   ```sh
   curl -s -X POST localhost:3001/api/runs -H 'content-type: application/json' -d '{"task":"..."}'
   curl -s localhost:3001/api/runs/RUN_ID      # again until "status":"ended"
   ```

   It must end with `"outcome":"done"` and an answer. A run waiting for approval is fine: say so, and that a person decides it in the console.
6. **Open the page** in a headless browser when one is available (Playwright: `npx playwright` or a Chromium already installed), with the dev server running. Check that the page renders, that the console has no errors, and that sending one message shows an answer. A blank page is almost always a script error: read the browser console.
7. **Stop every server you started,** and say how the user starts them.
8. **Leave no keys behind:** none in the code, the page, a log or your answer.
