import { useEffect, useMemo, useState } from "react";
import { Plus, Search } from "lucide-react";
import { useQuery } from "@tanstack/react-query";
import { api } from "@/api/client";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useAuth } from "@/hooks/use-auth";
import { useInstances, useStartInstance, useUnpauseInstance } from "@/hooks/use-instances";
import { useTemplates } from "@/hooks/use-templates";
import { useOpenInstance, useWorkstationConnect } from "@/hooks/use-open-actions";
import { OPENED_EVENT, readOpened, recentItems, recordOpened, type RecentItem } from "@/lib/recents";
import { AppsGrid } from "./apps-grid";
import { ContainerRows } from "./container-rows";
import { DesktopTiles } from "./desktop-tiles";
import { DetailsSheet, type Detail } from "./details-sheet";
import { HomeHero, type Fact } from "./home-hero";
import { HomeSection } from "./home-section";
import { Empty, LoadFailed, Skeleton } from "./section-state";
import { timeAgo } from "@/lib/utils";
import { useServiceTiles } from "@/hooks/use-service-tiles";

/** Past this many desktops + containers, a name filter earns its place. */
const FILTER_AT = 8;

export function HomePage({ onNewContainer, onOpenSettings }: { onNewContainer: () => void; onOpenSettings?: () => void }) {
  const isAdmin = useAuth().user?.role === "admin";
  const instQ = useInstances();
  const wsQ = useQuery({ queryKey: ["my-workstations"], queryFn: api.myWorkstations, refetchInterval: 10000 });
  const instances = useMemo(() => instQ.data ?? [], [instQ.data]);
  const workstations = useMemo(() => wsQ.data ?? [], [wsQ.data]);
  const { data: templates } = useTemplates();
  const { data: apps } = useServiceTiles();
  const { connect, error, dialog } = useWorkstationConnect();
  const openInstance = useOpenInstance();
  const start = useStartInstance();
  const unpause = useUnpauseInstance();
  const [detail, setDetail] = useState<Detail | null>(null);
  const [opened, setOpened] = useState(readOpened);
  const [filter, setFilter] = useState("");

  const icons = useMemo(() => Object.fromEntries((templates ?? []).map((t) => [t.id, t.icon ?? null])), [templates]);
  const recents = useMemo(() => recentItems(instances, workstations, opened), [instances, workstations, opened]);
  useEffect(() => {
    const refresh = () => setOpened(readOpened());
    window.addEventListener(OPENED_EVENT, refresh);
    return () => window.removeEventListener(OPENED_EVENT, refresh);
  }, []);

  const showFilter = workstations.length + instances.length > FILTER_AT;
  const q = showFilter ? filter.trim().toLowerCase() : "";
  const match = (name: string) => !q || name.toLowerCase().includes(q);

  function actOnRecent(r: RecentItem) {
    if (r.kind === "desktop") {
      const ws = workstations.find((w) => w.id === r.id);
      if (ws) connect(ws);
    } else {
      const i = instances.find((x) => x.id === r.id);
      if (!i) return;
      if (r.action === "Start") { recordOpened(i.id); start.mutate(i.id); }
      else if (i.status === "paused") unpause.mutate(i.id);
      else openInstance(i);
    }
  }

  const lead = recents[0];
  // R resumes what you last used, unless focus is in a field or a dialog is open.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "r" || e.metaKey || e.ctrlKey || e.altKey || e.repeat || !lead) return;
      const t = e.target as HTMLElement;
      if (t.closest("input, textarea, select, [contenteditable], [role=dialog]") || document.querySelector("[role=dialog]")) return;
      e.preventDefault();
      actOnRecent(lead);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  /** An open details sheet follows its desktop's latest state, not the one it was opened with. */
  const live = (d: Detail | null): Detail | null =>
    d?.kind === "desktop" ? { ...d, ws: workstations.find((w) => w.id === d.ws.id) ?? d.ws } : d;

  function factsFor(r: RecentItem): Fact[] {
    if (r.kind === "desktop") {
      const ws = workstations.find((w) => w.id === r.id);
      const os = (ws?.os_info ?? {}) as Record<string, string | number | undefined>;
      const gpu = (ws?.gpu_info ?? {}) as Record<string, string | undefined>;
      return [
        { value: String(gpu.model || gpu.vendor || "—"), label: "GPU" },
        { value: String(os.pretty_name || os.distro || "—").replace(/ LTS$/, "").replace(/^(\w+ \d+\.\d+)\.\d+/, "$1"), label: "System" },
        { value: ws?.display_server || "—", label: "Session" },
      ];
    }
    const i = instances.find((x) => x.id === r.id);
    return [
      { value: i?.started_at && r.action !== "Start" ? timeAgo(i.started_at).replace(/ ago$/, "") : "—", label: "Up" },
      { value: i?.last_activity ? timeAgo(i.last_activity) : "—", label: "Last active" },
      { value: i?.gpu ? "GPU" : "CPU", label: "Runs on" },
    ];
  }

  return (
    <div className="mx-auto max-w-[1120px] pt-4 pb-16 md:pt-8">
      {showFilter && (
        <label className="relative mb-8 block max-w-sm">
          <span className="sr-only">Filter desktops, apps and containers</span>
          <Search className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" aria-hidden />
          <Input type="search" value={filter} onChange={(e) => setFilter(e.target.value)} placeholder="Filter by name" className="pl-9" />
        </label>
      )}
      {instQ.isPending || wsQ.isPending
        ? <div className="pb-12 md:pb-16"><h2 className="sr-only">Recent</h2><Skeleton rows={1} min={0} className="aspect-[16/10] max-w-[640px] rounded-xl" /></div>
        : lead
          ? <HomeHero lead={lead} rest={recents.slice(1)} facts={factsFor(lead)} onAct={actOnRecent} />
          : <HomeSection title="Recent"><p className="text-sm text-muted-foreground">Nothing opened yet. Desktops and containers you open appear here for one-click return.</p></HomeSection>}
      <HomeSection title="Desktops" count={wsQ.data ? workstations.length : undefined} note="Real computers you can stream.">
        {error && <p className="mb-2 text-xs text-destructive">{error}</p>}
        {wsQ.isPending ? <Skeleton rows={2} min={0} className="h-[52px] rounded-lg" />
          : wsQ.isError && !wsQ.data ? <LoadFailed what="desktops" onRetry={() => void wsQ.refetch()} />
          : workstations.length === 0
            ? <Empty doc="workstations">{isAdmin ? "No desktops yet. Enroll a computer in Admin to stream it here." : "No desktops shared with you yet. Desktops are real computers; once one is shared with you, connect to it here."}</Empty>
            : <DesktopTiles workstations={workstations.filter((w) => match(w.name))} onConnect={connect} onDetails={(ws) => setDetail({ kind: "desktop", ws })} />}
      </HomeSection>
      <HomeSection title="Apps" label="Apps section" count={apps?.length}>
        <AppsGrid onOpenSettings={onOpenSettings} filter={q} />
      </HomeSection>
      <HomeSection
        title="Containers"
        count={instQ.data ? instances.length : undefined}
        note="Linux desktops on this server. They stop on their own after 30 min idle."
        action={<Button variant="outline" onClick={onNewContainer}><Plus aria-hidden />New container</Button>}
      >
        {instQ.isPending ? <Skeleton rows={2} min={0} className="h-[52px] rounded-lg" />
          : instQ.isError && !instQ.data ? <LoadFailed what="containers" onRetry={() => void instQ.refetch()} />
          : instances.length === 0
            ? <Empty doc="desktops">No containers yet. A container is a Linux desktop that runs on this server; use New container to start one.</Empty>
            : <ContainerRows instances={instances.filter((i) => match(i.name))} icons={icons} onOpen={openInstance} onDetails={(i) => setDetail({ kind: "container", id: i.id, name: i.name })} />}
      </HomeSection>
      <DetailsSheet detail={live(detail)} onClose={() => setDetail(null)} />
      {dialog}
    </div>
  );
}
