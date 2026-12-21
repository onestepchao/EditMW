import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// The UI lives in ui/; Tauri loads the dev server in development and dist/ in a build.
export default defineConfig({
  root: "ui",
  plugins: [react()],
  clearScreen: false,
  // IPv4 explicitly: "localhost" can resolve to ::1, which Tauri's dev-server check doesn't try.
  server: { host: "127.0.0.1", port: 5173, strictPort: true },
  envPrefix: ["VITE_", "TAURI_"],
  build: {
    outDir: "../dist",
    emptyOutDir: true,
    target: "es2022",
  },
});
