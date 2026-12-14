import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

// 部署到 edge 子路径时设 DEN_BASE_PATH=/den/（与 edge strip_prefix 的公开前缀一致）；本地开发默认 /
const basePath = process.env.DEN_BASE_PATH || '/'

// 开发模式下把 /api 代理到本地 Rust 后端
export default defineConfig({
  base: basePath,
  plugins: [react()],
  server: {
    proxy: {
      '/api': 'http://localhost:8000',
    },
  },
})
