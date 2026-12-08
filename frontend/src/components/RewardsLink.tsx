import { clock, secondsUntil, useDaily, useNow, useQuests } from "../lib/rewards";

// The nav item, which nags from every page: how many prizes wait, or how long the quest has left.
export function RewardsLink({ userId, active }: { userId: string; active: boolean }) {
    const daily = useDaily(userId);
    const quests = useQuests(userId);
    const now = useNow();
    const waiting = (quests.data?.claimable.length ?? 0) + (daily.data?.claimable ? 1 : 0);
    const quest = quests.data?.current;
    const left = quest && !quest.completed ? secondsUntil(quest.expires_at, now) : 0;
    return (
        <a href="#/rewards" aria-current={active ? "page" : undefined}>
            Rewards
            {waiting > 0 ? (
                <span className="nag nag-claim" aria-label={`, ${waiting} to collect`}>
                    {waiting}
                </span>
            ) : left > 0 ? (
                <span className="nag nag-clock" aria-label=", quest running">
                    {clock(left)}
                </span>
            ) : null}
        </a>
    );
}
