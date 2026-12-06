import { useQuery } from "@tanstack/react-query";
import { api, ApiError } from "../api";
import type { Me } from "../types/Me";

// Asks the backend who is logged in. Resolves to the user, or to null when nobody is (a 401),
// so a logged-out visitor is a normal answer and not an error. Any other failure is thrown and
// shows up as the query's `error`. The key ["me"] is also set to null by main.tsx when any
// request gets a 401, which sends the page back to the login screen.
export function useMe() {
    return useQuery<Me | null>({
        queryKey: ["me"],
        queryFn: async () => {
            try {
                return await api.auth.me();
            } catch (e) {
                if (e instanceof ApiError && e.status === 401) return null;
                throw e;
            }
        },
    });
}
