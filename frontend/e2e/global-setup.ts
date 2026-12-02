import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { PG_CONTAINER, request } from "./api.ts";
import { SEED_FILE, readSeed } from "./seed-file.ts";

// How long the test data may take after the backend answers (the seed waits for the engine
// and the consumer)
const SEED_TIMEOUT_MS = 3 * 60_000;

function testStackRunning(): boolean {
    try {
        const running = execFileSync(
            "docker",
            ["inspect", "--format", "{{.State.Running}}", PG_CONTAINER],
            { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] },
        );
        return running.trim() === "true";
    } catch {
        // no such container
        return false;
    }
}

// Runs once before the tests, once Playwright has started the test stack or found a backend
// already answering on port 8000. That backend could be the dev stack's, whose data the
// tests mustn't touch: only go on if it's the test stack, with its test data.
//
// The backend answers before e2e/stack.sh has added the test data, so this waits for
// seed.json, which the seed writes last. (Playwright's webServer can't wait for both: given
// a URL and a line of output to wait for, it goes on at whichever comes first.)
export default async function globalSetup() {
    // the stack starts its containers before the backend, so they run by now
    if (!testStackRunning()) {
        throw new Error(
            "The backend on port 8000 isn't the test stack. Stop it (for the dev stack: " +
                "docker compose down) and run the tests again; they start the test stack " +
                "themselves.",
        );
    }
    const deadline = Date.now() + SEED_TIMEOUT_MS;
    while (!existsSync(SEED_FILE)) {
        if (Date.now() > deadline) {
            throw new Error(
                "The test stack didn't finish adding its test data in 3 minutes. Its output " +
                    "is above, and its logs are in e2e/.stack/.",
            );
        }
        await new Promise((resolve) => setTimeout(resolve, 500));
    }
    const { status } = await request("GET", `/users/${readSeed().users.alice.id}`);
    if (status !== 200) {
        throw new Error(
            "The backend on port 8000 doesn't have the test data. Stop it and run the " +
                "tests again.",
        );
    }
}
