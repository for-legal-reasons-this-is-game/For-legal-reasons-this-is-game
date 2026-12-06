export function LoginCall({ what }: { what: string }) {
    return (
        <div className="panel" style={{ maxWidth: 560 }}>
            <h2>Log in to see {what}</h2>
            <p className="dim" style={{ margin: "0.6rem 0 1.25rem" }}>
                It takes a few seconds. The tables are already running.
            </p>
            <a
                className="btn btn-gold bulbs"
                href="/api/v1/auth/login"
                style={{ textDecoration: "none", display: "inline-block", margin: "10px" }}>
                Log in
            </a>
        </div>
    );
}
