// Light and dark: the app follows the system setting until a theme is chosen in the top bar
import { expect, test } from "./fixtures.ts";

const DARK = /(^|\s)dark(\s|$)/;

test.describe("with a dark system setting", () => {
    test.use({ colorScheme: "dark" });

    test("the app starts dark", async ({ page }) => {
        await page.goto("/markets");
        await expect(page.locator("html")).toHaveClass(DARK);
    });
});

test("the theme menu switches the theme and remembers it", async ({ page }) => {
    // Playwright's browsers have a light system setting unless a test says otherwise
    await page.goto("/markets");
    const html = page.locator("html");
    await expect(html).not.toHaveClass(DARK);

    await page.getByRole("button", { name: "Change theme" }).click();
    await page.getByRole("menuitemradio", { name: "Dark" }).click();
    await expect(html).toHaveClass(DARK);
    await page.reload();
    await expect(html).toHaveClass(DARK);

    await page.getByRole("button", { name: "Change theme" }).click();
    await page.getByRole("menuitemradio", { name: "Same as system" }).click();
    await expect(html).not.toHaveClass(DARK);
});
