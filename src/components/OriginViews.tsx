// Справочник: виды, предыстории и классы — из тех же данных, что и мастер создания героя
// (src/data/rules). Умения классов 16–20 уровня — из data/rules/class_features.json.

import featuresUrl from "../../data/rules/class_features.json?url";
import { BACKGROUNDS, TOOL_CHOICE } from "../data/rules/backgrounds";
import { CLASSES } from "../data/rules/classes/index.ts";
import { ABILITY_NAME, proficiencyBonus, SKILL_NAME } from "../data/rules/common";
import { FEAT_BY_ID } from "../data/rules/feats";
import { SPECIES } from "../data/rules/species";
import type { BackgroundData, ClassData, SpeciesData } from "../data/rules/types";

export type OriginKind = "species" | "backgrounds" | "classes";

/** Класс с названиями умений 16–20 уровня из перевода SRD. */
export type ClassEntry = ClassData & { late: { level: number; name: string }[] };

export interface OriginEntry {
  id: string;
  name: string;
  sub: string;
  data: SpeciesData | BackgroundData | ClassEntry;
}

const SOURCE: Record<string, string> = { srd: "SRD 5.2.1", phb: "Книга игрока 2024" };

const CLASS_NAME: Record<string, string> = Object.fromEntries(CLASSES.map((c) => [c.id, c.name]));

const join = (list: string[]) => list.join(", ");
const abilities = (ids: string[]) => join(ids.map((a) => ABILITY_NAME[a as keyof typeof ABILITY_NAME] ?? a));
const skills = (ids: string[]) => join(ids.map((s) => SKILL_NAME[s as keyof typeof SKILL_NAME] ?? s));

interface RawFeature {
  class: string;
  subclass: string | null;
  level: number;
  name: string;
}

export async function loadOrigins(kind: OriginKind): Promise<OriginEntry[]> {
  if (kind === "species") {
    return SPECIES.map((s) => ({ id: s.id, name: s.name, sub: `${s.size}, ${SOURCE[s.source]}`, data: s }));
  }
  if (kind === "backgrounds") {
    return BACKGROUNDS.map((b) => ({ id: b.id, name: b.name, sub: SOURCE[b.source] ?? "", data: b }));
  }
  const doc = (await (await fetch(featuresUrl)).json()) as { records: Record<string, RawFeature> };
  // Умение подкласса 16–20 уровня (одно на класс в SRD) — строкой «Умение подкласса».
  const late = Object.values(doc.records)
    .filter((f) => f.level >= 16)
    .map((f) => ({ ...f, name: f.subclass ? "Умение подкласса" : f.name }));
  return CLASSES.map((c) => ({
    id: c.id,
    name: c.name,
    sub: `кость хитов d${c.hitDie}`,
    data: { ...c, late: late.filter((f) => f.class === c.id).map((f) => ({ level: f.level, name: f.name })) },
  }));
}

function Facts({ rows }: { rows: [string, string | undefined][] }) {
  return (
    <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-sm">
      {rows
        .filter(([, v]) => v)
        .map(([k, v]) => (
          <div key={k} className="contents">
            <dt className="text-muted">{k}</dt>
            <dd>{v}</dd>
          </div>
        ))}
    </dl>
  );
}

function Named({ title, list }: { title: string; list: { name: string; text: string }[] }) {
  if (list.length === 0) return null;
  return (
    <section className="space-y-1">
      <h4 className="font-serif text-gold">{title}</h4>
      {list.map((t) => (
        <p key={t.name} className="text-sm">
          <b>{t.name}.</b> {t.text}
        </p>
      ))}
    </section>
  );
}

function SpeciesView({ s }: { s: SpeciesData }) {
  return (
    <>
      <p className="text-sm text-muted">{s.summary}</p>
      <Facts
        rows={[
          ["Тип", "Гуманоид"],
          ["Размер", s.size],
          ["Скорость", `${s.speed} фт`],
          ["Тёмное зрение", s.darkvision ? `${s.darkvision} фт` : undefined],
        ]}
      />
      <Named title="Особенности" list={s.traits} />
      {s.lineage && <Named title={s.lineage.label} list={s.lineage.options} />}
    </>
  );
}

function equipment(e: { items: string[]; gold: number; altGold: number }): string {
  const items = e.items.length > 0 ? `${join(e.items)}, ${e.gold} зм` : `${e.gold} зм`;
  return `${items} — или ${e.altGold} зм`;
}

function BackgroundView({ b }: { b: BackgroundData }) {
  const feat = FEAT_BY_ID.get(b.feat);
  const featName = feat ? feat.name + (b.featNote ? ` (${CLASS_NAME[b.featNote] ?? b.featNote})` : "") : b.feat;
  return (
    <>
      <p className="text-sm text-muted">{b.summary}</p>
      <Facts
        rows={[
          ["Характеристики", abilities(b.abilities)],
          ["Талант", featName],
          ["Навыки", skills(b.skills)],
          ["Инструменты", TOOL_CHOICE[b.tool] ?? b.tool],
          ["Снаряжение", equipment(b.equipment)],
        ]}
      />
      <p className="text-xs text-muted">
        Характеристики предыстории: +2 к одной и +1 к другой из трёх или +1 ко всем трём (ни одна не выше 20).
      </p>
      {feat && <Named title="Талант" list={[{ name: feat.name, text: feat.text }]} />}
    </>
  );
}

const PROGRESSION: Record<string, string> = {
  full: "полный заклинатель",
  half: "половинный заклинатель",
  third: "треть заклинателя",
  pact: "магия договора",
};
const PREPARATION: Record<string, string> = {
  known: "список меняется с уровнем",
  prepared: "готовит после длительного отдыха",
  spellbook: "книга заклинаний",
};

/** Названия умений по уровням 1–20: умения класса, подкласс, улучшения характеристик и умения 16–20. */
function levelFeatures(c: ClassEntry): string[][] {
  const rows: string[][] = Array.from({ length: 20 }, () => []);
  const add = (level: number, name: string) => {
    const row = rows[level - 1];
    if (row && !row.includes(name)) row.push(name);
  };
  for (const f of c.features) add(f.level, f.name);
  add(c.subclassLevel, "Подкласс");
  const sub = c.subclasses.find((s) => s.source === "srd") ?? c.subclasses[0];
  const subLevels = new Set((sub?.features ?? []).map((f) => f.level).filter((l) => l > c.subclassLevel));
  for (const l of subLevels) add(l, "Умение подкласса");
  for (const l of c.asiLevels) add(l, l === 19 ? "Эпический дар" : "Увеличение характеристик");
  for (const f of c.late) add(f.level, f.name);
  return rows;
}

function ClassView({ c }: { c: ClassEntry }) {
  const rows = levelFeatures(c);
  const sc = c.spellcasting;
  return (
    <>
      <p className="text-sm text-muted">{c.summary}</p>
      <Facts
        rows={[
          ["Кость хитов", `d${c.hitDie} (на 1 уровне ${c.hitDie} + ТЕЛ, дальше ${c.hitDie / 2 + 1} + ТЕЛ за уровень)`],
          ["Основная характеристика", abilities(c.primary)],
          ["Спасброски", abilities(c.saves)],
          ["Навыки", c.skills.from === "any" ? `любые ${c.skills.count}` : `${c.skills.count} из: ${skills(c.skills.from)}`],
          ["Доспехи", c.armor],
          ["Оружие", c.weapons],
          ["Инструменты", c.tools],
          ["Снаряжение", equipment(c.equipment)],
          ["Заклинания", sc ? `${ABILITY_NAME[sc.ability]}, ${PROGRESSION[sc.progression]}; ${PREPARATION[sc.preparation]}` : undefined],
          ["Подкласс", `с ${c.subclassLevel} уровня: ${join(c.subclasses.map((s) => s.name))}`],
          [
            "Мультикласс",
            `${c.multiclass.abilities.map((a) => ABILITY_NAME[a]).join(c.multiclass.any ? " или " : " и ")} не ниже 13`,
          ],
        ]}
      />
      <section className="space-y-1">
        <h4 className="font-serif text-gold">Таблица класса</h4>
        <div className="overflow-x-auto">
          <table className="w-full text-left text-xs">
            <thead className="text-muted">
              <tr>
                <th className="pr-2">Ур.</th>
                <th className="pr-2">БМ</th>
                <th className="pr-2">Умения</th>
                {c.columns.map((col) => (
                  <th key={col.name} className="pr-2">
                    {col.name}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((names, i) => (
                <tr key={i} className="border-t border-edge align-top">
                  <td className="pr-2">{i + 1}</td>
                  <td className="pr-2">+{proficiencyBonus(i + 1)}</td>
                  <td className="pr-2">{names.join(", ") || "—"}</td>
                  {c.columns.map((col) => (
                    <td key={col.name} className="pr-2">
                      {col.values[i]}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        <p className="text-xs text-muted">Тексты умений — во вкладках «Умения классов» и «Подклассы».</p>
      </section>
    </>
  );
}

export function OriginView({ kind, entry }: { kind: OriginKind; entry: OriginEntry }) {
  if (kind === "species") return <SpeciesView s={entry.data as SpeciesData} />;
  if (kind === "backgrounds") return <BackgroundView b={entry.data as BackgroundData} />;
  return <ClassView c={entry.data as ClassEntry} />;
}

export function originSource(entry: OriginEntry): "srd" | "phb" {
  return (entry.data as { source: "srd" | "phb" }).source;
}
