import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// Tauri 会在构建时把 dist/ 嵌入 exe；相对 base 避免资源路径问题。
export default defineConfig({
  base: './',
  plugins: [react()],
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    target: 'es2021',
  },
  server: { port: 5173, strictPort: true },
});
