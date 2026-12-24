import { render, screen, fireEvent } from "@testing-library/react";
import { describe, test, expect, vi } from "vitest";
import { WorkstationRow } from "../workstation-row";
import type { Workstation } from "@/api/client";

vi.mock("@/api/client", () => ({ api: { workstationThumbUrl: () => "" } }));

const ws = (o: Partial<Workstation> = {}) =>
  ({ id: "w1", name: "Game", status: "online", platform: "windows", agent_version: "0.1.11",
     agent_outdated: false, gpu_info: {}, os_info: {}, in_use: false, in_use_by: null,
     stream_settings: { privacy_mode: true }, ...o }) as Workstation;

const row = (w: Workstation, onHold = vi.fn()) => {
  render(<WorkstationRow ws={w} onManage={vi.fn()} onUpdate={vi.fn()} onManual={vi.fn()} onHold={onHold} />);
  return onHold;
};

describe("WorkstationRow resource use", () => {
  const os_info = { cpu_pct: 12.3, mem_used_pct: 63, gpu_pct: 0 };

  test("shows what a live agent reports, and nothing stale once it is offline", () => {
    row(ws({ os_info }));
    expect(screen.getByText("Processor").nextSibling?.textContent).toBe("12%");
    expect(screen.getByText("Memory").nextSibling?.textContent).toBe("63%");
    expect(screen.getByText("Graphics").nextSibling?.textContent).toBe("0%");
  });

  test("an offline workstation shows dashes", () => {
    row(ws({ os_info, status: "offline" }));
    expect(screen.getAllByText("—")).toHaveLength(3);
  });
});

describe("WorkstationRow local hold", () => {
  test("a privacy-mode Windows workstation can be released to local", () => {
    const onHold = row(ws());
    fireEvent.click(screen.getByRole("button", { name: "Release to local" }));
    expect(onHold).toHaveBeenCalledWith("release");
  });

  test("a held workstation says so and offers to allow remote", () => {
    const onHold = row(ws({ local_hold: "local" }));
    expect(screen.getByText("Held for local use")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Release to local" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Allow remote" }));
    expect(onHold).toHaveBeenCalledWith("resume");
  });

  test("linux and offline workstations offer neither", () => {
    row(ws({ platform: "linux" }));
    row(ws({ status: "offline" }));
    expect(screen.queryByRole("button", { name: "Release to local" })).toBeNull();
  });
});
