import { errorMessage } from "../api";
import { Message } from "../ui/Message";

export function ErrorNote({ error, overrides }: { error: unknown; overrides?: Record<number, string> }) {
    return (
        <Message tone="error" role="alert">
            {errorMessage(error, overrides)}
        </Message>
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
