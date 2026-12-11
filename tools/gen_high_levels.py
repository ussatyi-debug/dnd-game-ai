#!/usr/bin/env python3
"""Умения классов 16–20 уровня и эпические дары для мастера создания (пак 0.13.0, «Данные,
часть 2»). Тексты — из перевода SRD 5.2.1 (data/rules/class_features.json,
class_features_extra.json, feats.json) и Книги игрока своими словами (phb_feats.json).
Выход: src/data/rules/classes/high-levels.generated.ts.

Запуск: python3 tools/gen_high_levels.py
"""
import json
import pathlib

ROOT = pathlib.Path(__file__).resolve().parent.parent
RULES = ROOT / "data" / "rules"
OUT = ROOT / "src" / "data" / "rules" / "classes" / "high-levels.generated.ts"

# Подклассы SRD: id в JSON → id в данных классов мастера создания.
SUBCLASS_IDS = {
    "life-domain": "life",
    "champion": "champion",
    "warrior-of-the-open-hand": "open_hand",
    "oath-of-devotion": "devotion",
    "thief": "thief",
    "draconic-sorcery": "draconic",
}


def records(name):
    return json.loads((RULES / name).read_text(encoding="utf-8"))["records"]


# Единый вид названий даров: «Дар: …».
BOON_NAMES = {
    "boon_of_dimensional_travel": "Дар: Пространственные путешествия",
    "boon_of_irresistible_offense": "Дар: Неотразимое нападение",
    "boon_of_energy_resistance": "Дар: Сопротивление энергии",
    "boon_of_fortitude": "Дар: Стойкость",
    "boon_of_recovery": "Дар: Восстановление",
    "boon_of_skill": "Дар: Навыки",
    "boon_of_speed": "Дар: Скорость",
}


def text_of(desc):
    return " ".join(p.replace("**", "").strip() for p in desc)


def main():
    base = records("class_features.json")
    extra = records("class_features_extra.json")
    classes = {}
    subclasses = {}
    for r in list(base.values()) + list(extra.values()):
        level = r["level"]
        if level < 16 or r["class"] == "campaign":
            continue
        name = r["name"]
        # «Увеличение характеристик» и «Эпический дар» — выбором таланта (asi.16, epic.19).
        if name.startswith("Увеличение характеристик") or name == "Эпический дар":
            continue
        feature = {"level": level, "name": name, "text": text_of(r["desc"])}
        if r.get("subclass"):
            sub = SUBCLASS_IDS.get(r["subclass"])
            if sub:
                subclasses.setdefault(r["class"], {}).setdefault(sub, []).append(feature)
        else:
            classes.setdefault(r["class"], []).append(feature)
    for v in classes.values():
        v.sort(key=lambda f: f["level"])

    feats = []
    for key, r in records("feats.json").items():
        if r["type"] != "epic-boon":
            continue
        feats.append({"id": key.replace("-", "_"), "name": r["name"].replace("Эпический дар: ", "Дар: "),
                      "source": "srd", "text": text_of(r["desc"][1:] if len(r["desc"]) > 1 else r["desc"])})
    for key, r in records("phb_feats.json").items():
        if r["type"] != "epic-boon":
            continue
        feats.append({"id": key.replace("-", "_"), "name": r["name"], "source": "phb",
                      "text": " ".join(m.strip() for m in r["mechanics"])})

    lines = [
        "// Сгенерировано tools/gen_high_levels.py — не править руками.",
        "// Умения классов 16–20 уровня и эпические дары (пак 0.13.0, «Данные, часть 2»).",
        "// SRD 5.2.1 (CC-BY-4.0) в переводе; Книга игрока 2024 — механика своими словами.",
        "",
        'import type { FeatData, Feature } from "../types";',
        "",
        "export const HIGH_FEATURES: Record<string, Feature[]> = "
        + json.dumps(classes, ensure_ascii=False, indent=2)
        + ";",
        "",
        "export const HIGH_SUBCLASS_FEATURES: Record<string, Record<string, Feature[]>> = "
        + json.dumps(subclasses, ensure_ascii=False, indent=2)
        + ";",
        "",
        "export const EPIC_BOONS: FeatData[] = "
        + json.dumps(
            [
                {
                    "id": f["id"],
                    "name": BOON_NAMES.get(f["id"], f["name"]),
                    "source": f["source"],
                    "category": "epic",
                    "minLevel": 19,
                    "text": f["text"],
                    "abilityIncrease": ["strength", "dexterity", "constitution", "intelligence", "wisdom", "charisma"],
                }
                for f in feats
            ],
            ensure_ascii=False,
            indent=2,
        )
        + ";",
        "",
    ]
    OUT.write_text("\n".join(lines), encoding="utf-8")
    print(f"{OUT.relative_to(ROOT)}: классы {sum(len(v) for v in classes.values())}, "
          f"подклассы {sum(len(x) for v in subclasses.values() for x in v.values())}, дары {len(feats)}")


if __name__ == "__main__":
    main()
