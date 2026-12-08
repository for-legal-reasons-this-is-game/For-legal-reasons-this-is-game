import { useQueries } from "@tanstack/react-query";
import { api } from "../api";
import { useWalletAccounts } from "../lib/accounts";
import { money, trimDecimals } from "../lib/format";
import type { Market } from "../types/Market";
import type { Me } from "../types/Me";
import { ChipStack } from "./Chips";
import { Panel } from "../ui/Panel";

// How much of the player is riding on this market: cash in hand against what is held in the asset,
// valued at the latest price. Display only.
export function Stake({ market, me, lastPrice }: { market: Market; me: Me; lastPrice: string | null }) {
    const { accounts } = useWalletAccounts(me.user_id);
    const base = accounts.find((a) => a.symbol === market.base_asset.symbol);
    const quote = accounts.find((a) => a.symbol === market.quote_asset.symbol);
    const positions = useQueries({
        queries: [base, quote].map((a) => ({
            queryKey: ["accounts", a?.account_id ?? "none", "position"],
            queryFn: () => api.accounts.position(a!.account_id),
            enabled: !!a,
            refetchInterval: 8000,
        })),
    });
    if (!base || !quote) return null;

    const held = positions[0].data?.net_posted ?? "0";
    const cash = positions[1].data?.net_posted ?? "0";
    const riding = Number(held) * Number(lastPrice ?? 0);
    const total = riding + Number(cash);
    const share = total > 0 ? riding / total : 0;
    return (
        <Panel as="section" board className="stake" aria-label="Your chips">
            <h2>Your chips</h2>
            <div className="stake-stacks">
                <figure>
                    <ChipStack tone="cash" share={total > 0 ? 1 - share : 0} />
                    <figcaption>
                        <b>{money(cash, 2)}</b>
                        <span>{market.quote_asset.symbol} in hand</span>
                    </figcaption>
                </figure>
                <figure>
                    <ChipStack tone="risk" share={share} />
                    <figcaption>
                        <b>{trimDecimals(held, 6)}</b>
                        <span>{market.base_asset.symbol} on the table</span>
                    </figcaption>
                </figure>
            </div>
            <p className="stake-line">
                {share === 0
                    ? "Nothing riding yet. The house is patient."
                    : `${(share * 100).toFixed(share < 0.1 ? 1 : 0)}% of your stack is riding on ${market.base_asset.symbol}. Brave. Or something.`}
            </p>
        </Panel>
    );
}
