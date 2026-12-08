import { useEffect, useState } from "react";

// Hash routing: no server rewrite rules needed, and the back button works.
// Routes: #/  #/markets  #/markets/BTC%2FUSD  #/wallet  #/orders  #/rewards  #/admin
export function currentPath(): string {
    const h = window.location.hash.replace(/^#/, "");
    return h === "" ? "/" : h;
}

export function usePath(): string {
    const [path, setPath] = useState(currentPath);
    useEffect(() => {
        const on = () => setPath(currentPath());
        window.addEventListener("hashchange", on);
        return () => window.removeEventListener("hashchange", on);
    }, []);
    return path;
}

export function go(path: string) {
    window.location.hash = path;
}

export const marketPath = (symbol: string) => `/markets/${encodeURIComponent(symbol)}`;
