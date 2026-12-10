// Броски лотка и их текстовое представление: для лога и для копирования мастеру.
//
// По механике кампании игрок сообщает мастеру только результат на кубах, без модификаторов:
// «d20: 16», «2d20: 12 и 17 - везунчик», «3d6: 4 + 2 + 6 = 12».

export type DieId = "d4" | "d6" | "d8" | "d10" | "d12" | "d20" | "d100";

export const DICE: { id: DieId; sides: number; maxCount: number }[] = [
  { id: "d4", sides: 4, maxCount: 10 },
  { id: "d6", sides: 6, maxCount: 10 },
  { id: "d8", sides: 8, maxCount: 10 },
  { id: "d10", sides: 10, maxCount: 10 },
  { id: "d12", sides: 12, maxCount: 10 },
  { id: "d20", sides: 20, maxCount: 10 },
  { id: "d100", sides: 100, maxCount: 10 },
];

/** Результат броска лотка. */
export interface RollResult {
  die: DieId;
  values: number[];
  total: number;
  /** «Везунчик» (правила 2024 года — преимущество): первый куб. */
  luckyFrom?: number;
  /** «Везунчик»: второй куб; итог — больший из двух. */
  luckySecond?: number;
  /** Бросок с преимуществом или помехой (кнопки лотка): итог — больший или меньший куб. */
  pairMode?: "adv" | "dis";
  /** Первый куб пары. */
  pairFrom?: number;
  /** Второй куб пары. */
  pairSecond?: number;
}

function pairLabel(mode: "adv" | "dis"): string {
  return mode === "adv" ? "преимущество" : "помеха";
}

/** Запись лога. */
export interface TrayRoll extends RollResult {
  id: number;
  time: string;
  /** Бросок движка за мастера: кто и что бросал, строка с итогом. */
  master?: { who: string; what: string; line: string; outcome: string | null; hidden?: boolean; player?: boolean };
}

export type RollTone = "normal" | "crit" | "fumble";

/** Название броска: «d20», «3d6», «d20 — Везунчик». */
export function rollTitle(roll: RollResult & { master?: TrayRoll["master"] }): string {
  if (roll.master?.hidden) return "🔒 Тайный бросок мастера";
  if (roll.master?.player) return `Итог броска героя${roll.master.what ? ` — ${roll.master.what}` : ""}`;
  if (roll.master) return `Мастер · ${roll.master.who}${roll.master.what ? ` — ${roll.master.what}` : ""}`;
  const base = roll.values.length === 1 ? roll.die : `${roll.values.length}${roll.die}`;
  if (roll.luckyFrom !== undefined) return `${base} — Везунчик`;
  if (roll.pairMode) return `${base} — ${roll.pairMode === "adv" ? "с преимуществом" : "с помехой"}`;
  return base;
}

/** Подробности для лога. */
export function rollDetail(roll: RollResult): string {
  if (roll.luckyFrom !== undefined) {
    const second = roll.luckySecond ?? roll.total;
    return `${roll.total} (преимущество: ${roll.luckyFrom} и ${second})`;
  }
  if (roll.pairMode) {
    return `${roll.total} (${pairLabel(roll.pairMode)}: ${roll.pairFrom} и ${roll.pairSecond})`;
  }
  // Два d20 — не сумма, а пара кубов: игрок сам выбирает больший или меньший.
  if (roll.die === "d20" && roll.values.length === 2) {
    const a = roll.values[0] ?? 0;
    const b = roll.values[1] ?? 0;
    return `${a} и ${b} (больший ${Math.max(a, b)}, меньший ${Math.min(a, b)})`;
  }
  if (roll.values.length === 1) {
    return String(roll.total);
  }
  return `${roll.values.join(" + ")} = ${roll.total}`;
}

/**
 * Текст для мастера — запись лотка: куб и выпавшее («d20: 15», «2d20: 12 и 17 - везунчик»,
 * «8d6: 2 + 5 + … = 27»). По записи движок узнаёт бросок из лотка (настройка «Броски только
 * через лоток»).
 */
export function rollCopyText(roll: RollResult): string {
  if (roll.luckyFrom !== undefined) {
    return `2d20: ${roll.luckyFrom} и ${roll.luckySecond ?? roll.total} - везунчик`;
  }
  if (roll.pairMode) {
    return `2d20: ${roll.pairFrom} и ${roll.pairSecond} - ${pairLabel(roll.pairMode)}`;
  }
  if (roll.die === "d20" && roll.values.length === 2) {
    return `2d20: ${roll.values[0]} и ${roll.values[1]}`;
  }
  if (roll.values.length === 1) {
    return `${roll.die}: ${roll.total}`;
  }
  return `${roll.values.length}${roll.die}: ${roll.values.join(" + ")} = ${roll.total}`;
}

/** Натуральные 20 и 1 на одиночном d20 выделяются цветом. */
export function rollTone(roll: RollResult & { master?: TrayRoll["master"] }): RollTone {
  // Тайный бросок не подсвечивается: цвет выдал бы результат.
  if (roll.master?.hidden) return "normal";
  if (roll.die !== "d20" || roll.values.length !== 1) return "normal";
  const face = roll.master ? roll.values[0] : roll.total;
  if (face === 20) return "crit";
  if (face === 1) return "fumble";
  return "normal";
}

/** Строки движка для игрока под рассказом мастера: начисление опыта (✦), оружие, попавшее в
 *  атаки листа или ушедшее из них (⚔), кости хитов спутников (✚). Итог команды может быть многострочным (отдых с опытом). */
export function xpLines(actions: { ok: boolean; summary: string }[]): string {
  const out: string[] = [];
  for (const a of actions) {
    if (!a.ok) continue;
    for (const line of a.summary.split("\n")) {
      if (line.startsWith("⚔ ") || line.startsWith("✚ ")) {
        out.push(line);
        continue;
      }
      const m = /(?:^|: )Опыт: \+(\d+) каждому(?: \((.*?)\))?(?:; порог уровня пройден — (.*?) \(повышение на длительном отдыхе\))?$/.exec(line);
      if (!m) continue;
      out.push(`✦ Опыт: +${m[1]} каждому${m[2] ? ` — ${m[2]}` : ""}`);
      if (m[3]) out.push(`✦ Повышение уровня: ${m[3]} — на длительном отдыхе`);
    }
  }
  return out.join("\n");
}

/** Строка под ответом мастера: что и какими кубами бросить по его просьбе (0.11.1). */
export function rollAskLine(e: { what: string; dice: string; mode: string; count: number; target?: string }): string {
  const aim = e.target ? ` → ${e.target}` : "";
  const times = e.count > 1 ? ` ×${e.count}` : "";
  const mode =
    e.mode === "advantage" ? ", с преимуществом (2d20, берётся больший)" : e.mode === "disadvantage" ? ", с помехой (2d20, берётся меньший)" : "";
  return `🎲 Бросок: ${e.what.trim() || "бросок"}${aim} — ${e.dice.trim() || "d20"}${times}${mode}`;
}

/** Группа кубов в очереди лотка: что бросить по просьбе мастера. */
export interface QueueItem {
  label: string;
  die: DieId;
  count: number;
}

/**
 * Очередь лотка по броску, объявленному мастером: группы кубов по порядку («атака: 3 × d20»,
 * «урон: 10d6»); количество — с учётом числа бросков (лучи) и пары d20 при преимуществе или
 * помехе. Больше 10 кубов одного вида — несколько заходов по 10.
 */
export function rollQueue(e: { what: string; dice: string; mode: string; count: number }): QueueItem[] {
  const times = Math.max(1, e.count);
  const pair = e.mode === "advantage" || e.mode === "disadvantage";
  const groups = [...(e.dice.trim() || "d20").matchAll(/(\d*)\s*[dдк](\d+)/gi)].map((m) => ({
    count: Number(m[1] || 1),
    sides: Number(m[2]),
  }));
  const out: QueueItem[] = [];
  for (const g of groups) {
    const die = DICE.find((d) => d.sides === g.sides);
    if (!die) continue;
    let total = g.count * times * (pair && g.sides === 20 ? 2 : 1);
    const parts = Math.ceil(total / die.maxCount);
    for (let k = 0; total > 0; k++) {
      const count = Math.min(die.maxCount, total);
      total -= count;
      const part = parts > 1 ? ` (заход ${k + 1} из ${parts})` : "";
      out.push({ label: `${e.what.trim() || "Бросок"} — ${count} × ${die.id}${part}`, die: die.id, count });
    }
  }
  return out;
}

/** Основы слов абзаца (первые 5 букв слов от 5 букв) — для сравнения частей хода. */
function stems(text: string): Set<string> {
  const words = text.toLowerCase().replace(/ё/g, "е").match(/[а-яa-z]{5,}/g) ?? [];
  return new Set(words.map((w) => w.slice(0, 5)));
}

/**
 * Рассказ хода из частей до запросов бросков и продолжения. Часть, которую продолжение
 * пересказывает (больше половины её основ слов снова есть в продолжении), не показывается
 * (0.11.2, Haiku: после roll_total рассказал удар молотом второй раз). То же — `join_rounds`
 * движка (Tauri).
 */
export function joinRounds(prose: string[], last: string): string {
  const after = stems(last);
  const kept = prose.filter((part) => {
    const own = [...stems(part)];
    if (own.length < 8) return true;
    const repeated = own.filter((s) => after.has(s)).length;
    return repeated * 2 < own.length;
  });
  return [...kept, last].filter(Boolean).join("\n\n");
}

/**
 * Строки бросков, которые мастер написал сам, без тега `[[…]]` (0.11.3): «атака: Незнакомец →
 * Рейнар», «урон: Незнакомец 6». Haiku подражает строкам движка из истории чата — броска нет,
 * урон не записан, рассказ говорит «попал». Такие строки пишет только движок; найденные — повод
 * переспросить ход (решение владельца 10.12.2026: рассказ не должен расходиться с движком).
 */
export function bareRollLines(raw: string): string[] {
  const prose = raw.replace(/```[\s\S]*?```/g, "");
  const label = /^(атака|урон|лечение|инициатива|спасбросок[^:\n]{0,24})\s*:/i;
  return prose
    .split("\n")
    .map((l) => l.trim().replace(/^[>*_\-–•\s]+/, "").replace(/[*_]+/g, "").trim())
    .filter((l) => label.test(l) && !l.includes("[[") && !l.startsWith("🎲"));
}

/** Пометка для повторного запроса хода: какие строки были без бросков и как надо. */
export function bareRollNote(lines: string[]): string {
  const shown = lines.slice(0, 3).map((l) => `«${l}»`).join(", ");
  return (
    `[ДВИЖОК: в прошлом варианте ответа строки бросков без кубов — ${shown}. Броска не было, ` +
    "урон не записан. Перепиши ход: броски противников и спутников — только тегом " +
    "[[1d20+N | атака: Кто → Кого]], урон — [[1d6+2 | урон: Кто]]; строки «атака: …» и «урон: …» " +
    "в чате пишет движок — сам их не пиши.]"
  );
}
