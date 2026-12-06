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
            <div className="legalstrip">
                Simulated trading. No real money moves, and no real money comes back.
            </div>
            <header className="topbar">
                <a className="wordmark" href="#/">
                    For Legal Reasons,
                    <br />
                    this is <b>Game</b>
                </a>
                <nav className="nav" aria-label="Main">
                    {link("/", "Markets", path === "/" || path.startsWith("/markets"))}
                    {link("/wallet", "Wallet", path === "/wallet")}
                    {link("/orders", "Orders", path === "/orders")}
                    {me?.role === "admin" && link("/admin", "Admin", path === "/admin")}
                </nav>
                <div className="who">
                    {me ? (
                        <>
                            <span>
                                Playing as <strong>{me.user_name}</strong>
                                {me.role === "admin" ? " (the house)" : ""}
                            </span>
                            <button className="btn btn-ghost" onClick={logout}>
                                Log out
                            </button>
                        </>
                    ) : (
                        <a className="btn btn-gold" href="/api/v1/auth/login" style={{ textDecoration: "none" }}>
                            Log in
                        </a>
                    )}
                </div>
            </header>
            <main>{children}</main>
            <footer className="footer">
                <p className="fine">
                    * Everything on this site is a game. Balances, prices and trades are simulated by
                    our own trading engine and have no value outside it. Prices move because players
                    trade, and players are the only reason they move. “Free” means free to start.
                    Past results do not predict future results, and neither do present ones.
                </p>
                <p className="fine">
                    Fees are charged on every filled order, to the maker and to the taker, in basis
                    points shown on each market. Orders can be cancelled until the moment they can’t.
                    Unrealized losses are not losses until you stop looking at them.
                </p>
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
    if (path === "/admin") {
        if (!me) return <LoginCall what="the admin desk" />;
        if (me.role !== "admin")
            return (
                <div className="panel" style={{ maxWidth: 560 }}>
                    <h2>The house only</h2>
                    <p className="dim" style={{ marginTop: "0.6rem" }}>
                        Your account can’t open or change markets.
                    </p>
                </div>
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
