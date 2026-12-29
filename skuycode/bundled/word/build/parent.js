import { spawn } from "node:child_process";
import { resolve, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { randomUUID } from "node:crypto";
import pino from "pino";

const __filename = fileURLToPath(import.meta.url);
const __dirname = dirname(__filename);
const CHILD_SCRIPT = resolve(__dirname, "child.js");
const RESTART_DELAY_MS = 500;
const SHUTDOWN_GRACE_MS = 3000;

// stdout is reserved for MCP JSON-RPC traffic. Every parent diagnostic goes to stderr.
const logger = pino({
    name: "word-mcp/parent",
    level: process.env.LOG_LEVEL ?? "info",
}, pino.destination(2));
class ParentBridge {
    // idle | running | restarting | shutting_down
    state = "idle";
    child = null;
    generation = 0;
    pendingInput = [];
    stdinPaused = false;
    restartTimer = null;
    shutdownTimer = null;
    exitCode = 0;

    start() {
        this.state = "idle";
        this.setupStdin();
        this.setupSignalHandlers();
        this.spawnChild();
    }

    setupStdin() {
        process.stdin.on("data", chunk => {
            if (this.state === "shutting_down")
                return;
            this.forward(chunk);
        });
        process.stdin.on("end", () => {
            this.beginShutdown("stdin end", 0);
        });
        process.stdin.on("close", () => {
            this.beginShutdown("stdin close", 0);
        });
        process.stdin.on("error", err => {
            logger.warn({ err: err?.message }, "Parent stdin error");
            this.beginShutdown("stdin error", 0);
        });
        process.stdin.resume();
    }

    forward(chunk) {
        const child = this.child;
        const childStdin = child?.stdin;
        if (this.state === "running" && childStdin && childStdin.writable && !childStdin.destroyed) {
            try {
                if (!childStdin.write(chunk) && !this.stdinPaused) {
                    this.stdinPaused = true;
                    process.stdin.pause();
                    childStdin.once("drain", () => {
                        this.stdinPaused = false;
                        if (this.state !== "shutting_down")
                            process.stdin.resume();
                    });
                }
                return;
            }
            catch { /* child is going away; queue below for the next generation */ }
        }
        this.pendingInput.push(chunk);
    }

    flushPending(childStdin) {
        if (!childStdin || !childStdin.writable || childStdin.destroyed)
            return;
        const queued = this.pendingInput;
        this.pendingInput = [];
        for (const chunk of queued) {
            try {
                if (!childStdin.write(chunk))
                    break;
            }
            catch {
                this.pendingInput.unshift(chunk);
                break;
            }
        }
        if (this.stdinPaused && this.state === "running") {
            this.stdinPaused = false;
            process.stdin.resume();
        }
    }

    spawnChild() {
        if (this.state === "shutting_down")
            return;
        if (this.child)
            return;
        this.state = "running";
        this.generation++;
        const generation = this.generation;
        const childTraceId = randomUUID();
        logger.info({ childTraceId, generation }, "Spawning Word MCP child");

        let child;
        try {
            child = spawn(process.execPath, [CHILD_SCRIPT], {
                stdio: ["pipe", "pipe", "pipe"],
                windowsHide: false,
                env: { ...process.env, CHILD_TRACE_ID: childTraceId },
            });
        }
        catch (err) {
            logger.error({ err: err?.message, generation }, "Could not spawn Word MCP child");
            this.scheduleRestart();
            return;
        }
        this.child = child;

        child.stdin.on("error", () => { /* child exited; close handler owns restart */ });
        child.stdout.on("data", chunk => {
            process.stdout.write(chunk);
        });
        child.stderr.on("data", chunk => {
            process.stderr.write(chunk);
        });
        // Forward input that arrived while the previous generation was coming up.
        this.flushPending(child.stdin);

        let gone = false;
        const handleGone = (code, signal, reason) => {
            if (gone)
                return;
            gone = true;
            if (this.child !== child)
                return;
            this.child = null;
            logger.info({ code, signal, generation, reason }, "Word MCP child exited");
            if (this.state === "shutting_down") {
                this.finishShutdown();
                return;
            }
            this.scheduleRestart();
        };
        child.once("error", err => {
            logger.error({ err: err?.message, generation }, "Word MCP child error");
            handleGone(null, null, "error");
        });
        child.once("close", (code, signal) => {
            handleGone(code, signal, "close");
        });
        logger.info({ pid: child.pid, generation }, "Word MCP child spawned");
    }

    scheduleRestart() {
        if (this.state === "shutting_down" || this.restartTimer)
            return;
        this.state = "restarting";
        logger.warn({ delayMs: RESTART_DELAY_MS }, "Restarting Word MCP child after exit");
        this.restartTimer = setTimeout(() => {
            this.restartTimer = null;
            if (this.state !== "restarting")
                return;
            this.state = "idle";
            this.spawnChild();
        }, RESTART_DELAY_MS);
    }

    setupSignalHandlers() {
        const onSignal = signal => this.beginShutdown(signal, 0);
        process.on("SIGINT", () => onSignal("SIGINT"));
        process.on("SIGTERM", () => onSignal("SIGTERM"));
        process.on("SIGHUP", () => onSignal("SIGHUP"));
        process.on("unhandledRejection", reason => {
            logger.error({ err: reason instanceof Error ? reason.message : String(reason) }, "Unhandled rejection");
        });
        process.on("exit", () => {
            const child = this.child;
            if (child && child.exitCode === null && child.signalCode === null) {
                try {
                    child.kill();
                }
                catch { /* best effort */ }
            }
        });
    }

    beginShutdown(reason, code = 0) {
        if (this.state === "shutting_down") {
            this.exitCode = this.exitCode || code;
            return;
        }
        this.state = "shutting_down";
        this.exitCode = code;
        if (this.restartTimer) {
            clearTimeout(this.restartTimer);
            this.restartTimer = null;
        }
        logger.info({ reason }, "Shutting down Word MCP parent");
        const child = this.child;
        if (!child || child.exitCode !== null || child.signalCode !== null) {
            this.finishShutdown();
            return;
        }
        // End the child's MCP input first so its cleanup can close Word cleanly. If it does
        // not exit promptly, terminate it; the parent never leaves an orphan child behind.
        try {
            child.stdin.end();
        }
        catch { /* ignore */ }
        this.shutdownTimer = setTimeout(() => {
            this.shutdownTimer = null;
            if (this.child === child) {
                logger.warn("Word MCP child did not exit in time; terminating");
                try {
                    child.kill();
                }
                catch { /* ignore */ }
                this.finishShutdown();
            }
        }, SHUTDOWN_GRACE_MS);
    }

    finishShutdown() {
        if (this.shutdownTimer) {
            clearTimeout(this.shutdownTimer);
            this.shutdownTimer = null;
        }
        process.exit(this.exitCode);
    }
}

const bridge = new ParentBridge();
try {
    bridge.start();
}
catch (err) {
    logger.error({ err: err?.message }, "Could not start Word MCP parent");
    process.exit(1);
}
//# sourceMappingURL=parent.js.map
