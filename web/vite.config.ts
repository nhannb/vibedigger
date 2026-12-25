import { svelte } from "@sveltejs/vite-plugin-svelte";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [svelte()],
  // `npm run dev` shows pages from here and asks a running app for the data.
  server: { proxy: { "/api": "http://127.0.0.1:8077" } },
});
