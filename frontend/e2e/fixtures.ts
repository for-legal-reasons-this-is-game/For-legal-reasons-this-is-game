// What the tests share, as Playwright fixtures. New to Playwright: `test.extend` adds
// fixtures, values a test asks for by name in its first argument, like the built-in `page`.
// Playwright makes each one just before a test that asks for it, so a test only pays for
// what it uses. Every test file imports `test` and `expect` from here.
import { test as base, expect, type Page } from "@playwright/test";
import { createUser, deposit, openAccount } from "./api.ts";
import { readSeed, type Seed } from "./seed-file.ts";

// A user of the test's own, so its orders and balances don't mix with another test's
export type Trader = {
    id: string;
    name: string;
    accounts: { BTC: string; USD: string };
};

type TestFixtures = {
    // a new user with a BTC account holding 1 BTC and a USD account holding 10,000 USD
    trader: Trader;
    // acts as this user in the app from the next page load on, with these accounts known
    // in this browser (the portfolio lists them)
    actAs: (user: { id: string }, accountIds?: string[]) => Promise<void>;
};
type WorkerFixtures = {
    // what e2e/seed.ts made: alice, bob and carol, alice's orders, BTC-USD's last price
    seed: Seed;
};

export const test = base.extend<TestFixtures, WorkerFixtures>({
    // "worker" scope: read once per worker process instead of once per test. The empty {}
    // is needed: Playwright reads the first parameter to see which fixtures one depends on.
    seed: [async ({}, use) => use(readSeed()), { scope: "worker" }],

    trader: async ({}, use) => {
        await use(await createTrader());
    },

    actAs: async ({ page }, use) => {
        await use(async (user, accountIds = []) => {
            // Runs in the page before the app's own code, on every load of this page. Only
            // the first time counts (sessionStorage lasts until the tab closes), so a test
            // can still switch users in the app and reload.
            await page.addInitScript(
                ({ userId, accountIds }) => {
                    if (sessionStorage.getItem("e2e-acting-user")) return;
                    sessionStorage.setItem("e2e-acting-user", userId);
                    localStorage.setItem("acting-user-id", userId);
                    localStorage.setItem(
                        `known-accounts:${userId}`,
                        JSON.stringify(accountIds),
                    );
                },
                { userId: user.id, accountIds },
            );
        });
    },
});

export { expect };

// The `trader` fixture's user, for a test that needs a second one
export async function createTrader(): Promise<Trader> {
    const name = `trader ${Math.random().toString(36).slice(2, 8)}`;
    const user = await createUser(name);
    const btc = await openAccount(user.user_id, "BTC", `${name} BTC`);
    const usd = await openAccount(user.user_id, "USD", `${name} USD`);
    await deposit(btc.account_id, "1.00000000");
    await deposit(usd.account_id, "10000.00");
    return {
        id: user.user_id,
        name,
        accounts: { BTC: btc.account_id, USD: usd.account_id },
    };
}

// The toasts on the page (sonner puts them in a "Notifications" region)
export const toasts = (page: Page) =>
    page.getByRole("region", { name: /Notifications/ }).getByRole("listitem");

// A price as the API writes it ("63932.83"), the way the app shows it ("63,932.83")
export function formatPrice(value: string) {
    const [whole, fraction] = value.split(".");
    return `${Number(whole).toLocaleString("en-US")}.${fraction}`;
}
