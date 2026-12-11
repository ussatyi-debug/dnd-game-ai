//! Персонаж: исходные данные и вычисляемые значения.
//!
//! Хранятся только исходные данные (значения характеристик, уровни классов, ресурсы);
//! модификаторы, бонус мастерства и инициатива вычисляются, поэтому не могут разойтись.

use crate::error::EngineError;
use crate::inventory::Inventory;
use crate::profile::Profile;
use crate::resource::{ResourcePool, RestKind};
use crate::sheet_edits::SheetEdit;
use crate::spellcasting::Spellcasting;

/// Характеристика.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ability {
    Strength,
    Dexterity,
    Constitution,
    Intelligence,
    Wisdom,
    Charisma,
}

impl Ability {
    pub const ALL: [Ability; 6] = [
        Ability::Strength,
        Ability::Dexterity,
        Ability::Constitution,
        Ability::Intelligence,
        Ability::Wisdom,
        Ability::Charisma,
    ];

    /// Сокращение, как в листе персонажа.
    pub fn short_name(self) -> &'static str {
        match self {
            Ability::Strength => "СИЛ",
            Ability::Dexterity => "ЛОВ",
            Ability::Constitution => "ТЕЛ",
            Ability::Intelligence => "ИНТ",
            Ability::Wisdom => "МДР",
            Ability::Charisma => "ХАР",
        }
    }
}

/// Значения характеристик.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AbilityScores {
    pub strength: u8,
    pub dexterity: u8,
    pub constitution: u8,
    pub intelligence: u8,
    pub wisdom: u8,
    pub charisma: u8,
}

impl AbilityScores {
    pub fn get(&self, ability: Ability) -> u8 {
        match ability {
            Ability::Strength => self.strength,
            Ability::Dexterity => self.dexterity,
            Ability::Constitution => self.constitution,
            Ability::Intelligence => self.intelligence,
            Ability::Wisdom => self.wisdom,
            Ability::Charisma => self.charisma,
        }
    }

    pub fn modifier(&self, ability: Ability) -> i32 {
        ability_modifier(self.get(ability))
    }
}

/// Модификатор характеристики: (значение − 10) / 2 с округлением вниз.
pub fn ability_modifier(score: u8) -> i32 {
    (i32::from(score) - 10).div_euclid(2)
}

/// Бонус мастерства по общему уровню: +2 на 1–4, +3 на 5–8, … +6 на 17–20.
pub fn proficiency_bonus(level: u32) -> i32 {
    2 + (level.clamp(1, 20) as i32 - 1) / 4
}

/// Уровень в одном классе (мультикласс — несколько записей).
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassLevel {
    pub class: String,
    pub subclass: Option<String>,
    pub level: u32,
}

/// Хиты.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HitPoints {
    pub current: u32,
    pub max: u32,
    pub temporary: u32,
}

/// Роль в отряде.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharacterKind {
    /// Персонаж игрока.
    Player,
    /// Спутник под управлением мастера.
    Companion,
    /// Фамильяр.
    Familiar,
}

/// Персонаж (исходные данные).
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Character {
    pub id: String,
    pub kind: CharacterKind,
    pub name: String,
    pub title: String,
    pub race: String,
    pub classes: Vec<ClassLevel>,
    pub abilities: AbilityScores,
    pub hit_points: HitPoints,
    pub armor_class: i32,
    pub speed_ft: u32,
    /// Где персонаж сейчас.
    pub location: String,
    pub(crate) resources: Vec<ResourcePool>,
    /// Колдовство; `None` — персонаж не владеет магией.
    pub spellcasting: Option<Spellcasting>,
    /// Полный лист: спасброски, навыки, атаки, умения, владения.
    pub profile: Profile,
    pub inventory: Inventory,
    /// Правки постоянной части листа игроком (поверх листа приложения).
    pub edits: Vec<SheetEdit>,
}

/// Строка характеристики в листе.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbilityLine {
    pub ability: Ability,
    pub label: &'static str,
    pub score: u8,
    pub modifier: i32,
}

/// Лист персонажа для интерфейса: исходные данные плюс вычисленные значения.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharacterSheet {
    pub id: String,
    pub kind: CharacterKind,
    pub name: String,
    pub title: String,
    pub race: String,
    /// Пол: «m», «f» или пусто.
    pub gender: String,
    pub location: String,
    pub classes: Vec<ClassLevel>,
    pub level: u32,
    pub proficiency_bonus: i32,
    pub abilities: Vec<AbilityLine>,
    pub hit_points: HitPoints,
    pub armor_class: i32,
    pub initiative: i32,
    pub speed_ft: u32,
    /// Скорость сейчас (0.13.0): −5 фт за уровень истощения; схвачен или опутан — 0.
    pub speed_now: u32,
    pub resources: Vec<ResourcePool>,
}

impl Character {
    /// Скорость с учётом истощения (−5 фт за уровень, 2024) и состояний «Схвачен», «Опутан»
    /// (0) — 0.13.0.
    pub fn speed_now(&self) -> u32 {
        if crate::conditions::has(&self.profile.conditions, "схвачен")
            || crate::conditions::has(&self.profile.conditions, "опутан")
        {
            return 0;
        }
        self.speed_ft.saturating_sub(5 * u32::from(self.profile.exhaustion))
    }

    /// Общий уровень (сумма уровней классов).
    pub fn level(&self) -> u32 {
        self.classes.iter().map(|c| c.level).sum()
    }

    pub fn proficiency_bonus(&self) -> i32 {
        self.profile.proficiency_override.unwrap_or_else(|| proficiency_bonus(self.level()))
    }

    pub fn initiative(&self) -> i32 {
        self.abilities.modifier(Ability::Dexterity)
    }

    /// Порог критического попадания атакой героя (0.11.3): оружие и безоружный удар — по
    /// умениям Чемпиона (19, с 15 уровня 18); заклинания — по строке листа «Крит заклинаниями
    /// 19–20» (Великий Окуляр Никиса). Возвращает порог и источник (`None` — обычные 20).
    pub fn crit_threshold(&self, spell: bool) -> (i64, Option<String>) {
        let named = |name: &str| self.profile.features.iter().any(|f| f.name.trim() == name);
        if !spell {
            for (name, at) in
                [("Превосходный критический удар", 18), ("Улучшенный критический удар", 19)]
            {
                if named(name) {
                    return (at, Some(name.to_string()));
                }
            }
            return (20, None);
        }
        let texts = self
            .profile
            .notes
            .iter()
            .map(String::as_str)
            .chain(self.profile.features.iter().map(|f| f.text.as_str()));
        for text in texts {
            if let Some(at) = text.find("Крит заклинаниями 19") {
                let source = text[at..]
                    .split_once('(')
                    .and_then(|(_, rest)| rest.split_once(')'))
                    .map_or_else(|| "крит заклинаниями 19–20".to_string(), |(s, _)| s.to_string());
                return (19, Some(source));
            }
        }
        (20, None)
    }

    /// Персонаж мёртв: состояние «Мёртв» в листе (0.11.3).
    pub fn is_dead(&self) -> bool {
        self.profile.conditions.iter().any(|x| {
            let x = x.to_lowercase().replace('ё', "е");
            x.starts_with("мертв")
        })
    }

    /// Стабилен на 0 хитов: без сознания, спасброски от смерти не бросает (0.11.3).
    pub fn is_stable(&self) -> bool {
        self.profile.conditions.iter().any(|x| x.to_lowercase().starts_with("стабил"))
    }

    /// Штраф истощения к тестам d20 по правилам 2024 года: 2 × уровень (0.11.2).
    pub fn exhaustion_penalty(&self) -> i32 {
        2 * i32::from(self.profile.exhaustion)
    }

    /// Строка истощения для мастера и журнала: «истощение 2 (−4 к тестам d20, скорость −10 фт)».
    pub fn exhaustion_text(&self) -> Option<String> {
        let level = self.profile.exhaustion;
        (level > 0).then(|| {
            if level >= 6 {
                "истощение 6 — смерть по правилам".to_string()
            } else {
                format!(
                    "истощение {level} (−{} к тестам d20 — уже в итогах движка, скорость −{} фт)",
                    2 * u32::from(level),
                    5 * u32::from(level)
                )
            }
        })
    }

    pub fn resources(&self) -> &[ResourcePool] {
        &self.resources
    }

    pub fn resource(&self, id: &str) -> Option<&ResourcePool> {
        self.resources.iter().find(|r| r.id() == id)
    }

    /// Ресурс по ID; ошибка, если у персонажа его нет.
    pub fn resource_mut(&mut self, id: &str) -> Result<&mut ResourcePool, EngineError> {
        self.resources
            .iter_mut()
            .find(|r| r.id() == id)
            .ok_or_else(|| EngineError::ResourceNotFound(id.to_string()))
    }

    /// Отдых. Длительный отдых также восстанавливает хиты до максимума.
    /// Возвращает названия восстановленных ресурсов.
    pub fn apply_rest(&mut self, rest: RestKind) -> Vec<String> {
        if rest == RestKind::Long {
            self.hit_points.current = self.hit_points.max;
            // Временные хиты длятся до длительного отдыха (PHB 2024; 0.12.0, тест: «+11» от
            // Благословения Тёмного пережили ночь).
            self.hit_points.temporary = 0;
            if let Some(sc) = self.spellcasting.as_mut() {
                sc.can_prepare = true;
            }
            // Длительный отдых по правилам 2024 года возвращает все потраченные кости хитов
            // (до 0.11.2 — половину, как в 2014) и снимает 1 уровень истощения.
            for dice in self.profile.hit_dice.iter_mut() {
                dice.current = dice.total;
            }
        }
        let mut restored: Vec<String> = self
            .resources
            .iter_mut()
            .filter_map(|r| r.apply_rest(rest).then(|| r.name().to_string()))
            .collect();
        if rest == RestKind::Long && self.profile.exhaustion > 0 && self.profile.exhaustion < 6 {
            self.profile.exhaustion -= 1;
            restored.push(format!("истощение −1 (осталось {})", self.profile.exhaustion));
        }
        restored
    }

    /// Наступление нового дня: восстанавливает ресурсы «1/день».
    pub fn apply_new_day(&mut self) -> Vec<String> {
        self.resources
            .iter_mut()
            .filter_map(|r| r.apply_new_day().then(|| r.name().to_string()))
            .collect()
    }

    /// Лист для интерфейса.
    pub fn sheet(&self) -> CharacterSheet {
        CharacterSheet {
            id: self.id.clone(),
            kind: self.kind,
            name: self.name.clone(),
            title: self.title.clone(),
            race: self.race.clone(),
            gender: self.profile.gender.clone(),
            location: self.location.clone(),
            classes: self.classes.clone(),
            level: self.level(),
            proficiency_bonus: self.proficiency_bonus(),
            abilities: Ability::ALL
                .iter()
                .map(|&a| AbilityLine {
                    ability: a,
                    label: a.short_name(),
                    score: self.abilities.get(a),
                    modifier: self.abilities.modifier(a),
                })
                .collect(),
            hit_points: self.hit_points,
            armor_class: self.armor_class,
            initiative: self.initiative(),
            speed_ft: self.speed_ft,
            speed_now: self.speed_now(),
            resources: self.resources.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::demo_nikis;
    use crate::resource::Recovery;

    #[test]
    fn ability_modifiers_round_down() {
        let cases =
            [(1, -5), (8, -1), (9, -1), (10, 0), (11, 0), (12, 1), (15, 2), (19, 4), (20, 5)];
        for (score, expected) in cases {
            assert_eq!(ability_modifier(score), expected, "значение {score}");
        }
    }

    #[test]
    fn proficiency_by_level() {
        let cases = [(1, 2), (4, 2), (5, 3), (8, 3), (9, 4), (10, 4), (13, 5), (17, 6), (20, 6)];
        for (level, expected) in cases {
            assert_eq!(proficiency_bonus(level), expected, "уровень {level}");
        }
    }

    #[test]
    fn nikis_derived_values_match_sheet() {
        let nikis = demo_nikis();
        assert_eq!(nikis.level(), 12);
        // Бонус мастерства — по листу владельца (+5), не по таблице (+4).
        assert_eq!(nikis.proficiency_bonus(), 5);
        assert_eq!(nikis.initiative(), 2);
        let sheet = nikis.sheet();
        let mods: Vec<i32> = sheet.abilities.iter().map(|a| a.modifier).collect();
        assert_eq!(mods, vec![1, 2, 0, 4, 1, 2]);
        assert_eq!(sheet.abilities[3].label, "ИНТ");
        assert_eq!(nikis.resource("feat.lucky").unwrap().to_string(), "Везунчик 5/5");
    }

    #[test]
    fn rests_follow_resource_rules() {
        let mut nikis = demo_nikis();
        nikis.hit_points.current = 20;
        nikis.resource_mut("feat.lucky").unwrap().spend(2).unwrap();
        nikis.resource_mut("pact.slots").unwrap().spend(2).unwrap();

        nikis.hit_points.temporary = 11;
        let restored = nikis.apply_rest(RestKind::Short);
        assert_eq!(restored, vec!["Ячейки договора (5 круг)".to_string()]);
        assert_eq!(nikis.hit_points.temporary, 11, "короткий отдых временные хиты не снимает");
        assert_eq!(nikis.resource("feat.lucky").unwrap().current(), 3);
        assert_eq!(nikis.hit_points.current, 20);

        let restored = nikis.apply_rest(RestKind::Long);
        assert!(restored.contains(&"Везунчик".to_string()));
        assert_eq!(nikis.resource("feat.lucky").unwrap().current(), 5);
        assert_eq!(nikis.hit_points.current, nikis.hit_points.max);
        assert_eq!(nikis.hit_points.temporary, 0, "длительный отдых снимает временные хиты");
    }

    #[test]
    fn missing_resource_is_an_error() {
        let mut c = Character {
            id: "test".into(),
            kind: CharacterKind::Player,
            name: "Тест".into(),
            title: String::new(),
            race: "Человек".into(),
            classes: vec![ClassLevel { class: "Воин".into(), subclass: None, level: 1 }],
            abilities: AbilityScores {
                strength: 10,
                dexterity: 10,
                constitution: 10,
                intelligence: 10,
                wisdom: 10,
                charisma: 10,
            },
            hit_points: HitPoints { current: 10, max: 10, temporary: 0 },
            armor_class: 10,
            speed_ft: 30,
            location: "Тестовая".into(),
            resources: vec![ResourcePool::new("x", "X", 1, Recovery::Manual)],
            spellcasting: None,
            profile: Profile::default(),
            inventory: Inventory::default(),
            edits: Vec::new(),
        };
        assert_eq!(
            c.resource_mut("feat.lucky"),
            Err(EngineError::ResourceNotFound("feat.lucky".into()))
        );
        assert!(c.resource_mut("x").is_ok());
    }
}
