import { useLayoutEffect, useRef, useState } from "react";
import "./Lights.css";

type Box = { w: number; h: number; radius: number; border: number; rem: number };

// Marquee bulbs round the parent's outline (the parent must be positioned). The dots are laid along
// the outline itself, a whole number of them, so none is ever cut off at a side or a corner.
// `out` is how far outside the parent's edge they run (negative: inside) and `every` the distance
// between bulbs, both in rem. Bulbs blink in turns, or with `chase` they travel round.
export function Lights({ out, every, chase, className = "" }: { out: number; every: number; chase?: boolean; className?: string }) {
    const ref = useRef<SVGSVGElement>(null);
    const [box, setBox] = useState<Box>();

    useLayoutEffect(() => {
        const parent = ref.current?.parentElement;
        if (!parent) return;
        // also fires once on observe, which takes the first measurement
        const observer = new ResizeObserver(() =>
            setBox({
                w: parent.offsetWidth,
                h: parent.offsetHeight,
                radius: parseFloat(getComputedStyle(parent).borderTopLeftRadius) || 0,
                border: parent.clientLeft,
                rem: parseFloat(getComputedStyle(document.documentElement).fontSize),
            }),
        );
        observer.observe(parent, { box: "border-box" });
        return () => observer.disconnect();
    }, []);

    let dots = null;
    // a hidden parent measures 0×0, which would make negative sizes
    if (box && box.w > 0 && box.h > 0) {
        const gap = out * box.rem;
        const w = box.w + 2 * gap;
        const h = box.h + 2 * gap;
        const r = Math.max(0, Math.min(box.radius + gap, w / 2, h / 2));
        const length = 2 * (w + h) - (8 - 2 * Math.PI) * r;
        // an even count, so two sets taking turns meet without a doubled bulb
        const count = 2 * Math.round(length / (every * box.rem) / 2);
        const rect = { x: gap * -1, y: gap * -1, width: w, height: h, rx: r, ry: r, pathLength: count };
        dots = chase ? (
            <rect {...rect} className="lights-chase" strokeDasharray="0 1" />
        ) : (
            <>
                <rect {...rect} className="lights-blink" strokeDasharray="0 2" />
                <rect {...rect} className="lights-blink lights-late" strokeDasharray="0 2" strokeDashoffset={1} />
            </>
        );
    }
    return (
        <svg ref={ref} className={`lights ${className}`} style={box && { top: -box.border, left: -box.border }} aria-hidden="true">
            {dots}
        </svg>
    );
}
