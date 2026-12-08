import { useEffect, type ReactNode } from "react";
import { ChipFace } from "./Chips";
import "./Payout.css";
import { Button } from "../ui/Button";

const SHOW_MS = 5000;

// The over-the-top moment: falling chips and a card. Nothing here blocks the page: only the button
// takes clicks, and it leaves by itself. Give it a `key` to restart it for the next occasion.
export function Party({ shout, sum, onClose, children }: { shout: string; sum: string; onClose: () => void; children: ReactNode }) {
    useEffect(() => {
        const timer = window.setTimeout(onClose, SHOW_MS);
        const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
        window.addEventListener("keydown", onKey);
        return () => {
            window.clearTimeout(timer);
            window.removeEventListener("keydown", onKey);
        };
        // once per party: a re-render of the caller must not restart the timer
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, []);

    return (
        <div className="payout" role="status">
            <div className="payout-rain" aria-hidden="true">
                {Array.from({ length: 34 }, (_, i) => (
                    <i
                        key={i}
                        style={{
                            left: `${(i * 29 + 7) % 100}%`,
                            animationDelay: `${(i * 137) % 1400}ms`,
                            animationDuration: `${1600 + ((i * 211) % 1200)}ms`,
                            width: `${2 + ((i * 7) % 5) * 0.5}rem`,
                        }}>
                        <ChipFace className={i % 3 === 0 ? "amber" : ""} />
                    </i>
                ))}
            </div>
            <div className="payout-card board">
                <p className="payout-shout">{shout}</p>
                <p className="payout-sum">{sum}</p>
                {children}
                <Button variant="go" onClick={onClose}>
                    Keep playing
                </Button>
            </div>
        </div>
    );
}
