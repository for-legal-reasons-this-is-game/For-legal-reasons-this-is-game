import type { HTMLAttributes } from "react";
import { cx } from "./cx";

type Props = HTMLAttributes<HTMLElement> & { tone: "ok" | "error"; as?: "div" | "span" | "p" };

// What happened: it worked, or it didn't.
export function Message({ tone, as: Tag = "div", className, ...rest }: Props) {
    return <Tag className={cx("msg", `msg-${tone}`, className)} {...rest} />;
}
