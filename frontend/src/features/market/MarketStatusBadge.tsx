import { Badge } from "@/components/ui/badge";
import { cn } from "@/lib/utils";
import type { MarketStatus } from "@/types/MarketStatus";
import { MARKET_STATUS_LABELS } from "./market-status";

// A muted badge; the small dot carries the state (green when orders can be placed).
export function MarketStatusBadge({ status }: { status: MarketStatus }) {
    return (
        <Badge variant="outline" className="gap-1.5 font-normal">
            <span
                aria-hidden
                className={cn(
                    "size-1.5 rounded-full",
                    status === "trading" ? "bg-gain" : "bg-muted-foreground",
                )}
            />
            {MARKET_STATUS_LABELS[status]}
        </Badge>
    );
}
