import { Button } from "../ui/Button";
import { Panel } from "../ui/Panel";

export function LoginCall({ what }: { what: string }) {
    return (
        <Panel className="max-w-[560px]">
            <h2>Log in to see {what}</h2>
            <p className="dim mt-[0.6rem] mb-[1.25rem]">
                It takes a few seconds. The tables are already running.
            </p>
            <Button className="m-[10px] inline-block no-underline"
                variant="go" lights
                href="/api/v1/auth/login">
                Log in
            </Button>
        </Panel>
    );
}
