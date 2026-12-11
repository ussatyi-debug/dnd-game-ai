// Все классы правил 2024 года.

import type { ClassData } from "../types";
import { BARD, CLERIC, DRUID, SORCERER, WARLOCK, WIZARD } from "./casters.ts";
import { PALADIN, RANGER } from "./half.ts";
import { BARBARIAN, FIGHTER, MONK, ROGUE } from "./martial.ts";
import { asi } from "./helpers.ts";
import { HIGH_FEATURES, HIGH_SUBCLASS_FEATURES } from "./high-levels.generated.ts";
import { PHB_SUBCLASSES } from "./phb-subclasses.generated.ts";

export { INVOCATIONS, METAMAGIC } from "./casters.ts";

export const CLASSES: ClassData[] = [BARBARIAN, BARD, CLERIC, DRUID, FIGHTER, MONK, PALADIN, RANGER, ROGUE, SORCERER, WARLOCK, WIZARD];

// Уровни 16–20 (пак 0.13.0, «Данные, часть 2»): увеличение характеристик на 16, эпический дар
// на 19 (талант-дар или другой подходящий), умения класса и подкласса SRD.
for (const cls of CLASSES) {
  if (!cls.features.some((f) => f.level === 16 && f.choices?.some((c) => c.kind === "feat"))) cls.features.push(...asi([16]));
  cls.features.push({
    level: 19,
    name: "Эпический дар",
    text: "Талант «Эпический дар» или другой талант, требованиям которого вы соответствуете. Дар поднимает характеристику до 30.",
    choices: [{ id: "epic.19", label: "Эпический дар", kind: "feat" as const, count: 1, from: ["epic", "general"] }],
  });
  cls.features.push(...(HIGH_FEATURES[cls.id] ?? []));
  for (const sub of cls.subclasses) sub.features.push(...(HIGH_SUBCLASS_FEATURES[cls.id]?.[sub.id] ?? []));
  cls.features.sort((a, b) => a.level - b.level);
}

// Подклассы Книги игрока 2024 года — после подкласса SRD.
for (const cls of CLASSES) cls.subclasses.push(...(PHB_SUBCLASSES[cls.id] ?? []));

export const CLASS_BY_ID = new Map(CLASSES.map((c) => [c.id, c]));
