// Сборка каталога заклинаний из исходных данных:
//   data/raw/srd52/spells.json   — заклинания SRD 5.2.1 (D&D 2024, CC-BY-4.0): механика;
//   data/rules/spells.json       — их русский перевод (tools/translate_local.py, проверка Gemini);
//   data/spells/srd-en.json      — заклинания SRD 5.1, которых нет в 5.2 (для старых листов);
//   data/spells/custom.json      — заклинания вне SRD, описанные своими словами;
//   data/spells/ru/names.json    — русские названия;
//   data/spells/ru/text-*.json   — русские описания (по кругам).
//
// Результат:
//   src/data/spells/catalog.generated.ts — полный каталог для интерфейса и ИИ-мастера;
//   crates/engine/src/spell_catalog.rs   — метаданные для проверок движка.
//
// Запуск: node --experimental-strip-types scripts/build-spells.ts [--check]
// С флагом --check файлы не пишутся: скрипт падает, если сгенерированное устарело (для CI).

import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const dataDir = join(root, "data", "spells");
const tsOut = join(root, "src", "data", "spells", "catalog.generated.ts");
const rsOut = join(root, "crates", "engine", "src", "spell_catalog.rs");

interface SrdSpell {
  id: string;
  name: string;
  level: number;
  school: string;
  casting_time: string;
  range: string;
  components: string[];
  material?: string;
  ritual: boolean;
  duration: string;
  concentration: boolean;
  classes: string[];
  area?: { type: string; size: number };
  desc: string[];
  higher_level?: string[];
}

interface CustomSpell extends Omit<SrdSpell, "desc" | "higher_level" | "material"> {
  nameRu: string;
  source: string;
  materialRu?: string;
  descRu: string[];
  higherRu?: string[];
}

interface RuText {
  material?: string;
  desc: string[];
  higher?: string[];
}

const CLASSES = ["bard", "cleric", "druid", "paladin", "ranger", "sorcerer", "warlock", "wizard"];

const SCHOOLS: Record<string, string> = {
  abjuration: "Ограждение",
  conjuration: "Вызов",
  divination: "Прорицание",
  enchantment: "Очарование",
  evocation: "Воплощение",
  illusion: "Иллюзия",
  necromancy: "Некромантия",
  transmutation: "Преобразование",
};

const CASTING_TIME: Record<string, string> = {
  "1 action": "1 действие",
  "1 bonus action": "1 бонусное действие",
  "1 reaction": "1 реакция",
  "1 minute": "1 минута",
  "10 minutes": "10 минут",
  "1 hour": "1 час",
  "8 hours": "8 часов",
  "12 hours": "12 часов",
  "24 hours": "24 часа",
};

const DURATION: Record<string, string> = {
  Instantaneous: "Мгновенная",
  Special: "Особая",
  "Until dispelled": "Пока не рассеется",
  "1 round": "1 раунд",
  "1 minute": "1 минута",
  "10 minutes": "10 минут",
  "1 hour": "1 час",
  "8 hours": "8 часов",
  "24 hours": "24 часа",
  "7 days": "7 дней",
  "10 days": "10 дней",
  "30 days": "30 дней",
  "Up to 1 round": "вплоть до 1 раунда",
  "Up to 1 minute": "вплоть до 1 минуты",
  "Up to 10 minutes": "вплоть до 10 минут",
  "Up to 1 hour": "вплоть до 1 часа",
  "Up to 2 hours": "вплоть до 2 часов",
  "Up to 8 hours": "вплоть до 8 часов",
  "Up to 24 hours": "вплоть до 24 часов",
};

const RANGE_WORDS: Record<string, string> = {
  Self: "На себя",
  Touch: "Касание",
  Sight: "В пределах видимости",
  Special: "Особая",
  Unlimited: "Без ограничений",
  "1 mile": "1 миля",
  "500 miles": "500 миль",
};

const AREA: Record<string, (size: number) => string> = {
  sphere: (n) => `сфера радиусом ${n} фт`,
  cone: (n) => `конус ${n} фт`,
  cube: (n) => `куб ${n} фт`,
  line: (n) => `линия ${n} фт`,
  cylinder: (n) => `цилиндр радиусом ${n} фт`,
};

const COMPONENT: Record<string, string> = { V: "В", S: "С", M: "М" };

function fail(message: string): never {
  console.error(`build-spells: ${message}`);
  process.exit(1);
}

function lookup(table: Record<string, string>, key: string, what: string, id: string): string {
  const value = table[key];
  if (value === undefined) fail(`${id}: нет перевода для поля «${what}»: «${key}»`);
  return value;
}

function rangeRu(s: { id: string; range: string; area?: { type: string; size: number } }): string {
  const feet = /^(\d+) feet$/.exec(s.range);
  const base = feet ? `${feet[1]} фт` : lookup(RANGE_WORDS, s.range, "дистанция", s.id);
  if (!s.area) return base;
  const area = AREA[s.area.type];
  if (!area) fail(`${s.id}: неизвестная форма области «${s.area.type}»`);
  return `${base} (${area(s.area.size)})`;
}

function durationRu(s: { id: string; duration: string; concentration: boolean }): string {
  const d = lookup(DURATION, s.duration, "длительность", s.id);
  return s.concentration ? `Концентрация, ${d}` : d;
}

function readJson<T>(path: string): T {
  return JSON.parse(readFileSync(path, "utf8")) as T;
}

interface Srd52 {
  id: string;
  name: string;
  level: number;
  school: string;
  classes: string[];
  ritual: boolean;
  concentration: boolean;
  components: string[];
  material?: string;
}
interface Ru52 {
  name: string;
  casting_time: string;
  range: string;
  duration: string;
  material?: string;
  desc: string[];
  higher_level?: string[];
}
const srd52 = readJson<{ records: Srd52[] }>(join(root, "data", "raw", "srd52", "spells.json")).records;
const ru52 = readJson<{ records: Record<string, Ru52> }>(join(root, "data", "rules", "spells.json")).records;
const ids52 = new Set(srd52.map((s) => s.id));
// SRD 5.1 — только то, чего нет в 5.2 (заклинания из старых листов отряда).
const srd = readJson<SrdSpell[]>(join(dataDir, "srd-en.json")).filter((s) => !ids52.has(s.id));
const custom = readJson<CustomSpell[]>(join(dataDir, "custom.json"));
const names = readJson<Record<string, string>>(join(dataDir, "ru", "names.json"));

const texts: Record<string, RuText> = {};
for (const file of readdirSync(join(dataDir, "ru")).sort()) {
  if (!/^text-.*\.json$/.test(file)) continue;
  const part = readJson<Record<string, RuText>>(join(dataDir, "ru", file));
  for (const [id, text] of Object.entries(part)) {
    if (texts[id]) fail(`${file}: перевод «${id}» уже есть в другом файле`);
    if (!Array.isArray(text.desc) || text.desc.length === 0) fail(`${file}: у «${id}» пустое описание`);
    texts[id] = text;
  }
}

export interface OutSpell {
  id: string;
  name: string;
  nameEn: string;
  level: number;
  school: string;
  castingTime: string;
  range: string;
  components: string;
  duration: string;
  ritual: boolean;
  concentration: boolean;
  classes: string[];
  desc: string[];
  higher: string[];
  source: "srd" | "custom";
  sourceNote: string;
  /** Механика кратко для мастера: время, атака или спасбросок, кубы. */
  mech: string;
}

const SAVE = /спасброс[а-яё]*\s+(Силы|Ловкости|Телосложения|Интеллекта|Мудрости|Харизмы)/;
const DICE = /\b\d+d\d+(?:\s*[+−-]\s*\d+)?/g;

/** «Действие; спасбросок Ловкости; 8d6; выше круга: 1d6» — для строки заклинания в листе мастера. */
function mechOf(castingTime: string, desc: string[], higher: string[]): string {
  const text = desc.join(" ");
  const parts = [castingTime.split(/[,(]/)[0].trim()];
  if (/бросок (рукопашной|дальнобойной) атаки|атак[а-яё]* заклинанием/i.test(text)) parts.push("атака заклинанием");
  const save = SAVE.exec(text);
  if (save) parts.push(`спасбросок ${save[1]}`);
  const dice = [...new Set(text.match(DICE) ?? [])].slice(0, 4);
  if (dice.length) parts.push(dice.join(", "));
  // «1d8 + модификатор вашей заклинательной характеристики» — к кубам прибавляется модификатор
  // (0.11.2: урон Духовного оружия и лечение Лечения ран считались без него).
  if (dice.length && /\d+d\d+\s*(?:\+|плюс)\s*(?:ваш[а-яё]* )?модификатор[а-яё]* (?:ваш[а-яё]* )?заклинательн/i.test(text)) parts.push("+ мод");
  // Усиление ячейкой бывает в самом описании («…увеличивается на 2d8 за каждый круг выше 1-го»).
  const upText = higher.length ? higher.join(" ") : (/увеличива[а-яё]* на \d+d\d+ за кажд[^.]*/.exec(text)?.[0] ?? "");
  const up = [...new Set(upText.match(DICE) ?? [])].slice(0, 2);
  if (up.length) parts.push(`выше круга: ${up.join(", ")}`);
  return parts.join("; ");
}

function componentsRu(components: string[], material: string | undefined): string {
  const letters = components.map((c) => COMPONENT[c] ?? fail(`неизвестный компонент «${c}»`));
  return material ? `${letters.join(", ")} (${material})` : letters.join(", ");
}

function checkClasses(id: string, classes: string[]) {
  for (const c of classes) if (!CLASSES.includes(c)) fail(`${id}: неизвестный класс «${c}»`);
}

const out: OutSpell[] = [];
const seen = new Set<string>();

for (const s of srd52) {
  const ru = ru52[s.id];
  if (!ru) fail(`нет перевода SRD 5.2 для «${s.id}» (data/rules/spells.json)`);
  checkClasses(s.id, s.classes);
  const duration =
    s.concentration && !/концентрац/i.test(ru.duration) ? `Концентрация, ${ru.duration}` : ru.duration;
  out.push({
    id: s.id,
    name: ru.name,
    nameEn: s.name,
    level: s.level,
    school: lookup(SCHOOLS, s.school, "школа", s.id),
    castingTime: ru.casting_time,
    range: ru.range,
    components: componentsRu(s.components, s.material ? ru.material ?? s.material : undefined),
    duration,
    ritual: s.ritual,
    concentration: s.concentration,
    classes: s.classes,
    desc: ru.desc,
    higher: ru.higher_level ?? [],
    source: "srd",
    sourceNote: "SRD 5.2.1",
    mech: mechOf(ru.casting_time, ru.desc, ru.higher_level ?? []),
  });
  seen.add(s.id);
}

for (const s of srd) {
  const name = names[s.id];
  if (!name) fail(`нет русского названия для «${s.id}»`);
  checkClasses(s.id, s.classes);
  const ru = texts[s.id];
  if (!ru) fail(`нет русского описания для «${s.id}» (data/spells/ru/text-*.json)`);
  out.push({
    id: s.id,
    name,
    nameEn: s.name,
    level: s.level,
    school: lookup(SCHOOLS, s.school, "школа", s.id),
    castingTime: lookup(CASTING_TIME, s.casting_time, "время накладывания", s.id),
    range: rangeRu(s),
    components: componentsRu(s.components, s.material ? ru.material ?? fail(`${s.id}: нет перевода материального компонента`) : undefined),
    duration: durationRu(s),
    ritual: s.ritual,
    concentration: s.concentration,
    classes: s.classes,
    desc: ru.desc,
    higher: ru.higher ?? [],
    source: "srd",
    sourceNote: "SRD 5.1",
    mech: mechOf(lookup(CASTING_TIME, s.casting_time, "время накладывания", s.id), ru.desc, ru.higher ?? []),
  });
  seen.add(s.id);
}

for (const s of custom) {
  // Заклинание вошло в SRD 5.2 — берётся оттуда, своё описание больше не нужно.
  if (ids52.has(s.id)) continue;
  if (seen.has(s.id)) fail(`«${s.id}» есть и в SRD, и в custom.json`);
  checkClasses(s.id, s.classes);
  out.push({
    id: s.id,
    name: s.nameRu,
    nameEn: s.name,
    level: s.level,
    school: lookup(SCHOOLS, s.school, "школа", s.id),
    castingTime: lookup(CASTING_TIME, s.casting_time, "время накладывания", s.id),
    range: rangeRu(s),
    components: componentsRu(s.components, s.materialRu),
    duration: durationRu(s),
    ritual: s.ritual,
    concentration: s.concentration,
    classes: s.classes,
    desc: s.descRu,
    higher: s.higherRu ?? [],
    source: "custom",
    sourceNote: s.source,
    mech: mechOf(lookup(CASTING_TIME, s.casting_time, "время накладывания", s.id), s.descRu, s.higherRu ?? []),
  });
  seen.add(s.id);
}

// Старые переводы SRD 5.1 для заклинаний, вошедших в 5.2, больше не используются.
for (const id of Object.keys(texts)) if (!seen.has(id)) fail(`перевод для неизвестного заклинания «${id}»`);

out.sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));

const tsHeader = `// Сгенерировано scripts/build-spells.ts из data/spells — не править вручную.
// Заклинания SRD 5.2.1 (и 5.1 для старых листов) © Wizards of the Coast LLC, лицензия CC-BY-4.0
// (https://creativecommons.org/licenses/by/4.0/); перевод на русский — проект dnd-game-ai.

import type { SpellData } from "./types.ts";

`;
const ts = `${tsHeader}export const SPELLS: SpellData[] = ${JSON.stringify(out, null, 1)};\n`;

function rsString(s: string): string {
  return JSON.stringify(s);
}

const rsLines = out.map((s) => {
  const classes = s.classes.length
    ? s.classes.map((c) => `C_${c.toUpperCase()}`).join(" | ")
    : "0";
  return `    SpellMeta { id: ${rsString(s.id)}, name: ${rsString(s.name)}, level: ${s.level}, ritual: ${s.ritual}, concentration: ${s.concentration}, classes: ${classes}, srd: ${s.source === "srd"}, mech: ${rsString(s.mech)} },`;
});

const rs = `//! Каталог заклинаний для проверок движка.
//!
//! Сгенерировано \`scripts/build-spells.ts\` из \`data/spells\` — не править вручную.
//! Заклинания SRD 5.2.1 (и 5.1 для старых листов) © Wizards of the Coast LLC, лицензия CC-BY-4.0.

use crate::spells::{
    SpellMeta, C_BARD, C_CLERIC, C_DRUID, C_PALADIN, C_RANGER, C_SORCERER, C_WARLOCK, C_WIZARD,
};

/// Все заклинания, отсортированы по ID.
#[rustfmt::skip]
pub(crate) static SPELLS: &[SpellMeta] = &[
${rsLines.join("\n")}
];
`;

const check = process.argv.includes("--check");
let stale = false;
for (const [path, content] of [
  [tsOut, ts],
  [rsOut, rs],
] as const) {
  const current = existsSync(path) ? readFileSync(path, "utf8") : "";
  if (current === content) continue;
  if (check) {
    console.error(`устарел ${path.slice(root.length + 1)} — запустите npm run spells`);
    stale = true;
  } else {
    writeFileSync(path, content);
  }
}
if (stale) process.exit(1);

console.log(`Заклинаний: ${out.length}`);
