import { useEffect, useRef, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { api, errorMessage } from "../api";
import { useQuests } from "../lib/rewards";
import type { UserQuest } from "../types/UserQuest";
import { ChipFace } from "./Chips";
import "./QuestParty.css";
import { Button } from "../ui/Button";
import { Lights } from "../ui/Lights";
import { Message } from "../ui/Message";

const still = () => window.matchMedia("(prefers-reduced-motion: reduce)").matches;
const HEADLINE = ["Quest", "complete!"];
const PRAISE = "Incredible. Unstoppable. Historic. Do it again. ";

// Counts from 0 to `to` once the reels have stopped.
function useCountUp(to: number) {
    const [value, setValue] = useState(() => (still() ? to : 0));
    useEffect(() => {
        if (still()) return;
        let frame = 0;
        const start = performance.now() + 2100;
        const step = (now: number) => {
            const t = Math.min(1, Math.max(0, (now - start) / 1200));
            setValue(to * (1 - (1 - t) ** 3));
            if (t < 1) frame = requestAnimationFrame(step);
        };
        frame = requestAnimationFrame(step);
        return () => cancelAnimationFrame(frame);
    }, [to]);
    return value;
}

function Note() {
    return (
        <svg viewBox="0 0 80 40" aria-hidden="true">
            <rect x="1" y="1" width="78" height="38" rx="3" fill="#dfe9d0" stroke="#08220f" strokeWidth="2" />
            <rect x="6" y="6" width="68" height="28" fill="none" stroke="#08220f" strokeWidth="1" strokeDasharray="2 2" />
            <circle cx="40" cy="20" r="10" fill="#b6ff2e" stroke="#08220f" strokeWidth="2" />
            <text x="40" y="21" textAnchor="middle" dominantBaseline="central" fontSize="13" fontWeight="800" fill="#08220f">
                €
            </text>
        </svg>
    );
}

function Jackpot({ userId, quest, onClose }: { userId: string; quest: UserQuest; onClose: () => void }) {
    const qc = useQueryClient();
    const dialog = useRef<HTMLDialogElement>(null);
    const shown = useCountUp(Number(quest.reward_eur));
    const claim = useMutation({
        mutationFn: () => api.rewards.claimQuest(userId, quest.quest_id),
        onSuccess: () => {
            void qc.invalidateQueries({ queryKey: ["accounts"] });
        },
        onSettled: () => void qc.invalidateQueries({ queryKey: ["rewards"] }),
    });

    useEffect(() => {
        dialog.current?.showModal();
    }, []);
    // once paid, take a bow and leave
    useEffect(() => {
        if (!claim.isSuccess) return;
        const timer = window.setTimeout(onClose, 2600);
        return () => window.clearTimeout(timer);
    }, [claim.isSuccess, onClose]);

    return (
        <dialog ref={dialog} className="quest-jackpot board" aria-labelledby="jackpot-h" onCancel={onClose}>
            <Lights out={-1} every={2} chase className="jp-bulbs" />
            <div className="jp-lights" aria-hidden="true">
                <i />
                <i />
            </div>
            <div className="jp-rain" aria-hidden="true">
                {Array.from({ length: 30 }, (_, i) => (
                    <i key={i} style={{ left: `${(i * 37 + 3) % 100}%`, animationDelay: `${(i * 263) % 3000}ms`, animationDuration: `${2600 + ((i * 317) % 1800)}ms`, width: `${3 + (i % 4)}rem` }}>
                        <Note />
                    </i>
                ))}
            </div>
            <div className="jp-cannons" aria-hidden="true">
                {Array.from({ length: 40 }, (_, i) => (
                    <i
                        key={i}
                        className={i % 2 ? "right" : "left"}
                        style={
                            {
                                "--x": `${8 + ((i * 13) % 40)}vw`,
                                "--y": `${35 + ((i * 29) % 55)}vh`,
                                animationDelay: `${1900 + ((i * 71) % 900)}ms`,
                                width: `${1.6 + (i % 5) * 0.5}rem`,
                            } as React.CSSProperties
                        }>
                        <ChipFace className={i % 3 === 0 ? "amber" : ""} />
                    </i>
                ))}
            </div>

            <div className="jp-band" aria-hidden="true">
                <span>{PRAISE.repeat(6)}</span>
            </div>

            <div className="jp-stage">
                <h2 id="jackpot-h" aria-label="Quest complete!">
                    {HEADLINE.map((word, w) => (
                        <span className="jp-word" key={word} aria-hidden="true">
                            {[...word].map((letter, i) => (
                                <span key={i} style={{ animationDelay: `${(w * 6 + i) * 55}ms` }}>
                                    {letter}
                                </span>
                            ))}
                        </span>
                    ))}
                </h2>
                <p className="jp-task">{quest.title}</p>

                <div className="jp-reels" aria-hidden="true">
                    {[0, 1, 2].map((r) => (
                        <span className="jp-reel" key={r}>
                            <span style={{ animationDuration: `${1300 + r * 350}ms` }}>
                                {Array.from({ length: 12 }, (_, i) => (
                                    // the last chip is the one it stops on: three alike
                                    <ChipFace key={i} className={i === 11 || i % 2 === 0 ? "amber" : ""} label={i === 11 ? "$" : "€%?!$"[(i + r) % 5]} />
                                ))}
                            </span>
                        </span>
                    ))}
                </div>

                <p className="jp-sum">+{shown.toFixed(2)} EUR</p>
                <span className="jp-stamp" aria-hidden="true">
                    Winner*
                </span>

                <div className="jp-actions">
                    {claim.isSuccess ? (
                        <p className="jp-paid" role="status">
                            Paid. It’s in your wallet. For now.
                        </p>
                    ) : (
                        <>
                            <span className="cta-wrap">
                                <Button variant="go" lights autoFocus disabled={claim.isPending} onClick={() => claim.mutate()}>
                                    {claim.isPending ? "Collecting…" : `Collect ${quest.reward_eur} EUR`}
                                </Button>
                            </span>
                            <Button variant="ghost" onClick={onClose}>
                                Later
                            </Button>
                        </>
                    )}
                    {claim.isError && (
                        <Message tone="error" as="p" role="alert">
                            {errorMessage(claim.error, { 409: "Couldn’t pay this. You need an open EUR account to be paid into." })}
                        </Message>
                    )}
                </div>
                <p className="fine">*You did a small thing and we made it enormous. That is the product.</p>
            </div>
        </dialog>
    );
}

// Watches for a quest turning complete, on any page. Quests already finished when the app opened
// are not celebrated: the Rewards menu item counts those.
export function QuestParty({ userId }: { userId: string }) {
    const quests = useQuests(userId);
    const seen = useRef<Set<string> | null>(null);
    const [won, setWon] = useState<UserQuest | null>(null);

    useEffect(() => {
        const done = quests.data?.claimable;
        if (!done) return;
        const fresh = seen.current ? done.find((q) => !seen.current!.has(q.quest_id)) : undefined;
        seen.current = new Set([...(seen.current ?? []), ...done.map((q) => q.quest_id)]);
        if (fresh) setWon(fresh);
    }, [quests.data]);

    const [close] = useState(() => () => setWon(null));
    return won ? <Jackpot key={won.quest_id} userId={userId} quest={won} onClose={close} /> : null;
}
