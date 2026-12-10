import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { resolve } from "node:path";

function configuredPort(name: string, fallback: number) {
  const value = Number(process.env[name]);
  return Number.isInteger(value) && value > 0 && value < 65536 ? value : fallback;
}

const devPort = configuredPort("PIXELGRAB_DEV_PORT", 1420);
const hmrPort = configuredPort("PIXELGRAB_DEV_HMR_PORT", devPort + 1);

export default defineConfig(async () => ({
  plugins: [svelte()],

  clearScreen: false,
  server: {
    port: devPort,
    strictPort: true,
    host: false,
    hmr: {
      protocol: "ws",
      host: "localhost",
      port: hmrPort,
    },
    watch: {
      ignored: ["**/src-tauri/**", "**/target/**"],
    },
  },
  envPrefix: ["VITE_", "TAURI_"],
  build: {
    target: "esnext",
    minify: "esbuild",
    sourcemap: true,
    rollupOptions: {
      input: {
        main: resolve(__dirname, "index.html"),
        overlay: resolve(__dirname, "overlay.html"),
        shelf: resolve(__dirname, "shelf.html"),
        pin: resolve(__dirname, "pin.html"),
        recorder: resolve(__dirname, "recorder.html"),
      },
    },
  },
  resolve: {
    alias: {
      $lib: resolve(__dirname, "src/lib"),
      $contracts: resolve(__dirname, "crates/pixelgrab-contracts"),
    },
    conditions: ["browser"],
  },
  test: {
    maxWorkers: 2,
    environment: "jsdom",
    globals: true,
    include: ["src/**/*.{test,spec}.ts", "src/**/*.{test,spec}.svelte"],
    setupFiles: ["./src/test-setup.ts"],
    server: {
      deps: {
        inline: [/@testing-library\/svelte/, /konva/, /svelte/],
      },
    },
    coverage: {
      provider: "v8",
      reporter: ["text", "html", "lcov"],
      include: ["src/**/*.{ts,svelte}"],
      exclude: ["src/**/*.test.ts", "src/**/*.spec.ts", "src/test-setup.ts"],
    },
  },
}));
