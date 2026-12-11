//! Опыт и повышение уровня (решения владельца 11–12.11.2026).
//!
//! - Опыт — очками по таблице правил, не вехами.
//! - По ходу игры мастер оставляет пометки, за что положен опыт (`xp_note`), шкалу не трогает.
//! - В конце дня, на отдыхе или по заявке игрока мастер подсчитывает опыт по пометкам и
//!   начисляет его всему отряду, включая отсутствующих (`award_xp`); журнал очищается.
//! - Порог пройден — повышение открывается на ближайшем длительном отдыхе.
//! - Повышают уровень герои и спутники своей кампании (по правилам 2024 года): интерфейс
//!   собирает лист нового уровня мастером создания, движок проверяет его и меняет лист,
//!   сохраняя то, что менялось в игре. Новый уровень в другом классе (мультикласс) и повышение
//!   отряда «Дома Стрэндж» — через [`LevelGain`]: выбранный класс, кость хитов, магия и умения
//!   уровня (листы «Дома Стрэндж» получают их правками листа).

use crate::character::Character;
use crate::creation::{build_hero, HeroSpec, XP_THRESHOLDS};
use crate::error::EngineError;
use crate::multiclass::{check_multiclass, class_id_of, grow_spec, LevelGain};
use crate::profile::ProficiencyLine;
use crate::savegame::{
    apply_character, SavedCaster, SavedCharacter, SavedPool, SavedProfile, SavedSpellcasting,
};
use crate::session::Session;
use crate::sheet_edits::SheetEdit;

/// Наибольший уровень по правилам.
pub const MAX_LEVEL: u32 = 20;
/// Больше пометок журнал не держит (старые сливаются в одну).
const MAX_XP_NOTES: usize = 60;

/// Пометка мастера: за что положен опыт.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct XpNote {
    pub day: u32,
    pub text: String,
    /// Оценка мастера в очках на каждого (0 — без оценки).
    pub xp: u32,
}

/// Опыт одного члена отряда.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XpMember {
    pub id: String,
    pub name: String,
    pub level: u32,
    pub xp: u32,
    /// Порог следующего уровня (`None` — 20 уровень).
    pub xp_next: Option<u32>,
    /// Порог следующего уровня пройден.
    pub ready: bool,
    /// Повышение открыто (был длительный отдых после порога).
    pub open: bool,
    /// Лист можно повысить в этой кампании (герой или спутник своей кампании).
    pub can_level: bool,
    /// Почему повысить нельзя (пусто, если можно или порог не пройден).
    pub reason: String,
    /// Тот же класс можно повысить мастером создания (герой своей кампании с одним классом);
    /// иначе — окном выбора класса ([`LevelGain`]).
    pub wizard: bool,
}

/// Журнал и опыт отряда.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XpStatus {
    pub notes: Vec<XpNote>,
    /// Сумма оценок мастера по пометкам (на каждого).
    pub pending: u32,
    pub members: Vec<XpMember>,
}

/// Итог начисления.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XpAward {
    pub each: u32,
    /// Кто прошёл порог следующего уровня.
    pub ready: Vec<String>,
}

/// Строка начисления опыта: «Опыт: +100 каждому (День 21: бой); порог уровня пройден — …».
fn award_line(a: &XpAward, reason: &str) -> String {
    let mut line = format!("Опыт: +{} каждому", a.each);
    if !reason.is_empty() {
        line.push_str(&format!(" ({reason})"));
    }
    if !a.ready.is_empty() {
        line.push_str(&format!(
            "; порог уровня пройден — {} (повышение на длительном отдыхе)",
            a.ready.join(", ")
        ));
    }
    line
}

/// Порог уровня `level` (1–20).
fn threshold(level: u32) -> u32 {
    XP_THRESHOLDS[(level.clamp(1, MAX_LEVEL) - 1) as usize]
}

/// Порог следующего уровня после `level`.
pub fn next_threshold(level: u32) -> Option<u32> {
    (level < MAX_LEVEL).then(|| threshold(level + 1))
}

/// Состояние персонажа в виде записи сохранения — чтобы перенести его на новый лист.
fn dynamic_state(c: &Character) -> SavedCharacter {
    SavedCharacter {
        id: c.id.clone(),
        hit_points: Some(c.hit_points),
        location: Some(c.location.clone()),
        resources: Some(
            c.resources()
                .iter()
                .map(|r| SavedPool { id: r.id().into(), current: r.current() })
                .collect(),
        ),
        spellcasting: c.spellcasting.as_ref().map(|sc| SavedSpellcasting {
            casters: sc
                .casters
                .iter()
                .map(|k| SavedCaster { id: k.id.clone(), prepared: k.prepared.clone() })
                .collect(),
            scrolls: sc.scrolls.clone(),
            can_prepare: sc.can_prepare,
        }),
        profile: Some(SavedProfile {
            conditions: c.profile.conditions.clone(),
            exhaustion: c.profile.exhaustion,
            hit_dice: c.profile.hit_dice.clone(),
            xp: c.profile.xp,
            death_successes: c.profile.death_successes,
            death_failures: c.profile.death_failures,
        }),
        inventory: Some(c.inventory.clone()),
        edits: c.edits.clone(),
    }
}

impl Session {
    fn xp_of(c: &Character) -> u32 {
        c.profile.xp.unwrap_or_else(|| threshold(c.level()))
    }

    /// Кто копит опыт и повышает уровень: член отряда с классом. Фамильяр — нет (у него
    /// уровень 0, и порог «1 уровня» — 0 очков: ему открывалось повышение на любом отдыхе).
    pub(crate) fn earns_xp(c: &Character) -> bool {
        c.kind != crate::character::CharacterKind::Familiar && c.level() >= 1
    }

    /// Между сколькими делится опыт за противников: члены отряда с классом, фамильяры не в счёт
    /// (0.11.3: 7 500 за троллей и гидру разделили на шестерых вместе с квазитом Никиса).
    pub fn xp_sharers(&self) -> u32 {
        let n = self.party.iter().filter(|c| Self::earns_xp(c)).count();
        u32::try_from(n).unwrap_or(1).max(1)
    }

    fn level_up_block(&self, c: &Character) -> String {
        if !Self::earns_xp(c) {
            return "фамильяр не повышает уровень".into();
        }
        if c.level() >= MAX_LEVEL {
            return "20 уровень — наибольший".into();
        }
        match &self.campaign {
            // Отряд «Дома Стрэндж» повышается правками листа.
            None => String::new(),
            Some(campaign) => match campaign.heroes.iter().find(|h| h.id == c.id) {
                None => "лист не из мастера создания".into(),
                Some(_) => String::new(),
            },
        }
    }

    /// Можно ли повысить тот же класс мастером создания.
    fn wizard_level_up(&self, c: &Character) -> bool {
        self.campaign.as_ref().is_some_and(|campaign| {
            campaign.heroes.iter().any(|h| h.id == c.id && h.classes.len() == 1)
        })
    }

    /// Общие проверки повышения: открыто, порог опыта пройден. Возвращает (индекс, уровень, опыт).
    fn level_up_ready(&self, id: &str) -> Result<(usize, u32, u32), EngineError> {
        let index = self
            .party
            .iter()
            .position(|c| c.id == id)
            .ok_or_else(|| EngineError::Experience(format!("нет члена отряда {id}")))?;
        let c = &self.party[index];
        let block = self.level_up_block(c);
        if !block.is_empty() {
            return Err(EngineError::Experience(block));
        }
        if !self.level_up_open.contains(&c.id) {
            return Err(EngineError::Experience(
                "повышение открывается на длительном отдыхе после порога опыта".into(),
            ));
        }
        let level = c.level();
        let xp = Self::xp_of(c);
        if xp < threshold(level + 1) {
            return Err(EngineError::Experience(format!(
                "опыта {xp} меньше порога {} уровня ({})",
                level + 1,
                threshold(level + 1)
            )));
        }
        Ok((index, level, xp))
    }

    /// Повышение уровня в выбранном классе: тот же класс или новый (мультикласс).
    ///
    /// Лист из мастера создания дописывается и пересобирается ([`Session::level_up`]); лист
    /// «Дома Стрэндж» получает правки: уровень класса, максимум хитов, опыт до следующего
    /// уровня, умения и владения.
    pub fn level_up_class(&mut self, id: &str, gain: LevelGain) -> Result<String, EngineError> {
        let prepared = (|| {
            let class_id = gain.check()?;
            let (index, level, xp) = self.level_up_ready(id)?;
            let c = &self.party[index];
            let names: Vec<&str> = c.classes.iter().map(|cl| cl.class.as_str()).collect();
            let abilities = c.abilities;
            let multiclass = check_multiclass(&names, &gain.class, |a| abilities.get(a))?;
            Ok((class_id, index, level, xp, multiclass))
        })();
        let (class_id, index, level, xp, multiclass) = match prepared {
            Ok(v) => v,
            Err(e) => {
                return self.logged(
                    Err(e),
                    |_: &String| String::new(),
                    || "повышение уровня".into(),
                );
            }
        };
        let in_campaign = self
            .campaign
            .as_ref()
            .and_then(|campaign| campaign.heroes.iter().find(|h| h.id == id).cloned());
        if let Some(mut spec) = in_campaign {
            grow_spec(&mut spec, &gain, class_id);
            spec.draft = String::new();
            return self.level_up(spec);
        }
        let result = (|| {
            let old = self.party[index].clone();
            let mut hero = old.clone();
            let new_level = old
                .classes
                .iter()
                .find(|cl| class_id_of(&cl.class) == Some(class_id))
                .map_or(1, |cl| cl.level + 1);
            let con = hero.abilities.modifier(crate::character::Ability::Constitution);
            let gained = (gain.roll() as i32 + con).max(1) as u32 + gain.hp_bonus;
            let dice_total =
                old.profile.hit_dice.iter().find(|d| d.die == gain.hit_die).map_or(0, |d| d.total)
                    + 1;
            let mut edits = vec![
                SheetEdit::ClassLevel {
                    class: class_id.into(),
                    name: gain.class_name.trim().into(),
                    subclass: gain.subclass.clone().filter(|s| !s.trim().is_empty()),
                    level: new_level,
                    hit_die: gain.hit_die,
                    hit_dice_total: dice_total,
                    casting: gain.casting.clone(),
                },
                SheetEdit::Number {
                    field: "hp_max".into(),
                    value: i64::from(old.hit_points.max + gained),
                },
            ];
            if let Some(next) = next_threshold(level + 1) {
                edits.push(SheetEdit::Number { field: "xp_next".into(), value: i64::from(next) });
            }
            for f in &gain.features {
                edits.push(SheetEdit::Feature {
                    name: f.name.clone(),
                    source: f.source.clone(),
                    text: f.text.clone(),
                });
            }
            for ProficiencyLine { kind, text, .. } in &gain.proficiencies {
                edits.push(SheetEdit::Proficiency { kind: kind.clone(), text: text.clone() });
            }
            for edit in edits {
                hero.apply_sheet_edit(edit)?;
            }
            // Новая кость хитов — заполненной, прибавка хитов — и к текущим.
            if let Some(d) = hero.profile.hit_dice.iter_mut().find(|d| d.die == gain.hit_die) {
                d.current = (d.current + 1).min(d.total);
            }
            hero.hit_points.current = (old.hit_points.current + gained).min(hero.hit_points.max);
            hero.profile.xp = Some(xp);
            let name = gain.class_name.trim();
            let line = if multiclass {
                format!("{}: {} уровень — мультикласс, {name} 1", hero.name, level + 1)
            } else {
                format!("{}: {} уровень — {name} {new_level}", hero.name, level + 1)
            };
            self.party[index] = hero;
            self.level_up_open.retain(|x| x != id);
            Ok(line)
        })();
        self.logged(
            result,
            |line| format!("Повышение уровня — {line}"),
            || "повышение уровня".into(),
        )
    }

    /// Опыт отряда и журнал мастера.
    pub fn xp_status(&self) -> XpStatus {
        let members = self
            .party
            .iter()
            .filter(|c| Self::earns_xp(c))
            .map(|c| {
                let level = c.level();
                let xp = Self::xp_of(c);
                let xp_next = next_threshold(level);
                let ready = xp_next.is_some_and(|t| xp >= t);
                let reason = self.level_up_block(c);
                XpMember {
                    id: c.id.clone(),
                    name: c.name.clone(),
                    level,
                    xp,
                    xp_next,
                    ready,
                    open: ready && self.level_up_open.contains(&c.id),
                    can_level: reason.is_empty(),
                    wizard: self.wizard_level_up(c),
                    reason,
                }
            })
            .collect();
        XpStatus {
            notes: self.xp_log.clone(),
            pending: self.xp_log.iter().map(|n| n.xp).sum(),
            members,
        }
    }

    /// Пометка мастера в журнал опыта.
    pub fn note_xp(&mut self, text: &str, xp: u32) -> Result<usize, EngineError> {
        let result = (|| {
            let text = text.trim();
            if text.is_empty() {
                return Err(EngineError::Experience("пустая пометка опыта".into()));
            }
            // Та же пометка ходом позже другими словами (0.12.0, тест на Sonnet: «День 100: захват
            // Серого плаща» и следующим ходом «Захват Серого плаща: бой за бестиарием» — опыт за
            // один бой дважды).
            if let (Some(last), Some(turn)) = (self.xp_log.last(), self.last_xp_note_turn) {
                let words = |t: &str| -> Vec<String> {
                    t.to_lowercase()
                        .replace('ё', "е")
                        .split(|c: char| !c.is_alphabetic())
                        .filter(|w| w.chars().count() > 3)
                        .map(|w| w.chars().take(5).collect())
                        .collect()
                };
                let old = words(&last.text);
                let shared = words(text).iter().filter(|w| old.contains(w)).count();
                // Прежняя пометка целиком внутри новой — дописанный повтор в любой ход (0.12.0,
                // тест на Sonnet: «Засада под третьим пирсом: убийца и два головореза» и тремя
                // ходами позже она же с «…, маг в лиловом сдался»).
                let plain = |t: &str| -> String {
                    t.to_lowercase()
                        .replace('ё', "е")
                        .split(|c: char| !c.is_alphanumeric())
                        .filter(|w| !w.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ")
                };
                let (was, now) = (plain(&last.text), plain(text));
                let extended = was.chars().count() >= 12 && now.contains(&was);
                if extended
                    || (turn + 2 >= self.master_turn && turn != self.master_turn && shared >= 2)
                {
                    return Err(EngineError::Experience(format!(
                        "эта пометка уже в журнале: «{}» — повтор не пишу",
                        last.text
                    )));
                }
            }
            if self.xp_log.len() >= MAX_XP_NOTES {
                let merged: Vec<XpNote> = self.xp_log.drain(..2).collect();
                self.xp_log.insert(
                    0,
                    XpNote {
                        day: merged[0].day,
                        text: merged.iter().map(|n| n.text.as_str()).collect::<Vec<_>>().join("; "),
                        xp: merged.iter().map(|n| n.xp).sum(),
                    },
                );
            }
            self.xp_log.push(XpNote { day: self.scene.day, text: text.to_string(), xp });
            self.last_xp_note_turn = Some(self.master_turn);
            self.battle_unrewarded = false;
            Ok(self.xp_log.len())
        })();
        self.logged(
            result,
            // С числом: без него мастер на вопрос игрока «сколько опыта» считал по снимку
            // начала сцены и терял новую пометку (0.12.1, тест 11.12.2026).
            |n| format!("Пометка опыта: {} — {xp} каждому (в журнале {n})", text.trim()),
            || "пометка опыта".into(),
        )
    }

    /// Начисляет опыт каждому члену отряда (включая отсутствующих) и очищает журнал.
    pub fn award_xp(&mut self, each: u32, reason: &str) -> Result<XpAward, EngineError> {
        let result = (|| {
            // Журнал уже выплатил длительный отдых этого хода — то же начисление задвоило бы опыт.
            if let Some((turn, paid)) = self.rest_xp {
                if turn == self.master_turn && paid == each {
                    return Err(EngineError::Experience(format!(
                        "опыт за отдых уже начислен движком (+{paid} каждому) — повторно не начисляю"
                    )));
                }
            }
            if each == 0 {
                return Err(EngineError::Experience("опыт должен быть больше нуля".into()));
            }
            if each > 100_000 {
                return Err(EngineError::Experience(format!(
                    "{each} очков за раз — слишком много"
                )));
            }
            let pending: u32 = self.xp_log.iter().map(|n| n.xp).sum();
            let mut ready = Vec::new();
            for c in self.party.iter_mut().filter(|c| Self::earns_xp(c)) {
                let xp = Self::xp_of(c).saturating_add(each);
                c.profile.xp = Some(xp);
                c.profile.xp_next = next_threshold(c.level());
                // Правка опыта игроком заменена начислением.
                c.edits.retain(|e| {
                    !matches!(e, crate::sheet_edits::SheetEdit::Number { field, .. } if field == "xp" || field == "xp_next")
                });
                if c.profile.xp_next.is_some_and(|t| xp >= t) {
                    ready.push(c.name.clone());
                }
                if let Some(campaign) = self.campaign.as_mut() {
                    if let Some(spec) = campaign.heroes.iter_mut().find(|h| h.id == c.id) {
                        spec.xp = xp;
                    }
                }
            }
            // Начисление не меньше журнала — это выплата журнала; меньшее (награда за задание,
            // «начисли 10») журнал не трогает (0.11.2: «+10 вне игры» стёр 350 опыта пометок).
            if each >= pending {
                self.xp_log.clear();
            }
            Ok(XpAward { each, ready })
        })();
        let reason = reason.trim().to_string();
        self.logged(result, |a| award_line(a, &reason), || "начисление опыта".into())
    }

    /// Длительный отдых выплачивает журнал опыта (0.11.1): сумма пометок каждому. Возвращает
    /// строку начисления (как у команды мастера) или `None`, если журнал пуст.
    pub(crate) fn pay_xp_log(&mut self) -> Option<String> {
        let each: u32 = self.xp_log.iter().map(|n| n.xp).sum();
        if each == 0 {
            self.xp_log.clear();
            return None;
        }
        let days: Vec<u32> = self.xp_log.iter().map(|n| n.day).collect();
        let first = days.iter().min().copied().unwrap_or(self.scene.day);
        let last = days.iter().max().copied().unwrap_or(self.scene.day);
        let when = if first == last {
            format!("День {first}")
        } else {
            format!("Дни {first}–{last}")
        };
        let mut what: String =
            self.xp_log.iter().map(|n| n.text.trim()).collect::<Vec<_>>().join("; ");
        if what.chars().count() > 160 {
            what = what.chars().take(157).collect::<String>() + "…";
        }
        let reason = format!("{when}: {what}");
        self.rest_xp = None;
        let award = self.award_xp(each, &reason).ok()?;
        self.rest_xp = Some((self.master_turn, each));
        Some(award_line(&award, &reason))
    }

    /// Длительный отдых: тем, кто прошёл порог, открывается повышение уровня.
    pub(crate) fn open_level_ups(&mut self) {
        let ready: Vec<(String, String)> = self
            .party
            .iter()
            .filter(|c| Self::earns_xp(c))
            .filter(|c| next_threshold(c.level()).is_some_and(|t| Self::xp_of(c) >= t))
            .filter(|c| !self.level_up_open.contains(&c.id))
            .map(|c| (c.id.clone(), c.name.clone()))
            .collect();
        for (id, name) in ready {
            self.level_up_open.push(id);
            self.log(format!("{name}: можно повысить уровень"));
        }
    }

    /// Повышение уровня по листу нового уровня из мастера создания.
    ///
    /// Лист проверяется движком; всё, что менялось в игре (текущие хиты с прибавкой, ресурсы,
    /// подготовленные заклинания, состояния, кости хитов, снаряжение, правки), переносится.
    pub fn level_up(&mut self, mut spec: HeroSpec) -> Result<String, EngineError> {
        let result =
            (|| {
                let (index, level, xp) = self.level_up_ready(&spec.id)?;
                let old = &self.party[index];
                if spec.level() != level + 1 {
                    return Err(EngineError::Experience(format!(
                        "новый лист {} уровня, а должен быть {}",
                        spec.level(),
                        level + 1
                    )));
                }
                let campaign = self
                    .campaign
                    .as_ref()
                    .ok_or_else(|| EngineError::Experience("нет своей кампании".into()))?;
                let prev =
                    campaign.heroes.iter().find(|h| h.id == spec.id).cloned().ok_or_else(|| {
                        EngineError::Experience("лист не из мастера создания".into())
                    })?;
                if prev.classes.first().map(|c| &c.id) != spec.classes.first().map(|c| &c.id) {
                    return Err(EngineError::Experience("класс при повышении не меняется".into()));
                }
                if let Some(feat) = lost_feat(&prev, &spec) {
                    return Err(EngineError::Experience(format!(
                        "прежний талант «{feat}» при повышении не меняется"
                    )));
                }
                spec.kind = prev.kind;
                spec.xp = xp;
                spec.portrait =
                    if spec.portrait.is_empty() { prev.portrait.clone() } else { spec.portrait };

                let mut hero = build_hero(&spec, &old.location)?;
                let mut state = dynamic_state(old);
                // Прибавка максимума хитов приходит и к текущим.
                let gained = hero.hit_points.max.saturating_sub(old.hit_points.max);
                if let Some(hp) = state.hit_points.as_mut() {
                    hp.current = hp.current.saturating_add(gained);
                }
                // Новая кость хитов — заполненной.
                if let Some(profile) = state.profile.as_mut() {
                    for dice in &mut profile.hit_dice {
                        dice.current = dice.current.saturating_add(1);
                    }
                }
                // Прибавка ресурсов (новая ячейка, заряд) приходит заполненной, как хиты
                // (0.11.2: ячейка 2 круга 2/3 после повышения).
                if let Some(pools) = state.resources.as_mut() {
                    for pool in pools.iter_mut() {
                        let new_max =
                            hero.resources().iter().find(|r| r.id() == pool.id).map(|r| r.max());
                        let old_max =
                            old.resources().iter().find(|r| r.id() == pool.id).map(|r| r.max());
                        if let (Some(new), Some(was)) = (new_max, old_max) {
                            pool.current = pool.current.saturating_add(new.saturating_sub(was));
                        }
                    }
                }
                // Подготовленные заклинания — из нового листа: выбор мастера создания на этом
                // уровне (0.11.2: «Лечащее слово» терялось — переносился старый список).
                if let (Some(saved), Some(new)) =
                    (state.spellcasting.as_mut(), hero.spellcasting.as_ref())
                {
                    for k in &mut saved.casters {
                        if let Some(c) = new.casters.iter().find(|c| c.id == k.id) {
                            k.prepared = c.prepared.clone();
                        }
                    }
                }
                let mut report = Vec::new();
                apply_character(&mut hero, state, &mut report);
                hero.profile.xp = Some(xp);
                hero.profile.xp_next = next_threshold(level + 1);
                let name = hero.name.clone();
                self.party[index] = hero;
                if let Some(campaign) = self.campaign.as_mut() {
                    if let Some(h) = campaign.heroes.iter_mut().find(|h| h.id == spec.id) {
                        *h = spec;
                    }
                }
                self.level_up_open.retain(|id| id != &self.party[index].id);
                Ok(format!("{name}: {} уровень", level + 1))
            })();
        self.logged(
            result,
            |line| format!("Повышение уровня — {line}"),
            || "повышение уровня".into(),
        )
    }
}

/// Талант прежнего листа, которого нет в новом (повышение уровня, решение 23.11.2026): выбор
/// прошлых уровней не перевыбирается. Исключение — боевой стиль воина: по правилам 2024 года
/// его можно заменить на каждом уровне воина.
fn lost_feat(prev: &HeroSpec, next: &HeroSpec) -> Option<String> {
    let fighter = prev.classes.first().is_some_and(|c| c.id == "fighter");
    prev.features
        .iter()
        .filter(|f| f.source.starts_with("Талант:"))
        .filter(|f| !(fighter && f.source == "Талант: Боевой стиль"))
        .find(|f| !next.features.iter().any(|n| n.source == f.source && n.name == f.name))
        .map(|f| f.name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resource::RestKind;
    use crate::rng::Xoshiro256;
    use crate::session::Session;

    #[test]
    fn same_note_a_turn_later_is_a_repeat() {
        let mut s = Session::demo(Xoshiro256::from_seed(1));
        s.note_xp("День 100: захват Серого плаща", 200).unwrap();
        s.master_turn += 1;
        let err = s.note_xp("Захват Серого плаща: бой за бестиарием", 200).unwrap_err();
        assert!(err.to_string().contains("уже в журнале"), "{err}");
        // Другая пометка — пишется; та же — через несколько ходов — тоже (новый бой).
        s.note_xp("Разгадали шифр на карте", 100).unwrap();
        s.master_turn += 5;
        s.note_xp("Засада Серого плаща у лавки", 150).unwrap();
        assert_eq!(s.xp_status().notes.len(), 3);
        // Та же пометка с дописанным хвостом — повтор и через несколько ходов.
        s.master_turn += 3;
        let err = s.note_xp("Засада Серого плаща у лавки, маг сдался", 150).unwrap_err();
        assert!(err.to_string().contains("уже в журнале"), "{err}");
    }

    #[test]
    fn small_award_keeps_the_log() {
        let mut s = Session::demo(Xoshiro256::from_seed(1));
        s.note_xp("бой у арки", 150).unwrap();
        s.award_xp(10, "проверка").unwrap();
        assert_eq!(s.xp_status().pending, 150);
        s.award_xp(150, "журнал").unwrap();
        assert_eq!(s.xp_status().pending, 0);
    }

    #[test]
    fn award_reaches_everyone_and_clears_log() {
        let mut s = Session::demo(Xoshiro256::from_seed(1));
        s.note_xp("победа над стражами склепа", 300).unwrap();
        s.note_xp("разгадали загадку", 100).unwrap();
        assert_eq!(s.xp_status().pending, 400);
        let before: Vec<u32> = s.xp_status().members.iter().map(|m| m.xp).collect();
        s.award_xp(400, "склеп").unwrap();
        let st = s.xp_status();
        assert!(st.notes.is_empty());
        for (m, b) in st.members.iter().zip(before) {
            assert_eq!(m.xp, b + 400);
            // Отряд Стрэнджей повышается окном выбора класса, не мастером создания.
            assert!(m.can_level && !m.wizard);
        }
        assert!(s.award_xp(0, "").is_err());
    }

    #[test]
    fn long_rest_pays_the_xp_log_once() {
        let mut s = Session::demo(Xoshiro256::from_seed(3));
        let before = s.xp_status().members[0].xp;
        s.note_xp("бой с арбалетчиком у валунов", 100).unwrap();
        let (rest, xp) = s.master_rest(RestKind::Long);
        assert!(rest.iter().all(|l| !l.contains("Опыт")));
        assert!(xp.unwrap().starts_with("Опыт: +100 каждому (День "));
        assert_eq!(s.xp_status().members[0].xp, before + 100);
        assert!(s.xp_status().notes.is_empty());
        // Мастер в том же ходу шлёт то же начисление — отказ, опыт не задваивается.
        let again = s.award_xp(100, "День 21: бой").unwrap_err().to_string();
        assert!(again.contains("уже начислен"), "{again}");
        assert_eq!(s.xp_status().members[0].xp, before + 100);
        // Пустой журнал — отдых опыта не даёт.
        assert_eq!(s.take_rest(RestKind::Long).xp, None);
        // Короткий отдых журнал не трогает.
        s.note_xp("загадка", 50).unwrap();
        assert_eq!(s.take_rest(RestKind::Short).xp, None);
        assert_eq!(s.xp_status().pending, 50);
    }

    #[test]
    fn rest_payout_opens_level_up_on_the_same_rest() {
        let mut s = Session::demo(Xoshiro256::from_seed(4));
        let need = {
            let m = &s.xp_status().members[0];
            m.xp_next.unwrap() - m.xp
        };
        s.note_xp("победа", need).unwrap();
        let rest = s.take_rest(RestKind::Long);
        let line = rest.xp.unwrap();
        assert!(line.starts_with(&format!("Опыт: +{need} каждому (День ")), "{line}");
        assert!(s.xp_status().members[0].open);
    }

    #[test]
    fn familiar_earns_no_xp_and_never_levels() {
        let mut s = Session::demo(Xoshiro256::from_seed(1));
        s.award_xp(140, "День 98").unwrap();
        let yussach = s.party().iter().find(|c| c.id == "npc.yussach").unwrap();
        assert_eq!(yussach.profile.xp, None);
        assert!(s.xp_status().members.iter().all(|m| m.id != "npc.yussach"));
        // Порог «1 уровня» — 0 очков: раньше фамильяру открывалось повышение на любом отдыхе.
        s.master_rest(RestKind::Long);
        assert!(!s.level_up_open.contains(&"npc.yussach".to_string()));
        assert!(s.level_up_ready("npc.yussach").is_err());
    }

    #[test]
    fn long_rest_opens_level_up_after_threshold() {
        let mut s = Session::demo(Xoshiro256::from_seed(2));
        let id = s.xp_status().members[0].id.clone();
        let need = {
            let m = &s.xp_status().members[0];
            m.xp_next.unwrap() - m.xp
        };
        s.award_xp(need, "").unwrap();
        let m = s.xp_status().members.into_iter().find(|m| m.id == id).unwrap();
        assert!(m.ready && !m.open);
        s.take_rest(RestKind::Short);
        assert!(!s.xp_status().members[0].open);
        s.take_rest(RestKind::Long);
        assert!(s.xp_status().members[0].open);
    }

    #[test]
    fn own_hero_levels_up_keeping_game_state() {
        use crate::creation::tests::wizard_spec;
        use crate::master_ops::HpChange;
        use crate::recruit::tests::{at_level, own};
        let mut s = own(3);
        let id = s.party()[0].id.clone();
        s.change_hp(&id, HpChange::Damage(5)).unwrap();
        let before = s.party()[0].hit_points;
        // Без порога и отдыха — нельзя.
        assert!(s.level_up(at_level(wizard_spec(), 4)).is_err());
        let need = next_threshold(3).unwrap() - s.xp_status().members[0].xp;
        s.award_xp(need, "проба").unwrap();
        assert!(s.level_up(at_level(wizard_spec(), 4)).is_err(), "нужен длительный отдых");
        s.take_rest(RestKind::Long);
        s.change_hp(&id, HpChange::Damage(5)).unwrap();
        let rested = s.party()[0].hit_points;
        assert!(s.level_up(at_level(wizard_spec(), 5)).is_err(), "только на один уровень");
        s.level_up(at_level(wizard_spec(), 4)).unwrap();
        let hero = &s.party()[0];
        assert_eq!(hero.level(), 4);
        assert!(hero.hit_points.max > before.max);
        assert_eq!(hero.hit_points.current, rested.current + (hero.hit_points.max - rested.max));
        assert_eq!(hero.profile.xp, Some(next_threshold(3).unwrap()));
        assert_eq!(s.save_state().campaign.unwrap().heroes[0].classes[0].level, 4);
        assert!(!s.xp_status().members[0].open);
    }

    #[test]
    fn earlier_feats_stay_on_level_up() {
        use crate::creation::tests::wizard_spec;
        use crate::profile::Feature;
        let feat = |name: &str, slot: &str| Feature {
            name: name.into(),
            source: format!("Талант: {slot}"),
            text: String::new(),
            resource_id: None,
        };
        let mut prev = wizard_spec();
        prev.features.push(feat("Бдительный", "Разносторонность (человек)"));
        prev.features.push(feat("Оборона", "Боевой стиль"));
        let mut next = prev.clone();
        next.features.push(feat("Удачливый", "Улучшение характеристик (4 ур.)"));
        assert_eq!(lost_feat(&prev, &next), None);
        next.features.retain(|f| f.name != "Бдительный");
        next.features.push(feat("Крепкий", "Разносторонность (человек)"));
        assert_eq!(lost_feat(&prev, &next).as_deref(), Some("Бдительный"));
        // Боевой стиль меняет только воин.
        let mut styled = prev.clone();
        styled.features.retain(|f| f.name != "Оборона");
        styled.features.push(feat("Дуэлянт", "Боевой стиль"));
        let fighter = prev.classes.first().is_some_and(|c| c.id == "fighter");
        assert_eq!(lost_feat(&prev, &styled).is_none(), fighter);
    }

    #[test]
    fn xp_survives_save_round_trip() {
        let mut s = Session::demo(Xoshiro256::from_seed(3));
        s.note_xp("находка", 50).unwrap();
        let state = s.save_state();
        assert_eq!(state.xp_log.len(), 1);
    }
}
