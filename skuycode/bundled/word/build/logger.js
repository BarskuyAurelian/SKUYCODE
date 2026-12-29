import pino from "pino";
import { AsyncLocalStorage } from "node:async_hooks";
import { randomUUID } from "node:crypto";
const als = new AsyncLocalStorage();
export function generateTraceId() {
    return randomUUID();
}
export function getTraceId() {
    return als.getStore()?.traceId;
}
export function getLogBuffer() {
    return als.getStore()?.logs ?? [];
}
export function runWithTraceId(traceId, fn) {
    return als.run({ traceId, logs: [] }, fn);
}
export function createRootLogger() {
    // stdout is the MCP JSON-RPC channel; every diagnostic must go to stderr.
    const raw = pino({
        name: "word-mcp",
        level: process.env.LOG_LEVEL ?? "info",
    }, pino.destination(2));
    return alsAware(raw);
}
export function createModuleLogger(root, module) {
    return root.child({ module });
}
function alsAware(raw) {
    return {
        fatal: (...args) => { send(raw, "fatal", args); },
        error: (...args) => { send(raw, "error", args); },
        warn: (...args) => { send(raw, "warn", args); },
        info: (...args) => { send(raw, "info", args); },
        debug: (...args) => { send(raw, "debug", args); },
        trace: (...args) => { send(raw, "trace", args); },
        child: (bindings) => alsAware(raw.child(bindings)),
    };
}
const sessionLogRing = [];
const MAX_SESSION_LOGS = 500;
function send(raw, level, args) {
    const msg = String(args.map(a => typeof a === "object" ? JSON.stringify(a) : a).join(" "));
    const entry = { level, msg, time: Date.now() };
    sessionLogRing.push(entry);
    if (sessionLogRing.length > MAX_SESSION_LOGS)
        sessionLogRing.shift();
    const store = als.getStore();
    if (store) {
        store.logs.push(entry);
        if (store.logs.length > 200)
            store.logs.splice(0, store.logs.length - 200);
        if (args.length > 0 && typeof args[0] === "object" && args[0] !== null) {
            args[0] = { ...args[0], traceId: store.traceId };
        }
        else {
            args.unshift({ traceId: store.traceId });
        }
    }
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    ;
    raw[level](...args);
}
export function getSessionLogs(count = 50, level) {
    const logs = count >= sessionLogRing.length ? sessionLogRing : sessionLogRing.slice(-count);
    return level ? logs.filter(l => l.level === level) : logs;
}
//# sourceMappingURL=logger.js.map