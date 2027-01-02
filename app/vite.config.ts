import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  base: "./",
  plugins: [react()],
  clearScreen: false,
  // `tauri dev` looks for the page on exactly this port.
  server: { port: 1420, strictPort: true, host: "127.0.0.1", watch: { ignored: ["**/src-tauri/**"] } },
  // Everything ships inside the app, so one large file for the map costs nothing to fetch.
  build: { target: "safari15", chunkSizeWarningLimit: 1200 },
});
