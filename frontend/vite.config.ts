import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  base: "/assets/console/",
  build: {
    outDir: "../crates/watchdog-engine/ui-dist",
    emptyOutDir: true,
    sourcemap: false,
    manifest: true,
    modulePreload: false,
    assetsDir: ".",
    rollupOptions: {
      output: {
        entryFileNames: "console-[hash].js",
        chunkFileNames: "console-[hash].js",
        assetFileNames: "console-[hash][extname]",
      },
    },
  },
});
