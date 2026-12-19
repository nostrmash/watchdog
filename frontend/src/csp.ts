export type CspViolation = {
  directive: string;
  blocked: string;
  source: string;
  count: number;
};

const violations: CspViolation[] = [];

function sourceOf(event: SecurityPolicyViolationEvent): string {
  const blocked = String(event.blockedURI || "");
  if (blocked === "inline") {
    for (const script of document.scripts) {
      if (!script.src && script.textContent && script.textContent.indexOf("/cdn-cgi/") !== -1) {
        return "edge";
      }
    }
    const expected = document.querySelector('script[type="module"]') ? 2 : 3;
    return document.scripts.length > expected ? "injected" : "inline";
  }
  if (blocked === "eval" || blocked === "data") return blocked;
  if (/^[a-z-]+-extension:?/.test(blocked)) return "extension";
  if (blocked.indexOf(location.origin + "/cdn-cgi/") === 0) return "edge";
  if (blocked.indexOf(location.origin + "/") === 0) return "same-origin";
  return blocked ? "other-origin" : "unknown";
}

export function recordCspViolations(): void {
  document.addEventListener("securitypolicyviolation", (event) => {
    const blocked = String(event.blockedURI || "");
    const entry: CspViolation = {
      directive: event.violatedDirective || event.effectiveDirective || "unknown",
      blocked:
        blocked === "inline" || blocked === "eval" || blocked === "data" ? blocked : "blocked",
      source: sourceOf(event),
      count: 1,
    };
    const same = violations.find(
      (item) => item.directive === entry.directive && item.source === entry.source,
    );
    if (same) same.count += 1;
    else violations.push(entry);
    if (violations.length > 12) violations.shift();
  });
  (document as Document & { watchdogCsp?: CspViolation[] }).watchdogCsp = violations;
}

export function cspViolations(): CspViolation[] {
  return violations;
}
