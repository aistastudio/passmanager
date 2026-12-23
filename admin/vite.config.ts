import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Сборка админ-панели: статические файлы кладёт в admin/dist, их раздаёт сервер.
export default defineConfig({
  base: "/admin/",
  resolve: { dedupe: ["react", "react-dom"] },
  plugins: [react()],
  build: { outDir: "dist", emptyOutDir: true },
  server: {
    proxy: { "/admin/api": "http://127.0.0.1:18787" },
  },
});
