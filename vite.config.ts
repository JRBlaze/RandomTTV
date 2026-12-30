import { defineConfig } from "vitest/config";
export default defineConfig({
  build: {
    target: ["chrome105", "safari16", "firefox110"],
    rolldownOptions: { input: ["index.html", "player.html"] },
  },
  test: {
    environment: "jsdom",
    include: ["tests/*.test.ts", "tests/*.test.tsx"],
    coverage: {
      provider: "v8",
      include: ["src/**/*.{ts,tsx}"],
      thresholds: { 100: true },
    },
  },
});
