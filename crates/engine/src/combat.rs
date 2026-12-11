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
            // Состояние словами («ранен», «при смерти») — боец ещё в бою (0.12.0, прогон: Haiku
            // отмечал «ранен» командой set, отказ стоил запроса на исправление).
            "active"
            | "в бою"
            | "ранен"
            | "ранена"
            | "тяжело ранен"
            | "тяжело ранена"
            | "при смерти"
            | "цел"
            | "цела"
            | "wounded"
            | "bloodied" => Some(Self::Active),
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

/// Атака бойца полями (пак 0.12.0, H3): из бестиария, листа спутника или команды мастера.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FighterAttack {
    pub name: String,
    /// «ближняя», «дальняя», «ближняя или дальняя».
    #[cfg_attr(feature = "serde", serde(default))]
    pub kind: String,
    pub bonus: i32,
    /// Кубы урона: «2d6», «1d6+2d4»; пусто — урон без кубов.
    #[cfg_attr(feature = "serde", serde(default))]
    pub dice: String,
    /// Прибавка к урону.
    #[cfg_attr(feature = "serde", serde(default))]
    pub flat: i32,
    /// Урон словами: «рубящего урона».
    #[cfg_attr(feature = "serde", serde(default))]
    pub damage: String,
    /// «досягаемость 10 фт», «дистанция 80/320 фт».
    #[cfg_attr(feature = "serde", serde(default))]
    pub reach: String,
    /// Эффект попадания сверх урона.
    #[cfg_attr(feature = "serde", serde(default))]
    pub effect: String,
}

impl FighterAttack {
    /// «Рывок +7 (2d6+4), досягаемость 10 фт».
    pub fn short(&self) -> String {
        let dmg = match (self.dice.is_empty(), self.flat) {
            (true, f) => f.to_string(),
            (false, 0) => self.dice.clone(),
            (false, f) => format!("{}{f:+}", self.dice),
        };
        let mut line = format!("{} {:+} ({dmg})", self.name, self.bonus);
        if !self.reach.is_empty() {
            line.push_str(&format!(", {}", self.reach));
        }
        line
    }
}

/// Атаки бойца за ход (пак 0.12.0, H3): места атак и варианты на каждое место.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AttackPlan {
    #[cfg_attr(feature = "serde", serde(default))]
    pub attacks: Vec<FighterAttack>,
    /// Варианты атаки на каждое место (номера в `attacks`). Пусто — по одной любой атаке.
    #[cfg_attr(feature = "serde", serde(default))]
    pub slots: Vec<Vec<u8>>,
    /// Атак за ход по числу голов (гидра): число голов; 0 — места из `slots`.
    #[cfg_attr(feature = "serde", serde(default))]
    pub heads: u8,
    /// Мультиатака текстом (замены атак — словами мастеру).
    #[cfg_attr(feature = "serde", serde(default))]
    pub multi: String,
}

impl AttackPlan {
    /// Атак за ход.
    pub fn per_turn(&self) -> usize {
        if self.heads > 0 {
            usize::from(self.heads)
        } else if self.slots.is_empty() {
            usize::from(!self.attacks.is_empty())
        } else {
            self.slots.len()
        }
    }

    /// Варианты атаки на место `i` (по головам — те же, что у первого места).
    pub fn options(&self, i: usize) -> Vec<&FighterAttack> {
        let slot = self.slots.get(i).or_else(|| self.slots.first());
        match slot {
            Some(idx) => idx.iter().filter_map(|&n| self.attacks.get(usize::from(n))).collect(),
            None => self.attacks.iter().collect(),
        }
    }

    /// «за ход: 3 × Рывок +7 (2d6+4), досягаемость 10 фт» — строка для «[БОЙ]».
    pub fn line(&self) -> Option<String> {
        let n = self.per_turn();
        if n == 0 {
            return None;
        }
        // Места по порядку, одинаковые подряд — одной группой.
        let mut groups: Vec<(usize, String)> = Vec::new();
        for i in 0..n {
            let text = self.options(i).iter().map(|a| a.short()).collect::<Vec<_>>().join(" или ");
            match groups.last_mut() {
                Some((count, t)) if *t == text => *count += 1,
                _ => groups.push((1, text)),
            }
        }
        let body = groups
            .iter()
            .map(|(c, t)| if *c > 1 { format!("{c} × {t}") } else { t.clone() })
            .collect::<Vec<_>>()
            .join("; ");
        let heads =
            if self.heads > 0 { format!(" (голов {})", self.heads) } else { String::new() };
        Some(format!("за ход{heads}: {body}"))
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
    /// Модификатор инициативы (ЛОВ из бестиария): инициативу, которую бросает движок, он
    /// прибавляет (0.11.2: бросалась голая d20).
    #[cfg_attr(feature = "serde", serde(default))]
    pub initiative_bonus: i32,
    /// Атаки за ход полями (пак 0.12.0, H3).
    #[cfg_attr(feature = "serde", serde(default))]
    pub plan: AttackPlan,
    /// Состояния противника или союзника (у членов отряда — в листе): «Лежит ничком»,
    /// «Ослеплён», «Благословлён» (пак 0.13.0).
    #[cfg_attr(feature = "serde", serde(default))]
    pub conditions: Vec<String>,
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
    /// Модификатор инициативы (ЛОВ из бестиария).
    pub initiative_bonus: i32,
    /// Атаки за ход полями (пак 0.12.0, H3).
    pub plan: AttackPlan,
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

/// Атака по участнику боя в ходу мастера: попала ли (урон после промаха не списывается).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttackOutcome {
    pub turn: u64,
    /// Атакующий (строчными, ё → е).
    pub actor: String,
    pub target: String,
    pub hit: bool,
    pub line: String,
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
    /// Последний спасбросок противника: (имя, ход мастера) — цель урона заклинания героя без
    /// названной цели (0.11.2: урон «Священного пламени» ушёл тому, кого бил «Духовным оружием»).
    #[cfg_attr(feature = "serde", serde(default))]
    pub last_foe_save: Option<(String, u64)>,
    /// Спасброски противников последних ходов: (имя, итог, ход мастера) — урон заклинания героя
    /// по площади всем, кто бросал (решение владельца 10.12.2026: один бросок — на всех).
    #[cfg_attr(feature = "serde", serde(default))]
    pub foe_saves: Vec<(String, i64, u64)>,
    /// Ход мастера, в котором бой открыт (0.12.0): в первом раунде до героя ходят только те, чья
    /// инициатива выше.
    #[cfg_attr(feature = "serde", serde(default))]
    pub opened_turn: u64,
    /// Ход мастера, в котором записана инициатива героя: ответ этого хода — первый раунд до
    /// героя (0.12.0, тест на Sonnet: бой открыт ходом раньше броска инициативы — хозяин дома с
    /// инициативой 19 «пропустил ход» перед героем с 21).
    #[cfg_attr(feature = "serde", serde(default))]
    pub hero_init_turn: Option<u64>,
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
            .or_else(|| self.find_by_ordinal(name))
    }

    /// «Первый головорез» → «Головорез у поворота 1» (0.11.2, Haiku звал участников по порядку):
    /// порядковое слово — номер в имени, остальные слова — как обычно; только если такой один.
    fn find_by_ordinal(&self, name: &str) -> Option<usize> {
        const ORDINALS: [(&str, &str); 5] =
            [("перв", "1"), ("втор", "2"), ("трет", "3"), ("четв", "4"), ("пят", "5")];
        let folded = fold(name);
        let words: Vec<&str> =
            folded.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        let (pos, number) = words.iter().enumerate().find_map(|(i, w)| {
            ORDINALS.iter().find(|(stem, _)| w.starts_with(stem)).map(|(_, n)| (i, *n))
        })?;
        let rest: Vec<&str> =
            words.iter().enumerate().filter(|(i, _)| *i != pos).map(|(_, w)| *w).collect();
        if rest.is_empty() {
            return None;
        }
        let rest = rest.join(" ");
        let hits: Vec<usize> = self
            .fighters
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                let own = fold(&f.name);
                own.split(|c: char| !c.is_alphanumeric()).any(|w| w == number)
                    && name_in_text(&rest, &f.name)
            })
            .map(|(i, _)| i)
            .collect();
        (hits.len() == 1).then(|| hits[0])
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

/// Итог проверки героя для чата: «Ловкость рук: Сэр Никис Стрэндж — 11 (4 + 7)», с режимом
/// броска; итог, названный игроком, — без разбивки. КС не раскрывается.
fn check_shown(roll: &crate::session::PlayerRoll, hero: &str) -> String {
    let total = roll.total();
    let label = roll.label.trim();
    let mut label: String = label.chars().take(1).flat_map(char::to_uppercase).collect();
    label.push_str(&roll.label.trim().chars().skip(1).collect::<String>());
    let parts = match roll.natural() {
        Some(n) if roll.modifier > 0 => format!(" ({n} + {})", roll.modifier),
        Some(n) if roll.modifier < 0 => format!(" ({n} − {})", -roll.modifier),
        _ => String::new(),
    };
    let nat = match roll.natural() {
        Some(20) => ", натуральная 20",
        Some(1) => ", натуральная 1",
        _ => "",
    };
    let mode =
        if roll.mode.trim().is_empty() { String::new() } else { format!(", {}", roll.mode.trim()) };
    // Чей бросок, подпись уже говорит («Внимательность: Юссач» — дозор фамильяра).
    if label.contains(':') {
        return format!("{label} — {total}{parts}{mode}{nat}");
    }
    format!("{label}: {hero} — {total}{parts}{mode}{nat}")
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

    /// Состояния бойца: у члена отряда — из листа, у противника и союзника — из боя (0.13.0).
    pub fn fighter_conditions(&self, name: &str) -> Vec<String> {
        let Some(c) = self.combat.as_ref() else {
            return self
                .party
                .iter()
                .find(|p| p.name == name)
                .map(|p| p.profile.conditions.clone())
                .unwrap_or_default();
        };
        let Some(i) = c.find(name) else {
            return self
                .party
                .iter()
                .find(|p| p.name == name)
                .map(|p| p.profile.conditions.clone())
                .unwrap_or_default();
        };
        let f = &c.fighters[i];
        if f.party_id.is_empty() {
            return f.conditions.clone();
        }
        self.party
            .iter()
            .find(|p| p.id == f.party_id)
            .map(|p| p.profile.conditions.clone())
            .unwrap_or_default()
    }

    /// Состояние противника или союзника в бою (`condition` с именем бойца, 0.13.0): «Лежит
    /// ничком», «Ослеплён», «Благословлён»… Названия — как у членов отряда.
    pub fn set_fighter_condition(
        &mut self,
        name: &str,
        condition: &str,
        active: bool,
    ) -> Result<String, EngineError> {
        let result = (|| {
            let combat = self
                .combat
                .as_mut()
                .ok_or_else(|| EngineError::CharacterNotFound(name.to_string()))?;
            let i = combat
                .find(name)
                .filter(|&i| combat.fighters[i].party_id.is_empty())
                .ok_or_else(|| EngineError::CharacterNotFound(name.to_string()))?;
            let canonical = crate::profile::canonical_condition(condition)
                .ok_or_else(|| EngineError::UnknownCondition(condition.trim().to_string()))?;
            let f = &mut combat.fighters[i];
            if active {
                if !f.conditions.iter().any(|c| c == canonical) {
                    f.conditions.push(canonical.to_string());
                }
                Ok(format!("{}: состояние «{canonical}»", f.name))
            } else {
                f.conditions.retain(|c| c != canonical);
                Ok(format!("{}: снято состояние «{canonical}»", f.name))
            }
        })();
        self.logged(result, Clone::clone, || format!("состояние, {name}"))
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
        if crate::conditions::incapacitated(&self.fighter_conditions(name)) {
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
        let (hero_id, hero) = self
            .party
            .iter()
            .find(|c| c.kind == crate::character::CharacterKind::Player)
            .map(|c| (c.id.clone(), c.name.clone()))?;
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
        let mut healed = None;
        let mut shown = None;
        let note = if label.starts_with("кость хит") {
            // Кости хитов (0.11.2): сколько кубов брошено, столько и тратится (0.11.3), хиты растут
            // на итог.
            // «2d8: 6 + 8 = 14» — кубов два, хоть разбивки по попаданиям и нет (0.12.0, тест:
            // брошено две кости, потрачена одна).
            let count = u32::try_from(roll.each.len().max(roll.dice.len())).unwrap_or(1).max(1);
            // ТЕЛ — к каждой кости (0.12.0, тест на Sonnet: «2d8: 7 + 5» дали +14, а не +16).
            let total = if roll.given_total || !roll.each.is_empty() {
                total
            } else {
                total + i64::from(roll.modifier) * i64::from(count - 1)
            };
            Some(match self.spend_hit_die(&hero_id, 0, count, total) {
                Ok(line) => {
                    healed = Some((hero_id.clone(), u32::try_from(total.max(0)).unwrap_or(0)));
                    let what = if count > 1 {
                        format!("кости хитов ({count})")
                    } else {
                        "кость хитов".into()
                    };
                    shown = Some(format!("{what}: {hero} — +{total} хитов"));
                    format!("{line} — записано движком, команду hp не присылай")
                }
                Err(e) => e.to_string(),
            })
        } else if label.starts_with("лечен") {
            let (line, member) = self.apply_hero_heal(named.as_deref().unwrap_or(""), total);
            if let Some((id, n)) = &member {
                let who = self.character(id).map_or_else(|_| id.clone(), |c| c.name.clone());
                shown = Some(format!("лечение: {hero} → {who} — {n}"));
            }
            healed = member;
            Some(line)
        } else if label.starts_with("спасбросок от смерт") {
            let natural = roll.natural().map(i64::from).unwrap_or(total);
            Some(match self.death_save(&hero_id, natural) {
                Ok(line) => format!("{line} — записано движком"),
                Err(e) => e.to_string(),
            })
        } else if label.starts_with("инициатив") {
            let fresh = self.initiative_of(&hero).is_none();
            self.note_initiative(&hero, total);
            let foes = if fresh { self.roll_missing_initiative() } else { Vec::new() };
            fresh.then(|| {
                let mut line = format!("Инициатива {hero}: {total} — записана в очередь боя");
                if !foes.is_empty() {
                    line.push_str(&format!(
                        "; инициатива остальных брошена движком (d20 + ЛОВ из бестиария): {} — \
не перебрасывай, ходы по очереди [ИНИЦИАТИВА БОЯ]",
                        foes.join(", ")
                    ));
                }
                line
            })
        } else if self.combat.is_some() && (label.starts_with("атак") || label.starts_with("урон"))
        {
            let target =
                self.hero_target(&hero, named.as_deref().unwrap_or(""), label.starts_with("урон"));
            let line = format!("{hero} — {}: {total}", roll.label);
            if label.starts_with("атак") {
                let split = named
                    .as_deref()
                    .and_then(|n| self.split_targets(n))
                    .filter(|t| t.len() == roll.each.len());
                target.as_ref().and_then(|t| {
                    // Несколько атак одним броском (лучи, мультиатака) — каждая по отдельности;
                    // цели через запятую — по одной на бросок.
                    if roll.d20 && roll.each.len() > 1 && !roll.given_total {
                        let targets = split.clone().unwrap_or_else(|| vec![t.clone()]);
                        let (text, line) =
                            self.hero_attack_series(&hero_id, &hero, &targets, &roll)?;
                        shown = Some(line);
                        return Some(text);
                    }
                    self.note_combat_roll(CombatRollKind::Attack, &hero, t, total, &line);
                    let natural = roll.natural();
                    let (hit, ac) = self.attack_hits(t, total, natural)?;
                    let outcome = if hit { "попадание" } else { "промах" };
                    // Крит — по кубу, не по итогу (0.11.2, Haiku счёл итог 20 при кубе 14
                    // критом); порог — из листа: Чемпион 19/18, Великий Окуляр — заклинания
                    // на 19 (0.11.3). Автопопадание — только натуральная 20.
                    let (threshold, source) = self.hero_crit_threshold(&hero_id, &roll.label);
                    let auto_crit = hit && self.hero_auto_crit(&hero_id, &roll.label, t);
                    let crit = auto_crit
                        || natural.is_some_and(|n| n == 20 || (hit && i64::from(n) >= threshold));
                    let source = if auto_crit && natural != Some(20) {
                        Some("вплотную по беспомощной цели".to_string())
                    } else {
                        source
                    };
                    self.hero_last_attack = Some((self.master_turn, crit));
                    self.hero_series = None;
                    let die = match natural {
                        Some(20) => " (натуральная 20 — крит: кубы урона вдвое)".to_string(),
                        Some(n) if crit => format!(
                            " (на кубе {n} — крит ({}): кубы урона вдвое)",
                            source.clone().unwrap_or_default()
                        ),
                        Some(n) if hit => format!(" (на кубе {n} — не крит)"),
                        _ => String::new(),
                    };
                    let text =
                        format!("Атака {hero} по цели {t}: {total} против КД {ac} — {outcome}{die}");
                    self.note_attack_outcome(&hero, t, hit, &text);
                    // Одна атака из нескольких за действие (0.12.0, тест на Sonnet: мастер
                    // забыл вторую атаку воина 5 уровня и отдал ход противникам).
                    let per_action = self.hero_weapon_attacks(&hero_id, &roll.label);
                    let note = if per_action > 1 {
                        format!(
                            " [у героя {per_action} атаки за действие (Дополнительная атака): \
если остальные ещё не брошены — спроси их, прежде чем ходят другие]"
                        )
                    } else {
                        String::new()
                    };
                    let mark = crit_mark(natural.unwrap_or(0), crit, source.as_deref());
                    shown = Some(format!("атака: {hero} → {t} — {total} ({outcome}{mark})"));
                    if !hit {
                        return Some(format!("{text}: урон не бросается{note}"));
                    }
                    // Урон без куба (безоружный удар: 1 + СИЛ) движок списывает сам (0.11.2).
                    let fixed = self.hero_fixed_damage(&roll.label);
                    Some(match fixed {
                        Some(n) => {
                            let dline = format!("{hero} — урон: {n}");
                            let report =
                                self.note_combat_roll(CombatRollKind::Damage, &hero, t, n, &dline);
                            damage = Some((t.clone(), n));
                            if let Some(s) = shown.as_mut() {
                                s.push_str(&format!("; урон {n}"));
                            }
                            format!(
                                "{text}; урон {n} (без куба) записан движком: {} — урон не проси и не присылай{note}",
                                report.unwrap_or_else(|| format!("{t}: урон {n}"))
                            )
                        }
                        None => format!("{text}{note}"),
                    })
                })
            } else {
                // Атака героя — в прошлом ходу мастера, урон — в этом.
                let since = self.master_turn.saturating_sub(1);
                let missed =
                    target.as_deref().and_then(|t| self.attacks_missed_since(t, &hero, since));
                let area = self.area_save_targets(named.as_deref().unwrap_or(""), &hero_id);
                // Серия по разным целям: урон каждого попадания — своей цели.
                let split: Option<Vec<String>> = self
                    .hero_series_of(&roll.label)
                    .map(|hits| hits.iter().map(|(_, t)| t.clone()).collect::<Vec<_>>())
                    .filter(|t: &Vec<String>| {
                        t.len() == roll.each.len() && t.iter().any(|x| x != &t[0])
                    });
                if let Some(targets) = split {
                    let mut parts = Vec::new();
                    let mut reports = Vec::new();
                    for (t, dealt) in targets.iter().zip(roll.totals()) {
                        let dealt = i64::from(dealt).max(0);
                        parts.push(format!("{t} — {dealt}"));
                        let l = format!("{line} → {t}: {dealt}");
                        if let Some(r) =
                            self.note_combat_roll(CombatRollKind::Damage, &hero, t, dealt, &l)
                        {
                            reports.push(r);
                        }
                    }
                    damage = targets.first().map(|t| (t.clone(), total));
                    shown = Some(format!("урон: {hero} → {}", parts.join(", ")));
                    self.hero_series = None;
                    Some(format!(
                        "Урон {hero} по целям серии записан движком: {} — урон по этим целям не присылай{}",
                        parts.join(", "),
                        if reports.is_empty() { String::new() } else { format!(" ({})", reports.join("; ")) }
                    ))
                } else {
                    match target {
                    Some(_) if missed.is_some() => Some(format!(
                        "Урон {hero} не записан: {} — урона нет",
                        missed.unwrap_or_default()
                    )),
                    // Заклинание по площади: один бросок — всем, кто бросал спасбросок (провал —
                    // полный урон, успех — половина; заговор при успехе — без урона).
                    Some(_) if area.len() >= 2 => {
                        let leveled = label.contains("круг");
                        let mut parts = Vec::new();
                        let mut reports = Vec::new();
                        for (t, saved) in &area {
                            let dealt = match (saved, leveled) {
                                (false, _) => total,
                                (true, true) => total / 2,
                                (true, false) => 0,
                            };
                            let mark = if *saved { " (спасбросок — половина)" } else { "" };
                            let mark = if *saved && !leveled { " (спасбросок — без урона)" } else { mark };
                            parts.push(format!("{t} — {dealt}{mark}"));
                            if dealt > 0 {
                                let l = format!("{line} → {t}: {dealt}");
                                if let Some(r) =
                                    self.note_combat_roll(CombatRollKind::Damage, &hero, t, dealt, &l)
                                {
                                    reports.push(r);
                                }
                            }
                        }
                        damage = area.first().map(|(t, _)| (t.clone(), total));
                        shown = Some(format!("урон: {hero} → {}", parts.join(", ")));
                        self.hero_series = None;
                        if let Some(c) = self.combat.as_mut() {
                            c.foe_saves.clear();
                        }
                        Some(format!(
                            "Урон {hero} по площади записан движком всем, кто бросал спасбросок: {} — урон по этим целям не присылай{}",
                            parts.join(", "),
                            if reports.is_empty() { String::new() } else { format!(" ({})", reports.join("; ")) }
                        ))
                    }
                    Some(t) => {
                        let report =
                            self.note_combat_roll(CombatRollKind::Damage, &hero, &t, total, &line);
                        damage = Some((t.clone(), total));
                        shown = Some(format!("урон: {hero} → {t} — {total}"));
                        self.hero_series = None;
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
            }
        } else {
            None
        };
        // Проверка, спасбросок, инициатива — итог строкой в чат игроку (решение владельца
        // 10.12.2026: игрок видел «d20: 4», а итог с модификатором — только если мастер скажет).
        if shown.is_none() && roll.d20 && roll.each.is_empty() {
            shown = Some(check_shown(&roll, &hero));
        }
        self.hero_roll_applied = Some(crate::session::HeroRollApplied {
            turn: self.master_turn,
            key,
            note: note.clone(),
            damage,
            heal: healed,
            shown,
        });
        note
    }

    /// Итог броска героя этого хода мастера для чата игрока (атака, урон, лечение).
    pub fn hero_roll_shown(&self) -> Option<String> {
        self.hero_roll_applied
            .as_ref()
            .filter(|d| d.turn == self.master_turn)
            .and_then(|d| d.shown.clone())
    }

    /// Попадания последней серии атак героя (этот или прошлый ход мастера), если урон `label`
    /// («урон: Мистический заряд») — от той же атаки: крит ли каждое попадание.
    pub fn hero_series_hits(&self, label: &str) -> Option<Vec<bool>> {
        self.hero_series_of(label).map(|hits| hits.iter().map(|(crit, _)| *crit).collect())
    }

    /// Попадания последней серии атак героя с целью каждого: (крит, цель).
    fn hero_series_of(&self, label: &str) -> Option<&Vec<(bool, String)>> {
        let (turn, attack, hits) = self.hero_series.as_ref()?;
        // Круг в скобках не в счёт: «атака: Палящий луч» и «урон: Палящий луч (5 круг)» — одна
        // серия (0.12.0, тест на Sonnet: урон четырёх попавших лучей сведён к 2d6 «по листу»).
        let name = |l: &str| {
            let n = l.split_once(':').map_or(l, |(_, r)| r).split('→').next().unwrap_or("");
            fold(n.split('(').next().unwrap_or("").trim())
        };
        // Ход атаки и ещё два: между атакой и уроном бывает переспрос (0.12.0, тест на Sonnet:
        // 12d6 за пять лучей — сначала прислано 10 кубов, мастер попросил заново, и урон ушёл
        // одной цели — серия уже истекла).
        (turn + 3 >= self.master_turn && !hits.is_empty() && name(label) == name(attack))
            .then_some(hits)
    }

    /// Цели серии через запятую («Серый арбалетчик 1, 2, 3», «Вор, Громила и Тень», 0.12.0, тест
    /// на Sonnet: три луча в трёх арбалетчиков ушли все в первого): участники боя по порядку;
    /// голое число — номер при имени первой цели. `None` — одна цель или кто-то не найден.
    fn split_targets(&self, named: &str) -> Option<Vec<String>> {
        let combat = self.combat.as_ref()?;
        let parts: Vec<String> = named
            .replace(" и ", ",")
            .split(',')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect();
        if parts.len() < 2 {
            return None;
        }
        let base = parts[0].trim_end_matches(|c: char| c.is_ascii_digit()).trim().to_string();
        parts
            .iter()
            .map(|p| {
                let name = if p.chars().all(|c| c.is_ascii_digit()) {
                    format!("{base} {p}")
                } else {
                    p.clone()
                };
                combat.find(&name).map(|i| combat.fighters[i].name.clone())
            })
            .collect()
    }

    /// Цели урона заклинания героя по площади: противники в строю, бросившие спасбросок в этом
    /// или прошлом ходу мастера, и прошли ли они его (против КС заклинаний героя). Названная цель
    /// должна быть среди них; иначе — пусто (урон по одной цели).
    fn area_save_targets(&self, named: &str, hero_id: &str) -> Vec<(String, bool)> {
        let Some(combat) = self.combat.as_ref() else { return Vec::new() };
        let dc = self
            .party
            .iter()
            .find(|c| c.id == hero_id)
            .and_then(|c| {
                let sc = c.spellcasting.as_ref()?;
                sc.casters.iter().map(|k| c.caster_numbers(k).0).max()
            })
            .unwrap_or(i32::MAX);
        let out: Vec<(String, bool)> = combat
            .foe_saves
            .iter()
            .filter(|(_, _, t)| t + 1 >= self.master_turn)
            .filter_map(|(n, total, _)| {
                let i = combat.find(n)?;
                let f = &combat.fighters[i];
                (f.status == FighterStatus::Active)
                    .then(|| (f.name.clone(), *total >= i64::from(dc)))
            })
            .collect();
        if !named.trim().is_empty() && !out.iter().any(|(n, _)| fold(n) == fold(named)) {
            return Vec::new();
        }
        out
    }

    /// Цель героя: названная; для урона — противник, бросивший спасбросок в этом или прошлом
    /// ходу (урон заклинания со спасброском); последняя цель атаки героя; единственный
    /// противник в строю.
    fn hero_target(&self, hero: &str, named: &str, damage: bool) -> Option<String> {
        let combat = self.combat.as_ref()?;
        if !named.is_empty() {
            return combat.find(named).map(|i| combat.fighters[i].name.clone());
        }
        if damage {
            if let Some((name, turn)) = &combat.last_foe_save {
                if turn + 1 >= self.master_turn {
                    if let Some(i) = combat.find(name) {
                        return Some(combat.fighters[i].name.clone());
                    }
                }
            }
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

    /// Инициатива участников боя, у которых её нет, когда герой уже бросил свою (0.11.2: мастер
    /// назвал очередь «11, 3» без бросков). d20 + модификатор ЛОВ из бестиария (без статблока —
    /// 0); застигнутый врасплох — с помехой, скрытый — с преимуществом. Строки «имя — N».
    fn roll_missing_initiative(&mut self) -> Vec<String> {
        let Some(combat) = self.combat.as_ref() else { return Vec::new() };
        // Спутники отряда — тоже (0.11.2: Йост мог остаться без инициативы), модификатор — из листа.
        let player = self.player_id();
        let missing: Vec<(String, bool, bool, i32)> = combat
            .fighters
            .iter()
            .filter(|f| f.status == FighterStatus::Active && f.party_id != player)
            .filter(|f| self.initiative_of(&f.name).is_none())
            .map(|f| {
                let bonus = if f.party_id.is_empty() {
                    f.initiative_bonus
                } else {
                    self.party
                        .iter()
                        .find(|c| c.id == f.party_id)
                        .map_or(0, |c| c.initiative() - c.exhaustion_penalty())
                };
                (f.name.clone(), f.surprised, f.hidden, bonus)
            })
            .collect();
        let mut out = Vec::new();
        for (name, surprised, hidden, bonus) in missing {
            let mut d20 = || i64::from(crate::rng::DiceRng::roll_die(&mut self.rng, 20));
            let (a, b) = (d20(), d20());
            let die = match (surprised, hidden) {
                (true, false) => a.min(b),
                (false, true) => a.max(b),
                _ => a,
            };
            let value = die + i64::from(bonus);
            self.note_initiative(&name, value);
            if let Some(c) = self.combat.as_mut() {
                c.push_log(format!("{name} — инициатива: {value} (брошена движком)"));
            }
            out.push(format!("{name} — {value}"));
        }
        out
    }

    /// Лечение заклинанием героя по броску игрока (0.11.2): цель — названная в объявлении
    /// броска (член отряда или участник боя); без цели — только итог мастеру. Хиты отряда движок меняет сам;
    /// у участника боя не из отряда — уменьшает урон.
    fn apply_hero_heal(&mut self, named: &str, total: i64) -> (String, Option<(String, u32)>) {
        let amount = u32::try_from(total.max(0)).unwrap_or(0);
        if amount == 0 {
            return ("Лечение 0 — хиты не меняются".into(), None);
        }
        let key = fold(named);
        // Цель не названа — движок не гадает (0.11.2: «Лечение ран» на Йоста вылечило Брама).
        if key.is_empty() {
            return (
                format!(
                    "Лечение {amount} (итог по листу): цель не названа — запиши его сам: {{\"cmd\":\"hp\",\"character\":\"<id>\",\"heal\":{amount}}}; в следующий раз — expect_roll «лечение: … → цель»"
                ),
                None,
            );
        }
        // Член отряда — по любому слову имени с падежом (0.12.0, тест: «лечение: Зелье лечения →
        // Никис» у «Сэр Никис Стрэндж» не совпало с первым словом — зелье выпито, хиты прежние);
        // «себя», «себе», «герой» — сам герой.
        let own = ["себя", "себе", "сам", "сама", "герой", "героя", "герою"];
        let member = if own.contains(&key.as_str()) {
            self.party
                .iter()
                .find(|c| c.kind == crate::character::CharacterKind::Player)
                .map(|c| c.id.clone())
        } else {
            self.party
                .iter()
                .find(|c| c.id == named || crate::prepared::same_name(&c.name, &key))
                .map(|c| c.id.clone())
        };
        if let Some(id) = member {
            return match self.change_hp(&id, crate::master_ops::HpChange::Heal(amount)) {
                Ok(hp) => {
                    let name = self.character(&id).map(|c| c.name.clone()).unwrap_or_default();
                    (
                        format!(
                            "Лечение {amount} записано движком: {name} — хиты {}/{} (команду hp не присылай)",
                            hp.current, hp.max
                        ),
                        Some((id, amount)),
                    )
                }
                Err(e) => (e.to_string(), None),
            };
        }
        if let Some(combat) = self.combat.as_mut() {
            if let Some(i) = combat.find(named).filter(|i| combat.fighters[*i].party_id.is_empty())
            {
                let f = &mut combat.fighters[i];
                f.damage = f.damage.saturating_sub(amount);
                let line = format!("{}: лечение {amount} — урон {}", f.name, f.damage);
                combat.push_log(line.clone());
                return (format!("Лечение записано движком: {line}"), None);
            }
        }
        (format!("Лечение {amount}: «{named}» не из отряда — хиты NPC движок не ведёт"), None)
    }

    /// Урон члену отряда по броску пула записан движком (двухшаговый ход, 0.11.2).
    pub fn note_pool_damage(&mut self, id: &str, amount: u32) {
        let turn = self.master_turn;
        self.pool_damage.retain(|(t, ..)| *t == turn);
        self.pool_damage.push((turn, id.to_string(), amount));
    }

    /// Урон члену отряда с этим числом уже записан движком по броску пула — снимает отметку.
    pub fn take_pool_damage(&mut self, id: &str, amount: u32) -> bool {
        let turn = self.master_turn;
        match self.pool_damage.iter().position(|(t, i, n)| *t == turn && i == id && *n == amount) {
            Some(i) => {
                self.pool_damage.remove(i);
                true
            }
            None => false,
        }
    }

    /// Лечение члена отряда, уже записанное движком по броску игрока в этом ходу. `hp heal` не
    /// больше записанного — тот же бросок: Haiku после кости хитов 5 + 2 = 7 прислал ещё
    /// «heal 5» (число на кубе), и хиты выросли дважды (0.11.2).
    pub fn hero_heal_already_applied(&self, id: &str, amount: u32) -> bool {
        self.hero_roll_applied.as_ref().is_some_and(|d| {
            d.turn == self.master_turn
                && d.heal.as_ref().is_some_and(|(h, n)| h == id && amount <= *n)
        })
    }

    /// Постоянный урон атаки героя без куба («1+1 дробящий» у безоружного удара) по подписи
    /// броска «атака: Безоружный удар».
    fn hero_fixed_damage(&self, label: &str) -> Option<i64> {
        let name = fold(label.split_once(':').map_or(label, |(_, n)| n).trim());
        let hero = self.party.iter().find(|c| c.kind == CharacterKind::Player)?;
        let attack = hero
            .attacks_with_unarmed()
            .into_iter()
            .find(|a| !name.is_empty() && fold(&a.name).contains(&name))?;
        let line = hero.attack_line(&attack);
        let head = line.damage.split_whitespace().next()?;
        if head.contains(['d', 'D', 'к', 'д']) {
            return None;
        }
        let mut sum = 0i64;
        for part in head.replace('-', "+-").split('+').filter(|p| !p.is_empty()) {
            sum += part.parse::<i64>().ok()?;
        }
        Some(sum.max(1))
    }

    /// Противник бросил спасбросок в этом или двух прошлых ходах мастера: урон заклинания
    /// игрок бросает ходом-двумя позже спасброска, когда в ходе несколько бросков (0.11.2).
    pub fn foe_saved_lately(&self) -> bool {
        self.combat
            .as_ref()
            .and_then(|c| c.last_foe_save.as_ref())
            .is_some_and(|(_, turn)| *turn + 2 >= self.master_turn)
    }

    /// Попала ли атака по участнику боя: (попала, КД цели). `None` — КД цели неизвестен.
    /// Натуральная 20 — всегда попадание, 1 — всегда промах.
    pub fn attack_hits(
        &self,
        target: &str,
        total: i64,
        natural: Option<i32>,
    ) -> Option<(bool, i32)> {
        let combat = self.combat.as_ref()?;
        let ac = combat.find(target).and_then(|i| combat.fighters[i].ac)?;
        let hit = natural != Some(1) && (natural == Some(20) || total >= i64::from(ac));
        Some((hit, ac))
    }

    /// Атака по участнику боя в этом ходу мастера (0.11.2): урон по цели после промаха того же
    /// атакующего движок не списывает.
    pub fn note_attack_outcome(&mut self, actor: &str, target: &str, hit: bool, line: &str) {
        let turn = self.master_turn;
        let Some(name) =
            self.combat.as_ref().and_then(|c| c.find(target).map(|i| c.fighters[i].name.clone()))
        else {
            return;
        };
        // Хранятся этот и прошлый ход: урон героя приходит ходом позже его атаки.
        self.turn_attacks.retain(|a| a.turn + 1 >= turn);
        self.turn_attacks.push(AttackOutcome {
            turn,
            actor: fold(actor),
            target: name,
            hit,
            line: line.trim().to_string(),
        });
    }

    /// Атакующий попал по цели в этом ходу мастера.
    pub fn attack_hit_on(&self, target: &str, actor: &str) -> bool {
        let Some(combat) = self.combat.as_ref() else { return false };
        let Some(name) = combat.find(target).map(|i| combat.fighters[i].name.clone()) else {
            return false;
        };
        let actor = fold(actor);
        self.turn_attacks
            .iter()
            .any(|a| a.turn == self.master_turn && a.target == name && a.actor == actor && a.hit)
    }

    /// Серия атак героя одним броском («3d20: 19 + 11 + 6» — три луча Мистического заряда):
    /// попадание и крит — по каждому кубу, а не по сумме (0.11.3, Никис: сумма 63 ушла одной
    /// атакой, крит Окуляра на 19 потерялся).
    fn hero_attack_series(
        &mut self,
        hero_id: &str,
        hero: &str,
        targets: &[String],
        roll: &crate::session::PlayerRoll,
    ) -> Option<(String, String)> {
        let (threshold, source) = self.hero_crit_threshold(hero_id, &roll.label);
        let count = roll.each.len();
        let first = targets.first()?.clone();
        let many = targets.iter().any(|t| *t != first);
        let (mut hits, mut crits, mut armor) = (0, 0, 0);
        let mut parts = Vec::new();
        let mut seen = Vec::new();
        let mut crit_hits = Vec::new();
        for (i, (&die, total)) in roll.each.iter().zip(roll.totals()).enumerate() {
            let target = targets.get(i).unwrap_or(&first).as_str();
            let total = i64::from(total);
            let line = format!("{hero} — {} ({}-я): {total}", roll.label, i + 1);
            self.note_combat_roll(CombatRollKind::Attack, hero, target, total, &line);
            let (hit, ac) = self.attack_hits(target, total, Some(die))?;
            armor = ac;
            let crit = die == 20 || (hit && i64::from(die) >= threshold);
            hits += usize::from(hit);
            crits += usize::from(crit);
            let mark = match (hit, crit) {
                (true, true) if die == 20 => "попадание, натуральная 20 — крит".to_string(),
                (true, true) => format!(
                    "попадание, на кубе {die} — крит ({})",
                    source.clone().unwrap_or_default()
                ),
                (true, false) => "попадание".to_string(),
                _ if die == 1 => "промах, натуральная 1".to_string(),
                _ => "промах".to_string(),
            };
            let text = format!(
                "Атака {hero} по цели {target} ({}-я): {total} против КД {ac} — {mark}",
                i + 1
            );
            self.note_attack_outcome(hero, target, hit, &text);
            if many {
                parts.push(format!("{}-я → {target}: {total} против КД {ac} — {mark}", i + 1));
            } else {
                parts.push(format!("{}-я: {total} — {mark}", i + 1));
            }
            let outcome = if hit { "попадание" } else { "промах" };
            let mark = crit_mark(die, crit, source.as_deref());
            if many {
                seen.push(format!("{target} — {total} ({outcome}{mark})"));
            } else {
                seen.push(format!("{total} ({outcome}{mark})"));
            }
            if hit {
                crit_hits.push((crit, target.to_string()));
            }
        }
        self.hero_last_attack = Some((self.master_turn, crits > 0));
        self.hero_series = Some((self.master_turn, roll.label.clone(), crit_hits));
        let mut text = if many {
            format!("Атаки {hero} по разным целям, бросков {count}: {}", parts.join("; "))
        } else {
            format!(
                "Атаки {hero} по цели {first} (КД {armor}), бросков {count}: {}",
                parts.join("; ")
            )
        };
        if hits == 0 {
            text.push_str(" — все мимо: урон не бросается");
        } else {
            text.push_str(&format!(
                " — попаданий {hits} из {count}: урон — одним броском за все попавшие, кубы на \
каждое попадание{}; движок сам раскладывает кубы по попаданиям",
                if crits > 0 {
                    format!(", у крита ({crits}) — вдвое")
                } else {
                    String::new()
                }
            ));
        }
        if many && hits > 0 {
            text.push_str("; урон каждого попадания движок спишет его цели");
        }
        let line = if many {
            format!("атака: {hero} → {}", seen.join(", "))
        } else {
            format!("атака: {hero} → {first} — {}", seen.join(", "))
        };
        Some((text, line))
    }

    /// Порог крита для атаки героя: заклинание (атака листа с заклинателем или заклинание
    /// каталога) или оружие и безоружный удар.
    fn hero_crit_threshold(&self, hero_id: &str, label: &str) -> (i64, Option<String>) {
        let Ok(c) = self.character(hero_id) else { return (20, None) };
        let name = label.split_once(':').map_or(label, |(_, rest)| rest);
        let name = fold(name.split('→').next().unwrap_or(name).trim());
        if name.is_empty() {
            return c.crit_threshold(false);
        }
        // Атака листа решает сама: с заклинателем (`caster_id`) — заклинание («Мистический
        // заряд» Никиса), без — оружие. Нет такой атаки — по книге заклинаний.
        let named = |n: &str| {
            let n = fold(n);
            !n.is_empty() && name.starts_with(&n)
        };
        let spell = match c.profile.attacks.iter().find(|a| named(&a.name)) {
            Some(a) => a.caster_id.is_some(),
            None => crate::spells::all_spells().iter().any(|s| named(s.name)),
        };
        c.crit_threshold(spell)
    }

    /// Попадание героя вплотную по парализованному или лежащему без сознания — крит (0.13.0).
    /// Ближняя ли атака — по дальности атаки листа.
    fn hero_auto_crit(&self, hero_id: &str, label: &str, target: &str) -> bool {
        let conds = self.fighter_conditions(target);
        let (paralyzed, out) = (
            crate::conditions::has(&conds, "парализован"),
            crate::conditions::has(&conds, "без сознания"),
        );
        if !paralyzed && !out {
            return false;
        }
        let Ok(c) = self.character(hero_id) else { return false };
        let name = label.split_once(':').map_or(label, |(_, rest)| rest);
        let name = fold(name.split('→').next().unwrap_or(name).trim());
        let Some(a) = c.profile.attacks.iter().find(|a| {
            let n = fold(&a.name);
            !n.is_empty() && name.starts_with(&n)
        }) else {
            return false;
        };
        crate::conditions::melee_by_range("", &a.range) == Some(true)
    }

    /// Атак за действие у героя для оружейной атаки `label` (Дополнительная атака); заклинание
    /// или неизвестная атака — 1.
    fn hero_weapon_attacks(&self, hero_id: &str, label: &str) -> usize {
        let Ok(c) = self.character(hero_id) else { return 1 };
        let name = label.split_once(':').map_or(label, |(_, rest)| rest);
        let name = fold(name.split('→').next().unwrap_or(name).trim());
        let named = |n: &str| {
            let n = fold(n);
            !n.is_empty() && name.starts_with(&n)
        };
        let Some(a) = c.profile.attacks.iter().find(|a| named(&a.name)) else { return 1 };
        if a.caster_id.is_some() {
            return 1;
        }
        crate::prepared::companion_attacks_per_turn(c, std::slice::from_ref(&a.notes))
    }

    /// Последняя атака героя (этот или прошлый ход мастера) была не критом: удвоенные кубы урона
    /// мастер просит зря.
    pub fn hero_attack_not_crit(&self) -> bool {
        self.hero_last_attack.is_some_and(|(turn, crit)| !crit && turn + 1 >= self.master_turn)
    }

    /// Цель последней атаки `actor` в этом ходу мастера: урон без цели («урон: Вор») — по ней
    /// (0.11.2, Haiku: «[[1d6+1 | урон: Второй грузчик]]» после попадания по Браму).
    pub fn last_attack_target(&self, actor: &str) -> Option<String> {
        let actor = fold(actor);
        self.turn_attacks
            .iter()
            .rev()
            .find(|a| a.turn == self.master_turn && a.actor == actor)
            .map(|a| a.target.clone())
    }

    /// Атаки по цели в этом ходу мастера (атакующего `actor`, пустой — любого) все
    /// промахнулись — строка последнего промаха; попала хоть одна или атак не было — `None`.
    pub fn all_attacks_missed(&self, target: &str, actor: &str) -> Option<String> {
        self.attacks_missed_since(target, actor, self.master_turn)
    }

    fn attacks_missed_since(&self, target: &str, actor: &str, since: u64) -> Option<String> {
        let combat = self.combat.as_ref()?;
        let name = combat.find(target).map(|i| combat.fighters[i].name.clone())?;
        let actor = fold(actor);
        let on: Vec<&AttackOutcome> = self
            .turn_attacks
            .iter()
            .filter(|a| a.turn >= since && a.target == name)
            .filter(|a| actor.is_empty() || a.actor == actor)
            .collect();
        if on.is_empty() || on.iter().any(|a| a.hit) {
            return None;
        }
        on.last().map(|a| a.line.clone())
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
        // Спутник «в доме», а бой — в части дома («…, подвал»): он рядом (0.12.0, тест: Брокк
        // сторожил пленных в подвале, его место — дом, и в бой он не попал). Только место здания
        // (с запятой: «Город, дом»), не город, и не спутник с поручением.
        let inside = |c: &crate::character::Character| {
            let place = c.location.trim();
            place.contains(',')
                && self.scene.location.trim().starts_with(&format!("{place},"))
                && !self.tasks.iter().any(|t| t.character == c.id)
        };
        self.party
            .iter()
            .filter(|c| {
                c.kind == CharacterKind::Player
                    || self.same_place(&c.location, &self.scene.location)
                    || inside(c)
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

    /// Спутник пришёл туда, где идёт бой, — вступает в него; инициативу бросает движок, если
    /// очередь уже есть (0.12.0, тест на Sonnet: мастер привёл отряд в проулок командами move
    /// уже после `combat start`, и спутники остались вне боя).
    pub(crate) fn join_combat_if_here(&mut self, id: &str) -> Option<String> {
        let combat = self.combat.as_ref()?;
        let c = self.party.iter().find(|c| c.id == id)?;
        if c.kind != CharacterKind::Companion
            || combat.fighters.iter().any(|f| f.party_id == c.id)
            || !self.same_place(&c.location, &self.scene.location)
        {
            return None;
        }
        let fighter = Fighter {
            name: c.name.clone(),
            side: Side::Party,
            source: "лист".into(),
            ac: Some(c.armor_class),
            hp_max: Some(c.hit_points.max),
            party_id: c.id.clone(),
            ..Fighter::default()
        };
        let name = fighter.name.clone();
        let combat = self.combat.as_mut()?;
        combat.fighters.push(fighter);
        let line = format!("В бой вступает: {name}");
        combat.push_log(line.clone());
        let hero_rolled = self
            .party
            .iter()
            .find(|c| c.kind == CharacterKind::Player)
            .is_some_and(|c| self.initiative_of(&c.name).is_some());
        let rolled = if hero_rolled { self.roll_missing_initiative() } else { Vec::new() };
        Some(if rolled.is_empty() {
            line
        } else {
            format!("{line}; инициатива (движок, d20): {}", rolled.join(", "))
        })
    }

    /// Член отряда вступает в бой по слову мастера (`combat add` с его именем): он здесь, его
    /// хиты и атаки — из листа (0.12.0, тест на Sonnet: мастер ввёл Гюнтера и Брокка как бойцов
    /// без статблока — отказ, а со своими числами они бились бы мимо листа).
    pub fn bring_into_combat(&mut self, id: &str) -> Result<String, EngineError> {
        if self.combat.is_none() {
            return Err(no_combat());
        }
        let c = self.character(id)?;
        let name = c.name.clone();
        if self.combat.as_ref().is_some_and(|b| b.fighters.iter().any(|f| f.party_id == id)) {
            return Ok(format!("{name} уже в бою"));
        }
        let here = self.scene.location.clone();
        self.character_mut(id)?.location = here;
        self.join_combat_if_here(id)
            .ok_or_else(|| EngineError::Combat(format!("{name} не может вступить в бой")))
    }

    fn new_combat(&self, draft: bool) -> Combat {
        Combat {
            day: self.scene.day,
            time: self.scene.time.clone(),
            location: self.scene.location.clone(),
            fighters: self.party_fighters(),
            draft,
            opened_turn: self.master_turn,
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
            initiative_bonus: f.initiative_bonus,
            plan: f.plan,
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
        // Вступил посреди боя, когда герой уже в очереди, — инициативу бросает движок (0.11.2:
        // мастер написал «о его инициативе позаботится движок», а бросать было некому).
        let hero_rolled = self
            .party
            .iter()
            .find(|c| c.kind == CharacterKind::Player)
            .is_some_and(|c| self.initiative_of(&c.name).is_some());
        let result = match result {
            Ok(line) if hero_rolled => {
                let rolled = self.roll_missing_initiative();
                if rolled.is_empty() {
                    Ok(line)
                } else {
                    Ok(format!("{line}; инициатива (движок, d20): {}", rolled.join(", ")))
                }
            }
            other => other,
        };
        self.logged(result, Clone::clone, || "участники боя".into())
    }

    /// Состояние участника: «без сознания», «мёртв», «сбежал», «сдался», «в бою».
    /// Число голов бойца, бьющего по головам (гидра, пак 0.12.0): столько атак за ход.
    pub fn set_heads(&mut self, name: &str, heads: u8) -> Result<String, EngineError> {
        let result = (|| {
            let combat = self.combat.as_mut().ok_or_else(no_combat)?;
            let i = combat.find(name).ok_or_else(|| {
                EngineError::Combat(format!("в бою нет участника «{}»", name.trim()))
            })?;
            let f = &mut combat.fighters[i];
            if f.plan.heads == 0 {
                return Err(EngineError::Combat(format!(
                    "у «{}» атаки не по головам — heads не нужен",
                    f.name
                )));
            }
            f.plan.heads = heads.max(1);
            Ok(format!("{}: голов {}", f.name, f.plan.heads))
        })();
        self.logged(result, |line| line.clone(), || "головы бойца".into())
    }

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
            let party_id = combat.fighters[i].party_id.clone();
            let mut line = format!("{} — {}", combat.fighters[i].name, status.label());
            combat.push_log(line.clone());
            // Член отряда «мёртв» по слову мастера — и в листе (0.11.3).
            if status == FighterStatus::Dead && !party_id.is_empty() {
                if let Ok(c) = self.character_mut(&party_id) {
                    crate::master_ops::mark_dead(&mut c.profile);
                }
            }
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
        // Название места, а не id карточки («Бой (loc.third_pier) с: …», 0.12.0, тест на Sonnet).
        let place = self.card_title(&combat.location);
        let xp: u32 = combat.fighters.iter().filter(|f| f.side == Side::Foe).map(|f| f.xp).sum();
        // Сдавшиеся и оглушённые противники — пленники для мастера (0.11.2, Haiku забыл, кто
        // где лежит и куда их увели).
        let captives: Vec<(String, &str)> = combat
            .fighters
            .iter()
            .filter(|f| f.side == Side::Foe)
            .filter_map(|f| match f.status {
                FighterStatus::Surrendered => Some((f.name.clone(), "сдался")),
                FighterStatus::Down => Some((f.name.clone(), "без сознания, жив")),
                _ => None,
            })
            .collect();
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
        // Бой кончился: «Благословение» и «Порча» (концентрация до минуты) спадают, лежавшие
        // встают (0.13.0).
        for c in &mut self.party {
            c.profile.conditions.retain(|x| {
                let x = fold(x);
                !x.starts_with("благослов") && !x.starts_with("порча") && !x.starts_with("лежит")
            });
        }
        if self.scene.mood == Mood::Battle {
            self.scene.mood = Mood::Calm;
        }
        self.battle_unrewarded = true;
        self.battle_unrewarded_turns = 0;
        self.combat_xp_hint = xp;
        self.combat_xp_label = format!("Бой ({place}) с: {foes}");
        for (name, how) in captives {
            let draft = crate::knowledge::CardDraft {
                layer: Some("master".into()),
                section: Some("prisoners".into()),
                title: Some(name),
                summary: Some(format!("взят после боя ({place}, День {today}): {how}")),
                facts: Some(vec![crate::knowledge::CardFact {
                    label: "Где".into(),
                    value: place.clone(),
                }]),
                status: Some("prisoner".into()),
                ..Default::default()
            };
            let _ = self.create_card(draft, false);
        }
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
        let turn = self.master_turn;
        let hero_acts = self.party.iter().any(|c| {
            c.kind == crate::character::CharacterKind::Player && fold(&c.name) == fold(actor)
        });
        if !hero_acts && !actor.trim().is_empty() {
            self.turn_others_acted = true;
        }
        let combat = self.combat.as_mut()?;
        // Спасбросок противника — цель урона заклинания героя; атака героя — новая цель.
        if kind == CombatRollKind::Save {
            if let Some(i) = combat.find(actor) {
                if combat.fighters[i].side == Side::Foe {
                    let name = combat.fighters[i].name.clone();
                    combat.last_foe_save = Some((name.clone(), turn));
                    combat.foe_saves.retain(|(n, _, t)| *n != name && t + 1 >= turn);
                    combat.foe_saves.push((name, total, turn));
                }
            }
        }
        if kind == CombatRollKind::Attack && hero_acts {
            combat.last_foe_save = None;
            combat.foe_saves.clear();
        }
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
                // Атаки за ход полями (пак 0.12.0, H3: тролль бил раз вместо трёх).
                if let Some(plan) = f.plan.line() {
                    line.push_str(&format!("; {plan}"));
                }
            } else if let Some(p) = self.party.iter().find(|p| p.id == f.party_id) {
                line.push_str(&format!(", хиты {}/{}", p.hit_points.current, p.hit_points.max));
                if p.is_dead() {
                    line.push_str(" — мёртв");
                } else if p.hit_points.current == 0 && p.is_stable() {
                    line.push_str(" — на 0 хитов, стабилен: без сознания, спасбросков нет");
                } else if p.hit_points.current == 0 {
                    let who = if p.kind == CharacterKind::Player {
                        "expect_roll «спасбросок от смерти» в начале его хода"
                    } else {
                        "их бросает движок в начале твоего хода — не бросай и не объявляй"
                    };
                    line.push_str(&format!(
                        " — на 0 хитов, спасброски от смерти: {} ({who}); атаки по нему движок \
бросает с преимуществом, попадание — провал спасброска, крит — два",
                        crate::master_ops::death_line(&p.profile)
                    ));
                }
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
            // Состояния (0.13.0): помеху и преимущество от них движок учитывает сам.
            let conditions: Vec<String> = self
                .fighter_conditions(&f.name)
                .into_iter()
                .filter(|c| !matches!(c.as_str(), "Без сознания" | "Стабилен" | "Мёртв"))
                .collect();
            if !conditions.is_empty() {
                line.push_str(&format!(" — состояния: {}", conditions.join(", ")));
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

/// Пометка крита для строки чата: «, крит на 19: Великий Окуляр», «, натуральная 20 — крит»;
/// у промаха на единице — «, натуральная 1».
fn crit_mark(die: i32, crit: bool, source: Option<&str>) -> String {
    match (crit, die, source) {
        (false, 1, _) => ", натуральная 1".into(),
        (false, ..) => String::new(),
        (true, 20, _) => ", натуральная 20 — крит".into(),
        (true, n, Some(src)) if !src.is_empty() => format!(", крит на {n}: {src}"),
        (true, n, _) => format!(", крит на {n}"),
    }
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
    fn engine_initiative_adds_the_dex_modifier() {
        let mut s = session();
        let hero = hero_name(&s);
        let quick = NewFighter { initiative_bonus: 30, ..foe("Ловкач", 9) };
        s.start_combat(vec![quick], false, &[]).unwrap();
        hero_roll(&mut s, "Инициатива", true, 10, 0);
        s.apply_hero_roll();
        assert!(s.initiative_of(&hero).is_some());
        let rolled = s.initiative_of("Ловкач").expect("движок бросил инициативу");
        assert!(rolled >= 31, "d20 + 30, а не голая d20: {rolled}");
    }

    #[test]
    fn surrendered_and_downed_foes_become_prisoners() {
        let mut s = session();
        s.start_combat(vec![foe("Вор", 9), foe("Громила", 20), foe("Лучник", 8)], false, &[])
            .unwrap();
        s.set_fighter("Вор", FighterStatus::Surrendered).unwrap();
        s.set_fighter("Громила", FighterStatus::Down).unwrap();
        s.set_fighter("Лучник", FighterStatus::Fled).unwrap();
        s.end_combat("победа", None).unwrap();
        let names: Vec<&str> = s.prisoners().iter().map(|c| c.title.as_str()).collect();
        assert_eq!(names, vec!["Вор", "Громила"]);
        assert!(s.prisoners()[0].summary.contains("сдался"), "{}", s.prisoners()[0].summary);
        // Пленника увели: сводка называет место сцены — «Где» следует за ней.
        let id = s.prisoners()[0].id.clone();
        s.scene.location = "Караульная Третьего пирса".into();
        let draft = crate::knowledge::CardDraft {
            summary: Some("сдался; передан сержанту в караульной Третьего пирса".into()),
            ..Default::default()
        };
        s.update_card(&id, draft).unwrap();
        let card = s.prisoners().into_iter().find(|c| c.id == id).unwrap();
        assert_eq!(card.facts[0].value, "Караульная Третьего пирса");
    }

    #[test]
    fn combat_closes_when_no_foe_is_standing() {
        let mut s = session();
        s.start_combat(vec![foe("Вор", 9), foe("Громила", 20)], false, &[]).unwrap();
        s.set_fighter("Вор", FighterStatus::Surrendered).unwrap();
        s.commit_master_turn(s.checkpoint(), Vec::new());
        assert!(s.in_combat(), "Громила ещё на ногах");
        s.set_fighter("Громила", FighterStatus::Fled).unwrap();
        s.commit_master_turn(s.checkpoint(), Vec::new());
        assert!(!s.in_combat());
        assert!(s.battle_unrewarded());
    }

    #[test]
    fn fighter_found_by_ordinal_word() {
        let mut s = session();
        s.start_combat(
            vec![foe("Головорез у поворота 1", 32), foe("Головорез у поворота 2", 32)],
            false,
            &[],
        )
        .unwrap();
        let c = s.combat().unwrap();
        let name = |q: &str| c.find(q).map(|i| c.fighters[i].name.clone());
        assert_eq!(name("Первый головорез").as_deref(), Some("Головорез у поворота 1"));
        assert_eq!(name("второго головореза").as_deref(), Some("Головорез у поворота 2"));
        assert_eq!(name("третий головорез"), None);
    }

    #[test]
    fn forgotten_battle_xp_is_noted_by_the_engine() {
        let mut s = session();
        let bandit = NewFighter { xp: 50, ..foe("Бандит", 11) };
        s.start_combat(vec![bandit], false, &[]).unwrap();
        s.end_combat("победа", None).unwrap();
        // Фамильяр опыта не получает — делится на остальных.
        let party =
            u32::try_from(s.party().iter().filter(|c| c.kind != CharacterKind::Familiar).count())
                .unwrap();
        assert!(party < u32::try_from(s.party().len()).unwrap(), "в отряде Никиса есть фамильяр");
        assert_eq!(s.xp_sharers(), party);
        for turn in 1..=3 {
            assert!(s.xp_log.is_empty(), "ход {turn}: рано");
            let before = s.checkpoint();
            s.commit_master_turn(before, Vec::new());
        }
        let note = s.xp_log.last().expect("пометку записал движок");
        assert_eq!(note.xp, 50 / party);
        assert!(note.text.contains("Бандит"), "{}", note.text);
        assert!(!s.battle_unrewarded());
    }

    #[test]
    fn battle_noted_in_the_closing_turn_is_not_noted_again() {
        let mut s = session();
        s.start_combat(vec![NewFighter { xp: 50, ..foe("Бандит", 11) }], false, &[]).unwrap();
        s.commit_master_turn(s.checkpoint(), Vec::new());
        s.end_combat("победа", None).unwrap();
        s.note_xp("Бой с бандитом у моста", 50).unwrap();
        for _ in 0..4 {
            s.commit_master_turn(s.checkpoint(), Vec::new());
        }
        assert_eq!(s.xp_log.len(), 1, "{:?}", s.xp_log);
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
    fn combat_party_is_where_the_hero_went() {
        let mut s = session();
        let home = "Вейденбург, ул. Зелёных Ив, 7";
        let garden = "Вейденбург, сад за домом, ул. Зелёных Ив, 7";
        s.scene.location = home.into();
        let ids: Vec<String> = s.party.iter().map(|c| c.id.clone()).collect();
        for id in &ids {
            s.move_character(id, home).unwrap();
        }
        let hero = s.player_id();
        for id in ids.iter().filter(|id| !id.contains("brokk")) {
            s.move_character(id, garden).unwrap();
        }
        assert_eq!(s.scene().location, s.place_name(garden));
        // Бой в подвале дома: Брокк «в доме» — рядом.
        let cellar = format!("{home}, подвал");
        let mut c2 = s.clone();
        c2.move_character(&hero, &cellar).unwrap();
        c2.start_combat(vec![foe("Улбег 1", 13)], false, &[]).unwrap();
        assert!(
            c2.combat().unwrap().fighters.iter().any(|f| f.name.starts_with("Брокк")),
            "Брокк в доме — в бою в подвале"
        );
        s.start_combat(vec![foe("Улбег 1", 13)], false, &[]).unwrap();
        let names: Vec<String> =
            s.combat().unwrap().fighters.iter().map(|f| f.name.clone()).collect();
        assert!(!names.iter().any(|n| n.starts_with("Брокк")), "{names:?}");
        assert!(names.iter().any(|n| n.starts_with("Корвус")), "{names:?}");
        assert!(names.contains(&s.character(&hero).unwrap().name), "{names:?}");
    }

    #[test]
    fn companion_arriving_mid_fight_joins_it() {
        let mut s = session();
        let ids: Vec<String> = s
            .party
            .iter()
            .filter(|c| c.kind == CharacterKind::Companion)
            .map(|c| c.id.clone())
            .collect();
        for id in &ids {
            s.move_character(id, "Нойштадт").unwrap();
        }
        s.start_combat(vec![foe("Тролль", 15)], false, &[]).unwrap();
        assert!(s.combat().unwrap().fighters.iter().all(|f| f.party_id != ids[0]));
        let here = s.scene().location.clone();
        s.move_character(&ids[0], &here).unwrap();
        assert!(s.combat().unwrap().fighters.iter().any(|f| f.party_id == ids[0]));
        // Второй раз — не дублируется.
        s.move_character(&ids[0], &here).unwrap();
        let n = s.combat().unwrap().fighters.iter().filter(|f| f.party_id == ids[0]).count();
        assert_eq!(n, 1);
        // По слову мастера — из другого места, с листом.
        assert!(s.bring_into_combat(&ids[1]).unwrap().contains("В бой вступает"));
        assert!(s.combat().unwrap().fighters.iter().any(|f| f.party_id == ids[1]));
        assert!(s.bring_into_combat(&ids[1]).unwrap().contains("уже в бою"));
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
        assert!(hit.contains("на кубе 8 — не крит"), "{hit}");
        assert!(s.hero_attack_not_crit());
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
    fn champion_and_ocular_crit_below_twenty() {
        let mut s = session();
        let id = s.party().iter().find(|c| c.kind == CharacterKind::Player).unwrap().id.clone();
        s.start_combat(vec![foe("Арбалетчик", 32)], false, &[]).unwrap();
        // Без умений 19 — не крит.
        hero_roll(&mut s, "атака: Кинжал", true, 19, 5);
        assert!(s.apply_hero_roll().unwrap().contains("на кубе 19 — не крит"));
        let feature = |name: &str| crate::profile::Feature {
            name: name.into(),
            source: "Воин 3".into(),
            text: String::new(),
            resource_id: None,
        };
        s.character_mut(&id).unwrap().profile.features.push(feature("Улучшенный критический удар"));
        s.commit_master_turn(s.checkpoint(), Vec::new());
        hero_roll(&mut s, "атака: Кинжал", true, 19, 5);
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("на кубе 19 — крит (Улучшенный критический удар)"), "{note}");
        assert!(!s.hero_attack_not_crit());
        // 18 — ещё не крит; с «Превосходным» — крит. Промах на 18 — не крит.
        s.commit_master_turn(s.checkpoint(), Vec::new());
        hero_roll(&mut s, "атака: Кинжал", true, 18, 5);
        assert!(s.apply_hero_roll().unwrap().contains("на кубе 18 — не крит"));
        s.character_mut(&id)
            .unwrap()
            .profile
            .features
            .push(feature("Превосходный критический удар"));
        s.commit_master_turn(s.checkpoint(), Vec::new());
        hero_roll(&mut s, "атака: Кинжал", true, 18, 5);
        assert!(s.apply_hero_roll().unwrap().contains("крит (Превосходный критический удар)"));
        s.commit_master_turn(s.checkpoint(), Vec::new());
        hero_roll(&mut s, "атака: Кинжал", true, 18, -20);
        assert!(s.apply_hero_roll().unwrap().contains("промах"));
        assert!(s.hero_attack_not_crit());
        // Великий Окуляр: заклинание на 19 — крит, оружие — по Чемпиону, не по Окуляру.
        let c = s.character_mut(&id).unwrap();
        c.profile.features.clear();
        c.profile.notes.push("Крит заклинаниями 19–20 (Великий Окуляр).".into());
        s.commit_master_turn(s.checkpoint(), Vec::new());
        hero_roll(&mut s, "атака: Огненный снаряд → Арбалетчик", true, 19, 5);
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("крит (Великий Окуляр)"), "{note}");
        s.commit_master_turn(s.checkpoint(), Vec::new());
        hero_roll(&mut s, "атака: Кинжал", true, 19, 5);
        assert!(s.apply_hero_roll().unwrap().contains("на кубе 19 — не крит"));
        // Заклинание из атак листа (с заклинателем) — тоже по Окуляру, с уточнением луча.
        let mut blast = s.character(&id).unwrap().profile.attacks[0].clone();
        blast.name = "Мистический заряд".into();
        blast.caster_id = Some("warlock".into());
        s.character_mut(&id).unwrap().profile.attacks.push(blast);
        s.commit_master_turn(s.checkpoint(), Vec::new());
        hero_roll(&mut s, "атака: Мистический заряд (луч 2) → Арбалетчик", true, 19, 5);
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("крит (Великий Окуляр)"), "{note}");
        // Три луча одним броском: каждый по своему кубу (КД 10, +5).
        s.commit_master_turn(s.checkpoint(), Vec::new());
        let roll = crate::session::PlayerRoll {
            label: "атака: Мистический заряд".into(),
            dice: vec![19, 11, 2],
            each: vec![19, 11, 2],
            modifier: 5,
            d20: true,
            ..Default::default()
        };
        s.set_turn_ask(crate::session::TurnAsk { roll: Some(roll), ..Default::default() });
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("1-я: 24 — попадание, на кубе 19 — крит (Великий Окуляр)"), "{note}");
        assert!(note.contains("2-я: 16 — попадание;"), "{note}");
        assert!(note.contains("3-я: 7 — промах"), "{note}");
        assert!(note.contains("попаданий 2 из 3"), "{note}");
        assert!(!s.hero_attack_not_crit());
        assert_eq!(
            s.hero_roll_shown().unwrap(),
            format!(
                "атака: {} → Арбалетчик — 24 (попадание, крит на 19: Великий Окуляр), 16 (попадание), 7 (промах)",
                hero_name(&s)
            )
        );
        // Урон за попадания серии — одним броском: крит-лучу два куба, второму — один.
        assert_eq!(
            s.hero_series_hits("урон: Мистический заряд → Арбалетчик"),
            Some(vec![true, false])
        );
        assert_eq!(s.hero_series_hits("урон: Кинжал"), None);
        s.commit_master_turn(s.checkpoint(), Vec::new());
        let roll = crate::session::PlayerRoll {
            label: "урон: Мистический заряд".into(),
            dice: vec![8, 6, 5],
            each: vec![14, 5],
            modifier: 2,
            ..Default::default()
        };
        s.mark_turn_start();
        s.set_turn_ask(crate::session::TurnAsk { roll: Some(roll.clone()), ..Default::default() });
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("Урон"), "{note}");
        assert_eq!(
            s.hero_roll_shown().unwrap(),
            format!("урон: {} → Арбалетчик — 23", hero_name(&s))
        );
        assert_eq!(s.hero_series_hits("урон: Мистический заряд"), None);
        // Повтор хода (переспрос): серия снова на месте, урон — тот же.
        let before = s.take_turn_start();
        s.commit_master_turn(before, Vec::new());
        s.undo_master_turn().unwrap();
        assert_eq!(s.hero_series_hits("урон: Мистический заряд"), Some(vec![true, false]));
        s.set_turn_ask(crate::session::TurnAsk { roll: Some(roll), ..Default::default() });
        s.apply_hero_roll().unwrap();
        assert_eq!(
            s.hero_roll_shown().unwrap(),
            format!("урон: {} → Арбалетчик — 23", hero_name(&s))
        );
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
    fn area_spell_damage_goes_to_everyone_who_saved() {
        let mut s = session();
        s.start_combat(vec![foe("Бандит", 50), foe("Вор", 50)], false, &[]).unwrap();
        // КС заклинаний Никиса — 17: бандит провалил, вор прошёл.
        s.note_combat_roll(CombatRollKind::Save, "Бандит", "", 7, "спасбросок ЛОВ: Бандит — 7");
        s.note_combat_roll(CombatRollKind::Save, "Вор", "", 19, "спасбросок ЛОВ: Вор — 19");
        hero_roll(&mut s, "урон: Огненный шар (5 круг) → Бандит", false, 21, 0);
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("по площади"), "{note}");
        let hp = |s: &Session, n: &str| {
            let c = s.combat().unwrap();
            c.fighters[c.find(n).unwrap()].hp_left()
        };
        assert_eq!(hp(&s, "Бандит"), Some(29));
        assert_eq!(hp(&s, "Вор"), Some(40));
        let shown = s.hero_roll_shown().unwrap();
        assert!(shown.contains("Бандит — 21") && shown.contains("Вор — 10"), "{shown}");
    }

    #[test]
    fn foes_without_initiative_get_it_with_the_hero() {
        let mut s = session();
        s.start_combat(vec![foe("Бандит", 10), foe("Вор", 10)], false, &[]).unwrap();
        hero_roll(&mut s, "Инициатива", true, 14, 3);
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("брошена движком"), "{note}");
        assert!(s.initiative_of("Бандит").is_some() && s.initiative_of("Вор").is_some());
        // Спутники в бою — тоже с инициативой (модификатор из листа).
        let fighters = s.combat().unwrap().fighters.len();
        assert_eq!(s.initiative_order().len(), fighters);
    }

    #[test]
    fn death_saves_and_hit_dice_are_counted() {
        let mut s = session();
        let id = s.party().iter().find(|c| c.kind == CharacterKind::Player).unwrap().id.clone();
        let max = s.character(&id).unwrap().hit_points.max;
        s.change_hp(&id, crate::master_ops::HpChange::Damage(max * 3)).unwrap();
        hero_roll(&mut s, "спасбросок от смерти", true, 12, 0);
        let first = s.apply_hero_roll();
        assert!(first.as_deref().unwrap_or("").contains("успех"), "{first:?}");
        s.commit_master_turn(s.checkpoint(), Vec::new());
        hero_roll(&mut s, "спасбросок от смерти", true, 1, 0);
        assert!(s.apply_hero_roll().unwrap().contains("два провала"));
        assert_eq!(s.character(&id).unwrap().profile.death_failures, 2);
        // Урон на 0 хитов — ещё провал: третий, герой мёртв (0.11.3), лечение не действует.
        s.change_hp(&id, crate::master_ops::HpChange::Damage(3)).unwrap();
        assert_eq!(s.character(&id).unwrap().profile.death_failures, 3);
        assert!(s.character(&id).unwrap().is_dead());
        assert!(s.party_view().members.iter().any(|m| m.id == id && m.dead));
        assert!(s.change_hp(&id, crate::master_ops::HpChange::Heal(4)).is_err());
        assert!(s.death_save(&id, 15).is_err());
        // Воскрешение — снятие «Мёртв» мастером; лечение сбрасывает счёт.
        s.character_mut(&id).unwrap().profile.conditions.clear();
        s.change_hp(&id, crate::master_ops::HpChange::Heal(4)).unwrap();
        assert_eq!(s.character(&id).unwrap().profile.death_failures, 0);
        // Кость хитов: тратится одна, хиты растут.
        let before = s.character(&id).unwrap().profile.hit_dice[0].current;
        s.commit_master_turn(s.checkpoint(), Vec::new());
        hero_roll(&mut s, "кость хитов", false, 5, 2);
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("кость хитов"), "{note}");
        assert_eq!(s.character(&id).unwrap().profile.hit_dice[0].current, before - 1);
        assert_eq!(s.character(&id).unwrap().hit_points.current, 11);
        // Две кости одним броском («2d8: 1 + 4», ТЕЛ +2) — тратятся обе, ТЕЛ к каждой (0.11.3).
        s.commit_master_turn(s.checkpoint(), Vec::new());
        let roll = crate::session::PlayerRoll {
            label: "кость хитов".into(),
            dice: vec![1, 4],
            each: vec![1, 4],
            modifier: 2,
            ..Default::default()
        };
        s.set_turn_ask(crate::session::TurnAsk { roll: Some(roll), ..Default::default() });
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("кости хитов (2)"), "{note}");
        assert_eq!(s.character(&id).unwrap().profile.hit_dice[0].current, before - 3);
        assert_eq!(s.character(&id).unwrap().hit_points.current, 20);
        // Без разбивки по костям («2d8: 3 + 3») — ТЕЛ всё равно к каждой: +6 +4.
        s.commit_master_turn(s.checkpoint(), Vec::new());
        let roll = crate::session::PlayerRoll {
            label: "кость хитов".into(),
            dice: vec![3, 3],
            modifier: 2,
            ..Default::default()
        };
        s.set_turn_ask(crate::session::TurnAsk { roll: Some(roll), ..Default::default() });
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("кости хитов (2)"), "{note}");
        assert_eq!(s.character(&id).unwrap().hit_points.current, 30);
        // Брошено больше, чем осталось, — отказ, кости и хиты не тронуты.
        s.character_mut(&id).unwrap().profile.hit_dice[0].current = 1;
        assert!(s.spend_hit_die(&id, 0, 2, 9).is_err());
        assert_eq!(s.character(&id).unwrap().profile.hit_dice[0].current, 1);
    }

    #[test]
    fn downed_member_out_of_combat_is_told_to_the_master() {
        let mut s = session();
        let mate =
            s.party().iter().find(|c| c.kind == CharacterKind::Companion).unwrap().id.clone();
        s.change_hp(&mate, crate::master_ops::HpChange::Damage(500)).unwrap();
        let line = s.downed_lines().join("\n");
        assert!(line.contains("на 0 хитов") && line.contains("не стабилизирован"), "{line}");
        assert!(line.contains("«Стабилен»") && !line.contains("каждый ход"), "{line}");
        // Герой вне боя бросает спасброски, пока его не стабилизируют.
        let hero = s.party().iter().find(|c| c.kind == CharacterKind::Player).unwrap().id.clone();
        s.change_hp(&hero, crate::master_ops::HpChange::Damage(500)).unwrap();
        let line = s.downed_lines().join("\n");
        assert!(line.contains("спасбросок от смерти каждый ход"), "{line}");
        s.start_combat(vec![foe("Тролль", 94)], false, &[]).unwrap();
        let line = s.downed_lines().join("\n");
        assert!(line.contains("на 0 хитов в бою") && line.contains("провалов 0 из 3"), "{line}");
        // Стабильный герой в бою лежит до лечения: спутникам по-прежнему велено поднимать.
        s.character_mut(&hero).unwrap().profile.conditions.push("Стабилен".into());
        let lines = s.downed_lines();
        let line = lines.iter().find(|l| l.starts_with("Сэр Никис")).unwrap();
        assert!(line.contains("стабилен") && line.contains("сам идёт поднимать"), "{line}");
        assert!(!line.contains("провалов"), "{line}");
    }

    #[test]
    fn dead_hero_keeps_the_revival_window_and_companions_are_told() {
        let mut s = session();
        let hero = s.party().iter().find(|c| c.kind == CharacterKind::Player).unwrap().id.clone();
        s.start_combat(vec![foe("Тролль", 94)], false, &[]).unwrap();
        s.change_hp(&hero, crate::master_ops::HpChange::Damage(500)).unwrap();
        let line = s.downed_lines().join("\n");
        assert!(line.contains("сам идёт поднимать"), "{line}");
        crate::master_ops::mark_dead(&mut s.character_mut(&hero).unwrap().profile);
        s.commit_master_turn(s.checkpoint(), Vec::new());
        assert!(s.revival_open(&hero));
        assert!(s.party_view().members.iter().any(|m| m.id == hero && m.dead && m.revivable));
        assert!(s.revival_lines().join("\n").contains("кампания окончена"));
        for _ in 0..12 {
            s.turn_others_acted = true;
            s.commit_master_turn(s.checkpoint(), Vec::new());
        }
        assert!(!s.revival_open(&hero));
        assert!(s.party_view().members.iter().any(|m| m.id == hero && m.dead && !m.revivable));
    }

    #[test]
    fn revivify_window_counts_rounds_since_death() {
        let mut s = session();
        let mate = s
            .party()
            .iter()
            .find(|c| c.kind == CharacterKind::Companion)
            .map(|c| c.id.clone())
            .unwrap();
        s.start_combat(vec![foe("Тролль", 94)], false, &[]).unwrap();
        crate::master_ops::mark_dead(&mut s.character_mut(&mate).unwrap().profile);
        s.commit_master_turn(s.checkpoint(), Vec::new());
        let name = s.character(&mate).unwrap().name.clone();
        let line = s.revival_lines().join("\n");
        assert!(line.contains(&name) && line.contains("около 0 раунд"), "{line}");
        // Ход, где действовал только герой, — не раунд; ход тролля — раунд.
        s.commit_master_turn(s.checkpoint(), Vec::new());
        assert!(s.revival_lines()[0].contains("около 0 раунд"));
        for _ in 0..4 {
            s.note_combat_roll(CombatRollKind::Attack, "Тролль", &name, 15, "Тролль бьёт");
            s.commit_master_turn(s.checkpoint(), Vec::new());
        }
        assert!(s.revival_lines()[0].contains("около 4 раунд"), "{:?}", s.revival_lines());
        assert!(s.revival_lines()[0].contains("ещё вернёт"));
        // Вне боя — каждый ход; одиннадцатый — поздно.
        s.end_combat("победа", None).unwrap();
        for _ in 0..7 {
            s.commit_master_turn(s.checkpoint(), Vec::new());
        }
        assert!(s.revival_lines()[0].contains("уже не поможет"), "{:?}", s.revival_lines());
        // Ожил — строки нет, отметка снята.
        s.character_mut(&mate).unwrap().profile.conditions.clear();
        s.commit_master_turn(s.checkpoint(), Vec::new());
        assert!(s.revival_lines().is_empty());
        assert_eq!(s.character(&mate).unwrap().profile.dead_rounds, None);
    }

    #[test]
    fn companion_at_zero_rolls_death_saves_and_dies_or_stabilises() {
        let mut s = session();
        let hero = s.party().iter().find(|c| c.kind == CharacterKind::Player).unwrap().id.clone();
        let mate = s
            .party()
            .iter()
            .find(|c| c.kind == CharacterKind::Companion)
            .map(|c| c.id.clone())
            .unwrap();
        let place = s.character(&hero).unwrap().location.clone();
        s.character_mut(&mate).unwrap().location = place;
        s.start_combat(vec![foe("Арбалетчик", 32)], false, &[]).unwrap();
        // Вне боя и без лежащих — ничего.
        assert!(s.companion_death_saves().is_empty());
        let max = s.character(&mate).unwrap().hit_points.max;
        s.change_hp(&mate, crate::master_ops::HpChange::Damage(max)).unwrap();
        let in_combat = |s: &Session| {
            s.combat().unwrap().fighters.iter().find(|f| f.party_id == mate).map(|f| f.status)
        };
        if in_combat(&s).is_some() {
            assert_eq!(in_combat(&s), Some(FighterStatus::Down));
        }
        // Бросает движок, пока не стабилен или не мёртв.
        let mut rolls = 0;
        while !s.character(&mate).unwrap().is_dead() && !s.character(&mate).unwrap().is_stable() {
            // Раунд прошёл (ход мастера, где действовал не только герой).
            s.death_save_due = true;
            let lines = s.companion_death_saves();
            // Вторая заявка героя в том же раунде — без нового спасброска.
            assert!(s.companion_death_saves().is_empty());
            if in_combat(&s).is_none() {
                assert!(lines.is_empty());
                return;
            }
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert!(lines[0].contains("бросил движок"), "{lines:?}");
            rolls += 1;
            assert!(rolls < 10);
            if s.character(&mate).unwrap().hit_points.current > 0 {
                return; // натуральная 20
            }
        }
        // Стабилен или мёртв — больше не бросает.
        s.death_save_due = true;
        assert!(s.companion_death_saves().is_empty());
        if s.character(&mate).unwrap().is_dead() {
            assert_eq!(in_combat(&s), Some(FighterStatus::Dead));
        }
    }

    #[test]
    fn crit_on_downed_hero_is_a_second_failure_and_master_word_kills() {
        let mut s = session();
        let id = s.party().iter().find(|c| c.kind == CharacterKind::Player).unwrap().id.clone();
        let max = s.character(&id).unwrap().hit_points.max;
        s.change_hp(&id, crate::master_ops::HpChange::Damage(max * 2)).unwrap();
        s.change_hp(&id, crate::master_ops::HpChange::Damage(5)).unwrap();
        assert!(s.death_failure(&id).unwrap().contains("второй провал"));
        assert_eq!(s.character(&id).unwrap().profile.death_failures, 2);
        // Слово мастера «мёртв» в бою — и в листе.
        s.start_combat(vec![foe("Арбалетчик", 32)], false, &[]).unwrap();
        let name = s.character(&id).unwrap().name.clone();
        s.set_fighter(&name, FighterStatus::Dead).unwrap();
        assert!(s.character(&id).unwrap().is_dead());
        // Состояние «Мёртв» и «Стабилен» — и командой condition (без «ё» тоже).
        let c = s.character_mut(&id).unwrap();
        c.profile.conditions = vec!["Без сознания".into()];
        c.set_condition("мертв", true).unwrap();
        assert_eq!(c.profile.conditions, vec!["Мёртв".to_string()]);
        assert!(c.set_condition("Стабилен", true).is_ok());
    }

    #[test]
    fn exhaustion_2024_lowers_death_saves_and_goes_with_long_rest() {
        let mut s = session();
        let id = s.party().iter().find(|c| c.kind == CharacterKind::Player).unwrap().id.clone();
        s.character_mut(&id).unwrap().set_condition("Истощение 2", true).unwrap();
        let max = s.character(&id).unwrap().hit_points.max;
        s.change_hp(&id, crate::master_ops::HpChange::Damage(max * 3)).unwrap();
        // 12 − 4 = 8: провал.
        let line = s.death_save(&id, 12).unwrap();
        assert!(line.contains("12 − 4 (истощение) = 8 — провал"), "{line}");
        // Длительный отдых: все кости хитов и −1 уровень истощения.
        s.character_mut(&id).unwrap().profile.hit_dice[0].current = 0;
        s.master_rest(crate::resource::RestKind::Long);
        let c = s.character(&id).unwrap();
        assert_eq!(c.profile.exhaustion, 1);
        assert_eq!(c.profile.hit_dice[0].current, c.profile.hit_dice[0].total);
        assert_eq!(c.exhaustion_penalty(), 2);
        assert!(c.exhaustion_text().unwrap().contains("−2 к тестам d20"));
    }

    #[test]
    fn healing_roll_heals_the_hero_not_the_foe() {
        let mut s = session();
        let id = s.party().iter().find(|c| c.kind == CharacterKind::Player).unwrap().id.clone();
        s.start_combat(vec![foe("Бандит", 11)], false, &[]).unwrap();
        hero_roll(&mut s, "атака: Безоружный удар", true, 19, 3);
        s.apply_hero_roll();
        let max = s.character(&id).unwrap().hit_points.max;
        s.change_hp(&id, crate::master_ops::HpChange::Damage(max * 3)).unwrap();
        s.change_hp(&id, crate::master_ops::HpChange::Heal(5)).unwrap();
        let before_foe =
            s.combat().unwrap().fighters[s.combat().unwrap().find("Бандит").unwrap()].damage;
        s.commit_master_turn(s.checkpoint(), Vec::new());
        hero_roll(&mut s, "лечение: Лечение ран (1 круг)", false, 10, 7);
        // Без цели движок не лечит никого.
        assert!(s.apply_hero_roll().unwrap().contains("цель не названа"));
        let hero = s.character(&id).unwrap().name.clone();
        s.set_expected_roll(Some(crate::session::ExpectedRoll {
            what: "лечение: Лечение ран".into(),
            target: hero,
            ..Default::default()
        }));
        s.commit_master_turn(s.checkpoint(), Vec::new());
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("Лечение 17"), "{note}");
        assert_eq!(s.character(&id).unwrap().hit_points.current, 22);
        let c = s.combat().unwrap();
        assert_eq!(c.fighters[c.find("Бандит").unwrap()].damage, before_foe);
        // Цель словом имени, не первым («→ Никис» у «Сэр Никис Стрэндж»), и «себя» — герой.
        for (target, hp) in [("Никис", 30), ("себя", 38)] {
            s.set_expected_roll(Some(crate::session::ExpectedRoll {
                what: "лечение: Зелье лечения".into(),
                target: target.into(),
                ..Default::default()
            }));
            s.commit_master_turn(s.checkpoint(), Vec::new());
            hero_roll(&mut s, "лечение: Зелье лечения", false, 6, 2);
            let note = s.apply_hero_roll().unwrap();
            assert!(note.contains("Лечение 8 записано"), "{target}: {note}");
            assert_eq!(s.character(&id).unwrap().hit_points.current, hp);
        }
    }

    #[test]
    fn unarmed_hit_deals_fixed_damage() {
        let mut s = session();
        s.start_combat(vec![foe("Бандит", 11)], false, &[]).unwrap();
        hero_roll(&mut s, "атака: Безоружный удар", true, 19, 3);
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("без куба"), "{note}");
        let c = s.combat().unwrap();
        assert!(c.fighters[c.find("Бандит").unwrap()].damage >= 1);
    }

    #[test]
    fn missed_hero_attack_blocks_its_damage() {
        let mut s = session();
        s.start_combat(vec![foe("Арбалетчик", 32)], false, &[]).unwrap();
        hero_roll(&mut s, "атака: Кинжал", true, 2, 5);
        let miss = s.apply_hero_roll().unwrap();
        assert!(miss.contains("промах"), "{miss}");
        s.commit_master_turn(s.checkpoint(), Vec::new());
        hero_roll(&mut s, "урон: Кинжал", false, 3, 3);
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("не записан"), "{note}");
        let c = s.combat().unwrap();
        assert_eq!(c.fighters[c.find("Арбалетчик").unwrap()].damage, 0);
    }

    #[test]
    fn hero_check_total_is_shown_to_the_player() {
        let mut s = session();
        let hero = hero_name(&s);
        hero_roll(&mut s, "Ловкость рук", true, 4, 7);
        s.apply_hero_roll();
        assert_eq!(s.hero_roll_shown().unwrap(), format!("Ловкость рук: {hero} — 11 (4 + 7)"));
        s.commit_master_turn(s.checkpoint(), Vec::new());
        hero_roll(&mut s, "спасбросок ЛОВ", true, 20, -1);
        s.apply_hero_roll();
        assert_eq!(
            s.hero_roll_shown().unwrap(),
            format!("Спасбросок ЛОВ: {hero} — 19 (20 − 1), натуральная 20")
        );
    }

    #[test]
    fn series_damage_label_with_circle_is_the_same_series() {
        let mut s = session();
        s.start_combat(vec![foe("Ветеран", 60)], false, &[]).unwrap();
        s.commit_master_turn(s.checkpoint(), Vec::new());
        let roll = crate::session::PlayerRoll {
            label: "атака: Палящий луч".into(),
            dice: vec![15, 14, 2],
            each: vec![15, 14, 2],
            modifier: 5,
            d20: true,
            ..Default::default()
        };
        s.set_turn_ask(crate::session::TurnAsk { roll: Some(roll), ..Default::default() });
        s.apply_hero_roll().unwrap();
        assert_eq!(s.hero_series_hits("урон: Палящий луч (5 круг)"), Some(vec![false, false]));
        // Переспрос между атакой и уроном — серия ещё жива.
        s.commit_master_turn(s.checkpoint(), Vec::new());
        s.commit_master_turn(s.checkpoint(), Vec::new());
        assert!(s.hero_series_hits("урон: Палящий луч").is_some());
    }

    #[test]
    fn beams_split_between_targets_land_on_each() {
        let mut s = session();
        let foes = (1..=3).map(|n| foe(&format!("Арбалетчик {n}"), 30)).collect();
        s.start_combat(foes, false, &[]).unwrap();
        s.commit_master_turn(s.checkpoint(), Vec::new());
        s.set_expected_roll(Some(crate::session::ExpectedRoll {
            what: "атака: Мистический заряд".into(),
            target: "Арбалетчик 1, 2, 3".into(),
            count: 3,
            ..Default::default()
        }));
        let roll = crate::session::PlayerRoll {
            label: "атака: Мистический заряд".into(),
            dice: vec![15, 14, 2],
            each: vec![15, 14, 2],
            modifier: 5,
            d20: true,
            ..Default::default()
        };
        s.set_turn_ask(crate::session::TurnAsk { roll: Some(roll), ..Default::default() });
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("2-я → Арбалетчик 2: 19"), "{note}");
        let hero = hero_name(&s);
        assert_eq!(
            s.hero_roll_shown().unwrap(),
            format!(
                "атака: {hero} → Арбалетчик 1 — 20 (попадание), Арбалетчик 2 — 19 (попадание), Арбалетчик 3 — 7 (промах)"
            )
        );
        s.commit_master_turn(s.checkpoint(), Vec::new());
        s.set_expected_roll(None);
        let roll = crate::session::PlayerRoll {
            label: "урон: Мистический заряд".into(),
            dice: vec![6, 4],
            each: vec![6, 4],
            modifier: 2,
            ..Default::default()
        };
        s.set_turn_ask(crate::session::TurnAsk { roll: Some(roll), ..Default::default() });
        s.apply_hero_roll().unwrap();
        assert_eq!(
            s.hero_roll_shown().unwrap(),
            format!("урон: {hero} → Арбалетчик 1 — 8, Арбалетчик 2 — 6")
        );
        let c = s.combat().unwrap();
        let dmg = |n: &str| c.fighters[c.find(n).unwrap()].damage;
        assert_eq!((dmg("Арбалетчик 1"), dmg("Арбалетчик 2"), dmg("Арбалетчик 3")), (8, 6, 0));
    }

    #[test]
    fn foe_misses_are_remembered_per_attacker() {
        let mut s = session();
        let hero = hero_name(&s);
        s.start_combat(vec![foe("Жилистый", 32), foe("Губа", 32)], false, &[]).unwrap();
        let ac = s.party().iter().find(|c| c.name == hero).unwrap().armor_class;
        let (hit, _) = s.attack_hits(&hero, i64::from(ac) - 1, Some(5)).unwrap();
        assert!(!hit);
        s.note_attack_outcome("Жилистый", &hero, false, "атака Жилистого — промах");
        assert!(s.all_attacks_missed(&hero, "").is_some());
        assert!(s.all_attacks_missed(&hero, "Губа").is_none());
        s.note_attack_outcome("Губа", &hero, true, "атака Губы — попадание");
        assert!(s.all_attacks_missed(&hero, "").is_none());
        // Натуральная 20 попадает всегда.
        assert!(s.attack_hits(&hero, 3, Some(20)).unwrap().0);
    }

    #[test]
    fn spell_damage_follows_the_foe_that_saved() {
        let mut s = session();
        let hero = hero_name(&s);
        s.start_combat(vec![foe("Жилистый", 32), foe("Губа", 32)], false, &[]).unwrap();
        // Духовное оружие по Жилистому, потом Губа бросил спасбросок от Священного пламени.
        s.note_combat_roll(CombatRollKind::Attack, &hero, "Жилистый", 17, "атака");
        s.note_combat_roll(CombatRollKind::Save, "Губа", "", 3, "Губа — спасбросок ЛОВ: 3");
        s.commit_master_turn(s.checkpoint(), Vec::new());
        hero_roll(&mut s, "урон: Священное пламя", false, 8, 0);
        let note = s.apply_hero_roll().unwrap();
        assert!(note.contains("Губа"), "{note}");
        let c = s.combat().unwrap();
        assert_eq!(c.fighters[c.find("Губа").unwrap()].damage, 8);
        assert_eq!(c.fighters[c.find("Жилистый").unwrap()].damage, 0);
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
