import { useCallback, useEffect, useState } from "react";
import { clock, secondsUntil, useNow, useQuests } from "../lib/rewards";
import type { UserQuest } from "../types/UserQuest";
import { ChipFace } from "./Chips";
import "./NewQuest.css";
import { Button } from "../ui/Button";
import { Lights } from "../ui/Lights";
import { Icon } from "../ui/Icon";

const SHOW_MS = 12_000;

// A loud corner card for a freshly dealt quest. It never takes focus or covers the page: after a
// while it leaves, and the countdown in the menu carries on.
function Alert({ quest, onClose }: { quest: UserQuest; onClose: () => void }) {
    const left = secondsUntil(quest.expires_at, useNow());
    const wallet = /wallet/i.test(quest.title);

    useEffect(() => {
        const timer = window.setTimeout(onClose, SHOW_MS);
        return () => window.clearTimeout(timer);
    }, [onClose]);

    return (
        <aside className="nq board" role="status">
            <div className="nq-burst" aria-hidden="true">
                {Array.from({ length: 12 }, (_, i) => (
                    <i key={i} style={{ "--x": `${((i * 47) % 22) - 4}rem`, "--y": `${-3 - ((i * 31) % 11)}rem`, animationDelay: `${350 + ((i * 53) % 350)}ms` } as React.CSSProperties}>
                        <ChipFace className={i % 3 === 0 ? "amber" : ""} />
                    </i>
                ))}
            </div>
            <div className="nq-head">
                <ChipFace className="amber nq-coin" label="!" />
                <h2>New quest!</h2>
                <button className="nq-close" aria-label="Dismiss" onClick={onClose}>
                    <Icon name="close" />
                </button>
            </div>
            <p className="nq-task">{quest.title}</p>
            <p className="nq-deal">
                <b>+{quest.reward_eur} EUR</b>
                <span>
                    <span className="num">{clock(left)}</span> left
                </span>
            </p>
            <Button variant="go" className="nq-go" href={wallet ? "#/wallet" : "#/"} onClick={onClose}>
                {wallet ? "Go to your wallet" : "Go get it"}
            </Button>
            <span className="nq-fuse" aria-hidden="true" style={{ animationDuration: `${SHOW_MS}ms` }} />
            <Lights out={-0.55} every={1.2} chase className="nq-bulbs" />
        </aside>
    );
}

// `quiet` is for the Rewards page, which already shows the quest: it counts as announced there.
export function NewQuest({ userId, quiet }: { userId: string; quiet: boolean }) {
    const current = useQuests(userId).data?.current ?? null;
    const id = current?.quest_id;
    const store = `quest-announced:${userId}`;
    // the id last announced, kept so that a reload doesn't shout it again
    const [seen, setSeen] = useState(() => sessionStorage.getItem(store));
    if (quiet && id && id !== seen) setSeen(id);
    useEffect(() => {
        if (seen) sessionStorage.setItem(store, seen);
    }, [seen, store]);
    const close = useCallback(() => setSeen(id ?? null), [id]);

    const open = current && !current.completed && !current.claimed && id !== seen ? current : null;
    return open ? <Alert key={open.quest_id} quest={open} onClose={close} /> : null;
}
