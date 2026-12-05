// Полоса боя над чатом (пак «Бой и бестиарий»): участники по инициативе, противники — состоянием
// словами («цел / ранен / тяжело ранен / при смерти»). Появляется с началом боя, исчезает с концом;
// по нажатию раскрывается список участников.

import { useState } from "react";
import type { StripFighter } from "../lib/engine";

const SIDE: Record<StripFighter["side"], { label: string; tone: string }> = {
  party: { label: "отряд", tone: "border-gold/60 text-gold" },
  ally: { label: "союзник", tone: "border-arcane/60 text-arcane" },
  foe: { label: "противник", tone: "border-blood/70 text-parchment" },
};

const OUT = ["мёртв", "сбежал", "сдался", "без сознания"];

export default function CombatStrip({ fighters }: { fighters: StripFighter[] }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="rounded-xl border border-blood/60 bg-blood/10 text-xs">
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
        className="flex w-full items-center gap-2 overflow-x-auto px-3 py-2 text-left"
      >
        <span className="shrink-0 font-serif text-sm text-gold">⚔ Бой</span>
        {fighters.map((f, i) => (
          <span
            key={`${f.name}-${i}`}
            className={`shrink-0 rounded-full border px-2 py-0.5 ${SIDE[f.side].tone} ${OUT.includes(f.state) ? "opacity-50 line-through" : ""}`}
            title={`${f.name}: ${f.state}${f.initiative === null ? "" : `, инициатива ${f.initiative}`}`}
          >
            {f.name}
            {f.side !== "party" && <span className="text-muted"> · {f.state}</span>}
          </span>
        ))}
        <span className="ml-auto shrink-0 text-muted">{open ? "▴" : "▾"}</span>
      </button>
      {open && (
        <ol className="space-y-1 border-t border-blood/40 px-3 py-2">
          {fighters.map((f, i) => (
            <li key={`${f.name}-${i}`} className="flex items-center gap-2">
              <span className="w-8 text-right font-mono text-muted">{f.initiative ?? "—"}</span>
              <span className={`min-w-0 flex-1 truncate ${f.side === "party" ? "text-gold" : "text-parchment"}`}>{f.name}</span>
              <span className="text-muted">{SIDE[f.side].label}</span>
              <span className="w-24 text-right">{f.state}</span>
            </li>
          ))}
          <li className="pt-1 text-[11px] text-muted">По инициативе; без броска — в конце. Хиты противников мастер не раскрывает.</li>
        </ol>
      )}
    </div>
  );
}
