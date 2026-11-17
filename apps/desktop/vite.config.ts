import { defineConfig } from 'vitest/config'
import vue from '@vitejs/plugin-vue'
import tailwindcss from '@tailwindcss/vite'

// The Tauri shell loads the built assets from ../dist and, in `just dev`,
// the dev server from a port chosen for that run. The port is not set
// here: `just dev` hands it to Vite on its command line and to the shell
// in the same configuration override (scripts/dev_port.py).
export default defineConfig({
  plugins: [vue(), tailwindcss()],
  clearScreen: false,
  envPrefix: ['VITE_', 'TAURI_'],
  test: {
    environment: 'jsdom',
  },
})
