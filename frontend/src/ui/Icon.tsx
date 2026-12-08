import { cx } from "./cx";

// The drawn icons. Each is one stroke on its own grid; size and colour come from CSS.
const ICONS = {
    close: { viewBox: "0 0 16 16", d: "M3 3l10 10M13 3L3 13" },
    "chevron-right": { viewBox: "0 0 10 10", d: "M3.5 1.5 7 5 3.5 8.5" },
    "chevron-down": { viewBox: "0 0 10 10", d: "M1.5 3.5 5 7l3.5-3.5" },
};

export function Icon({ name, className }: { name: keyof typeof ICONS; className?: string }) {
    const { viewBox, d } = ICONS[name];
    return (
        <svg className={cx(className) || undefined} viewBox={viewBox} aria-hidden="true">
            <path d={d} />
        </svg>
    );
}
