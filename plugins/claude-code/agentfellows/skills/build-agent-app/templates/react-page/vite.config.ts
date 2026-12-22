// Vite serves the page and passes its /api calls to the app's server,
// so the page never talks to AgentFellows and never holds its key.
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react()],
  server: {
    port: 5173,
    proxy: { "/api": "http://127.0.0.1:3001" },
  },
});
