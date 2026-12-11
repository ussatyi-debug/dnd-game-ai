// Мастер создания героя (правила 2024 года): черновик, выборы по шагам, итоговый лист.
//
// Черновик хранит только решения игрока. Всё остальное — доступные варианты, бонусы, хиты,
// ресурсы, лист для движка — вычисляется из черновика и данных правил, поэтому возврат к
// любому шагу безопасен: выборы, которые стали недоступны, просто не попадают в лист и
// подсвечиваются как незаполненные.

import { BACKGROUND_BY_ID, TOOL_CHOICE } from "../data/rules/backgrounds.ts";
import { CLASS_BY_ID, CLASSES } from "../data/rules/classes/index.ts";
import {
  ABILITIES,
  ABILITY_SHORT,
  ARMOR_BY_NAME,
  ARTISAN_TOOLS,
  GAMING_SETS,
  MASTERY,
  modifier,
  MUSICAL_INSTRUMENTS,
  POINT_BUY_COST,
  POINT_BUY_TOTAL,
  proficiencyBonus,
  RARE_LANGUAGES,
  SKILL_NAME,
  SKILLS,
  STANDARD_LANGUAGES,
  WEAPONS,
  XP_THRESHOLDS,
} from "../data/rules/common.ts";
import { FEAT_BY_ID, FEATS } from "../data/rules/feats.ts";
import {
  ARMOR_BEST,
  ARMOR_UPGRADE_T2,
  COMMON_BY_CLASS,
  KIT_ITEM_BY_ID,
  UNCOMMON_BY_CLASS,
  type KitItem,
} from "../data/rules/kits.ts";
import { SPECIES_BY_ID } from "../data/rules/species.ts";
import type {
  AbilityId,
  Choice,
  ClassData,
  FeatData,
  Feature,
  ResourceRule,
  SkillId,
  SpeciesData,
  SpellcastingRule,
  SubclassData,
  WeaponData,
} from "../data/rules/types";
import { SPELL_BY_ID, SPELLS, type SpellData } from "../data/spells/index.ts";
import type { HeroSpec, SpecCaster, SpecFeature, SpecGranted, SpecSkill, SpellClassId } from "./heroSpec";

// ───────────────────────────── черновик ─────────────────────────────

export const STEPS = [
  { id: "species", title: "Вид" },
  { id: "background", title: "Предыстория" },
  { id: "class", title: "Класс" },
  { id: "feats", title: "Таланты" },
  { id: "spells", title: "Заклинания" },
  { id: "abilities", title: "Характеристики" },
  { id: "details", title: "Личность" },
  { id: "sheet", title: "Лист героя" },
] as const;
export type StepId = (typeof STEPS)[number]["id"];

/** Ступени начала игры: уровни и день кампании, в который появляется герой. */
export const TIERS = [
  { id: 1, label: "Уровни 1–3", levels: [1, 2, 3], days: [15, 35] as [number, number] | null },
  { id: 2, label: "Уровни 4–6", levels: [4, 5, 6], days: [36, 60] as [number, number] | null },
  { id: 3, label: "Уровни 7–9", levels: [7, 8, 9], days: [60, 80] as [number, number] | null },
] as const;

/** День «актуального времени» для ступени 7–9. */
export const CURRENT_DAY = 87;

/** Пол героя (для портрета). */
export type Gender = "m" | "f";

/** Ключ портрета: `elf-f`. */
export function portraitKey(species: string, gender: Gender): string {
  return `${species}-${gender}`;
}

export type AbilityMethod = "point" | "roll";
export type HpMode = "average" | "roll" | "manual";

export interface Draft {
  version: 1;
  tier: 1 | 2 | 3;
  level: number;
  speciesId: string | null;
  backgroundId: string | null;
  classId: string | null;
  /** Все выборы по ключам (навыки, варианты, таланты, заклинания). */
  picks: Record<string, string[]>;
  abilityMethod: AbilityMethod;
  base: Record<AbilityId, number>;
  /** Результаты бросков 4d6 (метод «бросок»), ещё не расставленные. */
  rolled: number[];
  hpMode: HpMode;
  /** Значения костей хитов после 1 уровня (бросок или ручной ввод). */
  hpRolls: number[];
  name: string;
  gender: Gender;
  alignment: string;
  appearance: string;
  /** Уровень, на котором герой получил стартовый набор (после повышения набор не меняется). */
  kitLevel?: number;
}

const EIGHTS: Record<AbilityId, number> = {
  strength: 8,
  dexterity: 8,
  constitution: 8,
  intelligence: 8,
  wisdom: 8,
  charisma: 8,
};

export function newDraft(): Draft {
  return {
    version: 1,
    tier: 1,
    level: 1,
    speciesId: null,
    backgroundId: null,
    classId: null,
    picks: {},
    abilityMethod: "point",
    base: { ...EIGHTS },
    rolled: [],
    hpMode: "average",
    hpRolls: [],
    name: "",
    gender: "m",
    alignment: "",
    appearance: "",
  };
}

export const pick = (d: Draft, key: string): string[] => d.picks[key] ?? [];
const one = (d: Draft, key: string): string | undefined => pick(d, key)[0];

// ───────────────────────────── основа ─────────────────────────────

export interface Resolved {
  level: number;
  pb: number;
  species: SpeciesData | null;
  lineageId: string | undefined;
  cls: ClassData | null;
  subclass: SubclassData | null;
  bgName: string;
}

export function resolve(d: Draft): Resolved {
  const species = d.speciesId ? (SPECIES_BY_ID.get(d.speciesId) ?? null) : null;
  const cls = d.classId ? (CLASS_BY_ID.get(d.classId) ?? null) : null;
  const subId = one(d, "class.subclass");
  const subclass = cls && d.level >= cls.subclassLevel ? (cls.subclasses.find((s) => s.id === subId) ?? null) : null;
  const bg = d.backgroundId ? BACKGROUND_BY_ID.get(d.backgroundId) : undefined;
  return {
    level: d.level,
    pb: proficiencyBonus(d.level),
    species,
    lineageId: one(d, "species.lineage"),
    cls,
    subclass,
    bgName: bg?.name ?? "",
  };
}

/** Значение колонки таблицы класса на уровне: число или `null`. */
export function columnValue(cls: ClassData, column: string, level: number): string | null {
  const col = cls.columns.find((c) => c.name === column);
  const v = col?.values[level - 1];
  return v && v !== "—" ? v : null;
}

function columnNumber(cls: ClassData, column: string, level: number): number {
  const v = columnValue(cls, column, level);
  const n = v ? parseInt(v.replace(/[^\d-]/g, ""), 10) : 0;
  return Number.isFinite(n) ? n : 0;
}

// ───────────────────────────── таланты ─────────────────────────────

/** Слот таланта: стартовый (предыстория, человек) или на уровне класса. */
export interface FeatSlot {
  key: string;
  label: string;
  categories: FeatData["category"][];
  fixed?: string;
  level?: number;
}

export function featSlots(d: Draft): FeatSlot[] {
  const r = resolve(d);
  const slots: FeatSlot[] = [];
  const bg = d.backgroundId ? BACKGROUND_BY_ID.get(d.backgroundId) : undefined;
  if (bg) slots.push({ key: "bg.feat", label: `Стартовый талант (${bg.name})`, categories: ["origin"], fixed: bg.feat });
  if (r.species?.id === "human") slots.push({ key: "species.feat", label: "Разносторонность (человек)", categories: ["origin"] });
  if (r.cls) {
    const all = [...r.cls.features, ...(r.subclass?.features ?? [])].filter((f) => f.level <= r.level);
    for (const f of all) {
      for (const c of f.choices ?? []) {
        if (c.kind !== "feat") continue;
        const categories = (c.from ?? ["general"]) as FeatData["category"][];
        slots.push({ key: c.id, label: categories.includes("fighting_style") ? f.name : `${f.name} (${f.level} ур.)`, categories, level: f.level });
      }
    }
    // «Уроки Первых» (воззвание колдуна): стартовый талант на выбор.
    if (r.cls.id === "warlock" && (d.picks["warlock.invocations"] ?? []).includes("lessons_of_the_first_ones")) {
      slots.push({ key: "warlock.lessons", label: "Уроки Первых", categories: ["origin"] });
    }
  }
  return slots;
}

/** Выбранный талант в слоте. */
export function slotFeat(d: Draft, slot: FeatSlot): FeatData | undefined {
  const id = slot.fixed ?? one(d, slot.key);
  return id ? FEAT_BY_ID.get(id) : undefined;
}

/** Таланты, которые можно взять в слот. */
export function featOptions(d: Draft, slot: FeatSlot): FeatData[] {
  const taken = new Set(
    featSlots(d)
      .filter((s) => s.key !== slot.key)
      .map((s) => slotFeat(d, s)?.id)
      .filter(Boolean),
  );
  return FEATS.filter((f) => {
    if (!slot.categories.includes(f.category)) return false;
    if (f.minLevel && d.level < f.minLevel) return false;
    if (f.id === "blessed_warrior" && d.classId !== "paladin") return false;
    if (f.id === "druidic_warrior" && d.classId !== "ranger") return false;
    if (taken.has(f.id) && !f.repeatable) return false;
    return true;
  });
}

/** Списки, по которым видна Посвящённость в магию в слоте. */
function magicInitiateList(d: Draft, slot: FeatSlot): string | undefined {
  const bg = d.backgroundId ? BACKGROUND_BY_ID.get(d.backgroundId) : undefined;
  if (slot.key === "bg.feat" && bg?.featNote) return bg.featNote;
  return one(d, `${slot.key}:magic_initiate.list`);
}

// ───────────────────────────── характеристики ─────────────────────────────

/**
 * Нераспределённые очки покупки характеристик (0.11.2: спутник прошёл шаг со всеми восьмёрками).
 * Только для нового героя и спутника: при повышении уровня характеристики старые.
 */
export function pointBuyLeftIssue(d: Draft): string | null {
  if (d.abilityMethod !== "point") return null;
  const left = POINT_BUY_TOTAL - pointsSpent(d.base);
  return left > 0 ? `Распределите все очки характеристик: осталось ${left} из ${POINT_BUY_TOTAL}` : null;
}

export function pointsSpent(base: Record<AbilityId, number>): number {
  return ABILITIES.reduce((sum, a) => sum + (POINT_BUY_COST[base[a.id]] ?? 99), 0);
}

/** Бросок 4d6 с отбрасыванием меньшего. */
export function roll4d6(random: () => number = Math.random): number {
  const dice = Array.from({ length: 4 }, () => 1 + Math.floor(random() * 6)).sort((a, b) => a - b);
  return (dice[1] ?? 0) + (dice[2] ?? 0) + (dice[3] ?? 0);
}

/** Прибавки к характеристикам: предыстория и таланты. */
export function abilityBonuses(d: Draft): { ability: AbilityId; value: number; source: string; cap?: number }[] {
  const out: { ability: AbilityId; value: number; source: string; cap?: number }[] = [];
  const bg = d.backgroundId ? BACKGROUND_BY_ID.get(d.backgroundId) : undefined;
  if (bg) {
    if (one(d, "bg.mode") === "1-1-1") {
      for (const a of bg.abilities) out.push({ ability: a, value: 1, source: bg.name });
    } else {
      const p2 = one(d, "bg.plus2") as AbilityId | undefined;
      const p1 = one(d, "bg.plus1") as AbilityId | undefined;
      if (p2 && bg.abilities.includes(p2)) out.push({ ability: p2, value: 2, source: bg.name });
      if (p1 && p1 !== p2 && bg.abilities.includes(p1)) out.push({ ability: p1, value: 1, source: bg.name });
    }
  }
  for (const slot of featSlots(d)) {
    const feat = slotFeat(d, slot);
    if (!feat?.abilityIncrease) continue;
    const chosen = pick(d, `${slot.key}:abilities`) as AbilityId[];
    if (feat.id === "ability_score_improvement") {
      for (const a of chosen.slice(0, 2)) out.push({ ability: a, value: 1, source: feat.name });
    } else {
      const a = chosen[0] ?? (feat.abilityIncrease.length === 1 ? feat.abilityIncrease[0] : undefined);
      // Эпический дар поднимает характеристику до 30 (правила 2024 года).
      const cap = feat.category === "epic" ? 30 : undefined;
      if (a && feat.abilityIncrease.includes(a)) out.push({ ability: a, value: 1, source: feat.name, ...(cap ? { cap } : {}) });
    }
  }
  return out;
}

export function finalAbilities(d: Draft): Record<AbilityId, number> {
  const scores = { ...d.base };
  for (const b of abilityBonuses(d)) scores[b.ability] = Math.min(b.cap ?? 20, scores[b.ability] + b.value);
  return scores;
}

// ───────────────────────────── выборы ─────────────────────────────

export interface ChoiceOption {
  id: string;
  name: string;
  text?: string;
  /** Уже есть из другого источника — выбрать нельзя. */
  disabled?: boolean;
  /** Подпись: «есть · Мудрец». */
  note?: string;
}

/** Язык своего вида (отмечается по умолчанию на шаге «Личность»). */
export const SPECIES_LANGUAGE: Record<string, string> = {
  dwarf: "Дварфийский",
  elf: "Эльфийский",
  gnome: "Гномий",
  halfling: "Язык полуросликов",
  orc: "Орочий",
  dragonborn: "Драконий",
  goliath: "Великаний",
};

/** Выбор, который нужно сделать на шаге. */
export interface ChoiceSlot {
  key: string;
  label: string;
  source: string;
  count: number;
  options: ChoiceOption[];
  step: StepId;
}

const skillOptions = (from?: SkillId[] | string[]): ChoiceOption[] =>
  SKILLS.filter((s) => !from || from.length === 0 || (from as string[]).includes(s.id)).map((s) => ({ id: s.id, name: s.name }));

function toolOptions(from?: string[]): ChoiceOption[] {
  const lists: Record<string, string[]> = { artisan: ARTISAN_TOOLS, instrument: MUSICAL_INSTRUMENTS, gaming: GAMING_SETS };
  const names = (from ?? ["artisan", "instrument", "gaming"]).flatMap((k) => lists[k] ?? []);
  return names.map((n) => ({ id: n, name: n }));
}

function weaponOptions(cls: ClassData): ChoiceOption[] {
  return WEAPONS.filter((w) => canUseWeapon(cls, w)).map((w) => ({
    id: w.id,
    name: w.name,
    text: `${MASTERY[w.mastery]?.name ?? w.mastery}: ${MASTERY[w.mastery]?.text ?? ""}`,
  }));
}

function canUseWeapon(cls: ClassData, w: WeaponData): boolean {
  if (cls.weaponTraining.includes("martial")) return true;
  if (w.category === "simple") return cls.weaponTraining.includes("simple");
  if (cls.weaponTraining.includes("martial_finesse_light")) {
    return w.properties.includes("фехтовальное") || w.properties.includes("лёгкое");
  }
  return false;
}

/** Значение по уровням: старшая из пройденных ступеней ([уровень, значение]). */
export function byLevel(steps: [number, number][], level: number): number {
  let v = 0;
  for (const [at, value] of steps) if (level >= at) v = value;
  return v;
}

/** Выборы из правил (вид, предыстория, класс, таланты) без заклинаний. */
function ruleChoice(d: Draft, c: Choice, key: string, source: string, step: StepId): ChoiceSlot {
  const r = resolve(d);
  let count = c.count;
  if (c.column && r.cls) count = columnNumber(r.cls, c.column, d.level);
  if (c.byLevel) count = byLevel(c.byLevel, d.level);
  let options: ChoiceOption[] = [];
  switch (c.kind) {
    case "skill":
      options = skillOptions(c.from);
      break;
    case "expertise":
      options = skillOptions(c.from);
      break;
    case "tool":
      options = toolOptions(c.from);
      break;
    case "language":
      options = [...STANDARD_LANGUAGES, ...RARE_LANGUAGES].map((n) => ({ id: n, name: n }));
      break;
    case "weapon_mastery":
      options = r.cls ? weaponOptions(r.cls) : [];
      break;
    case "option": {
      // Требование другого варианта (воззвания колдуна: «Жаждущий клинок» — после «Договора клинка»).
      const chosen = new Set(d.picks[key] ?? []);
      const nameOf = (id: string) => (c.options ?? []).find((o) => o.id === id)?.name ?? id;
      options = (c.options ?? [])
        .filter((o) => !o.minLevel || d.level >= o.minLevel)
        .map((o) =>
          o.requires && !chosen.has(o.requires)
            ? { id: o.id, name: o.name, text: o.text, disabled: true, note: `нужно: ${nameOf(o.requires)}` }
            : { id: o.id, name: o.name, text: o.text },
        );
      break;
    }
    default:
      break;
  }
  return { key, label: c.label, source, count, options, step };
}

/** Все выборы черновика, кроме заклинаний и ячеек талантов. */
export function choiceSlots(d: Draft): ChoiceSlot[] {
  const r = resolve(d);
  const out: ChoiceSlot[] = [];
  if (r.species) {
    for (const c of r.species.choices ?? []) out.push(ruleChoice(d, c, c.id, r.species.name, "species"));
    if (r.species.size.includes(" или ")) {
      out.push({
        key: "species.size",
        label: "Размер",
        source: r.species.name,
        count: 1,
        options: r.species.size.split(" или ").map((n) => ({ id: n, name: n })),
        step: "species",
      });
    }
  }
  if (r.cls) {
    out.push({
      key: "class.skills",
      label: "Навыки класса",
      source: r.cls.name,
      count: r.cls.skills.count,
      options: skillOptions(r.cls.skills.from === "any" ? undefined : r.cls.skills.from),
      step: "class",
    });
    const features = [...r.cls.features, ...(r.subclass?.features ?? [])].filter((f) => f.level <= d.level);
    for (const f of features) {
      for (const c of f.choices ?? []) {
        if (c.kind === "feat") continue;
        out.push(ruleChoice(d, c, c.id, `${f.name} (${f.level} ур.)`, "class"));
      }
    }
  }
  if (r.cls?.id === "monk") {
    // Монах: владение одним инструментом ремесленника или музыкальным инструментом (он же — в наборе).
    out.push({
      key: "monk.tool",
      label: "Инструмент (ремесленника или музыкальный)",
      source: r.cls.name,
      count: 1,
      options: [...ARTISAN_TOOLS, ...MUSICAL_INSTRUMENTS].map((n) => ({ id: n, name: n })),
      step: "class",
    });
  }
  out.push(...classExtraSlots(d));
  if (r.cls) out.push(...kitSlots(d, r.cls));
  for (const slot of featSlots(d)) {
    const feat = slotFeat(d, slot);
    if (!feat) continue;
    for (const c of feat.choices ?? []) {
      if (feat.id === "magic_initiate" && slot.key === "bg.feat" && magicInitiateList(d, slot)) continue;
      out.push(ruleChoice(d, c, `${slot.key}:${c.id}`, feat.name, slot.key.startsWith("bg.") ? "background" : "feats"));
    }
  }
  out.push({
    key: "lang.choice",
    label: "Языки (кроме Общего)",
    source: "Происхождение",
    count: 2,
    options: STANDARD_LANGUAGES.map((n) => ({ id: n, name: n })),
    step: "details",
  });
  // Навык, уже полученный раньше (предыстория, вид, предыдущий выбор), повторно не выбирается:
  // по правилам 2024 года двойное владение не даёт экспертизы.
  markKnownSkills(d, out);
  // Экспертиза — только в навыках, которыми герой уже владеет.
  const proficient = new Set(skillProficiencies(d, false).map((s) => s.skill));
  for (const slot of out) {
    if (slot.key.includes("expertise") || slot.key === "wizard.scholar") {
      slot.options = slot.options.filter((o) => proficient.has(o.id as SkillId));
    }
  }
  return out;
}

/** Формы дикого облика (звери): ПО и полёт ограничены уровнем друида. */
const WILD_SHAPES: { id: string; name: string; cr: number; fly?: boolean }[] = [
  { id: "cat", name: "Кошка (ПО 0)", cr: 0 },
  { id: "rat", name: "Крыса (ПО 0)", cr: 0 },
  { id: "hawk", name: "Ястреб (ПО 0, полёт)", cr: 0, fly: true },
  { id: "bat", name: "Летучая мышь (ПО 0, полёт)", cr: 0, fly: true },
  { id: "poisonous_snake", name: "Ядовитая змея (ПО 1/8)", cr: 0.125 },
  { id: "mastiff", name: "Мастиф (ПО 1/8)", cr: 0.125 },
  { id: "wolf", name: "Волк (ПО 1/4)", cr: 0.25 },
  { id: "panther", name: "Пантера (ПО 1/4)", cr: 0.25 },
  { id: "riding_horse", name: "Ездовая лошадь (ПО 1/4)", cr: 0.25 },
  { id: "giant_lizard", name: "Гигантская ящерица (ПО 1/4)", cr: 0.25 },
  { id: "giant_owl", name: "Гигантская сова (ПО 1/4, полёт)", cr: 0.25, fly: true },
  { id: "black_bear", name: "Чёрный медведь (ПО 1/2)", cr: 0.5 },
  { id: "crocodile", name: "Крокодил (ПО 1/2)", cr: 0.5 },
  { id: "ape", name: "Обезьяна (ПО 1/2)", cr: 0.5 },
  { id: "brown_bear", name: "Бурый медведь (ПО 1)", cr: 1 },
  { id: "dire_wolf", name: "Лютый волк (ПО 1)", cr: 1 },
  { id: "giant_spider", name: "Гигантский паук (ПО 1)", cr: 1 },
  { id: "giant_eagle", name: "Гигантский орёл (ПО 1, полёт)", cr: 1, fly: true },
];

/** Заговоры героя из всех выборов заклинаний. */
function chosenCantrips(d: Draft): SpellData[] {
  const ids = Object.entries(d.picks)
    .filter(([k]) => k.startsWith("spells."))
    .flatMap(([, v]) => v);
  return ids.map((id) => SPELL_BY_ID.get(id)).filter((s): s is SpellData => s !== undefined && s.level === 0);
}

/**
 * Выборы классов сверх таблицы: Книга теней и цели воззваний колдуна, заклинания
 * Воплотителя, формы дикого облика друида.
 */
function classExtraSlots(d: Draft): ChoiceSlot[] {
  const r = resolve(d);
  const out: ChoiceSlot[] = [];
  if (!r.cls) return out;
  const asOptions = (list: SpellData[]) => list.map((sp) => ({ id: sp.id, name: sp.name, text: `${levelLabelOf(sp.level)} · ${sp.school}` }));
  if (r.cls.id === "warlock") {
    const inv = new Set(d.picks["warlock.invocations"] ?? []);
    if (inv.has("pact_of_the_tome")) {
      out.push({
        key: "warlock.tome.cantrips",
        label: "Книга теней: заговоры",
        source: "Договор гримуара",
        count: 3,
        options: asOptions(SPELLS.filter((sp) => sp.level === 0)),
        step: "class",
      });
      out.push({
        key: "warlock.tome.rituals",
        label: "Книга теней: ритуалы 1 круга",
        source: "Договор гримуара",
        count: 2,
        options: asOptions(SPELLS.filter((sp) => sp.level === 1 && sp.ritual)),
        step: "class",
      });
    }
    const damaging = chosenCantrips(d).filter((sp) => sp.classes.includes("warlock") && /урон/.test(sp.desc.join(" ")));
    for (const [id, name] of [
      ["agonizing_blast", "Мучительный взрыв"],
      ["eldritch_spear", "Мистическое копьё"],
      ["repelling_blast", "Отталкивающий взрыв"],
    ] as const) {
      if (!inv.has(id)) continue;
      out.push({ key: `warlock.${id}.cantrip`, label: `${name}: заговор`, source: "Воззвание", count: 1, options: asOptions(damaging), step: "spells" });
    }
  }
  if (r.subclass?.id === "evoker" && d.level >= 3) {
    // «Знаток Воплощения»: два заклинания школы Воплощения в книгу бесплатно (круг — по ячейкам).
    const maxLevel = d.level >= 5 ? 3 : 2;
    out.push({
      key: "evoker.savant",
      label: "Знаток Воплощения: заклинания в книгу",
      source: "Воплотитель",
      count: 2,
      options: asOptions(SPELLS.filter((sp) => sp.classes.includes("wizard") && sp.school === "Воплощение" && sp.level >= 1 && sp.level <= maxLevel)),
      step: "spells",
    });
  }
  if (r.cls.id === "druid" && d.level >= 2) {
    const maxCr = d.level >= 8 ? 1 : d.level >= 4 ? 0.5 : 0.25;
    const count = d.level >= 8 ? 8 : d.level >= 4 ? 6 : 4;
    out.push({
      key: "druid.wild_forms",
      label: "Дикий облик: известные формы",
      source: "Друид",
      count,
      options: WILD_SHAPES.filter((b) => b.cr <= maxCr && (!b.fly || d.level >= 8)).map((b) => ({ id: b.id, name: b.name })),
      step: "class",
    });
  }
  return out;
}

const levelLabelOf = (level: number) => (level === 0 ? "заговор" : `${level} круг`);

/** Выбор магических предметов стартового набора (ступени 4–6 и 7–9). */
function kitSlots(d: Draft, cls: ClassData): ChoiceSlot[] {
  const tier = tierOf(d.kitLevel ?? d.level);
  if (tier === 1) return [];
  const items = classItems(d);
  const hasArmor = items.some((i) => {
    const a = ARMOR_BY_NAME.get(i);
    return a !== undefined && a.type !== "shield";
  });
  const hasShield = items.includes("Щит");
  const weapons = kitWeapons(d);
  const fits = (item: KitItem) =>
    (item.needs !== "armor" || hasArmor) && (item.needs !== "shield" || hasShield) && (!item.needsWeapon || weapons.length > 0);
  const toOption = (item: KitItem): ChoiceOption => ({
    id: item.id,
    name: item.name,
    text: `${item.text}${item.attunement ? " Требует настройки." : ""}`,
  });
  const out: ChoiceSlot[] = [];
  const common = (COMMON_BY_CLASS[cls.id] ?? [])
    .map((id) => KIT_ITEM_BY_ID.get(id))
    .filter((x): x is KitItem => Boolean(x) && fits(x as KitItem));
  out.push({ key: "kit.common", label: "Простой магический предмет", source: "Стартовый набор", count: 1, options: common.map(toOption), step: "class" });
  if (tier === 3) {
    const uncommon = [...(UNCOMMON_BY_CLASS[cls.id] ?? []), "bag_of_holding"]
      .map((id) => KIT_ITEM_BY_ID.get(id))
      .filter((x): x is KitItem => Boolean(x) && fits(x as KitItem));
    out.push({ key: "kit.uncommon", label: "Необычный магический предмет", source: "Стартовый набор", count: 1, options: uncommon.map(toOption), step: "class" });
  }
  for (const item of kitMagicItems(d)) {
    if (!item.needsWeapon) continue;
    out.push({
      key: `kit.weapon.${item.id}`,
      label: `${item.name}: какое оружие`,
      source: "Стартовый набор",
      count: 1,
      options: weapons.map((w) => ({ id: w.id, name: w.name })),
      step: "class",
    });
  }
  return out;
}

function markKnownSkills(d: Draft, slots: ChoiceSlot[]): void {
  const bg = d.backgroundId ? BACKGROUND_BY_ID.get(d.backgroundId) : undefined;
  const known = new Map<string, string>();
  if (bg) for (const s of bg.skills) known.set(s, bg.name);
  const isSkill = (c: ChoiceSlot) =>
    c.options.length > 0 && c.options.every((o) => SKILL_NAME[o.id as SkillId] !== undefined) && !c.key.includes("expertise") && c.key !== "wizard.scholar";
  for (const slot of slots) {
    if (!isSkill(slot)) continue;
    slot.options = slot.options.map((o) => {
      const from = known.get(o.id);
      return from ? { ...o, disabled: true, note: `есть · ${from}` } : o;
    });
    for (const id of pick(d, slot.key)) if (!known.has(id)) known.set(id, slot.source);
  }
}

/** Выбранные варианты, которые ещё доступны (не стали «уже есть» после смены других шагов). */
export function validPicks(d: Draft, slot: ChoiceSlot): string[] {
  return pick(d, slot.key).filter((id) => !slot.options.find((o) => o.id === id)?.disabled);
}

// ───────────────────────────── заклинания ─────────────────────────────

export interface SpellSlotChoice {
  key: string;
  label: string;
  count: number;
  options: SpellData[];
  /** Всегда подготовленные (подкласс, класс): в выбор и в лимит не входят (0.11.2). */
  always?: string[];
}

/** Всегда подготовленные заклинания класса и подкласса на уровне черновика (без «Магических
 *  тайн» — их выбирает игрок). Места в подготовке не занимают. */
export function classAlwaysSpells(d: Draft): string[] {
  const r = resolve(d);
  const cls = r.cls;
  if (!cls) return [];
  const always: string[] = [];
  const sub = r.subclass;
  for (const [lvl, list] of Object.entries(sub?.spells ?? {})) if (Number(lvl) <= d.level) always.push(...list);
  if (sub?.spellsByOption) {
    const opt = one(d, sub.spellsByOption.choice);
    for (const [lvl, list] of Object.entries(opt ? (sub.spellsByOption.spells[opt] ?? {}) : {}))
      if (Number(lvl) <= d.level) always.push(...list);
  }
  if (cls.id === "paladin" && d.level >= 2) always.push("divine-smite");
  if (cls.id === "paladin" && d.level >= 5) always.push("find-steed");
  if (cls.id === "ranger") always.push("hunters-mark");
  if (cls.id === "druid") always.push("speak-with-animals");
  return [...new Set(always)];
}

/** Убирает из выбранных к подготовке всегда подготовленные (старые черновики их выбирали). */
export function dropAlwaysPicks(d: Draft): void {
  const always = new Set(classAlwaysSpells(d));
  const list = pick(d, "spells.list");
  if (list.some((id) => always.has(id))) d.picks["spells.list"] = list.filter((id) => !always.has(id));
}

/** Магия героя: класса или подкласса (Мистический рыцарь, Мистический ловкач). */
export function castingOf(r: Pick<Resolved, "cls" | "subclass">): SpellcastingRule | undefined {
  return r.cls?.spellcasting ?? r.subclass?.spellcasting;
}

/** Наибольший круг заклинаний на уровне класса. */
export function maxSpellLevel(sc: SpellcastingRule | undefined, level: number): number {
  if (!sc) return 0;
  if (sc.progression === "full") return Math.min(9, Math.ceil(level / 2));
  if (sc.progression === "half") return Math.min(5, Math.ceil(level / 4));
  if (sc.progression === "third") return level < 3 ? 0 : level < 7 ? 1 : level < 13 ? 2 : level < 19 ? 3 : 4;
  return Math.min(5, Math.ceil(level / 2));
}

const onList = (s: SpellData, list: string) => s.classes.includes(list);

export function spellChoices(d: Draft): SpellSlotChoice[] {
  const r = resolve(d);
  const out: SpellSlotChoice[] = [];
  const sc = castingOf(r);
  if (r.cls && sc) {
    const maxLevel = maxSpellLevel(sc, d.level);
    let cantrips = sc.cantrips[d.level - 1] ?? 0;
    const order = one(d, "cleric.order") ?? one(d, "druid.order");
    if (order === "thaumaturge" || order === "magician") cantrips += 1;
    const lists = [sc.spellClass];
    if (r.cls.id === "bard" && d.level >= 10) lists.push("cleric", "druid", "wizard");
    if (cantrips > 0) {
      out.push({
        key: "spells.cantrips",
        label: "Заговоры",
        count: cantrips,
        options: SPELLS.filter((s) => s.level === 0 && onList(s, sc.spellClass)),
      });
    }
    const always = new Set(classAlwaysSpells(d));
    const leveled = SPELLS.filter(
      (s) => s.level >= 1 && s.level <= maxLevel && lists.some((l) => onList(s, l)) && !always.has(s.id),
    );
    const alwaysNames = [...always].filter((id) => SPELL_BY_ID.has(id));
    const count = sc.prepared[d.level - 1] ?? 0;
    if (sc.preparation === "spellbook") {
      const book = columnNumber(r.cls, "Заклинаний в книге", d.level);
      out.push({ key: "spells.book", label: "Книга заклинаний", count: book, options: leveled });
      const inBook = new Set(pick(d, "spells.book"));
      out.push({
        key: "spells.list",
        label: "Подготовленные заклинания",
        count,
        options: leveled.filter((s) => inBook.has(s.id)),
        always: alwaysNames,
      });
    } else {
      out.push({
        key: "spells.list",
        label: sc.preparation === "known" ? "Известные заклинания" : "Подготовленные заклинания",
        count,
        options: leveled,
        always: alwaysNames,
      });
    }
    if (r.cls.id === "warlock") {
      for (const [lvl, circle] of [
        [11, 6],
        [13, 7],
        [15, 8],
      ] as const) {
        if (d.level < lvl) continue;
        out.push({
          key: `spells.arcanum.${circle}`,
          label: `Таинственный арканум (${circle} круг)`,
          count: 1,
          options: SPELLS.filter((s) => s.level === circle && onList(s, "warlock")),
        });
      }
    }
    if (r.subclass?.id === "lore" && d.level >= 6) {
      out.push({
        key: "spells.lore",
        label: "Магические открытия",
        count: 2,
        options: SPELLS.filter(
          (s) => s.level <= maxLevel && ["cleric", "druid", "wizard"].some((l) => onList(s, l)),
        ),
      });
    }
  }
  for (const slot of featSlots(d)) {
    const feat = slotFeat(d, slot);
    if (!feat) continue;
    if (feat.id === "magic_initiate") {
      const list = magicInitiateList(d, slot);
      if (!list) continue;
      out.push({
        key: `${slot.key}:mi.cantrips`,
        label: `${feat.name}: заговоры`,
        count: 2,
        options: SPELLS.filter((s) => s.level === 0 && onList(s, list)),
      });
      out.push({
        key: `${slot.key}:mi.spell`,
        label: `${feat.name}: заклинание 1 круга`,
        count: 1,
        options: SPELLS.filter((s) => s.level === 1 && onList(s, list)),
      });
    }
    const touched: Record<string, string[]> = {
      fey_touched: ["Прорицание", "Очарование"],
      shadow_touched: ["Иллюзия", "Некромантия"],
    };
    const schools = touched[feat.id];
    if (schools) {
      out.push({
        key: `${slot.key}:touched.spell`,
        label: `${feat.name}: заклинание 1 круга`,
        count: 1,
        options: SPELLS.filter((s) => s.level === 1 && schools.includes(s.school)),
      });
    }
  }
  return out;
}

// ───────────────────────────── владения ─────────────────────────────

/** Навыки героя; `withExpertise = false` — без экспертизы (для выбора экспертизы). */
export function skillProficiencies(d: Draft, withExpertise = true): SpecSkill[] {
  const r = resolve(d);
  const map = new Map<SkillId, SpecSkill>();
  const add = (skill: string, source: string) => {
    if (!SKILL_NAME[skill as SkillId] || map.has(skill as SkillId)) return;
    map.set(skill as SkillId, { skill: skill as SkillId, proficiency: "proficient", source, bonuses: [], advantage: [] });
  };
  const bg = d.backgroundId ? BACKGROUND_BY_ID.get(d.backgroundId) : undefined;
  if (bg) for (const s of bg.skills) add(s, bg.name);
  if (r.species) for (const c of r.species.choices ?? []) for (const s of pick(d, c.id)) add(s, r.species.name);
  if (r.cls) {
    for (const s of pick(d, "class.skills")) add(s, r.cls.name);
    for (const f of [...r.cls.features, ...(r.subclass?.features ?? [])]) {
      if (f.level > d.level) continue;
      for (const c of f.choices ?? []) if (c.kind === "skill") for (const s of pick(d, c.id)) add(s, f.name);
    }
    for (const s of r.subclass?.grants?.skills ?? []) add(s, r.subclass!.name);
  }
  for (const slot of featSlots(d)) {
    const feat = slotFeat(d, slot);
    for (const c of feat?.choices ?? []) {
      if (c.kind === "skill") for (const s of pick(d, `${slot.key}:${c.id}`)) add(s, feat!.name);
    }
  }
  if (withExpertise && r.cls) {
    for (const f of r.cls.features) {
      if (f.level > d.level) continue;
      for (const c of f.choices ?? []) {
        if (c.kind !== "expertise") continue;
        for (const s of pick(d, c.id)) {
          const e = map.get(s as SkillId);
          if (e) e.proficiency = "expertise";
        }
      }
    }
  }
  if (withExpertise) {
    // Экспертиза из талантов («Эксперт навыков»).
    for (const slot of featSlots(d)) {
      for (const c of slotFeat(d, slot)?.choices ?? []) {
        if (c.kind !== "expertise") continue;
        for (const s of pick(d, `${slot.key}:${c.id}`)) {
          const e = map.get(s as SkillId);
          if (e) e.proficiency = "expertise";
        }
      }
    }
  }
  return [...map.values()];
}

/** Языки героя. */
export function languages(d: Draft): string[] {
  const r = resolve(d);
  const set = new Set<string>(["Общий", ...pick(d, "lang.choice")]);
  if (r.cls?.id === "rogue") {
    set.add("Воровской жаргон");
    for (const l of pick(d, "rogue.language")) set.add(l);
  }
  if (r.cls?.id === "druid") set.add("Друидский");
  if (r.cls?.id === "ranger" && d.level >= 2) for (const l of pick(d, "ranger.languages")) set.add(l);
  return [...set];
}

function tools(d: Draft): string[] {
  const r = resolve(d);
  const set = new Set<string>();
  const bg = d.backgroundId ? BACKGROUND_BY_ID.get(d.backgroundId) : undefined;
  if (bg) set.add(TOOL_CHOICE[bg.tool] ? (one(d, "bg.tool") ?? "") : bg.tool);
  if (r.cls?.id === "rogue") set.add("Воровские инструменты");
  if (r.cls?.id === "druid") set.add("Набор травника");
  for (const t of pick(d, "monk.tool")) set.add(t);
  for (const t of pick(d, "bard.instruments")) set.add(t);
  for (const f of [...(r.cls?.features ?? []), ...(r.subclass?.features ?? [])]) {
    if (f.level > d.level) continue;
    for (const c of f.choices ?? []) if (c.kind === "tool") for (const t of pick(d, c.id)) set.add(t);
  }
  for (const t of r.subclass?.grants?.tools ?? []) set.add(t);
  for (const slot of featSlots(d)) {
    const feat = slotFeat(d, slot);
    for (const c of feat?.choices ?? []) if (c.kind === "tool") for (const t of pick(d, `${slot.key}:${c.id}`)) set.add(t);
  }
  set.delete("");
  return [...set];
}

// ───────────────────────────── снаряжение ─────────────────────────────

const AMMO = /стрел|болт|игл|снаряд/;
const ALIASES: [RegExp, string][] = [
  [/ручн\S* топор/, "handaxe"],
  [/метательн\S* копь/, "javelin"],
  [/кинжал/, "dagger"],
  [/^копь/, "spear"],
];

/** Снаряжение пишут как «20 стрел» — в листе предмет должен называться «Стрелы». */
const PLURALS: [RegExp, string][] = [
  [/^стрел$/, "Стрелы"],
  [/^болтов$/, "Болты"],
  [/^дротиков$/, "Дротики"],
  [/^камней для пращи$/, "Камни для пращи"],
  [/^игл$/, "Иглы"],
  [/^факелов$/, "Факелы"],
  [/^свечей$/, "Свечи"],
  [/^дней(?: )?(.*)$/, "Припасы"],
];

/** «4 ручных топора» → количество и оружие (если это оружие). */
export function parseItem(text: string): { name: string; quantity: number; weapon?: WeaponData } {
  const m = /^(\d+)\s+(.+)$/.exec(text.trim());
  const quantity = m?.[1] ? parseInt(m[1], 10) : 1;
  const raw = m?.[2] ?? text.trim();
  // Название в листе — именительный падеж: «20 стрел» → «Стрелы ×20».
  const plural = m?.[1] ? PLURALS.find(([re]) => re.test(raw.toLowerCase())) : undefined;
  const name = plural ? plural[1] : raw;
  const lower = name.toLowerCase();
  let weapon = WEAPONS.find((w) => w.name.toLowerCase() === lower);
  if (!weapon && !AMMO.test(lower)) {
    const alias = ALIASES.find(([re]) => re.test(lower));
    if (alias) weapon = WEAPONS.find((w) => w.id === alias[1]);
  }
  return { name, quantity, weapon };
}

/** Ступень начала по уровню: 1 (1–3), 2 (4–6), 3 (7–9 и выше). */
export function tierOf(level: number): 1 | 2 | 3 {
  return level <= 3 ? 1 : level <= 6 ? 2 : 3;
}

/** Снаряжение класса (с улучшенной по ступени бронёй). */
export function classItems(d: Draft): string[] {
  const r = resolve(d);
  if (!r.cls || one(d, "equip.class") === "gold") return [];
  const tier = tierOf(d.kitLevel ?? d.level);
  return r.cls.equipment.items.map((i) => {
    if (i === "Инструменты или музыкальный инструмент") return one(d, "monk.tool") ?? i;
    const a = ARMOR_BY_NAME.get(i);
    if (!a || a.type === "shield" || tier === 1) return i;
    return tier === 2 ? (ARMOR_UPGRADE_T2[i] ?? i) : ARMOR_BEST[a.type];
  });
}

/** Оружие из набора класса (для «Оружие +1» и подобных предметов). */
export function kitWeapons(d: Draft): WeaponData[] {
  const out: WeaponData[] = [];
  for (const text of classItems(d)) {
    const w = parseItem(text).weapon;
    if (w && !out.some((x) => x.id === w.id)) out.push(w);
  }
  return out;
}

/** Выбранные магические предметы стартового набора. */
export function kitMagicItems(d: Draft): KitItem[] {
  const tier = tierOf(d.kitLevel ?? d.level);
  const ids = [...(tier >= 2 ? pick(d, "kit.common") : []), ...(tier >= 3 ? pick(d, "kit.uncommon") : [])];
  return ids.map((id) => KIT_ITEM_BY_ID.get(id)).filter((x): x is KitItem => Boolean(x));
}

/** Оружие, к которому привязан предмет набора (оружие +1, тронутое луной, рубин). */
export function kitWeaponFor(d: Draft, item: KitItem): WeaponData | undefined {
  const id = one(d, `kit.weapon.${item.id}`);
  return kitWeapons(d).find((w) => w.id === id);
}

/** Добавка ступени: зелья, предметы, золото. */
export function tierKit(d: Draft): { items: string[]; gold: number } {
  const tier = tierOf(d.kitLevel ?? d.level);
  const items: string[] = [];
  let gold = 0;
  if (tier === 1) {
    if (d.level >= 2) items.push("Зелье лечения");
    gold += 20 * (d.level - 1);
  } else if (tier === 2) {
    items.push("2 Зелье лечения");
    gold += 100 + 25 * d.level;
  } else {
    items.push("3 Зелье лечения", "Большое зелье лечения");
    gold += 300 + 50 * d.level;
  }
  for (const item of kitMagicItems(d)) {
    const weapon = item.needsWeapon ? kitWeaponFor(d, item) : undefined;
    items.push(weapon ? `${item.name} (${weapon.name})` : item.name);
  }
  return { items, gold };
}

export function equipment(d: Draft): { items: string[]; gold: number } {
  const r = resolve(d);
  const bg = d.backgroundId ? BACKGROUND_BY_ID.get(d.backgroundId) : undefined;
  const items: string[] = [...classItems(d)];
  let gold = 0;
  if (r.cls) gold += one(d, "equip.class") === "gold" ? r.cls.equipment.altGold : r.cls.equipment.gold;
  if (bg) {
    if (one(d, "equip.bg") === "gold") gold += bg.equipment.altGold;
    else {
      items.push(...bg.equipment.items.map((i) => (i === "Инструменты ремесленника" || i === "Музыкальный инструмент" || i === "Игровой набор" ? (one(d, "bg.tool") ?? i) : i)));
      gold += bg.equipment.gold;
    }
  }
  const kit = tierKit(d);
  return { items: [...items, ...kit.items], gold: gold + kit.gold };
}

// ───────────────────────────── итоговые числа ─────────────────────────────

export function averageHitDie(die: number): number {
  return die / 2 + 1;
}

export function hpValues(d: Draft): number[] {
  const r = resolve(d);
  const die = r.cls?.hitDie ?? 8;
  return Array.from({ length: Math.max(0, d.level - 1) }, (_, i) =>
    d.hpMode === "average" ? averageHitDie(die) : Math.min(die, Math.max(1, d.hpRolls[i] ?? averageHitDie(die))),
  );
}

export function hpPerLevelBonus(d: Draft): number {
  const r = resolve(d);
  let bonus = r.species?.hpPerLevel ?? 0;
  for (const slot of featSlots(d)) bonus += slotFeat(d, slot)?.effects?.hpPerLevel ?? 0;
  if (r.subclass?.id === "draconic") bonus += 1;
  return bonus;
}

export function maxHp(d: Draft): number {
  const r = resolve(d);
  const con = modifier(finalAbilities(d).constitution);
  const die = r.cls?.hitDie ?? 8;
  let total = Math.max(1, die + con);
  for (const v of hpValues(d)) total += Math.max(1, v + con);
  return total + hpPerLevelBonus(d) * d.level;
}

export function armorClass(d: Draft): { total: number; parts: { label: string; value: number }[] } {
  const r = resolve(d);
  const ab = finalAbilities(d);
  const dex = modifier(ab.dexterity);
  const { items } = equipment(d);
  const worn = items.map((i) => ARMOR_BY_NAME.get(i)).filter((a) => a && a.type !== "shield");
  const armor = worn.sort((a, b) => b!.ac - a!.ac)[0];
  const featTraining = armorTrainingFromFeats(d);
  const trained = (t: string) =>
    (r.cls?.armorTraining.includes(t as never) ?? false) ||
    featTraining.has(t) ||
    (r.subclass?.grants?.armor?.includes(t as never) ?? false);
  const shield = items.includes("Щит") && trained("shield") && r.cls?.id !== "monk";
  let parts: { label: string; value: number }[];
  if (armor && trained(armor.type)) {
    const dexPart = armor.dex === "all" ? dex : armor.dex === 2 ? Math.min(2, dex) : 0;
    parts = [{ label: armor.name, value: armor.ac }];
    if (dexPart) parts.push({ label: "ЛОВ", value: dexPart });
    const style = slotFeat(d, { key: "fighter.style", label: "", categories: ["fighting_style"] });
    const styles = featSlots(d).map((s) => slotFeat(d, s)?.id);
    if (styles.includes("defense") || style?.id === "defense") parts.push({ label: "Оборона", value: 1 });
  } else {
    parts = [{ label: "Без доспеха", value: 10 }];
    if (dex) parts.push({ label: "ЛОВ", value: dex });
    if (r.cls?.id === "barbarian") parts.push({ label: "ТЕЛ", value: modifier(ab.constitution) });
    if (r.cls?.id === "monk" && !items.includes("Щит")) parts.push({ label: "МДР", value: modifier(ab.wisdom) });
    if (r.subclass?.id === "draconic") parts.push({ label: "ХАР", value: modifier(ab.charisma) });
    const unarmored = r.subclass?.grants?.unarmoredAbility;
    if (unarmored && !items.includes("Щит")) {
      parts.push({ label: ABILITY_SHORT[unarmored], value: modifier(ab[unarmored]) });
    }
  }
  if (shield) parts.push({ label: "Щит", value: 2 });
  const magic = kitMagicItems(d);
  if (armor && trained(armor.type) && magic.some((m) => m.effect === "armor_plus1")) parts.push({ label: "Доспех +1", value: 1 });
  if (shield && magic.some((m) => m.effect === "shield_plus1")) parts.push({ label: "Щит +1", value: 1 });
  if (magic.some((m) => m.effect === "cloak_protection")) parts.push({ label: "Плащ защиты", value: 1 });
  parts = parts.filter((p) => p.value !== 0 || p.label === "Без доспеха");
  return { total: parts.reduce((s, p) => s + p.value, 0), parts };
}

export function speed(d: Draft): number {
  const r = resolve(d);
  let s = r.species?.speed ?? 30;
  if (r.species?.id === "elf" && r.lineageId === "wood") s = 35;
  if (r.cls?.id === "barbarian" && d.level >= 5) s += 10;
  if (r.cls?.id === "monk") s += columnNumber(r.cls, "Движение без доспехов", d.level);
  if (r.cls?.id === "ranger" && d.level >= 6) s += 10;
  for (const slot of featSlots(d)) s += slotFeat(d, slot)?.effects?.speed ?? 0;
  return s;
}

// ───────────────────────────── проверка шагов ─────────────────────────────

function countIssue(label: string, haveList: number | string[], need: number): string | null {
  const have = typeof haveList === "number" ? haveList : haveList.length;
  if (need <= 0) return null;
  if (have < need) return `${label}: выбрано ${have} из ${need}`;
  if (have > need) return `${label}: выбрано ${have}, нужно ${need}`;
  return null;
}

/** Что ещё не заполнено на шаге. Пустой список — шаг готов. */
export function stepIssues(d: Draft, step: StepId): string[] {
  const r = resolve(d);
  const issues: (string | null)[] = [];
  const slotIssues = (s: StepId) => {
    for (const c of choiceSlots(d).filter((x) => x.step === s)) {
      const need = Math.min(c.count, c.options.length);
      const free = c.options.filter((o) => !o.disabled).length;
      issues.push(countIssue(`${c.label} (${c.source})`, validPicks(d, c), Math.min(need, free)));
    }
  };
  switch (step) {
    case "species":
      if (!r.species) issues.push("Выберите вид");
      if (r.species?.lineage && !r.lineageId) issues.push(`Выберите: ${r.species.lineage.label}`);
      if (r.species?.lineage?.spellAbilityChoice && !one(d, "species.ability"))
        issues.push("Выберите заклинательную характеристику наследия");
      slotIssues("species");
      break;
    case "background": {
      const bg = d.backgroundId ? BACKGROUND_BY_ID.get(d.backgroundId) : undefined;
      if (!bg) {
        issues.push("Выберите предысторию");
        break;
      }
      if (one(d, "bg.mode") !== "1-1-1") {
        const p2 = one(d, "bg.plus2");
        const p1 = one(d, "bg.plus1");
        if (!p2 || !p1) issues.push("Распределите +2 и +1");
        else if (p1 === p2) issues.push("+2 и +1 — к разным характеристикам");
      }
      const toolLabel = TOOL_CHOICE[bg.tool];
      if (toolLabel && !one(d, "bg.tool")) issues.push(toolLabel);
      slotIssues("background");
      break;
    }
    case "class":
      if (!r.cls) {
        issues.push("Выберите класс");
        break;
      }
      if (d.level >= r.cls.subclassLevel && !r.subclass) issues.push("Выберите подкласс");
      slotIssues("class");
      break;
    case "feats":
      for (const slot of featSlots(d)) {
        if (slot.fixed) continue;
        const feat = slotFeat(d, slot);
        if (!feat) {
          issues.push(`${slot.label}: выберите талант`);
          continue;
        }
        if (feat.abilityIncrease && !(feat.abilityIncrease.length === 1)) {
          const need = feat.id === "ability_score_improvement" ? 2 : 1;
          issues.push(countIssue(`${feat.name}: характеристики`, pick(d, `${slot.key}:abilities`).length, need));
        }
      }
      slotIssues("feats");
      break;
    case "spells":
      for (const c of spellChoices(d)) {
        issues.push(countIssue(c.label, pick(d, c.key).length, Math.min(c.count, c.options.length)));
      }
      slotIssues("spells");
      for (const slot of featSlots(d)) {
        const feat = slotFeat(d, slot);
        const needsAbility = feat && ["magic_initiate"].includes(feat.id);
        if (needsAbility && !one(d, `${slot.key}:mi.ability`)) issues.push(`${feat!.name}: выберите характеристику`);
      }
      break;
    case "abilities":
      if (d.abilityMethod === "point") {
        const spent = pointsSpent(d.base);
        if (spent > POINT_BUY_TOTAL) issues.push(`Потрачено ${spent} очков из ${POINT_BUY_TOTAL}`);
        if (ABILITIES.some((a) => d.base[a.id] < 8 || d.base[a.id] > 15)) issues.push("При покупке значения — от 8 до 15");
      } else if (ABILITIES.some((a) => d.base[a.id] < 3 || d.base[a.id] > 18)) {
        issues.push("Распределите выпавшие значения по всем характеристикам");
      }
      break;
    case "details":
      if (!d.name.trim()) issues.push("Введите имя");
      if (!d.alignment) issues.push("Выберите мировоззрение");
      if (d.hpMode !== "average" && d.hpRolls.length < d.level - 1) issues.push("Задайте хиты за каждый уровень");
      slotIssues("details");
      break;
    case "sheet":
      for (const s of STEPS) if (s.id !== "sheet") issues.push(...stepIssues(d, s.id).map((x) => `${s.title}: ${x}`));
      break;
  }
  return issues.filter((x): x is string => Boolean(x));
}

// ───────────────────────────── лист для движка ─────────────────────────────

function resourceMax(rule: ResourceRule, d: Draft, cls: ClassData | null): number {
  const m = rule.max;
  let v = 0;
  if (m.value !== undefined) v = m.value;
  else if (m.byLevel) v = byLevel(m.byLevel, d.level);
  else if (m.column && cls) v = columnNumber(cls, m.column, d.level);
  else if (m.ability) v = modifier(finalAbilities(d)[m.ability]);
  else if (m.proficiency) v = proficiencyBonus(d.level);
  else if (m.perLevel) v = m.perLevel * d.level;
  return Math.max(v, m.min ?? 0);
}

const RECOVERY = { short: "short_rest", long: "long_rest", short_one: "one_on_short_rest" } as const;

const SPELL_CLASS_BY_ABILITY: Record<AbilityId, SpellClassId> = {
  strength: "wizard",
  dexterity: "wizard",
  constitution: "wizard",
  intelligence: "wizard",
  wisdom: "druid",
  charisma: "sorcerer",
};

function caster(partial: Partial<SpecCaster> & Pick<SpecCaster, "id" | "label" | "class" | "ability" | "level" | "progression" | "preparation">): SpecCaster {
  return {
    cantrips: [],
    max_cantrips: 0,
    known: [],
    max_known: null,
    max_prepared: null,
    prepared: [],
    always: [],
    always_source: "",
    expanded: [],
    expanded_source: "",
    item_bonus: 0,
    item_bonus_source: "",
    attack_item_bonus: 0,
    attack_item_bonus_source: "",
    dc_item_bonus: 0,
    dc_item_bonus_source: "",
    ...partial,
  };
}

export function slugify(name: string): string {
  const map: Record<string, string> = {
    а: "a", б: "b", в: "v", г: "g", д: "d", е: "e", ё: "e", ж: "zh", з: "z", и: "i", й: "y", к: "k", л: "l", м: "m",
    н: "n", о: "o", п: "p", р: "r", с: "s", т: "t", у: "u", ф: "f", х: "h", ц: "c", ч: "ch", ш: "sh", щ: "sch", ы: "y",
    э: "e", ю: "yu", я: "ya",
  };
  const s = name
    .toLowerCase()
    .split("")
    .map((ch) => map[ch] ?? ch)
    .join("")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return s.slice(0, 24) || "hero";
}

/** Итоговый лист героя для движка. */
export function buildSpec(d: Draft, kind: "player" | "companion" = "player"): HeroSpec {
  const r = resolve(d);
  const cls = r.cls;
  const ab = finalAbilities(d);
  const pb = r.pb;
  const features: SpecFeature[] = [];
  const resources: HeroSpec["resources"] = [];
  const casters: SpecCaster[] = [];
  const granted: SpecGranted[] = [];
  const addResource = (rule: ResourceRule, name?: string): string | null => {
    const max = resourceMax(rule, d, cls);
    if (max < 1 || resources.some((x) => x.id === rule.id)) return max < 1 ? null : rule.id;
    resources.push({ id: rule.id, name: name ?? rule.name, max, recovery: RECOVERY[rule.recovery] });
    return rule.id;
  };

  // Вид.
  const species = r.species;
  const lineage = species?.lineage?.options.find((o) => o.id === r.lineageId);
  if (species) {
    const resById = new Map((species.resources ?? []).map((x) => [x.id, x]));
    const traitRes: Record<string, string> = {
      "Оружие дыхания": "species.breath_weapon",
      "Знание камня": "species.stonecunning",
      "Великанье наследие": "species.giant_ancestry",
      "Прилив адреналина": "species.adrenaline_rush",
      "Непоколебимая стойкость": "species.relentless_endurance",
      "Исцеляющие руки": "species.healing_hands",
      "Небесное откровение": "species.celestial_revelation",
    };
    for (const t of species.traits) {
      if (t.name === "Небесное откровение" && d.level < 3) continue;
      const rule = resById.get(traitRes[t.name] ?? "");
      features.push({ name: t.name, source: species.name, text: t.text, resource_id: rule ? addResource(rule) : null });
    }
    if (lineage) features.push({ name: lineage.name, source: species.lineage?.label ?? species.name, text: lineage.text ?? "", resource_id: null });
    // Магия наследия.
    const spells = r.lineageId ? species.lineageSpells?.[r.lineageId] : undefined;
    const innateCantrips: string[] = [];
    const innateAlways: string[] = [];
    if (species.id === "tiefling") innateCantrips.push("thaumaturgy");
    if (species.id === "aasimar") innateCantrips.push("light");
    if (species.id === "gnome" && r.lineageId === "rock") innateCantrips.push("prestidigitation");
    for (const [lvl, id] of Object.entries(spells ?? {})) {
      const meta = SPELL_BY_ID.get(id);
      if (!meta || Number(lvl) > d.level) continue;
      if (meta.level === 0) innateCantrips.push(id);
      else {
        innateAlways.push(id);
        const resId = `species.spell.${id}`;
        resources.push({ id: resId, name: `${meta.name} (наследие)`, max: 1, recovery: "long_rest" });
        granted.push({ spell_id: id, source: lineage?.name ?? species.name, resource_id: resId, cast_level: meta.level, caster_id: "species", slots_allowed: true });
      }
    }
    if (species.id === "gnome" && r.lineageId === "forest") {
      innateAlways.push("speak-with-animals");
      resources.push({ id: "species.spell.speak-with-animals", name: "Разговор с животными (наследие)", max: pb, recovery: "long_rest" });
      granted.push({ spell_id: "speak-with-animals", source: "Лесной гном", resource_id: "species.spell.speak-with-animals", cast_level: 1, caster_id: "species", slots_allowed: true });
    }
    if (innateCantrips.length || innateAlways.length) {
      const ability = (species.id === "aasimar" ? "charisma" : (one(d, "species.ability") ?? "intelligence")) as AbilityId;
      const all = [...innateCantrips, ...innateAlways];
      casters.push(
        caster({
          id: "species",
          label: lineage ? `${species.name}: ${lineage.name}` : species.name,
          class: SPELL_CLASS_BY_ABILITY[ability],
          ability,
          level: d.level,
          progression: "innate",
          preparation: "prepared",
          cantrips: innateCantrips,
          max_cantrips: innateCantrips.length,
          max_prepared: 0,
          always: innateAlways,
          always_source: lineage?.name ?? species.name,
          expanded: all,
          expanded_source: lineage?.name ?? species.name,
        }),
      );
    }
  }

  // Класс.
  const classes: HeroSpec["classes"] = [];
  if (cls) {
    classes.push({ id: cls.id, name: cls.name, subclass: r.subclass?.name ?? null, level: d.level, hit_die: cls.hitDie });
    const all: { f: Feature; src: string }[] = [
      ...cls.features.map((f) => ({ f, src: `${cls.name} ${f.level}` })),
      ...(r.subclass?.features ?? []).map((f) => ({ f, src: `${r.subclass!.name} ${f.level}` })),
    ].filter(({ f }) => f.level <= d.level);
    const seen = new Set<string>();
    for (const { f, src } of all.sort((a, b) => a.f.level - b.f.level)) {
      if (f.choices?.some((c) => c.kind === "feat") && f.name === "Увеличение характеристик") continue;
      // Повтор умения на старшем уровне (экспертиза) — одна строка.
      const key = f.name;
      let text = f.text;
      for (const c of f.choices ?? []) {
        if (c.kind === "option") {
          const chosen = pick(d, c.id)
            .map((id) => c.options?.find((o) => o.id === id))
            .filter(Boolean);
          if (chosen.length) text += `\nВыбрано: ${chosen.map((o) => o!.name).join(", ")}.`;
        }
        if (c.kind === "weapon_mastery") {
          const names = pick(d, c.id).map((id) => WEAPONS.find((w) => w.id === id)?.name ?? id);
          if (names.length) text += `\nОружие: ${names.join(", ")}.`;
        }
      }
      if (seen.has(key) && !f.resource) {
        const prev = features.find((x) => x.name === key);
        if (prev) prev.text += `\n${f.level} ур.: ${f.text}`;
        continue;
      }
      seen.add(key);
      features.push({ name: f.name, source: src, text, resource_id: f.resource ? addResource(f.resource) : null });
      // Выбранные варианты (воззвания, метамагия, порядок) — отдельными строками.
      for (const c of f.choices ?? []) {
        if (c.kind !== "option" || (c.options?.length ?? 0) < 6) continue;
        for (const id of pick(d, c.id)) {
          const o = c.options?.find((x) => x.id === id);
          if (o) features.push({ name: o.name, source: f.name, text: o.text ?? "", resource_id: null });
        }
      }
    }
  }

  // Выборы сверх таблицы класса (Книга теней, цели воззваний, Воплотитель, дикий облик).
  for (const slot of classExtraSlots(d)) {
    const names = pick(d, slot.key).map((id) => slot.options.find((o) => o.id === id)?.name ?? id);
    if (names.length) features.push({ name: slot.label, source: slot.source, text: names.join(", "), resource_id: null });
  }

  // Таланты.
  for (const slot of featSlots(d)) {
    const feat = slotFeat(d, slot);
    if (!feat) continue;
    let resId: string | null = null;
    if (feat.resource) resId = addResource(feat.resource);
    features.push({ name: feat.name, source: `Талант: ${slot.label}`, text: feat.text, resource_id: resId });
    if (feat.id === "magic_initiate") {
      const list = magicInitiateList(d, slot) as SpellClassId | undefined;
      const ability = (one(d, `${slot.key}:mi.ability`) ?? "intelligence") as AbilityId;
      const cantrips = pick(d, `${slot.key}:mi.cantrips`);
      const spell = one(d, `${slot.key}:mi.spell`);
      if (list) {
        const id = `feat.mi.${list}`;
        const resource = `${id}.spell`;
        casters.push(
          caster({
            id,
            label: `Посвящённый в магию (${list === "cleric" ? "жрец" : list === "druid" ? "друид" : "волшебник"})`,
            class: list,
            ability,
            level: d.level,
            progression: "innate",
            preparation: "prepared",
            cantrips,
            max_cantrips: 2,
            max_prepared: 0,
            always: spell ? [spell] : [],
            always_source: "Посвящённый в магию",
          }),
        );
        if (spell) {
          resources.push({ id: resource, name: `${SPELL_BY_ID.get(spell)?.name ?? spell} (талант)`, max: 1, recovery: "long_rest" });
          granted.push({ spell_id: spell, source: "Посвящённый в магию", resource_id: resource, cast_level: 1, caster_id: id, slots_allowed: true });
        }
      }
    }
    const fixedGrants: Record<string, string[]> = { fey_touched: ["misty-step"], shadow_touched: ["invisibility"], telepathic: ["detect-thoughts"] };
    if (feat.id in fixedGrants) {
      const ability = (pick(d, `${slot.key}:abilities`)[0] ?? "intelligence") as AbilityId;
      const list = [...(fixedGrants[feat.id] ?? []), ...pick(d, `${slot.key}:touched.spell`)];
      const id = `feat.${feat.id}`;
      casters.push(
        caster({
          id,
          label: feat.name,
          class: SPELL_CLASS_BY_ABILITY[ability],
          ability,
          level: d.level,
          progression: "innate",
          preparation: "prepared",
          max_prepared: 0,
          always: list,
          always_source: feat.name,
          expanded: list,
          expanded_source: feat.name,
        }),
      );
      for (const spellId of list) {
        const meta = SPELL_BY_ID.get(spellId);
        if (!meta) continue;
        const res = `${id}.${spellId}`;
        resources.push({ id: res, name: `${meta.name} (талант)`, max: 1, recovery: "long_rest" });
        granted.push({ spell_id: spellId, source: feat.name, resource_id: res, cast_level: meta.level, caster_id: id, slots_allowed: true });
      }
    }
  }

  // Заклинания класса.
  const sc = castingOf(r);
  if (cls && sc) {
    const always: string[] = classAlwaysSpells(d);
    const sub = r.subclass;
    const lore = pick(d, "spells.lore");
    always.push(...lore);
    const fixed = new Set(always);
    // Всегда подготовленные в подготовке места не занимают (0.11.2).
    const list = pick(d, "spells.list").filter((id) => !fixed.has(id));
    const offList = list.filter((id) => !SPELL_BY_ID.get(id)?.classes.includes(sc.spellClass));
    const known = sc.preparation === "known" ? list : sc.preparation === "spellbook" ? pick(d, "spells.book") : [];
    const prepared = sc.preparation === "known" ? [] : list;
    const uniqueAlways = [...new Set(always)].filter((id) => SPELL_BY_ID.has(id));
    let cantripMax = sc.cantrips[d.level - 1] ?? 0;
    const order = one(d, "cleric.order") ?? one(d, "druid.order");
    if (order === "thaumaturge" || order === "magician") cantripMax += 1;
    casters.push(
      caster({
        id: cls.id,
        label: cls.name,
        class: sc.spellClass,
        ability: sc.ability,
        level: d.level,
        progression: sc.progression === "half" ? "half_2024" : sc.progression,
        preparation: sc.preparation,
        cantrips: pick(d, "spells.cantrips"),
        max_cantrips: cantripMax,
        known,
        max_known: sc.preparation === "known" ? (sc.prepared[d.level - 1] ?? 0) : null,
        max_prepared: sc.preparation === "known" ? null : (sc.prepared[d.level - 1] ?? 0),
        prepared,
        always: uniqueAlways,
        always_source: sub ? `Умения класса, ${sub.name}` : "Умения класса",
        expanded: [...offList, ...lore.filter((id) => !SPELL_BY_ID.get(id)?.classes.includes(sc.spellClass))],
        expanded_source: cls.id === "bard" ? "Магические тайны" : "",
      }),
    );
    for (const circle of [6, 7, 8]) {
      const id = one(d, `spells.arcanum.${circle}`);
      if (!id) continue;
      const res = `warlock.arcanum.${circle}`;
      resources.push({ id: res, name: `Арканум ${circle} круга`, max: 1, recovery: "long_rest" });
      granted.push({ spell_id: id, source: "Таинственный арканум", resource_id: res, cast_level: circle, caster_id: "warlock", slots_allowed: false });
    }
    if (cls.id === "paladin" && d.level >= 2) {
      resources.push({ id: "paladin.free_smite", name: "Кара без ячейки", max: 1, recovery: "long_rest" });
      granted.push({ spell_id: "divine-smite", source: "Кара паладина", resource_id: "paladin.free_smite", cast_level: 1, caster_id: "paladin", slots_allowed: true });
    }
    if (cls.id === "ranger") {
      const res = resources.find((x) => x.id === "ranger.favored_enemy");
      if (res) granted.push({ spell_id: "hunters-mark", source: "Избранный враг", resource_id: res.id, cast_level: 1, caster_id: "ranger", slots_allowed: true });
    }
  }

  // Атаки оружием.
  const { items } = equipment(d);
  const mastered = new Set(pick(d, "weapon_mastery"));
  for (const slot of featSlots(d)) {
    for (const c of slotFeat(d, slot)?.choices ?? []) {
      if (c.kind === "weapon_mastery") for (const w of pick(d, `${slot.key}:${c.id}`)) mastered.add(w);
    }
  }
  const attacks: HeroSpec["attacks"] = [];
  const seenWeapons = new Set<string>();
  const magic = kitMagicItems(d);
  const has = (effect: string) => magic.some((m) => m.effect === effect || m.id === effect);
  const boundTo = (weaponId: string) => magic.filter((m) => m.needsWeapon && kitWeaponFor(d, m)?.id === weaponId);
  const boundLabels = new Set(
    magic.filter((m) => m.needsWeapon).map((m) => `${m.name} (${kitWeaponFor(d, m)?.name ?? ""})`),
  );
  // Предметы, надетые на доспех или щит из набора, пишутся в заметках к нему.
  const wornKinds = new Set(
    items.map((t) => ARMOR_BY_NAME.get(parseItem(t).name)).filter(Boolean).map((a) => (a!.type === "shield" ? "shield" : "armor")),
  );
  const wornBy = (kind: "armor" | "shield") => magic.filter((m) => m.needs === kind && wornKinds.has(kind));
  const wornLabels = new Set([...wornBy("armor"), ...wornBy("shield")].map((m) => m.name));
  for (const text of items) {
    if (boundLabels.has(text) || wornLabels.has(text)) continue;
    const { weapon } = parseItem(text);
    if (!weapon || seenWeapons.has(weapon.id)) continue;
    seenWeapons.add(weapon.id);
    const bound = boundTo(weapon.id);
    const plus = bound.some((m) => m.effect === "weapon_plus1") ? 1 : 0;
    const bracers = has("bracers_archery") && (weapon.id === "longbow" || weapon.id === "shortbow");
    const finesse = weapon.properties.includes("фехтовальное") || (cls?.id === "monk" && canUseWeapon(cls, weapon));
    const ability: AbilityId = weapon.ranged
      ? "dexterity"
      : finesse && ab.dexterity > ab.strength
        ? "dexterity"
        : "strength";
    const notes = [weapon.properties.join(", ")];
    if (mastered.has(weapon.id)) notes.push(`Мастерство: ${MASTERY[weapon.mastery]?.name ?? weapon.mastery}`);
    for (const m of bound) if (m.effect === "none") notes.push(m.name);
    if (bracers) notes.push("Наручи стрелка: +2 к урону");
    attacks.push({
      name: plus ? `${weapon.name} +1` : weapon.name,
      ability,
      caster_id: null,
      proficient:
        bracers ||
        (cls ? canUseWeapon(cls, weapon) : false) ||
        (weapon.category === "martial" && slotFeatIds(d).includes("martial_weapon_training")),
      magic: plus,
      damage_dice: weapon.damage,
      damage_type: weapon.damageType,
      add_ability_to_damage: true,
      damage_bonus: bracers ? 2 : 0,
      extra: "",
      range: weapon.range ?? (weapon.properties.includes("досягаемость") ? "10 фт" : "5 фт"),
      notes: notes.filter(Boolean).join(". "),
      save: null,
    });
  }
  if (has("moon_sickle")) {
    const sickle = WEAPONS.find((w) => w.id === "sickle");
    const existing = attacks.find((a) => a.name === "Серп");
    if (existing) {
      existing.name = "Лунный серп +1";
      existing.magic = 1;
    } else if (sickle) {
      attacks.push({
        name: "Лунный серп +1",
        ability: ab.dexterity > ab.strength ? "dexterity" : "strength",
        caster_id: null,
        proficient: true,
        magic: 1,
        damage_dice: sickle.damage,
        damage_type: sickle.damageType,
        add_ability_to_damage: true,
        damage_bonus: 0,
        extra: "",
        range: "5 фт",
        notes: "Фокусировка друида и следопыта",
        save: null,
      });
    }
  }
  // Предметы, усиливающие заклинания.
  const classCaster = casters.find((c) => c.id === cls?.id);
  if (classCaster) {
    const boost = (item: string, field: "item_bonus" | "attack_item_bonus") => {
      classCaster[field] = 1;
      classCaster[field === "item_bonus" ? "item_bonus_source" : "attack_item_bonus_source"] = item;
    };
    if (has("wand_war_mage")) boost("Палочка боевого мага +1", "attack_item_bonus");
    if (has("rod_pact_keeper") && cls?.id === "warlock") boost("Жезл хранителя договора +1", "item_bonus");
    if (has("amulet_devout") && (cls?.id === "cleric" || cls?.id === "paladin")) boost("Амулет набожного +1", "item_bonus");
    if (has("moon_sickle") && (cls?.id === "druid" || cls?.id === "ranger")) boost("Лунный серп +1", "item_bonus");
  }
  if (cls?.id === "monk") {
    attacks.push({
      name: "Безоружный удар",
      ability: ab.dexterity >= ab.strength ? "dexterity" : "strength",
      caster_id: null,
      proficient: true,
      magic: 0,
      damage_dice: columnValue(cls, "Боевые искусства", d.level) ?? "1d6",
      damage_type: "дробящий",
      add_ability_to_damage: true,
      damage_bonus: 0,
      extra: "",
      range: "5 фт",
      notes: "Боевые искусства",
      save: null,
    });
  }

  // Владения.
  const proficiencies: HeroSpec["proficiencies"] = [];
  if (cls) {
    const armorName = (t: string) =>
      ({ light: "лёгкие доспехи", medium: "средние доспехи", heavy: "тяжёлые доспехи", shield: "щиты" })[t] ?? t;
    const extraArmor = [...armorTrainingFromFeats(d)]
      .filter((t) => !cls.armorTraining.includes(t as never))
      .map((t) => `${armorName(t)} (талант)`);
    const subArmor = (r.subclass?.grants?.armor ?? [])
      .filter((t) => !cls.armorTraining.includes(t) && !armorTrainingFromFeats(d).has(t))
      .map((t) => `${armorName(t)} (подкласс)`);
    const armorText = [cls.armor, ...extraArmor, ...subArmor].filter((x) => x && x !== "Нет").join(", ");
    proficiencies.push({ kind: "Доспехи", text: armorText || cls.armor, from_rules: true });
    const martial = slotFeatIds(d).includes("martial_weapon_training") && !/воинск/i.test(cls.weapons);
    const subMartial = r.subclass?.grants?.martialWeapons && !/воинск/i.test(cls.weapons);
    const weaponText = subMartial
      ? `${cls.weapons}, воинское оружие (подкласс)`
      : martial
        ? `${cls.weapons}, воинское оружие (талант)`
        : cls.weapons;
    proficiencies.push({ kind: "Оружие", text: weaponText, from_rules: true });
  }
  const toolList = tools(d);
  if (toolList.length) proficiencies.push({ kind: "Инструменты", text: toolList.join(", "), from_rules: true });
  proficiencies.push({ kind: "Языки", text: languages(d).join(", "), from_rules: true });
  if (species) {
    const senses = species.darkvision
      ? `Тёмное зрение ${species.id === "elf" && r.lineageId === "drow" ? 120 : species.darkvision} фт`
      : "";
    const size = species.size.includes(" или ") ? (one(d, "species.size") ?? species.size) : species.size;
    proficiencies.push({ kind: "Размер и чувства", text: [size, senses].filter(Boolean).join(", "), from_rules: true });
  }

  const initiative = slotFeatIds(d).includes("alert") ? [{ label: "Бдительный", value: pb }] : [];
  const ac = armorClass(d);
  const bg = d.backgroundId ? BACKGROUND_BY_ID.get(d.backgroundId) : undefined;
  const speciesName = species ? (lineage ? `${species.name} (${lineage.name.toLowerCase()})` : species.name) : "";

  return {
    id: kind === "player" ? "pc.hero" : `npc.${slugify(d.name)}`,
    kind,
    name: d.name.trim(),
    title: "",
    species: speciesName,
    background: bg?.name ?? "",
    alignment: d.alignment,
    appearance: d.appearance.trim(),
    portrait: species ? portraitKey(species.id, d.gender) : "",
    classes,
    abilities: ab,
    hp: { rolls: hpValues(d), per_level: hpPerLevelBonus(d), flat: 0 },
    armor_class: ac.total,
    armor_class_breakdown: ac.parts,
    speed_ft: speed(d),
    xp: XP_THRESHOLDS[d.level - 1] ?? 0,
    save_proficiencies: saveProficiencies(d),
    skills: kitSkills(skillProficiencies(d), magic),
    initiative_bonuses: initiative,
    attacks,
    features,
    proficiencies,
    resources,
    casters,
    granted,
    items: items.filter((text) => !boundLabels.has(text) && !wornLabels.has(text)).map((text) => {
      const parsed = parseItem(text);
      const p = { ...parsed, name: parsed.weapon?.name ?? parsed.name.charAt(0).toUpperCase() + parsed.name.slice(1) };
      const bound = p.weapon ? boundTo(p.weapon.id) : [];
      if (bound.length) {
        const plus = bound.some((m) => m.effect === "weapon_plus1");
        return {
          name: plus ? `${p.name} +1` : p.name,
          quantity: p.quantity,
          category: "Магические предметы",
          notes: bound.map((m) => `${m.name}: ${m.text}`).join(" "),
        };
      }
      const armor = ARMOR_BY_NAME.get(p.name);
      if (armor) {
        const kind = armor.type === "shield" ? "shield" : "armor";
        const on = wornBy(kind);
        const plus = on.some((m) => m.effect === `${kind}_plus1`);
        return {
          name: plus ? `${p.name} +1` : p.name,
          quantity: p.quantity,
          category: on.length ? "Магические предметы" : "Доспехи",
          notes: on.map((m) => `${m.name}: ${m.text}`).join(" "),
        };
      }
      const kitItem = magic.find((m) => text === m.name);
      return {
        name: p.name,
        quantity: p.quantity,
        category: kitItem ? "Магические предметы" : p.weapon ? "Оружие" : "Снаряжение",
        notes: kitItem ? kitItem.text : "",
      };
    }),
    save_bonuses: has("cloak_protection") ? [{ label: "Плащ защиты", value: 1 }] : [],
    attunement: magic
      .filter((m) => m.attunement)
      .map((m) => ({ name: m.name, effect: m.text })),
    notes: [],
    gender: d.gender,
    draft: JSON.stringify(d),
  };
}

/** Сапоги эльфов и перчатки вора в навыках листа. */
function kitSkills(skills: SpecSkill[], magic: KitItem[]): SpecSkill[] {
  const out = skills.map((s) => ({ ...s, bonuses: [...s.bonuses], advantage: [...s.advantage] }));
  const entry = (id: SkillId) => {
    let e = out.find((s) => s.skill === id);
    if (!e) {
      e = { skill: id, proficiency: "none", source: "", bonuses: [], advantage: [] };
      out.push(e);
    }
    return e;
  };
  if (magic.some((m) => m.effect === "boots_elvenkind")) entry("stealth").advantage.push("Сапоги эльфов (бесшумное передвижение)");
  if (magic.some((m) => m.effect === "gloves_thievery")) entry("sleight_of_hand").bonuses.push({ label: "Перчатки вора", value: 5 });
  return out;
}

/** Обучение доспехам из талантов: «Легкобронный» (лёгкие и щиты), «Среднебронный», «Тяжелобронный». */
export function armorTrainingFromFeats(d: Draft): Set<string> {
  const ids = new Set(slotFeatIds(d));
  const out = new Set<string>();
  if (ids.has("lightly_armored")) {
    out.add("light");
    out.add("shield");
  }
  if (ids.has("moderately_armored")) {
    out.add("medium");
    out.add("shield");
  }
  if (ids.has("heavily_armored")) out.add("heavy");
  return out;
}

/** Спасброски: класса и «Устойчивого» (владение спасброском характеристики, которую он повышает). */
export function saveProficiencies(d: Draft): AbilityId[] {
  const out: AbilityId[] = [...(resolve(d).cls?.saves ?? [])];
  for (const slot of featSlots(d)) {
    if (slotFeat(d, slot)?.id !== "resilient") continue;
    const ability = d.picks[`${slot.key}:abilities`]?.[0] as AbilityId | undefined;
    if (ability && !out.includes(ability)) out.push(ability);
  }
  return out;
}

function slotFeatIds(d: Draft): string[] {
  return featSlots(d)
    .map((s) => slotFeat(d, s)?.id)
    .filter((x): x is string => Boolean(x));
}

/** Модификатор со знаком: +2 / −1. */
export function signed(n: number): string {
  return n >= 0 ? `+${n}` : `−${Math.abs(n)}`;
}

export { ABILITY_SHORT, CLASSES };

// ───────────────────────────── повышение уровня ─────────────────────────────

/** Черновик повышения уровня: выборы героя сохранены, уровень +1, хиты прошлых уровней закреплены.
 *  `fromSheet` — черновика в листе нет (герой создан до 0.9.8): выборы делаются заново. */
/**
 * Выборы прошлых уровней (решение 23.11.2026): при повышении уровня они закрыты, кроме замен,
 * которые разрешают правила 2024 года (см. [`swapsAllowed`]). Ключ — ключ выбора черновика.
 */
export type LevelLocks = Record<string, string[]>;

/** Непустые выборы черновика. */
function picksOf(d: Draft): LevelLocks {
  return Object.fromEntries(Object.entries(d.picks).filter(([, v]) => v.length > 0).map(([k, v]) => [k, [...v]]));
}

/**
 * Сколько прежних значений выбора можно заменить при повышении уровня (правила 2024 года):
 * боевой стиль воина, воззвание, метамагия, заговор, арканум, заклинание «известного» списка,
 * заклинание «Посвящённого в магию» — по одному; вид мастерства оружия — один (после
 * длительного отдыха); добыча и тактика охотника, местность круга земли и подготовленные
 * заклинания меняются после отдыха без ограничений. Остальное — не меняется.
 */
export function swapsAllowed(key: string, d: Draft): number {
  if (["fighter.style", "warlock.invocations", "sorcerer.metamagic", "weapon_mastery", "spells.cantrips"].includes(key)) return 1;
  if (key.startsWith("spells.arcanum.") || key.endsWith(":mi.cantrips") || key.endsWith(":mi.spell")) return 1;
  if (["hunter.prey", "hunter.defense", "land.terrain"].includes(key)) return Infinity;
  if (key === "spells.list") return castingOf(resolve(d))?.preparation === "known" ? 1 : Infinity;
  return 0;
}

/** Замок выбора при повышении: прежние значения и сколько из них можно заменить. */
export interface PickLock {
  values: string[];
  swaps: number;
}

export function pickLock(locks: LevelLocks | undefined, key: string, d: Draft): PickLock | undefined {
  const values = locks?.[key] ?? [];
  if (values.length === 0) return undefined;
  const swaps = swapsAllowed(key, d);
  return Number.isFinite(swaps) ? { values, swaps } : undefined;
}

/** Можно ли так изменить выбор: заменено не больше прежних значений, чем разрешено. */
export function lockAllows(lock: PickLock | undefined, next: string[]): boolean {
  if (!lock) return true;
  return lock.values.filter((v) => !next.includes(v)).length <= lock.swaps;
}

/** Нарушенные замки (страховка: интерфейс не даёт их снять). */
export function lockIssues(d: Draft, locks: LevelLocks | undefined): string[] {
  if (!locks) return [];
  const labels = new Map<string, string>([
    ...featSlots(d).map((s) => [s.key, s.label] as [string, string]),
    ...choiceSlots(d).map((c) => [c.key, c.label] as [string, string]),
    ...spellChoices(d).map((c) => [c.key, c.label] as [string, string]),
  ]);
  return Object.keys(locks)
    .filter((key) => !lockAllows(pickLock(locks, key, d), pick(d, key)))
    .map((key) => `${labels.get(key) ?? key}: выбор прошлых уровней не меняется`);
}

/**
 * Выборы по листу героя без сохранённого черновика (листы до 0.10.0, спутники): подкласс,
 * таланты, навыки класса и варианты умений — то, что лист называет прямо.
 */
function picksFromSheet(d: Draft, spec: HeroSpec, level: number): void {
  const old: Draft = { ...d, level, picks: d.picks };
  const cls = d.classId ? CLASS_BY_ID.get(d.classId) : undefined;
  if (!cls) return;
  const sub = spec.classes[0]?.subclass;
  const subclass = sub ? cls.subclasses.find((x) => x.id === sub || x.name === sub) : undefined;
  if (subclass && level >= cls.subclassLevel) d.picks["class.subclass"] = [subclass.id];
  // Таланты: «Талант: <слот>» в листе.
  for (const slot of featSlots(old)) {
    if (slot.fixed) continue;
    const line = spec.features.find((f) => f.source === `Талант: ${slot.label}`);
    const feat = line ? FEATS.find((f) => f.name === line.name) : undefined;
    if (feat) d.picks[slot.key] = [feat.id];
  }
  // Навыки класса: владения листа с источником-классом — если их ровно столько, сколько даёт
  // класс (иначе источник не понять, выбор остаётся игроку).
  const fromClass = spec.skills.filter((s) => s.proficiency !== "none" && s.source === cls.name).map((s) => s.skill as string);
  const classSkills = choiceSlots(old).find((c) => c.key === "class.skills");
  if (classSkills) {
    const ids = classSkills.options.map((o) => o.id).filter((id) => fromClass.includes(id));
    if (ids.length === classSkills.count) d.picks["class.skills"] = ids;
  }
  // Варианты умений класса и подкласса (воззвания, метамагия, порядок): строки листа с умением
  // в источнике или «Выбрано: …» в тексте умения.
  const features = [...cls.features, ...(subclass?.features ?? [])].filter((f) => f.level <= level);
  for (const f of features) {
    for (const c of f.choices ?? []) {
      if (c.kind !== "option" || !c.options) continue;
      const own = spec.features.filter((x) => x.source === f.name).map((x) => x.name);
      const listed = spec.features
        .filter((x) => x.name === f.name)
        .flatMap((x) => /Выбрано: ([^\n]+?)\.(?:\n|$)/.exec(x.text)?.[1]?.split(", ") ?? []);
      const ids = c.options.filter((o) => own.includes(o.name) || listed.includes(o.name)).map((o) => o.id);
      if (ids.length > 0) d.picks[c.id] = ids;
    }
  }
}

export function levelUpDraft(spec: HeroSpec): { draft: Draft; fromSheet: boolean; locks: LevelLocks } {
  const level = spec.classes.reduce((sum, c) => sum + c.level, 0) || 1;
  let saved: Draft | null = null;
  try {
    const parsed = spec.draft ? (JSON.parse(spec.draft) as Draft) : null;
    if (parsed?.version === 1 && parsed.level === level) saved = { ...newDraft(), ...parsed };
  } catch {
    saved = null;
  }
  if (saved) {
    const d = structuredClone(saved);
    const die = resolve(d).cls?.hitDie ?? 8;
    d.hpRolls = hpValues(saved);
    d.hpMode = "manual";
    d.kitLevel = saved.kitLevel ?? saved.level;
    d.level = level + 1;
    d.hpRolls.push(averageHitDie(die));
    dropAlwaysPicks(d);
    return { draft: d, fromSheet: false, locks: picksOf(saved) };
  }
  const d = newDraft();
  const byName = (list: { id: string; name: string }[], v: string) => list.find((x) => x.id === v || x.name === v)?.id ?? null;
  d.speciesId = byName([...SPECIES_BY_ID.values()], spec.species);
  d.backgroundId = byName([...BACKGROUND_BY_ID.values()], spec.background);
  d.classId = spec.classes[0]?.id ?? null;
  d.level = level + 1;
  d.kitLevel = level;
  d.tier = tierOf(level);
  d.name = spec.name;
  d.alignment = spec.alignment;
  d.appearance = spec.appearance;
  d.gender = spec.portrait.endsWith("-f") || spec.portrait.endsWith("_f") ? "f" : "m";
  picksFromSheet(d, spec, level);
  dropAlwaysPicks(d);
  return { draft: d, fromSheet: true, locks: picksOf(d) };
}
