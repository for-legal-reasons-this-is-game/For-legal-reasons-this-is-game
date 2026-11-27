// The app on a phone: 375 by 812 pixels, with touch
import { expect, test, toasts } from "./fixtures.ts";

test.use({ viewport: { width: 375, height: 812 }, isMobile: true, hasTouch: true });

test("no page is wider than the screen", async ({ page, actAs, seed }) => {
    await actAs(seed.users.alice);
    // each page with something that shows once its data is in
    const pages: [path: string, loaded: string][] = [
        ["/markets", "Bitcoin in US Dollar"],
        ["/markets/BTC-USD", "24h trades"],
        ["/portfolio", "Alice USD"],
        [`/accounts/${seed.users.alice.accounts.USD}`, "Held for an order"],
        ["/orders", "Partly filled"],
        [`/orders/${seed.orders.partlyFilled}`, "Average price"],
        ["/users", "carol"],
        ["/admin/ledgers", "Bitcoin"],
        ["/admin/markets", "ETH-USD"],
    ];
    for (const [path, loaded] of pages) {
        await page.goto(path);
        await expect(page.getByText(loaded).first()).toBeVisible();
        const overflow = await page.evaluate(
            () => document.documentElement.scrollWidth - window.innerWidth,
        );
        expect(overflow, `${path} is ${overflow} px too wide`).toBeLessThanOrEqual(0);
    }
});

test("the sidebar is a sheet that closes after choosing a page", async ({ page }) => {
    await page.goto("/markets");
    const nav = page.getByRole("navigation", { name: "Pages" });
    await expect(nav).toBeHidden();
    await page.getByRole("button", { name: "Toggle Sidebar" }).click();
    await nav.getByRole("link", { name: "Orders" }).click();
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("Your orders");
    await expect(nav).toBeHidden();
});

test("orders are two-line rows instead of a table", async ({ page, actAs, seed }) => {
    await actAs(seed.users.alice);
    await page.goto("/orders");
    const content = page.locator("#content");
    await expect(content.getByRole("listitem")).toHaveCount(5);
    await expect(content.getByRole("table")).toBeHidden();
    await expect(content.getByRole("listitem").first()).toContainText("Buy 50 BTC");
});

test("Buy opens the order form, and its toast stays above the bar", async ({
    page,
    actAs,
    trader,
}) => {
    await actAs(trader, [trader.accounts.BTC, trader.accounts.USD]);
    await page.goto("/markets/BTC-USD");
    const buy = page.getByRole("button", { name: "Buy", exact: true });
    await buy.click();
    const sheet = page.getByRole("dialog", { name: "Trade BTC-USD" });
    await sheet.getByRole("textbox", { name: "Price" }).fill("50000");
    await sheet.getByRole("textbox", { name: "Amount" }).fill("0.01");
    await sheet.getByRole("button", { name: "Place buy order" }).click();
    await expect(sheet).toBeHidden();

    const toast = toasts(page).filter({ hasText: "Buy order placed" });
    await expect(toast).toBeVisible();
    // once it has slid in, its bottom edge is above the bar's buttons
    await expect
        .poll(async () => {
            const [box, bar] = [await toast.boundingBox(), await buy.boundingBox()];
            return box && bar ? bar.y - (box.y + box.height) : -1;
        })
        .toBeGreaterThanOrEqual(0);
});
