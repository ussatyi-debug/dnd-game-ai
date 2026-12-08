//! Бой как состояние движка (пак 0.10.1).
//!
//! Бой ведёт мастер: попадания, крит и исходы решает он. Движок держит участников боя
//! (герои, спутники, противники со статблоком), очередь инициативы, журнал подписанных
//! бросков и счёт урона противникам, а в конце боя пишет итог в базу знаний и хронику и
//! напоминает о пометке опыта. Состояние боя уходит в сохранение.

use crate::character::CharacterKind;
use crate::error::EngineError;
use crate::knowledge::{name_in_text, NewNote, NoteLayer};
use crate::session::{Mood, Session};

/// Сторона участника боя.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Side {
    /// Отряд игрока.
    Party,
    /// Противник.
    #[default]
    Foe,
    /// Союзник отряда, не входящий в отряд.
    Ally,
}

impl Side {
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_lowercase().as_str() {
            "party" | "отряд" => Some(Self::Party),
            "foe" | "enemy" | "враг" | "противник" => Some(Self::Foe),
            "ally" | "союзник" => Some(Self::Ally),
            _ => None,
        }
    }
}

/// Состояние участника боя.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FighterStatus {
    #[default]
    Active,
    /// Без сознания (0 хитов, не убит).
    Down,
    Dead,
    Fled,
    Surrendered,
}

impl FighterStatus {
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_lowercase().as_str() {
            "active" | "в бою" => Some(Self::Active),
            "down" | "unconscious" | "без сознания" => Some(Self::Down),
            "dead" | "killed" | "мёртв" | "мертв" | "мертва" | "мёртва" | "убит" => {
                Some(Self::Dead)
            }
            "fled" | "сбежал" | "бежал" => Some(Self::Fled),
            "surrendered" | "сдался" => Some(Self::Surrendered),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "в бою",
            Self::Down => "без сознания",
            Self::Dead => "мёртв",
            Self::Fled => "сбежал",
            Self::Surrendered => "сдался",
        }
    }
}

/// Участник боя.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Fighter {
    pub name: String,
    pub side: Side,
    /// Роль безымянного NPC («простолюдин») или вид существа.
    #[cfg_attr(feature = "serde", serde(default))]
    pub role: String,
    /// Откуда числа: «лист», «бестиарий: Обычный человек», «мастер», «по броску инициативы».
    #[cfg_attr(feature = "serde", serde(default))]
    pub source: String,
    #[cfg_attr(feature = "serde", serde(default))]
    pub ac: Option<i32>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub hp_max: Option<u32>,
    /// Урон из подписанных бросков (у членов отряда хиты ведёт лист).
    #[cfg_attr(feature = "serde", serde(default))]
    pub damage: u32,
    #[cfg_attr(feature = "serde", serde(default))]
    pub status: FighterStatus,
    /// Застигнут врасплох: инициатива с помехой (правила 2024 года).
    #[cfg_attr(feature = "serde", serde(default))]
    pub surprised: bool,
    /// Скрыт или в засаде: инициатива с преимуществом.
    #[cfg_attr(feature = "serde", serde(default))]
    pub hidden: bool,
    /// Краткий статблок для мастера: атаки, опасность.
    #[cfg_attr(feature = "serde", serde(default))]
    pub notes: String,
    /// Член отряда: его id (хиты — из листа).
    #[cfg_attr(feature = "serde", serde(default))]
    pub party_id: String,
    /// Опыт за противника по бестиарию (подсказка для пометки опыта).
    #[cfg_attr(feature = "serde", serde(default))]
    pub xp: u32,
}

impl Fighter {
    /// Хиты, которые остались по счёту урона; `None` — максимум не известен.
    pub fn hp_left(&self) -> Option<i64> {
        self.hp_max.map(|m| i64::from(m) - i64::from(self.damage))
    }

    /// Состояние словами, как его видит игрок: «цел / ранен / тяжело ранен / при смерти».
    pub fn health_word(&self) -> &'static str {
        match self.status {
            FighterStatus::Active => {}
            other => return other.label(),
        }
        let Some(max) = self.hp_max.filter(|m| *m > 0) else {
            return if self.damage == 0 { "цел" } else { "ранен" };
        };
        let left = i64::from(max) - i64::from(self.damage);
        let max = i64::from(max);
        if self.damage == 0 {
            "цел"
        } else if left * 4 <= max {
            "при смерти"
        } else if left * 2 <= max {
            "тяжело ранен"
        } else {
            "ранен"
        }
    }
}

/// Новый участник боя — из команды мастера.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewFighter {
    pub name: String,
    pub side: Side,
    pub role: String,
    pub source: String,
    pub ac: Option<i32>,
    pub hp_max: Option<u32>,
    pub surprised: bool,
    pub hidden: bool,
    pub notes: String,
    pub xp: u32,
}

/// Кого участник атаковал последним (урон без цели привязывается к ней).
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TargetLink {
    pub actor: String,
    pub target: String,
}

/// Инициатива участника (для сохранения).
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InitiativeEntry {
    pub name: String,
    pub value: i64,
}

/// Текущий бой.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Combat {
    pub day: u32,
    #[cfg_attr(feature = "serde", serde(default))]
    pub time: Option<String>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub location: String,
    pub fighters: Vec<Fighter>,
    /// Журнал боя: подписанные броски и события.
    #[cfg_attr(feature = "serde", serde(default))]
    pub log: Vec<String>,
    /// Ходы подряд без атак и урона (разговор вне игры не считается).
    #[cfg_attr(feature = "serde", serde(default))]
    pub quiet_turns: u8,
    #[cfg_attr(feature = "serde", serde(default))]
    pub links: Vec<TargetLink>,
    /// Запись «Бой: …» в журнале мастера.
    #[cfg_attr(feature = "serde", serde(default))]
    pub note_id: Option<u64>,
    /// Черновой бой: открыт броском «инициатива:» без команды combat — ждёт состава.
    #[cfg_attr(feature = "serde", serde(default))]
    pub draft: bool,
}

/// Бюджет опыта на персонажа по таблице сложности боя 2024 года (уровни 1–20):
/// низкая, средняя, высокая.
const XP_BUDGET: [[u32; 3]; 20] = [
    [50, 75, 100],
    [100, 150, 200],
    [150, 225, 400],
    [250, 375, 500],
    [500, 750, 1_100],
    [600, 1_000, 1_400],
    [750, 1_300, 1_700],
    [1_000, 1_700, 2_100],
    [1_300, 2_000, 2_600],
    [1_600, 2_300, 3_100],
    [1_900, 2_900, 4_100],
    [2_200, 3_700, 4_700],
    [2_600, 4_200, 5_400],
    [2_900, 4_900, 6_200],
    [3_300, 5_400, 7_800],
    [3_800, 6_100, 9_800],
    [4_500, 7_200, 11_700],
    [5_000, 8_700, 14_200],
    [5_500, 10_700, 17_200],
    [6_400, 13_200, 22_000],
];

/// Бюджет боя отряда: сумма по героям и спутникам в сцене (фамильяры не считаются).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncounterBudget {
    pub low: u32,
    pub moderate: u32,
    pub high: u32,
    /// Сколько членов отряда посчитано.
    pub members: usize,
}

impl EncounterBudget {
    /// Сложность боя по опыту противников (правила 2024 года — с округлением вверх).
    pub fn difficulty(&self, foes_xp: u32) -> &'static str {
        if foes_xp <= self.low {
            "низкая"
        } else if foes_xp <= self.moderate {
            "средняя"
        } else if foes_xp <= self.high {
            "высокая"
        } else {
            "выше высокой — смертельно опасно"
        }
    }

    /// «низкая 1 200, средняя 1 800, высокая 2 400 ПО (отряд из 3)».
    pub fn line(&self) -> String {
        format!(
            "низкая {}, средняя {}, высокая {} ПО (отряд из {})",
            self.low, self.moderate, self.high, self.members
        )
    }
}

/// Напоминание о затихшем бое — раз в столько тихих ходов.
pub const COMBAT_QUIET_TURNS: u8 = 3;
/// Самое длинное в журнале боя (строки сверх — сжимаются, старые уходят).
const COMBAT_LOG_MAX: usize = 60;

/// Вид подписанного броска мастера.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CombatRollKind {
    Attack,
    Damage,
    Save,
    Initiative,
    Other,
}

impl Combat {
    /// Участник по имени в любом падеже: сперва точное совпадение.
    pub fn find(&self, name: &str) -> Option<usize> {
        let key = fold(name);
        if key.is_empty() {
            return None;
        }
        self.fighters
            .iter()
            .position(|f| fold(&f.name) == key)
            .or_else(|| self.fighters.iter().position(|f| name_in_text(&f.name, name)))
            .or_else(|| self.fighters.iter().position(|f| name_in_text(name, &f.name)))
    }

    fn push_log(&mut self, line: String) {
        self.log.push(line);
        if self.log.len() > COMBAT_LOG_MAX {
            let extra = self.log.len() - COMBAT_LOG_MAX;
            self.log.drain(..extra);
        }
    }

    fn roster(&self, side: Side) -> Vec<String> {
        self.fighters.iter().filter(|f| f.side == side).map(|f| f.name.clone()).collect()
    }
}

fn fold(text: &str) -> String {
    text.trim().to_lowercase().replace('ё', "е")
}

/// «08:30» → минуты.
use crate::clock::minutes;

/// Время сцены ушло вперёд больше чем на час (или сменилось словом: «утро» → «вечер»).
pub(crate) fn time_jump(before: Option<&str>, after: Option<&str>) -> bool {
    match (before, after) {
        (Some(a), Some(b)) if fold(a) != fold(b) => match (minutes(a), minutes(b)) {
            (Some(x), Some(y)) => (y - x).rem_euclid(24 * 60) > 60,
            _ => true,
        },
        _ => false,
    }
}

impl Session {
    /// Текущий бой.
    pub fn combat(&self) -> Option<&Combat> {
        self.combat.as_ref()
    }

    /// Участник не может действовать по заметкам мастера («недееспособен», «без сознания»,
    /// «оглушён», «парализован», «окаменел») или выбыл из боя — пометка к его атаке.
    pub fn fighter_incapacitated(&self, name: &str) -> bool {
        let Some(c) = self.combat.as_ref() else { return false };
        let Some(i) = c.find(name) else { return false };
        let f = &c.fighters[i];
        if f.status != FighterStatus::Active {
            return true;
        }
        let notes = fold(&f.notes);
        ["недееспособ", "без сознания", "оглушен", "парализован", "окаменел"]
            .iter()
            .any(|w| notes.contains(w))
    }

    /// Бросок героя этого хода в бою (0.11.1): инициатива — в очередь, атака — цель, урон —
    /// по цели. Цель: названная в объявлении броска («атака: Кинжал → Арбалетчик»), последняя
    /// цель героя или единственный противник в строю. Возвращает строку для мастера. Повтор
    /// запроса в том же ходу (сбой связи) бросок второй раз не вносит.
    pub fn apply_hero_roll(&mut self) -> Option<String> {
        let roll = self.turn_ask.roll.clone()?;
        let hero = self
            .party
            .iter()
            .find(|c| c.kind == crate::character::CharacterKind::Player)?
            .name
            .clone();
        let key = format!("{}|{:?}|{:?}", roll.label, roll.dice, roll.each);
        if let Some(done) = self.hero_roll_applied.as_ref() {
            if done.turn == self.master_turn && done.key == key {
                return done.note.clone();
            }
        }
        let label = fold(&roll.label);
        let total = i64::from(roll.total());
        let named = self.expected_roll.as_ref().map(|e| e.target.trim().to_string());
        let mut damage = None;
        let note = if label.starts_with("инициатив") {
            let fresh = self.initiative_of(&hero).is_none();
            self.note_initiative(&hero, total);
            fresh.then(|| format!("Инициатива {hero}: {total} — записана в очередь боя"))
        } else if self.combat.is_some() && (label.starts_with("атак") || label.starts_with("урон"))
        {
            let target = self.hero_target(&hero, named.as_deref().unwrap_or(""));
            let line = format!("{hero} — {}: {total}", roll.label);
            if label.starts_with("атак") {
                target.as_ref().and_then(|t| {
                    self.note_combat_roll(CombatRollKind::Attack, &hero, t, total, &line);
                    let combat = self.combat.as_ref()?;
                    let f = &combat.fighters[combat.find(t)?];
                    let ac = f.ac?;
                    let natural = roll.natural();
                    let hit = natural != Some(1) && (natural == Some(20) || total >= i64::from(ac));
                    Some(format!(
                        "Атака {hero} по цели {}: {total} против КД {ac} — {}",
                        f.name,
                        if hit { "попадание" } else { "промах" }
                    ))
                })
            } else {
                match target {
                    Some(t) => {
                        let report =
                            self.note_combat_roll(CombatRollKind::Damage, &hero, &t, total, &line);
                        damage = Some((t.clone(), total));
                        Some(format!(
                            "Урон {hero} записан движком: {} — команду урона и бросок [[… | урон: {hero}]] не присылай",
                            report.unwrap_or_else(|| format!("{t}: урон {total}"))
                        ))
                    }
                    None => Some(format!(
                        "Урон {hero} {total}: цель не ясна — запиши броском [[{total} > <цель> | урон: {hero}]]"
                    )),
                }
            }
        } else {
            None
        };
        self.hero_roll_applied = Some(crate::session::HeroRollApplied {
            turn: self.master_turn,
            key,
            note: note.clone(),
            damage,
        });
        note
    }

    /// Цель героя: названная, последняя его цель в бою или единственный противник в строю.
    fn hero_target(&self, hero: &str, named: &str) -> Option<String> {
        let combat = self.combat.as_ref()?;
        if !named.is_empty() {
            return combat.find(named).map(|i| combat.fighters[i].name.clone());
        }
        if let Some(l) = combat.links.iter().find(|l| fold(&l.actor) == fold(hero)) {
            if let Some(i) = combat.find(&l.target) {
                if combat.fighters[i].status == FighterStatus::Active {
                    return Some(combat.fighters[i].name.clone());
                }
            }
        }
        let foes: Vec<&Fighter> = combat
            .fighters
            .iter()
            .filter(|f| f.side == Side::Foe && f.party_id.is_empty())
            .filter(|f| matches!(f.status, FighterStatus::Active | FighterStatus::Surrendered))
            .collect();
        (foes.len() == 1).then(|| foes[0].name.clone())
    }

    /// Подписанный бросок урона героя, который движок уже внёс по броску игрока в этом ходу
    /// (тот же урон) — второй раз не списывается.
    pub(crate) fn hero_damage_already_applied(&self, actor: &str, total: i64) -> bool {
        self.hero_roll_applied.as_ref().is_some_and(|d| {
            d.turn == self.master_turn
                && d.damage.as_ref().is_some_and(|(_, t)| *t == total)
                && self.party.iter().any(|c| {
                    c.kind == crate::character::CharacterKind::Player
                        && fold(&c.name) == fold(actor)
                })
        })
    }

    /// Идёт бой (в том числе черновой).
    pub fn in_combat(&self) -> bool {
        self.combat.is_some()
    }

    /// Ход — разговор вне игры: счётчик затихшего боя стоит.
    pub fn set_turn_out_of_game(&mut self, ooc: bool) {
        self.turn_out_of_game = ooc;
    }

    /// Члены отряда на месте сцены — участники боя.
    fn party_fighters(&self) -> Vec<Fighter> {
        self.party
            .iter()
            .filter(|c| {
                c.kind == CharacterKind::Player
                    || self.same_place(&c.location, &self.scene.location)
            })
            .map(|c| Fighter {
                name: c.name.clone(),
                side: Side::Party,
                source: "лист".into(),
                ac: Some(c.armor_class),
                hp_max: Some(c.hit_points.max),
                party_id: c.id.clone(),
                ..Fighter::default()
            })
            .collect()
    }

    fn new_combat(&self, draft: bool) -> Combat {
        Combat {
            day: self.scene.day,
            time: self.scene.time.clone(),
            location: self.scene.location.clone(),
            fighters: self.party_fighters(),
            draft,
            ..Combat::default()
        }
    }

    fn add_to(combat: &mut Combat, f: NewFighter) -> String {
        let name = f.name.trim().to_string();
        let fighter = Fighter {
            name: name.clone(),
            side: f.side,
            role: f.role,
            source: f.source,
            ac: f.ac,
            hp_max: f.hp_max,
            surprised: f.surprised,
            hidden: f.hidden,
            notes: f.notes,
            xp: f.xp,
            ..Fighter::default()
        };
        // Участник уже есть (открыт броском инициативы) — дополняется числами.
        match combat.fighters.iter_mut().find(|x| fold(&x.name) == fold(&name)) {
            Some(old) => {
                let keep_party = old.party_id.clone();
                let damage = old.damage;
                *old = Fighter { party_id: keep_party, damage, ..fighter };
            }
            None => combat.fighters.push(fighter),
        }
        name
    }

    fn fighter_line(f: &Fighter) -> String {
        let mut line = f.name.clone();
        if !f.role.is_empty() && fold(&f.role) != fold(&f.name) {
            line.push_str(&format!(" ({})", f.role));
        }
        line
    }

    /// Начало боя командой мастера.
    pub fn start_combat(
        &mut self,
        foes: Vec<NewFighter>,
        party_surprised: bool,
        ambush: &[String],
    ) -> Result<String, EngineError> {
        let result = (|| {
            if foes.is_empty() {
                return Err(EngineError::Combat(
                    "у боя нет участников — перечисли противников в «foes»".into(),
                ));
            }
            let mut combat = match self.combat.take() {
                Some(c) if !c.draft => {
                    self.combat = Some(c);
                    return Err(EngineError::Combat(
                        "бой уже идёт — новых участников добавь {\"cmd\":\"combat\",\"add\":[…]}, \
закончить — {\"cmd\":\"combat\",\"end\":true,\"outcome\":\"…\"}"
                            .into(),
                    ));
                }
                Some(mut c) => {
                    // Черновой бой: состав отряда — по текущему месту.
                    for f in self.party_fighters() {
                        if c.find(&f.name).is_none() {
                            c.fighters.push(f);
                        }
                    }
                    c.draft = false;
                    c
                }
                None => self.new_combat(false),
            };
            let names: Vec<String> = foes.iter().map(|f| fold(&f.name)).collect();
            for f in foes {
                Self::add_to(&mut combat, f);
            }
            // Черновой «Бандит» (инициатива общей подписью до начала боя) и «Бандит 1–3» из
            // foes — одна группа: черновой участник без чисел уходит (сейв 30.11.2026).
            let generic: Vec<String> = combat
                .fighters
                .iter()
                .filter(|f| {
                    let key = fold(&f.name);
                    f.side == Side::Foe
                        && f.source == "по броску инициативы"
                        && !names.contains(&key)
                        && names.iter().any(|n| n.starts_with(&format!("{key} ")))
                })
                .map(|f| f.name.clone())
                .collect();
            combat.fighters.retain(|f| !generic.contains(&f.name));
            self.initiative.retain(|(n, _)| !generic.iter().any(|g| fold(g) == fold(n)));
            for f in combat.fighters.iter_mut().filter(|f| f.side == Side::Party) {
                f.surprised |= party_surprised;
            }
            for name in ambush {
                if let Some(i) = combat.find(name) {
                    combat.fighters[i].hidden = true;
                }
            }
            let names: Vec<String> = combat.fighters.iter().map(Self::fighter_line).collect();
            let mut summary = format!("Бой начат: {}", names.join(", "));
            let surprised: Vec<&str> =
                combat.fighters.iter().filter(|f| f.surprised).map(|f| f.name.as_str()).collect();
            if !surprised.is_empty() {
                summary.push_str(&format!(
                    "; застигнуты врасплох (инициатива с помехой): {}",
                    surprised.join(", ")
                ));
            }
            let hidden: Vec<&str> =
                combat.fighters.iter().filter(|f| f.hidden).map(|f| f.name.as_str()).collect();
            if !hidden.is_empty() {
                summary.push_str(&format!(
                    "; скрыты (инициатива с преимуществом): {}",
                    hidden.join(", ")
                ));
            }
            combat.push_log(summary.clone());
            self.combat = Some(combat);
            self.scene.mood = Mood::Battle;
            self.turn_damage = true;
            self.write_combat_note(None);
            Ok(summary)
        })();
        self.logged(result, Clone::clone, || "начало боя".into())
    }

    /// Новые участники идущего боя.
    pub fn add_fighters(&mut self, foes: Vec<NewFighter>) -> Result<String, EngineError> {
        let result = (|| {
            let combat = self.combat.as_mut().ok_or_else(no_combat)?;
            let names: Vec<String> = foes.into_iter().map(|f| Self::add_to(combat, f)).collect();
            if names.is_empty() {
                return Err(EngineError::Combat("некого добавить в бой".into()));
            }
            let line = format!("В бой вступают: {}", names.join(", "));
            combat.push_log(line.clone());
            Ok(line)
        })();
        self.logged(result, Clone::clone, || "участники боя".into())
    }

    /// Состояние участника: «без сознания», «мёртв», «сбежал», «сдался», «в бою».
    pub fn set_fighter(
        &mut self,
        name: &str,
        status: FighterStatus,
    ) -> Result<String, EngineError> {
        let result = (|| {
            let combat = self.combat.as_mut().ok_or_else(no_combat)?;
            let i = combat.find(name).ok_or_else(|| {
                EngineError::Combat(format!("в бою нет участника «{}»", name.trim()))
            })?;
            let fell = combat.fighters[i].side == Side::Foe
                && combat.fighters[i].status == FighterStatus::Active
                && matches!(status, FighterStatus::Down | FighterStatus::Dead);
            combat.fighters[i].status = status;
            let mut line = format!("{} — {}", combat.fighters[i].name, status.label());
            combat.push_log(line.clone());
            if fell {
                for blessing in self.dark_ones_blessing() {
                    line.push_str(&format!("; {blessing}"));
                }
            }
            Ok(line)
        })();
        self.logged(result, Clone::clone, || "участник боя".into())
    }

    /// «Благословение Тёмного» (колдун-исчадие, решение владельца 30.11.2026): враг в бою пал —
    /// члены отряда с умением в бою получают временные хиты: мод. ХАР + уровень колдуна (не
    /// меньше 1), по текущему листу. Временные хиты не складываются — остаётся большее.
    fn dark_ones_blessing(&mut self) -> Vec<String> {
        let in_fight: Vec<String> = self
            .combat
            .iter()
            .flat_map(|c| c.fighters.iter())
            .filter(|f| f.side == Side::Party && f.status == FighterStatus::Active)
            .map(|f| f.party_id.clone())
            .filter(|id| !id.is_empty())
            .collect();
        let mut out = Vec::new();
        for c in self.party.iter_mut().filter(|c| in_fight.contains(&c.id)) {
            let warlock: u32 = c
                .classes
                .iter()
                .filter(|cl| {
                    let class = fold(&cl.class);
                    let sub = cl.subclass.as_deref().map(fold).unwrap_or_default();
                    (class.starts_with("колдун") || class == "warlock")
                        && (sub.contains("исчади") || sub.contains("fiend"))
                })
                .map(|cl| cl.level)
                .sum();
            if warlock == 0 || c.hit_points.current == 0 {
                continue;
            }
            let cha = c.abilities.modifier(crate::Ability::Charisma);
            let amount =
                u32::try_from((cha + i32::try_from(warlock).unwrap_or(0)).max(1)).unwrap_or(1);
            if c.hit_points.temporary >= amount {
                continue;
            }
            c.hit_points.temporary = amount;
            out.push(format!("Благословение Тёмного: {} — {amount} временных хитов", c.name));
        }
        if let Some(combat) = self.combat.as_mut() {
            for line in &out {
                combat.push_log(line.clone());
            }
        }
        out
    }

    /// Итог боя по состояниям участников.
    fn outcome_by_status(combat: &Combat) -> String {
        let foes: Vec<String> = combat
            .fighters
            .iter()
            .filter(|f| f.side == Side::Foe)
            .map(|f| format!("{} — {}", f.name, f.health_word()))
            .collect();
        if foes.is_empty() {
            "исход не указан".into()
        } else {
            foes.join(", ")
        }
    }

    /// Запись «Бой: …» в журнале мастера (новая или обновлённая).
    fn write_combat_note(&mut self, outcome: Option<&str>) {
        let Some(combat) = self.combat.as_ref() else { return };
        let title = format!("Бой: {} (День {})", combat.location, combat.day);
        let mut text = format!(
            "Отряд: {}. Противники: {}.",
            combat.roster(Side::Party).join(", "),
            combat
                .fighters
                .iter()
                .filter(|f| f.side != Side::Party)
                .map(Self::fighter_line)
                .collect::<Vec<_>>()
                .join(", ")
        );
        if !combat.log.is_empty() {
            text.push_str("\nХод боя:\n");
            text.push_str(&combat.log.join("\n"));
        }
        if let Some(o) = outcome {
            text.push_str(&format!("\nИтог: {o}"));
        }
        let note_id = combat.note_id;
        let id = match note_id.and_then(|id| self.notes.iter_mut().find(|n| n.id == id)) {
            Some(note) => {
                note.text = text;
                Some(note.id)
            }
            None => self.create_note(NewNote::new(NoteLayer::Master, &title, &text)).ok(),
        };
        if let Some(c) = self.combat.as_mut() {
            c.note_id = id;
        }
    }

    /// Конец боя: итог в журнал мастера и хронику дня, напоминание об опыте.
    /// `reason` — бой закрыл сам движок (смена места, отдых, время).
    pub fn end_combat(
        &mut self,
        outcome: &str,
        reason: Option<&str>,
    ) -> Result<String, EngineError> {
        let Some(combat) = self.combat.as_ref() else {
            let e = no_combat();
            self.log(format!("Отказ (конец боя): {e}"));
            return Err(e);
        };
        let outcome = match outcome.trim() {
            "" => Self::outcome_by_status(combat),
            o => o.to_string(),
        };
        let outcome = match reason {
            Some(r) => format!("{outcome} (бой закрыт движком: {r})"),
            None => outcome,
        };
        let foes = combat
            .fighters
            .iter()
            .filter(|f| f.side != Side::Party)
            .map(|f| f.name.clone())
            .collect::<Vec<_>>()
            .join(", ");
        let place = combat.location.clone();
        let xp: u32 = combat.fighters.iter().filter(|f| f.side == Side::Foe).map(|f| f.xp).sum();
        self.write_combat_note(Some(&outcome));
        // Хроника дня: строка о бое дописывается к пересказу (мастер потом может его переписать).
        let line = format!("Бой ({place}) с: {foes}. Итог: {outcome}.");
        let today = self.scene.day;
        let existing = self
            .notes
            .iter()
            .find(|n| n.kind == crate::knowledge::NoteKind::Day && n.day == today)
            .map(|n| n.text.clone());
        let chronicle = match existing {
            Some(t) => format!("{}\n{line}", t.trim_end()),
            None => line,
        };
        let since = self.turns_since_chronicle;
        let _ = self.write_chronicle(today, &chronicle);
        self.turns_since_chronicle = since;
        self.combat = None;
        self.initiative.clear();
        if self.scene.mood == Mood::Battle {
            self.scene.mood = Mood::Calm;
        }
        self.battle_unrewarded = true;
        self.combat_xp_hint = xp;
        let summary = format!("Бой окончен: {outcome}");
        self.log(summary.clone());
        Ok(summary)
    }

    /// Подписанный бросок мастера в бою: журнал, последняя цель, счёт урона.
    /// Возвращает строку для мастера о цели урона (хиты, «0 — реши исход»).
    pub fn note_combat_roll(
        &mut self,
        kind: CombatRollKind,
        actor: &str,
        target: &str,
        total: i64,
        line: &str,
    ) -> Option<String> {
        let duplicate =
            kind == CombatRollKind::Damage && self.hero_damage_already_applied(actor, total);
        let combat = self.combat.as_mut()?;
        let mut report = None;
        let target = match (kind, target.trim()) {
            // Урон без цели — по последней цели атакующего.
            (CombatRollKind::Damage, "") => combat
                .links
                .iter()
                .find(|l| fold(&l.actor) == fold(actor))
                .map(|l| l.target.clone())
                .unwrap_or_default(),
            (_, t) => t.to_string(),
        };
        match kind {
            CombatRollKind::Attack if !target.is_empty() => {
                let actor_key = fold(actor);
                combat.links.retain(|l| fold(&l.actor) != actor_key);
                combat
                    .links
                    .push(TargetLink { actor: actor.trim().into(), target: target.clone() });
                combat.quiet_turns = 0;
                self.turn_damage = true;
            }
            CombatRollKind::Attack => {
                combat.quiet_turns = 0;
                self.turn_damage = true;
            }
            CombatRollKind::Damage => {
                combat.quiet_turns = 0;
                self.turn_damage = true;
                if duplicate {
                    return Some(format!(
                        "урон {} уже записан движком по броску игрока — второй раз не списан",
                        actor.trim()
                    ));
                }
                if let Some(i) = combat.find(&target) {
                    let f = &mut combat.fighters[i];
                    if f.party_id.is_empty() {
                        f.damage =
                            f.damage.saturating_add(u32::try_from(total.max(0)).unwrap_or(0));
                        report = Some(match f.hp_left() {
                            Some(left) if left <= 0 => format!(
                                "{}: урон {} из {} хитов — 0 хитов: объяви, без сознания или мёртв(а), \
и отметь {{\"cmd\":\"combat\",\"set\":{{\"name\":\"{}\",\"status\":\"down|dead\"}}}}",
                                f.name,
                                f.damage,
                                f.hp_max.unwrap_or(0),
                                f.name
                            ),
                            Some(left) => format!(
                                "{}: урон {} из {} — осталось {left} хитов ({})",
                                f.name,
                                f.damage,
                                f.hp_max.unwrap_or(0),
                                f.health_word()
                            ),
                            None => format!("{}: урон всего {}", f.name, f.damage),
                        });
                    }
                }
            }
            _ => {}
        }
        let mut entry = line.trim().to_string();
        if kind == CombatRollKind::Damage
            && !target.is_empty()
            && !fold(line).contains(&fold(&target))
        {
            entry.push_str(&format!(" → {target}"));
        }
        if !entry.is_empty() {
            combat.push_log(entry);
        }
        if let Some(r) = &report {
            combat.push_log(r.clone());
        }
        report
    }

    /// Черновой бой: мастер бросил «инициатива: <имя>», не начав бой командой.
    pub(crate) fn ensure_draft_combat(&mut self, name: &str) {
        if self.combat.is_none() {
            let mut combat = self.new_combat(true);
            combat.push_log("Бой открыт броском инициативы (черновой: состав не указан)".into());
            self.combat = Some(combat);
            self.scene.mood = Mood::Battle;
            self.log("Бой открыт броском инициативы — ждём состав командой combat");
        }
        // Член отряда («инициатива: Брокк») — участник отряда с листом, а не новый враг (сейв
        // 30.11.2026: Брокк и Корвус попали во врагов, когда место записано по-разному).
        let key = fold(name);
        let member = self
            .party
            .iter()
            .find(|c| {
                let full = fold(&c.name);
                full == key
                    || full.split_whitespace().next() == Some(key.as_str())
                    || c.id == name.trim()
            })
            .map(|c| Fighter {
                name: c.name.clone(),
                side: Side::Party,
                source: "лист".into(),
                ac: Some(c.armor_class),
                hp_max: Some(c.hit_points.max),
                party_id: c.id.clone(),
                ..Fighter::default()
            });
        if let Some(combat) = self.combat.as_mut() {
            match member {
                Some(f) => {
                    if combat.find(&f.name).is_none() {
                        combat.fighters.push(f);
                    }
                }
                None if combat.find(name).is_none() && !name.trim().is_empty() => {
                    combat.fighters.push(Fighter {
                        name: name.trim().into(),
                        side: Side::Foe,
                        source: "по броску инициативы".into(),
                        ..Fighter::default()
                    });
                }
                None => {}
            }
        }
    }

    /// Счёт затихшего боя в конце хода мастера. Бой по тишине не закрывается — только
    /// напоминание мастеру; разговор вне игры счётчик не двигает.
    pub(crate) fn tick_combat(&mut self) {
        let active = self.turn_damage;
        let ooc = std::mem::take(&mut self.turn_out_of_game);
        if let Some(c) = self.combat.as_mut() {
            if active {
                c.quiet_turns = 0;
            } else if !ooc {
                c.quiet_turns = c.quiet_turns.saturating_add(1);
            }
        }
    }

    /// Бой затих: напоминать мастеру (каждые [`COMBAT_QUIET_TURNS`] тихих ходов).
    pub fn combat_quiet_reminder(&self) -> bool {
        self.combat
            .as_ref()
            .is_some_and(|c| c.quiet_turns > 0 && c.quiet_turns % COMBAT_QUIET_TURNS == 0)
    }

    /// Бой закрывается сам при явном признаке конца: новое место, новый день, время ушло
    /// больше чем на час, отдых, мастер сменил настроение сцены.
    pub(crate) fn close_combat_if(&mut self, reason: &str) {
        if self.combat.is_some() {
            let _ = self.end_combat("", Some(reason));
        }
    }

    /// Опыт за противников закрытого боя по бестиарию (подсказка мастеру; 0 — неизвестно).
    pub fn combat_xp_hint(&self) -> u32 {
        self.combat_xp_hint
    }

    /// Бюджет боя отряда в сцене по таблице 2024 года; `None` — в сцене никого.
    pub fn encounter_budget(&self) -> Option<EncounterBudget> {
        let levels: Vec<u32> = self
            .party
            .iter()
            .filter(|c| c.kind != CharacterKind::Familiar)
            .filter(|c| {
                c.kind == CharacterKind::Player
                    || self.same_place(&c.location, &self.scene.location)
            })
            .map(|c| c.level().clamp(1, 20))
            .collect();
        if levels.is_empty() {
            return None;
        }
        let mut budget = EncounterBudget { low: 0, moderate: 0, high: 0, members: levels.len() };
        for level in levels {
            let row = XP_BUDGET[(level - 1) as usize];
            budget.low += row[0];
            budget.moderate += row[1];
            budget.high += row[2];
        }
        Some(budget)
    }

    /// Блок «[БОЙ]» для хода мастера.
    pub fn combat_lines(&self) -> Vec<String> {
        let Some(c) = self.combat.as_ref() else { return Vec::new() };
        let mut out = Vec::new();
        if c.draft {
            out.push(
                "Бой открыт броском инициативы без команды — укажи состав: \
{\"cmd\":\"combat\",\"start\":true,\"foes\":[{\"name\":\"…\",\"role\":\"…\",\"surprised\":true}]}"
                    .into(),
            );
        }
        for f in &c.fighters {
            let mut line = format!("- {}", Self::fighter_line(f));
            match f.side {
                Side::Party => line.push_str(" [отряд]"),
                Side::Ally => line.push_str(" [союзник]"),
                Side::Foe => {}
            }
            if let Some(ac) = f.ac {
                line.push_str(&format!(", КД {ac}"));
            }
            if f.party_id.is_empty() {
                match (f.hp_max, f.hp_left()) {
                    (Some(max), Some(left)) => {
                        line.push_str(&format!(", хиты {}/{max}", left.max(0)));
                    }
                    _ if f.damage > 0 => line.push_str(&format!(", урон {}", f.damage)),
                    _ => line.push_str(", хиты неизвестны"),
                }
                line.push_str(&format!(" — игроку: «{}»", f.health_word()));
            } else if let Some(p) = self.party.iter().find(|p| p.id == f.party_id) {
                line.push_str(&format!(", хиты {}/{}", p.hit_points.current, p.hit_points.max));
            }
            if f.status != FighterStatus::Active {
                line.push_str(&format!(" — {}", f.status.label()));
            }
            if f.surprised {
                line.push_str(" — застигнут врасплох: инициатива с помехой");
            }
            if f.hidden {
                line.push_str(" — скрыт: инициатива с преимуществом");
            }
            if !f.notes.is_empty() {
                line.push_str(&format!(". {}", f.notes));
            }
            out.push(line);
        }
        let missing: Vec<&str> = c
            .fighters
            .iter()
            .filter(|f| f.status == FighterStatus::Active && self.initiative_of(&f.name).is_none())
            .map(|f| f.name.as_str())
            .collect();
        if !missing.is_empty() {
            out.push(format!("Не бросили инициативу: {}", missing.join(", ")));
        }
        if !c.links.is_empty() {
            let links: Vec<String> =
                c.links.iter().map(|l| format!("{} → {}", l.actor, l.target)).collect();
            out.push(format!("Последние цели: {}", links.join(", ")));
        }
        if let Some(budget) = self.encounter_budget() {
            let foes: Vec<&Fighter> = c.fighters.iter().filter(|f| f.side == Side::Foe).collect();
            let xp: u32 = foes.iter().map(|f| f.xp).sum();
            let unknown: Vec<&str> =
                foes.iter().filter(|f| f.xp == 0).map(|f| f.name.as_str()).collect();
            let mut line = format!(
                "Сложность по таблице 2024 года: противники {xp} ПО — {}; бюджет отряда: {}",
                budget.difficulty(xp),
                budget.line()
            );
            if !unknown.is_empty() {
                line.push_str(&format!("; без опыта по бестиарию: {}", unknown.join(", ")));
            }
            out.push(line);
        }
        let recent: Vec<&String> = c.log.iter().rev().take(6).collect();
        if !recent.is_empty() {
            out.push("Журнал боя (последнее):".into());
            for l in recent.into_iter().rev() {
                out.push(format!("  {l}"));
            }
        }
        out
    }

    /// Инициатива для сохранения.
    pub(crate) fn initiative_entries(&self) -> Vec<InitiativeEntry> {
        self.initiative
            .iter()
            .map(|(name, value)| InitiativeEntry { name: name.clone(), value: *value })
            .collect()
    }
}

fn no_combat() -> EngineError {
    EngineError::Combat(
        "боя нет — начни его {\"cmd\":\"combat\",\"start\":true,\"foes\":[…]}".into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::Xoshiro256;

    fn session() -> Session {
        Session::demo(Xoshiro256::from_seed(7))
    }

    fn foe(name: &str, hp: u32) -> NewFighter {
        NewFighter {
            name: name.into(),
            role: "простолюдин".into(),
            ac: Some(10),
            hp_max: Some(hp),
            surprised: true,
            ..NewFighter::default()
        }
    }

    #[test]
    fn combat_counts_damage_and_closes_with_chronicle() {
        let mut s = session();
        let msg = s.start_combat(vec![foe("Нелла", 4)], false, &[]).unwrap();
        assert!(msg.contains("застигнуты врасплох"), "{msg}");
        assert_eq!(s.scene().mood, Mood::Battle);
        s.note_combat_roll(CombatRollKind::Attack, "Никис", "Нелла", 17, "атака: Никис → Нелла");
        let r = s.note_combat_roll(CombatRollKind::Damage, "Никис", "", 12, "урон: Никис").unwrap();
        assert!(r.contains("0 хитов"), "{r}");
        assert!(s.combat_lines().iter().any(|l| l.contains("при смерти")));
        s.set_fighter("Неллу", FighterStatus::Down).unwrap();
        let end = s.end_combat("", None).unwrap();
        assert!(end.contains("без сознания"), "{end}");
        assert!(s.combat().is_none());
        assert!(s.battle_unrewarded());
        assert!(s.chronicle().iter().any(|n| n.text.contains("Нелла")));
        assert!(s.notes.iter().any(|n| n.title.starts_with("Бой:") && n.text.contains("Итог")));
    }

    #[test]
    fn quiet_combat_only_reminds_and_ooc_does_not_count() {
        let mut s = session();
        s.start_combat(vec![foe("Рабочий", 4)], false, &[]).unwrap();
        s.turn_damage = false;
        for _ in 0..2 {
            s.tick_combat();
        }
        s.set_turn_out_of_game(true);
        s.tick_combat();
        assert!(!s.combat_quiet_reminder());
        s.tick_combat();
        assert!(s.combat_quiet_reminder());
        assert!(s.in_combat());
    }

    #[test]
    fn time_jump_rules() {
        assert!(time_jump(Some("08:00"), Some("10:00")));
        assert!(!time_jump(Some("08:00"), Some("08:30")));
        assert!(time_jump(Some("утро"), Some("вечер")));
        assert!(!time_jump(None, Some("вечер")));
    }

    #[test]
    fn second_start_is_refused_and_draft_upgrades() {
        let mut s = session();
        s.ensure_draft_combat("Вышибала");
        assert!(s.combat().unwrap().draft);
        s.start_combat(vec![foe("Вышибала", 32)], false, &[]).unwrap();
        let c = s.combat().unwrap();
        assert!(!c.draft);
        assert_eq!(c.fighters.iter().filter(|f| f.name == "Вышибала").count(), 1);
        assert!(s.start_combat(vec![foe("Ещё", 4)], false, &[]).is_err());
    }

    #[test]
    fn same_place_by_title_and_party_from_initiative() {
        let mut s = session();
        assert!(s.same_place("Каменный Брод, мельница", "Переправа «Каменный Брод»"));
        assert!(!s.same_place("Вейденбург, Нижний Бастион", "Вейденбург, отель «Золотой Фазан»"));
        s.scene.location = "Каменный Брод, мельница".into();
        let brokk = s.party.iter().position(|c| c.name.starts_with("Брокк")).unwrap();
        s.party[brokk].location = "Переправа «Каменный Брод»".into();
        let corvus = s.party.iter().position(|c| c.name.starts_with("Корвус")).unwrap();
        s.party[corvus].location = "Вейденбург".into();
        // Брокк — на том же месте: в отряде боя; Корвус — по броску инициативы, тоже в отряде.
        s.ensure_draft_combat("Бандит");
        s.ensure_draft_combat("Корвус");
        let c = s.combat().unwrap();
        let side =
            |name: &str| c.fighters.iter().find(|f| f.name.starts_with(name)).map(|f| f.side);
        assert_eq!(side("Брокк"), Some(Side::Party));
        assert_eq!(side("Корвус"), Some(Side::Party));
        assert_eq!(side("Бандит"), Some(Side::Foe));
        // «Бандит» из чернового боя и «Бандит 1–2» из foes — одна группа.
        s.start_combat(vec![foe("Бандит 1", 11), foe("Бандит 2", 11)], false, &[]).unwrap();
        let names: Vec<&str> =
            s.combat().unwrap().fighters.iter().map(|f| f.name.as_str()).collect();
        assert!(!names.contains(&"Бандит"), "{names:?}");
        assert!(names.contains(&"Бандит 1") && names.contains(&"Бандит 2"));
    }

    #[test]
    fn dark_ones_blessing_on_fallen_foe() {
        let mut s = session();
        s.character_mut("pc.nikis").unwrap().hit_points.temporary = 0;
        s.start_combat(vec![foe("Бандит", 11), foe("Головорез", 32)], false, &[]).unwrap();
        let line = s.set_fighter("Бандит", FighterStatus::Dead).unwrap();
        let nikis = s.character("pc.nikis").unwrap();
        let warlock: u32 =
            nikis.classes.iter().filter(|c| c.class == "Колдун").map(|c| c.level).sum();
        let expected =
            u32::try_from(nikis.abilities.modifier(crate::Ability::Charisma)).unwrap() + warlock;
        assert_eq!(nikis.hit_points.temporary, expected);
        assert!(
            line.contains(&format!("Благословение Тёмного: Сэр Никис Стрэндж — {expected}")),
            "{line}"
        );
        // Повторно (мёртв → мёртв) и при уже полных временных хитах — без начисления.
        let again = s.set_fighter("Бандит", FighterStatus::Dead).unwrap();
        assert!(!again.contains("Благословение"));
        let other = s.set_fighter("Головорез", FighterStatus::Down).unwrap();
        assert!(!other.contains("Благословение"), "{other}");
    }

    #[test]
    fn encounter_budget_follows_2024_table() {
        let s = session();
        let b = s.encounter_budget().unwrap();
        assert!(b.members >= 1);
        assert!(b.low < b.moderate && b.moderate < b.high);
        let one = EncounterBudget { low: 50, moderate: 75, high: 100, members: 1 };
        assert_eq!(one.difficulty(50), "низкая");
        assert_eq!(one.difficulty(60), "средняя");
        assert_eq!(one.difficulty(100), "высокая");
        assert!(one.difficulty(101).starts_with("выше"));
    }

    fn hero_roll(s: &mut Session, label: &str, d20: bool, dice: i32, modifier: i32) {
        let roll = crate::session::PlayerRoll {
            label: label.into(),
            dice: vec![dice],
            modifier,
            d20,
            ..Default::default()
        };
        s.set_turn_ask(crate::session::TurnAsk { roll: Some(roll), ..Default::default() });
    }

    fn hero_name(s: &Session) -> String {
        s.party().iter().find(|c| c.kind == CharacterKind::Player).unwrap().name.clone()
    }

    #[test]
    fn hero_initiative_goes_into_the_order() {
        let mut s = session();
        let hero = hero_name(&s);
        s.start_combat(vec![foe("Арбалетчик", 32)], false, &[]).unwrap();
        hero_roll(&mut s, "Инициатива", true, 14, 3);
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("17"), "{note}");
        assert_eq!(s.initiative_of(&hero), Some(17));
        // Повтор запроса после сбоя связи — то же сообщение, очередь не меняется.
        assert_eq!(s.apply_hero_roll().unwrap(), note);
    }

    #[test]
    fn hero_damage_lands_on_the_only_foe_once() {
        let mut s = session();
        let hero = hero_name(&s);
        s.start_combat(vec![foe("Арбалетчик", 32)], false, &[]).unwrap();
        hero_roll(&mut s, "атака: Кинжал", true, 8, 5);
        let hit = s.apply_hero_roll().unwrap();
        assert!(hit.contains("13 против КД 10 — попадание"), "{hit}");
        s.commit_master_turn(s.checkpoint(), Vec::new());
        hero_roll(&mut s, "урон: Кинжал", false, 3, 3);
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("осталось 26"), "{note}");
        // Повтор запроса — урон не списывается второй раз.
        s.apply_hero_roll();
        // Мастер всё же прислал бросок урона героя с тем же итогом — тоже не второй раз.
        let dup =
            s.note_combat_roll(CombatRollKind::Damage, &hero, "Арбалетчик", 6, "урон").unwrap();
        assert!(dup.contains("уже записан"), "{dup}");
        let c = s.combat().unwrap();
        assert_eq!(c.fighters[c.find("Арбалетчик").unwrap()].damage, 6);
    }

    #[test]
    fn hero_damage_without_a_clear_target_asks_the_master() {
        let mut s = session();
        s.start_combat(vec![foe("Бандит", 10), foe("Вор", 10)], false, &[]).unwrap();
        hero_roll(&mut s, "урон: Кинжал", false, 2, 3);
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("цель не ясна"), "{note}");
        // Цель, названная в объявлении броска, — без догадок.
        s.set_expected_roll(Some(crate::session::ExpectedRoll {
            what: "урон: Кинжал".into(),
            target: "Вор".into(),
            ..Default::default()
        }));
        s.commit_master_turn(s.checkpoint(), Vec::new());
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("Вор"), "{note}");
    }

    #[test]
    fn incapacitated_fighter_is_flagged() {
        let mut s = session();
        s.start_combat(vec![foe("Арбалетчик", 32)], false, &[]).unwrap();
        assert!(!s.fighter_incapacitated("Арбалетчик"));
        let c = s.combat.as_mut().unwrap();
        c.fighters.iter_mut().find(|f| f.name == "Арбалетчик").unwrap().notes =
            "Под «Жутким смехом»: ничком, недееспособен".into();
        assert!(s.fighter_incapacitated("Арбалетчика"));
    }

    #[test]
    fn undo_reverts_rolls_made_before_the_commands() {
        let mut s = session();
        s.start_combat(vec![foe("Арбалетчик", 32)], false, &[]).unwrap();
        s.commit_master_turn(s.checkpoint(), Vec::new());
        let log_before = s.combat().unwrap().log.len();
        s.mark_turn_start();
        s.note_combat_roll(CombatRollKind::Attack, "Арбалетчик", "Никис", 20, "атака");
        let before = s.take_turn_start();
        s.commit_master_turn(before, Vec::new());
        assert!(s.combat().unwrap().log.len() > log_before);
        s.undo_master_turn().unwrap();
        assert_eq!(s.combat().unwrap().log.len(), log_before);
    }
}
