// Casino chips, drawn. One chip seen from above, or a stack seen from the side.

export function ChipFace({ label, className = "" }: { label?: string; className?: string }) {
    return (
        <svg className={`chipface ${className}`} viewBox="0 0 40 40" aria-hidden="true">
            <circle cx="20" cy="20" r="19" className="chip-body" />
            <circle cx="20" cy="20" r="16.5" fill="none" className="chip-edge" strokeWidth="5" strokeDasharray="6.5 6.46" />
            <circle cx="20" cy="20" r="12" className="chip-core" />
            <text x="20" y="20" textAnchor="middle" dominantBaseline="central">
                {label ?? "$"}
            </text>
        </svg>
    );
}

const MAX = 14;

// `share` is 0..1. Anything above zero shows at least one chip.
export function ChipStack({ share, tone }: { share: number; tone: "cash" | "risk" }) {
    const count = share > 0 ? Math.max(1, Math.round(share * MAX)) : 0;
    return (
        <svg className={`stack-svg ${tone}`} viewBox={`0 0 60 ${MAX * 7 + 20}`} aria-hidden="true">
            {count === 0 && <ellipse className="stack-empty" cx="30" cy={MAX * 7 + 10} rx="27" ry="8" />}
            {Array.from({ length: count }, (_, i) => {
                const y = MAX * 7 + 10 - i * 7;
                return (
                    <g key={i} style={{ animationDelay: `${i * 35}ms` }}>
                        <path className="stack-side" d={`M3 ${y - 7}v7a27 8 0 0 0 54 0v-7z`} />
                        <path className="stack-notch" d={`M12 ${y - 1}v6M30 ${y + 1}v6M48 ${y - 1}v6`} />
                        <ellipse className="stack-top" cx="30" cy={y - 7} rx="27" ry="8" />
                    </g>
                );
            })}
        </svg>
    );
}
