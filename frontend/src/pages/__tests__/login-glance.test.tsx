import { render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { describe, test, expect, vi } from "vitest";

vi.mock("@/api/client", () => ({ api: { oauthProviders: vi.fn().mockResolvedValue([]) }, withRetry: (fn: () => unknown) => fn() }));
vi.mock("@/hooks/use-auth", () => ({
  useAuth: () => ({ user: null, loading: false, setupRequired: false, refresh: vi.fn(), logout: vi.fn() }),
}));
vi.mock("sonner", () => ({ toast: vi.fn() }));

import { LoginPage } from "../LoginPage";

function setup() {
  render(<MemoryRouter><LoginPage /></MemoryRouter>);
}

describe("LoginPage layout", () => {
  test("no subtitle copy", () => {
    setup();
    expect(screen.queryByText(/Secure remote desktops/)).toBeNull();
  });
  test("logo sits inside the form panel", () => {
    setup();
    expect(screen.getByTestId("login-form-panel")).toContainElement(screen.getByTestId("login-logo"));
    expect(screen.getByTestId("login-logo")).toHaveTextContent("Styx");
  });
  test("Sign in is a full-width submit button", () => {
    setup();
    const b = screen.getByRole("button", { name: "Sign in" });
    expect(b).toHaveAttribute("type", "submit");
    expect(b.classList.contains("w-full")).toBe(true);
  });
});
