import type { ComponentPropsWithoutRef, ElementType, HTMLAttributes } from "react";
import { cx } from "./cx";

type Props<T extends ElementType> = {
    as?: T;
    /** The black LED material instead of paper. Everything inside recolours to match. */
    board?: boolean;
} & ComponentPropsWithoutRef<T>;

// The framed surface everything sits on.
export function Panel<T extends ElementType = "div">({ as, board, className, ...rest }: Props<T>) {
    const Tag: ElementType = as ?? "div";
    return <Tag className={cx("panel", board && "board", className)} {...rest} />;
}

// Title row of a panel: the heading on the left, whatever else on the right.
export function PanelHead({ className, ...rest }: HTMLAttributes<HTMLDivElement>) {
    return <div className={cx("panel-head", className)} {...rest} />;
}
