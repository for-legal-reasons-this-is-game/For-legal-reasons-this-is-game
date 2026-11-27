// What the app says when something isn't there or can't be reached
import { expect, test } from "./fixtures.ts";

const NO_SUCH_ID = "00000000-0000-0000-0000-000000000000";

test("a market, account or order that doesn't exist", async ({ page }) => {
    await page.goto("/markets/NOPE-USD");
    await expect(page.getByRole("heading", { name: "Market not found" })).toBeVisible();
    await expect(page.getByText("There's no market called NOPE-USD.")).toBeVisible();

    await page.goto(`/accounts/${NO_SUCH_ID}`);
    await expect(page.getByRole("heading", { name: "Account not found" })).toBeVisible();

    await page.goto(`/orders/${NO_SUCH_ID}`);
    await expect(page.getByRole("heading", { name: "Order not found" })).toBeVisible();
    await page.getByRole("link", { name: "Go to your orders" }).click();
    await expect(page).toHaveURL("/orders");
});

// New to Playwright: page.route() answers the page's requests itself, here by making
// them fail, as if the backend were down.
test("the markets page says when the server can't be reached", async ({ page }) => {
    await page.route("**/api/v1/markets", (route) => route.abort());
    await page.goto("/markets");
    // the app tries three more times first (after 1, 2 and 4 seconds)
    await expect(page.getByRole("alert")).toHaveText(
        "Couldn't load the markets: Can't reach the server. Is the backend running?",
        { timeout: 15_000 },
    );
});

test("a page whose code can't be downloaded shows the error screen", async ({ page }) => {
    // each page's code is its own file in the build (see the lazy pages in app/App.tsx)
    await page.route("**/assets/UsersPage-*.js", (route) => route.abort());
    await page.goto("/markets");
    await page
        .getByRole("navigation", { name: "Pages" })
        .getByRole("link", { name: "Users" })
        .click();
    await expect(
        page.getByRole("heading", { name: "This page couldn't be shown" }),
    ).toBeVisible();
    await expect(page.getByRole("button", { name: "Reload the page" })).toBeVisible();
    // the rest of the app still works
    await page.getByRole("link", { name: "Go to markets" }).click();
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("Markets");
});
