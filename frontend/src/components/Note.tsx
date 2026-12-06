import { errorMessage } from "../api";

export function ErrorNote({ error, overrides }: { error: unknown; overrides?: Record<number, string> }) {
    return (
        <div className="msg msg-error" role="alert">
            {errorMessage(error, overrides)}
        </div>
    );
}

export function Empty({ title, children }: { title: string; children?: React.ReactNode }) {
    return (
        <div className="empty">
            <strong>{title}</strong>
            {children}
        </div>
    );
}
