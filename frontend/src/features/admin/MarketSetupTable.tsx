import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "react-router";
import { errorMessage } from "@/api";
import { marketQueries } from "@/api/queries";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import {
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
} from "@/components/ui/table";
import { MarketStatusBadge } from "@/features/market/MarketStatusBadge";
import { formatBps, formatTrimmed } from "@/lib/format";
import { cn } from "@/lib/utils";
import type { Market } from "@/types/Market";
import { EditMarketDialog } from "./EditMarketDialog";

const NUMBER = "text-right";
// The columns a narrow table leaves out, by its own width (container queries, see
// OrdersTable): below 32rem (512 px) the fees move under the market's name, the minimums
// show from 42rem (672 px) and the steps from 56rem (896 px).
const FEES = "hidden @lg:table-cell";
const MINIMUMS = "hidden @2xl:table-cell";
const STEPS = "hidden @4xl:table-cell";

// "0.10% / 0.30%": maker, then taker
function fees(market: Market): string {
    return `${formatBps(market.maker_fee_bps)} / ${formatBps(market.taker_fee_bps)}`;
}

// "0.0001" and a muted "BTC"
function Rule({ value, asset }: { value: string; asset: string }) {
    return (
        <>
            {formatTrimmed(value)} <span className="text-muted-foreground">{asset}</span>
        </>
    );
}

function MarketSetupRow({ market, onEdit }: { market: Market; onEdit: () => void }) {
    const navigate = useNavigate();
    const base = market.base_asset.symbol;
    const quote = market.quote_asset.symbol;

    return (
        // the whole row opens the market; the symbol is the link for keyboard users
        <TableRow
            className="cursor-pointer"
            onClick={() => navigate(`/markets/${market.symbol}`)}>
            <TableCell>
                <Link
                    to={`/markets/${market.symbol}`}
                    className="font-semibold hover:underline"
                    onClick={(event) => event.stopPropagation()}>
                    {market.symbol}
                </Link>
                {/* table cells don't wrap; this line may, so phones keep more columns */}
                <div className="min-w-36 text-xs whitespace-normal text-muted-foreground">
                    {market.base_asset.name} in {market.quote_asset.name}, prices with{" "}
                    {market.price_decimals} decimals
                    <span className="@lg:hidden">. Fees {fees(market)}</span>
                </div>
            </TableCell>
            <TableCell>
                <MarketStatusBadge status={market.status} />
            </TableCell>
            <TableCell className={cn(NUMBER, MINIMUMS)}>
                <Rule value={market.min_base_quantity} asset={base} />
            </TableCell>
            <TableCell className={cn(NUMBER, MINIMUMS)}>
                <Rule value={market.min_quote_quantity} asset={quote} />
            </TableCell>
            <TableCell className={cn(NUMBER, STEPS)}>
                <Rule value={market.quantity_step} asset={base} />
            </TableCell>
            <TableCell className={cn(NUMBER, STEPS)}>
                <Rule value={market.price_step} asset={quote} />
            </TableCell>
            <TableCell className={cn(NUMBER, FEES)}>{fees(market)}</TableCell>
            <TableCell className="text-right">
                <Button
                    variant="outline"
                    size="xs"
                    aria-label={`Edit ${market.symbol}`}
                    onClick={(event) => {
                        // the row opens the market when clicked
                        event.stopPropagation();
                        onEdit();
                    }}>
                    Edit
                </Button>
            </TableCell>
        </TableRow>
    );
}

// Every market with the rules its orders follow, and "Edit" to change its status, rules
// or fees.
export function MarketSetupTable() {
    const markets = useQuery(marketQueries.list());
    // The market being edited. Its dialog sits outside the rows: a dialog's events bubble
    // through React to the row (it's rendered elsewhere in the page, not in the row), and
    // a click on a row opens its market.
    const [editing, setEditing] = useState<Market | null>(null);
    const columns = ["", "", MINIMUMS, MINIMUMS, STEPS, STEPS, FEES, ""];

    if (markets.isError) {
        return (
            <p role="alert" className="p-2 text-destructive">
                Couldn't load the markets: {errorMessage(markets.error)}
            </p>
        );
    }
    if (markets.isSuccess && markets.data.length === 0) {
        return (
            <p className="p-2 text-muted-foreground">
                No markets yet. Create one from two ledgers, like BTC priced in USD.
            </p>
        );
    }

    return (
        <div className="@container">
            <Table className="font-stretch-semi-condensed">
                <TableHeader>
                    <TableRow>
                        <TableHead>Market</TableHead>
                        <TableHead>Status</TableHead>
                        <TableHead className={cn(NUMBER, MINIMUMS)}>
                            Smallest amount
                        </TableHead>
                        <TableHead className={cn(NUMBER, MINIMUMS)}>
                            Smallest value
                        </TableHead>
                        <TableHead className={cn(NUMBER, STEPS)}>Amount step</TableHead>
                        <TableHead className={cn(NUMBER, STEPS)}>Price step</TableHead>
                        <TableHead className={cn(NUMBER, FEES)}>
                            Fees (maker / taker)
                        </TableHead>
                        <TableHead>
                            <span className="sr-only">Actions</span>
                        </TableHead>
                    </TableRow>
                </TableHeader>
                <TableBody>
                    {markets.isPending
                        ? [0, 1].map((row) => (
                              <TableRow key={row}>
                                  {columns.map((className, cell) => (
                                      <TableCell key={cell} className={className}>
                                          <Skeleton className="h-4 w-full" />
                                      </TableCell>
                                  ))}
                              </TableRow>
                          ))
                        : markets.data.map((market) => (
                              <MarketSetupRow
                                  key={market.market_id}
                                  market={market}
                                  onEdit={() => setEditing(market)}
                              />
                          ))}
                </TableBody>
            </Table>
            {editing && (
                // keyed, so another market starts from its own values
                <EditMarketDialog
                    key={editing.market_id}
                    market={editing}
                    onClose={() => setEditing(null)}
                />
            )}
        </div>
    );
}
