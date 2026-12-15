/// <reference types="vitest/config" />
import { defineConfig } from "vite";
import { configDefaults } from "vitest/config";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

const host = process.env.TAURI_DEV_HOST;
// This checkout's .claude, anchored so a dev server run from inside an agent
// worktree (whose own path contains /.claude/) still watches its sources.
const claudeDir = decodeURIComponent(new URL("./.claude", import.meta.url).pathname);

export default defineConfig(async () => ({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: "ws", host, port: 1421 } : undefined,
    // .claude/worktrees holds agent worktrees: other checkouts of this repo.
    watch: { ignored: ["**/src-tauri/**", `${claudeDir}/**`] },
  },
  test: {
    // Agent worktrees in .claude/worktrees carry their own copies of the tests
    // (globs here are relative to the root, so a worktree still runs its own).
    // packaging/arch/src and pkg hold makepkg's own checkout of this repo.
    exclude: [...configDefaults.exclude, "**/.claude/**", "packaging/arch/src/**", "packaging/arch/pkg/**"],
  },
}));
