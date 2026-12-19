import * as L from "../model/model";
import { update } from "./operator";
import type { OperatorState } from "./types";

export function mark(name: keyof OperatorState["evidence"], ok: boolean) {
  update((draft) => {
    draft.evidence[name] = L.applyEvidence(draft.evidence[name], { ok: ok }, Date.now());
  });
  return ok;
}
