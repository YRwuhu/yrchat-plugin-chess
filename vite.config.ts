import react from '@vitejs/plugin-react';
import yrchatPlugin from '@yrchat/plugin-vite';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [react(), yrchatPlugin()],
  base: './',
  build: {
    sourcemap: false,
    target: 'es2020',
    // Chess pieces are tiny SVGs; keep them inlined as data URLs so the
    // packaged UI stays a single self-contained bundle.
    assetsInlineLimit: 64 * 1024,
  },
});
