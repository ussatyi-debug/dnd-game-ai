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

/// Другие названия оружия: основа слова → id. Основа совпадает с началом слова, к ней — не
/// больше трёх букв окончания («кинжал», «кинжала», «ножи»).
const ALIASES: &[(&str, &str)] = &[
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

/// Оружие из таблицы по названию предмета: точное название, название внутри («старый лёгкий
/// арбалет»), затем другие названия («метательный нож» → кинжал).
pub fn weapon_for(name: &str) -> WeaponMatch {
    let key = words(name).join(" ");
    if key.is_empty() || AMMO.iter().any(|a| key.split(' ').any(|w| w.starts_with(a))) {
        return WeaponMatch::None;
    }
    let mut by_length: Vec<&'static WeaponRow> = table::WEAPONS.iter().collect();
    by_length.sort_by_key(|w| std::cmp::Reverse(w.name.chars().count()));
    for w in by_length {
        let n = words(w.name).join(" ");
        if key == n || format!(" {key} ").contains(&format!(" {n} ")) {
            return WeaponMatch::Found(w);
        }
    }
    let ws = words(name);
    for (stem, id) in ALIASES {
        let hit = ws.iter().any(|w| {
            w.starts_with(stem)
                && w.chars().count() <= stem.chars().count() + 3
                && !NOT_WEAPONS.contains(&w.as_str())
        });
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
    let mut notes: Vec<&str> = w.properties.to_vec();
    notes.push(FROM_INVENTORY);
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
        let ammo = c.inventory.items.iter().any(|i| {
            i.quantity > 0 && words(&i.name).iter().any(|w| AMMO.iter().any(|a| w.starts_with(a)))
        });
        let attack = attack_of(c, w);
        let line = c.attack_line(&attack);
        let prof = if attack.proficient == Some(true) { "" } else { " (без владения)" };
        let needs_ammo = w.properties.iter().any(|p| fold(p).starts_with("боеприпас"));
        let ammo_note = if needs_ammo && !ammo { " — нет боеприпасов" } else { "" };
        let text = format!(
            "⚔ В атаки добавлен: {} — {:+}{prof}, {}{ammo_note}",
            w.name, line.to_hit, line.damage
        );
        c.profile.attacks.push(attack);
        self.log(text.clone());
        Ok(vec![text])
    }

    /// Предмет ушёл из инвентаря: атаки, добавленные движком из инвентаря, без своего оружия —
    /// убираются.
    pub fn drop_missing_weapon_attacks(&mut self, id: &str) -> Result<Vec<String>, EngineError> {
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
            .filter(|a| a.notes.contains(FROM_INVENTORY) && !held.contains(&fold(&a.name)))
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

    /// Загрузка сейва своей кампании: оружие в инвентаре без атаки — в атаки (до 0.11.1
    /// подобранное оружие в атаки не попадало). «Дом Стрэндж» не трогаем: там у оружия свои
    /// названия атак.
    pub(crate) fn sync_weapon_attacks_on_load(&mut self) {
        if self.campaign.is_none() {
            return;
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
        assert_eq!(name("Арбалет"), "?");
        assert_eq!(name("Болты для арбалета"), "-");
        assert_eq!(name("Ножны"), "-");
        assert_eq!(name("Набор для фальсификации"), "-");
        assert_eq!(armor_for("Кожаный доспех").unwrap().ac, 11);
        assert_eq!(armor_for("Проклёпанный кожаный доспех").unwrap().ac, 12);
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
