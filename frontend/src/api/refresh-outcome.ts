/** How a failed /auth/refresh should be handled.
 *  "denied":  the backend refused the session -> go to /login.
 *  "blocked": something in front of the backend (Cloudflare WAF challenge/block,
 *             rate limit, outage) answered instead. The session may be fine, so
 *             reload: a full navigation lets the browser clear a challenge. */
export type RefreshOutcome = "ok" | "denied" | "blocked";

export function refreshOutcome(res: Pick<Response, "ok" | "status" | "headers">): RefreshOutcome {
  if (res.ok) return "ok";
  if (res.headers.has("cf-mitigated") || res.status === 429 || res.status >= 500) return "blocked";
  // The backend's own 403s (CSRF, IP ban) are JSON; a WAF block page is HTML.
  if (res.status === 403 && !(res.headers.get("content-type") ?? "").includes("json")) return "blocked";
  return "denied";
}

const RELOAD_KEY = "styx_waf_reload_at";

/** Reload at most once per minute so a WAF that keeps blocking can't loop the
 *  page forever; past that, the caller falls back to /login. */
export function reloadOnce(now = Date.now(), store: Storage = sessionStorage): boolean {
  const last = Number(store.getItem(RELOAD_KEY) ?? 0);
  if (now - last < 60_000) return false;
  store.setItem(RELOAD_KEY, String(now));
  return true;
}
