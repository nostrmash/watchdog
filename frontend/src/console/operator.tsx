import {
  createContext,
  useContext,
  useEffect,
  useLayoutEffect,
  useState,
  type ReactNode,
} from "react";
import { cloneOperatorState, freshOperatorState } from "./operator-state";
import type { OperatorState } from "./types";

type OperatorApi = {
  state: OperatorState;
  update: (recipe: (draft: OperatorState) => void) => void;
};

const OperatorContext = createContext<OperatorApi | null>(null);

let snapshot: OperatorState = freshOperatorState();
let commit: ((next: OperatorState) => void) | null = null;
let sessionId = "anonymous";
let sessionSerial = 0;
let refreshGeneration = 0;
let rendering = false;
const proxyPaths = new WeakMap<object, PropertyKey[]>();

export let pendingFocus: {
  key?: string;
  selection: [number, number] | null;
  moveHeading?: boolean;
  back?: string;
} | null = null;

export function currentSession() {
  return sessionId;
}

export function currentGeneration() {
  return refreshGeneration;
}

export function beginSession() {
  sessionSerial += 1;
  sessionId = "s" + sessionSerial;
  refreshGeneration += 1;
}

export function endSession() {
  sessionId = "anonymous";
  refreshGeneration += 1;
}

function captureFocus() {
  if (typeof document === "undefined") return;
  const active = document.activeElement;
  const root = document.getElementById("app");
  const field =
    active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement ? active : null;
  pendingFocus = {
    key:
      active instanceof HTMLElement && root && root.contains(active)
        ? active.dataset.key
        : undefined,
    selection:
      field && typeof field.selectionStart === "number"
        ? [field.selectionStart, field.selectionEnd ?? field.selectionStart]
        : null,
  };
}

export function update(recipe: (draft: OperatorState) => void) {
  captureFocus();
  const draft = cloneOperatorState(snapshot);
  recipe(draft);
  pendingFocus = pendingFocus && {
    ...pendingFocus,
    moveHeading: draft.focusHeading && !draft.confirm,
    back: draft.focusReturn,
  };
  draft.focusHeading = false;
  draft.focusReturn = "";
  snapshot = draft;
  commit?.(draft);
}

export function publish() {
  /* A later paint must not recapture focus and drop a restore that a write
     already scheduled. Resize and other non-state redraws use this path. */
  commit?.(snapshot);
}

function readPath(path: PropertyKey[]) {
  let current: unknown = snapshot;
  for (const key of path) {
    if (!current || typeof current !== "object") return undefined;
    current = (current as Record<PropertyKey, unknown>)[key];
  }
  return current;
}

function writePath(path: PropertyKey[], value: unknown) {
  if (rendering) {
    throw new Error("Operator state cannot be written while the console is rendering");
  }
  update((draft) => {
    let current: Record<PropertyKey, unknown> = draft as unknown as Record<PropertyKey, unknown>;
    for (let index = 0; index < path.length - 1; index += 1) {
      const key = path[index] as PropertyKey;
      const next = current[key];
      if (!next || typeof next !== "object") return;
      current = next as Record<PropertyKey, unknown>;
    }
    current[path[path.length - 1] as PropertyKey] = unwrap(value);
  });
}

function clonePlain(value: unknown): unknown {
  if (!value || typeof value !== "object") return value;
  if (Array.isArray(value)) return value.map(clonePlain);
  const copy: Record<string, unknown> = {};
  for (const [key, item] of Object.entries(value as Record<string, unknown>)) {
    copy[key] = clonePlain(item);
  }
  return copy;
}

function unwrap(value: unknown): unknown {
  if (!value || typeof value !== "object") return value;
  const path = proxyPaths.get(value);
  if (path) return clonePlain(readPath(path));
  if (Array.isArray(value)) return value.map(unwrap);
  const copy: Record<string, unknown> = {};
  for (const [key, item] of Object.entries(value as Record<string, unknown>)) {
    copy[key] = unwrap(item);
  }
  return copy;
}

function deletePath(path: PropertyKey[]) {
  if (rendering) {
    throw new Error("Operator state cannot be written while the console is rendering");
  }
  update((draft) => {
    let current: Record<PropertyKey, unknown> = draft as unknown as Record<PropertyKey, unknown>;
    for (let index = 0; index < path.length - 1; index += 1) {
      const key = path[index] as PropertyKey;
      const next = current[key];
      if (!next || typeof next !== "object") return;
      current = next as Record<PropertyKey, unknown>;
    }
    delete current[path[path.length - 1] as PropertyKey];
  });
}

function live(path: PropertyKey[]): unknown {
  const proxy = new Proxy(
    {},
    {
      get(_, key) {
        if (key === Symbol.toStringTag) return "OperatorState";
        const value = readPath(path.concat(key));
        if (value && typeof value === "object" && !Array.isArray(value)) {
          return live(path.concat(key));
        }
        return value;
      },
      set(_, key, value) {
        writePath(path.concat(key), value);
        return true;
      },
      deleteProperty(_, key) {
        deletePath(path.concat(key));
        return true;
      },
      has(_, key) {
        const value = readPath(path);
        return Boolean(value && typeof value === "object" && key in (value as object));
      },
      ownKeys() {
        const value = readPath(path);
        return value && typeof value === "object" ? Reflect.ownKeys(value as object) : [];
      },
      getOwnPropertyDescriptor(_, key) {
        const value = readPath(path);
        if (!value || typeof value !== "object") return undefined;
        const descriptor = Object.getOwnPropertyDescriptor(value as object, key);
        return descriptor ? { ...descriptor, configurable: true } : undefined;
      },
    },
  );
  proxyPaths.set(proxy, path);
  return proxy;
}

export const state: OperatorState = live([]) as OperatorState;

export function restoreFocus() {
  const root = document.getElementById("app");
  if (!root || !pendingFocus) return;
  const { key, selection, moveHeading, back } = pendingFocus;
  pendingFocus = null;
  if (!snapshot.token) {
    const input = root.querySelector("input");
    if (input && document.activeElement !== input) input.focus();
  }
  const dialog = document.getElementById("confirm-dialog");
  if (snapshot.confirm && dialog instanceof HTMLDialogElement && !dialog.open) {
    dialog.showModal();
    const accept = dialog.querySelector('[data-key="confirm-accept"]');
    if (accept instanceof HTMLElement) accept.focus();
    return;
  }
  if (back) {
    const node = root.querySelector('[data-key="' + back + '"]');
    if (node instanceof HTMLElement) node.focus();
    return;
  }
  if (moveHeading) {
    const heading = root.querySelector("#section-heading") || root.querySelector("h2");
    if (heading instanceof HTMLElement) heading.focus({ preventScroll: true });
    return;
  }
  if (!key) return;
  for (const node of root.querySelectorAll("[data-key]")) {
    if (!(node instanceof HTMLElement) || node.dataset.key !== key) continue;
    if (document.activeElement !== node) node.focus({ preventScroll: true });
    if (selection && (node instanceof HTMLInputElement || node instanceof HTMLTextAreaElement)) {
      try {
        node.setSelectionRange(selection[0], selection[1]);
      } catch {
        /* The control has no text selection. */
      }
    }
    break;
  }
}

export function useOperator() {
  const value = useContext(OperatorContext);
  if (!value) throw new Error("OperatorProvider is missing");
  return value;
}

export function OperatorProvider({
  children,
  start,
}: {
  children: ReactNode;
  start: () => () => void;
}) {
  const [current, setCurrent] = useState(snapshot);
  snapshot = current;
  commit = setCurrent;
  rendering = true;
  useLayoutEffect(() => {
    rendering = false;
    restoreFocus();
  });
  useEffect(() => start(), [start]);
  return (
    <OperatorContext.Provider value={{ state: current, update }}>
      {children}
    </OperatorContext.Provider>
  );
}
