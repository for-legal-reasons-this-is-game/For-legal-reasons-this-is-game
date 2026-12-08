import { useQuery } from "@tanstack/react-query";
import { api } from "../api";
import type { Me } from "../types/Me";
import type { LeaderboardEntry } from "../types/LeaderboardEntry";
import { money } from "../lib/format";
import { ChipStack } from "../components/Chips";
import { ErrorNote } from "../components/Note";
import "./Leaderboard.css";
import { Button } from "../ui/Button";
import { Panel, PanelHead } from "../ui/Panel";

// the backend sends at most this many rows
const TOP = 100;

const eur = (value: string) => money(value, 2);
const share = (part: number, whole: number) => (whole > 0 ? part / whole : 0);

function percentOf(part: number, whole: number): string {
    const p = share(part, whole) * 100;
    if (p > 0 && p < 1) return "under 1%";
    return `${Math.round(p)}%`;
}

// A class system, assigned by money and nothing else.
function standing(e: LeaderboardEntry, richest: number, last: number): string {
    const worth = Number(e.total_eur);
    if (worth === 0) return "Human capital";
    if (e.rank === 1) return "Job creator";
    if (e.rank === 2) return "Heir apparent";
    if (e.rank === 3) return "Self-made*";
    if (e.rank === last) return "Backbone of the economy";
    const part = share(worth, richest);
    if (part >= 0.5) return "Asset rich";
    if (part >= 0.1) return "Middle class, for now";
    return "Temporarily embarrassed millionaire";
}

function Headline({ entries }: { entries: LeaderboardEntry[] }) {
    const worths = entries.map((e) => Number(e.total_eur));
    const all = worths.reduce((a, b) => a + b, 0);
    const half = Math.floor(entries.length / 2);
    const bottom = worths.slice(entries.length - half).reduce((a, b) => a + b, 0);
    const among = entries.length >= TOP ? `the top ${TOP}` : "everyone here";

    if (all === 0)
        return (
            <div className="rl-say">
                <h1>Nobody owns anything.</h1>
                <p>Perfect equality. We are working to fix it.</p>
            </div>
        );
    return (
        <div className="rl-say">
            <h1>
                <span className="rl-name">{entries[0].user_name}</span> holds <em>{percentOf(worths[0], all)}</em> of all the money.
            </h1>
            <p>
                {half === 0
                    ? "A monopoly. The market has never been more efficient."
                    : `The bottom half of ${among}, ${half === 1 ? "one player" : `${half} players`}, ${half === 1 ? "holds" : "share"} ${percentOf(bottom, all)}${half === 1 ? "." : " between them."}`}
            </p>
        </div>
    );
}

// The three biggest fortunes as stacks of chips, on one floor and to the same scale.
function Stacks({ entries }: { entries: LeaderboardEntry[] }) {
    const richest = Number(entries[0].total_eur);
    return (
        <Panel as="ol" board className="rl-stacks" aria-label="The three biggest fortunes, to scale">
            {entries.slice(0, 3).map((e) => (
                <li key={e.user_id} className={`rl-place-${e.rank}`}>
                    <ChipStack share={share(Number(e.total_eur), richest)} tone={e.rank === 1 ? "risk" : "cash"} />
                    <b>{e.user_name}</b>
                    <span>{eur(e.total_eur)} EUR</span>
                    <i>Number {e.rank}</i>
                </li>
            ))}
        </Panel>
    );
}

function Ladder({ entries, myId }: { entries: LeaderboardEntry[]; myId: string }) {
    const richest = Number(entries[0].total_eur);
    const last = entries.length;
    return (
        <Panel as="section" board className="rl-ladder" aria-labelledby="rl-ladder-h">
            <PanelHead>
                <h2 id="rl-ladder-h">Where everyone belongs</h2>
                <span className="dim">Bars are to scale. That’s the problem.</span>
            </PanelHead>
            <div className="scroll">
                <table className="table">
                    <thead>
                        <tr>
                            <th scope="col">Rank</th>
                            <th scope="col">Player</th>
                            <th scope="col" className="rl-scale">
                                Share of the richest
                            </th>
                            <th scope="col" className="r">
                                Net worth, EUR
                            </th>
                        </tr>
                    </thead>
                    <tbody>
                        {entries.map((e) => {
                            const part = share(Number(e.total_eur), richest);
                            const mine = e.user_id === myId;
                            return (
                                <tr key={e.user_id} className={mine ? "rl-mine" : undefined}>
                                    <td className="rl-rank">{e.rank}</td>
                                    <td className="rl-who">
                                        <b>
                                            {e.user_name}
                                            {mine && <span className="rl-you">You</span>}
                                        </b>
                                        <small>{standing(e, richest, last)}</small>
                                    </td>
                                    <td className="rl-scale">
                                        <span className="rl-bar" role="img" aria-label={percentOf(part, 1)}>
                                            {/* anything at all stays visible */}
                                            {part > 0 && <i style={{ width: `max(2px, ${part * 100}%)` }} />}
                                        </span>
                                    </td>
                                    <td className="r">{eur(e.total_eur)}</td>
                                </tr>
                            );
                        })}
                    </tbody>
                </table>
            </div>
            <p className="fine">* With money the house gave them.</p>
        </Panel>
    );
}

function Station({ me, own, entries }: { me: Me; own: LeaderboardEntry | null; entries: LeaderboardEntry[] }) {
    // the row above is only known inside the part of the board that was sent
    const above = own ? entries[own.rank - 2] : undefined;
    const below = own?.rank === 1 ? entries[1] : undefined;
    const gap = (a: string, b: string) => money((Number(a) - Number(b) + 0.01).toFixed(2), 2);

    return (
        <Panel as="section" className="ticket rl-station" aria-labelledby="rl-station-h">
            <header className="ticket-head">
                <h2 id="rl-station-h">Your station in life</h2>
            </header>
            {own ? (
                <>
                    <p className="rl-pos">
                        <b>#{own.rank}</b>
                        {entries.length < TOP && <span>of {entries.length}</span>}
                    </p>
                    <p className="rl-worth">{eur(own.total_eur)} EUR</p>
                    {above && (
                        <p>
                            <b>{gap(above.total_eur, own.total_eur)} EUR</b> more and you pass {above.user_name}. They would hardly notice. You would never shut up.
                        </p>
                    )}
                    {own.rank === 1 && (
                        <p>
                            Nobody above you.{" "}
                            {below ? `${below.user_name} is ${money((Number(own.total_eur) - Number(below.total_eur)).toFixed(2), 2)} EUR behind and thinking about you.` : "Nobody below you either."}
                        </p>
                    )}
                </>
            ) : me.role === "admin" ? (
                <p>You are the house. The house isn’t ranked, because it would be rude to win your own game.</p>
            ) : (
                <p>You aren’t on the list. A new fortune takes a few seconds to be noticed. A house account never is.</p>
            )}
            {me.role !== "admin" && (
                <div className="rl-act">
                    <Button variant="go" lights href="#/">
                        Get richer
                    </Button>
                    <Button variant="ghost" href="#/rewards">
                        or accept charity
                    </Button>
                </div>
            )}
            <p className="fine">Hard work, talent and being a good person are not included in this figure.</p>
        </Panel>
    );
}

export function Leaderboard({ me }: { me: Me }) {
    const board = useQuery({ queryKey: ["leaderboard"], queryFn: api.leaderboard, refetchInterval: 10_000 });

    if (board.isError && !board.data) return <ErrorNote error={board.error} />;
    if (!board.data) return <p className="dim">Counting everybody’s money…</p>;
    const { entries, me: own } = board.data;

    return (
        <div className="stack rl">
            {entries.length === 0 ? (
                <div className="rl-say">
                    <h1>The list is empty.</h1>
                    <p>No players yet, so for now nobody is losing.</p>
                </div>
            ) : (
                <div className="rl-hero">
                    <Headline entries={entries} />
                    <Stacks entries={entries} />
                </div>
            )}
            <div className="rl-grid">
                {entries.length > 0 && <Ladder entries={entries} myId={me.user_id} />}
                <aside>
                    <Station me={me} own={own} entries={entries} />
                    <section className="rl-rules" aria-labelledby="rl-rules-h">
                        <h2 id="rl-rules-h">What counts as being someone</h2>
                        <ul>
                            <li>Your euros, including those tied up in open orders.</li>
                            <li>Anything with a EUR market, at its last trade price.</li>
                            <li>Anything without one is worth nothing, however much you love it.</li>
                            <li>The house is left off.</li>
                        </ul>
                        <p className="fine">
                            One sale between two strangers can reprice your whole life. This is called the market. The list updates about every 10 seconds.
                        </p>
                    </section>
                </aside>
            </div>
        </div>
    );
}
