import { defineConfig } from "vite";
import preact from "@preact/preset-vite";

export default defineConfig({
  plugins: [preact()],
  clearScreen: false,
  server: { port: 5180, strictPort: true },
  build: { target: "es2022", chunkSizeWarningLimit: 900 },
});
