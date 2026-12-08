import type { HTMLAttributes } from "react";
import { cx } from "./cx";

// A small pill for a status or a change. tone "up" is green, "down" red, anything else neutral.
export function Chip({ tone, className, ...rest }: HTMLAttributes<HTMLSpanElement> & { tone?: string }) {
    return <span className={cx("chip", tone, className)} {...rest} />;
}
