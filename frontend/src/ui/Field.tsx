import type { ReactNode } from "react";

// A labelled form control. `suffix` prints a unit (EUR, BTC) inside the control's right edge.
export function Field({ label, suffix, children }: { label: ReactNode; suffix?: ReactNode; children: ReactNode }) {
    return (
        <label className="field">
            <span>{label}</span>
            {suffix === undefined ? (
                children
            ) : (
                <span className="input-wrap">
                    {children}
                    <span className="suffix">{suffix}</span>
                </span>
            )}
        </label>
    );
}
