import { Waves } from "lucide-react";

/** Shared chrome for auth pages: top-left mark, centred column, footer. */
export function AuthShell({ children }: { children: React.ReactNode }) {
  return (
    <section data-testid="login-form-panel" className="relative flex min-h-dvh flex-col bg-background text-foreground">
      <div data-testid="login-logo" className="absolute left-8 top-8 flex items-center gap-2 text-base font-semibold tracking-tight">
        <Waves className="h-5 w-5 text-primary" aria-hidden />Styx
      </div>
      <div className="flex flex-1 items-center justify-center px-6 py-24">
        <div className="w-full max-w-[360px] space-y-6">{children}</div>
      </div>
      <p className="readout absolute bottom-8 left-8">Self-hosted · Styx Portal</p>
    </section>
  );
}
