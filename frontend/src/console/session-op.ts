import { currentGeneration, currentSession, currentState } from "./operator";

export type SessionOp = {
  session: string;
  generation: number;
  token: string;
  signal: AbortSignal;
};

let sessionAbort: AbortController | null = null;

export function beginSessionAbort() {
  sessionAbort?.abort();
  sessionAbort = new AbortController();
}

export function abortSessionRequests() {
  sessionAbort?.abort();
  sessionAbort = null;
}

function sessionSignal(): AbortSignal {
  if (!sessionAbort) sessionAbort = new AbortController();
  return sessionAbort.signal;
}

/* Capture the session that started an operation. Later retries and
   callbacks must use this token, identity and abort signal, never
   whatever session happens to be current when a delayed answer arrives. */
export function captureSessionOp(): SessionOp {
  return {
    session: currentSession(),
    generation: currentGeneration(),
    token: currentState().token,
    signal: sessionSignal(),
  };
}

export function sessionOpCurrent(op: SessionOp): boolean {
  return (
    !op.signal.aborted &&
    op.session === currentSession() &&
    op.generation === currentGeneration() &&
    op.token === currentState().token
  );
}
