import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// In development Vite serves the console and forwards the API to a server
// on 127.0.0.1:7340 (RFC 0007). `pnpm build` writes dist/, which the server
// embeds and serves itself.
export default defineConfig({
  plugins: [react()],
  server: {
    host: "127.0.0.1",
    port: 5174,
    proxy: { "/v1": "http://127.0.0.1:7340" },
  },
});
