//! Оружие и доспехи по правилам 2024 года (0.11.1). Таблица — из `src/data/rules/common.ts`
//! (скрипт `scripts/build-weapons.ts`), один источник с интерфейсом. Оружие, попавшее в
//! инвентарь, движок сам добавляет в атаки листа: игрок подобрал арбалет — арбалет в атаках.

#[path = "table.generated.rs"]
mod table;

use crate::character::{Ability, Character};
use crate::error::EngineError;
use crate::profile::Attack;
use crate::session::Session;

/// Строка таблицы оружия.
#[derive(Debug, PartialEq, Eq)]
pub struct WeaponRow {
    pub id: &'static str,
    pub name: &'static str,
    /// Воинское (иначе простое).
    pub martial: bool,
    pub ranged: bool,
    pub damage: &'static str,
    pub damage_type: &'static str,
    pub properties: &'static [&'static str],
    /// Название приёма мастерства оружия.
    pub mastery: &'static str,
    pub range: &'static str,
}

/// Строка таблицы доспехов.
#[derive(Debug, PartialEq, Eq)]
pub struct ArmorRow {
    pub id: &'static str,
    pub name: &'static str,
    /// light, medium, heavy, shield.
    pub kind: &'static str,
    pub ac: i32,
    /// Сколько ЛОВ прибавлять: -1 — полностью, 2 — не больше 2, 0 — не прибавлять.
    pub dex_cap: i32,
    pub strength: i32,
    pub stealth_disadvantage: bool,
}

/// Что за оружие названо в предмете.
#[derive(Debug, PartialEq, Eq)]
pub enum WeaponMatch {
    Found(&'static WeaponRow),
    /// Названо общее слово («арбалет», «меч»): вид не ясен — варианты через запятую.
    Ambiguous(&'static str),
    None,
}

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

/// Одно и то же слово в другой форме («копьё» — «копья», «короткий» — «короткие», «меч» —
/// «мечи»): общее начало не короче 5 букв (у коротких слов — всё слово без последней буквы),
/// окончания — не длиннее трёх букв.
fn same_word(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let need = 5.min(a.len().min(b.len()).saturating_sub(1)).max(2);
    common >= need && a.len() - common <= 3 && b.len() - common <= 3
}

/// Название стоит в строке: из одного слова — точно (формы — через [`ALIASES`]: «цеп» не
/// «цепь»), из нескольких — подряд, слово к слову в любой форме («метательные копья» →
/// «Метательное копьё»).
fn has_name(key: &[String], name: &[String]) -> bool {
    match name.len() {
        0 => false,
        1 => key.contains(&name[0]),
        n => key.windows(n).any(|win| win.iter().zip(name).all(|(k, n)| same_word(k, n))),
    }
}

/// Другие названия оружия: основа слова → id. Основа совпадает с началом слова, к ней — не
/// больше трёх букв окончания («кинжал», «кинжала», «ножи»). Основы через пробел — слова
/// подряд («больш топор» — «большой топор»).
const ALIASES: &[(&str, &str)] = &[
    ("больш топор", "greataxe"),
    ("шпаг", "scimitar"),
    ("кинжал", "dagger"),
    ("нож", "dagger"),
    ("стилет", "dagger"),
    ("топорик", "handaxe"),
    ("дубин", "club"),
    ("палиц", "greatclub"),
    ("булав", "mace"),
    ("посох", "quarterstaff"),
    ("серп", "sickle"),
    ("копь", "spear"),
    ("дротик", "dart"),
    ("пращ", "sling"),
    ("рапир", "rapier"),
    ("скимитар", "scimitar"),
    ("сабл", "scimitar"),
    ("секир", "greataxe"),
    ("алебард", "halberd"),
    ("глеф", "glaive"),
    ("пик", "pike"),
    ("моргенштерн", "morningstar"),
    ("трезуб", "trident"),
    ("кнут", "whip"),
    ("мушкет", "musket"),
    ("пистол", "pistol"),
];

/// Слова, похожие на основу, но не оружие.
const NOT_WEAPONS: &[&str] = &["ножны", "ножницы"];

/// Общие слова без вида: вид оружия уточняет мастер.
const GENERIC: &[(&str, &str)] = &[
    ("арбалет", "лёгкий, тяжёлый или ручной арбалет"),
    ("лук", "короткий или длинный лук"),
    ("меч", "короткий, длинный или двуручный меч"),
    ("топор", "ручной, боевой топор или секира"),
    ("молот", "лёгкий, боевой молот или молот"),
];

/// Предметы-боеприпасы: не оружие, но нужны оружию со свойством «боеприпасы».
const AMMO: &[&str] = &["болт", "стрел", "пул", "снаряд", "дроб", "игл", "камн", "камен"];

/// Сломанное — не оружие: «Обломок посоха Кестлера» добавил в атаки «Боевой посох» (0.12.0,
/// тест на Sonnet). Основы слов.
const BROKEN: &[&str] = &["облом", "сломан", "осколо", "обрубо"];

/// Оружие из таблицы по названию предмета: точное название, название внутри («старый лёгкий
/// арбалет»), затем другие названия («метательный нож» → кинжал).
pub fn weapon_for(name: &str) -> WeaponMatch {
    let ws = words(name);
    if ws.is_empty()
        || ws.iter().any(|w| AMMO.iter().any(|a| w.starts_with(a)))
        || ws.iter().any(|w| BROKEN.iter().any(|b| w.starts_with(b)))
    {
        return WeaponMatch::None;
    }
    let mut by_length: Vec<&'static WeaponRow> = table::WEAPONS.iter().collect();
    by_length.sort_by_key(|w| std::cmp::Reverse(w.name.chars().count()));
    // Сначала названия из нескольких слов («метательное копьё» раньше «копья»).
    for w in by_length {
        if has_name(&ws, &words(w.name)) {
            return WeaponMatch::Found(w);
        }
    }
    let stem_hit = |w: &String, stem: &str| {
        w.starts_with(stem)
            && w.chars().count() <= stem.chars().count() + 3
            && !NOT_WEAPONS.contains(&w.as_str())
    };
    for (stems, id) in ALIASES {
        let stems: Vec<&str> = stems.split(' ').collect();
        let hit = ws
            .windows(stems.len())
            .any(|win| win.iter().zip(&stems).all(|(w, stem)| stem_hit(w, stem)));
        if hit {
            if let Some(w) = table::WEAPONS.iter().find(|w| w.id == *id) {
                return WeaponMatch::Found(w);
            }
        }
    }
    for (stem, variants) in GENERIC {
        if ws.iter().any(|w| w.starts_with(stem) && w.chars().count() <= stem.chars().count() + 2) {
            return WeaponMatch::Ambiguous(variants);
        }
    }
    WeaponMatch::None
}

/// Доспех из таблицы по названию предмета.
pub fn armor_for(name: &str) -> Option<&'static ArmorRow> {
    let key = words(name).join(" ");
    let mut by_length: Vec<&'static ArmorRow> = table::ARMOR.iter().collect();
    by_length.sort_by_key(|a| std::cmp::Reverse(a.name.chars().count()));
    by_length.into_iter().find(|a| {
        let n = words(a.name).join(" ");
        key == n || format!(" {key} ").contains(&format!(" {n} "))
    })
}

/// Характеристики оружия одной строкой: «1d4 колющий · фехтовальное, лёгкое, метательное
/// (20/60 фт)».
pub fn weapon_stats(w: &WeaponRow) -> String {
    let mut line = format!("{} {}", w.damage, w.damage_type);
    if !w.properties.is_empty() {
        line.push_str(&format!(" · {}", w.properties.join(", ")));
    }
    if !w.range.is_empty() {
        line.push_str(&format!(" ({})", w.range));
    }
    line
}

/// Пометка атаки, добавленной движком из инвентаря: по ней атака уходит вместе с оружием.
pub const FROM_INVENTORY: &str = "из инвентаря";

/// Хвост строки «⚔ В атаки добавлен…», когда боеприпасов нет.
pub const NO_AMMO: &str = " — нет боеприпасов";

fn holds_ammo(c: &Character) -> bool {
    c.inventory.items.iter().any(|i| {
        i.quantity > 0 && words(&i.name).iter().any(|w| AMMO.iter().any(|a| w.starts_with(a)))
    })
}

/// Владеет ли персонаж оружием: по строкам владений листа («Простое оружие», «Простое и
/// воинское оружие», «воинское со свойством «лёгкое»», названия отдельного оружия).
fn proficient(c: &Character, w: &WeaponRow) -> bool {
    let lines: Vec<String> = c
        .profile
        .proficiencies
        .iter()
        .filter(|p| fold(&p.kind).contains("оруж"))
        .map(|p| fold(&p.text))
        .collect();
    let name = words(w.name);
    let stem: String = name.last().map(|n| n.chars().take(5).collect()).unwrap_or_default();
    lines.iter().any(|t| {
        if !w.martial && t.contains("прост") {
            return true;
        }
        if w.martial && t.contains("воинск") {
            // «воинское со свойством «лёгкое»» (Монах) — только лёгкое воинское.
            if t.contains("свойств") {
                return t.contains("легк") && w.properties.iter().any(|p| fold(p) == "легкое");
            }
            return true;
        }
        !stem.is_empty() && t.contains(&stem)
    })
}

/// Атака оружием по листу: характеристика — ЛОВ у дальнобойного, лучшая из СИЛ и ЛОВ у
/// фехтовального, иначе СИЛ.
fn attack_of(c: &Character, w: &WeaponRow) -> Attack {
    let finesse = w.properties.iter().any(|p| fold(p).starts_with("фехтов"));
    let (str_mod, dex_mod) =
        (c.abilities.modifier(Ability::Strength), c.abilities.modifier(Ability::Dexterity));
    let ability = if w.ranged || (finesse && dex_mod > str_mod) {
        Ability::Dexterity
    } else {
        Ability::Strength
    };
    let mut notes: Vec<String> = w.properties.iter().map(|p| (*p).to_string()).collect();
    // Свойство мастерства (2024) — у классов с «Мастерством оружия» (0.13.0).
    let mastery = c.profile.proficiencies.iter().any(|p| fold(&p.kind).contains("мастерство оруж"))
        || c.profile.features.iter().any(|f| fold(&f.name).starts_with("мастерство оруж"));
    if mastery && !w.mastery.is_empty() {
        notes.push(format!("мастерство «{}»", w.mastery));
    }
    notes.push(FROM_INVENTORY.to_string());
    Attack {
        name: w.name.to_string(),
        ability: Some(ability),
        caster_id: None,
        proficient: Some(proficient(c, w)),
        magic: 0,
        damage_dice: w.damage.to_string(),
        damage_type: w.damage_type.to_string(),
        add_ability_to_damage: true,
        damage_bonus: 0,
        extra: String::new(),
        range: w.range.to_string(),
        notes: notes.join(", "),
        save: None,
    }
}

impl Session {
    /// Предмет пришёл в инвентарь (0.11.1): оружие — в атаки листа, если такой атаки ещё нет.
    /// Общее слово («арбалет») — просьба уточнить вид. Возвращает строки для игрока «⚔ …».
    pub fn weapon_attack_for_item(
        &mut self,
        id: &str,
        item: &str,
    ) -> Result<Vec<String>, EngineError> {
        let c = self.character_mut(id)?;
        let w = match weapon_for(item) {
            WeaponMatch::Found(w) => w,
            WeaponMatch::Ambiguous(variants) => {
                return Ok(vec![format!(
                    "⚔ «{}»: вид оружия не ясен ({variants}) — в атаки не добавлен",
                    item.trim()
                )])
            }
            WeaponMatch::None => return Ok(Vec::new()),
        };
        let wname = fold(w.name);
        if c.profile.attacks.iter().any(|a| fold(&a.name).contains(&wname)) {
            return Ok(Vec::new());
        }
        let ammo = holds_ammo(c);
        let attack = attack_of(c, w);
        let line = c.attack_line(&attack);
        let prof = if attack.proficient == Some(true) { "" } else { " (без владения)" };
        let needs_ammo = w.properties.iter().any(|p| fold(p).starts_with("боеприпас"));
        let ammo_note = if needs_ammo && !ammo { NO_AMMO } else { "" };
        let text = format!(
            "⚔ В атаки добавлен: {} — {:+}{prof}, {}{ammo_note}",
            w.name, line.to_hit, line.damage
        );
        c.profile.attacks.push(attack);
        self.log(text.clone());
        Ok(vec![text])
    }

    /// Есть ли у персонажа боеприпасы (болты, стрелы, пули…). Пометку «нет боеприпасов»
    /// мастер-модуль снимает в конце хода, если болты пришли следующей командой (0.11.2).
    pub fn has_ammo(&self, id: &str) -> bool {
        self.party.iter().find(|c| c.id == id).is_some_and(holds_ammo)
    }

    /// Предмет ушёл из инвентаря: атаки без своего оружия убираются — и добавленные движком,
    /// и вписанные вручную атаки известным оружием (решение 09.12.2026: булаву забрали —
    /// «Булава» из атак уходит, иначе мастер видит её в листе и возвращает в рассказ).
    pub fn drop_missing_weapon_attacks(&mut self, id: &str) -> Result<Vec<String>, EngineError> {
        // Ручные атаки — только в своей кампании: у героев «Дома Стрэндж» оружие в листе
        // названо по-своему («Кинжал Ники»), а в инвентаре — иначе.
        let own = self.campaign.is_some();
        let c = self.character_mut(id)?;
        let held: Vec<String> = c
            .inventory
            .items
            .iter()
            .filter(|i| i.quantity > 0)
            .filter_map(|i| match weapon_for(&i.name) {
                WeaponMatch::Found(w) => Some(fold(w.name)),
                _ => None,
            })
            .collect();
        let gone: Vec<String> = c
            .profile
            .attacks
            .iter()
            .filter(|a| a.caster_id.is_none() && a.save.is_none())
            .filter(|a| own || a.notes.contains(FROM_INVENTORY))
            .filter(|a| match weapon_for(&a.name) {
                WeaponMatch::Found(w) => !held.contains(&fold(w.name)),
                _ => false,
            })
            .map(|a| a.name.clone())
            .collect();
        c.profile.attacks.retain(|a| !gone.contains(&a.name));
        let out: Vec<String> =
            gone.into_iter().map(|n| format!("⚔ Убрано из атак: {n} (нет в инвентаре)")).collect();
        for line in &out {
            self.log(line.clone());
        }
        Ok(out)
    }

    /// Атака, по ошибке попавшая в лист из инвентаря («Боевой посох» от «Обломка посоха»), —
    /// по слову мастера из атак (решение владельца 10.12.2026). Атаки листа персонажа не трогаются.
    pub fn remove_inventory_attack(&mut self, id: &str, name: &str) -> Result<String, EngineError> {
        let key = fold(name);
        let c = self.character_mut(id)?;
        let Some(pos) = c.profile.attacks.iter().position(|a| {
            let n = fold(&a.name);
            n == key || n.starts_with(&key)
        }) else {
            return Err(EngineError::InvalidSheetValue(format!("у {} нет атаки «{name}»", c.name)));
        };
        if !c.profile.attacks[pos].notes.contains(FROM_INVENTORY) {
            return Err(EngineError::InvalidSheetValue(format!(
                "«{}» — атака из листа персонажа, её не убирают",
                c.profile.attacks[pos].name
            )));
        }
        let gone = c.profile.attacks.remove(pos).name;
        let line = format!("⚔ Убрано из атак: {gone} (по слову мастера)");
        self.log(line.clone());
        Ok(line)
    }

    /// Загрузка сейва своей кампании: оружие в инвентаре без атаки — в атаки (до 0.11.1
    /// подобранное оружие в атаки не попадало), атака оружием, которого в инвентаре нет, — из
    /// атак (0.11.2). «Дом Стрэндж» не трогаем: там у оружия свои названия атак.
    pub(crate) fn sync_weapon_attacks_on_load(&mut self) {
        if self.campaign.is_none() {
            return;
        }
        // Атаки в сейв не пишутся — лист собирается заново при каждой загрузке, и строки
        // «⚔ В атаки добавлен…» повторялись в журнале при каждой загрузке (0.11.2). Это сборка,
        // а не событие: журнал не трогаем.
        let log = self.engine_log.clone();
        self.sync_weapon_attacks();
        self.engine_log = log;
    }

    fn sync_weapon_attacks(&mut self) {
        let ids: Vec<String> = self.party.iter().map(|c| c.id.clone()).collect();
        for id in ids {
            let _ = self.drop_missing_weapon_attacks(&id);
        }
        let items: Vec<(String, String)> = self
            .party
            .iter()
            .flat_map(|c| c.inventory.items.iter().map(|i| (c.id.clone(), i.name.clone())))
            .collect();
        for (id, name) in items {
            if matches!(weapon_for(&name), WeaponMatch::Found(_)) {
                let _ = self.weapon_attack_for_item(&id, &name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::Xoshiro256;

    #[test]
    fn names_find_weapons() {
        let name = |n: &str| match weapon_for(n) {
            WeaponMatch::Found(w) => w.id.to_string(),
            WeaponMatch::Ambiguous(_) => "?".into(),
            WeaponMatch::None => "-".into(),
        };
        assert_eq!(name("Кинжал"), "dagger");
        assert_eq!(name("кинжал длинный, с лёгким долом"), "dagger");
        assert_eq!(name("Метательные ножи, связка из трёх"), "dagger");
        assert_eq!(name("Короткий меч с потёртой гардой"), "shortsword");
        assert_eq!(name("ручной топорик"), "handaxe");
        assert_eq!(name("Дубинка, обитая медью"), "club");
        assert_eq!(name("Лёгкий арбалет"), "light_crossbow");
        assert_eq!(name("Тяжёлый арбалет"), "heavy_crossbow");
        assert_eq!(name("Метательное копьё"), "javelin");
        assert_eq!(name("Метательные копья — тяжелее дротика"), "javelin");
        assert_eq!(name("Короткие мечи"), "shortsword");
        assert_eq!(name("Длинным луком"), "longbow");
        assert_eq!(name("Копья"), "spear");
        assert_eq!(name("Шпага"), "scimitar");
        assert_eq!(name("Арбалет"), "?");
        assert_eq!(name("Болты для арбалета"), "-");
        assert_eq!(name("Ножны"), "-");
        assert_eq!(name("Обломок посоха Кестлера"), "-");
        assert_eq!(name("Сломанный лёгкий арбалет"), "-");
        assert_eq!(name("Набор для фальсификации"), "-");
        assert_eq!(armor_for("Кожаный доспех").unwrap().ac, 11);
        assert_eq!(armor_for("Проклёпанный кожаный доспех").unwrap().ac, 12);
    }

    /// Оружие из атак бестиария (`crates/master/src/bestiary.generated.rs`): подобранное у
    /// врага оружие должно попасть в атаки героя.
    #[test]
    fn bestiary_weapons_are_known() {
        for n in [
            "Короткий меч",
            "Копьё",
            "Кинжал",
            "Дубина",
            "Булава",
            "Шпага",
            "Скимитар",
            "Рапира",
            "Длинный меч",
            "Большой топор",
            "Легкий арбалет",
            "Длинный лук",
            "Короткий лук",
            "Ритуальный серп",
            "Абиссальная глефа",
        ] {
            assert!(matches!(weapon_for(n), WeaponMatch::Found(_)), "{n}");
        }
    }

    #[test]
    fn picked_up_weapon_becomes_an_attack() {
        let mut s = crate::recruit::tests::own(3);
        let id = s.party()[0].id.clone();
        let attacks = s.party()[0].profile.attacks.len();
        s.add_item(&id, "Лёгкий арбалет", 1, None, "Оружие", "").unwrap();
        let lines = s.weapon_attack_for_item(&id, "Лёгкий арбалет").unwrap();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("Лёгкий арбалет") && lines[0].contains("1d8"), "{lines:?}");
        assert!(lines[0].contains("нет боеприпасов"), "{lines:?}");
        assert_eq!(s.party()[0].profile.attacks.len(), attacks + 1);
        // Повтор — без дубля.
        assert!(s.weapon_attack_for_item(&id, "Лёгкий арбалет").unwrap().is_empty());
        // Ушло из инвентаря — ушло из атак.
        s.remove_item(&id, "Лёгкий арбалет", 1).unwrap();
        let lines = s.drop_missing_weapon_attacks(&id).unwrap();
        assert!(lines[0].contains("Убрано"), "{lines:?}");
        assert_eq!(s.party()[0].profile.attacks.len(), attacks);
        // Общее слово — просьба уточнить вид.
        let lines = s.weapon_attack_for_item(&id, "Арбалет").unwrap();
        assert!(lines[0].contains("не ясен"), "{lines:?}");
    }

    #[test]
    fn manual_weapon_attack_leaves_with_the_weapon() {
        let mut s = crate::recruit::tests::own(3);
        let id = s.party()[0].id.clone();
        let mut mace = attack_of(&s.party()[0], weapon_row("mace"));
        mace.notes = String::new();
        s.character_mut(&id).unwrap().profile.attacks.push(mace);
        s.add_item(&id, "Булава", 1, None, "Оружие", "").unwrap();
        assert!(s.drop_missing_weapon_attacks(&id).unwrap().is_empty());
        s.remove_item(&id, "Булава", 1).unwrap();
        let lines = s.drop_missing_weapon_attacks(&id).unwrap();
        assert!(lines.iter().any(|l| l.contains("Булава")), "{lines:?}");
        assert!(!s.party()[0].profile.attacks.iter().any(|a| a.name == "Булава"));
    }

    #[test]
    fn master_removes_an_inventory_attack_but_not_a_sheet_one() {
        let mut s = crate::recruit::tests::own(3);
        let id = s.party()[0].id.clone();
        let mut mace = attack_of(&s.party()[0], weapon_row("mace"));
        mace.notes = String::new();
        let sheet = mace.name.clone();
        s.character_mut(&id).unwrap().profile.attacks.push(mace);
        s.add_item(&id, "Боевой посох", 1, None, "Оружие", "").unwrap();
        s.weapon_attack_for_item(&id, "Боевой посох").unwrap();
        let line = s.remove_inventory_attack(&id, "боевой посох").unwrap();
        assert!(line.contains("Убрано из атак: Боевой посох"), "{line}");
        assert!(!s.party()[0].profile.attacks.iter().any(|a| a.name == "Боевой посох"));
        assert!(s.remove_inventory_attack(&id, &sheet).is_err());
        assert!(s.party()[0].profile.attacks.iter().any(|a| a.name == sheet));
        assert!(s.remove_inventory_attack(&id, "Алебарда").is_err());
    }

    fn weapon_row(id: &str) -> &'static WeaponRow {
        table::WEAPONS.iter().find(|w| w.id == id).unwrap()
    }

    #[test]
    fn martial_weapon_without_proficiency_has_no_bonus() {
        let mut s = Session::demo(Xoshiro256::from_seed(1));
        let id = s.party()[0].id.clone();
        s.character_mut(&id)
            .unwrap()
            .profile
            .proficiencies
            .retain(|p| !fold(&p.kind).contains("оруж"));
        s.add_item(&id, "Болты", 20, None, "Оружие", "").unwrap();
        let lines = s.weapon_attack_for_item(&id, "Тяжёлый арбалет").unwrap();
        let added = lines.iter().find(|l| l.contains("Тяжёлый арбалет")).unwrap();
        assert!(added.contains("без владения"), "{added}");
        assert!(!added.contains("нет боеприпасов"), "{added}");
    }
}
