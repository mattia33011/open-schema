import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import { viteSingleFile } from 'vite-plugin-singlefile'

// The read-only documentation page: one self-contained file, dist-export/export.html.
export default defineConfig({
  plugins: [react(), viteSingleFile()],
  build: {
    outDir: 'dist-export',
    emptyOutDir: true,
    rollupOptions: { input: 'export.html' },
  },
})
