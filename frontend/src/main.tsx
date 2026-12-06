import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@fontsource-variable/unbounded";
import "@fontsource-variable/schibsted-grotesk";
import "@fontsource-variable/martian-mono";
import "./index.css";
import App from "./App.tsx";
import {
    MutationCache,
    QueryCache,
    QueryClient,
    QueryClientProvider,
} from "@tanstack/react-query";
import type { ApiError } from "./api/client";

// Treats a 401 answer as the end of the session: clears the cached "me" so the login screen
// shows. Used for every failed query and mutation; other errors are left alone.
function endSessionOn401(error: ApiError) {
    if (error.kind === "http" && error.status === 401) {
        queryClient.setQueryData(["me"], null);
    }
}

// New TanStack: defaultOptions applies to every useQuery in the app.
// By default a failed query is retried 3 times (after ~1s, 2s and 4s), so a
// "not found" took ~7 seconds to appear. A 4xx answer won't change on a retry,
// so only network errors and 5xx (kind "network"/"invalid-response", or
// status >= 500) are retried. `error` is an ApiError (see api/react-query.d.ts).
//
// A 401 from any request means the session ended (expired, logged out elsewhere, or revoked in
// Keycloak): the cached "me" becomes null, which shows the login screen again (see LoginGate).
const queryClient = new QueryClient({
    queryCache: new QueryCache({ onError: endSessionOn401 }),
    mutationCache: new MutationCache({ onError: endSessionOn401 }),
    defaultOptions: {
        queries: {
            retry: (failureCount, error) =>
                failureCount < 3 && !(error.kind === "http" && error.status < 500),
        },
    },
});

createRoot(document.getElementById("root")!).render(
    <StrictMode>
        <QueryClientProvider client={queryClient}>
            <App />
        </QueryClientProvider>
    </StrictMode>,
);
