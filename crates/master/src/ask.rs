//! Заявка игрока этого хода (решения владельца 25–26.11.2026): бросок игрока с итогом по листу
//! героя, просьба описать сцену, вступление новой игры. Из неё движок строит заявку мастеру и
//! проверяет его ответ до показа игроку.
//!
//! Броски игрока (пак 0.10.8, схема «вариант 3»):
//! - путь A — мастер объявил бросок командой `expect_roll`: число берётся из заявки любой длины;
//! - путь B — броска не объявлено, но в заявке навык или спасбросок рядом с числом;
//! - путь C — числа есть, а бросок не определён: мастер видит «[ЧИСЛА В ЗАЯВКЕ: …]» и сам
//!   просит итог командой `roll_total` (или переспрашивает игрока).
//!
//! Число, за которым сразу идёт слово («10 монет», «3 шага»), — не бросок.

use crate::rolls::{ability_word, skill_in, stem};
use dnd_engine::{DiceExpr, ExpectedRoll, PlayerRoll, PlayerRollSource, Session, Term, TurnAsk};
use serde_json::Value;

/// Служебная заявка начала игры (её шлёт интерфейс).
pub const OPENING_MARK: &str = "[Начало игры]";
/// Вступление короче — сцена не описана (тест 25.11.2026: две фразы и «***»).
const OPENING_MIN_CHARS: usize = 500;
/// Ответ на просьбу описать короче — описания нет.
const DESCRIBE_MIN_CHARS: usize = 200;
/// Сколько слов может стоять между навыком и числом в пути B («внимательность, на кубе 19»).
const PAIR_DISTANCE: usize = 3;

/// Слова, после которых число остаётся «голым» (бросок): «18 и 7», «17 на скрытность».
const CONNECTORS: &[&str] = &[
    "и",
    "на",
    "по",
    "с",
    "со",
    "в",
    "а",
    "это",
    "итог",
    "итого",
    "результат",
    "выпало",
    "выпадает",
    "вышло",
    "кубе",
    "куб",
    "или",
    "ну",
    "же",
    "у",
    "мой",
    "моя",
    "мое",
];

fn fold(text: &str) -> String {
    text.to_lowercase().replace('ё', "е")
}

fn words(text: &str) -> Vec<String> {
    fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Слово заявки и его место в тексте.
#[derive(Debug, Clone)]
struct Token {
    word: String,
    start: usize,
    end: usize,
    /// Перед словом знак препинания («17 — везунчик», «14, и слушаю»).
    gap: bool,
    /// Число — куб записи лотка «8d6: 2 + 5 + …» с этими гранями.
    sides: Option<u32>,
    /// Число — сумма записи лотка («= 27»): не бросок.
    sum: bool,
}

impl Token {
    fn number(&self) -> Option<i32> {
        if self.word.len() <= 3 && self.word.bytes().all(|b| b.is_ascii_digit()) {
            self.word.parse().ok()
        } else {
            None
        }
    }
}

fn tokens(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut start = None;
    let mut gap = false;
    let token = |s: usize, e: usize, gap: bool| Token {
        word: fold(&text[s..e]),
        start: s,
        end: e,
        gap,
        sides: None,
        sum: false,
    };
    for (i, c) in text.char_indices() {
        if c.is_alphanumeric() {
            start.get_or_insert(i);
            continue;
        }
        if let Some(s) = start.take() {
            out.push(token(s, i, gap));
            gap = false;
        }
        if !c.is_whitespace() {
            gap = true;
        }
    }
    if let Some(s) = start {
        out.push(token(s, text.len(), gap));
    }
    mark_tray(text, &mut out);
    out
}

/// Запись кубов «8d6», «d20», «2д6»: (число кубов, грани).
fn dice_word(word: &str) -> Option<(u32, u32)> {
    let at = word.find(['d', 'д', 'к'])?;
    let (count, rest) = word.split_at(at);
    let sides = rest.trim_start_matches(['d', 'д', 'к']);
    let count = if count.is_empty() { 1 } else { count.parse().ok()? };
    let sides: u32 = sides.parse().ok()?;
    (count > 0 && sides > 1).then_some((count, sides))
}

/// Записи лотка «8d6: 2 + 5 + 3 = 10»: кубы помечаются гранями, сумма — «не бросок».
fn mark_tray(text: &str, toks: &mut [Token]) {
    let mut i = 0;
    while i < toks.len() {
        let Some((_, sides)) = dice_word(&toks[i].word) else {
            i += 1;
            continue;
        };
        let mut j = i + 1;
        let mut prev_end = toks[i].end;
        let mut first = true;
        let mut after_and = false;
        while j < toks.len() {
            // Пара d20 из лотка: «2d20: 12 и 15».
            if !first
                && toks[j].word == "и"
                && toks.get(j + 1).is_some_and(|t| t.number().is_some())
                && text[prev_end..toks[j].start].trim().is_empty()
            {
                prev_end = toks[j].end;
                after_and = true;
                j += 1;
                continue;
            }
            if toks[j].number().is_none() {
                break;
            }
            let sep = text[prev_end..toks[j].start].trim();
            if sep.contains('=') {
                toks[j].sum = true;
                j += 1;
                break;
            }
            let fits = if first {
                sep == ":" || sep.is_empty()
            } else {
                sep == "+" || sep == "," || (after_and && sep.is_empty())
            };
            after_and = false;
            if !fits {
                break;
            }
            toks[j].sides = Some(sides);
            prev_end = toks[j].end;
            first = false;
            j += 1;
        }
        i = j.max(i + 1);
    }
}

/// Слово самого броска: навык, спасбросок, характеристика, режим.
fn roll_word(word: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "спас",
        "атак",
        "урон",
        "иниц",
        "преимущ",
        "помех",
        "везунч",
        "провер",
        "бросок",
        "крит",
        "d20",
        "к20",
        "д20",
        "попадан",
        "общ",
        "итог",
        "всего",
    ];
    PREFIXES.iter().any(|p| word.starts_with(p))
        || ability_word(word).is_some()
        || skill_in(&[word.to_string()]).is_some()
        || dice_word(word).is_some()
}

/// Индексы «голых» чисел: за числом нет слова-предмета («10 монет», «12 футов», «2 часа»);
/// сумма записи лотка — не бросок.
fn bare_numbers(toks: &[Token]) -> Vec<usize> {
    (0..toks.len())
        .filter(|&i| toks[i].number().is_some() && !toks[i].sum)
        .filter(|&i| {
            toks[i].sides.is_some()
                || match toks.get(i + 1) {
                    None => true,
                    Some(next) => {
                        next.gap
                            || next.number().is_some()
                            || CONNECTORS.contains(&next.word.as_str())
                            || roll_word(&next.word)
                    }
                }
        })
        .collect()
}

/// Число игрока: значение и грани куба, если оно из записи лотка.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Num {
    value: i32,
    sides: Option<u32>,
}

/// Числа для куба с этими гранями: из записей лотка — только с теми же гранями.
fn fitting(numbers: &[Num], sides: u32) -> Vec<i32> {
    numbers.iter().filter(|n| n.sides.is_none_or(|s| s == sides)).map(|n| n.value).collect()
}

/// Режим броска d20.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Normal,
    Advantage,
    Disadvantage,
}

impl Mode {
    fn parse(text: &str) -> Option<Mode> {
        match fold(text.trim()).as_str() {
            "" | "normal" => Some(Mode::Normal),
            "advantage" | "adv" | "преимущество" => Some(Mode::Advantage),
            "disadvantage" | "dis" | "помеха" => Some(Mode::Disadvantage),
            _ => None,
        }
    }

    /// Режим из слов игрока («с преимуществом», «везунчик», «с помехой»), иначе объявленный.
    fn of(words: &[String], declared: Mode) -> (Mode, bool) {
        let lucky = words.iter().any(|w| w.starts_with("везунч"));
        let adv = lucky || words.iter().any(|w| w.starts_with("преимущ"));
        let dis = words.iter().any(|w| w.starts_with("помех"));
        let mode = match (adv, dis) {
            (true, false) => Mode::Advantage,
            (false, true) => Mode::Disadvantage,
            (true, true) => Mode::Normal,
            (false, false) => declared,
        };
        (mode, lucky)
    }
}

/// Игрок назвал итог, а не куб: «17 общее», «итог 19», «всего 21», «с модификатором».
fn says_total(words: &[String]) -> bool {
    words.iter().any(|w| {
        w.starts_with("общ")
            || w.starts_with("итог")
            || w == "всего"
            || w.starts_with("модификатор")
    })
}

/// Куб d20 из чисел игрока: одно число — уже выбранный куб; два — больший при преимуществе,
/// меньший при помехе; «17 — преимущество (8 и 17)» — первое число.
fn pick_d20(numbers: &[i32], mode: Mode, lucky: bool) -> Option<(i32, String)> {
    let label = |pair: Option<(i32, i32)>| {
        let base = match (mode, lucky) {
            (_, true) => "Везунчик".to_string(),
            (Mode::Advantage, _) => "с преимуществом".to_string(),
            (Mode::Disadvantage, _) => "с помехой".to_string(),
            (Mode::Normal, _) => String::new(),
        };
        match pair {
            Some((a, b)) if !base.is_empty() => format!("{base} ({a} и {b})"),
            _ => base,
        }
    };
    if numbers.iter().any(|n| !(1..=20).contains(n)) {
        return None;
    }
    match *numbers {
        [one] => Some((one, label(None))),
        [a, b] if mode != Mode::Normal => {
            let die = if mode == Mode::Advantage { a.max(b) } else { a.min(b) };
            Some((die, label(Some((a, b)))))
        }
        [first, a, b] if mode != Mode::Normal && (first == a || first == b) => {
            Some((first, label(Some((a, b)))))
        }
        _ => None,
    }
}

/// Кубы выражения: всего кубов и наибольшая грань.
/// Кубы `dice` содержат все кубы `sheet` и ещё хотя бы один: «1d4+4d6» над «1d4».
fn covers(dice: &str, sheet: &str) -> bool {
    let counts = |d: &str| -> Option<std::collections::BTreeMap<u32, u32>> {
        let expr = DiceExpr::parse(d).ok()?;
        let mut map = std::collections::BTreeMap::new();
        for term in expr.terms() {
            if let Term::Dice { count, sides, negative: false } = term {
                *map.entry(*sides).or_insert(0) += *count;
            }
        }
        Some(map)
    };
    let (Some(have), Some(need)) = (counts(dice), counts(sheet)) else { return false };
    let more = have.values().sum::<u32>() > need.values().sum::<u32>();
    more && need.iter().all(|(s, n)| have.get(s).is_some_and(|h| h >= n))
}

fn dice_size(dice: &str) -> Option<(i32, i32)> {
    let expr = DiceExpr::parse(dice).ok()?;
    let (mut count, mut sides) = (0i32, 0i32);
    for term in expr.terms() {
        if let Term::Dice { count: c, sides: s, negative: false } = term {
            count += i32::try_from(*c).ok()?;
            sides = sides.max(i32::try_from(*s).ok()?);
        }
    }
    (count > 0).then_some((count, sides))
}

/// Кубы урона из чисел игрока: по числу на куб, вдвое больше (крит) или одна сумма.
fn pick_damage(numbers: &[i32], dice: &str) -> Option<(Vec<i32>, String)> {
    let (count, sides) = dice_size(dice)?;
    if numbers.is_empty() || numbers.iter().any(|n| *n < 1) {
        return None;
    }
    let each = numbers.iter().all(|n| *n <= sides);
    let len = i32::try_from(numbers.len()).ok()?;
    if each && len == count {
        return Some((numbers.to_vec(), String::new()));
    }
    if each && len == 2 * count {
        return Some((numbers.to_vec(), "крит".into()));
    }
    match *numbers {
        [sum] if (count..=count * sides).contains(&sum) => Some((vec![sum], String::new())),
        _ => None,
    }
}

/// Кубы на каждое попадание серии атак героя: на обычное — кубы урона из листа, на крит —
/// вдвое. `None` — урон не от серии этого или прошлого хода.
fn series_groups(session: &Session, sheet: &crate::rolls::SheetRoll) -> Option<(Vec<i32>, i32)> {
    if sheet.d20 || !fold(&sheet.label).starts_with("урон") {
        return None;
    }
    let hits = session.hero_series_hits(&sheet.label)?;
    let (per, sides) = dice_size(&sheet.dice)?;
    Some((hits.iter().map(|crit| if *crit { 2 * per } else { per }).collect(), sides))
}

/// Объявление урона серии: («3d10», попаданий, критов).
fn series_dice(
    session: &Session,
    sheet: &crate::rolls::SheetRoll,
) -> Option<(String, usize, usize)> {
    let (groups, sides) = series_groups(session, sheet)?;
    let per = dice_size(&sheet.dice)?.0;
    let all: i32 = groups.iter().sum();
    let crits = groups.iter().filter(|g| **g > per).count();
    Some((format!("{all}d{sides}"), groups.len(), crits))
}

/// Кубы игрока, разложенные по попаданиям серии: суммы кубов каждого попадания.
fn series_each(
    session: &Session,
    sheet: &crate::rolls::SheetRoll,
    numbers: &[i32],
) -> Option<Vec<i32>> {
    let (groups, sides) = series_groups(session, sheet)?;
    let need: i32 = groups.iter().sum();
    if i32::try_from(numbers.len()).ok()? != need
        || numbers.iter().any(|n| !(1..=sides).contains(n))
    {
        return None;
    }
    let mut at = 0;
    let mut out = Vec::new();
    for g in groups {
        let g = usize::try_from(g).ok()?;
        out.push(numbers[at..at + g].iter().sum());
        at += g;
    }
    Some(out)
}

/// Урон нескольких попаданий: по кубам на каждое (группами подряд) или суммой на каждое.
fn pick_hits(numbers: &[i32], dice: &str, hits: usize) -> Option<Vec<i32>> {
    let (count, sides) = dice_size(dice)?;
    let per = usize::try_from(count).ok()?;
    if numbers.iter().any(|n| *n < 1) {
        return None;
    }
    if numbers.len() == hits * per && numbers.iter().all(|n| *n <= sides) {
        return Some(numbers.chunks(per).map(|c| c.iter().sum()).collect());
    }
    (numbers.len() == hits && numbers.iter().all(|n| (count..=count * sides).contains(n)))
        .then(|| numbers.to_vec())
}

/// Что бросает игрок: из объявления мастера, команды `roll_total` или пары в заявке.
#[derive(Debug, Clone, Default)]
struct RollAsk {
    what: String,
    /// Кубы без модификатора («2d6»); пусто — d20 или кубы урона из листа.
    dice: String,
    /// Круг ячейки заклинания (0 — по листу).
    level: u8,
    /// Бросков за раз (лучи, атаки, попадания); 0 и 1 — один.
    count: u32,
    /// d4 «Благословения» или «Порчи», брошенный движком при объявлении (0.13.0).
    bonus: i32,
}

/// Бросок героя по числам игрока с d4 «Благословения» или «Порчи» (0.13.0): d4 идёт в
/// модификатор броска d20, в строке — пометкой.
fn roll_of(
    session: &Session,
    ask: &RollAsk,
    mode: (Mode, bool),
    numbers: &[Num],
    total: bool,
    source: PlayerRollSource,
) -> Result<PlayerRoll, String> {
    let mut roll = roll_of_raw(session, ask, mode, numbers, total, source)?;
    if ask.bonus != 0 && roll.d20 && !roll.given_total {
        roll.modifier += ask.bonus;
        let word = if ask.bonus > 0 {
            format!("«Благословение» +{} (d4)", ask.bonus)
        } else {
            format!("«Порча» {} (d4)", ask.bonus)
        };
        roll.mode = if roll.mode.is_empty() { word } else { format!("{}, {word}", roll.mode) };
    }
    Ok(roll)
}

/// Бросок героя по числам игрока. Ошибка — почему итога нет.
fn roll_of_raw(
    session: &Session,
    ask: &RollAsk,
    (mode, lucky): (Mode, bool),
    numbers: &[Num],
    total: bool,
    source: PlayerRollSource,
) -> Result<PlayerRoll, String> {
    let sheet = crate::rolls::hero_roll_at(session, &ask.what, ask.level)?;
    let shown = |n: &[i32]| n.iter().map(i32::to_string).collect::<Vec<_>>().join(", ");
    let count = usize::try_from(ask.count.max(1)).unwrap_or(1);
    // «1d20» в объявлении атаки или проверки — тот же d20 (0.11.3: Haiku объявил лучи
    // «dice: 1d20, count: 3» — три атаки ушли одной суммой).
    let base = PlayerRoll {
        label: sheet.label.clone(),
        modifier: sheet.modifier,
        d20: sheet.d20 && (ask.dice.trim().is_empty() || dice_size(&ask.dice) == Some((1, 20))),
        source,
        ..PlayerRoll::default()
    };
    // «17 общее» — игрок назвал итог: модификатор уже в нём.
    if total && count == 1 {
        if let [one] = numbers {
            return Ok(PlayerRoll { dice: vec![one.value], given_total: true, ..base });
        }
    }
    if base.d20 {
        let numbers = fitting(numbers, 20);
        if count > 1 {
            if numbers.len() != count || numbers.iter().any(|n| !(1..=20).contains(n)) {
                return Err(format!(
                    "числа {} — не {count} бросков d20: нужно {count} чисел 1–20",
                    shown(&numbers)
                ));
            }
            return Ok(PlayerRoll { dice: numbers.clone(), each: numbers, ..base });
        }
        let (die, mode) = pick_d20(&numbers, mode, lucky).ok_or_else(|| {
            format!(
                "числа {} — не бросок d20: одно число 1–20, или два при преимуществе или помехе \
(укажи mode)",
                shown(&numbers)
            )
        })?;
        return Ok(PlayerRoll { dice: vec![die], mode, ..base });
    }
    let kind = if ask.dice.trim().is_empty() { sheet.dice.as_str() } else { ask.dice.as_str() };
    if kind.is_empty() {
        return Err(format!("у «{}» нет кубов в листе — укажи dice", sheet.label));
    }
    let sides = dice_size(kind).map_or(0, |(_, s)| s.unsigned_abs());
    let numbers = fitting(numbers, sides);
    if let Some(each) = series_each(session, &sheet, &numbers) {
        return Ok(PlayerRoll { dice: numbers, each, ..base });
    }
    if count > 1 {
        let each = pick_hits(&numbers, kind, count).ok_or_else(|| {
            format!("числа {} — не {count} бросков {kind}: по {kind} на каждый", shown(&numbers))
        })?;
        return Ok(PlayerRoll { dice: numbers, each, ..base });
    }
    let (dice, mut mode) = pick_damage(&numbers, kind)
        .ok_or_else(|| format!("числа {} — не бросок {kind}", shown(&numbers)))?;
    // Крит — только у урона: две кости хитов вместо одной — просто две кости (0.12.0, тест на
    // Sonnet: «кость хитов (крит)»).
    if !fold(&sheet.label).starts_with("урон") {
        mode.clear();
    }
    Ok(PlayerRoll { dice, mode, ..base })
}

/// Строка броска для мастера: «[БРОСОК ИГРОКА] Внимательность — итог 19 (модификатор +1 уже
/// прибавлен; к итогу ничего не прибавляй)».
pub fn roll_line(roll: &PlayerRoll) -> String {
    let mode = if roll.mode.is_empty() { String::new() } else { format!(", {}", roll.mode) };
    if roll.given_total {
        return format!(
            "[БРОСОК ИГРОКА] {}{mode} — итог {} (игрок назвал итог с модификатором; к итогу \
ничего не прибавляй){}",
            roll.label,
            roll.total(),
            check_hint(roll)
        );
    }
    let list = |v: &[i32]| v.iter().map(i32::to_string).collect::<Vec<_>>().join(", ");
    if !roll.each.is_empty() && roll.d20 {
        let naturals: Vec<String> = roll
            .each
            .iter()
            .enumerate()
            .filter(|(_, d)| **d == 20 || **d == 1)
            .map(|(i, d)| format!("бросок {} — натуральная {d}", i + 1))
            .collect();
        let naturals =
            if naturals.is_empty() { String::new() } else { format!("; {}", naturals.join(", ")) };
        return format!(
            "[БРОСОК ИГРОКА] {}{mode} — итоги по порядку: {}{naturals} (модификатор {:+} уже \
прибавлен к каждому; ничего не прибавляй)",
            roll.label,
            list(&roll.totals()),
            roll.modifier
        );
    }
    if !roll.each.is_empty() {
        return format!(
            "[БРОСОК ИГРОКА] {}{mode} — итог {} (по броскам: {}; модификатор {:+} уже прибавлен к \
каждому; к итогу ничего не прибавляй)",
            roll.label,
            roll.total(),
            list(&roll.totals()),
            roll.modifier
        );
    }
    let natural = match roll.natural() {
        Some(20) => ", натуральная 20",
        Some(1) => ", натуральная 1",
        _ => "",
    };
    format!(
        "[БРОСОК ИГРОКА] {}{mode} — итог {}{natural} (модификатор {:+} уже прибавлен; к итогу \
ничего не прибавляй){}",
        roll.label,
        roll.total(),
        roll.modifier,
        check_hint(roll)
    )
}

/// Подсказка к итогу проверки или спасброска (0.11.2, Haiku при Проницательности 4 рассказал
/// много нового): КС мастер решает сам, но итог ниже 10 — провал при любой обычной КС, 20 и
/// выше — успех почти при любой.
fn check_hint(roll: &PlayerRoll) -> String {
    let label = fold(&roll.label);
    let not_check = ["атак", "урон", "лечен", "инициатив", "кост", "спасбросок от смерт"];
    if !roll.d20 || not_check.iter().any(|w| label.starts_with(w)) {
        return String::new();
    }
    match roll.total() {
        t if t <= 9 => ". Итог ниже 10 — провал при любой обычной КС: герой не узнаёт и не \
добивается ничего сверх очевидного"
            .into(),
        t if t >= 20 => ". Итог 20+ — успех почти при любой КС".into(),
        _ => ". Сравни с КС, решённой до броска: лёгкая 10, средняя 15, трудная 20".into(),
    }
}

/// Итог броска игрока этого хода для лога лотка: «Внимательность: 14 +7 = 21».
pub fn player_roll_line(session: &Session) -> Option<String> {
    let roll = session.turn_ask().roll.as_ref()?;
    let mode = if roll.mode.is_empty() { String::new() } else { format!(" ({})", roll.mode) };
    let list = |v: &[i32]| v.iter().map(i32::to_string).collect::<Vec<_>>().join(", ");
    let body = if roll.given_total {
        format!("итог {} (назван игроком)", roll.total())
    } else if !roll.each.is_empty() {
        format!("итоги {} (модификатор {:+})", list(&roll.totals()), roll.modifier)
    } else {
        let dice = roll.dice.iter().map(i32::to_string).collect::<Vec<_>>().join(" + ");
        format!("{dice} {:+} = {}", roll.modifier, roll.total())
    };
    Some(format!("{}{mode}: {body}", roll.label))
}

/// Путь B: один навык или спасбросок рядом с «голым» числом. Что бросал игрок.
fn pair_what(toks: &[Token], bare: &[usize]) -> Option<String> {
    let mut found: Vec<(String, usize, usize)> = Vec::new();
    let words: Vec<String> = toks.iter().map(|t| t.word.clone()).collect();
    for (i, t) in toks.iter().enumerate() {
        if t.number().is_some() {
            continue;
        }
        let item = if t.word.starts_with("спас") {
            toks.get(i + 1)
                .and_then(|n| ability_word(&n.word))
                .map(|_| (format!("спасбросок {}", toks[i + 1].word), i, i + 1))
        } else if t.word.starts_with("инициатив") {
            Some(("инициатива".to_string(), i, i))
        } else if let Some(skill) = skill_in(&words[i..(i + 2).min(words.len())]) {
            // «ловкость рук» — два слова; иначе одно слово навыка.
            let name = fold(skill.name());
            let end = if name.contains(' ') && i + 1 < words.len() { i + 1 } else { i };
            let first = name.split(' ').next().unwrap_or("");
            let single = !name.contains(' ') && t.word.starts_with(&stem(&name));
            (single || t.word == first).then(|| (skill.name().to_string(), i, end))
        } else {
            None
        };
        if let Some(item) = item {
            // Спасбросок поглощает слово характеристики; «ловкость рук» — слово «ловкость».
            if found.last().is_some_and(|(_, _, end)| *end >= item.1) {
                continue;
            }
            found.push(item);
        }
    }
    let near: Vec<&(String, usize, usize)> = found
        .iter()
        .filter(|(_, from, to)| {
            bare.iter().any(|&n| {
                (n < *from && from - n <= PAIR_DISTANCE) || (n > *to && n - to <= PAIR_DISTANCE)
            })
        })
        .collect();
    let first = near.first()?;
    near.iter().all(|f| f.0 == first.0).then(|| first.0.clone())
}

/// Заявка игрока этого хода и текст заявки для мастера. Объявленный бросок (`expect_roll`)
/// снимает запрос мастеру сразу после чтения заявки (живёт до следующей заявки игрока).
pub fn prepare(session: &Session, player_text: &str) -> (TurnAsk, String) {
    // Пометка движка к повтору хода («[ДВИЖОК: … не сходили: Совомедведь 2 …]») — не часть
    // заявки: её числа ломали бросок героя (0.12.0, тест: «3d10: 10 + 7 + 3 = 20» с пометкой
    // не прочитался, урон лучей при переспросе не записан).
    if let Some(at) = player_text.find("\n[ДВИЖОК:") {
        let (head, note) = player_text.split_at(at);
        let (ask, text) = prepare(session, head);
        return (ask, format!("{text}{note}"));
    }
    let t = fold(player_text);
    let opening = player_text.trim_start().starts_with(OPENING_MARK);
    let describe = !opening
        && !crate::scene::out_of_game(player_text)
        && ["опиши", "допиши", "продолжи", "еще раз", "подробнее"].iter().any(|w| t.contains(w));
    let mut ask = TurnAsk { roll: None, describe, opening };
    // Реплика вне игры — не бросок: её числа о прошлом (0.12.0, тест: «(вне игры: зелье 2d4+2,
    // выпало 6, итого 8 — запиши; потом жду бросок атаки)» — 2, 6, 8 сочтены тремя лучами).
    if opening || crate::scene::out_of_game(player_text) {
        return (ask, player_text.to_string());
    }
    let toks = tokens(player_text);
    let mut bare = bare_numbers(&toks);
    // Номер в имени бойца («по Гулю 1») — не бросок (0.12.0, тест: «три луча в Гуля 1» — «1»
    // сочтено броском, мастер ответил «число 1 не относится к броску»).
    let numbered: Vec<(String, i32)> = session
        .combat()
        .map(|c| {
            c.fighters
                .iter()
                .filter_map(|f| {
                    let (base, n) = f.name.trim().rsplit_once(' ')?;
                    // Основа без окончания: «Гуль» → «гул» (в заявке — «Гуля», «Гулю»). Слово
                    // перед номером — последнее в имени: «Охранник во дворе 2» → «двор» (0.12.0,
                    // тест на Sonnet: «два — в Охранника во дворе 2» — «2» сочтено броском).
                    let base = fold(base);
                    let base = base.rsplit(' ').next().unwrap_or(&base).to_string();
                    let stem = base
                        .trim_end_matches(['ь', 'ъ', 'а', 'я', 'о', 'е', 'и', 'ы', 'у', 'ю', 'й']);
                    let stem: String = stem.chars().take(4).collect();
                    (stem.chars().count() >= 3).then_some(())?;
                    Some((stem, n.parse().ok()?))
                })
                .collect()
        })
        .unwrap_or_default();
    bare.retain(|&i| {
        let named = i > 0 && toks[i].sides.is_none() && {
            let prev = fold(&toks[i - 1].word);
            numbered.iter().any(|(stem, n)| {
                toks[i].number() == Some(*n) && !stem.is_empty() && prev.starts_with(stem.as_str())
            })
        };
        !named
    });
    // Настройка игры «Броски только через лоток»: число, набранное рукой, — не бросок.
    let mut by_hand = Vec::new();
    if session.tray_only() {
        by_hand = bare.iter().copied().filter(|&i| toks[i].sides.is_none()).collect();
        bare.retain(|&i| toks[i].sides.is_some());
    }
    let hand_mark = if by_hand.is_empty() {
        String::new()
    } else {
        let shown: Vec<&str> = by_hand.iter().map(|&i| toks[i].word.as_str()).collect();
        format!(
            "[ЧИСЛА НЕ ИЗ ЛОТКА: {} — не броски; попроси игрока бросить кубы в лотке]\n",
            shown.join(", ")
        )
    };
    if bare.is_empty() {
        return (ask, format!("{hand_mark}{player_text}"));
    }
    let words: Vec<String> = toks.iter().map(|t| t.word.clone()).collect();
    let numbers: Vec<Num> = bare
        .iter()
        .filter_map(|&i| toks[i].number().map(|value| Num { value, sides: toks[i].sides }))
        .collect();
    let total = says_total(&words);
    let roll = match session.expected_roll() {
        Some(e) => {
            let mode = Mode::of(&words, Mode::parse(&e.mode).unwrap_or(Mode::Normal));
            let ask = RollAsk {
                what: e.what.clone(),
                dice: e.dice.clone(),
                level: e.level,
                count: e.count,
                bonus: e.bonus,
            };
            roll_of(session, &ask, mode, &numbers, total, PlayerRollSource::Declared).ok()
        }
        None => pair_what(&toks, &bare).and_then(|what| {
            let mode = Mode::of(&words, Mode::Normal);
            let d20: Vec<Num> = numbers
                .iter()
                .copied()
                .filter(|n| (1..=20).contains(&n.value) && n.sides.is_none_or(|s| s == 20))
                .collect();
            let ask = RollAsk { what, ..RollAsk::default() };
            roll_of(session, &ask, mode, &d20, total, PlayerRollSource::Pair).ok()
        }),
    };
    let Some(roll) = roll else {
        let shown: Vec<String> = numbers.iter().map(|n| n.value.to_string()).collect();
        let text = format!(
            "{hand_mark}[ЧИСЛА В ЗАЯВКЕ: {} — бросок не определён; атака или проверка — сначала \
roll_total с what («атака: <оружие или заклинание>», навык), исход — по итогу движка, сам не решай]\n\
{player_text}",
            shown.join(", ")
        );
        return (ask, text);
    };
    // Числа кубов мастер не видит: в рассказе игрока они заменены, итог — строкой движка.
    let mut story = String::new();
    let mut at = 0;
    let hidden: Vec<usize> = (0..toks.len()).filter(|i| bare.contains(i) || toks[*i].sum).collect();
    for &i in &hidden {
        story.push_str(&player_text[at..toks[i].start]);
        story.push_str("(бросок)");
        at = toks[i].end;
    }
    story.push_str(&player_text[at..]);
    let rest = toks
        .iter()
        .filter(|t| {
            t.number().is_none() && !CONNECTORS.contains(&t.word.as_str()) && !roll_word(&t.word)
        })
        .count();
    let line = roll_line(&roll);
    let text = if rest >= 3 { format!("{line}\n{}", story.trim()) } else { line };
    let text = format!("{hand_mark}{text}");
    ask.roll = Some(roll);
    (ask, text)
}

/// Заявка игрока этого хода (без текста для мастера).
#[cfg(test)]
fn read(session: &Session, player_text: &str) -> TurnAsk {
    prepare(session, player_text).0
}

fn numbers_field(cmd: &Value) -> Result<Vec<i32>, String> {
    let one = |v: &Value| v.as_i64().and_then(|n| i32::try_from(n).ok());
    match cmd.get("dice") {
        Some(Value::Array(items)) => {
            items.iter().map(|v| one(v).ok_or_else(|| format!("в «dice» не число: {v}"))).collect()
        }
        Some(v) if v.is_i64() => Ok(vec![one(v).unwrap_or_default()]),
        _ => Err("нет поля «dice» — числа игрока: [18] или [18, 7]".into()),
    }
}

fn text_of<'a>(cmd: &'a Value, key: &str) -> &'a str {
    cmd.get(key).and_then(Value::as_str).map(str::trim).unwrap_or("")
}

fn count_of(cmd: &Value) -> Result<u32, String> {
    match cmd.get("count") {
        None | Some(Value::Null) => Ok(1),
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| (1..=20).contains(n))
            .ok_or_else(|| format!("count «{v}» — число бросков от 1 до 20")),
    }
}

fn level_of(cmd: &Value) -> Result<u8, String> {
    match cmd.get("level") {
        None | Some(Value::Null) => Ok(0),
        Some(v) => v
            .as_u64()
            .and_then(|n| u8::try_from(n).ok())
            .filter(|n| (1..=9).contains(n))
            .ok_or_else(|| format!("level «{v}» — круг ячейки от 1 до 9")),
    }
}

/// Кубы без модификатора из поля «dice» объявления («2d6», «d4»).
fn dice_kind(text: &str) -> Result<String, String> {
    let mut dice = text.replace(' ', "");
    if dice.is_empty() {
        return Ok(dice);
    }
    if dice.starts_with(['d', 'к', 'д', 'D']) {
        dice.insert(0, '1');
    }
    let expr = DiceExpr::parse(&dice).map_err(|e| format!("dice «{dice}»: {e}"))?;
    if expr.terms().iter().any(|t| !matches!(t, Term::Dice { negative: false, .. })) {
        return Err(format!(
            "dice «{dice}» — только кубы без модификатора («2d6», «d4»): модификатор движок прибавит из листа"
        ));
    }
    Ok(dice)
}

/// `{"cmd":"roll_total","what":"Внимательность","dice":[18]}` — итог по числам игрока, когда
/// бросок не был объявлен. Ответ — в круге запросов, как `query`; бросок идёт в проверку хода.
/// "count" — бросков за раз (лучи, атаки), "level" — круг ячейки, "kind" — кубы ("2d6").
pub fn roll_total(session: &mut Session, cmd: &Value) -> Result<String, String> {
    let numbers: Vec<Num> =
        numbers_field(cmd)?.into_iter().map(|value| Num { value, sides: None }).collect();
    let mode = Mode::parse(text_of(cmd, "mode")).ok_or_else(|| {
        format!("неизвестный mode «{}»: advantage или disadvantage", text_of(cmd, "mode"))
    })?;
    let ask = RollAsk {
        what: text_of(cmd, "what").to_string(),
        dice: dice_kind(text_of(cmd, "kind"))?,
        level: level_of(cmd)?,
        count: count_of(cmd)?,
        bonus: 0,
    };
    let total = cmd.get("total").and_then(Value::as_bool) == Some(true);
    let roll = roll_of(session, &ask, (mode, false), &numbers, total, PlayerRollSource::Total)?;
    let line = roll_line(&roll);
    session.log(format!("Бросок игрока по запросу мастера: {line}"));
    let mut ask = session.turn_ask().clone();
    ask.roll = Some(roll);
    session.set_turn_ask(ask);
    // Бросок героя в бою движок вносит сам (0.11.1): инициатива — в очередь, урон — по цели.
    Ok(match session.apply_hero_roll() {
        Some(note) => format!("{line}\n{note}"),
        None => line,
    })
}

/// Бросок, названный в просьбе мастера словами («Бросьте Внимательность», «бросьте урон
/// кинжала», «спасбросок Ловкости»), — `what` для expect_roll (0.11.1): мастер попросил
/// бросок, но команду не прислал. `None` — не понять, что бросать.
pub(crate) fn roll_named_in(session: &Session, text: &str) -> Option<String> {
    let story: Vec<&str> = text.lines().filter(|l| !l.trim_start().starts_with('>')).collect();
    let story = story.join(" ");
    let asks = ["брос", "кинь", "киньт", "провер", "спасброс"];
    let sentence = story.split(['.', '!', '?', '\n']).rfind(|s| {
        let f = fold(s);
        asks.iter().any(|a| f.contains(a))
    })?;
    let words: Vec<String> = fold(sentence)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let ok =
        |what: &str| crate::rolls::hero_roll_at(session, what, 0).is_ok().then(|| what.to_string());
    if words.iter().any(|w| w.starts_with("инициатив")) {
        return ok("инициатива");
    }
    if words.iter().any(|w| w.starts_with("смерт")) {
        return ok("спасбросок от смерти");
    }
    if words.iter().any(|w| w.starts_with("кост")) && words.iter().any(|w| w.starts_with("хит"))
    {
        return ok("кость хитов");
    }
    if let Some(i) = words.iter().position(|w| w.starts_with("спасброс")) {
        if let Some(a) = words[i + 1..].iter().find_map(|w| crate::rolls::ability_word(w)) {
            return ok(&format!("спасбросок {}", a.short_name()));
        }
    }
    const SKIP: [&str; 9] = ["на", "для", "по", "из", "от", "вашего", "вашей", "своего", "своей"];
    for (key, kind) in [("урон", "урон"), ("атак", "атака")] {
        let Some(i) = words.iter().position(|w| w.starts_with(key)) else { continue };
        let rest: Vec<&String> =
            words[i + 1..].iter().filter(|w| !SKIP.contains(&w.as_str())).take(3).collect();
        for n in (1..=rest.len()).rev() {
            let raw = rest[..n].iter().map(|w| w.as_str()).collect::<Vec<_>>().join(" ");
            let stems =
                rest[..n].iter().map(|w| crate::rolls::stem(w)).collect::<Vec<_>>().join(" ");
            for name in [raw, stems] {
                if let Some(what) = ok(&format!("{kind}: {name}")) {
                    return Some(what);
                }
            }
        }
        return None;
    }
    let skill = crate::rolls::skill_in(&words)?;
    ok(skill.name())
}

/// «атака: Кинжал → Арбалетчик» → («атака: Кинжал», «Арбалетчик»).
pub(crate) fn split_target(what: &str) -> (String, String) {
    for arrow in ["→", "->", "=>"] {
        if let Some((head, tail)) = what.split_once(arrow) {
            return (head.trim().to_string(), tail.trim().to_string());
        }
    }
    // «атака: арбалетом по арбалетчику над дверью» (0.11.2) — цель после « по ».
    let f = fold(what);
    if f.starts_with("атак") || f.starts_with("урон") {
        if let Some(i) = what.find(" по ") {
            let (head, tail) = (&what[..i], &what[i + " по ".len()..]);
            if !tail.trim().is_empty() {
                return (head.trim().to_string(), tail.trim().to_string());
            }
        }
    }
    (what.trim().to_string(), String::new())
}

/// Противник из боя, названный в броске после «:» («спасбросок ЛОВ: Бандит у бочек — …»).
/// Атака и урон («атака: Булава») называют оружие, а не противника, — их не трогаем.
fn foe_named(session: &Session, what: &str) -> Option<String> {
    let combat = session.combat()?;
    let (head, rest) = what.split_once(':')?;
    let head = fold(head);
    if head.starts_with("атак") || head.starts_with("урон") || head.starts_with("лечен")
    {
        return None;
    }
    let name = rest.split(" — ").next().unwrap_or("").trim();
    let i = combat.find(name)?;
    let f = &combat.fighters[i];
    (f.side != dnd_engine::Side::Party).then(|| f.name.clone())
}

/// Поле «target» объявления броска, если есть.
fn opt_target(cmd: &Value) -> Option<String> {
    cmd.get("target")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from)
}

/// `{"cmd":"expect_roll","what":"Внимательность"}` — мастер объявляет бросок игрока для его
/// следующей заявки: "dice" — кубы без модификатора ("2d6", "d4"), "mode" — "advantage" или
/// "disadvantage", "count" — бросков за раз (лучи, атаки, попадания), "level" — круг ячейки
/// заклинания, "cancel":true — снять. Новое объявление заменяет старое.
/// Помеха, преимущество и d4 броска героя от состояний (0.13.0): атака — состояния героя и
/// цели (ближняя ли — по дальности атаки листа), проверка — отравлен, испуган; спасбросок —
/// опутан (ЛОВ), «Благословение» и «Порча».
fn hero_roll_effects(
    session: &Session,
    label: &str,
    target: &str,
) -> dnd_engine::conditions::RollEffects {
    use dnd_engine::conditions;
    let Some(hero) = session.party().iter().find(|c| c.kind == dnd_engine::CharacterKind::Player)
    else {
        return conditions::RollEffects::default();
    };
    let own = &hero.profile.conditions;
    let l = fold(label);
    if l.starts_with("атак") {
        let weapon = label.split_once(':').map_or("", |(_, w)| w.trim());
        let details = hero.details();
        let melee = crate::rolls::attack_named(&details.attacks, weapon)
            .and_then(|a| conditions::melee_by_range("", &a.range));
        // Несколько целей через запятую — состояния первой.
        let first = target.split(',').next().unwrap_or("").trim();
        let target_conditions =
            if first.is_empty() { Vec::new() } else { session.fighter_conditions(first) };
        return conditions::attack(own, &target_conditions, melee);
    }
    if ["урон", "лечен", "кост", "инициатив", "спасбросок от смерт"]
        .iter()
        .any(|w| l.starts_with(w))
    {
        return conditions::RollEffects::default();
    }
    if let Some(ability) = l.strip_prefix("спасбросок") {
        return conditions::save(own, ability.trim());
    }
    conditions::check(own)
}

pub fn expect_roll(session: &mut Session, cmd: &Value) -> Result<String, String> {
    if cmd.get("cancel").and_then(Value::as_bool) == Some(true) {
        session.set_expected_roll(None);
        session.log("Объявленный бросок игрока снят");
        return Ok("Объявленный бросок игрока снят".into());
    }
    let level = level_of(cmd)?;
    let mut count = count_of(cmd)?;
    // Цель через стрелку: «атака: Кинжал → Арбалетчик» (0.11.1) — урон движок спишет с неё.
    let (what, target) = split_target(text_of(cmd, "what"));
    let target = match opt_target(cmd) {
        Some(t) => t,
        None => target,
    };
    // Бросок противника игроку не объявляется (0.11.2, Haiku: «спасбросок ЛОВ: Бандит у бочек»
    // — игроку показали спасбросок героя).
    if let Some(foe) = foe_named(session, &what) {
        return Err(format!(
            "«{what}» — бросок противника ({foe}): его бросай пулом [[1d20+мод | {what}]]; \
игрок бросает только за героя"
        ));
    }
    let sheet = crate::rolls::hero_roll_at(session, &what, level)?;
    let mut dice = dice_kind(text_of(cmd, "dice"))?;
    // d20 атаки или проверки — без поля кубов: «1d20» значит то же.
    if sheet.d20 && dice_size(&dice) == Some((1, 20)) {
        dice.clear();
    }
    // Кубы урона и лечения — по листу (0.11.2: «Священное пламя» на 4 уровне — 2d8 от мастера).
    // Вдвое больше кубов по листу — крит, его мастер объявляет сам.
    let mut dice_note = String::new();
    // Урон за попадания серии атак героя (лучи) — один бросок: кубы на каждое попадание, у
    // крита вдвое; движок раскладывает их сам (0.11.3: «2d10» за два луча стало «1d10», крит
    // луча потерялся).
    let series = series_dice(session, &sheet);
    if let Some((all, hits, crits)) = series {
        dice = all;
        count = 1;
        let crit = if crits > 0 {
            format!(", у крита ({crits}) — вдвое")
        } else {
            String::new()
        };
        dice_note = format!(
            " (за попадания серии: {hits} × {}{crit} — один бросок {dice}, движок разложит кубы \
по попаданиям)",
            sheet.dice
        );
    } else if !sheet.d20 && !sheet.dice.is_empty() && !dice.is_empty() && dice != sheet.dice {
        let parts = |d: &str| -> Option<(u32, u32)> {
            let (n, s) = d.split_once('d')?;
            Some((if n.is_empty() { 1 } else { n.parse().ok()? }, s.parse().ok()?))
        };
        // Удвоенные кубы — только после натуральной 20 героя (0.11.2: Haiku счёл итог 20 критом).
        let doubled = matches!(
            (parts(&dice), parts(&sheet.dice)),
            (Some((n, s)), Some((m, t))) if s == t && n == 2 * m
        );
        let crit = doubled && !session.hero_attack_not_crit();
        // Кубы листа и сверх них — скрытая атака, кара, «Метка охотника», силовые кости оружия
        // (0.12.0, тест на Sonnet: удар «Лунным Жалом» из тени свёлся к 1d4 «по листу»).
        let extra = !doubled && covers(&dice, &sheet.dice);
        if extra {
            dice_note = format!(" (кубы листа {} и сверх них)", sheet.dice);
        } else if !crit {
            dice_note = format!(" (кубы по листу: {}, не {dice})", sheet.dice);
            dice = sheet.dice.clone();
        }
    }
    if dice.is_empty() && !sheet.d20 {
        dice = sheet.dice.clone();
    }
    let mode = text_of(cmd, "mode");
    let declared = match Mode::parse(mode) {
        Some(m) => m,
        None => return Err(format!("неизвестный mode «{mode}»: advantage или disadvantage")),
    };
    // Состояния героя и цели — помеха, преимущество, d4 (0.13.0): движок решает сам, слово
    // мастера складывается с ними.
    let effects = if sheet.d20 {
        hero_roll_effects(session, &sheet.label, &target).with_mode(
            match declared {
                Mode::Advantage => dnd_engine::conditions::Mode::Advantage,
                Mode::Disadvantage => dnd_engine::conditions::Mode::Disadvantage,
                Mode::Normal => dnd_engine::conditions::Mode::Normal,
            },
            "по слову мастера",
        )
    } else {
        dnd_engine::conditions::RollEffects::default()
    };
    let mode = match effects.mode() {
        dnd_engine::conditions::Mode::Advantage => "advantage",
        dnd_engine::conditions::Mode::Disadvantage => "disadvantage",
        dnd_engine::conditions::Mode::Normal => "",
    };
    let bonus = if effects.bless != 0 {
        effects.bless * i32::try_from(session.roll_die(4)).unwrap_or(0)
    } else {
        0
    };
    // Пометка — только если есть что сказать сверх слова мастера.
    let note = if effects
        .advantage
        .iter()
        .chain(&effects.disadvantage)
        .any(|w| w.as_str() != "по слову мастера")
        || effects.bless != 0
    {
        effects.note()
    } else {
        String::new()
    };
    let roll = ExpectedRoll {
        what: sheet.label.clone(),
        dice: dice.clone(),
        mode: mode.into(),
        count: if count > 1 { count } else { 0 },
        level,
        target: target.clone(),
        bonus,
        note: note.clone(),
    };
    let kind = if dice.is_empty() { "d20".to_string() } else { dice };
    let times = if count > 1 { format!(" ×{count}") } else { String::new() };
    let mode = match mode {
        "advantage" => ", преимущество",
        "disadvantage" => ", помеха",
        _ => "",
    };
    let aim = if target.is_empty() { String::new() } else { format!(" → {target}") };
    let mut line =
        format!("Объявлен бросок игрока: {}{aim} ({kind}{times}{mode}){dice_note}", sheet.label);
    if !note.is_empty() {
        let d4 = if bonus != 0 { format!(", d4 = {}", bonus.abs()) } else { String::new() };
        line.push_str(&format!(" — состояния: {note}{d4}; движок учтёт сам"));
    }
    // Урон заклинания со спасброском, а спасбросок цели недавно не брошен (0.11.2: второе
    // «Священное пламя» — «огонь накрывает его» без броска).
    if session.in_combat() && !session.foe_saved_lately() {
        if let Some((spell, save)) = crate::rolls::hero_save_spell(session, &what) {
            line.push_str(&format!(
                " ⚠ «{spell}» — спасбросок {save} цели, а его не было: сначала \
[[1d20+мод | спасбросок {save}: цель]], урон — только при провале"
            ));
        }
    }
    session.set_expected_roll(Some(roll));
    session.log(line.clone());
    Ok(line)
}

/// Рассказ без реплик вне игры «((…))».
fn story(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("((") {
        out.push_str(&rest[..start]);
        match rest[start..].find("))") {
            Some(end) => rest = &rest[start + end + 2..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// Модификатор прибавлен второй раз: «итог 21» при итоге 20 и модификаторе +1, или «20 + 1».
fn double_modifier(roll: &PlayerRoll, text: &str) -> bool {
    if roll.modifier == 0 || roll.given_total || !roll.each.is_empty() {
        return false;
    }
    let total = roll.total();
    let twice = (total + roll.modifier).to_string();
    let sum = format!("{total} + {}", roll.modifier.abs());
    let compact = format!("{total}+{}", roll.modifier.abs());
    if text.contains(&sum) || text.contains(&compact) {
        return true;
    }
    let label = stem(&fold(roll.label.split_whitespace().last().unwrap_or("")));
    let key = |w: &String| {
        w.starts_with(&label)
            || ["итог", "результат", "бросок", "провер", "спасброс", "урон"]
                .iter()
                .any(|k| w.starts_with(k))
    };
    text.split(['.', '!', '?', '\n']).any(|sentence| {
        let words = words(sentence);
        words
            .iter()
            .enumerate()
            .filter(|(_, w)| **w == twice)
            .any(|(i, _)| words.iter().enumerate().any(|(j, w)| i.abs_diff(j) <= 3 && key(w)))
    })
}

/// Замечания к ответу мастера по заявке игрока: строки для «[ПРОВЕРКА ХОДА]».
pub fn check(session: &Session, text: &str) -> Vec<String> {
    let ask = session.turn_ask();
    let story_chars = story(text).chars().count();
    let mut out = Vec::new();
    if ask.opening && story_chars < OPENING_MIN_CHARS {
        out.push(
            "Вступление: сцена почти не описана. Перепиши ход рассказом без ((…)): место, время \
суток, люди и обстановка вокруг героя, первая угроза или зов; закончи вопросом, что делает герой."
                .to_string(),
        );
    }
    if ask.describe && story_chars < DESCRIBE_MIN_CHARS {
        out.push(
            "Игрок просит описать сцену — это игровой ход, а не разговор вне игры: перепиши ответ \
рассказом, без ((…))."
                .to_string(),
        );
    }
    if let Some(roll) = ask.roll.as_ref().filter(|r| double_modifier(r, text)) {
        out.push(format!(
            "Бросок игрока: итог {} уже с модификатором ({:+}) — не прибавляй его ещё раз; перепиши \
ход с итогом {}.",
            roll.total(),
            roll.modifier,
            roll.total()
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use dnd_engine::Skill;
    use serde_json::json;

    fn session() -> Session {
        Session::demo(dnd_engine::Xoshiro256::from_seed(11))
    }

    fn perception(s: &Session) -> i32 {
        let (hero, _) = crate::rolls::hero(s).unwrap();
        s.character(&hero).unwrap().skill_total(Skill::Perception)
    }

    fn declare(s: &mut Session, cmd: Value) {
        expect_roll(s, &cmd).unwrap();
    }

    #[test]
    fn check_total_gets_a_hint() {
        let roll = |label: &str, die: i32| PlayerRoll {
            label: label.into(),
            dice: vec![die],
            modifier: 0,
            d20: true,
            ..Default::default()
        };
        assert!(roll_line(&roll("Проницательность", 4)).contains("провал при любой"));
        assert!(roll_line(&roll("Проницательность", 20)).contains("успех почти"));
        assert!(roll_line(&roll("спасбросок ЛОВ", 14)).contains("Сравни с КС"));
        assert!(!roll_line(&roll("атака: Булава", 4)).contains("КС"));
    }

    #[test]
    fn fighter_number_is_not_a_roll() {
        let mut s = session();
        let foe = |name: &str| dnd_engine::NewFighter { name: name.into(), ..Default::default() };
        s.start_combat(vec![foe("Гуль 1"), foe("Гуль 2")], false, &[]).unwrap();
        let (ask, text) = prepare(&s, "Мистический заряд, все три луча в Гуля 1.");
        assert!(ask.roll.is_none());
        assert!(!text.contains("ЧИСЛА В ЗАЯВКЕ"), "{text}");
        // Бросок рядом с номером бойца — по-прежнему бросок.
        declare(&mut s, json!({"cmd":"expect_roll","what":"Внимательность"}));
        assert_eq!(read(&s, "смотрю на Гуля 2: 15").roll.unwrap().dice, vec![15]);
        // Имя из нескольких слов — номер за последним словом.
        s.end_combat("", None).unwrap();
        s.start_combat(vec![foe("Охранник во дворе 1"), foe("Охранник во дворе 2")], false, &[])
            .unwrap();
        let (ask, text) = prepare(&s, "Заряд: один луч в стража, два — в Охранника во дворе 2.");
        assert!(ask.roll.is_none());
        assert!(!text.contains("ЧИСЛА В ЗАЯВКЕ: 2"), "{text}");
    }

    #[test]
    fn out_of_game_numbers_are_not_a_roll() {
        let mut s = session();
        declare(&mut s, json!({"cmd":"expect_roll","what":"Внимательность"}));
        let text = "(вне игры: зелье 2d4+2, выпало 6, итого 8 — запиши. Потом жду бросок.)";
        let (ask, shown) = prepare(&s, text);
        assert!(ask.roll.is_none());
        assert_eq!(shown, text);
        assert_eq!(read(&s, "15").roll.unwrap().dice, vec![15]);
    }

    #[test]
    fn foe_save_is_not_declared_to_the_player() {
        let mut s = session();
        s.start_combat(
            vec![dnd_engine::NewFighter {
                name: "Бандит у бочек".into(), ..Default::default()
            }],
            false,
            &[],
        )
        .unwrap();
        let what = "спасбросок ЛОВ: Бандит у бочек — Священное пламя";
        let err = expect_roll(&mut s, &serde_json::json!({"cmd":"expect_roll","what": what}))
            .unwrap_err();
        assert!(err.contains("пулом"), "{err}");
        assert!(s.expected_roll().is_none());
        declare(&mut s, serde_json::json!({"cmd":"expect_roll","what":"спасбросок ЛОВ"}));
        assert!(s.expected_roll().is_some());
    }

    #[test]
    fn pair_of_skill_and_number_in_any_length() {
        let s = session();
        let p = perception(&s);
        let roll = read(&s, "на кубе 19 внимательность.").roll.unwrap();
        assert_eq!(
            (roll.label.as_str(), roll.dice.clone(), roll.modifier),
            ("Внимательность", vec![19], p)
        );
        assert_eq!(roll.source, PlayerRollSource::Pair);
        let save = read(&s, "12 спасбросок ЛОВ").roll.unwrap();
        assert_eq!(save.label, "спасбросок ЛОВ");
        // Длинная заявка с парой «навык + число» — бросок (в 0.10.7 «до 10 слов»).
        let long = "Подхожу к двери склада, прикладываю ухо к доскам и долго слушаю, что \
происходит внутри, а потом осматриваю замок: внимательность 17";
        assert_eq!(read(&s, long).roll.unwrap().dice, vec![17]);
        assert!(read(&s, "Иду к двери и внимательно слушаю, что за ней").roll.is_none());
        assert!(read(&s, "25 внимательность").roll.is_none());
        // Число с предметом — не бросок: «даю 10 монет» больше не подменяет заявку.
        let (ask, text) = prepare(&s, "Даю стражнику 10 монет и спрашиваю про внимательность");
        assert!(ask.roll.is_none());
        assert!(!text.contains("[ЧИСЛА В ЗАЯВКЕ"), "{text}");
        // Бросок без навыка — путь C: пометка мастеру.
        let (ask, text) = prepare(&s, "осматриваюсь 18");
        assert!(ask.roll.is_none());
        assert!(text.starts_with("[ЧИСЛА В ЗАЯВКЕ: 18 — бросок не определён;"), "{text}");
        // Без объявления «17» — не бросок.
        assert!(read(&s, "17").roll.is_none());
    }

    #[test]
    fn master_sees_total_not_the_die() {
        let s = session();
        let p = perception(&s);
        let (ask, text) = prepare(&s, "19 внимательность");
        assert!(ask.roll.is_some());
        let expected = format!(
            "[БРОСОК ИГРОКА] Внимательность — итог {} (модификатор {:+} уже прибавлен; к итогу \
ничего не прибавляй)",
            19 + p,
            p
        );
        assert!(text.starts_with(&expected), "{text}");
        let (_, text) =
            prepare(&s, "Осторожно заглядываю за угол и прислушиваюсь, внимательность 14");
        assert!(text.contains("Внимательность — итог"), "{text}");
        assert!(text.contains("прислушиваюсь, внимательность (бросок)"), "{text}");
        assert!(!text.contains("14"), "{text}");
    }

    #[test]
    fn declared_roll_takes_a_bare_number() {
        let mut s = session();
        let p = perception(&s);
        declare(&mut s, json!({"cmd":"expect_roll","what":"Внимательность"}));
        assert_eq!(s.expected_roll().unwrap().what, "Внимательность");
        let roll = read(&s, "17").roll.unwrap();
        assert_eq!(
            (roll.dice.clone(), roll.total(), roll.source),
            (vec![17], 17 + p, PlayerRollSource::Declared)
        );
        assert_eq!(read(&s, "иду к двери, 14, и слушаю").roll.unwrap().dice, vec![14]);
        // Число с предметом — не бросок, остаётся голое.
        assert_eq!(read(&s, "кладу 10 монет на стол и смотрю: 15").roll.unwrap().dice, vec![15]);
        assert!(read(&s, "иду 3 шага вперёд").roll.is_none());
        // Два голых числа без режима — путь C.
        let (ask, text) = prepare(&s, "14 и 9");
        assert!(ask.roll.is_none());
        assert!(text.contains("[ЧИСЛА В ЗАЯВКЕ: 14, 9"), "{text}");
        // Пометка движка к повтору хода — не часть заявки, её числа не мешают броску.
        let (ask, text) = prepare(
            &s,
            "17\n[ДВИЖОК: в прошлом варианте хода не сходили: Совомедведь 2 — перепиши ход]",
        );
        assert_eq!(ask.roll.unwrap().dice, vec![17]);
        assert!(text.ends_with("перепиши ход]"), "{text}");
        // Новое объявление заменяет старое, cancel снимает.
        declare(&mut s, json!({"cmd":"expect_roll","what":"спасбросок ЛОВ"}));
        assert_eq!(read(&s, "12").roll.unwrap().label, "спасбросок ЛОВ");
        declare(&mut s, json!({"cmd":"expect_roll","cancel":true}));
        assert!(s.expected_roll().is_none());
        assert!(expect_roll(&mut s, &json!({"cmd":"expect_roll","what":"Полёт"})).is_err());
        assert!(expect_roll(&mut s, &json!({"cmd":"expect_roll","what":"Сила","dice":"1d6+2"}))
            .is_err());
    }

    #[test]
    fn hero_conditions_set_the_mode_and_bless_adds_a_die() {
        let mut s = session();
        let hero = crate::rolls::hero(&s).unwrap().0;
        s.set_condition(&hero, "Отравлен", true).unwrap();
        let line =
            expect_roll(&mut s, &json!({"cmd":"expect_roll","what":"Внимательность"})).unwrap();
        assert!(line.contains("помеха: отравлен"), "{line}");
        assert_eq!(s.expected_roll().unwrap().mode, "disadvantage");
        // Слово мастера о преимуществе гасит помеху.
        expect_roll(
            &mut s,
            &json!({"cmd":"expect_roll","what":"Внимательность","mode":"advantage"}),
        )
        .unwrap();
        assert_eq!(s.expected_roll().unwrap().mode, "");
        // «Благословение» — d4 в итог спасброска.
        s.set_condition(&hero, "Отравлен", false).unwrap();
        s.set_condition(&hero, "благословение", true).unwrap();
        expect_roll(&mut s, &json!({"cmd":"expect_roll","what":"спасбросок ЛОВ"})).unwrap();
        let bonus = s.expected_roll().unwrap().bonus;
        assert!((1..=4).contains(&bonus), "{bonus}");
        let plain = read(&s, "10").roll.unwrap();
        assert!(plain.mode.contains("Благословение"), "{}", plain.mode);
    }

    #[test]
    fn advantage_disadvantage_and_lucky() {
        let mut s = session();
        declare(&mut s, json!({"cmd":"expect_roll","what":"Внимательность","mode":"advantage"}));
        let roll = read(&s, "18 и 7").roll.unwrap();
        assert_eq!((roll.dice.clone(), roll.mode.as_str()), (vec![18], "с преимуществом (18 и 7)"));
        assert_eq!(read(&s, "17").roll.unwrap().dice, vec![17]);
        declare(&mut s, json!({"cmd":"expect_roll","what":"Внимательность","mode":"disadvantage"}));
        assert_eq!(read(&s, "18 и 7").roll.unwrap().dice, vec![7]);
        // Слова игрока сильнее объявления.
        assert_eq!(read(&s, "18 и 7 с преимуществом").roll.unwrap().dice, vec![18]);
        declare(&mut s, json!({"cmd":"expect_roll","what":"Внимательность"}));
        assert_eq!(read(&s, "17 — везунчик").roll.unwrap().dice, vec![17]);
        assert_eq!(read(&s, "8 и 17, везунчик").roll.unwrap().dice, vec![17]);
        assert_eq!(read(&s, "17 - преимущество (8 и 17)").roll.unwrap().dice, vec![17]);
        // Без объявления — пара и режим из слов.
        s.set_expected_roll(None);
        assert_eq!(read(&s, "внимательность 4 и 15 с преимуществом").roll.unwrap().dice, vec![15]);
        let roll = read(&s, "внимательность 20").roll.unwrap();
        assert!(roll_line(&roll).contains("натуральная 20"));
    }

    #[test]
    fn damage_dice_from_the_sheet() {
        let mut s = session();
        let (hero, _) = crate::rolls::hero(&s).unwrap();
        let attacks = s.character(&hero).unwrap().details().attacks;
        let (what, sheet) = attacks
            .iter()
            .map(|a| format!("урон: {}", a.name))
            .find_map(|w| {
                crate::rolls::hero_roll(&s, &w).ok().filter(|r| !r.dice.is_empty()).map(|r| (w, r))
            })
            .expect("у героя есть атака с кубами урона");
        // Кубы не по листу заменяются листом (0.11.2); вдвое больше — крит, остаётся.
        declare(&mut s, json!({"cmd":"expect_roll","what": what,"dice":"3d12"}));
        assert_eq!(s.expected_roll().unwrap().dice, sheet.dice);
        let (n, sides) = sheet.dice.split_once('d').unwrap();
        let crit = format!("{}d{sides}", 2 * n.parse::<u32>().unwrap());
        assert!(sides.parse::<u32>().unwrap() >= 5, "{}", sheet.dice);
        declare(&mut s, json!({"cmd":"expect_roll","what": what,"dice": crit}));
        assert_eq!(s.expected_roll().unwrap().dice, crit);
        let roll = read(&s, "4 и 5").roll.unwrap();
        assert_eq!((roll.dice.clone(), roll.total()), (vec![4, 5], 9 + sheet.modifier));
        assert!(!roll.d20);
        assert_eq!(read(&s, "9").roll.unwrap().total(), 9 + sheet.modifier);
        assert!(read(&s, "7 и 9").roll.is_none());
        // Без «dice» — кубы урона из листа.
        declare(&mut s, json!({"cmd":"expect_roll","what": what}));
        assert_eq!(s.expected_roll().unwrap().dice, sheet.dice);
        // Две кости хитов вместо одной — не крит.
        declare(&mut s, json!({"cmd":"expect_roll","what":"кость хитов"}));
        let roll = read(&s, "3 и 2").roll.unwrap();
        assert_eq!((roll.dice.clone(), roll.mode.as_str()), (vec![3, 2], ""));
    }

    #[test]
    fn tray_format_totals_and_pairs() {
        let mut s = session();
        let p = perception(&s);
        declare(&mut s, json!({"cmd":"expect_roll","what":"Внимательность"}));
        // Сумма записи лотка — не бросок.
        let roll = read(&s, "1d20: 14 = 14").roll.unwrap();
        assert_eq!((roll.dice.clone(), roll.total()), (vec![14], 14 + p));
        // «17 общее» — игрок назвал итог: модификатор не прибавляется.
        let (ask, text) = prepare(&s, "Я уже кидал ранее это 17 общее");
        let roll = ask.roll.unwrap();
        assert!(roll.given_total);
        assert_eq!(roll.total(), 17);
        assert!(text.contains("итог 17 (игрок назвал итог"), "{text}");
        // Урон из лотка и пара «15 скрытность» в одной заявке: кубы d6 не путаются с d20.
        s.set_expected_roll(None);
        let roll = read(&s, "10d6: 5 + 6 + 1 + 3 + 3 + 1 + 2 + 3 + 3 + 4 = 31\n15 скрытность.")
            .roll
            .unwrap();
        assert_eq!((roll.label.as_str(), roll.dice.clone()), ("Скрытность", vec![15]));
        // Пара d20 из лотка с везунчиком — больший куб.
        declare(&mut s, json!({"cmd":"expect_roll","what":"Внимательность"}));
        assert_eq!(read(&s, "2d20: 12 и 17 - везунчик").roll.unwrap().total(), 17 + p);
        // «Броски только через лоток»: число, набранное рукой, — не бросок.
        s.set_tray_only(true);
        let (ask, text) = prepare(&s, "19 внимательность");
        assert!(ask.roll.is_none());
        assert!(text.starts_with("[ЧИСЛА НЕ ИЗ ЛОТКА: 19"), "{text}");
        assert_eq!(read(&s, "d20: 15").roll.unwrap().total(), 15 + p);
        let (ask, _) = prepare(&s, "d20: 15");
        s.set_turn_ask(ask);
        let line = player_roll_line(&s).unwrap();
        assert!(line.starts_with("Внимательность: 15 "), "{line}");
        s.set_tray_only(false);
    }

    #[test]
    fn spells_and_several_rolls() {
        let mut s = session();
        let (hero, _) = crate::rolls::hero(&s).unwrap();
        // Заклинания — из листа магии: круг договора 5, Огненный шар 8d6 + 2d6 за круги.
        let fire = crate::rolls::hero_roll(&s, "урон: Огненный шар").unwrap();
        assert_eq!(fire.dice, "10d6");
        assert!(fire.label.contains("(5 круг)"), "{}", fire.label);
        assert_eq!(crate::rolls::hero_roll(&s, "Синаптический разряд: урон").unwrap().dice, "8d6");
        assert_eq!(crate::rolls::hero_roll(&s, "урон: synaptic-static").unwrap().dice, "8d6");
        let attack = crate::rolls::hero_roll(&s, "атака: Палящий луч").unwrap();
        let book = s.character(&hero).unwrap().spellbook().unwrap();
        let bonus = book.casters.iter().map(|c| c.attack_bonus).max().unwrap();
        assert_eq!((attack.modifier, attack.d20), (bonus, true));
        // Шесть лучей: шесть итогов по порядку.
        declare(&mut s, json!({"cmd":"expect_roll","what":"атака: Палящий луч","count":6}));
        assert_eq!(s.expected_roll().unwrap().count, 6);
        let (ask, text) =
            prepare(&s, "Я использую палящий луч 6d20: 1 + 15 + 17 + 18 + 6 + 1 попадание.");
        let roll = ask.roll.unwrap();
        assert_eq!(roll.totals(), [1, 15, 17, 18, 6, 1].map(|d| d + bonus).to_vec());
        assert!(text.contains("итоги по порядку") && text.contains("натуральная 1"), "{text}");
        // Урон трёх попавших лучей: по 2d6 на каждый, записи лотка подряд.
        declare(&mut s, json!({"cmd":"expect_roll","what":"урон: Палящий луч","count":3}));
        let roll = read(&s, "2d6: 6 + 5 = 11 2d6: 3 + 5 = 8 2d6: 3 + 5 = 8").roll.unwrap();
        assert_eq!((roll.each.clone(), roll.total()), (vec![11, 8, 8], 27));
        let roll = read(&s, "6d6: 6 + 4 + 6 + 4 + 3 + 3 = 26").roll.unwrap();
        assert_eq!(roll.each, vec![10, 10, 6]);
    }

    #[test]
    fn series_damage_is_one_roll_split_by_hits() {
        let mut s = session();
        s.start_combat(
            vec![dnd_engine::NewFighter {
                name: "Голем".into(),
                ac: Some(15),
                hp_max: Some(80),
                ..Default::default()
            }],
            false,
            &[],
        )
        .unwrap();
        // «dice: 1d20» у атаки — тот же d20.
        declare(
            &mut s,
            json!({"cmd":"expect_roll","what":"атака: Мистический заряд → Голем","dice":"1d20","count":3}),
        );
        assert!(s.expected_roll().unwrap().dice.is_empty());
        let ask = read(&s, "3d20: 19 + 9 + 1 = 29");
        s.set_turn_ask(ask);
        let note = s.apply_hero_roll().unwrap();
        assert!(
            note.contains("крит (Великий Окуляр)") && note.contains("попаданий 2 из 3"),
            "{note}"
        );
        // Мастер просит «2d10» за два луча — движок объявляет один бросок 3d10 (крит вдвое).
        let line = expect_roll(
            &mut s,
            &json!({"cmd":"expect_roll","what":"урон: Мистический заряд → Голем","dice":"2d10"}),
        )
        .unwrap();
        assert!(line.contains("(3d10)") && line.contains("у крита (1)"), "{line}");
        s.commit_master_turn(s.checkpoint(), Vec::new());
        let roll = read(&s, "3d10: 8 + 6 + 5 = 19").roll.unwrap();
        assert_eq!(roll.each, vec![14, 5]);
        assert_eq!(roll.total(), 19 + 2 * roll.modifier);
    }

    #[test]
    fn expect_roll_understands_po_and_word_forms() {
        let mut s = session();
        s.start_combat(
            vec![dnd_engine::NewFighter {
                name: "Арбалетчик".into(), ..Default::default()
            }],
            false,
            &[],
        )
        .unwrap();
        let line = expect_roll(
            &mut s,
            &json!({"cmd":"expect_roll","what":"атака: клинком по арбалетчику"}),
        )
        .unwrap();
        assert!(line.contains("Клинок") && line.contains("→ арбалетчику"), "{line}");
        let fist = expect_roll(&mut s, &json!({"cmd":"expect_roll","what":"атака: удар кулаком"}))
            .unwrap();
        assert!(fist.contains("Безоружный удар"), "{fist}");
        // Кубы сверх листа (скрытая атака) принимаются, чужие кубы — нет.
        let sneak = json!({"cmd":"expect_roll","what":"урон: кинжал","dice":"1d4+4d6"});
        let line = expect_roll(&mut s, &sneak).unwrap();
        assert!(line.contains("(1d4+4d6") && line.contains("сверх"), "{line}");
        let wrong = json!({"cmd":"expect_roll","what":"урон: кинжал","dice":"3d6"});
        assert!(expect_roll(&mut s, &wrong).unwrap().contains("кубы по листу: 1d4"));
        assert!(covers("1d4+2d6", "1d4") && !covers("2d6", "1d4") && !covers("1d4", "1d4"));
    }

    #[test]
    fn roll_total_goes_to_the_turn_check() {
        let mut s = session();
        let p = perception(&s);
        let line =
            roll_total(&mut s, &json!({"cmd":"roll_total","what":"Внимательность","dice":[18]}))
                .unwrap();
        assert!(line.starts_with(&format!("[БРОСОК ИГРОКА] Внимательность — итог {}", 18 + p)));
        assert_eq!(s.turn_ask().roll.as_ref().unwrap().source, PlayerRollSource::Total);
        let two = json!({"cmd":"roll_total","what":"Внимательность","dice":[18, 7]});
        assert!(roll_total(&mut s, &two).is_err());
        let two = json!({"cmd":"roll_total","what":"Внимательность","dice":[18, 7],"mode":"disadvantage"});
        assert!(roll_total(&mut s, &two).unwrap().contains(&format!("итог {}", 7 + p)));
    }

    #[test]
    fn double_modifier_and_empty_scene_are_caught() {
        let mut s = session();
        let roll = PlayerRoll {
            label: "Внимательность".into(),
            dice: vec![19],
            modifier: 1,
            d20: true,
            ..PlayerRoll::default()
        };
        assert!(double_modifier(&roll, "Твой итог — 21, ты замечаешь след."));
        assert!(double_modifier(&roll, "20 + 1 = 21"));
        assert!(!double_modifier(&roll, "Итог 20: ты замечаешь след в 21 шаге отсюда"));
        s.set_turn_ask(TurnAsk { roll: Some(roll), ..TurnAsk::default() });
        assert_eq!(check(&s, "Итог 20. Ты замечаешь след.").len(), 0);
        assert_eq!(check(&s, "Твой результат 21. Ты замечаешь след.").len(), 1);
        s.set_turn_ask(read(&s, "[Начало игры] Поприветствуй игрока"));
        assert_eq!(check(&s, "На текущий момент: День 32. ***").len(), 1);
        s.set_turn_ask(read(&s, "Я имею в виду нет её описания. Опиши её ещё раз"));
        assert_eq!(check(&s, "((Мастер: Я понял. Приступаю к вступлению.))").len(), 1);
        assert_eq!(check(&s, &"Туман клубится над мостовой. ".repeat(10)).len(), 0);
    }
}
