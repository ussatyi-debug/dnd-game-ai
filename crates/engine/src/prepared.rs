//! Готовые атаки бойцов (пак 0.12.0, H2): движок бросает атаки противников и спутников до
//! рассказа и даёт мастеру исходы по целям. Мастер выбирает цель меткой
//! `[[Тролль 1: а1 → Гюнтер]]` и описывает; движок по метке записывает попадание, урон и крит.
//!
//! Ход мастера в бою: [`Session::prepare_attacks`] — блок «[ГОТОВЫЕ АТАКИ]» в заявку;
//! [`Session::resolve_prepared`] — метка из рассказа; [`Session::prepared_missing`] — кто из
//! бойцов не сходил (повтор хода) и кто недобрал атак (замечание в следующий ход).

use crate::character::CharacterKind;
use crate::combat::{AttackPlan, FighterAttack, FighterStatus, Side};
use crate::master_ops::HpChange;
use crate::rng::DiceRng;
use crate::session::{ExpectedRoll, Session};

/// Сколько вариантов атаки показывать на место (у спутника — оружие и заговор).
const MAX_OPTIONS: usize = 2;

/// Вариант атаки на место: атака и брошенный урон (обычный и при крите).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedOption {
    pub attack: FighterAttack,
    pub damage: i64,
    pub crit_damage: i64,
}

/// Место атаки бойца: два d20 (второй — для преимущества и помехи) и варианты атаки.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedSlot {
    pub d20: [u32; 2],
    /// d4 «Благословения» или «Порчи» — брошен заранее, идёт в итог, если боец под ними.
    pub d4: u32,
    pub options: Vec<PreparedOption>,
    pub used: bool,
}

/// Готовые атаки бойца на ход.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedFighter {
    pub name: String,
    pub side: Side,
    pub slots: Vec<PreparedSlot>,
    /// Мастер отметил «ждёт»: бойцу не нужны атаки в этот ход.
    pub waited: bool,
}

/// Готовые атаки хода мастера.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Prepared {
    pub turn: u64,
    pub fighters: Vec<PreparedFighter>,
    /// Замечание о прошлом ходе (недобранные атаки).
    pub note: Option<String>,
}

/// Исход метки.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedHit {
    /// Строка в рассказ: «Тролль 1 → Гюнтер — 24 (попадание), урон 11».
    pub text: String,
    /// Строка журнала: кто, чем, кубы, итог, исход.
    pub line: String,
    pub actor: String,
    /// Натуральный d20 (выбранный); `None` — «ждёт».
    pub d20: Option<u32>,
    pub total: i64,
}

/// Цель атаки: имя, КД, лежит на 0 хитов (член отряда).
#[derive(Debug, Clone)]
struct Target {
    name: String,
    ac: i32,
    downed: bool,
    /// Хиты сейчас (с временными); `None` — не известны.
    hp: Option<i64>,
    /// Провалы спасбросков от смерти у лежащего.
    fails: u8,
    /// Состояния цели (0.13.0): помеху и преимущество от них движок учитывает сам.
    conditions: Vec<String>,
}

fn fold(text: &str) -> String {
    text.trim().to_lowercase().replace('ё', "е")
}

/// «1d8+5 дробящий» → («1d8», 5); «2d6 + 1d4 + 3» → («2d6+1d4», 3).
fn split_damage(text: &str) -> (String, i32) {
    let head: String =
        text.chars().take_while(|c| c.is_ascii_digit() || " +-dDкК".contains(*c)).collect();
    let mut dice = Vec::new();
    let mut flat = 0i32;
    let mut sign = 1;
    for token in head.replace(' ', "").split_inclusive(['+', '-']) {
        let body = token.trim_end_matches(['+', '-']);
        if body.contains(['d', 'D', 'к', 'К']) {
            dice.push(body.replace(['D', 'к', 'К'], "d"));
        } else if let Ok(n) = body.parse::<i32>() {
            flat += sign * n;
        }
        sign = if token.ends_with('-') { -1 } else { 1 };
    }
    (dice.join("+"), flat)
}

/// Атак за действие у спутника: «2 атаки за действие» в атаке листа, иначе по классу 2024
/// (Дополнительная атака с 5 уровня; у воина 11 — три, 20 — четыре).
pub(crate) fn companion_attacks_per_turn(
    c: &crate::character::Character,
    notes: &[String],
) -> usize {
    for n in notes {
        let lower = n.to_lowercase();
        if let Some(pos) = lower.find(" атак") {
            let head = lower[..pos].trim_end();
            let digit = head.chars().last().and_then(|ch| ch.to_digit(10));
            if let Some(d) = digit.filter(|d| *d >= 1) {
                return d as usize;
            }
        }
    }
    let mut best = 1;
    for cl in &c.classes {
        let class = fold(&cl.class);
        let extra = [
            "fighter",
            "воин",
            "barbarian",
            "варвар",
            "paladin",
            "паладин",
            "ranger",
            "следопыт",
            "monk",
            "монах",
        ];
        if extra.iter().any(|e| class.starts_with(e)) && cl.level >= 5 {
            best = best.max(2);
        }
        if (class.starts_with("fighter") || class.starts_with("воин")) && cl.level >= 11 {
            best = best.max(if cl.level >= 20 { 4 } else { 3 });
        }
    }
    best
}

/// Имя цели в метке: целиком, началом или словом имени с падежом («Никис», «Гюнтера», «Тролль 1»).
pub(crate) fn same_name(name: &str, key: &str) -> bool {
    let name = fold(name);
    if key.is_empty() {
        return false;
    }
    if name == key || name.starts_with(key) {
        return true;
    }
    let stem = |w: &str| w.chars().take(4).collect::<String>();
    // Все слова метки — в имени (по началу слова): «Тролль 1» не совпадёт с «Тролль 2».
    key.split_whitespace().all(|k| {
        name.split_whitespace().any(|w| {
            if k.chars().all(|c| c.is_ascii_digit()) || k.chars().count() < 4 {
                w == k
            } else {
                w.starts_with(&stem(k))
            }
        })
    })
}

/// Итог атаки против КД: (попадание, крит).
fn hits(nat: u32, total: i64, ac: i32) -> (bool, bool) {
    if nat == 20 {
        return (true, true);
    }
    (nat != 1 && total >= i64::from(ac), false)
}

/// Куб и итог атаки с учётом состояний: преимущество — больший из двух d20, помеха — меньший,
/// d4 «Благословения» — плюсом, «Порчи» — минусом. Третье — пометка для журнала.
fn roll_with(
    d20: [u32; 2],
    d4: u32,
    effects: &crate::conditions::RollEffects,
    bonus: i32,
) -> (u32, i64, String) {
    use crate::conditions::Mode;
    let (nat, mut parts) = match effects.mode() {
        Mode::Advantage => (
            d20[0].max(d20[1]),
            vec![format!(
                "преимущество: {} и {} — {}",
                d20[0],
                d20[1],
                effects.advantage.join(", ")
            )],
        ),
        Mode::Disadvantage => (
            d20[0].min(d20[1]),
            vec![format!("помеха: {} и {} — {}", d20[0], d20[1], effects.disadvantage.join(", "))],
        ),
        Mode::Normal if !effects.advantage.is_empty() => (
            d20[0],
            vec![format!(
                "преимущество ({}) и помеха ({}) гасят друг друга",
                effects.advantage.join(", "),
                effects.disadvantage.join(", ")
            )],
        ),
        Mode::Normal => (d20[0], Vec::new()),
    };
    let mut total = i64::from(nat) + i64::from(bonus);
    match effects.bless {
        1 => {
            total += i64::from(d4);
            parts.push(format!("+{d4} «Благословения» (d4)"));
        }
        -1 => {
            total -= i64::from(d4);
            parts.push(format!("−{d4} «Порчи» (d4)"));
        }
        _ => {}
    }
    if effects.auto_crit {
        parts.push("вплотную попадание — крит".into());
    }
    let mode = if parts.is_empty() { String::new() } else { format!(" [{}]", parts.join("; ")) };
    (nat, total, mode)
}

/// Исход одного варианта по всем целям словами.
fn verdict(nat: u32, total: i64, targets: &[Target]) -> String {
    if nat == 20 {
        return "натуральная 20 — крит по любому".into();
    }
    if nat == 1 {
        return "натуральная 1 — промах".into();
    }
    let standing: Vec<&Target> = targets.iter().filter(|t| !t.downed).collect();
    if standing.is_empty() {
        return format!("{total}");
    }
    let (hit, miss): (Vec<&Target>, Vec<&Target>) =
        standing.iter().partition(|t| total >= i64::from(t.ac));
    let list = |v: &[&Target]| {
        v.iter().map(|t| format!("{} (КД {})", t.name, t.ac)).collect::<Vec<_>>().join(", ")
    };
    match (hit.is_empty(), miss.is_empty()) {
        (true, _) => format!("{total}: мимо всех"),
        (_, true) => format!("{total}: попадает по всем"),
        _ if hit.len() <= miss.len() => {
            format!("{total}: попадает по {}, мимо остальных", list(&hit))
        }
        _ => format!("{total}: попадает по всем, кроме {}", list(&miss)),
    }
}

impl Session {
    /// Помеха, преимущество, автокрит и d4 атаки бойца по цели (0.13.0): состояния атакующего
    /// и цели, лежащий на 0 хитов — без сознания, условия мастера после «|».
    fn attack_effects(
        &self,
        actor: &str,
        attack: &FighterAttack,
        target: &Target,
        mods: &str,
    ) -> crate::conditions::RollEffects {
        let melee = crate::conditions::melee_by_range(&attack.kind, &attack.reach);
        let mut target_conditions = target.conditions.clone();
        if target.downed && !crate::conditions::has(&target_conditions, "без сознания") {
            target_conditions.push("Без сознания".into());
        }
        let mut e =
            crate::conditions::attack(&self.fighter_conditions(actor), &target_conditions, melee);
        if mods.contains("помех") {
            e.disadvantage.push("по слову мастера".into());
        }
        if mods.contains("преимущ") {
            e.advantage.push("по слову мастера".into());
        }
        e
    }

    /// Атаки бойца на ход: у противника — из боя (бестиарий, мастер), у спутника — из листа.
    fn fighter_plan(&self, party_id: &str, plan: &AttackPlan) -> AttackPlan {
        if party_id.is_empty() {
            return plan.clone();
        }
        let Some(c) = self.party.iter().find(|c| c.id == party_id) else {
            return AttackPlan::default();
        };
        let details = c.details();
        let lines: Vec<_> =
            details.attacks.iter().filter(|a| a.save_dc.is_none()).take(MAX_OPTIONS).collect();
        if lines.is_empty() {
            return AttackPlan::default();
        }
        let attacks: Vec<FighterAttack> = lines
            .iter()
            .map(|a| {
                let (dice, flat) = split_damage(&a.damage);
                FighterAttack {
                    name: a.name.clone(),
                    bonus: a.to_hit,
                    dice,
                    flat,
                    reach: a.range.clone(),
                    ..FighterAttack::default()
                }
            })
            .collect();
        let notes: Vec<String> = lines.iter().map(|a| a.notes.clone()).collect();
        let per_turn = companion_attacks_per_turn(c, &notes);
        let all: Vec<u8> = (0..attacks.len()).filter_map(|i| u8::try_from(i).ok()).collect();
        AttackPlan { attacks, slots: vec![all; per_turn], heads: 0, multi: String::new() }
    }

    fn roll_damage(&mut self, attack: &FighterAttack) -> (i64, i64) {
        let mut base = i64::from(attack.flat);
        let mut extra = 0i64;
        for part in attack.dice.split('+').filter(|p| !p.is_empty()) {
            let Some((count, sides)) = part.split_once('d') else { continue };
            let count: u32 = count.trim().parse().unwrap_or(1);
            let Ok(sides) = sides.trim().parse::<u32>() else { continue };
            if sides == 0 {
                continue;
            }
            for _ in 0..count {
                base += i64::from(self.rng.roll_die(sides));
                extra += i64::from(self.rng.roll_die(sides));
            }
        }
        (base.max(0), (base + extra).max(0))
    }

    /// Члены отряда в бою — цели противника; противники — цели спутника и союзника.
    fn targets_for(&self, side: Side) -> Vec<Target> {
        let Some(combat) = self.combat.as_ref() else { return Vec::new() };
        let mut out = Vec::new();
        for f in &combat.fighters {
            // Член отряда на 0 хитов — тоже цель: удар по лежащему — провал спасброска от смерти
            // (0.12.0, тест на Sonnet: три болта убийцы в лежащего Никиса отклонены «не в бою»,
            // а мастер описал попадания).
            let downed_member = !f.party_id.is_empty() && f.status == FighterStatus::Down;
            if f.status != FighterStatus::Active && !downed_member {
                continue;
            }
            let enemy = match side {
                Side::Foe => f.side != Side::Foe,
                _ => f.side == Side::Foe,
            };
            if !enemy {
                continue;
            }
            if f.party_id.is_empty() {
                if let Some(ac) = f.ac {
                    out.push(Target {
                        name: f.name.clone(),
                        ac,
                        downed: false,
                        hp: f.hp_left(),
                        fails: 0,
                        conditions: f.conditions.clone(),
                    });
                }
            } else if let Some(c) = self.party.iter().find(|c| c.id == f.party_id) {
                if c.is_dead() || c.kind == CharacterKind::Familiar {
                    continue;
                }
                out.push(Target {
                    name: c.name.clone(),
                    ac: c.armor_class,
                    downed: c.hit_points.current == 0,
                    hp: Some(i64::from(c.hit_points.current) + i64::from(c.hit_points.temporary)),
                    fails: c.profile.death_failures,
                    conditions: c.profile.conditions.clone(),
                });
            }
        }
        out
    }

    /// Готовые атаки хода и блок «[ГОТОВЫЕ АТАКИ]» для мастера. В одном ходе мастера (повтор
    /// запроса после сбоя) — те же броски. Вне боя — пусто.
    pub fn prepare_attacks(&mut self) -> Vec<String> {
        let ready = self.combat.as_ref().is_some_and(|c| !c.draft);
        if !ready {
            self.prepared = None;
            return Vec::new();
        }
        let mut note = None;
        if self.prepared.as_ref().is_none_or(|p| p.turn != self.master_turn) {
            // Прошлый ход: кто недобрал атак без «ждёт» (№21) — замечание мастеру.
            let (_, short) = self.prepared_missing();
            if !short.is_empty() {
                note = Some(format!(
                    "прошлый ход: атаки использованы не все — {}; в этом ходу — все атаки бойца или [[Боец: ждёт]]",
                    short.join(", ")
                ));
            }
            let fighters: Vec<(String, Side, String, AttackPlan)> = self
                .combat
                .as_ref()
                .map(|c| {
                    c.fighters
                        .iter()
                        .filter(|f| f.status == FighterStatus::Active)
                        .map(|f| (f.name.clone(), f.side, f.party_id.clone(), f.plan.clone()))
                        .collect()
                })
                .unwrap_or_default();
            let mut prepared =
                Prepared { turn: self.master_turn, fighters: Vec::new(), note: None };
            for (name, side, party_id, plan) in fighters {
                if !party_id.is_empty() {
                    let Some(c) = self.party.iter().find(|c| c.id == party_id) else { continue };
                    // Герой бросает сам; фамильяр, лежащий и мёртвый не атакуют.
                    if c.kind != CharacterKind::Companion
                        || c.hit_points.current == 0
                        || c.is_dead()
                    {
                        continue;
                    }
                }
                if self.fighter_incapacitated(&name) {
                    continue;
                }
                let plan = self.fighter_plan(&party_id, &plan);
                let mut slots = Vec::new();
                for i in 0..plan.per_turn() {
                    let d20 = [self.rng.roll_die(20), self.rng.roll_die(20)];
                    let d4 = self.rng.roll_die(4);
                    let mut options = Vec::new();
                    for attack in plan.options(i).into_iter().take(MAX_OPTIONS).cloned() {
                        let (damage, crit_damage) = self.roll_damage(&attack);
                        options.push(PreparedOption { attack, damage, crit_damage });
                    }
                    slots.push(PreparedSlot { d20, d4, options, used: false });
                }
                prepared.fighters.push(PreparedFighter { name, side, slots, waited: false });
            }
            prepared.note = note;
            self.prepared = Some(prepared);
        }
        self.prepared_lines()
    }

    fn prepared_lines(&self) -> Vec<String> {
        let Some(p) = self.prepared.as_ref() else { return Vec::new() };
        let mut out: Vec<String> = p.note.iter().cloned().collect();
        for f in &p.fighters {
            if f.slots.is_empty() {
                out.push(format!("{} — атак полями нет: бросай пулом, как раньше", f.name));
                continue;
            }
            let targets = self.targets_for(f.side);
            let first = f.slots[0].options.first().map(|o| o.attack.short()).unwrap_or_default();
            out.push(format!("{} — атак за ход: {} ({first}):", f.name, f.slots.len()));
            for (i, slot) in f.slots.iter().enumerate() {
                let mut parts = Vec::new();
                for o in &slot.options {
                    // Состояния самого бойца (ослеплён, лежит, благословлён) — для всех целей;
                    // цели с особыми состояниями и лежащие на 0 — отдельно (0.13.0).
                    let plain_target = Target {
                        name: String::new(),
                        ac: 0,
                        downed: false,
                        hp: None,
                        fails: 0,
                        conditions: Vec::new(),
                    };
                    let base = self.attack_effects(&f.name, &o.attack, &plain_target, "");
                    let (special, plain): (Vec<&Target>, Vec<&Target>) =
                        targets.iter().partition(|t| {
                            let e = self.attack_effects(&f.name, &o.attack, t, "");
                            t.downed || e.mode() != base.mode() || e.auto_crit
                        });
                    let plain: Vec<Target> = plain.into_iter().cloned().collect();
                    let (nat, total, mode) = roll_with(slot.d20, slot.d4, &base, o.attack.bonus);
                    let mut text = verdict(nat, total, &plain);
                    if !mode.is_empty() {
                        text.push_str(&mode);
                    }
                    if slot.options.len() > 1 {
                        text = format!("{} {text}", o.attack.name);
                    }
                    let dmg = if nat == 20 { o.crit_damage } else { o.damage };
                    if nat != 1 {
                        text.push_str(&format!("; урон {dmg}"));
                        // Кто от этого удара упадёт — мастер видит до рассказа (0.12.0, тест:
                        // «Корвус падает без сознания», а рассказ — «продолжает стоять»).
                        let falls: Vec<&str> = plain
                            .iter()
                            .filter(|t| nat == 20 || total >= i64::from(t.ac))
                            .filter(|t| t.hp.is_some_and(|hp| hp <= dmg))
                            .map(|t| t.name.as_str())
                            .collect();
                        if !falls.is_empty() {
                            text.push_str(&format!(" — упадёт: {}", falls.join(", ")));
                        }
                    }
                    for t in special {
                        let e = self.attack_effects(&f.name, &o.attack, t, "");
                        let (nat, total, mode) = roll_with(slot.d20, slot.d4, &e, o.attack.bonus);
                        let (hit, crit) = hits(nat, total, t.ac);
                        let crit = crit || (hit && e.auto_crit);
                        if t.downed {
                            // Третий провал — смерть: мастер видит это до рассказа (0.12.0, тест
                            // на Sonnet: рассказ «ещё один провал станет последним», а герой
                            // погиб).
                            let fails = t.fails.saturating_add(match (hit, crit) {
                                (true, true) => 2,
                                (true, false) => 1,
                                _ => 0,
                            });
                            let dies = if hit && fails >= 3 {
                                " — третий провал: умрёт"
                            } else {
                                ""
                            };
                            text.push_str(&format!(
                                "; по лежащему {}{mode} — {total}: {}{dies}",
                                t.name,
                                match (hit, crit) {
                                    (true, true) => "крит, два провала спасброска",
                                    (true, false) => "попадание, провал спасброска",
                                    _ => "промах",
                                }
                            ));
                            continue;
                        }
                        let dmg = if crit { o.crit_damage } else { o.damage };
                        let falls = hit && t.hp.is_some_and(|hp| hp <= dmg);
                        text.push_str(&format!(
                            "; по {}{mode} — {total}: {}",
                            t.name,
                            match (hit, crit) {
                                (true, true) => format!("крит, урон {dmg}"),
                                (true, false) => format!("попадание, урон {dmg}"),
                                _ => "промах".to_string(),
                            }
                        ));
                        if falls {
                            text.push_str(&format!(" — упадёт: {}", t.name));
                        }
                    }
                    parts.push(text);
                }
                out.push(format!("  а{} — {}", i + 1, parts.join(" | или ")));
            }
        }
        out
    }

    /// Метка готовой атаки из рассказа: «Тролль 1: а1 → Гюнтер | помеха», «Ветеран: а2 Арбалет
    /// → Никис», «Гидра: ждёт». `None` — это не метка готовой атаки (выражение пула); `Err` —
    /// отказ (строка мастеру).
    pub fn resolve_prepared(&mut self, inner: &str) -> Option<Result<PreparedHit, String>> {
        self.prepared.as_ref()?;
        let (head, mods) = match inner.split_once('|') {
            Some((h, m)) => (h.trim(), fold(m)),
            None => (inner.trim(), String::new()),
        };
        let (actor_text, rest) = head.split_once(':')?;
        let rest = rest.trim();
        let combat = self.combat.as_ref()?;
        let actor = combat
            .find(actor_text)
            .map(|i| combat.fighters[i].name.clone())
            .unwrap_or_else(|| actor_text.trim().to_string());
        let pi =
            self.prepared.as_ref()?.fighters.iter().position(|f| fold(&f.name) == fold(&actor));
        // Боец повержен (0 хитов, без сознания, мёртв) — не атакует (0.12.0, тест вживую: палач
        // на 0 хитах ещё стрелял в Гюнтера).
        let fallen = |name: &str| {
            combat.find(name).is_some_and(|i| {
                let f = &combat.fighters[i];
                f.status != FighterStatus::Active || f.hp_left().is_some_and(|h| h <= 0)
            })
        };
        let actor_fallen = fallen(&actor);
        let lower = fold(rest);
        if lower.starts_with("жд") || lower.starts_with("пропуск") {
            // Боец без готовых атак (фамильяр) — «ждёт» тоже метка, а не текст: игрок видел
            // «Юссач: ждёт» (0.12.0, тест на Sonnet).
            if let (Some(pi), Some(p)) = (pi, self.prepared.as_mut()) {
                p.fighters[pi].waited = true;
            }
            return Some(Ok(PreparedHit {
                text: String::new(),
                line: format!("{actor} ждёт — атак в этот ход нет"),
                actor,
                d20: None,
                total: 0,
            }));
        }
        let slot_no: String = {
            let mut chars = lower.chars();
            match chars.next() {
                Some('а' | 'a') => chars.take_while(char::is_ascii_digit).collect(),
                _ => return None,
            }
        };
        let Ok(slot_no) = slot_no.parse::<usize>() else { return None };
        let Some(pi) = pi else {
            return Some(Err(format!("у «{actor}» нет готовых атак в этом ходу — бросай пулом")));
        };
        if actor_fallen {
            return Some(Err(format!("«{actor}» повержен — атаковать не может")));
        }
        let (option_text, target_text) = match rest
            .split_once('→')
            .or_else(|| rest.split_once("->"))
        {
            Some((a, t)) => (a.trim().to_string(), t.trim().to_string()),
            None => return Some(Err(format!("в метке нет цели: [[{actor}: а{slot_no} → цель]]"))),
        };
        let fighter = &self.prepared.as_ref()?.fighters[pi];
        let Some(slot) = fighter.slots.get(slot_no.saturating_sub(1)) else {
            return Some(Err(format!(
                "у «{actor}» нет атаки а{slot_no} (атак за ход: {})",
                fighter.slots.len()
            )));
        };
        if slot.used {
            return Some(Err(format!("атака а{slot_no} у «{actor}» уже использована в этом ходу")));
        }
        // Вариант атаки — по названию после номера («а1 Арбалет»), иначе первый.
        let option_name = fold(
            option_text
                .trim_start_matches(['а', 'a', 'А', 'A'])
                .trim_start_matches(|c: char| c.is_ascii_digit()),
        );
        let option_key: String = option_name.chars().take(4).collect();
        let option = slot
            .options
            .iter()
            .find(|o| !option_key.is_empty() && fold(&o.attack.name).starts_with(&option_key))
            .or_else(|| slot.options.first())
            .cloned();
        let Some(option) = option else {
            return Some(Err(format!("у «{actor}» нет атаки на месте а{slot_no}")));
        };
        let d20 = slot.d20;
        let side = fighter.side;
        let key = fold(target_text.trim_matches(|c: char| !c.is_alphanumeric()));
        if let Some(c) = self.combat.as_ref() {
            let down = c.fighters.iter().find(|f| {
                f.party_id.is_empty()
                    && same_name(&f.name, &key)
                    && (f.status != FighterStatus::Active || f.hp_left().is_some_and(|h| h <= 0))
            });
            if let Some(f) = down {
                return Some(Err(format!("«{}» уже повержен — выбери другую цель", f.name)));
            }
        }
        let target = self.targets_for(side).into_iter().find(|t| same_name(&t.name, &key));
        let Some(target) = target else {
            return Some(Err(format!(
                "цель «{target_text}» не в бою или не противник для «{actor}»"
            )));
        };
        // Условия, которых движок не знает: помеха, преимущество, укрытие.
        let mut cover = 0;
        if let Some(pos) = mods.find("укрыт") {
            let digits: String = mods[pos..].chars().filter(char::is_ascii_digit).take(1).collect();
            cover = digits.parse::<i32>().unwrap_or(2);
        }
        // Состояния атакующего и цели — помеха, преимущество, автокрит, d4 (0.13.0).
        let effects = self.attack_effects(&actor, &option.attack, &target, &mods);
        let d4 = slot.d4;
        let (nat, total, mode) = roll_with(d20, d4, &effects, option.attack.bonus);
        let (hit, crit) = hits(nat, total, target.ac + cover);
        let crit = crit || (hit && effects.auto_crit);
        let ac_text = if cover > 0 {
            format!("{} + {cover} укрытие", target.ac)
        } else {
            target.ac.to_string()
        };
        let outcome = match (hit, crit) {
            (true, true) => "критическое попадание",
            (true, false) => "попадание",
            _ => "промах",
        };
        let line = format!(
            "{actor} — атака: {actor} → {}: {} {:+} → [{nat}] = {total}{mode} — {outcome} (КД {ac_text})",
            target.name, option.attack.name, option.attack.bonus
        );
        self.note_combat_roll(
            crate::combat::CombatRollKind::Attack,
            &actor,
            &target.name,
            total,
            &line,
        );
        self.note_attack_outcome(&actor, &target.name, hit, &line);
        self.note_master_roll(&line);
        if let Some(p) = self.prepared.as_mut() {
            p.fighters[pi].slots[slot_no - 1].used = true;
        }
        let mut text = format!("{actor} → {} — {total} ({outcome})", target.name);
        if hit {
            let damage = if crit { option.crit_damage } else { option.damage };
            text.push_str(&self.apply_prepared_damage(
                &actor,
                &target,
                damage,
                crit,
                &option.attack,
            ));
        }
        Some(Ok(PreparedHit { text, line, actor, d20: Some(nat), total }))
    }

    /// Урон готовой атаки по цели: противнику — в счёт боя, члену отряда — в лист (лежащему —
    /// провал спасброска, крит — два).
    fn apply_prepared_damage(
        &mut self,
        actor: &str,
        target: &Target,
        damage: i64,
        crit: bool,
        attack: &FighterAttack,
    ) -> String {
        let amount = u32::try_from(damage.max(0)).unwrap_or(0);
        let line = format!("{actor} — урон → {}: {} = {damage}", target.name, attack.name);
        let member =
            self.party.iter().find(|c| c.name == target.name).map(|c| (c.id.clone(), c.kind));
        let Some((id, kind)) = member else {
            self.note_combat_roll(
                crate::combat::CombatRollKind::Damage,
                actor,
                &target.name,
                damage,
                &line,
            );
            self.note_master_roll(&line);
            // 0 хитов — повержен сразу: больше не атакует и не цель (мёртв или без сознания —
            // решает мастер командой combat set). По счёту хитов, а не по тексту отчёта: «осталось
            // 30 хитов» тоже содержит «0 хитов» (тест вживую: ветеран «падал» на 30 хитах).
            let down = self.combat.as_ref().is_some_and(|c| {
                c.find(&target.name)
                    .is_some_and(|i| c.fighters[i].hp_left().is_some_and(|h| h <= 0))
            });
            if down {
                // Строка падения несёт и «Благословение Тёмного» — она идёт в рассказ.
                let fall = self.set_fighter(&target.name, FighterStatus::Down).unwrap_or_default();
                let extra =
                    fall.split_once("; ").map(|(_, b)| format!("; {b}")).unwrap_or_default();
                return format!(", урон {damage} — {} падает{extra}", target.name);
            }
            return format!(", урон {damage}");
        };
        self.note_master_roll(&line);
        if target.downed {
            let _ = self.change_hp(&id, HpChange::Damage(1));
            if crit {
                let _ = self.death_failure(&id);
            }
            let dead = self.party.iter().find(|c| c.id == id).is_some_and(|c| c.is_dead());
            let fails = if crit {
                "два провала спасброска (крит)"
            } else {
                "провал спасброска от смерти"
            };
            return format!(
                " — {} лежит на 0 хитов: {fails}{}",
                target.name,
                if dead { ", мёртв" } else { "" }
            );
        }
        let before =
            self.party.iter().find(|c| c.id == id).map(|c| c.hit_points.current).unwrap_or(0);
        let _ = self.change_hp(&id, HpChange::Damage(amount));
        self.note_pool_damage(&id, amount);
        let after =
            self.party.iter().find(|c| c.id == id).map(|c| c.hit_points.current).unwrap_or(0);
        let mut text = format!(", урон {damage}");
        if before > 0 && after == 0 {
            text.push_str(&format!(" — {} падает без сознания (0 хитов)", target.name));
            if kind == CharacterKind::Player {
                self.set_expected_roll(Some(ExpectedRoll {
                    what: "спасбросок от смерти".into(),
                    ..Default::default()
                }));
            }
        }
        text
    }

    /// После хода: кто из бойцов с готовыми атаками не сходил вовсе (ни метки, ни «ждёт») и кто
    /// использовал меньше атак, чем есть. Только бойцы, ещё стоящие на ногах.
    pub fn prepared_missing(&self) -> (Vec<String>, Vec<String>) {
        let Some(p) = self.prepared.as_ref() else { return (Vec::new(), Vec::new()) };
        let active = |name: &str| {
            self.combat.as_ref().is_some_and(|c| {
                c.find(name).is_some_and(|i| c.fighters[i].status == FighterStatus::Active)
            })
        };
        let mut silent = Vec::new();
        let mut short = Vec::new();
        for f in p.fighters.iter().filter(|f| !f.waited && !f.slots.is_empty() && active(&f.name)) {
            let used = f.slots.iter().filter(|s| s.used).count();
            if used == 0 {
                silent.push(f.name.clone());
            } else if used < f.slots.len() {
                short.push(format!("{}: {used} из {}", f.name, f.slots.len()));
            }
        }
        (silent, short)
    }

    /// Повтор хода (решение владельца 10.12.2026): ход дошёл до героя или бойцы уже действовали,
    /// а у бойца с готовыми атаками нет ни метки, ни «ждёт». Строка для заявки повтора; `None` —
    /// повтор не нужен (ход оборвался на броске героя, все сходили).
    /// Конец хода мастера: кто сходил готовыми атаками. Герой в этом ходу действовал (его бросок
    /// внесён или броска героя мастер не ждёт) — счёт заново; нет — сходившие второй раз до хода
    /// героя попадают в `double_acted`.
    pub(crate) fn note_acted_fighters(&mut self, turn: u64) {
        if self.combat.is_none() {
            self.acted_since_hero.clear();
            return;
        }
        let used: Vec<String> = self
            .prepared
            .as_ref()
            .filter(|p| p.turn == turn)
            .map(|p| {
                p.fighters
                    .iter()
                    .filter(|f| f.slots.iter().any(|s| s.used))
                    .map(|f| f.name.clone())
                    .collect()
            })
            .unwrap_or_default();
        let hero_acted = self.expected_roll.is_none()
            || self.hero_roll_applied.as_ref().is_some_and(|d| d.turn == turn);
        if hero_acted {
            self.acted_since_hero = used;
            return;
        }
        for name in used {
            if self.acted_since_hero.contains(&name) {
                self.double_acted.push(name);
            } else {
                self.acted_since_hero.push(name);
            }
        }
    }

    pub fn prepared_reask(&self, text: &str) -> Option<String> {
        let double = (!self.double_acted.is_empty()).then(|| {
            format!(
                "[ДВИЖОК: в прошлом варианте хода снова ходили {} — после прошлого действия героя \
они уже ходили, до его хода второй раз не ходят. Перепиши ход: им — [[Боец: ждёт]], а их удары \
из рассказа убери.]",
                self.double_acted.join(", ")
            )
        });
        let silent = self.silent_after(text).map(|silent| {
            format!(
                "[ДВИЖОК: в прошлом варианте хода не сходили: {} — их атаки уже брошены в «[ГОТОВЫЕ \
АТАКИ]». Перепиши ход: каждый боец, чья очередь прошла, — метка [[Боец: аN → цель]] с исходом ровно \
как в строке или [[Боец: ждёт]], если он не атакует.]",
                silent.join(", ")
            )
        });
        let order = self.order_mismatch(text).map(|order| {
            format!(
                "[ДВИЖОК: в прошлом варианте хода бойцы ходили не по инициативе — очерёдность: {}. \
Перепиши ход в этом порядке; исходы меток те же.]",
                order.join(", ")
            )
        });
        let notes: Vec<String> = [double, silent, order].into_iter().flatten().collect();
        (!notes.is_empty()).then(|| notes.join("\n"))
    }

    /// Бойцы с готовыми атаками действовали в рассказе не в порядке инициативы (0.12.0, тест на
    /// Sonnet: во втором раунде Гюнтер и ветераны ходили не в той очерёдности, что в первом).
    /// Порядок хода мастера — от героя по кругу: сначала те, кто ниже героя, затем те, кто выше.
    /// Переспрос — только при сильном расхождении: из трёх и больше бойцов не на своём месте
    /// хотя бы две пары и не меньше трети пар. Возвращает верную очерёдность.
    fn order_mismatch(&self, text: &str) -> Option<Vec<String>> {
        let prepared = self.prepared.as_ref()?;
        self.combat.as_ref()?;
        if self.expected_roll.as_ref().is_some_and(|e| !fold(&e.what).contains("смерт")) {
            return None;
        }
        let order = self.initiative_order();
        let hero = self.party.iter().find(|c| c.kind == CharacterKind::Player)?;
        let init = |name: &str| {
            let key = fold(name);
            order
                .iter()
                .find(|(n, _)| fold(n) == key)
                .or_else(|| order.iter().find(|(n, _)| same_name(n, &key)))
                .map(|(_, v)| *v)
        };
        let hero_init = init(&hero.name)?;
        // Бойцы в порядке первой метки атаки (не «ждёт»).
        let mut acted: Vec<(String, (u8, i64))> = Vec::new();
        let mut rest = text;
        while let Some(at) = rest.find("[[") {
            let after = &rest[at + 2..];
            let Some(end) = after.find("]]") else { break };
            let inner = &after[..end];
            rest = &after[end + 2..];
            let Some((head, tail)) = inner.split_once(':') else { continue };
            if head.contains('|') || head.contains('>') || fold(tail).trim_start().starts_with("жд")
            {
                continue;
            }
            let key = fold(head.trim());
            let Some(f) = prepared
                .fighters
                .iter()
                .find(|f| fold(&f.name) == key)
                .or_else(|| prepared.fighters.iter().find(|f| same_name(&f.name, &key)))
            else {
                continue;
            };
            if acted.iter().any(|(n, _)| *n == f.name) {
                continue;
            }
            let Some(v) = init(&f.name) else { continue };
            // По кругу от героя: ниже героя — в этом раунде, выше — в следующем. Равная с героем
            // инициатива — после героя, как и в первом раунде (silent_after: «выше» — строго
            // больше; 0.12.0, вживую: Страж двора 1 с 11 при герое 11 — ложный переспрос).
            let place = (u8::from(v > hero_init), -v);
            acted.push((f.name.clone(), place));
        }
        let n = acted.len();
        // Боец выше героя ходит раньше бойца ниже героя — это его второй ход подряд (конец
        // прошлого хода и начало этого), а нижние пропущены (0.12.0, тест на Sonnet: ветеран бил
        // в конце хода и снова сразу после спасброска героя, раньше Брокка). Переспрос и при двух
        // бойцах.
        let wrap = (0..n).any(|i| (i + 1..n).any(|j| acted[i].1 .0 == 1 && acted[j].1 .0 == 0));
        if wrap {
            acted.sort_by_key(|(_, place)| *place);
            return Some(acted.into_iter().map(|(name, _)| name).collect());
        }
        if n < 3 {
            return None;
        }
        let mut inversions = 0;
        for i in 0..n {
            for j in i + 1..n {
                if acted[i].1 > acted[j].1 {
                    inversions += 1;
                }
            }
        }
        let pairs = n * (n - 1) / 2;
        if inversions < 2 || inversions * 3 < pairs {
            return None;
        }
        acted.sort_by_key(|(_, place)| *place);
        Some(acted.into_iter().map(|(name, _)| name).collect())
    }

    /// После единственного переспроса бойцы всё ещё не сходили (решение владельца 10.12.2026,
    /// «смешанный»): спутник бьёт сам — все свои готовые атаки по самому раненому противнику в
    /// строю; противник выжидает. Строки — в конец рассказа; ход мастера дописывается, отмена
    /// снимает и их.
    pub fn prepared_fill(&mut self, text: &str) -> Vec<String> {
        let Some(silent) = self.silent_after(text) else { return Vec::new() };
        let before = self.checkpoint();
        let mut out = Vec::new();
        let mut waiting = Vec::new();
        let story = fold(text);
        let words: Vec<&str> =
            story.split(|ch: char| !ch.is_alphabetic()).filter(|w| !w.is_empty()).collect();
        for name in silent {
            let party = self
                .combat
                .as_ref()
                .is_some_and(|c| c.find(&name).is_some_and(|i| c.fighters[i].side == Side::Party));
            let slots = self
                .prepared
                .as_ref()
                .and_then(|p| p.fighters.iter().find(|f| fold(&f.name) == fold(&name)))
                .map_or(0, |f| f.slots.len());
            if !party {
                let _ = self.resolve_prepared(&format!("{name}: ждёт"));
                waiting.push(name);
                continue;
            }
            // Спутник есть в рассказе — мастер описал его действие (бежит, прикрывает, лечит):
            // не атака (0.12.0, тест на Sonnet: Валерия «закрывает вас от стрелков», а движок
            // ударил ею бандита кадилом за 60 футов).
            // Имя — в именительном падеже, подлежащим: «в спины Брокка» — не действие Брокка
            // (0.12.0, тест на Sonnet: Брокк не бил, его имя стояло в чужой фразе).
            let named = name
                .split(|ch: char| !ch.is_alphabetic())
                .filter(|w| w.chars().count() > 3)
                .any(|w| words.iter().any(|s| *s == fold(w)));
            if named {
                let _ = self.resolve_prepared(&format!("{name}: ждёт"));
                continue;
            }
            for n in 1..=slots {
                let Some(target) = self.weakest_foe() else { break };
                if let Some(Ok(hit)) = self.resolve_prepared(&format!("{name}: а{n} → {target}"))
                {
                    out.push(hit.text);
                }
            }
        }
        if !waiting.is_empty() {
            out.push(format!("Выжидают, ход пропущен: {}", waiting.join(", ")));
        }
        if !out.is_empty() {
            let action = format!("доиграно движком: {}", out.join("; "));
            self.extend_master_turn(before, vec![action]);
        }
        out
    }

    /// Противник в строю с наименьшим остатком хитов (неизвестные — последними).
    fn weakest_foe(&self) -> Option<String> {
        let combat = self.combat.as_ref()?;
        combat
            .fighters
            .iter()
            .filter(|f| f.side == Side::Foe && f.status == FighterStatus::Active)
            .filter(|f| f.hp_left().is_none_or(|h| h > 0))
            .min_by_key(|f| f.hp_left().unwrap_or(i64::MAX))
            .map(|f| f.name.clone())
    }

    /// Бойцы, чья очередь прошла, а метки нет: ход дошёл до героя или бойцы уже действовали.
    fn silent_after(&self, text: &str) -> Option<Vec<String>> {
        let (mut silent, _) = self.prepared_missing();
        // Первый раунд: до первого хода героя ходят только те, чья инициатива выше (прогон 0.12.0:
        // герой с инициативой 18 — тролли ещё не ходили, повтор был ложным).
        // Проверка идёт после хода (счётчик уже +1): первый раунд — ответ на ход, в котором
        // записана инициатива героя; без неё — ход открытия боя.
        let first_round = self
            .combat
            .as_ref()
            .is_some_and(|c| self.master_turn <= c.hero_init_turn.unwrap_or(c.opened_turn) + 1);
        if first_round {
            let order = self.initiative_order();
            let hero = self.party.iter().find(|c| c.kind == CharacterKind::Player)?;
            let init =
                |name: &str| order.iter().find(|(n, _)| same_name(n, &fold(name))).map(|(_, v)| *v);
            let hero_init = init(&hero.name)?;
            silent.retain(|f| init(f).is_some_and(|v| v > hero_init));
        }
        if silent.is_empty() {
            return None;
        }
        let lower = fold(text);
        let hero_turn =
            ["ваш ход", "ваш черед", "ваша очередь", "что делаете", "что будете делать"]
                .iter()
                .any(|w| lower.contains(w));
        // Мастер ждёт броска героя (урон, атака) — ход ещё не прошёл по кругу.
        let waits_hero =
            self.expected_roll.as_ref().is_some_and(|e| !fold(&e.what).contains("смерт"));
        // Но бросок героя в этом ходу внесён, после него ходили другие, а мастер просит новую
        // атаку — это уже следующий раунд (0.12.0, тест на Sonnet: «Хельмут и Брам уже сделали
        // свои ходы», и спутники выше героя пропустили раунд).
        let turn = self.prepared.as_ref().map(|p| p.turn);
        let new_round = self.prepared_used()
            && self.hero_roll_applied.as_ref().is_some_and(|d| Some(d.turn) == turn)
            && self.expected_roll.as_ref().is_some_and(|e| fold(&e.what).starts_with("атак"));
        if (waits_hero && !new_round) || !(hero_turn || self.prepared_used()) {
            return None;
        }
        Some(silent)
    }

    /// У бойца есть готовые атаки в этом ходу: атака пулом ему не нужна.
    pub fn has_prepared(&self, actor: &str) -> bool {
        let key = fold(actor);
        self.prepared.as_ref().is_some_and(|p| {
            p.fighters.iter().any(|f| !f.slots.is_empty() && same_name(&f.name, &key))
        })
    }

    /// Готовые атаки этого хода использованы хоть раз (ход дошёл до действий бойцов).
    pub fn prepared_used(&self) -> bool {
        self.prepared
            .as_ref()
            .is_some_and(|p| p.fighters.iter().any(|f| f.waited || f.slots.iter().any(|s| s.used)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat::NewFighter;
    use crate::rng::Xoshiro256;

    fn session() -> Session {
        Session::demo(Xoshiro256::from_seed(5))
    }

    fn troll() -> NewFighter {
        NewFighter {
            name: "Тролль".into(),
            side: Side::Foe,
            ac: Some(15),
            hp_max: Some(94),
            plan: AttackPlan {
                attacks: vec![FighterAttack {
                    name: "Рывок".into(),
                    kind: "ближняя".into(),
                    bonus: 7,
                    dice: "2d6".into(),
                    flat: 4,
                    reach: "досягаемость 10 фт".into(),
                    ..FighterAttack::default()
                }],
                slots: vec![vec![0], vec![0], vec![0]],
                heads: 0,
                multi: String::new(),
            },
            ..NewFighter::default()
        }
    }

    #[test]
    fn damage_text_splits_into_dice_and_flat() {
        assert_eq!(split_damage("1d8+5 дробящий"), ("1d8".into(), 5));
        assert_eq!(split_damage("2d6 + 1d4 + 3 рубящий"), ("2d6+1d4".into(), 3));
        assert_eq!(split_damage("1к10-1"), ("1d10".into(), -1));
    }

    #[test]
    fn troll_gets_three_prepared_attacks_and_a_tag_applies_hit_and_damage() {
        let mut s = session();
        s.start_combat(vec![troll()], false, &[]).unwrap();
        let lines = s.prepare_attacks().join("\n");
        assert!(lines.contains("Тролль — атак за ход: 3 (Рывок +7 (2d6+4)"), "{lines}");
        assert!(lines.contains("  а3 — "), "{lines}");
        // Повтор запроса в том же ходу — те же броски.
        assert_eq!(s.prepare_attacks().join("\n"), lines);
        let hero = s.party().iter().find(|c| c.kind == CharacterKind::Player).unwrap().clone();
        let before = hero.hit_points.current + hero.hit_points.temporary;
        let hit = s.resolve_prepared("Тролль: а1 → Никис").unwrap().unwrap();
        assert!(hit.text.starts_with(&format!("Тролль → {} — ", hero.name)), "{}", hit.text);
        let after = s.character(&hero.id).unwrap();
        if hit.text.contains("попадание") {
            assert!(hit.text.contains(", урон "), "{}", hit.text);
            assert!(after.hit_points.current + after.hit_points.temporary < before);
        } else {
            assert_eq!(after.hit_points.current + after.hit_points.temporary, before);
        }
        // Второй раз то же место — отказ; не метка — None.
        assert!(s.resolve_prepared("Тролль: а1 → Никис").unwrap().is_err());
        assert!(s.resolve_prepared("1d20+5 | атака: Тролль → Никис").is_none());
        // Использована одна атака из трёх.
        // Корвус (спутник в сцене) ещё не сходил, тролль — одна атака из трёх.
        let corvus = s.party().iter().find(|c| c.id == "npc.corvus").unwrap().name.clone();
        assert_eq!(s.prepared_missing(), (vec![corvus], vec!["Тролль: 1 из 3".to_string()]));
        assert!(s.prepared_used());
        assert!(s.has_prepared("Тролль") && !s.has_prepared("Гидра"));
    }

    #[test]
    fn conditions_shape_prepared_attacks() {
        let mut s = session();
        s.start_combat(vec![troll()], false, &[]).unwrap();
        // Ослеплённый тролль бьёт с помехой — меньший из двух d20.
        s.set_fighter_condition("Тролль", "ослеплён", true).unwrap();
        let lines = s.prepare_attacks().join("\n");
        assert!(lines.contains("помеха") && lines.contains("атакующий ослеплён"), "{lines}");
        let troll = |s: &Session| {
            s.prepared
                .as_ref()
                .unwrap()
                .fighters
                .iter()
                .find(|f| f.name == "Тролль")
                .unwrap()
                .clone()
        };
        let slot = troll(&s).slots[0].clone();
        let hit = s.resolve_prepared("Тролль: а1 → Никис").unwrap().unwrap();
        assert_eq!(hit.d20, Some(slot.d20[0].min(slot.d20[1])), "{}", hit.line);
        // Благословлённый — d4 в итог.
        s.set_fighter_condition("Тролль", "ослеплён", false).unwrap();
        s.set_fighter_condition("Тролль", "благословение", true).unwrap();
        let slot = troll(&s).slots[1].clone();
        let hit = s.resolve_prepared("Тролль: а2 → Никис").unwrap().unwrap();
        assert_eq!(hit.total, i64::from(slot.d20[0]) + 7 + i64::from(slot.d4), "{}", hit.line);
        assert!(hit.line.contains("«Благословения»"), "{}", hit.line);
        // Неизвестное состояние — отказ; член отряда через бой не правится.
        assert!(s.set_fighter_condition("Тролль", "Злой", true).is_err());
    }

    #[test]
    fn stunned_foe_does_not_attack_and_prone_hero_is_hit_with_advantage() {
        let mut s = session();
        s.start_combat(vec![troll()], false, &[]).unwrap();
        s.set_fighter_condition("Тролль", "оглушён", true).unwrap();
        assert!(s.fighter_incapacitated("Тролль"));
        assert!(!s.prepare_attacks().join("\n").contains("Тролль — атак"));
        let mut s = session();
        s.start_combat(vec![troll()], false, &[]).unwrap();
        let hero = s.party().iter().find(|c| c.kind == CharacterKind::Player).unwrap().id.clone();
        s.set_condition(&hero, "сбит с ног", true).unwrap();
        let lines = s.prepare_attacks().join("\n");
        assert!(lines.contains("цель лежит, удар вплотную"), "{lines}");
    }

    #[test]
    fn retried_turn_reuses_the_prepared_rolls() {
        let mut s = session();
        s.start_combat(vec![troll()], false, &[]).unwrap();
        s.mark_turn_start();
        let lines = s.prepare_attacks().join("\n");
        let before = s.take_turn_start();
        s.resolve_prepared("Тролль: а1 → Никис").unwrap().unwrap();
        s.commit_master_turn(before, vec!["атака".into()]);
        s.undo_master_turn().unwrap();
        // Повтор хода: те же броски, а1 снова свободна.
        s.mark_turn_start();
        assert_eq!(s.prepare_attacks().join("\n"), lines);
        assert!(s.resolve_prepared("Тролль: а1 → Никис").unwrap().is_ok());
    }

    #[test]
    fn prepared_line_tells_who_falls() {
        let mut s = session();
        for c in &mut s.party {
            c.hit_points.current = 1;
            c.hit_points.temporary = 0;
            c.armor_class = 1;
        }
        s.start_combat(vec![troll()], false, &[]).unwrap();
        let lines = s.prepare_attacks().join("\n");
        assert!(lines.contains("упадёт: "), "{lines}");
    }

    #[test]
    fn silent_fighter_and_waiting_fighter() {
        let mut s = session();
        s.start_combat(
            vec![troll(), NewFighter { name: "Тролль 2".into(), ..troll() }],
            false,
            &[],
        )
        .unwrap();
        s.prepare_attacks();
        let corvus = s.party().iter().find(|c| c.id == "npc.corvus").unwrap().name.clone();
        assert_eq!(
            s.prepared_missing().0,
            vec![corvus.clone(), "Тролль".into(), "Тролль 2".into()]
        );
        // Не первый раунд: молчат все, кто не сходил.
        s.combat.as_mut().unwrap().opened_turn = 0;
        s.master_turn = 5;
        s.prepared.as_mut().unwrap().turn = 5;
        assert!(s.prepared_reask("Тролль рычит. Никис, ваш ход.").unwrap().contains("Тролль 2"));
        assert!(s.prepared_reask("Бросьте урон.").is_none());
        assert!(s.resolve_prepared("Тролль 2: ждёт").unwrap().is_ok());
        assert!(s.resolve_prepared("Корвус: а1 → Тролль 2").unwrap().is_ok());
        assert_eq!(s.prepared_missing().0, vec!["Тролль".to_string()]);
    }

    #[test]
    fn after_the_reask_companion_strikes_and_foe_waits() {
        let mut s = session();
        s.start_combat(vec![troll()], false, &[]).unwrap();
        s.mark_turn_start();
        s.prepare_attacks();
        s.combat.as_mut().unwrap().opened_turn = 0;
        s.master_turn = 5;
        s.prepared.as_mut().unwrap().turn = 5;
        let corvus = s.party().iter().find(|c| c.id == "npc.corvus").unwrap().name.clone();
        let lines = s.prepared_fill("Тролль рычит. Никис, ваш ход.");
        assert!(lines.iter().any(|l| l.starts_with(&format!("{corvus} → Тролль"))), "{lines:?}");
        assert!(lines.contains(&"Выжидают, ход пропущен: Тролль".to_string()), "{lines:?}");
        // Все сходили — второй раз нечего доигрывать.
        assert!(s.prepared_fill("Никис, ваш ход.").is_empty());
        assert!(s.prepared_missing().0.is_empty());
    }

    #[test]
    fn companion_named_in_the_story_is_not_made_to_strike() {
        let mut s = session();
        s.start_combat(vec![troll()], false, &[]).unwrap();
        s.mark_turn_start();
        s.prepare_attacks();
        s.combat.as_mut().unwrap().opened_turn = 0;
        s.master_turn = 5;
        s.prepared.as_mut().unwrap().turn = 5;
        let lines = s.prepared_fill("Корвус уходит в тень у бочек. Никис, ваш ход.");
        assert!(!lines.iter().any(|l| l.starts_with("Корвус")), "{lines:?}");
        assert!(s.prepared_missing().0.is_empty());
        // Имя в чужой фразе («теснит Корвуса») — не действие спутника: он бьёт сам.
        let mut s = session();
        s.start_combat(vec![troll()], false, &[]).unwrap();
        s.mark_turn_start();
        s.prepare_attacks();
        s.combat.as_mut().unwrap().opened_turn = 0;
        s.master_turn = 5;
        s.prepared.as_mut().unwrap().turn = 5;
        let lines = s.prepared_fill("Тролль теснит Корвуса к стене. Никис, ваш ход.");
        assert!(lines.iter().any(|l| l.starts_with("Корвус")), "{lines:?}");
    }

    #[test]
    fn waiting_label_of_a_fighter_without_attacks_is_still_a_label() {
        let mut s = session();
        s.start_combat(vec![troll()], false, &[]).unwrap();
        s.prepare_attacks();
        let hit = s.resolve_prepared("Кто-то без атак: ждёт").unwrap().unwrap();
        assert!(hit.text.is_empty());
    }

    #[test]
    fn foe_strikes_the_downed_hero() {
        let mut s = session();
        s.start_combat(vec![troll()], false, &[]).unwrap();
        let hero = s.party().iter().find(|c| c.kind == CharacterKind::Player).unwrap().clone();
        let full = hero.hit_points.current + hero.hit_points.temporary;
        s.change_hp(&hero.id, HpChange::Damage(full)).unwrap();
        s.character_mut(&hero.id).unwrap().profile.death_failures = 2;
        let block = s.prepare_attacks().join("\n");
        // Два провала уже есть: попадание по лежащему — третий, мастер видит «умрёт».
        for part in block.split("по лежащему").skip(1) {
            let part = part.split(['|', '\n']).next().unwrap_or_default();
            assert!(part.contains("промах") || part.contains("умрёт"), "{block}");
        }
        assert!(block.contains("по лежащему"), "{block}");
        s.character_mut(&hero.id).unwrap().profile.death_failures = 0;
        let hit = s.resolve_prepared("Тролль: а1 → Никис").unwrap().unwrap();
        assert!(hit.text.contains("лежит на 0 хитов"), "{}", hit.text);
        let fails = s.party().iter().find(|c| c.id == hero.id).unwrap().profile.death_failures;
        assert!(fails >= 1, "{fails}");
    }

    #[test]
    fn foe_acting_twice_before_the_hero_is_reasked() {
        let mut s = session();
        s.start_combat(vec![troll()], false, &[]).unwrap();
        // Ход 1: героя не ждут (его действие разыграно) — тролль бьёт после героя.
        s.mark_turn_start();
        let before = s.take_turn_start();
        s.prepare_attacks();
        s.resolve_prepared("Тролль: а1 → Никис").unwrap().unwrap();
        s.expected_roll = None;
        s.commit_master_turn(before, Vec::new());
        assert!(s.prepared_reask("Тролль бьёт. Ваш ход.").is_none());
        // Ход 2: герой заявил атаку, мастер ждёт броска — а тролль бьёт снова.
        s.mark_turn_start();
        let before = s.take_turn_start();
        s.prepare_attacks();
        s.resolve_prepared("Тролль: а1 → Никис").unwrap().unwrap();
        s.expected_roll = Some(ExpectedRoll {
            what: "атака: Кинжал → Тролль".into(),
            ..Default::default()
        });
        s.commit_master_turn(before, Vec::new());
        let note = s.prepared_reask("Тролль бьёт снова. Бросайте атаку.").unwrap();
        assert!(note.contains("снова ходили Тролль"), "{note}");
        // Переспрос: отмена хода возвращает счёт к его началу.
        s.undo_master_turn().unwrap();
        assert!(s.double_acted.is_empty());
        assert_eq!(s.acted_since_hero, vec!["Тролль".to_string()]);
        // Ход героя разыгран (бросок внесён) — счёт заново, тролль снова может бить.
        s.mark_turn_start();
        let before = s.take_turn_start();
        s.prepare_attacks();
        s.resolve_prepared("Тролль: а1 → Никис").unwrap().unwrap();
        s.expected_roll = None;
        s.commit_master_turn(before, Vec::new());
        assert!(s.double_acted.is_empty());
    }

    #[test]
    fn companions_above_the_hero_skipping_the_next_round_are_reasked() {
        let mut s = session();
        s.start_combat(
            vec![troll(), NewFighter { name: "Тролль 2".into(), ..troll() }],
            false,
            &[],
        )
        .unwrap();
        let hero = s.party().iter().find(|c| c.kind == CharacterKind::Player).unwrap().name.clone();
        s.note_initiative(&hero, 10);
        s.note_initiative("Тролль", 18);
        s.note_initiative("Тролль 2", 5);
        s.combat.as_mut().unwrap().opened_turn = 0;
        s.master_turn = 5;
        s.prepare_attacks();
        s.prepared.as_mut().unwrap().turn = 5;
        s.resolve_prepared("Тролль 2: а1 → Никис").unwrap().unwrap();
        s.expected_roll = Some(ExpectedRoll {
            what: "атака: Кинжал → Тролль 2".into(),
            ..Default::default()
        });
        // Бросок героя этого хода не внесён — мастер просто ждёт атаку: не переспрос.
        assert!(s.silent_after("Тролль 2 бьёт. Ваш ход.").is_none());
        // Внесён (урон прошлой атаки), после него ходил Тролль 2, а мастер просит новую атаку —
        // Тролль выше героя пропустил раунд.
        s.hero_roll_applied = Some(crate::session::HeroRollApplied {
            turn: 5,
            key: String::new(),
            note: None,
            damage: None,
            heal: None,
            shown: None,
        });
        let silent = s.silent_after("Тролль 2 бьёт. Ваш ход.").unwrap();
        assert!(silent.contains(&"Тролль".to_string()), "{silent:?}");
    }

    #[test]
    fn turn_out_of_initiative_order_is_reasked() {
        let mut s = session();
        s.start_combat(
            vec![troll(), NewFighter { name: "Тролль 2".into(), ..troll() }],
            false,
            &[],
        )
        .unwrap();
        let hero = s.party().iter().find(|c| c.kind == CharacterKind::Player).unwrap().name.clone();
        let corvus = s.party().iter().find(|c| c.id == "npc.corvus").unwrap().name.clone();
        s.note_initiative(&hero, 15);
        s.note_initiative("Тролль", 18);
        s.note_initiative("Тролль 2", 9);
        s.note_initiative(&corvus, 4);
        s.combat.as_mut().unwrap().opened_turn = 0;
        s.master_turn = 5;
        s.prepare_attacks();
        s.prepared.as_mut().unwrap().turn = 5;
        // По кругу от героя: Тролль 2 (9), Корвус (4), Тролль (18).
        let right = "[[Тролль 2: а1 → Никис]] [[Корвус: а1 → Тролль 2]] [[Тролль: а1 → Корвус]]";
        assert_eq!(s.order_mismatch(right), None);
        // Боец выше героя раньше бойца ниже — второй ход подряд: переспрос и при двух бойцах.
        let twice = "[[Тролль: а1 → Корвус]] [[Тролль 2: а1 → Никис]]";
        assert_eq!(s.order_mismatch(twice), Some(vec!["Тролль 2".to_string(), "Тролль".into()]));
        assert_eq!(s.order_mismatch("[[Тролль 2: а1 → Никис]] [[Тролль: а1 → Корвус]]"), None);
        let wrong = "[[Тролль: а1 → Корвус]] [[Корвус: а1 → Тролль 2]] [[Тролль 2: а1 → Никис]]";
        let order = s.order_mismatch(wrong).unwrap();
        assert_eq!(order, vec!["Тролль 2".to_string(), corvus.clone(), "Тролль".into()]);
        // Равная с героем инициатива — сразу после героя.
        let set = |s: &mut Session, v: i64| {
            s.initiative.iter_mut().filter(|(n, _)| n == "Тролль 2").for_each(|e| e.1 = v);
        };
        set(&mut s, 15);
        let tie = "[[Тролль 2: а1 → Никис]] [[Корвус: а1 → Тролль 2]] [[Тролль: а1 → Корвус]]";
        assert_eq!(s.order_mismatch(tie), None);
        set(&mut s, 9);
        // Одна пара не на месте — не переспрашиваем.
        let swap = "[[Корвус: а1 → Тролль 2]] [[Тролль 2: а1 → Никис]] [[Тролль: а1 → Корвус]]";
        assert_eq!(s.order_mismatch(swap), None);
        let _ = hero;
    }

    #[test]
    fn first_round_reask_only_for_those_faster_than_the_hero() {
        let mut s = session();
        s.start_combat(
            vec![troll(), NewFighter { name: "Тролль 2".into(), ..troll() }],
            false,
            &[],
        )
        .unwrap();
        let hero = s.party().iter().find(|c| c.kind == CharacterKind::Player).unwrap().name.clone();
        s.note_initiative(&hero, 15);
        s.note_initiative("Тролль", 18);
        s.note_initiative("Тролль 2", 9);
        s.note_initiative("Корвус «Немой»", 4);
        s.prepare_attacks();
        let note = s.prepared_reask("Никис, ваш ход.").unwrap();
        assert!(note.contains("Тролль —") || note.contains("сходили: Тролль "), "{note}");
        assert!(!note.contains("Тролль 2") && !note.contains("Корвус"), "{note}");
        // Бой открыт ходом раньше броска инициативы героя (хозяин дома, 0.12.0): ответ на бросок —
        // ещё первый раунд; следующий ход — уже нет.
        let mut s = session();
        s.start_combat(vec![troll()], false, &[]).unwrap();
        s.master_turn += 2;
        s.note_initiative(&hero, 21);
        s.note_initiative("Тролль", 19);
        s.master_turn += 1;
        s.prepare_attacks();
        assert!(s.prepared_reask("Никис, ваш ход.").is_none());
        s.master_turn += 1;
        assert!(s.prepared_reask("Никис, ваш ход.").unwrap().contains("Тролль"));
        // Без инициативы героя в первом раунде — не переспрашиваем.
        let mut s = session();
        s.start_combat(vec![troll()], false, &[]).unwrap();
        s.prepare_attacks();
        assert!(s.prepared_reask("Ваш ход.").is_none());
    }

    #[test]
    fn foe_with_thirty_hit_points_left_does_not_fall() {
        let mut s = session();
        let big = NewFighter {
            name: "Ветеран".into(), hp_max: Some(1000), ac: Some(1), ..troll()
        };
        s.start_combat(vec![big], false, &[]).unwrap();
        s.prepare_attacks();
        let corvus = s.party().iter().find(|c| c.id == "npc.corvus").unwrap().name.clone();
        for slot in 1..=3 {
            if let Some(Ok(hit)) = s.resolve_prepared(&format!("{corvus}: а{slot} → Ветеран"))
            {
                assert!(!hit.text.contains("падает"), "{}", hit.text);
            }
        }
        let c = s.combat().unwrap();
        assert_eq!(c.fighters[c.find("Ветеран").unwrap()].status, FighterStatus::Active);
    }

    #[test]
    fn fallen_foe_neither_attacks_nor_is_a_target() {
        let mut s = session();
        let weak =
            NewFighter { name: "Палач".into(), hp_max: Some(1), ac: Some(1), ..troll() };
        s.start_combat(vec![weak, troll()], false, &[]).unwrap();
        s.prepare_attacks();
        // Корвус бьёт палача (1 хит, КД 1): любое попадание его валит.
        let corvus = s.party().iter().find(|c| c.id == "npc.corvus").unwrap().name.clone();
        let mut fell = false;
        for slot in 1..=3 {
            if let Some(Ok(hit)) = s.resolve_prepared(&format!("{corvus}: а{slot} → Палач"))
            {
                if hit.text.contains("падает") {
                    fell = true;
                    break;
                }
            }
        }
        assert!(fell, "палач не упал");
        let combat = s.combat().unwrap();
        let i = combat.find("Палач").unwrap();
        assert_eq!(combat.fighters[i].status, FighterStatus::Down);
        assert!(s.resolve_prepared("Палач: а1 → Никис").unwrap().is_err());
        assert!(s.resolve_prepared("Тролль: а1 → Палач").unwrap().is_err());
    }

    #[test]
    fn natural_twenty_is_a_crit_with_doubled_dice_against_the_downed() {
        let mut s = session();
        let mate =
            s.party().iter().find(|c| c.kind == CharacterKind::Companion).unwrap().id.clone();
        let place = s.scene().location.clone();
        s.character_mut(&mate).unwrap().location = place;
        s.start_combat(vec![troll()], false, &[]).unwrap();
        // Ход за ходом, пока у тролля не выпадет натуральная 20 на первом месте.
        let mut found = false;
        for _ in 0..400 {
            s.commit_master_turn(s.checkpoint(), Vec::new());
            s.prepare_attacks();
            let p = s.prepared.as_ref().unwrap();
            let slot = &p.fighters.iter().find(|f| f.name == "Тролль").unwrap().slots[0];
            if slot.d20[0] == 20 {
                assert!(slot.options[0].crit_damage >= slot.options[0].damage);
                found = true;
                break;
            }
        }
        assert!(found, "натуральной 20 нет");
        let lines = s.prepared_lines().join("\n");
        assert!(lines.contains("а1 — натуральная 20 — крит по любому"), "{lines}");
        let name = s.character(&mate).unwrap().name.clone();
        let hit = s.resolve_prepared(&format!("Тролль: а1 → {name}")).unwrap().unwrap();
        assert!(hit.text.contains("(критическое попадание)"), "{}", hit.text);
    }
}
