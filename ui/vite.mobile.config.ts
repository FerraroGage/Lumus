import { defineConfig } from "vite";
import preact from "@preact/preset-vite";

/** The page inside the Android app. It goes straight into the app's files. */
export default defineConfig({
  plugins: [preact()],
  clearScreen: false,
  build: { target: "chrome87", chunkSizeWarningLimit: 900, outDir: "../mobile/app/src/main/assets/www", emptyOutDir: true, rollupOptions: { input: "mobile.html" } },
});
