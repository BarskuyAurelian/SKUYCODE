import { WordMcpError } from "../security/errors.js";
export class BreakerOpenError extends WordMcpError {
    constructor(retryAfterMs) {
        const seconds = Math.ceil(retryAfterMs / 1000);
        super(`Circuit breaker is OPEN — Word COM temporarily blocked after repeated failures`, "CIRCUIT_OPEN", true, `Automatic retry in ~${seconds}s. Use word_get_status to check current state, or wait for cooldown.`);
        this.name = "BreakerOpenError";
    }
}
export class CircuitBreaker {
    state = "CLOSED";
    failureCount = 0;
    openedAt = 0;
    threshold;
    cooldownMs;
    constructor(opts) {
        this.threshold = opts?.threshold ?? 3;
        this.cooldownMs = opts?.cooldownMs ?? 15000;
    }
    getState() {
        return this.state;
    }
    getFailureCount() {
        return this.failureCount;
    }
    isOpen() {
        if (this.state === "OPEN" && Date.now() - this.openedAt >= this.cooldownMs) {
            this.state = "HALF_OPEN";
        }
        return this.state === "OPEN";
    }
    check() {
        if (this.isOpen()) {
            const remaining = this.openedAt + this.cooldownMs - Date.now();
            throw new BreakerOpenError(Math.max(remaining, 0));
        }
    }
    onSuccess() {
        if (this.state === "HALF_OPEN") {
            this.state = "CLOSED";
        }
        this.failureCount = 0;
    }
    onFailure() {
        this.failureCount++;
        if (this.failureCount >= this.threshold && this.state !== "OPEN") {
            this.state = "OPEN";
            this.openedAt = Date.now();
        }
    }
    forceReset() {
        this.state = "CLOSED";
        this.failureCount = 0;
        this.openedAt = 0;
    }
}
//# sourceMappingURL=circuit-breaker.js.map