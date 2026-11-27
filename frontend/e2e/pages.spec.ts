// Every page opens and shows its heading, with no errors in the console, and the
// sidebar leads to each one.
import type { ConsoleMessage } from "@playwright/test";
import { expect, test } from "./fixtures.ts";

test.beforeEach(async ({ actAs, seed }) => {
    await actAs(seed.users.alice);
});

// New to Playwright: `page` is a fresh browser tab for each test. Locators like
// getByRole("heading", { name }) find elements the way a screen reader names them, and
// expect(...) retries until it's true or 5 seconds have passed, so the tests don't need
// to wait for loading by hand.
test("every page shows its heading", async ({ page, seed }) => {
    const errors: string[] = [];
    page.on("console", (message: ConsoleMessage) => {
        if (message.type() === "error") errors.push(message.text());
    });
    const pages: [path: string, heading: string, title: RegExp][] = [
        ["/markets", "Markets", /^Markets - /],
        ["/markets/BTC-USD", "BTC-USD", /BTC-USD - /],
        ["/portfolio", "Portfolio", /^Portfolio - /],
        [`/accounts/${seed.users.alice.accounts.USD}`, "Alice USD", /^Alice USD - /],
        ["/orders", "Your orders", /^Your orders - /],
        [`/orders/${seed.orders.openSell}`, "Sell 0.25 BTC at 66,000.00 USD", /^Sell /],
        ["/users", "Users", /^Users - /],
        ["/admin/ledgers", "Ledgers", /^Ledgers - /],
        ["/admin/markets", "Market setup", /^Market setup - /],
    ];
    for (const [path, heading, title] of pages) {
        await page.goto(path);
        await expect(page.getByRole("heading", { level: 1 })).toHaveText(heading);
        await expect(page).toHaveTitle(title);
    }
    expect(errors).toEqual([]);
});

test("the start page is the markets", async ({ page }) => {
    await page.goto("/");
    await expect(page).toHaveURL("/markets");
});

test("an unknown address says there's no such page", async ({ page }) => {
    await page.goto("/no-such-page");
    await expect(page.getByRole("heading", { name: "Page not found" })).toBeVisible();
    await expect(page.getByText("There's no page at /no-such-page.")).toBeVisible();
    await page.getByRole("link", { name: "Go to markets" }).click();
    await expect(page).toHaveURL("/markets");
});

test("the sidebar opens each page and marks where you are", async ({ page }) => {
    await page.goto("/markets");
    const nav = page.getByRole("navigation", { name: "Pages" });
    for (const [link, heading] of [
        ["Portfolio", "Portfolio"],
        ["Orders", "Your orders"],
        ["Users", "Users"],
        ["Ledgers", "Ledgers"],
        ["Market setup", "Market setup"],
        ["Markets", "Markets"],
    ]) {
        await nav.getByRole("link", { name: link }).click();
        await expect(page.getByRole("heading", { level: 1 })).toHaveText(heading);
        // NavLink marks the current page for screen readers
        await expect(nav.getByRole("link", { name: link })).toHaveAttribute(
            "aria-current",
            "page",
        );
    }
});

test("the skip link moves the focus to the page", async ({ page }) => {
    await page.goto("/markets");
    await page.keyboard.press("Tab");
    const skip = page.getByRole("link", { name: "Skip to content" });
    await expect(skip).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(page.locator("#content")).toBeFocused();
});
