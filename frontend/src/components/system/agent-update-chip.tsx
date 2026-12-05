const LABELS: Record<string, [string, string]> = {
  requested: ["Update queued", "bg-primary/10 text-primary"],
  updating: ["Updating…", "bg-primary/10 text-primary"],
  ok: ["Updated", "bg-success/10 text-success-foreground"],
  rolled_back: ["Rolled back", "bg-amber-500/15 text-warning-foreground"],
  failed: ["Update failed", "bg-rose-500/15 text-destructive"],
};

export function AgentUpdateChip({ state, error }: { state?: string; error?: string | null }) {
  const entry = state ? LABELS[state] : undefined;
  if (!entry) return null;
  return (
    <span title={error ?? undefined} className={`ml-2 rounded px-2 py-0.5 text-xs ${entry[1]}`}>
      {entry[0]}
    </span>
  );
}
