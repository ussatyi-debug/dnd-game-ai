//! Состояния в бросках (пак 0.13.0, решение владельца 10–11.12.2026): движок сам считает
//! помеху и преимущество от состояний 2024 года, автокрит вплотную по парализованному и
//! лежащему без сознания, d4 «Благословения» и «Порчи». Мастер ставит и снимает состояния
//! командой `condition` — у членов отряда и у противников в бою.

/// Что состояния дают броску d20.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RollEffects {
    /// Причины преимущества: «цель ослеплена».
    pub advantage: Vec<String>,
    /// Причины помехи: «атакующий лежит».
    pub disadvantage: Vec<String>,
    /// Попадание вплотную — крит (цель парализована или без сознания).
    pub auto_crit: bool,
    /// d4 к броску: +1 — «Благословение», −1 — «Порча» (оба — 0).
    pub bless: i32,
}

impl RollEffects {
    /// Итог: преимущество и помеха вместе гасят друг друга (правила 2024 года).
    pub fn mode(&self) -> Mode {
        match (self.advantage.is_empty(), self.disadvantage.is_empty()) {
            (false, true) => Mode::Advantage,
            (true, false) => Mode::Disadvantage,
            _ => Mode::Normal,
        }
    }

    /// «помеха: атакующий лежит; преимущество: цель ослеплена» — пусто, если нечего сказать.
    pub fn note(&self) -> String {
        let mut parts = Vec::new();
        if !self.advantage.is_empty() && !self.disadvantage.is_empty() {
            parts.push(format!(
                "преимущество ({}) и помеха ({}) гасят друг друга",
                self.advantage.join(", "),
                self.disadvantage.join(", ")
            ));
        } else if !self.advantage.is_empty() {
            parts.push(format!("преимущество: {}", self.advantage.join(", ")));
        } else if !self.disadvantage.is_empty() {
            parts.push(format!("помеха: {}", self.disadvantage.join(", ")));
        }
        if self.auto_crit {
            parts.push("вплотную попадание — крит".into());
        }
        match self.bless {
            1 => parts.push("+d4 «Благословения»".into()),
            -1 => parts.push("−d4 «Порчи»".into()),
            _ => {}
        }
        parts.join("; ")
    }

    /// Добавляет преимущество или помеху от режима, названного мастером.
    pub fn with_mode(mut self, mode: Mode, why: &str) -> Self {
        match mode {
            Mode::Advantage => self.advantage.push(why.into()),
            Mode::Disadvantage => self.disadvantage.push(why.into()),
            Mode::Normal => {}
        }
        self
    }
}

/// Режим броска d20.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Advantage,
    Disadvantage,
}

fn fold(text: &str) -> String {
    text.trim().to_lowercase().replace('ё', "е")
}

/// Есть ли состояние (по началу слова: «лежит» — «Лежит ничком»).
pub fn has(conditions: &[String], name: &str) -> bool {
    let key = fold(name);
    conditions.iter().any(|c| fold(c).starts_with(&key))
}

/// Недееспособен: не действует и не атакует (оглушён, парализован, без сознания, окаменел).
pub fn incapacitated(conditions: &[String]) -> bool {
    ["недееспособ", "ошеломлен", "оглушен", "парализован", "без сознания", "окаменел", "мертв"]
        .iter()
        .any(|w| has(conditions, w))
}

fn bless_sign(conditions: &[String]) -> i32 {
    i32::from(has(conditions, "благослов")) - i32::from(has(conditions, "порча"))
}

/// Атака: состояния атакующего и цели. `melee` — ближняя атака (`None` — не известно: лежащий
/// противник тогда не даёт ни преимущества, ни помехи, автокрита тоже нет).
pub fn attack(attacker: &[String], target: &[String], melee: Option<bool>) -> RollEffects {
    let mut e = RollEffects { bless: bless_sign(attacker), ..RollEffects::default() };
    let mut dis = |c: &[String], name: &str, why: &str| {
        if has(c, name) {
            e.disadvantage.push(why.into());
        }
    };
    dis(attacker, "ослеплен", "атакующий ослеплён");
    dis(attacker, "отравлен", "атакующий отравлен");
    dis(attacker, "испуган", "атакующий испуган");
    dis(attacker, "лежит", "атакующий лежит");
    dis(attacker, "опутан", "атакующий опутан");
    dis(target, "невидим", "цель невидима");
    if has(attacker, "невидим") {
        e.advantage.push("атакующий невидим".into());
    }
    for (name, why) in [
        ("ослеплен", "цель ослеплена"),
        ("опутан", "цель опутана"),
        ("парализован", "цель парализована"),
        ("ошеломлен", "цель ошеломлена"),
        ("оглушен", "цель оглушена"),
        ("без сознания", "цель без сознания"),
        ("окаменел", "цель окаменела"),
    ] {
        if has(target, name) {
            e.advantage.push(why.into());
        }
    }
    if has(target, "лежит") {
        match melee {
            Some(true) => e.advantage.push("цель лежит, удар вплотную".into()),
            Some(false) => e.disadvantage.push("цель лежит, атака издалека".into()),
            None => {}
        }
    }
    e.auto_crit =
        melee == Some(true) && (has(target, "парализован") || has(target, "без сознания"));
    e
}

/// Проверка характеристики или навыка.
pub fn check(conditions: &[String]) -> RollEffects {
    let mut e = RollEffects::default();
    if has(conditions, "отравлен") {
        e.disadvantage.push("отравлен".into());
    }
    if has(conditions, "испуган") {
        e.disadvantage.push("испуган".into());
    }
    e
}

/// Спасбросок: `ability` — «СИЛ», «ЛОВ»… Автопровал СИЛ и ЛОВ у недееспособных мастер
/// объявляет сам: героя в таком состоянии бросать не просят.
pub fn save(conditions: &[String], ability: &str) -> RollEffects {
    let mut e = RollEffects { bless: bless_sign(conditions), ..RollEffects::default() };
    if fold(ability).starts_with("лов") && has(conditions, "опутан") {
        e.disadvantage.push("опутан".into());
    }
    e
}

/// Ближняя ли атака по её дальности или виду: «ближняя», «досягаемость 5 фт», «5 фт» — да;
/// «дальняя», «дистанция 80/320 фт», «120 фт» — нет.
pub fn melee_by_range(kind: &str, range: &str) -> Option<bool> {
    let kind = fold(kind);
    if kind.contains("ближн") && !kind.contains("дальн") {
        return Some(true);
    }
    if kind.contains("дальн") && !kind.contains("ближн") {
        return Some(false);
    }
    let range = fold(range);
    if range.is_empty() {
        return None;
    }
    if range.contains("досягаем") || range.contains("касани") {
        return Some(true);
    }
    if range.contains('/') || range.contains("дистанц") {
        return Some(false);
    }
    let feet: Option<u32> = range
        .split(|c: char| !c.is_ascii_digit())
        .find(|p| !p.is_empty())
        .and_then(|p| p.parse().ok());
    feet.map(|f| f <= 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn prone_target_depends_on_distance_and_effects_cancel() {
        let e = attack(&[], &list(&["Лежит ничком"]), Some(true));
        assert_eq!(e.mode(), Mode::Advantage);
        let e = attack(&[], &list(&["Лежит ничком"]), Some(false));
        assert_eq!(e.mode(), Mode::Disadvantage);
        let e = attack(&list(&["Ослеплён"]), &list(&["Опутан"]), Some(true));
        assert_eq!(e.mode(), Mode::Normal);
        assert!(e.note().contains("гасят"), "{}", e.note());
    }

    #[test]
    fn unconscious_in_melee_is_a_crit_and_bless_adds_a_die() {
        let e = attack(&list(&["Благословлён"]), &list(&["Без сознания"]), Some(true));
        assert!(e.auto_crit);
        assert_eq!(e.bless, 1);
        assert!(!attack(&[], &list(&["Без сознания"]), Some(false)).auto_crit);
        assert_eq!(save(&list(&["Порча"]), "ЛОВ").bless, -1);
        assert_eq!(save(&list(&["Опутан"]), "ЛОВ").mode(), Mode::Disadvantage);
        assert_eq!(check(&list(&["Отравлен"])).mode(), Mode::Disadvantage);
        assert!(incapacitated(&list(&["Ошеломлён"])));
    }

    #[test]
    fn range_tells_melee() {
        assert_eq!(melee_by_range("ближняя", ""), Some(true));
        assert_eq!(melee_by_range("", "дистанция 80/320 фт"), Some(false));
        assert_eq!(melee_by_range("", "5 фт"), Some(true));
        assert_eq!(melee_by_range("", "120 фт"), Some(false));
        assert_eq!(melee_by_range("", ""), None);
    }
}
