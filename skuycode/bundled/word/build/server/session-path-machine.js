const STREAMING_WATCHDOG_MS = 600_000;
export class SessionPathMachine {
    _currentPath = "idle";
    _streamingWatchdog = null;
    _logger = null;
    setLogger(logger) {
        this._logger = logger;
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
        return this._currentPath === "streaming";
    }
    get currentPath() {
        return this._currentPath;
    }
    acquireStreamLock(toolName) {
        if (this._currentPath === "editing") {
            this._log("warn", `Stream lock denied for ${toolName} — currently in edit mode`);
            return "[EDIT_MODE] Currently in document editing mode.\n>> Recovery: Close the current document with word_close() first, then use word_stream_start to create a new document.";
        }
        if (this._currentPath === "streaming") {
            this._log("warn", `Stream lock denied for ${toolName} — already streaming`);
            return `[STREAMING] Currently in a stream session.\n>> Recovery: End the stream session with word_stream_end first, then use ${toolName}.`;
        }
        this._currentPath = "streaming";
        this._startWatchdog();
        this._log("info", `Stream lock acquired by ${toolName} → streaming`);
        return null;
    }
    releaseStreamLock() {
        this._currentPath = "idle";
        this._stopWatchdog();
        this._log("info", "Stream lock released → idle");
    }
    enterEditMode() {
        if (this._currentPath === "idle") {
            this._currentPath = "editing";
            this._log("info", "Edit mode entered → editing");
        }
    }
    exitEditMode() {
        if (this._currentPath === "editing") {
            this._currentPath = "idle";
            this._log("info", "Edit mode exited → idle");
        }
    }
    refreshWatchdog() {
        if (this._currentPath === "streaming") {
            this._startWatchdog();
            this._log("debug", "Streaming watchdog refreshed");
        }
    }
    _startWatchdog() {
        this._stopWatchdog();
        this._streamingWatchdog = setTimeout(() => {
            this._currentPath = "idle";
            this._log("warn", "Streaming watchdog timed out → idle");
        }, STREAMING_WATCHDOG_MS);
        this._streamingWatchdog.unref?.();
    }
    _stopWatchdog() {
        if (this._streamingWatchdog !== null) {
            clearTimeout(this._streamingWatchdog);
            this._streamingWatchdog = null;
        }
    }
}
//# sourceMappingURL=session-path-machine.js.map