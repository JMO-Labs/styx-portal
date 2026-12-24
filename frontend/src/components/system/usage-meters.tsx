import "@/styles/meter.css";
import type { Workstation } from "@/api/client";
import { cn } from "@/lib/utils";

type Usage = { label: string; short: string; pct: number | null };

const num = (v: unknown) => (typeof v === "number" && Number.isFinite(v) ? Math.round(v) : null);

/** What the agent's last heartbeat says is in use. An offline workstation's last numbers are not news. */
export function usageOf(ws: Workstation): Usage[] {
  const os = ws.status === "online" ? (ws.os_info ?? {}) : {};
  return [
    { label: "Processor", short: "CPU", pct: num(os.cpu_pct) },
    { label: "Memory", short: "Mem", pct: num(os.mem_used_pct) },
    { label: "Graphics", short: "GPU", pct: num(os.gpu_pct) },
  ];
}

/** One bar per measure; one the agent does not report shows an em dash. */
export function UsageMeters({ ws, className }: { ws: Workstation; className?: string }) {
  return (
    <div className={className}>
      {usageOf(ws).map(({ label, pct }) => (
        <div key={label} className="wsmeter">
          <div><span>{label}</span><b>{pct === null ? "—" : `${pct}%`}</b></div>
          <span className="track" aria-hidden><i style={{ width: `${pct ?? 0}%` }} /></span>
        </div>
      ))}
    </div>
  );
}

/** The same in one quiet line, with only what is reported; nothing where nothing is. */
export function UsageLine({ ws, className }: { ws: Workstation; className?: string }) {
  const known = usageOf(ws).filter((u) => u.pct !== null);
  if (!known.length) return null;
  return (
    <span className={cn("readout flex flex-wrap gap-x-3 tabular-nums", className)}>
      {known.map((u) => <span key={u.label} title={`${u.label} in use`}>{u.short} {u.pct}%</span>)}
    </span>
  );
}
