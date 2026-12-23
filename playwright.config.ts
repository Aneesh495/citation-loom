import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "./tests",
  testMatch: "**/*.spec.ts",
  retries: 0,
  workers: 1,
  timeout: 30_000,
  reporter: [["list"], ["json", { outputFile: process.env.LOOM_BROWSER_REPORT || ".local/browser/report.json" }]],
  use: {
    browserName: "chromium",
    acceptDownloads: true,
    screenshot: "only-on-failure",
    trace: "retain-on-failure",
    launchOptions: process.env.LOOM_CHROME ? { executablePath: process.env.LOOM_CHROME } : {},
  },
  outputDir: ".local/browser/test-results",
});
