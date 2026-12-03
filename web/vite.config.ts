import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  server: {
    // `npm run dev` talks to the Python program started with --ui.
    proxy: { "/api": "http://127.0.0.1:8621", "/thumb": "http://127.0.0.1:8621", "/full": "http://127.0.0.1:8621", "/e621": "http://127.0.0.1:8621", "/fa": "http://127.0.0.1:8621", "/twitter.zip": "http://127.0.0.1:8621" },
  },
  test: { environment: "jsdom" },
});
