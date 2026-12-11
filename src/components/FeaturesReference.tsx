// Справочник умений классов: все умения 12 классов 1–20 уровня (SRD 5.2.1), умения подклассов
// (SRD и Книга игрока 2024 — механика своими словами) и механики кампании «Дом Стрэндж».
// Умения 1–20 и подклассы — из данных классов мастера создания; дополнения кампании — из
// data/rules/class_features*.json (грузятся при открытии вкладки).

import { useEffect, useMemo, useState } from "react";
import featuresUrl from "../../data/rules/class_features.json?url";
import extraUrl from "../../data/rules/class_features_extra.json?url";
import { CLASSES } from "../data/rules/classes/index.ts";
import { SpellText } from "./SpellCard";

interface RawFeature {
  id: string;
  name: string;
  class: string;
  subclass: string | null;
  level: number;
  desc: string[];
  campaign?: boolean;
}

interface FeatureEntry {
  id: string;
  name: string;
  cls: string;
  /** Подкласс; пусто — умение класса. */
  sub: string;
  level: number;
  text: string[];
  source: "srd" | "phb" | "legacy" | "campaign";
}

/** id подклассов SRD в данных перевода → id в данных классов. */
const SRD_SUB: Record<string, string> = {
  "life-domain": "life",
  champion: "champion",
  "warrior-of-the-open-hand": "open_hand",
  "oath-of-devotion": "devotion",
  thief: "thief",
  "draconic-sorcery": "draconic",
};

const SOURCE_NOTE: Record<FeatureEntry["source"], string> = {
  srd: "SRD 5.2.1",
  phb: "Книга игрока 2024, своими словами",
  legacy: "подкласс кампании",
  campaign: "механика кампании",
};

async function records(url: string): Promise<RawFeature[]> {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`${r.status}`);
  const json = (await r.json()) as { records: Record<string, RawFeature> };
  return Object.values(json.records);
}

function subName(cls: string, id: string | null): string {
  if (!id) return "";
  const c = CLASSES.find((x) => x.id === cls);
  const sub = c?.subclasses.find((s) => s.id === (SRD_SUB[id] ?? id));
  return sub?.name ?? id;
}

async function loadFeatures(): Promise<FeatureEntry[]> {
  const fromClasses: FeatureEntry[] = CLASSES.flatMap((c) => [
    ...c.features.map((f, i) => ({
      id: `${c.id}.${i}`,
      name: f.name,
      cls: c.id,
      sub: "",
      level: f.level,
      text: [f.text],
      source: "srd" as const,
    })),
    ...c.subclasses.flatMap((s) =>
      s.features.map((f, i) => ({
        id: `${c.id}.${s.id}.${i}`,
        name: f.name,
        cls: c.id,
        sub: s.name,
        level: f.level,
        text: [f.text],
        source: (s.source === "srd" ? "srd" : s.source === "phb" ? "phb" : "legacy") as FeatureEntry["source"],
      })),
    ),
  ]);
  const [late, extra] = await Promise.all([records(featuresUrl), records(extraUrl)]);
  const fromJson = [...late, ...extra].map((f) => ({
    id: f.id,
    name: f.name,
    cls: f.class,
    sub: subName(f.class, f.subclass),
    level: f.level,
    text: f.desc,
    source: (f.campaign ? "campaign" : "srd") as FeatureEntry["source"],
  }));
  // Умения 16–20 с 0.13.0 есть и в данных классов — без повторов.
  const known = new Set(fromClasses.map((f) => `${f.cls}|${f.level}|${f.name}`));
  return [...fromClasses, ...fromJson.filter((f) => !known.has(`${f.cls}|${f.level}|${f.name}`))];
}

const input =
  "rounded-md border border-edge bg-ink px-2 py-1.5 text-sm text-parchment placeholder:text-muted/70 focus:border-gold focus:outline-none";

export default function FeaturesTab() {
  const [all, setAll] = useState<FeatureEntry[] | null>(null);
  const [error, setError] = useState("");
  const [cls, setCls] = useState("all");
  const [sub, setSub] = useState("class");
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    loadFeatures()
      .then((list) => alive && setAll(list))
      .catch((e) => alive && setError(String(e)));
    return () => {
      alive = false;
    };
  }, []);

  const subs = useMemo(() => CLASSES.find((c) => c.id === cls)?.subclasses ?? [], [cls]);

  const list = useMemo(() => {
    const q = query.trim().toLowerCase();
    const inText = q.length >= 3;
    return (all ?? [])
      .filter((f) => {
        if (cls === "campaign") return f.source === "campaign" || f.source === "legacy";
        if (cls !== "all" && f.cls !== cls) return false;
        if (cls !== "all" && !q) {
          if (sub === "class" && f.sub) return false;
          if (sub !== "class" && sub !== "any" && f.sub !== subs.find((s) => s.id === sub)?.name) return false;
        }
        if (!q) return true;
        return f.name.toLowerCase().includes(q) || (inText && f.text.join(" ").toLowerCase().includes(q));
      })
      .sort((a, b) => {
        // Найденное по названию — выше найденного по тексту.
        const hit = (f: FeatureEntry) => (q && f.name.toLowerCase().includes(q) ? 0 : 1);
        return hit(a) - hit(b) || a.cls.localeCompare(b.cls) || a.level - b.level || a.sub.localeCompare(b.sub, "ru");
      });
  }, [all, cls, sub, subs, query]);

  if (error) return <p className="p-4 text-sm text-red-300">Не удалось загрузить умения: {error}</p>;
  if (!all) return <p className="p-4 text-sm text-muted">Загрузка…</p>;
  const className = (id: string) => CLASSES.find((c) => c.id === id)?.name ?? (id === "campaign" ? "Кампания" : id);

  return (
    <div className="space-y-2 p-4 text-sm">
      <div className="flex flex-wrap gap-2">
        <select
          value={cls}
          onChange={(e) => {
            setCls(e.target.value);
            setSub("class");
          }}
          aria-label="Класс"
          className={input}
        >
          <option value="all">Все классы</option>
          {CLASSES.map((c) => (
            <option key={c.id} value={c.id}>
              {c.name}
            </option>
          ))}
          <option value="campaign">Кампания «Дом Стрэндж»</option>
        </select>
        {cls !== "all" && cls !== "campaign" && (
          <select value={sub} onChange={(e) => setSub(e.target.value)} aria-label="Подкласс" className={input}>
            <option value="class">Умения класса</option>
            <option value="any">Класс и все подклассы</option>
            {subs.map((s) => (
              <option key={s.id} value={s.id}>
                {s.name}
              </option>
            ))}
          </select>
        )}
        <input
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="Поиск: название, от 3 букв — и текст"
          aria-label="Поиск умения"
          className={`${input} min-w-0 flex-1`}
        />
      </div>
      <p className="text-xs text-muted">Найдено: {list.length}</p>
      <ul className="divide-y divide-edge">
        {list.map((f) => (
          <li key={f.id}>
            <button
              type="button"
              onClick={() => setOpen(open === f.id ? null : f.id)}
              aria-expanded={open === f.id}
              className="flex w-full items-baseline justify-between gap-2 py-1.5 text-left hover:text-gold"
            >
              <span>
                <span className="mr-2 font-mono text-xs text-muted">{f.level > 0 ? `${f.level} ур.` : ""}</span>
                {f.name}
              </span>
              <span className="shrink-0 text-xs text-muted">
                {className(f.cls)}
                {f.sub ? ` · ${f.sub}` : ""}
              </span>
            </button>
            {open === f.id && (
              <div className="space-y-1 pb-3 pl-2">
                <SpellText paragraphs={f.text} />
                <p className="text-[11px] text-muted">{SOURCE_NOTE[f.source]}</p>
              </div>
            )}
          </li>
        ))}
      </ul>
      <p className="text-[11px] text-muted">
        Умения SRD 5.2.1 © Wizards of the Coast LLC, CC-BY-4.0, перевод проекта; умения Книги игрока 2024 вне SRD и
        механики кампании описаны своими словами.
      </p>
    </div>
  );
}
