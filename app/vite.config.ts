import { defineConfig } from 'vite';

// Featherstrap frontend. Tauri loads the dev server on port 1420 and the
// built files from app/dist.
export default defineConfig({
  base: './',
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ['**/src-tauri/**'] },
  },
  build: {
    target: 'chrome110',
    outDir: 'dist',
    emptyOutDir: true,
  },
});
