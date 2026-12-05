import { expect, test } from "vitest";
import { idleOf, toSeconds } from "../container-rows";
import type { Instance } from "@/lib/types";

test("toSeconds parses s/m/h and rejects junk", () => {
  expect([toSeconds("90s"), toSeconds("30m"), toSeconds("1h"), toSeconds("soon"), toSeconds(null)]).toEqual([90, 1800, 3600, null, null]);
});

test("idleOf: fraction toward the idle stop; null when it never stops or isn't running", () => {
  const now = Date.parse("2026-12-05T12:00:00Z");
  const base = { status: "running", last_activity: "2026-12-05T11:33:00Z",
    session_config: { idle_timeout: "30m", never_timeout: false } } as unknown as Instance;
  expect(idleOf(base, now)).toEqual({ idle: 1620, limit: 1800, frac: 0.9 });
  expect(idleOf({ ...base, session_config: { ...base.session_config!, never_timeout: true } }, now)).toBeNull();
  expect(idleOf({ ...base, status: "stopped" }, now)).toBeNull();
});
