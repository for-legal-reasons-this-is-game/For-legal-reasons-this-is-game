import { useQuery } from "@tanstack/react-query";
import { api } from "../api";
import type { Me } from "../types/Me";

// Asks the backend who is logged in. Resolves to the user, or to null when nobody is. A failure
// is thrown and shows up as the query's `error`. The key ["me"] is also set to null by main.tsx
// when any request gets a 401, which sends the page back to the login screen.
export function useMe() {
    return useQuery<Me | null>({
        queryKey: ["me"],
        queryFn: () => api.auth.me(),
    });
}
