// Таблица оружия и доспехов для движка из src/data/rules/common.ts (один источник для
// интерфейса и движка). Запуск: node --experimental-strip-types scripts/build-weapons.ts

import { writeFileSync } from "node:fs";
import { ARMOR, MASTERY, WEAPONS } from "../src/data/rules/common.ts";

const q = (s: string) => JSON.stringify(s);
const lines: string[] = [
  "// Сгенерировано scripts/build-weapons.ts из src/data/rules/common.ts — не править руками.",
  "",
  "use super::{ArmorRow, WeaponRow};",
  "",
  "pub(super) const WEAPONS: &[WeaponRow] = &[",
];
for (const w of WEAPONS) {
  const mastery = MASTERY[w.mastery]?.name ?? "";
  lines.push(
    `    WeaponRow { id: ${q(w.id)}, name: ${q(w.name)}, martial: ${w.category === "martial"}, ranged: ${w.ranged}, damage: ${q(w.damage)}, damage_type: ${q(w.damageType)}, properties: &[${w.properties.map(q).join(", ")}], mastery: ${q(mastery)}, range: ${q(w.range ?? "")} },`,
  );
}
lines.push("];", "", "pub(super) const ARMOR: &[ArmorRow] = &[");
for (const a of ARMOR) {
  const dex = a.dex === "all" ? -1 : a.dex;
  lines.push(
    `    ArmorRow { id: ${q(a.id)}, name: ${q(a.name)}, kind: ${q(a.type)}, ac: ${a.ac}, dex_cap: ${dex}, strength: ${a.strength ?? 0}, stealth_disadvantage: ${a.stealthDisadvantage ?? false} },`,
  );
}
lines.push("];", "");
writeFileSync("crates/engine/src/weapons/table.generated.rs", lines.join("\n"));
console.log(`оружия ${WEAPONS.length}, доспехов ${ARMOR.length}`);
