import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    globalSetup: ["test/server.ts"],
    // The server is built on the first run.
    hookTimeout: 600_000,
  },
});
