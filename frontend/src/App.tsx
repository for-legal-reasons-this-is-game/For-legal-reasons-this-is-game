import type { ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api } from "./api";
import { useMe } from "./auth/useMe";
import type { Me } from "./types/Me";
import { usePath } from "./lib/router";
import { Home } from "./pages/Home";
import { MarketPage } from "./pages/MarketPage";
import { Wallet } from "./pages/Wallet";
import { Orders } from "./pages/Orders";
import { Admin } from "./pages/Admin";
import { LoginCall } from "./components/LoginCall";
import { Tape } from "./components/Tape";
import { Payout } from "./components/Payout";
import { Rewards } from "./pages/Rewards";
import { Leaderboard } from "./pages/Leaderboard";
import { Privacy, Terms } from "./pages/Legal";
import { RewardsLink } from "./components/RewardsLink";
import { QuestParty } from "./components/QuestParty";
import { NewQuest } from "./components/NewQuest";
import { Button } from "./ui/Button";
import { Panel } from "./ui/Panel";

function Shell({ me, path, children }: { me: Me | null; path: string; children: ReactNode }) {
    const queryClient = useQueryClient();

    // Ends the session on the backend, then drops everything cached except "me", so the next
    // person on this page never sees the previous user's data.
    async function logout() {
        try {
            await api.auth.logout();
        } catch {
            // the next /auth/me tells the truth
        }
        queryClient.removeQueries({ predicate: (q) => q.queryKey[0] !== "me" });
        queryClient.setQueryData(["me"], null);
    }

    const link = (href: string, label: string, active: boolean) => (
        <a href={`#${href}`} aria-current={active ? "page" : undefined}>
            {label}
        </a>
    );

    return (
        <div className="shell">
            <header className="topbar">
                <a className="wordmark" href="#/">
                    <svg viewBox="0 0 40 40" aria-hidden="true">
                        <circle cx="20" cy="20" r="19" fill="#08220f" />
                        <circle cx="20" cy="20" r="19" fill="none" stroke="#b6ff2e" strokeWidth="5" strokeDasharray="7.4 7.4" />
                        <circle cx="20" cy="20" r="12.5" fill="#b6ff2e" />
                        <path d="M20 11.5v17M24.6 15.4c-1-1.3-2.7-1.9-4.6-1.9-2.6 0-4.4 1.2-4.4 3.1 0 4.5 9.4 2.2 9.4 6.8 0 2-2 3.3-4.9 3.3-2 0-3.9-.7-5-2.2" fill="none" stroke="#08220f" strokeWidth="2.2" strokeLinecap="round" />
                    </svg>
                    <span>
                        For Legal Reasons,
                        <br />
                        this is <b>Game</b>
                    </span>
                </a>
                <nav className="nav" aria-label="Main">
                    {link("/", "Markets", path === "/" || path.startsWith("/markets"))}
                    {link("/wallet", "Wallet", path === "/wallet")}
                    {link("/orders", "Orders", path === "/orders")}
                    {me && <RewardsLink userId={me.user_id} active={path === "/rewards"} />}
                    {link("/leaderboard", "Rich list", path === "/leaderboard")}
                    {me?.role === "admin" && link("/admin", "Admin", path === "/admin")}
                </nav>
                <div className="who">
                    {me ? (
                        <>
                            <span>
                                Playing as <strong>{me.user_name}</strong>
                                {me.role === "admin" ? " (the house)" : ""}
                            </span>
                            <Button variant="ghost" onClick={logout}>
                                Log out
                            </Button>
                        </>
                    ) : (
                        <Button className="no-underline" variant="go" href="/api/v1/auth/login">
                            Log in
                        </Button>
                    )}
                </div>
            </header>
            <Tape />
            <main>{children}</main>
            {me && <Payout key={me.user_id} userId={me.user_id} />}
            {me && <QuestParty key={`quest-${me.user_id}`} userId={me.user_id} />}
            {me && <NewQuest key={`new-quest-${me.user_id}`} userId={me.user_id} quiet={path === "/rewards"} />}
            <footer className="footer">
                <p className="fine">
                    * Everything on this site is a game. Balances, prices and trades are simulated by
                    our own trading engine and have no value outside it. Prices move because players
                    trade, and players are the only reason they move. “Free” means there is nothing to pay with.
                    Past results do not predict future results, and neither do present ones.
                </p>
                <p className="fine">
                    Orders can be cancelled until the moment they can’t.
                    Unrealized losses are not losses until you stop looking at them.
                </p>
                <nav className="mt-[1.2rem] flex gap-[1.5rem] text-[0.85rem] font-bold" aria-label="Legal">
                    <a href="#/privacy">Privacy Policy</a>
                    <a href="#/terms">Terms of Service</a>
                </nav>
            </footer>
        </div>
    );
}

function Body({ me, path }: { me: Me | null; path: string }) {
    if (path.startsWith("/markets/")) {
        const symbol = decodeURIComponent(path.slice("/markets/".length));
        return <MarketPage key={symbol} symbol={symbol} me={me} />;
    }
    if (path === "/wallet") return me ? <Wallet me={me} /> : <LoginCall what="your wallet" />;
    if (path === "/orders") return me ? <Orders me={me} /> : <LoginCall what="your orders" />;
    if (path === "/rewards") return me ? <Rewards me={me} /> : <LoginCall what="your rewards" />;
    if (path === "/leaderboard") return me ? <Leaderboard me={me} /> : <LoginCall what="the rich list" />;
    if (path === "/privacy") return <Privacy />;
    if (path === "/terms") return <Terms />;
    if (path === "/admin") {
        if (!me) return <LoginCall what="the admin desk" />;
        if (me.role !== "admin")
            return (
                <Panel className="max-w-[560px]">
                    <h2>The house only</h2>
                    <p className="dim mt-[0.6rem]">
                        Your account can’t open or change markets.
                    </p>
                </Panel>
            );
        return <Admin />;
    }
    return <Home me={me} />;
}

export default function App() {
    const path = usePath();
    const { isPending, isError, data: me } = useMe();

    // If the login state can't be read at all, the pages still work as a signed-out visitor.
    const who = isPending || isError ? null : (me ?? null);
    return (
        <Shell me={who} path={path}>
            <Body me={who} path={path} />
        </Shell>
    );
}
