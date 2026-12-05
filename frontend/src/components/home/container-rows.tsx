import { Box } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { StatusBadge } from "@/components/instances/status-badge";
import { useStartInstance, useStopInstance, useUnpauseInstance } from "@/hooks/use-instances";
import { recordOpened } from "@/lib/recents";
import { statusMeta } from "@/lib/status";
import { cn, timeAgo } from "@/lib/utils";
import { RowMenu } from "./row-menu";
import type { Instance } from "@/lib/types";

function Icon({ icon }: { icon: string | null }) {
  return icon?.startsWith("http")
    ? <img src={icon} alt="" className="size-5 object-contain" />
    : icon ? <span className="text-base leading-none">{icon}</span> : <Box className="size-4 text-muted-foreground" aria-hidden />;
}

const UNIT: Record<string, number> = { s: 1, m: 60, h: 3600 };
/** "30m" / "1h" / "90s" -> seconds; null when unparseable. */
export function toSeconds(v: string | undefined | null): number | null {
  const m = /^(\d+)\s*([smh])$/.exec(v ?? "");
  return m ? Number(m[1]) * UNIT[m[2]!]! : null;
}

/** How far a running container is toward its idle stop: idle seconds, limit, fraction. */
export function idleOf(i: Instance, now = Date.now()) {
  const sc = i.session_config;
  const limit = sc && !sc.never_timeout ? toSeconds(sc.idle_timeout) : null;
  if (!limit || !i.last_activity || !["running", "idle"].includes(i.status)) return null;
  const idle = Math.max(0, (now - new Date(i.last_activity).getTime()) / 1000);
  return { idle, limit, frac: Math.min(1, idle / limit) };
}

/** Right-column readout: idle meter while running, else when it stopped. */
function Readout({ i }: { i: Instance }) {
  const r = idleOf(i);
  if (r) {
    const left = Math.max(0, Math.ceil((r.limit - r.idle) / 60));
    const soon = r.frac >= 0.8;
    return (
      <span className="grid justify-items-end gap-1" title={`Idle ${Math.round(r.idle / 60)} of ${Math.round(r.limit / 60)} min; stops at the limit`}>
        <span className="readout">{soon ? `${left} min left` : `idle ${Math.round(r.idle / 60)}m`}</span>
        <span className="block h-[3px] w-16 overflow-hidden rounded-full bg-border" aria-hidden>
          <i className={cn("block h-full", soon ? "bg-warning" : "bg-muted-foreground")} style={{ width: `${Math.max(4, r.frac * 100)}%` }} />
        </span>
      </span>
    );
  }
  if (i.status === "stopped" && i.stopped_at) return <span className="readout">{timeAgo(i.stopped_at)}</span>;
  if (i.status === "error" && i.error_message) return <span className="readout">see Details</span>;
  return null;
}

interface Props {
  instances: Instance[];
  icons: Record<string, string | null>;
  onOpen: (i: Instance) => void;
  onDetails: (i: Instance) => void;
}

export function ContainerRows({ instances, icons, onOpen, onDetails }: Props) {
  const start = useStartInstance();
  const stop = useStopInstance();
  const unpause = useUnpauseInstance();
  const fail = (verb: string) => ({ onError: (e: Error) => toast.error(`${verb} failed: ${e.message}`) });

  return (
    <ul className="-mt-3">
      {instances.map((i) => {
        const g = statusMeta(i.status).group;
        const act = g === "running" ? { label: "Connect", run: () => onOpen(i) }
          : g === "paused" ? { label: "Resume", run: () => unpause.mutate(i.id, fail("Resume")) }
          : g === "transition" ? null
          : { label: "Start", run: () => { recordOpened(i.id); start.mutate(i.id, fail("Start")); } };
        const off = g === "stopped";
        return (
          <li key={i.id} className="grid min-h-[52px] grid-cols-[minmax(0,1fr)_auto_auto] items-center gap-x-4 border-b border-border py-1.5 last:border-b-0 sm:grid-cols-[minmax(0,1fr)_150px_110px_auto]">
            <span className="flex min-w-0 items-center gap-3">
              <span className={cn("grid size-5 shrink-0 place-items-center", off && "opacity-50")}><Icon icon={icons[i.template_id] ?? null} /></span>
              <span className="grid min-w-0">
                <strong className={cn("truncate font-medium", off && "text-muted-foreground")} title={i.name}>{i.name}</strong>
                <span className="flex items-center gap-3 sm:hidden"><StatusBadge status={i.status} plain /><Readout i={i} /></span>
              </span>
            </span>
            <span className={cn("max-sm:hidden", off && "text-muted-foreground")}><StatusBadge status={i.status} plain /></span>
            <span className="text-right max-sm:hidden"><Readout i={i} /></span>
            <span className="flex items-center justify-end gap-1">
              {act ? <Button size="sm" variant="outline" className="min-w-[84px]" onClick={act.run} aria-label={`${act.label} ${i.name}`}>{act.label}</Button> : <span className="w-[84px]" aria-hidden />}
              <RowMenu name={i.name} onDetails={() => onDetails(i)}>
                {(g === "running" || g === "paused") && <DropdownMenuItem onSelect={() => stop.mutate(i.id, { ...fail("Stop"), onSuccess: () => toast(`Stopped ${i.name}`) })}>Stop</DropdownMenuItem>}
              </RowMenu>
            </span>
          </li>
        );
      })}
    </ul>
  );
}
