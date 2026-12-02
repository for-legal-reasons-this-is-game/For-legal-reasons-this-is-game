import type { MarketStatus } from "@/types/MarketStatus";

export const MARKET_STATUS_LABELS: Record<MarketStatus, string> = {
    trading: "Trading",
    cancel_only: "Cancel only",
    halted: "Halted",
};

// What each status means for orders. The backend takes new orders only while a market is
// trading (create_order); cancelling works in every status (cancel_order).
export const MARKET_STATUS_HINTS: Record<MarketStatus, string> = {
    trading: "New orders are taken.",
    cancel_only: "No new orders. Open ones can still be cancelled.",
    halted: "No new orders.",
};
