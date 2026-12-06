import type { ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api, errorMessage } from "../api";
import type { Me } from "../types/Me";
import { useMe } from "./useMe";

// Shows `children(me)` once someone is logged in. Otherwise shows a login link, or the reason
// the login state could not be read. The login link is a plain page load, not a fetch: the
// browser goes to the backend, on to Keycloak and back here with a session cookie.
export function LoginGate({ children }: { children: (me: Me) => ReactNode }) {
    const { isPending, isError, error, data: me } = useMe();
    const queryClient = useQueryClient();

    // Asks the backend to end the session (it also ends the Keycloak session), then shows the
    // login screen. Every cached answer except "me" is dropped first, so the next person to log in
    // on this page never sees the previous user's data ("me" itself must stay, because this gate
    // is watching it). A failed logout request is not shown: the next /auth/me tells the truth.
    async function logout() {
        try {
            await api.auth.logout();
        } catch {
            // see above
        }
        queryClient.removeQueries({ predicate: (query) => query.queryKey[0] !== "me" });
        queryClient.setQueryData(["me"], null);
    }

    if (isPending) return <div>Loading...</div>;
    if (isError) return <div style={{ color: "red" }}>{errorMessage(error)}</div>;
    if (!me) {
        return (
            <div>
                <h3>You are not logged in</h3>
                <a href="/api/v1/auth/login">Log in</a>
            </div>
        );
    }
    return (
        <>
            <div>
                Hello, {me.user_name} ({me.role}) <button onClick={logout}>Log out</button>
            </div>
            {children(me)}
        </>
    );
}
