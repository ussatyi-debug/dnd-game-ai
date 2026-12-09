"""Краткий бестиарий для боя (пак 0.10.1): id, имя, КД, хиты, опыт, ПО, первые атаки;
атаки полями и мультиатака (пак 0.12.0, H3) — для готовых бросков движка.

Источник — data/rules/monsters.json (SRD 5.2.1, CC-BY-4.0). Результат —
crates/master/src/bestiary.generated.rs: константа без разбора JSON во время игры
(веб-версия переводит wasm в JavaScript, большие данные и разбор ей ни к чему).

Запуск: python3 tools/gen_bestiary.py [--check]
"""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "data/rules/monsters.json"
OUT = ROOT / "crates/master/src/bestiary.generated.rs"


def cr_text(v):
    if v is None:
        return "0"
    for frac, text in ((0.125, "1/8"), (0.25, "1/4"), (0.5, "1/2")):
        if abs(v - frac) < 1e-6:
            return text
    return str(int(round(v)))


def esc(s):
    return s.replace("\\", "\\\\").replace('"', '\\"').replace("\n", " ")


# Атака из описания: «Бросок рукопашной атаки: +7, досягаемость 10 фт. Попадание: 11 (2d6 + 4)
# рубящего урона.» (SRD 5.2.1). Урон без кубов («Попадание: 1 колющего урона») — только число.
ATTACK = re.compile(
    r"Бросок (рукопашной|дальнобойной|рукопашной или дальнобойной) атаки(?: заклинанием)?:\s*"
    r"([+−-]\d+)[,.]?\s*(.*?)Попадание:\s*(?:(\d+)(?:\s*\(([^)]*)\))?)?\s*(.*)$",
    re.S,
)
EXTRA = re.compile(r"плюс \d+ \((\d+d\d+)(?:\s*([+−-])\s*(\d+))?\)")
NUM = {"одну": 1, "одна": 1, "один": 1, "две": 2, "два": 2, "три": 3, "четыре": 4, "пять": 5, "шесть": 6, "семь": 7}
KIND = {"рукопашной": "ближняя", "дальнобойной": "дальняя", "рукопашной или дальнобойной": "ближняя или дальняя"}


def dice_parts(text):
    """«2d6 + 4» → ("2d6", 4); «1d4» → ("1d4", 0)."""
    dice = re.findall(r"\d+d\d+", text or "")
    flat = 0
    for sign, n in re.findall(r"([+−-])\s*(\d+)(?!d)", text or ""):
        flat += int(n) if sign == "+" else -int(n)
    return "+".join(dice), flat


def attack_fields(name, desc):
    m = ATTACK.search(desc)
    if not m:
        return None
    kind, bonus, reach, _avg, inner, rest = m.groups()
    dice, flat = dice_parts(inner)
    if not inner and _avg:
        flat = int(_avg)
    # Дополнительный урон той же атаки («плюс 7 (2d6) урона ядом») — кубы к основным.
    for extra, sign, n in EXTRA.findall(rest):
        dice = f"{dice}+{extra}" if dice else extra
        if n:
            flat += int(n) if sign == "+" else -int(n)
    first = rest.split(". ")[0].strip().rstrip(".")
    effect = rest[len(first):].strip(" .")
    return (name, KIND[kind], int(bonus.replace("−", "-")), dice, flat, first, reach.strip().rstrip("."), effect)


def stem(word):
    return re.sub(r"[^а-яa-z]", "", word.lower().replace("ё", "е"))[:3]


def attack_plan(m, attacks):
    """Атак за ход и варианты атаки на каждое место: «три атаки Рывком» → 3 × [Рывок];
    «одну атаку Бородой и одну Адской алебардой» → [Борода], [Алебарда]; «две атаки копьём или
    утренней звездой» → 2 × [копьё, звезда]. Гидра («столько, сколько голов») — 0 (по головам).
    Возвращает (атак за ход, голов, текст мультиатаки, места)."""
    names = [a[0] for a in attacks]
    multi = next((a for a in (m.get("actions") or []) if a["name"].startswith("Мультиатака")), None)
    if not multi:
        return 1, 0, "", [list(range(len(attacks)))] if attacks else []
    text = multi["desc"]
    first = text.split(". ")[0]
    if "сколько" in first and "голов" in first:
        heads = 0
        for t in m.get("traits") or []:
            hm = re.search(r"(\S+) голов", t.get("desc", ""))
            if hm and hm.group(1).lower() in NUM:
                heads = NUM[hm.group(1).lower()]
                break
        bite = [i for i, n in enumerate(names) if stem(n) == "уку"] or list(range(len(attacks)))
        return 0, heads or 5, text, [bite]
    slots = []
    last_end = 0
    for mm in re.finditer(r"(\S+) атак\w*", first):
        n = NUM.get(mm.group(1).lower(), 0)
        if not n:
            continue
        # «две атаки ударом или три атаки…» — второе число — замена, не прибавка.
        if slots and " или " in first[last_end:mm.start()]:
            break
        tail = first[mm.end():]
        tail = re.split(r" и (?:\S+ атак|использует)", tail)[0]
        words = [stem(w) for w in tail.split()]
        opts = [i for i, nm in enumerate(names) if stem(nm.split()[0]) in words]
        if not opts:
            opts = list(range(len(attacks)))
        slots += [opts] * n
        last_end = mm.end()
    if not slots:
        slots = [list(range(len(attacks)))]
    return len(slots), 0, text, slots


def build():
    records = json.loads(SRC.read_text(encoding="utf-8"))["records"]
    lines = [
        "// Создано tools/gen_bestiary.py из data/rules/monsters.json (SRD 5.2.1, CC-BY-4.0). Не править вручную.",
        "",
        "/// id, имя, КД, хиты, опыт, ПО, атаки, модификатор ЛОВ (инициатива), спасброски.",
        "pub(crate) type Beast = (",
        "    &'static str,",
        "    &'static str,",
        "    i32,",
        "    u32,",
        "    u32,",
        "    &'static str,",
        "    &'static str,",
        "    i32,",
        "    &'static str,",
        ");",
        "",
        "pub(crate) const BESTIARY: &[Beast] = &[",
    ]
    plans = []
    for key in sorted(records):
        m = records[key]
        try:
            ac = int(m["ac"][0]["value"])
            hp = int(m["hp"])
        except (KeyError, IndexError, TypeError, ValueError):
            continue
        attacks = []
        for a in (m.get("actions") or [])[:3]:
            name, desc = a.get("name"), a.get("desc")
            if name and desc:
                attacks.append(f"{name}: {desc[:110]}")
        # Модификаторы характеристик и спасбросков (0.11.2: инициатива противников, которую
        # бросает движок, была без модификатора ЛОВ).
        abil = m.get("abilities") or {}
        mod = lambda k: (int(abil.get(k, 10)) - 10) // 2
        prof = {p["id"]: int(p["value"]) for p in (m.get("proficiencies") or []) if "id" in p}
        names = (("str", "СИЛ"), ("dex", "ЛОВ"), ("con", "ТЕЛ"), ("int", "ИНТ"), ("wis", "МДР"), ("cha", "ХАР"))
        saves = " · ".join(f"{ru} {prof.get('saving-throw-' + k, mod(k)):+d}" for k, ru in names)
        fields = [f for f in (attack_fields(a.get("name", ""), a.get("desc", "")) for a in (m.get("actions") or [])) if f]
        if fields:
            per_turn, heads, multi_text, slots = attack_plan(m, fields)
            plans.append((m["id"], per_turn, heads, multi_text, fields, slots))
        lines.append(
            f'    ("{esc(m["id"])}", "{esc(m["name"])}", {ac}, {hp}, {int(m.get("xp") or 0)}, '
            f'"{cr_text(m.get("cr"))}", "{esc("; ".join(attacks))}", {mod("dex")}, "{saves}"),'
        )
    lines.append("];")
    lines += [
        "",
        "/// Атака (пак 0.12.0): название, вид («ближняя», «дальняя», «ближняя или дальняя»), бонус,",
        "/// кубы урона («2d6», «1d6+2d4»), прибавка, урон словами, досягаемость, эффект попадания.",
        "pub(crate) type BeastAttack = (",
        "    &'static str,",
        "    &'static str,",
        "    i32,",
        "    &'static str,",
        "    i32,",
        "    &'static str,",
        "    &'static str,",
        "    &'static str,",
        ");",
        "",
        "/// Атаки за ход: id, атак за ход (0 — по числу голов), голов, мультиатака текстом, атаки,",
        "/// варианты атаки на каждое место (номера в списке атак).",
        "pub(crate) type BeastPlan = (",
        "    &'static str,",
        "    u8,",
        "    u8,",
        "    &'static str,",
        "    &'static [BeastAttack],",
        "    &'static [&'static [u8]],",
        ");",
        "",
        "pub(crate) const BEAST_ATTACKS: &[BeastPlan] = &[",
    ]
    for mid, per_turn, heads, multi_text, fields, slots in plans:
        atks = ", ".join(
            f'("{esc(n)}", "{k}", {b}, "{d}", {f}, "{esc(dm)}", "{esc(r)}", "{esc(e)}")'
            for n, k, b, d, f, dm, r, e in fields
        )
        sl = ", ".join("&[" + ", ".join(str(i) for i in opts) + "]" for opts in slots)
        lines.append(f'    ("{esc(mid)}", {per_turn}, {heads}, "{esc(multi_text)}", &[{atks}], &[{sl}]),')
    lines.append("];")
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    text = build()
    if "--check" in sys.argv:
        if OUT.read_text(encoding="utf-8") != text:
            sys.exit("bestiary.generated.rs устарел: python3 tools/gen_bestiary.py")
    else:
        OUT.write_text(text, encoding="utf-8")
