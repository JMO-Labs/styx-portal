import { useEffect, useState } from "react";
import { Box, Monitor } from "lucide-react";
import { Button } from "@/components/ui/button";
import type { RecentItem } from "@/lib/recents";
import { cn } from "@/lib/utils";

/** Live thumbnail, refreshed each minute; a calm icon placeholder when there is none (paused, stopped, failed). */
export function Shot({ item }: { item: RecentItem }) {
  const [tick, setTick] = useState(0);
  const [failedAt, setFailedAt] = useState(-1); // a failed load retries on the next tick
  useEffect(() => {
    if (!item.thumbUrl) return;
    const t = setInterval(() => setTick((n) => n + 1), 60000);
    return () => clearInterval(t);
  }, [item.thumbUrl]);
  if (!item.thumbUrl || failedAt === tick) {
    const Icon = item.kind === "desktop" ? Monitor : Box;
    return <span className="grid size-full place-items-center text-white/25"><Icon className="size-10" strokeWidth={1.25} aria-hidden /></span>;
  }
  return <img src={`${item.thumbUrl}?t=${tick}`} alt="" draggable={false} className="size-full object-cover" onError={() => setFailedAt(tick)} />;
}

const DOT: Record<string, string> = {
  connected: "bg-primary", "in use": "bg-warning", online: "bg-success", running: "bg-success", idle: "bg-warning", paused: "bg-warning",
};
const STATE: Record<string, string> = { connected: "Connected", "in use": "In use", online: "Online" };
const stateLabel = (r: RecentItem) => STATE[r.status] ?? r.status.charAt(0).toUpperCase() + r.status.slice(1);

export interface Fact { value: string; label: string }

/** What you last used, large and live, with one accent action (R from anywhere on Home). */
export function HomeHero({ lead, rest, facts, onAct }: { lead: RecentItem; rest: RecentItem[]; facts: Fact[]; onAct: (r: RecentItem) => void }) {
  const live = !!lead.thumbUrl && lead.action !== "Start";
  return (
    <section aria-label="Recent" className="grid items-end gap-8 pb-12 md:grid-cols-[minmax(0,1.7fr)_minmax(280px,1fr)] md:gap-12 md:pb-16">
      <button type="button" tabIndex={-1} aria-hidden onClick={() => onAct(lead)}
        className="group styx-screen relative aspect-[16/10] overflow-hidden rounded-xl transition-transform duration-300 ease-out hover:-translate-y-0.5 motion-reduce:transition-none">
        <Shot item={lead} />
        {live && (
          <span className="absolute top-3.5 left-3.5 flex items-center gap-1.5 rounded-[5px] bg-black/70 px-2 py-1 font-mono text-[11.5px] font-medium text-white">
            <span className="size-1.5 rounded-full bg-success" />LIVE
          </span>
        )}
      </button>
      <div data-testid="recent" className="min-w-0">
        <h2 className="mb-4 text-[clamp(40px,5.6vw,76px)] leading-[0.95] font-semibold tracking-[-0.05em] break-words">{lead.name}</h2>
        <dl className="mb-7 grid grid-cols-3 border-y border-border">
          {facts.slice(0, 3).map((f, i) => (
            <div key={f.label} className={cn("min-w-0 py-2.5", i > 0 && "border-l border-border pl-3.5")}>
              <dd className="truncate font-mono text-[16px] font-medium tracking-[-0.02em]" title={f.value}>{f.value}</dd>
              <dt className="text-xs text-muted-foreground">{f.label}</dt>
            </div>
          ))}
        </dl>
        <Button size="lg" onClick={() => onAct(lead)} aria-label={`${lead.action} ${lead.name}`} aria-keyshortcuts="R" className="h-11 px-5 text-[15px]">
          {lead.action}<kbd className="ml-1 rounded max-md:hidden bg-white/20 px-1.5 font-mono text-[11px] font-medium dark:bg-black/15" aria-hidden>R</kbd>
        </Button>
        {rest.length > 0 && (
          <ul className="mt-8 border-t border-border">
            {rest.map((r) => (
              <li key={r.id} data-testid="recent" className="flex h-[52px] items-center gap-3 border-b border-border">
                <span className={cn("size-[7px] shrink-0 rounded-full", DOT[r.status] ?? "bg-muted-foreground/50")} aria-hidden />
                <strong className="min-w-0 truncate font-medium">{r.name}</strong>
                <span className="readout truncate max-sm:hidden">{r.kind === "desktop" ? "desktop" : "container"} · {stateLabel(r).toLowerCase()}</span>
                <Button size="sm" variant="outline" className="ml-auto" onClick={() => onAct(r)} aria-label={`${r.action} ${r.name}`}>{r.action}</Button>
              </li>
            ))}
          </ul>
        )}
      </div>
    </section>
  );
}
