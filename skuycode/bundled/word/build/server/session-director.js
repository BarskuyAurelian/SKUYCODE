import { CircuitBreaker } from "../word/circuit-breaker.js";
import { SessionPathMachine } from "./session-path-machine.js";
import { isReadOnlyTool } from "./tools/shared.js";
const STREAM_BLOCKED_TOOLS = new Set([
    "word_document", "word_open", "word_quit",
]);
const EDIT_BLOCKED_TOOLS = new Set([
    "word_stream_start",
]);
const WATCHDOG_INTERVAL = 5000;
const HUNG_THRESHOLD = 30000;
export class SessionDirector {
    _pathMachine;
    _session;
    _positionMap;
    _appManager;
    _logger = null;
    _circuitBreaker;
    _watchdogTimer = null;
    constructor(session, positionMap, appManager) {
        this._pathMachine = new SessionPathMachine();
        this._session = session;
        this._positionMap = positionMap;
        this._appManager = appManager;
        this._circuitBreaker = new CircuitBreaker();
    }
    setLogger(logger) {
        this._logger = logger;
        this._pathMachine.setLogger(logger);
    }
    _log(level, message) {
        if (level === "error")
            this._logger?.error(message);
        else if (level === "warn")
            this._logger?.warn(message);
        else if (level === "debug")
            this._logger?.debug(message);
        else
            this._logger?.info(message);
    }
    get isStreamingActive() {
        return this._pathMachine.isStreamingActive;
    }
    get currentPath() {
        return this._pathMachine.currentPath;
    }
    get session() {
        return this._session;
    }
    get circuitBreaker() {
        return this._circuitBreaker;
    }
    startWatchdog() {
        if (this._watchdogTimer)
            return;
        this._watchdogTimer = setInterval(() => this._watchdogTick(), WATCHDOG_INTERVAL);
        this._watchdogTimer.unref?.();
    }
    stopWatchdog() {
        if (this._watchdogTimer) {
            clearInterval(this._watchdogTimer);
            this._watchdogTimer = null;
        }
    }
    _watchdogTick() {
        const session = this._session;
        if (!session || !session.isAlive())
            return;
        if (session.isUnhealthy()) {
            this._log("warn", "Watchdog: session unhealthy, attempting recovery");
            session.recover().then(() => {
                this._circuitBreaker.forceReset();
                this._log("info", "Watchdog: session recovered successfully");
            }).catch((err) => {
                this._log("error", `Watchdog: recovery failed: ${err}`);
            });
            return;
        }
        const lastCallStart = session.getLastCallStart();
        if (lastCallStart > 0 && Date.now() - lastCallStart > HUNG_THRESHOLD) {
            this._log("warn", `Watchdog: COM call hung for >${HUNG_THRESHOLD}ms, killing Word`);
            session.recover().then(() => {
                this._circuitBreaker.forceReset();
                this._log("info", "Watchdog: Word recovered after hung call");
            }).catch((err) => {
                this._log("error", `Watchdog: recovery failed: ${err}`);
            });
        }
    }
    get positionMap() {
        return this._positionMap;
    }
    acquireStreamLock(toolName) {
        return this._pathMachine.acquireStreamLock(toolName);
    }
    releaseStreamLock() {
        this._pathMachine.releaseStreamLock();
    }
    enterEditMode() {
        this._pathMachine.enterEditMode();
    }
    exitEditMode() {
        this._pathMachine.exitEditMode();
    }
    refreshWatchdog() {
        this._pathMachine.refreshWatchdog();
    }
    async precheck(toolName, precondition) {
        if (this._pathMachine.currentPath === "streaming" && STREAM_BLOCKED_TOOLS.has(toolName)) {
            return {
                ok: false,
                error: `[STREAMING] Currently in a stream session.\n>> Recovery: End the stream session with word_stream_end first, then use ${toolName}.`,
            };
        }
        if (this._pathMachine.currentPath === "editing" && EDIT_BLOCKED_TOOLS.has(toolName)) {
            return {
                ok: false,
                error: "[EDIT_MODE] Currently in document editing mode.\n>> Recovery: Close the current document with word_close() first, then use word_stream_start to create a new document.",
            };
        }
        const session = this._session;
        if (session) {
            if (session.isBusy() && session.isAlive() && !session.isUnhealthy()) {
                this._log("info", "Clearing stale busy flag");
                session.setBusy(false);
            }
            if (session.isUnhealthy() || !session.isAlive()) {
                try {
                    await session.recover();
                    this._circuitBreaker.forceReset();
                }
                catch (e) {
                    this._logger?.warn({ err: e }, "precheck recovery failed");
                }
            }
        }
        try {
            this._circuitBreaker.check();
        }
        catch (err) {
            if (session?.isAlive() && !session.isUnhealthy()) {
                this._circuitBreaker.forceReset();
            }
            else {
                const breakerErr = err;
                return { ok: false, error: breakerErr.message };
            }
        }
        const preErr = this._checkPreconditions(precondition);
        if (preErr)
            return { ok: false, error: preErr };
        return { ok: true };
    }
    _checkPreconditions(precondition) {
        const session = this._session;
        if (!session)
            return null;
        let p;
        if (Array.isArray(precondition)) {
            if (precondition.length === 0)
                return null;
            p = precondition[0];
        }
        else {
            p = precondition ?? "DOC";
        }
        if (p === "DOC" && !session.activeDoc) {
            try {
                if (session.tryAdoptActiveDoc()) {
                    const doc = session.activeDoc;
                    const fullName = session.activeDocPath;
                    if (doc && fullName) {
                        try {
                            this._appManager?.adoptDocument(fullName, doc);
                        }
                        catch {
                            this._logger?.warn("adoptDocument failed during precheck");
                        }
                    }
                }
            }
            catch {
                this._logger?.warn("activeDoc resolution failed during precheck");
            }
            if (!session.activeDoc) {
                return "[NO_DOCUMENT] No document is currently open.\n>> Recovery: Use word_stream_start({title:'...'}) to create a new document, or word_document({path:'...'}) to open an existing one.";
            }
        }
        if (p === "NO_DOC" && session.activeDoc) {
            return "[DOC_ACTIVE] A document is currently open.\n>> Recovery: Close the current document with word_close() first, then create a new document.";
        }
        return null;
    }
    buildToolMeta() {
        try {
            const session = this._session;
            if (!session)
                return null;
            // struct
            let struct;
            const pm = this._positionMap;
            if (pm) {
                struct = {
                    v: pm.docVersion,
                    p: pm.cachedParaCount,
                    h: pm.cachedHeadingCount,
                    t: pm.cachedTableCount,
                };
            }
            // doc
            let doc;
            if (!session.activeDoc) {
                doc = { name: null, state: "none" };
            }
            else {
                const path = session.activeDocPath;
                doc = path
                    ? { name: path.split(/[\\/]/).pop() ?? "?", state: "named" }
                    : { name: null, state: "untitled" };
            }
            if (!doc)
                return null;
            const result = { struct, doc };
            return result;
        }
        catch {
            return null;
        }
    }
    markHealthy() {
        this._session?.markHealthy();
    }
    markDirtyIfNeeded(toolName) {
        if (!isReadOnlyTool(toolName))
            this._positionMap?.markDirty();
    }
    schedulePositionRefresh() {
        this._positionMap?.scheduleRefresh();
    }
    async recoverSession() {
        await this._session?.recover();
        this._circuitBreaker.forceReset();
    }
}
//# sourceMappingURL=session-director.js.map