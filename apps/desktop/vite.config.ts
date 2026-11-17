import { defineConfig } from 'vitest/config'
import vue from '@vitejs/plugin-vue'
import tailwindcss from '@tailwindcss/vite'

// The Tauri shell loads the built assets from ../dist and, in dev, the
// dev server from the URL in tauri.conf.json. That URL names port 1420,
// so this is the port Vite takes when nothing else says, and it refuses
// to move: with a different port the shell would wait on a server that
// never comes, or load whatever else holds 1420. `just dev` overrides
// the port for its own run with `--port` on Vite's command line and the
// same number in the shell's dev URL (scripts/dev_port.py).
export default defineConfig({
  plugins: [vue(), tailwindcss()],
  clearScreen: false,
  envPrefix: ['VITE_', 'TAURI_'],
  server: {
    port: 1420,
    strictPort: true,
  },
  test: {
    environment: 'jsdom',
  },
})
