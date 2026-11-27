import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { PG_CONTAINER, request } from "./api.ts";
import { SEED_FILE, readSeed } from "./seed-file.ts";

// Runs once before the tests, once Playwright has started the test stack or found a backend
// already answering on port 8000. That backend could be the dev stack's, whose data the
// tests mustn't touch: only go on if it's the test stack, with its test data.
export default async function globalSetup() {
    let running = "";
    try {
        running = execFileSync(
            "docker",
            ["inspect", "--format", "{{.State.Running}}", PG_CONTAINER],
            { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] },
        ).trim();
    } catch {
        // no such container
    }
    if (running !== "true" || !existsSync(SEED_FILE)) {
        throw new Error(
            "The backend on port 8000 isn't the test stack. Stop it (for the dev stack: " +
                "docker compose down) and run the tests again; they start the test stack " +
                "themselves.",
        );
    }
    const { status } = await request("GET", `/users/${readSeed().users.alice.id}`);
    if (status !== 200) {
        throw new Error(
            "The backend on port 8000 doesn't have the test data. Stop it and run the " +
                "tests again.",
        );
    }
}
