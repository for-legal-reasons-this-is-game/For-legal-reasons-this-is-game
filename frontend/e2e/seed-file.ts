import { readFileSync } from "node:fs";

// Where e2e/seed.ts writes what it made, for the tests (gitignored, next to the stack's logs)
export const SEED_FILE = new URL("./.stack/seed.json", import.meta.url);

export type SeededUser = {
    id: string;
    name: string;
    accounts: { BTC: string; USD: string; ETH: string };
};

export type Seed = {
    users: { alice: SeededUser; bob: SeededUser; carol: SeededUser };
    // alice's orders (she has no others), by what the tests use them for
    orders: {
        // buy 0.1 BTC at 63,500.00, 0.06 of it filled in three fills
        partlyFilled: string;
        // buy 0.05 BTC at 62,000.00, cancelled at her request
        cancelled: string;
        // sell 0.25 BTC at 66,000.00, waiting in the order book
        openSell: string;
        // buy 50 BTC at 63,000.00: more than her USD can pay for
        rejected: string;
        // buy 1 ETH at 3,000.00, waiting in the order book
        ethBuy: string;
    };
    // carol's filled buy behind two days of BTC-USD trades (bob sold), with hundreds of fills
    historyBuy: string;
    // BTC-USD's last trade, as the API writes prices ("63665.96")
    lastPrice: string;
};

export const readSeed = (): Seed => JSON.parse(readFileSync(SEED_FILE, "utf8"));
