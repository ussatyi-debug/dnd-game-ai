// Характеристики оружия и доспехов к строкам списка товаров в ответе мастера (0.11.1): мастер
// описывает товар словами, урон и свойства игра дописывает сама из таблицы правил — точно и
// одинаково с движком (там та же таблица и те же другие названия, crates/engine/src/weapons).

import { ARMOR, MASTERY, WEAPONS } from "../data/rules/common.ts";
import type { ArmorData, WeaponData } from "../data/rules/types.ts";

const fold = (t: string) => t.toLowerCase().replace(/ё/g, "е");
const words = (t: string) => fold(t).split(/[^a-zа-я0-9]+/i).filter(Boolean);

/** Другие названия оружия: основа слова → id (как в движке); основы через пробел — слова подряд. */
const ALIASES: [string, string][] = [
  ["больш топор", "greataxe"],
  ["шпаг", "scimitar"],
  ["кинжал", "dagger"],
  ["нож", "dagger"],
  ["стилет", "dagger"],
  ["топорик", "handaxe"],
  ["дубин", "club"],
  ["палиц", "greatclub"],
  ["булав", "mace"],
  ["посох", "quarterstaff"],
  ["серп", "sickle"],
  ["копь", "spear"],
  ["дротик", "dart"],
  ["пращ", "sling"],
  ["рапир", "rapier"],
  ["скимитар", "scimitar"],
  ["сабл", "scimitar"],
  ["секир", "greataxe"],
  ["алебард", "halberd"],
  ["глеф", "glaive"],
  ["пик", "pike"],
  ["моргенштерн", "morningstar"],
  ["трезуб", "trident"],
  ["кнут", "whip"],
  ["мушкет", "musket"],
  ["пистол", "pistol"],
];
const NOT_WEAPONS = new Set(["ножны", "ножницы"]);
const AMMO = ["болт", "стрел", "пул", "снаряд", "дроб", "игл"];

const byLength = <T extends { name: string }>(list: T[]) =>
  [...list].sort((a, b) => b.name.length - a.name.length);
const WEAPONS_LONG = byLength(WEAPONS);
const ARMOR_LONG = byLength(ARMOR);

const contains = (key: string, name: string) => ` ${key} `.includes(` ${words(name).join(" ")} `);

/** Одно слово в другой форме (как в движке): общее начало ≥ 5 букв (у коротких — всё слово без
 *  последней буквы), окончания не длиннее трёх букв. */
function sameWord(a: string, b: string): boolean {
  let common = 0;
  while (common < a.length && common < b.length && a[common] === b[common]) common++;
  const need = Math.max(2, Math.min(5, Math.min(a.length, b.length) - 1));
  return common >= need && a.length - common <= 3 && b.length - common <= 3;
}

/** Название в строке: из одного слова — точно, из нескольких — подряд в любой форме. */
function hasName(ws: string[], name: string): boolean {
  const n = words(name);
  if (n.length === 0) return false;
  if (n.length === 1) return ws.includes(n[0]!);
  for (let i = 0; i + n.length <= ws.length; i++) {
    if (n.every((part, j) => sameWord(ws[i + j]!, part))) return true;
  }
  return false;
}

/** Оружие по названию предмета: полное название, затем другие названия. */
export function weaponFor(name: string): WeaponData | null {
  const ws = words(name);
  const key = ws.join(" ");
  if (!key || ws.some((w) => AMMO.some((a) => w.startsWith(a)))) return null;
  const full = WEAPONS_LONG.find((w) => hasName(ws, w.name));
  if (full) return full;
  const stemHit = (w: string, stem: string) => w.startsWith(stem) && w.length <= stem.length + 3 && !NOT_WEAPONS.has(w);
  for (const [alias, id] of ALIASES) {
    const stems = alias.split(" ");
    for (let i = 0; i + stems.length <= ws.length; i++) {
      if (stems.every((stem, j) => stemHit(ws[i + j]!, stem))) return WEAPONS.find((w) => w.id === id) ?? null;
    }
  }
  return null;
}

export function armorFor(name: string): ArmorData | null {
  const key = words(name).join(" ");
  return ARMOR_LONG.find((a) => contains(key, a.name)) ?? null;
}

/** Приписка к строке товара: «1d4 колющий · фехтовальное, лёгкое, метательное (20/60 фт)»,
 *  для доспеха — «КД 11 + ЛОВ», «Сил 13», «помеха Скрытности». `null` — в строке нет
 *  оружия или доспеха. Смотрит только название товара — до цены и описания после «—»/«:». */
export function goodsNote(line: string): string | null {
  const m = /^\s*(?:[-•*]|\d+[.)])\s+(.*)$/.exec(line);
  if (!m) return null;
  const head = m[1]!.split(/\s[—–:]\s|,|\(/)[0]!.replace(/\*\*/g, "");
  const w = weaponFor(head);
  if (w) {
    const props = w.properties.length ? ` · ${w.properties.join(", ")}` : "";
    // Свойство мастерства (2024) — для классов с «Мастерством оружия» (0.13.0).
    const mastery = MASTERY[w.mastery]?.name ?? w.mastery;
    const tail = mastery ? ` · мастерство «${mastery}»` : "";
    return `${w.name}: ${w.damage} ${w.damageType}${props}${w.range ? ` (${w.range})` : ""}${tail}`;
  }
  const a = armorFor(head);
  if (!a) return null;
  const ac =
    a.type === "shield" ? `КД +${a.ac}` : a.dex === "all" ? `КД ${a.ac} + ЛОВ` : a.dex === 2 ? `КД ${a.ac} + ЛОВ (не больше 2)` : `КД ${a.ac}`;
  const extra = [a.strength ? `Сил ${a.strength}` : "", a.stealthDisadvantage ? "помеха Скрытности" : ""].filter(Boolean);
  return `${a.name}: ${ac}${extra.length ? ` · ${extra.join(", ")}` : ""}`;
}

const SERVICES = ["комнат", "ночлег", "постел", "ужин", "обед", "завтрак", "еда", "услуг", "совет", "проезд", "переправ", "стрижк", "бан", "конюшн", "постой", "ремонт", "лечени", "урок"];

const COIN_STEMS: [RegExp, string][] = [
  [/^(зм|зол)/, "зм"],
  [/^(см|ср|сер)/, "см"],
  [/^(мм|мед)/, "мм"],
  [/^(пм|плат)/, "пм"],
  [/^(эм|электр)/, "эм"],
];

/** Товар с ценой в строке списка мастера (0.13.0, покупка кнопкой): «— Кинжал — 2 зм»,
 *  «• Верёвка (50 фт): 1 зм 5 см». Название — до цены и описания; цена — первые числа с монетами
 *  после названия. `null` — не строка списка или цены нет. */
export function goodsPrice(line: string): { item: string; price: string } | null {
  const m = /^\s*(?:[-•*—–]|\d+[.)])\s+(.*)$/.exec(line);
  if (!m) return null;
  const body = m[1]!.replace(/\*\*/g, "");
  const cut = /\s[—–:]\s|:\s|\s\(|,/.exec(body);
  const item = (cut ? body.slice(0, cut.index) : body).trim();
  if (!item || item.length > 60 || /\d/.test(item.replace(/\d+\s*фт/g, ""))) return null;
  // Услуги — не вещь в инвентарь: их оплата — заявкой мастеру.
  if (SERVICES.some((stem) => words(item).some((w) => w.startsWith(stem)))) return null;
  const rest = body.slice(item.length);
  // Цена — монеты подряд («1 зм 5 см»); всё после первой не-монеты («, ужин 2 см») — уже не она.
  const parts: string[] = [];
  const re = /(\d+)\s*([а-яё]+)/gi;
  let end = -1;
  let hit: RegExpExecArray | null;
  while ((hit = re.exec(rest))) {
    if (parts.length && rest.slice(end, hit.index).trim() !== "") break;
    const word = hit[2]!.toLowerCase();
    const coin = COIN_STEMS.find(([stem]) => stem.test(word));
    if (!coin) {
      if (parts.length) break;
      continue;
    }
    parts.push(`${hit[1]} ${coin[1]}`);
    end = hit.index + hit[0].length;
  }
  return parts.length ? { item, price: parts.join(" ") } : null;
}
