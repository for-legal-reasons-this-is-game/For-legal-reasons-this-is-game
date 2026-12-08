import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { api } from "../api";

export function useDaily(userId: string) {
    return useQuery({
        queryKey: ["rewards", userId, "daily"],
        queryFn: () => api.rewards.daily(userId),
        refetchInterval: 60_000,
    });
}

// Reading the board is what hands out a new quest and checks progress, so it is asked often.
export function useQuests(userId: string) {
    return useQuery({
        queryKey: ["rewards", userId, "quests"],
        queryFn: () => api.rewards.quests(userId),
        refetchInterval: 5000,
    });
}

export function useNow() {
    const [now, setNow] = useState(() => Date.now());
    useEffect(() => {
        const id = window.setInterval(() => setNow(Date.now()), 1000);
        return () => window.clearInterval(id);
    }, []);
    return now;
}

export const secondsUntil = (iso: string, now: number) => Math.max(0, Math.ceil((Date.parse(iso) - now) / 1000));

// 73 -> "1:13", 3700 -> "1:01:40"
export function clock(seconds: number): string {
    const two = (n: number) => String(n).padStart(2, "0");
    const h = Math.floor(seconds / 3600);
    const m = Math.floor((seconds % 3600) / 60);
    const s = seconds % 60;
    return h > 0 ? `${h}:${two(m)}:${two(s)}` : `${m}:${two(s)}`;
}
