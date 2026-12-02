// The admin pages: ledgers and market setup. Each test makes its own ledger with a new
// symbol, so the tests can run again on the same stack.
import { api } from "./api.ts";
import { expect, test, toasts } from "./fixtures.ts";

// "T" or "M" and five capitals or digits, like the symbols the backend takes
const newSymbol = (first: string) =>
    first + Math.random().toString(36).slice(2, 7).toUpperCase().padEnd(5, "0");

test("create a ledger, then switch it off and on", async ({ page }) => {
    const symbol = newSymbol("T");
    await page.goto("/admin/ledgers");
    await page.getByRole("button", { name: "Create ledger" }).click();
    const dialog = page.getByRole("dialog", { name: "Create a ledger" });
    // typed in small letters, it's written in capitals
    await dialog.getByLabel("Symbol").fill(symbol.toLowerCase());
    await expect(dialog.getByLabel("Symbol")).toHaveValue(symbol);
    await dialog.getByLabel("Name").fill(`Test ${symbol}`);
    await dialog.getByLabel("Decimals").fill("6");
    await dialog.getByRole("button", { name: "Create ledger" }).click();
    await expect(toasts(page).filter({ hasText: "Ledger created" })).toBeVisible();

    const onOff = page.getByRole("switch", { name: `${symbol} ledger` });
    await expect(onOff).toBeChecked();
    await onOff.click();
    await expect(
        toasts(page).filter({ hasText: `${symbol} switched off` }),
    ).toBeVisible();
    await expect(onOff).not.toBeChecked();
    // With the keyboard this time. (A switch low on the page can be under the toast,
    // which stays while the mouse is over it.)
    await onOff.press("Space");
    await expect(toasts(page).filter({ hasText: `${symbol} switched on` })).toBeVisible();
    await expect(onOff).toBeChecked();
});

test("the ledger form says what's wrong", async ({ page }) => {
    await page.goto("/admin/ledgers");
    await page.getByRole("button", { name: "Create ledger" }).click();
    const dialog = page.getByRole("dialog", { name: "Create a ledger" });
    await dialog.getByLabel("Symbol").fill("BTC");
    await dialog.getByLabel("Name").fill("Bitcoin again");
    await dialog.getByLabel("Decimals").fill("8");
    await dialog.getByRole("button", { name: "Create ledger" }).click();
    await expect(dialog).toContainText("There's already a ledger with the symbol BTC.");
    await dialog.getByLabel("Decimals").fill("19");
    await dialog.getByRole("button", { name: "Create ledger" }).click();
    await expect(dialog).toContainText("18");
});

test("create a market, which starts trading", async ({ page }) => {
    // its base asset: a new ledger, made through the API
    const base = newSymbol("M");
    await api("POST", "/ledgers", { symbol: base, name: `Test ${base}`, decimals: 6 });
    const symbol = `${base}-USD`;

    await page.goto("/admin/markets");
    await page.getByRole("button", { name: "Create market" }).click();
    const dialog = page.getByRole("dialog", { name: "Create a market" });
    await dialog.getByRole("combobox", { name: "Base asset" }).click();
    await page.getByRole("option", { name: `Test ${base} (${base})` }).click();
    await dialog.getByRole("combobox", { name: "Quote asset" }).click();
    await page.getByRole("option", { name: "US Dollar (USD)" }).click();
    // the symbol follows the two assets
    await expect(dialog.getByLabel("Symbol")).toHaveValue(symbol);
    await dialog.getByLabel("Smallest amount").fill("1");
    await dialog.getByLabel("Smallest value").fill("10");
    await dialog.getByRole("button", { name: "Create market" }).click();
    await expect(
        toasts(page).filter({ hasText: `${symbol} is open for trading.` }),
    ).toBeVisible();

    await expect(page.getByRole("row", { name: new RegExp(symbol) })).toContainText(
        "Trading",
    );
    await page.goto("/markets");
    await page.getByRole("link", { name: symbol }).click();
    await expect(page.getByRole("heading", { level: 1 })).toHaveText(symbol);
    await expect(page.getByText("No trades yet").first()).toBeVisible();
});

test("edit a market: halt it and change its taker fee", async ({ page, actAs, seed }) => {
    // a market of its own, made through the API: a new ledger priced in USD
    const base = newSymbol("E");
    const symbol = `${base}-USD`;
    await api("POST", "/ledgers", { symbol: base, name: `Test ${base}`, decimals: 6 });
    await api("POST", "/markets", {
        symbol,
        base_ledger_symbol: base,
        quote_ledger_symbol: "USD",
        price_decimals: 2,
        min_base_quantity: "1",
        min_quote_quantity: "10",
        quantity_step: null,
        price_step: null,
        maker_fee_bps: 10,
        taker_fee_bps: 20,
    });

    await page.goto("/admin/markets");
    await page.getByRole("button", { name: `Edit ${symbol}` }).click();
    const dialog = page.getByRole("dialog", { name: `Edit ${symbol}` });
    // only what changed is sent, and nothing changed yet
    await dialog.getByRole("button", { name: "Save changes" }).click();
    await expect(dialog.getByRole("alert")).toHaveText(
        "Nothing to save yet: change a field first.",
    );
    await dialog.getByRole("combobox", { name: "Status" }).click();
    await page.getByRole("option", { name: "Halted" }).click();
    await expect(dialog).toContainText("No new orders.");
    await dialog.getByLabel("Taker fee").fill("25");
    await expect(dialog).toContainText("0.25% of each trade's value");
    await dialog.getByRole("button", { name: "Save changes" }).click();
    await expect(
        toasts(page).filter({ hasText: `${symbol}: status and taker fee changed.` }),
    ).toBeVisible();
    const row = page.getByRole("row", { name: new RegExp(symbol) });
    await expect(row).toContainText("Halted");
    await expect(row).toContainText("0.10% / 0.25%");

    // the trade page's order form doesn't take orders now
    await actAs(seed.users.alice);
    await page.goto(`/markets/${symbol}`);
    await expect(
        page.getByText(`Trading in ${symbol} is halted. New orders aren't accepted.`),
    ).toBeVisible();
});
