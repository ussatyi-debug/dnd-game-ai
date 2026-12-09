#!/usr/bin/env python3
"""Снаряжение SRD 5.2.1 для справочника: data/rules/equipment.json.

Берёт механику из 5e-database (https://github.com/5e-bits/5e-database, папка src/2024/en —
SRD 5.2.1, CC-BY-4.0): цены, вес, урон, КД, свойства, мастерство, применение инструментов.
Названия и тексты — перевод из tools/equipment_ru.py.

Запуск (нужен только Python 3.9+):
    git clone --depth 1 https://github.com/5e-bits/5e-database
    python tools/build_equipment.py 5e-database/src/2024/en
    python tools/build_equipment.py 5e-database/src/2024/en --check   # проверить, что файл свежий
"""

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from equipment_ru import DESC, MASTERY, NAMES, POISON_TYPE, POISON_TYPE_TEXT, POISONS, PROPERTIES, UTILIZE  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "data" / "rules" / "equipment.json"

ATTRIBUTION = (
    "This work includes material from the System Reference Document 5.2.1 (\"SRD 5.2.1\") by "
    "Wizards of the Coast LLC, available at https://www.dndbeyond.com/srd. The SRD 5.2.1 is "
    "licensed under the Creative Commons Attribution 4.0 International License, available at "
    "https://creativecommons.org/licenses/by/4.0/legalcode."
)

UNIT = {"gp": "зм", "sp": "см", "cp": "мм", "ep": "эм", "pp": "пм"}
DAMAGE = {"slashing": "рубящий", "piercing": "колющий", "bludgeoning": "дробящий"}
ABILITY = {"str": "Сила", "dex": "Ловкость", "con": "Телосложение", "int": "Интеллект", "wis": "Мудрость", "cha": "Харизма"}
ARMOR_GROUP = {
    "padded-armor": "light",
    "leather-armor": "light",
    "studded-leather-armor": "light",
    # В данных 5e-database шкурный доспех ошибочно лёгкий; в SRD 5.2.1 он средний.
    "hide-armor": "medium",
    "chain-shirt": "medium",
    "scale-mail": "medium",
    "breastplate": "medium",
    "half-plate-armor": "medium",
    "ring-mail": "heavy",
    "chain-mail": "heavy",
    "splint-armor": "heavy",
    "plate-armor": "heavy",
    "shield": "shield",
}
ARMOR_LABEL = {"light": "Лёгкий доспех", "medium": "Средний доспех", "heavy": "Тяжёлый доспех", "shield": "Щит"}

# Цены и вес, в которых 5e-database расходится с таблицами SRD 5.2.1 (сверено по бесплатным
# правилам 2024 года): id → (количество, монета, вес в фунтах; None — оставить как есть).
FIXES = {
    "javelin": (5, "sp", None),
    "mace": (None, None, 4),
    "spear": (1, "gp", 3),
    "dart": (5, "cp", None),
    "pike": (None, None, 18),
    "hand-crossbow": (75, "gp", 3),
    "longbow": (50, "gp", None),
    "chain-shirt": (None, None, 20),
    "poisoners-kit": (50, "gp", None),
    "viol": (None, None, 1),
    "burglars-pack": (None, None, 42),
    "diplomat-pack": (None, None, 39),
    "entertainers-pack": (None, None, 58.5),
    "alchemists-fire": (50, "gp", None),
    "antitoxin": (None, None, 0),
    "basket": (4, "sp", None),
    "bedroll": (1, "gp", 7),
    "bell": (None, None, 0),
    "blanket": (5, "sp", None),
    "caltrops": (1, "gp", None),
    "chain": (None, None, 10),
    "chest": (5, "gp", 25),
    "climbers-kit": (None, None, 12),
    "clothes-fine": (None, None, 6),
    "clothes-travelers": (2, "gp", None),
    "component-pouch": (25, "gp", 2),
    "parchment": (1, "sp", None),
    "robe": (None, None, 4),
    "spikes-iron": (None, None, 5),
    "sack": (None, None, 0.5),
}
# Применение, которого нет в 5e-database.
EXTRA_UTILIZE = {
    "glassblowers-tools": [{"name": "Discern what a glass object held in the past 24 hours", "dc": {"dc_value": 15}}],
}

# Порядок групп в списке.
GROUPS = [
    "Простое оружие",
    "Воинское оружие",
    "Боеприпасы",
    "Доспехи",
    "Инструменты ремесленника",
    "Прочие инструменты",
    "Музыкальные инструменты",
    "Игровые наборы",
    "Фокусировки",
    "Наборы снаряжения",
    "Снаряжение",
    "Яды",
    "Свойства оружия",
    "Мастерство оружия",
]


def cats(e) -> set:
    return {c["index"] for c in e["equipment_categories"]}


def group(e) -> str:
    c = cats(e)
    if "simple-weapons" in c:
        return "Простое оружие"
    if "martial-weapons" in c:
        return "Воинское оружие"
    if "ammunition" in c:
        return "Боеприпасы"
    if "armor" in c:
        return "Доспехи"
    if "artisans-tools" in c:
        return "Инструменты ремесленника"
    if "musical-instruments" in c:
        return "Музыкальные инструменты"
    if "gaming-sets" in c:
        return "Игровые наборы"
    if "other-tools" in c or "tools" in c:
        return "Прочие инструменты"
    if c & {"arcane-foci", "druidic-foci", "holy-symbols"}:
        return "Фокусировки"
    if e["index"].endswith("-pack"):
        return "Наборы снаряжения"
    return "Снаряжение"


def number(n) -> str:
    if n == 58.5:
        return "58½"
    if n == 0.25:
        return "¼"
    if n == 0.5:
        return "½"
    if isinstance(n, float) and n % 1 == 0.5:
        return f"{int(n)}½"
    return str(int(n)) if float(n).is_integer() else str(n)


def name(index: str) -> str:
    if index not in NAMES:
        raise SystemExit(f"нет перевода названия: {index}")
    return NAMES[index]


def weapon_stats(e) -> list:
    out = []
    kind = "Простое" if "simple-weapons" in cats(e) else "Воинское"
    kind += " дальнобойное оружие" if "ranged-weapons" in cats(e) else " рукопашное оружие"
    out.append(kind)
    dmg = e["damage"]
    line = f"Урон: {dmg['damage_dice']} {DAMAGE[dmg['damage_type']['index']]}"
    if "two_handed_damage" in e:
        line += f" (двумя руками {e['two_handed_damage']['damage_dice']})"
    out.append(line)
    props = []
    for p in e.get("properties", []):
        label = PROPERTIES[p["index"]][0].lower()
        if p["index"] == "versatile" and "two_handed_damage" in e:
            label += f" ({e['two_handed_damage']['damage_dice']})"
        if p["index"] == "two-handed" and e["index"] == "lance":
            label += " (если не верхом)"
        props.append(label)
    if props:
        out.append("Свойства: " + ", ".join(props))
    rng = e.get("throw_range") or (e.get("range") if e.get("range", {}).get("long") else None)
    if rng:
        out.append(f"Дистанция: {rng['normal']}/{rng['long']} фт")
    if "ammunition" in e:
        out.append("Боеприпасы: " + name(e["ammunition"]["index"]).lower())
    out.append("Мастерство: " + MASTERY[e["mastery"]["index"]][0])
    return out


def armor_stats(e) -> list:
    kind = ARMOR_GROUP[e["index"]]
    ac = e["armor_class"]
    out = [ARMOR_LABEL[kind]]
    if kind == "shield":
        out.append(f"КД: +{ac['base']}")
    elif kind == "light":
        out.append(f"КД: {ac['base']} + модификатор Ловкости")
    elif kind == "medium":
        out.append(f"КД: {ac['base']} + модификатор Ловкости (не больше 2)")
    else:
        out.append(f"КД: {ac['base']}")
    if e.get("str_minimum"):
        out.append(f"Сила: {e['str_minimum']} (иначе скорость −10 фт)")
    if e.get("stealth_disadvantage"):
        out.append("Скрытность: помеха")
    times = {"light": ("1 мин", "1 мин"), "medium": ("5 мин", "1 мин"), "heavy": ("10 мин", "5 мин"), "shield": ("действие Использование", "действие Использование")}
    on, off = times[kind]
    out.append(f"Надеть / снять: {on} / {off}")
    return out


def tool_stats(e) -> list:
    out = []
    if "ability" in e:
        out.append("Характеристика: " + ABILITY[e["ability"]["index"]])
    for u in e.get("utilize", []):
        label = UTILIZE.get(u["name"])
        if label is None:
            raise SystemExit(f"нет перевода применения: {u['name']!r}")
        out.append(f"Применение: {label} (КС {u['dc']['dc_value']})")
    if e.get("craft"):
        out.append("Изготовление: " + ", ".join(name(c["index"]).lower() for c in e["craft"]))
    return out


def equipment(src: Path) -> list:
    items = json.loads((src / "5e-SRD-Equipment.json").read_text(encoding="utf-8"))
    out = []
    for e in items:
        qty, unit, weight = FIXES.get(e["index"], (None, None, None))
        if qty is not None:
            e["cost"] = {"quantity": qty, "unit": unit}
        if weight is not None:
            e["weight"] = weight
        if e["index"] in EXTRA_UTILIZE:
            e["utilize"] = e.get("utilize", []) + EXTRA_UTILIZE[e["index"]]
        g = group(e)
        stats = []
        if "damage" in e:
            stats = weapon_stats(e)
        elif "armor_class" in e:
            stats = armor_stats(e)
        else:
            stats = tool_stats(e)
        if "quantity" in e:
            stats.insert(0, f"В комплекте: {e['quantity']} шт.")
        if "storage" in e:
            stats.append("Хранение: " + name(e["storage"]["index"]).lower())
        cost = e["cost"]
        stats.append(f"Цена: {cost['quantity']} {UNIT[cost['unit']]}")
        if e.get("weight"):
            stats.append(f"Вес: {number(e['weight'])} фнт.")
        desc = DESC.get(e["index"], [])
        if g in ("Инструменты ремесленника", "Прочие инструменты", "Игровые наборы", "Музыкальные инструменты"):
            desc = desc + [
                "Владение инструментом добавляет бонус мастерства к проверкам с ним. Если у вас есть и "
                "владение подходящим навыком, проверка совершается с преимуществом."
            ]
        if "description" in e and e["index"] not in DESC and not stats:
            raise SystemExit(f"нет перевода описания: {e['index']}")
        out.append(
            {
                "id": e["index"],
                "name": name(e["index"]),
                "name_en": e["name"],
                "group": g,
                "stats": stats,
                "desc": desc,
            }
        )
    return out


def poisons(src: Path) -> list:
    out = []
    for p in json.loads((src / "5e-SRD-Poisons.json").read_text(encoding="utf-8")):
        ru, text = POISONS[p["index"]]
        out.append(
            {
                "id": "poison-" + p["index"],
                "name": ru,
                "name_en": p["name"],
                "group": "Яды",
                "stats": [f"Тип: {POISON_TYPE[p['type']]}", f"Цена за дозу: {p['cost']} зм"],
                "desc": [text, POISON_TYPE_TEXT[p["type"]]],
            }
        )
    return out


def rules(src: Path) -> list:
    out = []
    for file, table, prefix, grp in (
        ("Weapon-Properties", PROPERTIES, "property-", "Свойства оружия"),
        ("Weapon-Mastery-Properties", MASTERY, "mastery-", "Мастерство оружия"),
    ):
        for p in json.loads((src / f"5e-SRD-{file}.json").read_text(encoding="utf-8")):
            ru, text = table[p["index"]]
            desc = [text]
            if grp == "Мастерство оружия":
                desc.append(
                    "Свойство мастерства оружия можно использовать, только если у вас есть умение «Мастерство "
                    "оружия» и вы выбрали этот вид оружия."
                )
            out.append({"id": prefix + p["index"], "name": ru, "name_en": p["name"], "group": grp, "stats": [], "desc": desc})
    return out


def build(src: Path) -> str:
    records = equipment(src) + poisons(src) + rules(src)
    order = {g: i for i, g in enumerate(GROUPS)}
    records.sort(key=lambda r: (order[r["group"]], r["name"]))
    doc = {
        "source": "SRD 5.2.1",
        "license": "CC-BY-4.0",
        "attribution": ATTRIBUTION,
        "groups": GROUPS,
        "records": {r["id"]: r for r in records},
    }
    return json.dumps(doc, ensure_ascii=False, indent=1) + "\n"


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    if len(args) != 1:
        raise SystemExit(__doc__)
    text = build(Path(args[0]))
    if "--check" in sys.argv:
        if OUT.read_text(encoding="utf-8") != text:
            raise SystemExit("data/rules/equipment.json устарел: перезапустите tools/build_equipment.py")
        print("equipment.json свежий")
        return
    OUT.write_text(text, encoding="utf-8")
    print(f"{OUT.relative_to(ROOT)}: {len(json.loads(text)['records'])} записей")


if __name__ == "__main__":
    main()
