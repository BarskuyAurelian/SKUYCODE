export class ComError extends Error {
    recoverable;
    constructor(message, recoverable = false) {
        super(message);
        this.recoverable = recoverable;
        this.name = "ComError";
    }
}
export class TransientComError extends ComError {
    constructor(message) {
        super(message, true);
        this.name = "TransientComError";
    }
}
export class FatalComError extends ComError {
    constructor(message) {
        super(message, false);
        this.name = "FatalComError";
    }
}
//# sourceMappingURL=com-errors.js.map