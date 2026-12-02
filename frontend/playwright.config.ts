import { defineConfig } from "@playwright/test";

// End-to-end tests (see "End-to-end tests" in README.md). Playwright starts the test stack
// (e2e/stack.sh) and a production build of the app, runs e2e/*.spec.ts in Chrome against
// them, and stops both at the end. Test files run in parallel, and the tests in one file
// in order.
export default defineConfig({
    testDir: "./e2e",
    // checks that the backend on port 8000 is the test stack before any test writes to it
    globalSetup: "./e2e/global-setup.ts",
    // GitHub sets CI=true in its workflows (.github/workflows/frontend.yaml). There, a
    // test.only left in by mistake fails the run instead of skipping every other test.
    forbidOnly: Boolean(process.env.CI),
    // a failed test runs once more; if it passes then, the report calls it "flaky"
    retries: 1,
    // in CI, GitHub also marks each failure at the test's line (the "github" reporter)
    reporter: process.env.CI
        ? [["list"], ["github"], ["html", { open: "never" }]]
        : [["list"], ["html", { open: "never" }]],
    use: {
        baseURL: "http://localhost:4180",
        // The Google Chrome installed on this computer, with a fresh profile for each test.
        // Without it, download Playwright's own browser and use it instead (README.md).
        channel: process.env.PW_BROWSER === "chromium" ? undefined : "chrome",
        // fixed, so numbers and times look the same on every computer
        locale: "en-US",
        timezoneId: "UTC",
        // what a failed test leaves for `npx playwright show-report`
        trace: "retain-on-failure",
        screenshot: "only-on-failure",
    },
    webServer: [
        {
            name: "stack",
            command: "bash e2e/stack.sh",
            // the backend answers before the test data is in: global-setup.ts waits for it
            url: "http://127.0.0.1:8000/api/v1/users",
            stdout: "pipe",
            // the first build of the Rust code takes a few minutes
            timeout: 15 * 60_000,
            // a stack that's already running (npm run e2e:stack) is used as it is
            reuseExistingServer: true,
            // SIGTERM lets the script remove its containers (SIGKILL would leave them)
            gracefulShutdown: { signal: "SIGTERM", timeout: 30_000 },
        },
        {
            name: "app",
            command:
                "npx vite build --logLevel warn && npx vite preview --port 4180 --strictPort",
            url: "http://localhost:4180",
            timeout: 120_000,
        },
    ],
});
