// Характеристики оружия и доспехов к строкам списка товаров в ответе мастера (0.11.1): мастер
// описывает товар словами, урон и свойства игра дописывает сама из таблицы правил — точно и
// одинаково с движком (там та же таблица и те же другие названия, crates/engine/src/weapons).

import { ARMOR, WEAPONS } from "../data/rules/common.ts";
import type { ArmorData, WeaponData } from "../data/rules/types.ts";

const fold = (t: string) => t.toLowerCase().replace(/ё/g, "е");
const words = (t: string) => fold(t).split(/[^a-zа-я0-9]+/i).filter(Boolean);

/** Другие названия оружия: основа слова → id (как в движке). */
const ALIASES: [string, string][] = [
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

/** Оружие по названию предмета: полное название, затем другие названия. */
export function weaponFor(name: string): WeaponData | null {
  const ws = words(name);
  const key = ws.join(" ");
  if (!key || ws.some((w) => AMMO.some((a) => w.startsWith(a)))) return null;
  const full = WEAPONS_LONG.find((w) => contains(key, w.name));
  if (full) return full;
  for (const [stem, id] of ALIASES) {
    if (ws.some((w) => w.startsWith(stem) && w.length <= stem.length + 3 && !NOT_WEAPONS.has(w))) {
      return WEAPONS.find((w) => w.id === id) ?? null;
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
    return `${w.name}: ${w.damage} ${w.damageType}${props}${w.range ? ` (${w.range})` : ""}`;
  }
  const a = armorFor(head);
  if (!a) return null;
  const ac =
    a.type === "shield" ? `КД +${a.ac}` : a.dex === "all" ? `КД ${a.ac} + ЛОВ` : a.dex === 2 ? `КД ${a.ac} + ЛОВ (не больше 2)` : `КД ${a.ac}`;
  const extra = [a.strength ? `Сил ${a.strength}` : "", a.stealthDisadvantage ? "помеха Скрытности" : ""].filter(Boolean);
  return `${a.name}: ${ac}${extra.length ? ` · ${extra.join(", ")}` : ""}`;
}
