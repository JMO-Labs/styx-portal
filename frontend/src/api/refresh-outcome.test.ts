import { describe, it, expect } from "vitest";
import { refreshOutcome, reloadOnce } from "./refresh-outcome.ts";

const res = (status: number, headers: Record<string, string> = {}) =>
  ({ ok: status < 300, status, headers: new Headers(headers) });

describe("refreshOutcome", () => {
  it("a WAF challenge on /auth/refresh is not a logout", () => {
    expect(refreshOutcome(res(403, { "cf-mitigated": "challenge", "content-type": "text/html" }))).toBe("blocked");
    expect(refreshOutcome(res(403, { "content-type": "text/html" }))).toBe("blocked");
    expect(refreshOutcome(res(429))).toBe("blocked");
    expect(refreshOutcome(res(502))).toBe("blocked");
  });
  it("backend refusals still log out", () => {
    expect(refreshOutcome(res(401, { "content-type": "application/json" }))).toBe("denied");
    expect(refreshOutcome(res(403, { "content-type": "application/json" }))).toBe("denied");
    expect(refreshOutcome(res(200))).toBe("ok");
  });
});

describe("reloadOnce", () => {
  it("allows one reload per minute", () => {
    const m = new Map<string, string>();
    const store = { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v) } as Storage;
    expect(reloadOnce(100_000, store)).toBe(true);
    expect(reloadOnce(130_000, store)).toBe(false);
    expect(reloadOnce(161_000, store)).toBe(true);
  });
});
