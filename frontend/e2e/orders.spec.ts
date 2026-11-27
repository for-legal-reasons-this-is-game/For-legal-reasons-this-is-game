// alice's orders: the list with its filters, and the order page
import { expect, test } from "./fixtures.ts";

test.beforeEach(async ({ actAs, seed }) => {
    await actAs(seed.users.alice);
});

test("her orders, with the filters kept in the address", async ({ page }) => {
    await page.goto("/orders");
    const rows = page.getByRole("table").getByRole("row");
    // the heading row and her five orders
    await expect(rows).toHaveCount(6);

    await page.getByRole("combobox", { name: "Market" }).click();
    await page.getByRole("option", { name: "ETH-USD" }).click();
    await expect(page).toHaveURL(/[?&]market=ETH-USD/);
    await expect(rows).toHaveCount(2);
    await expect(rows.nth(1)).toContainText("3,000.00");

    await page.getByRole("combobox", { name: "Market" }).click();
    await page.getByRole("option", { name: "All markets" }).click();
    await page.getByRole("combobox", { name: "Order status" }).click();
    await page.getByRole("option", { name: "Cancelled" }).click();
    await expect(page).toHaveURL(/[?&]status=cancelled/);
    await expect(rows).toHaveCount(2);
    await expect(rows.nth(1)).toContainText("62,000.00");

    // the address alone is enough, so a filtered list can be shared or bookmarked
    await page.goto("/orders?status=partially_filled");
    await expect(rows).toHaveCount(2);
    await expect(rows.nth(1)).toContainText("Partly filled");
});

test("a partly filled order: details, fills and totals", async ({ page, seed }) => {
    await page.goto(`/orders/${seed.orders.partlyFilled}`);
    await expect(page.getByRole("heading", { level: 1 })).toHaveText(
        "Buy 0.1 BTC at 63,500.00 USD",
    );
    const details = page.getByRole("region", { name: "Details" });
    await expect(details).toContainText("0.06000000");
    // 3,809.00 USD for 0.06 BTC
    await expect(details).toContainText("63,483.33");
    const fills = page.getByRole("region", { name: "Fills" });
    await expect(fills.getByRole("row")).toHaveCount(5);
    await expect(fills.getByRole("row").last()).toContainText("3,809.00");
    await page.getByRole("link", { name: "Your orders" }).click();
    await expect(page).toHaveURL("/orders");
});

test("a rejected order says why", async ({ page, seed }) => {
    await page.goto(`/orders/${seed.orders.rejected}`);
    await expect(
        page.getByText("Rejected. There wasn't enough in the account to hold for it."),
    ).toBeVisible();
    await expect(page.getByRole("region", { name: "Details" })).toContainText(
        "Needed to hold",
    );
});

test("a cancelled order says why", async ({ page, seed }) => {
    await page.goto(`/orders/${seed.orders.cancelled}`);
    await expect(page.getByText("Cancelled. You cancelled it.")).toBeVisible();
});

test("an order with hundreds of fills shows the latest first", async ({ page, seed }) => {
    // carol's: alice can look at it too, it just has no Cancel for her
    await page.goto(`/orders/${seed.historyBuy}`);
    const fills = page.getByRole("region", { name: "Fills" });
    await expect(fills.getByText(/^The latest 20 of \d+ fills\./)).toBeVisible();
    // the heading, 20 fills and the total
    await expect(fills.getByRole("row")).toHaveCount(22);
    await fills.getByRole("button", { name: "Show all" }).click();
    await expect(fills.getByRole("row")).not.toHaveCount(22);
    expect(await fills.getByRole("row").count()).toBeGreaterThan(400);
});
