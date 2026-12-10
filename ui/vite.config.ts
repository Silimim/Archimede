/// <reference types="node" />
import { fileURLToPath } from 'node:url';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vitest/config';

// Configurazione Vite per la webview di Tauri (SPA, nessun SSR).
export default defineConfig({
  plugins: [
    // Percorso esplicito: con `vitest --root ui` la cwd è la radice del repository.
    svelte({ configFile: fileURLToPath(new URL('./svelte.config.js', import.meta.url)) }),
  ],
  // Non nascondere gli errori di Rust stampati da `tauri dev`.
  clearScreen: false,
  server: {
    // Deve coincidere con `build.devUrl` in crates/archimede-app/tauri.conf.json.
    host: 'localhost',
    port: 5173,
    strictPort: true,
  },
  envPrefix: ['VITE_', 'TAURI_ENV_'],
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    target: 'es2022',
  },
  test: {
    environment: 'jsdom',
    include: ['src/**/*.test.ts'],
  },
});
