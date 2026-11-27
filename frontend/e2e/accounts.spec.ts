// Users, accounts and deposits: what a newcomer does first, and closing an account
import { expect, test, toasts } from "./fixtures.ts";

test("a newcomer creates a user, opens an account and deposits", async ({ page }) => {
    const name = `newcomer ${Math.random().toString(36).slice(2, 8)}`;
    // nobody chosen yet: the page says how to start
    await page.goto("/portfolio");
    await page.getByRole("link", { name: "create a user" }).click();
    await expect(page).toHaveURL("/users");

    await page.getByRole("button", { name: "Create user" }).click();
    const create = page.getByRole("dialog", { name: "Create a user" });
    await create.getByLabel("Name").fill(name);
    await create.getByRole("button", { name: "Create user" }).click();
    await expect(toasts(page)).toContainText(`You're acting as ${name} now.`);
    await expect(page.getByRole("button", { name, exact: true })).toBeVisible();

    await page
        .getByRole("navigation", { name: "Pages" })
        .getByRole("link", { name: "Portfolio" })
        .click();
    // the empty portfolio has a second "Open account" under its message
    await page.getByRole("button", { name: "Open account" }).first().click();
    const open = page.getByRole("dialog", { name: "Open an account" });
    await open.getByRole("combobox", { name: "Asset" }).click();
    await page.getByRole("option", { name: "US Dollar (USD)" }).click();
    await open.getByLabel("Name").fill("Spending money");
    await open.getByRole("button", { name: "Open account" }).click();
    await expect(toasts(page).filter({ hasText: "Account opened" })).toBeVisible();

    const row = page.getByRole("row", { name: /Spending money/ });
    await expect(row).toContainText("Active");
    await row.getByRole("button", { name: "Deposit" }).click();
    const deposit = page.getByRole("dialog", { name: "Deposit USD" });
    const amount = deposit.getByLabel(/^Amount/);
    // the form checks the amount first
    await deposit.getByRole("button", { name: "Deposit" }).click();
    await expect(deposit.getByRole("alert")).toHaveText("Enter an amount.");
    await amount.fill("12.345");
    await deposit.getByRole("button", { name: "Deposit" }).click();
    await expect(deposit.getByRole("alert")).toHaveText(
        "Enter a number with up to 2 decimals, like 1000.",
    );
    await amount.fill("250");
    await deposit.getByRole("button", { name: "Deposit" }).click();
    await expect(toasts(page).filter({ hasText: "Deposited 250.00 USD" })).toBeVisible();
    await expect(row).toContainText("250.00");

    // the account's own page: its balance and the deposit as its first transfer
    await row.getByRole("link", { name: "Spending money" }).click();
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("Spending money");
    await expect(page.getByRole("region", { name: "Balance" })).toContainText("250.00");
    await expect(page.getByRole("row", { name: /Deposit/ })).toContainText("250.00");
});

test("a closed account takes no deposits until it's reopened", async ({
    page,
    actAs,
    trader,
}) => {
    await actAs(trader, [trader.accounts.USD]);
    await page.goto(`/accounts/${trader.accounts.USD}`);
    await expect(page.getByRole("heading", { level: 1 })).toHaveText(
        `${trader.name} USD`,
    );

    const change = async (action: "Close" | "Reopen") => {
        await page.getByRole("button", { name: "More account actions" }).click();
        await page.getByRole("menuitem", { name: `${action} account` }).click();
        const confirm = page.getByRole("alertdialog", {
            name: `${action} this account?`,
        });
        await confirm.getByRole("button", { name: `${action} account` }).click();
        await expect(confirm).toBeHidden();
    };
    const tryDeposit = async () => {
        await page.getByRole("button", { name: "Deposit", exact: true }).click();
        const dialog = page.getByRole("dialog", { name: "Deposit USD" });
        await dialog.getByLabel(/^Amount/).fill("5");
        await dialog.getByRole("button", { name: "Deposit" }).click();
        return dialog;
    };

    await change("Close");
    await expect(toasts(page).filter({ hasText: "Account closed" })).toBeVisible();
    const refused = await tryDeposit();
    await expect(refused.getByRole("alert")).toHaveText(
        "This account can't receive deposits right now: it's closed or still being opened.",
    );
    await page.keyboard.press("Escape");
    await expect(refused).toBeHidden();

    await change("Reopen");
    await expect(toasts(page).filter({ hasText: "Account reopened" })).toBeVisible();
    await tryDeposit();
    await expect(toasts(page).filter({ hasText: "Deposited 5.00 USD" })).toBeVisible();
});

test("user names are unique", async ({ page }) => {
    await page.goto("/users");
    await page.getByRole("button", { name: "Create user" }).click();
    const create = page.getByRole("dialog", { name: "Create a user" });
    await create.getByLabel("Name").fill("alice");
    await create.getByRole("button", { name: "Create user" }).click();
    await expect(create.getByRole("alert")).toHaveText(
        "There's already a user called alice.",
    );
});

test("find a user and act as them", async ({ page, actAs, seed }) => {
    await actAs(seed.users.alice);
    await page.goto("/users");
    await page.getByLabel("Search users").fill(seed.users.bob.id);
    const rows = page.getByRole("table").getByRole("row");
    await expect(rows).toHaveCount(2);
    await rows.nth(1).getByRole("button", { name: "Act as" }).click();
    await expect(toasts(page).filter({ hasText: "Acting as bob" })).toBeVisible();
    await expect(rows.nth(1)).toContainText("Acting as");
    // the choice is remembered
    await page.reload();
    await expect(page.getByRole("button", { name: "bob", exact: true })).toBeVisible();
});
