import { exec } from "node:child_process";
export class ProcessMonitor {
    _alive = false;
    _lastCheck = 0;
    _intervalMs;
    _timer = null;
    _pendingCheck = false;
    _destroyed = false;
    _pid;
    _options;
    _onStatusChange = null;
    constructor(intervalMs = 30000, options) {
        this._intervalMs = intervalMs;
        this._options = options;
    }
    start() {
        if (this._timer || this._destroyed)
            return;
        this._alive = true;
        this._check();
        this._timer = setInterval(() => this._check(), this._intervalMs);
        this._timer.unref?.();
    }
    stop() {
        if (this._timer) {
            clearInterval(this._timer);
            this._timer = null;
        }
        this._alive = false;
    }
    destroy() {
        this.stop();
        this._destroyed = true;
    }
    isAlive() {
        return this._alive;
    }
    lastCheckTime() {
        return this._lastCheck;
    }
    getPid() {
        return this._pid;
    }
    onAliveChange(cb) {
        this._onStatusChange = cb;
    }
    async waitForExit(timeoutMs = 30000) {
        const deadline = Date.now() + timeoutMs;
        while (Date.now() < deadline) {
            if (!this._alive)
                return true;
            await new Promise(r => setTimeout(r, 200));
        }
        return !this._alive;
    }
    /** After a recovery-initiated restart, optimistically mark the process as alive.
     *  The next periodic tasklist poll will confirm or correct this state. */
    markAlive() {
        this._alive = true;
    }
    _check() {
        if (this._pendingCheck || this._destroyed)
            return;
        this._pendingCheck = true;
        if (this._options?.checkFn) {
            this._options.checkFn((err, found) => {
                this._pendingCheck = false;
                this._lastCheck = Date.now();
                if (err)
                    return;
                this._alive = found;
                if (!found)
                    this._pid = undefined;
                if (this._onStatusChange)
                    this._onStatusChange(found);
            });
            return;
        }
        exec('tasklist /FO CSV /NH', { timeout: 5000, encoding: "utf-8" }, (err, stdout) => {
            this._pendingCheck = false;
            this._lastCheck = Date.now();
            const found = !err && stdout.toUpperCase().includes("WINWORD.EXE");
            this._alive = found;
            if (found) {
                const lines = stdout.split('\n');
                for (const line of lines) {
                    const m = line.match(/"WINWORD\.EXE","(\d+)"/i);
                    if (m) {
                        this._pid = m[1];
                        break;
                    }
                }
            }
            else {
                this._pid = undefined;
            }
        });
    }
}
//# sourceMappingURL=process-monitor.js.map