const TONE = { ok: "bg-success", bad: "bg-destructive", use: "bg-warning" } as const;

/** Status dot shared by the rail and the Overview lists. */
export const Dot = ({ tone }: { tone: keyof typeof TONE }) => (
  <span aria-hidden className={`mt-1.5 size-[7px] shrink-0 rounded-full ${TONE[tone]}`} />
);
