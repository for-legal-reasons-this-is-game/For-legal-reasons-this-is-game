import type { AnchorHTMLAttributes, ButtonHTMLAttributes } from "react";
import { cx } from "./cx";
import { Lights } from "./Lights";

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
export function Button({ variant = "plain", lights, size, className, children, ...rest }: Props) {
    const classes = cx("btn", variant !== "plain" && `btn-${variant}`, size && `btn-${size}`, lights && "bulbs", className);
    const inside = (
        <>
            {children}
            {/* a button that can't be pressed doesn't advertise itself */}
            {lights && !("disabled" in rest && rest.disabled) && <Lights out={0.45} every={0.8} />}
        </>
    );
    return rest.href !== undefined ? (
        <a className={classes} {...rest}>
            {inside}
        </a>
    ) : (
        <button className={classes} {...rest}>
            {inside}
        </button>
    );
}
