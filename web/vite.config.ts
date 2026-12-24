import preact from '@preact/preset-vite'
import { defineConfig } from 'vite'

// `npm run dev` forwards API calls to the Rust server (`cargo run` serves simulated data off the Pi).
const backend = process.env.AIR_MONITOR_URL ?? 'http://localhost:8080'

export default defineConfig({
  plugins: [preact()],
  server: {
    proxy: { '/api': backend, '/readings.csv': backend, '/events.csv': backend },
  },
})
