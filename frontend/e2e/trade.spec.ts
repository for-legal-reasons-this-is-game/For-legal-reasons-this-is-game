// The trade page: BTC-USD's price, chart and trades, and real orders placed through the
// order form (they reach the trading engine). The test data's order book has sells at
// 66,000.00 (alice) and 67,000.00 (bob) and buys at 63,500.00 and 62,000.00 (alice), so a
// buy at 50,000.00 or a sell at 90,000.00 waits in the book.
import { placeLimitOrder } from "./api.ts";
import { createTrader, expect, formatPrice, test, toasts } from "./fixtures.ts";

test.describe("as alice", () => {
    test.beforeEach(async ({ actAs, seed }) => {
        await actAs(seed.users.alice);
    });

    test("the price header, chart and recent trades", async ({ page, seed }) => {
        await page.goto("/markets/BTC-USD");
        const price = formatPrice(seed.lastPrice);
        // the browser tab starts with the price, for a glance from another tab
        await expect(page).toHaveTitle(
            `${price} BTC-USD - For legal reasons this is game`,
        );
        const header = page.locator("header", {
            has: page.getByRole("heading", { name: "BTC-USD" }),
        });
        await expect(header).toContainText(price);
        await expect(header).toContainText("24h trades");

        const chart = page.getByRole("region", { name: "Price chart" });
        await expect(chart.locator("canvas").first()).toBeVisible();
        await chart.getByRole("radio", { name: "1h" }).click();
        await expect(chart.getByRole("radio", { name: "1h" })).toBeChecked();

        // newest first: the last trade is the top row
        const trades = page.getByRole("region", { name: "Trades and orders" });
        await expect(trades.getByRole("tab", { name: "Recent trades" })).toHaveAttribute(
            "aria-selected",
            "true",
        );
        await expect(trades.getByRole("row").nth(1)).toContainText(price);
    });

    test("the market's orders and her own", async ({ page }) => {
        await page.goto("/markets/BTC-USD");
        const activity = page.getByRole("region", { name: "Trades and orders" });
        await activity.getByRole("tab", { name: "All orders" }).click();
        // The test data's open orders, without the ones other tests placed: those have no
        // status yet (it comes from the engine's events, which this stack doesn't get)
        await activity.getByRole("combobox", { name: "Order status" }).click();
        await page.getByRole("option", { name: "New", exact: true }).click();
        const all = activity.getByRole("tabpanel");
        await expect(all).toContainText("66,000.00");
        await expect(all).toContainText("67,000.00");
        await activity.getByRole("tab", { name: "My orders" }).click();
        const mine = activity.getByRole("tabpanel");
        await expect(mine).toContainText("66,000.00");
        await expect(mine).toContainText("Partly filled");
        await expect(mine).not.toContainText("67,000.00");
    });

    test("another market from the heading's menu", async ({ page }) => {
        await page.goto("/markets/BTC-USD");
        await page.getByRole("button", { name: "BTC-USD, switch market" }).click();
        await page.getByRole("menuitemradio", { name: "ETH-USD" }).click();
        await expect(page).toHaveURL("/markets/ETH-USD");
        await expect(page.getByRole("heading", { level: 1 })).toHaveText("ETH-USD");
    });

    test("the order form checks the order before sending it", async ({ page, seed }) => {
        await page.goto("/markets/BTC-USD");
        const ticket = page.getByRole("complementary");
        const price = ticket.getByRole("textbox", { name: "Price" });
        const amount = ticket.getByRole("textbox", { name: "Amount" });
        const place = ticket.getByRole("button", { name: "Place buy order" });

        await place.click();
        await expect(ticket.getByText("Enter a price.")).toBeVisible();
        await expect(ticket.getByText("Enter an amount.")).toBeVisible();
        // after the first try, the messages follow the fields as they change
        await price.fill("65000.123");
        await expect(
            ticket.getByText("Enter a number with up to 2 decimals, like 65000.50."),
        ).toBeVisible();
        await price.fill("65000");
        await amount.fill("0.00005");
        await expect(
            ticket.getByText("The smallest amount is 0.0001 BTC."),
        ).toBeVisible();
        await amount.fill("0.00015");
        await expect(
            ticket.getByText("Amounts go in steps of 0.0001 BTC."),
        ).toBeVisible();
        await price.fill("100");
        await amount.fill("0.0001");
        await expect(
            ticket.getByText("The order's value must be at least 10 USD."),
        ).toBeVisible();

        await ticket.getByRole("button", { name: "Use last price" }).click();
        await expect(price).toHaveValue(seed.lastPrice);
    });

    test("order types the engine doesn't take yet are marked", async ({ page }) => {
        await page.goto("/markets/BTC-USD");
        await page
            .getByRole("complementary")
            .getByRole("combobox", { name: "Type" })
            .click();
        await expect(
            page.getByRole("option", { name: "Limit", exact: true }),
        ).toBeEnabled();
        const market = page.getByRole("option", { name: /^Market/ });
        await expect(market).toContainText("not available yet");
        await expect(market).toBeDisabled();
    });
});

test.describe("as a new trader", () => {
    test.beforeEach(async ({ actAs, trader }) => {
        await actAs(trader, [trader.accounts.BTC, trader.accounts.USD]);
    });

    test("a buy below the market waits in the book", async ({ page }) => {
        await page.goto("/markets/BTC-USD");
        const ticket = page.getByRole("complementary");
        await expect(ticket).toContainText("10,000.00 USD available.");
        await ticket.getByRole("textbox", { name: "Price" }).fill("50000");
        await ticket.getByRole("textbox", { name: "Amount" }).fill("0.01");
        // 500.00 USD, and up to 0.3% for the fee
        await expect(ticket).toContainText("501.50");
        await ticket.getByRole("button", { name: "Place buy order" }).click();

        const toast = toasts(page);
        await expect(toast).toContainText("Buy order placed");
        await expect(toast).toContainText("0.01 BTC at 50,000.00 USD");
        // the hold left this much to spend
        await expect(ticket).toContainText("9,498.50 USD available.");

        const activity = page.getByRole("region", { name: "Trades and orders" });
        await activity.getByRole("tab", { name: "My orders" }).click();
        await expect(activity.getByRole("tabpanel")).toContainText("50,000.00");

        await toast.getByRole("button", { name: "View order" }).click();
        await expect(page.getByRole("heading", { level: 1 })).toHaveText(
            "Buy 0.01 BTC at 50,000.00 USD",
        );
    });

    test("a sell above the market waits in the book", async ({ page }) => {
        await page.goto("/markets/BTC-USD");
        const ticket = page.getByRole("complementary");
        await ticket.getByRole("radio", { name: "Sell" }).click();
        await ticket.getByRole("textbox", { name: "Price" }).fill("90000");
        await ticket.getByRole("textbox", { name: "Amount" }).fill("0.1");
        await ticket.getByRole("button", { name: "Place sell order" }).click();
        const toast = toasts(page);
        await expect(toast).toContainText("Sell order placed");
        await expect(toast).toContainText("0.1 BTC at 90,000.00 USD");
        // a sell holds the BTC it sells
        await expect(ticket).toContainText("0.90000000 BTC available.");
    });

    test("a buy at the best sell's price fills right away", async ({ page }) => {
        // The other side: another new user's sell, below everyone else's, so the buy
        // trades with it and no test uses up the test data's sells
        const seller = await createTrader();
        await placeLimitOrder({
            userId: seller.id,
            market: "BTC-USD",
            baseAccountId: seller.accounts.BTC,
            quoteAccountId: seller.accounts.USD,
            side: "sell",
            quantity: "0.01",
            price: "65000",
        });
        await page.goto("/markets/BTC-USD");
        const ticket = page.getByRole("complementary");
        await ticket.getByRole("textbox", { name: "Price" }).fill("65000");
        await ticket.getByRole("textbox", { name: "Amount" }).fill("0.01");
        await ticket.getByRole("button", { name: "Place buy order" }).click();
        // the engine's answer, in the reply
        const toast = toasts(page);
        await expect(toast).toContainText("Buy order filled");
        await expect(toast).toContainText("0.01 BTC for 650.00 USD");
        // held for it: 650.00 and the most its fee can be (0.3%)
        await expect(ticket).toContainText("9,348.05 USD available.");
    });

    test("an order the accounts can't pay for is rejected", async ({ page }) => {
        await page.goto("/markets/BTC-USD");
        const ticket = page.getByRole("complementary");
        // 60,000.00 USD, and the trader has 10,000.00
        await ticket.getByRole("textbox", { name: "Price" }).fill("60000");
        await ticket.getByRole("textbox", { name: "Amount" }).fill("1");
        await ticket.getByRole("button", { name: "Place buy order" }).click();
        await expect(ticket.getByRole("alert")).toHaveText(
            "Order rejected: not enough funds, an account isn't active, or the market isn't trading.",
        );
        // the backend keeps it, as rejected
        const activity = page.getByRole("region", { name: "Trades and orders" });
        await activity.getByRole("tab", { name: "My orders" }).click();
        await expect(activity.getByRole("tabpanel")).toContainText("Rejected");
    });
});
