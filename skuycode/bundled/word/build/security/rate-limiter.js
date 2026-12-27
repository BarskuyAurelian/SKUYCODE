import { WordMcpError } from "./errors.js";
function envNum(key, fallback) {
    const val = process.env[key];
    return val ? parseInt(val, 10) : fallback;
}
const DEFAULT_CONFIG = {
    windowMs: envNum("RATE_LIMIT_WINDOW_MS", 5000),
    maxCalls: envNum("RATE_LIMIT_MAX_CALLS", 30),
};
const CLEANUP_INTERVAL_MS = 60_000;
export class RateLimiter {
    windowMs;
    maxCalls;
    calls = new Map();
    _cleanupTimer = null;
    constructor(config) {
        this.windowMs = config?.windowMs ?? DEFAULT_CONFIG.windowMs;
        this.maxCalls = config?.maxCalls ?? DEFAULT_CONFIG.maxCalls;
        this._cleanupTimer = setInterval(() => this._cleanup(), CLEANUP_INTERVAL_MS);
        this._cleanupTimer.unref();
    }
    _cleanup() {
        const now = Date.now();
        for (const [key, timestamps] of this.calls) {
            if (timestamps.every(t => t + this.windowMs <= now)) {
                this.calls.delete(key);
            }
        }
    }
    check(key) {
        const now = Date.now();
        const timestamps = this.calls.get(key) || [];
        const windowStart = now - this.windowMs;
        const recent = timestamps.filter((t) => t > windowStart);
        if (recent.length >= this.maxCalls) {
            throw new WordMcpError(`Rate limit exceeded for "${key}": ${this.maxCalls} calls per ${this.windowMs / 1000}s`, "RATE_LIMIT", true, "Wait a moment before making more requests. Consider batching operations into fewer calls.");
        }
        recent.push(now);
        this.calls.set(key, recent);
    }
}
//# sourceMappingURL=rate-limiter.js.map