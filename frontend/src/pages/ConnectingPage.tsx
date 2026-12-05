import { useEffect, useState } from "react";
import { Check } from "lucide-react";
import { Button } from "@/components/ui/button";

/** Decode the {url,label} payload from the hash. Resolve the target against our
 *  own origin and accept ONLY same-origin destinations — session URLs are always
 *  portal-origin (instance "/i/…", workstation "https://DOMAIN/w/…"). This blocks
 *  open-redirect/phishing via a crafted "/connecting#…" link, and normalising to
 *  a relative path also defuses "javascript:"/"//host" payloads (their resolved
 *  origin never matches). */
function parseHash(): { url: string | null; label: string } | null {
  try {
    const raw = decodeURIComponent(window.location.hash.slice(1));
    if (!raw) return null;
    const data = JSON.parse(raw) as { url?: unknown; label?: unknown };
    const label = typeof data.label === "string" ? data.label : "";
    if (data.url === undefined) return { url: null, label }; // pending: the opener sends the url later
    if (typeof data.url !== "string") return null;
    const resolved = new URL(data.url, window.location.origin);
    if (resolved.origin !== window.location.origin) return null;
    return { url: resolved.pathname + resolved.search + resolved.hash, label };
  } catch {
    return null;
  }
}

const PENDING_MS = 30_000;
/** Fast connects hand off before this, so the screen never flashes; slow ones get the steps. */
export const SHOW_AFTER_MS = 600;

/** The Waves mark, flowing: shown only while a connection is actually in progress. */
function FlowingMark() {
  return (
    <svg viewBox="0 0 24 24" className="styx-flow size-8 text-primary" fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" aria-hidden>
      <path d="M2 6c.6.5 1.2 1 2.5 1C7 7 7 5 9.5 5c2.6 0 2.4 2 5 2 2.5 0 2.5-2 5-2 1.3 0 1.9.5 2.5 1" />
      <path d="M2 12c.6.5 1.2 1 2.5 1 2.5 0 2.5-2 5-2 2.6 0 2.4 2 5 2 2.5 0 2.5-2 5-2 1.3 0 1.9.5 2.5 1" />
      <path d="M2 18c.6.5 1.2 1 2.5 1 2.5 0 2.5-2 5-2 2.6 0 2.4 2 5 2 2.5 0 2.5-2 5-2 1.3 0 1.9.5 2.5 1" />
    </svg>
  );
}

/** One real connect step: done when its event has happened, now while it is happening. */
function Step({ state, children }: { state: "done" | "now" | "todo"; children: string }) {
  return (
    <li className={state === "todo" ? "flex h-6 items-center gap-2.5 text-muted-foreground" : "flex h-6 items-center gap-2.5"}>
      <span className="grid w-3 place-items-center" aria-hidden>
        {state === "done" ? <Check className="size-3.5 text-success-foreground" strokeWidth={2.5} />
          : state === "now" ? <span className="size-[7px] rounded-full bg-primary motion-safe:animate-pulse" />
          : <span className="size-[7px] rounded-full border border-muted-foreground" />}
      </span>
      {children}
    </li>
  );
}

/**
 * New-tab interstitial: a quiet "Connecting…" screen that replaces itself with
 * the real session URL as soon as it is known, so the tab is never blank.
 * Reached via {@link openPending}.
 */
export function ConnectingPage() {
  const [target, setTarget] = useState(parseHash);

  // A pending tab (opened before the connect call returned) gets its url via a hash change.
  useEffect(() => {
    const on = () => setTarget(parseHash());
    window.addEventListener("hashchange", on);
    return () => window.removeEventListener("hashchange", on);
  }, []);

  // A pending tab whose opener never delivers a url would wait forever.
  const [stale, setStale] = useState(false);
  const pending = !!target && !target.url;
  useEffect(() => {
    if (!pending) { setStale(false); return; }
    const t = window.setTimeout(() => setStale(true), PENDING_MS);
    return () => window.clearTimeout(t);
  }, [pending]);

  useEffect(() => { if (target?.url) window.location.replace(target.url); }, [target]);

  const [show, setShow] = useState(false);
  useEffect(() => { const t = window.setTimeout(() => setShow(true), SHOW_AFTER_MS); return () => window.clearTimeout(t); }, []);

  return (
    <div className="fixed inset-0 grid place-items-center bg-background text-foreground">
      {!target ? (
        <p className="text-sm text-muted-foreground">Invalid connection link.</p>
      ) : stale && pending ? (
        <div className="flex flex-col items-center gap-3 text-sm">
          <p>This connection didn&apos;t start.</p>
          <Button variant="outline" onClick={() => window.close()}>Close</Button>
        </div>
      ) : !show ? (
        <span role="status" className="sr-only">{target.label || "Connecting…"}</span>
      ) : (
        <div role="status" className="grid w-[300px] gap-6">
          <FlowingMark />
          <p className="text-[22px] leading-tight font-semibold tracking-[-0.025em]">{target.label || "Connecting…"}</p>
          <ol className="grid gap-1 font-mono text-[13px]">
            <Step state={target.url ? "done" : "now"}>Reserving a seat</Step>
            <Step state={target.url ? "now" : "todo"}>Opening the stream</Step>
          </ol>
        </div>
      )}
    </div>
  );
}
