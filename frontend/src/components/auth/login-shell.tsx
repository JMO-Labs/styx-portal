import { useEffect, useRef } from "react";
import { Waves } from "lucide-react";
import { mountLoginSea } from "@/lib/login-sea";

/** Login chrome: the animated sea fills the page, a centred card floats on it with the mark on top. */
export function LoginShell({ children }: { children: React.ReactNode }) {
  const cv = useRef<HTMLCanvasElement>(null);
  useEffect(() => (cv.current ? mountLoginSea(cv.current) : undefined), []);
  return (
    <section data-testid="login-form-panel" className="relative isolate grid min-h-dvh place-items-center overflow-hidden bg-background px-4 py-10 text-foreground">
      <canvas ref={cv} aria-hidden className="pointer-events-none absolute inset-0 -z-10 size-full" />
      <div className="login-card w-full max-w-[420px] rounded-xl border border-border bg-card p-6 text-center sm:p-9">
        <div data-testid="login-logo" className="mb-7 flex items-center justify-center gap-2.5 text-lg font-semibold tracking-tight">
          <Waves className="size-6 text-primary" aria-hidden />Styx
        </div>
        <div className="space-y-6 [&_form]:text-left">{children}</div>
      </div>
    </section>
  );
}
