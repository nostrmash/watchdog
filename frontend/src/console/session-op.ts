import { currentGeneration, currentSession, currentState } from "./operator";

export type SessionOp = {
  session: string;
  generation: number;
  token: string;
};

/* Capture the session that started an operation. Later retries and
   callbacks must use this token and identity, never whatever session
   happens to be current when a delayed answer arrives. */
export function captureSessionOp(): SessionOp {
  return {
    session: currentSession(),
    generation: currentGeneration(),
    token: currentState().token,
  };
}

export function sessionOpCurrent(op: SessionOp): boolean {
  return (
    op.session === currentSession() &&
    op.generation === currentGeneration() &&
    op.token === currentState().token
  );
}
