import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api } from "../api";
import type { Me } from "../types/Me";
import type { UserQuest } from "../types/UserQuest";
import { clock, secondsUntil, useDaily, useNow, useQuests } from "../lib/rewards";
import { money } from "../lib/format";
import { ChipFace } from "../components/Chips";
import { ErrorNote } from "../components/Note";
import { Party } from "../components/Party";
import "./Rewards.css";
import { Button } from "../ui/Button";
import { Panel } from "../ui/Panel";

type Won = { shout: string; sum: string; line: string };
const QUEST_SECONDS = 300;

const amountOf = (amount: string) => money(amount, Number.isInteger(Number(amount)) ? 0 : 2);

function useRefresh() {
    const qc = useQueryClient();
    return () => {
        void qc.invalidateQueries({ queryKey: ["rewards"] });
        void qc.invalidateQueries({ queryKey: ["accounts"] });
    };
}

function Streak({ me, onWin }: { me: Me; onWin: (w: Won) => void }) {
    const daily = useDaily(me.user_id);
    const prizes = useQuery({ queryKey: ["rewards", "days"], queryFn: api.rewards.days });
    const now = useNow();
    const refresh = useRefresh();
    const claim = useMutation({
        mutationFn: () => api.rewards.claimDaily(me.user_id),
        onSuccess: (r) => {
            onWin({ shout: r.day === 7 ? "Jackpot!" : "Paid!", sum: `+${amountOf(r.amount)} ${r.asset}`, line: `Day ${r.day} of 7 collected.` });
            refresh();
        },
        onError: refresh,
    });

    if (daily.isError) return <ErrorNote error={daily.error} />;
    if (!daily.data) return <p className="dim">Checking your streak…</p>;
    const d = daily.data;
    // when the next UTC day starts, ask again
    const left = secondsUntil(d.next_claim_at, now);

    return (
        <Panel as="section" board className="streak" aria-labelledby="streak-h">
            <div className="streak-head">
                <h2 id="streak-h">Daily reward</h2>
                <p className="dim">Seven days, rising prizes. Miss one and you’re back to day 1. Funny how that works.</p>
            </div>
            <ol className="streak-days">
                {Array.from({ length: 7 }, (_, i) => {
                    const day = i + 1;
                    const prize = day === d.day && d.amount && d.asset ? { amount: d.amount, asset: d.asset } : prizes.data?.find((p) => p.day === day);
                    const got = day < d.day || (day === d.day && d.claimed_today);
                    const state = got ? "got" : day === d.day ? "today" : "later";
                    return (
                        <li key={day} className={`${state} ${day === 7 ? "jackpot" : ""}`} aria-current={day === d.day ? "step" : undefined}>
                            <span className="streak-n">Day {day}</span>
                            <ChipFace className={day === 7 ? "amber" : ""} label={String(day)} />
                            <b>{prize ? `${amountOf(prize.amount)} ${prize.asset}` : "No prize"}</b>
                            <span className="streak-state">{got ? "Collected" : day === d.day ? "Today" : " "}</span>
                        </li>
                    );
                })}
            </ol>
            <div className="streak-act">
                {d.claimed_today ? (
                    <p>
                        Come back in <b className="num">{clock(left)}</b>. We’ll be here. So will the streak, until it isn’t.
                    </p>
                ) : d.needs_wallet ? (
                    <p>
                        Today pays in {d.asset}, and you have nowhere to put it. <a href="#/wallet">Open a {d.asset} account</a>.
                    </p>
                ) : !d.amount ? (
                    <p>The house hasn’t set a prize for day {d.day} yet.</p>
                ) : (
                    <>
                        <span className="cta-wrap">
                            <Button variant="go" lights disabled={!d.claimable || claim.isPending} onClick={() => claim.mutate()}>
                                {claim.isPending ? "Collecting…" : `Collect ${amountOf(d.amount)} ${d.asset}`}
                            </Button>
                        </span>
                        <p className="dim">
                            Gone in <span className="num">{clock(left)}</span>.
                        </p>
                    </>
                )}
                {claim.isError && <ErrorNote error={claim.error} overrides={{ 409: "That can’t be collected right now. It may already be yours." }} />}
            </div>
        </Panel>
    );
}

function Collect({ me, quest, onWin }: { me: Me; quest: UserQuest; onWin: (w: Won) => void }) {
    const refresh = useRefresh();
    const claim = useMutation({
        mutationFn: () => api.rewards.claimQuest(me.user_id, quest.quest_id),
        onSuccess: (q) => {
            onWin({ shout: "Paid!", sum: `+${q.reward_eur} EUR`, line: q.title });
            refresh();
        },
        onError: refresh,
    });
    return (
        <>
            <Button variant="go" disabled={claim.isPending} onClick={() => claim.mutate()}>
                {claim.isPending ? "Collecting…" : `Collect ${quest.reward_eur} EUR`}
            </Button>
            {claim.isError && (
                <ErrorNote error={claim.error} overrides={{ 409: "Couldn’t pay this. You need an open EUR account to be paid into." }} />
            )}
        </>
    );
}

function Quests({ me, onWin }: { me: Me; onWin: (w: Won) => void }) {
    const quests = useQuests(me.user_id);
    const now = useNow();
    if (quests.isError) return <ErrorNote error={quests.error} />;
    if (!quests.data) return <p className="dim">Dealing you a quest…</p>;
    const { current, claimable } = quests.data;
    const left = current ? secondsUntil(current.expires_at, now) : 0;
    const waiting = claimable.filter((q) => q.quest_id !== current?.quest_id);
    const wallet = current && /wallet/i.test(current.title);

    return (
        <div className="quests">
            <Panel as="section" className="ticket quest" aria-labelledby="quest-h">
                <div className="ticket-head">
                    <h2 id="quest-h">Your quest</h2>
                    <span>New one every 5 min</span>
                </div>
                {!current ? (
                    <p>
                        Nothing you could do right now. <a href="#/wallet">Open a EUR account</a> or ask the house for funds.
                    </p>
                ) : (
                    <>
                        <p className="quest-title">{current.title}</p>
                        <p className="quest-pay">
                            Pays <b>{current.reward_eur} EUR</b>
                        </p>
                        <div className="quest-time">
                            <span className="num">{clock(left)}</span>
                            <span className="quest-bar" aria-hidden="true">
                                <i style={{ transform: `scaleX(${Math.min(1, left / QUEST_SECONDS)})` }} />
                            </span>
                        </div>
                        {current.claimed ? (
                            <p>
                                <span className="stamp up">Paid</span> Next quest when the timer runs out.
                            </p>
                        ) : current.completed ? (
                            <Collect key={current.quest_id} me={me} quest={current} onWin={onWin} />
                        ) : (
                            <Button variant="go" href={wallet ? "#/wallet" : "#/"}>
                                {wallet ? "Go to your wallet" : "Go to the tables"}
                            </Button>
                        )}
                        <p className="fine">
                            Only what you do before the timer ends counts. “Buy” and “sell” mean the order actually trades, so price it to fill.
                        </p>
                    </>
                )}
            </Panel>

            {waiting.length > 0 && (
                <Panel as="section" className="unclaimed" aria-labelledby="unclaimed-h">
                    <h2 id="unclaimed-h">Waiting for you</h2>
                    <ul>
                        {waiting.map((q) => (
                            <li key={q.quest_id}>
                                <span>{q.title}</span>
                                <Collect me={me} quest={q} onWin={onWin} />
                            </li>
                        ))}
                    </ul>
                </Panel>
            )}
        </div>
    );
}

export function Rewards({ me }: { me: Me }) {
    // numbered so that two wins in a row each get their own party
    const [won, setWon] = useState<(Won & { n: number }) | null>(null);
    const win = (w: Won) => setWon((last) => ({ ...w, n: (last?.n ?? 0) + 1 }));
    return (
        <div className="stack">
            <div>
                <h1 className="sec-title">Free money*</h1>
                <p className="fine">*Not money. And you pay for it by coming back.</p>
            </div>
            <div className="rewards-grid">
                <Streak me={me} onWin={win} />
                <Quests me={me} onWin={win} />
            </div>
            {won && (
                <Party key={won.n} shout={won.shout} sum={won.sum} onClose={() => setWon(null)}>
                    <p>{won.line}</p>
                    <p className="fine">The house gives, so that you stay.</p>
                </Party>
            )}
        </div>
    );
}
