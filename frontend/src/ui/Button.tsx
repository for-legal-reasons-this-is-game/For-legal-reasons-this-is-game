import type { AnchorHTMLAttributes, ButtonHTMLAttributes } from "react";
import { cx } from "./cx";

type Look = {
    /** plain: outlined. go: the main action. ghost: a quiet underlined link. */
    variant?: "plain" | "go" | "ghost";
    /** Chase lights around it. For the one big action on a screen. */
    lights?: boolean;
    size?: "xl";
};
type Props = Look &
    (({ href: string } & AnchorHTMLAttributes<HTMLAnchorElement>) | ({ href?: undefined } & ButtonHTMLAttributes<HTMLButtonElement>));

// A button, or a link that looks like one when it has an href.
export function Button({ variant = "plain", lights, size, className, ...rest }: Props) {
    const classes = cx("btn", variant !== "plain" && `btn-${variant}`, size && `btn-${size}`, lights && "bulbs", className);
    return rest.href !== undefined ? <a className={classes} {...rest} /> : <button className={classes} {...rest} />;
}
