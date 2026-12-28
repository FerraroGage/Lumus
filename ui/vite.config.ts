import { defineConfig } from "vite";
import preact from "@preact/preset-vite";
import { version } from "./version";

export default defineConfig({
  plugins: [preact()],
  define: { __VERSION__: JSON.stringify(version) },
  clearScreen: false,
  server: { port: 5180, strictPort: true },
  build: { target: "es2022", chunkSizeWarningLimit: 900, rollupOptions: { input: ["index.html", "live.html"] } },
});
