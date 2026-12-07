import { useEffect, useRef, useState } from "react";

const DIGITS = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];

function Reel({ digit, delay }: { digit: number; delay: number }) {
    return (
        <span className="reel" aria-hidden="true">
            <span
                className="reel-strip"
                style={{ transform: `translateY(${-digit}em)`, transitionDelay: `${delay}ms` }}>
                {DIGITS.map((d) => (
                    <span key={d}>{d}</span>
                ))}
            </span>
        </span>
    );
}

// A price shown on slot-machine reels. Each digit rolls to its new value when the price
// changes, right-most digit first. The accessible name carries the plain text value.
// A new price with more or fewer digits remounts the reels (the key includes the length).
export function Reels({ value, flash = true }: { value: string; flash?: boolean }) {
    const chars = value.split("");
    const prev = useRef(value);
    const [dir, setDir] = useState<"up" | "down" | "flat">("flat");

    useEffect(() => {
        if (prev.current !== value) {
            const a = Number(value);
            const b = Number(prev.current);
            setDir(a > b ? "up" : a < b ? "down" : "flat");
            prev.current = value;
        }
    }, [value]);

    const lastDigit = chars.reduce((acc, c, i) => (/\d/.test(c) ? i : acc), -1);
    return (
        <span className="reels-frame" role="img" aria-label={value}>
            <span className={`reels ${flash ? dir : ""}`} aria-hidden="true" key={chars.length}>
                {chars.map((c, i) =>
                    /\d/.test(c) ? (
                        <Reel key={i} digit={Number(c)} delay={(lastDigit - i) * 70} />
                    ) : (
                        <span key={i} className="reel-static sep">
                            {c}
                        </span>
                    ),
                )}
            </span>
        </span>
    );
}
