//! Действия ИИ-мастера над состоянием: хиты, ресурсы, состояния, казна, инвентарь, сцена,
//! отдых и записи в базу знаний. Каждое действие проверяется движком и пишется в журнал;
//! ход мастера можно отменить целиком.

use crate::character::{Character, CharacterKind, HitPoints};
use crate::error::EngineError;
use crate::inventory::{InventoryView, NewItem};
use crate::knowledge::{CustomCard, KbOverride, MasterNote, NoteKind};
use crate::profile::SheetDetails;
use crate::resource::{ResourcePool, RestKind};
use crate::rng::DiceRng;
use crate::session::{Mood, Scene, Session};
use crate::sheet_edits::SheetProposal;
use crate::treasury::{Asset, AssetKind, Copper, EntrySource, Location, NewEntry, Treasury};

/// Места хранения «при себе», откуда платят, если мастер не назвал место: кошелёк, затем
/// Кольцо Теневого Хранилища (кампания «Дом Стрэндж»).
const ON_HAND: [&str; 2] = ["purse", "shadow_ring"];

/// Изменение хитов.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HpChange {
    /// Урон: сначала снимаются временные хиты.
    Damage(u32),
    /// Лечение до максимума.
    Heal(u32),
    /// Временные хиты: не складываются, остаётся большее значение.
    Temporary(u32),
    /// Снять временные хиты (начислены по ошибке).
    ClearTemporary,
}

/// Изменения сцены. `None` — без изменений.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SceneChange {
    pub day: Option<u32>,
    pub time: Option<String>,
    /// Сколько минут прошло: движок сам прибавляет к часам сцены (после полуночи — новый день).
    pub advance: Option<i64>,
    pub location: Option<String>,
    pub situation: Option<String>,
    pub mood: Option<Mood>,
}

/// Состояние, которое отменяется вместе с ходом мастера (генератор кубов не откатывается).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    scene: Scene,
    party: Vec<Character>,
    treasury: Treasury,
    engine_log: Vec<String>,
    notes: Vec<MasterNote>,
    next_note_id: u64,
    kb_overrides: Vec<KbOverride>,
    custom_cards: Vec<CustomCard>,
    proposals: Vec<SheetProposal>,
    next_proposal_id: u64,
    campaign: Option<crate::creation::Campaign>,
    xp_log: Vec<crate::experience::XpNote>,
    level_up_open: Vec<String>,
    combat: Option<crate::combat::Combat>,
    tasks: Vec<crate::tasks::CompanionTask>,
    initiative: Vec<(String, i64)>,
}

/// Отменяемый ход мастера.
#[derive(Debug, Clone)]
pub(crate) struct UndoPoint {
    before: Checkpoint,
    after: Checkpoint,
    actions: Vec<String>,
    /// Следы хода к его началу: отмена возвращает объявленный бросок (0.12.0, тест: повтор хода
    /// терял «d20: 5» атаки героя), спасбросок спутников и серию атак героя (урон лучей при
    /// повторе считался с модификатором один раз).
    start: crate::session::TurnStart,
    /// Номер отменяемого хода мастера: отмена возвращает счёт ходов, и повтор идёт тем же ходом
    /// (готовые атаки, серия лучей героя прошлого хода — 0.12.0, тест: урон двух лучей при повторе
    /// посчитан с модификатором один раз).
    turn: u64,
}

/// Что можно отменить.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoInfo {
    /// Действия хода мастера, которые будут отменены.
    pub actions: Vec<String>,
    /// Отмена ещё возможна: после хода состояние не менялось.
    pub available: bool,
}

fn normalize(s: &str) -> String {
    s.trim().to_lowercase().replace('ё', "е")
}

fn find_resource<'a>(
    c: &'a mut Character,
    query: &str,
) -> Result<&'a mut ResourcePool, EngineError> {
    let q = normalize(query);
    let index = c
        .resources
        .iter()
        .position(|r| r.id() == query.trim() || normalize(r.name()) == q)
        .or_else(|| {
            let mut partial =
                c.resources.iter().enumerate().filter(|(_, r)| normalize(r.name()).contains(&q));
            match (partial.next(), partial.next()) {
                (Some((i, _)), None) => Some(i),
                _ => None,
            }
        })
        .ok_or_else(|| EngineError::ResourceNotFound(query.to_string()))?;
    Ok(&mut c.resources[index])
}

fn hp_line(hp: HitPoints) -> String {
    if hp.temporary > 0 {
        format!("{}/{} (+{} врем.)", hp.current, hp.max, hp.temporary)
    } else {
        format!("{}/{}", hp.current, hp.max)
    }
}

impl Session {
    // ─────────────────────── отмена хода мастера ───────────────────────

    /// Снимок состояния перед ходом мастера.
    pub fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            scene: self.scene.clone(),
            party: self.party.clone(),
            treasury: self.treasury.clone(),
            engine_log: self.engine_log.clone(),
            notes: self.notes.clone(),
            next_note_id: self.next_note_id,
            kb_overrides: self.kb_overrides.clone(),
            custom_cards: self.custom_cards.clone(),
            proposals: self.proposals.clone(),
            next_proposal_id: self.next_proposal_id,
            campaign: self.campaign.clone(),
            xp_log: self.xp_log.clone(),
            level_up_open: self.level_up_open.clone(),
            combat: self.combat.clone(),
            tasks: self.tasks.clone(),
            initiative: self.initiative.clone(),
        }
    }

    fn restore(&mut self, c: Checkpoint) {
        self.scene = c.scene;
        self.party = c.party;
        self.treasury = c.treasury;
        self.engine_log = c.engine_log;
        self.notes = c.notes;
        self.next_note_id = c.next_note_id;
        self.kb_overrides = c.kb_overrides;
        self.custom_cards = c.custom_cards;
        self.proposals = c.proposals;
        self.next_proposal_id = c.next_proposal_id;
        self.campaign = c.campaign;
        self.xp_log = c.xp_log;
        self.level_up_open = c.level_up_open;
        self.combat = c.combat;
        self.tasks = c.tasks;
        self.initiative = c.initiative;
    }

    /// Начало хода мастера (0.11.1): запоминает состояние до бросков игрока и мастера, чтобы
    /// отмена хода откатила и их. Бросок героя, уже внесённый до сбоя связи, повтор запроса
    /// второй раз не вносит.
    pub fn mark_turn_start(&mut self) {
        self.turn_start = Some(self.checkpoint());
        self.turn_start_snapshot = self.turn_start_state();
    }

    fn turn_start_state(&self) -> crate::session::TurnStart {
        crate::session::TurnStart {
            expected: self.expected_roll.clone(),
            death_save_due: self.death_save_due,
            hero_series: self.hero_series.clone(),
            hero_last_attack: self.hero_last_attack,
            acted_since_hero: self.acted_since_hero.clone(),
        }
    }

    /// Точка отмены хода: начало хода, если оно отмечено, иначе — текущее состояние.
    pub fn take_turn_start(&mut self) -> Checkpoint {
        match self.turn_start.take() {
            Some(start) => start,
            None => {
                self.turn_start_snapshot = self.turn_start_state();
                self.checkpoint()
            }
        }
    }

    /// Все противники выбыли (без сознания, мертвы, бежали, сдались), а бой открыт — движок
    /// закрывает его сам (0.11.2, Haiku отметил сдачу, но combat end не прислал).
    fn close_finished_combat(&mut self) {
        use crate::combat::{FighterStatus, Side};
        let done = self.combat.as_ref().is_some_and(|c| {
            let mut foes = c.fighters.iter().filter(|f| f.side == Side::Foe).peekable();
            foes.peek().is_some() && foes.all(|f| f.status != FighterStatus::Active)
        });
        if done {
            let _ = self.end_combat("", Some("противников на ногах не осталось"));
        }
    }

    /// Бой закрыт, а мастер третий ход не оставил пометку опыта (0.11.2, Haiku дважды пропустил
    /// напоминание): пометку по бестиарию пишет движок — опыт противников, поделённый на отряд.
    fn reward_forgotten_battle(&mut self) {
        if !self.battle_unrewarded {
            return;
        }
        self.battle_unrewarded_turns = self.battle_unrewarded_turns.saturating_add(1);
        if self.battle_unrewarded_turns < 3 || self.combat_xp_hint == 0 {
            return;
        }
        let each = self.combat_xp_hint / self.xp_sharers();
        let label = match self.combat_xp_label.trim() {
            "" => "Бой".to_string(),
            l => l.to_string(),
        };
        let text = format!("{label} — по бестиарию (пометку записал движок)");
        if self.note_xp(&text, each).is_ok() {
            self.log(format!("Пометка опыта движком: {text}, по {each} на каждого"));
        }
    }

    /// Завершает ход мастера: если состояние изменилось, ход можно будет отменить.
    pub fn commit_master_turn(&mut self, before: Checkpoint, actions: Vec<String>) {
        // Сцена сменилась (новое место, день, сон, скачок времени), а сводку «СЕЙЧАС» в этом ходу
        // мастер не прислал или движок её не узнал — старая сводка тянула бы мастера в прошлое.
        let turn = self.master_turn;
        self.double_acted.clear();
        if !self.turn_out_of_game {
            self.note_acted_fighters(turn);
        }
        self.master_turn += 1;
        self.city = self.scene_city();
        self.turn_narration.clear();
        self.turn_story.clear();
        self.turn_written.clear();
        self.turn_start = None;
        // Вне игры (исправление места по просьбе игрока) сводку не трогаем: мир стоит.
        if self.scene_jump_turn == Some(turn)
            && self.now_turn != Some(turn)
            && !self.turn_out_of_game
        {
            self.scene.now.clear();
        }
        // Ответ вне игры («((…))»): время, счётчики, таймеры и бой стоят.
        if self.turn_out_of_game {
            self.turn_others_acted = false;
            self.tick_combat();
            self.initiative_noted = false;
            let after = self.checkpoint();
            self.undo = (after != before).then(|| {
                Box::new(UndoPoint {
                    before,
                    after,
                    actions,
                    start: self.turn_start_snapshot.clone(),
                    turn,
                })
            });
            return;
        }
        self.turns_since_time += 1;
        self.opening_turns = self.opening_turns.saturating_sub(1);
        self.age_deaths();
        self.close_finished_combat();
        self.tick_combat();
        self.cool_down_battle();
        // Бой кончился (победой, бегством, переговорами) — нужна пометка опыта.
        if self.scene.mood == Mood::Battle {
            self.battle_seen = true;
        } else if self.battle_seen {
            self.battle_seen = false;
            // Пометка опыта уже в этом ходу (бой закрыт и отмечен одним ответом) — не забыта
            // (0.12.0, тест на Sonnet: «Бой в склепе…» мастера и через три хода «Бой (Собор…) —
            // по бестиарию (пометку записал движок)» — опыт за бой дважды).
            if self.last_xp_note_turn != Some(turn) {
                self.battle_unrewarded = true;
                self.battle_unrewarded_turns = 0;
            }
        }
        self.reward_forgotten_battle();
        self.age_due_timers();
        self.age_met_unknown();
        // Бой кончился — очередь инициативы больше не нужна.
        if self.scene.mood != Mood::Battle && !self.initiative_noted && self.combat.is_none() {
            self.initiative.clear();
        }
        self.initiative_noted = false;
        let after = self.checkpoint();
        let today = self.scene.day;
        let day_note = |c: &Checkpoint| {
            c.notes
                .iter()
                .find(|n| n.kind == NoteKind::Day && n.day == today)
                .map(|n| n.text.clone())
        };
        if day_note(&after).is_some() && day_note(&after) != day_note(&before) {
            self.turns_since_chronicle = 0;
        } else {
            self.turns_since_chronicle += 1;
        }
        if after.notes != before.notes || after.custom_cards != before.custom_cards {
            self.turns_without_notes = 0;
        } else {
            self.turns_without_notes += 1;
        }
        // Отменяется только последний ход мастера: ход без изменений убирает точку отмены.
        self.undo = (after != before).then(|| {
            Box::new(UndoPoint {
                before,
                after,
                actions,
                start: self.turn_start_snapshot.clone(),
                turn,
            })
        });
    }

    /// Дописывает к последнему ходу мастера исправленные команды (повтор после отказов движка):
    /// отмена хода откатывает и их. `before` — состояние до исправленных команд.
    pub fn extend_master_turn(&mut self, before: Checkpoint, actions: Vec<String>) {
        let after = self.checkpoint();
        if after.notes != before.notes || after.custom_cards != before.custom_cards {
            self.turns_without_notes = 0;
        }
        match self.undo.as_mut() {
            Some(point) if point.after == before => {
                point.after = after;
                point.actions.extend(actions);
            }
            _ => {
                if after != before {
                    self.undo = Some(Box::new(UndoPoint {
                        before,
                        after,
                        actions,
                        start: self.turn_start_snapshot.clone(),
                        turn: self.master_turn.saturating_sub(1),
                    }));
                }
            }
        }
    }

    /// Последний отменяемый ход мастера.
    pub fn master_undo_info(&self) -> Option<UndoInfo> {
        self.undo.as_ref().map(|u| UndoInfo {
            actions: u.actions.clone(),
            available: u.after == self.checkpoint(),
        })
    }

    /// Отменяет последний ход мастера. Если после него что-то менялось (игрок потратил
    /// ячейку, записал в казну), отмена отклоняется, чтобы не стереть чужие изменения.
    pub fn undo_master_turn(&mut self) -> Result<Vec<String>, EngineError> {
        let point = self.undo.take().ok_or(EngineError::NothingToUndo)?;
        if point.after != self.checkpoint() {
            self.undo = Some(point);
            return Err(EngineError::UndoStale);
        }
        let actions = point.actions;
        self.restore(point.before);
        self.expected_roll = point.start.expected;
        self.hero_series = point.start.hero_series;
        self.hero_last_attack = point.start.hero_last_attack;
        self.acted_since_hero = point.start.acted_since_hero;
        self.double_acted.clear();
        // Повтор — тем же ходом: счёт ходов назад, следы отменённого хода снимаются.
        let turn = point.turn;
        self.master_turn = turn;
        self.death_save_due = point.start.death_save_due;
        self.hero_roll_applied = None;
        if self.rest_xp.is_some_and(|(t, _)| t == turn) {
            self.rest_xp = None;
        }
        if self.scene_jump_turn == Some(turn) {
            self.scene_jump_turn = None;
        }
        if self.now_turn == Some(turn) {
            self.now_turn = None;
        }
        // Готовые атаки отменённого хода остаются на повтор (переспрос, «Повторить ход»): те же
        // броски, метки снова свободны (0.12.0, тест: при повторе бандиты бросали заново).
        if let Some(p) = self.prepared.as_mut().filter(|p| p.turn == turn) {
            for f in &mut p.fighters {
                f.waited = false;
                for slot in &mut f.slots {
                    slot.used = false;
                }
            }
        }
        self.log(format!("Отменён ход мастера: действий — {}", actions.len()));
        Ok(actions)
    }

    // ─────────────────────────── лист персонажа ───────────────────────────

    /// Полный лист персонажа.
    pub fn details(&self, id: &str) -> Result<SheetDetails, EngineError> {
        self.viewed(id, Character::details)
    }

    /// Инвентарь персонажа по местам хранения.
    pub fn inventory(&self, id: &str) -> Result<InventoryView, EngineError> {
        self.viewed(id, |c| c.inventory_view(&self.treasury))
    }

    /// Урон, лечение или временные хиты.
    pub fn change_hp(&mut self, id: &str, change: HpChange) -> Result<HitPoints, EngineError> {
        if matches!(change, HpChange::Damage(n) if n > 0) {
            // Пока кто-то получает урон, бой точно идёт.
            self.turn_damage = true;
        }
        let in_combat = self.combat.is_some();
        let c = self.character_mut(id)?;
        let name = c.name.clone();
        let was_down = c.hit_points.current == 0;
        // Мёртвого не лечат и не ранят (0.11.3): воскрешение — не лечение.
        if c.is_dead() && matches!(change, HpChange::Damage(_) | HpChange::Heal(_)) {
            return Err(EngineError::Combat(format!("{name} мёртв — хиты не меняются")));
        }
        let result = (|| {
            let hp = &mut c.hit_points;
            let text = match change {
                HpChange::Damage(0) | HpChange::Heal(0) => return Err(EngineError::ZeroAmount),
                HpChange::Damage(n) => {
                    let absorbed = n.min(hp.temporary);
                    hp.temporary -= absorbed;
                    hp.current = hp.current.saturating_sub(n - absorbed);
                    // 0 хитов — «Без сознания» в листе (0.11.2: мастер не всегда отмечал).
                    if hp.current == 0
                        && !was_down
                        && !c
                            .profile
                            .conditions
                            .iter()
                            .any(|x| x.to_lowercase().contains("без сознания"))
                    {
                        c.profile.conditions.push("Без сознания".into());
                        // Без сознания — и лежит (2024): после подъёма атаки с помехой, пока
                        // не встанет (0.13.0).
                        if !c.profile.conditions.iter().any(|x| x == "Лежит ничком") {
                            c.profile.conditions.push("Лежит ничком".into());
                        }
                    }
                    // Урон на 0 хитов — провал спасброска от смерти (0.11.2).
                    if was_down && n > absorbed {
                        c.profile.death_failures = (c.profile.death_failures + 1).min(3);
                        c.profile.conditions.retain(|x| !x.to_lowercase().starts_with("стабил"));
                        let dead = if c.profile.death_failures >= 3 {
                            mark_dead(&mut c.profile);
                            " — три провала: мёртв"
                        } else {
                            ""
                        };
                        return Ok((
                            c.hit_points,
                            format!(
                                "урон {n} на 0 хитов — провал спасброска от смерти ({}){dead}",
                                death_line(&c.profile)
                            ),
                        ));
                    }
                    format!("урон {n}")
                }
                HpChange::Heal(n) => {
                    hp.current = (hp.current + n).min(hp.max);
                    // Лечение поднимает с 0 хитов: счёт спасбросков от смерти сброшен, герой в
                    // сознании.
                    if was_down {
                        c.profile.death_successes = 0;
                        c.profile.death_failures = 0;
                        c.profile.conditions.retain(|x| {
                            let x = x.to_lowercase();
                            !x.contains("без сознания")
                                && !x.starts_with("стабил")
                                // Вне боя поднятый встаёт сам.
                                && !(!in_combat && x.starts_with("лежит"))
                        });
                    }
                    format!("лечение {n}")
                }
                HpChange::Temporary(n) => {
                    hp.temporary = hp.temporary.max(n);
                    format!("временные хиты {n}")
                }
                HpChange::ClearTemporary => {
                    hp.temporary = 0;
                    "временные хиты сняты".to_string()
                }
            };
            Ok((*hp, text))
        })();
        let result = self.logged(
            result,
            |(hp, text)| {
                let down = if text.ends_with("мёртв") {
                    ""
                } else if hp.current == 0 {
                    " — без сознания"
                } else {
                    ""
                };
                format!("{name}: {text} → хиты {}{down}", hp_line(*hp))
            },
            || format!("хиты, {name}"),
        );
        self.sync_party_fighter(id);
        result.map(|(hp, _)| hp)
    }

    /// Участник боя из отряда — по листу: 0 хитов — «без сознания», мёртв — «мёртв»,
    /// поднялся — снова в бою (0.11.3: Йост на 0 хитов оставался «в бою»).
    pub(crate) fn sync_party_fighter(&mut self, id: &str) {
        let Ok(c) = self.character(id) else { return };
        let status = if c.is_dead() {
            crate::combat::FighterStatus::Dead
        } else if c.hit_points.current == 0 {
            crate::combat::FighterStatus::Down
        } else {
            crate::combat::FighterStatus::Active
        };
        if let Some(combat) = self.combat.as_mut() {
            for f in combat.fighters.iter_mut().filter(|f| f.party_id == id) {
                if matches!(
                    f.status,
                    crate::combat::FighterStatus::Active
                        | crate::combat::FighterStatus::Down
                        | crate::combat::FighterStatus::Dead
                ) {
                    f.status = status;
                }
            }
        }
    }

    /// Лишний провал спасброска от смерти: крит по лежащему на 0 хитов (0.11.3) — два провала,
    /// один уже дал урон.
    pub fn death_failure(&mut self, id: &str) -> Result<String, EngineError> {
        let c = self.character_mut(id)?;
        if c.hit_points.current > 0 || c.is_dead() {
            return Err(EngineError::Combat(format!("{}: провал спасброска не нужен", c.name)));
        }
        c.profile.death_failures = (c.profile.death_failures + 1).min(3);
        let mut line =
            format!("{}: крит по лежащему — второй провал ({})", c.name, death_line(&c.profile));
        if c.profile.death_failures >= 3 {
            mark_dead(&mut c.profile);
            line.push_str(" — три провала: мёртв");
        }
        self.log(line.clone());
        self.sync_party_fighter(id);
        Ok(line)
    }

    /// Спасброски от смерти спутников на 0 хитов в бою бросает движок (решение владельца
    /// 09.12.2026): по одному в начале хода мастера. Строки — мастеру и в чат.
    pub fn companion_death_saves(&mut self) -> Vec<String> {
        // Один спасбросок за раунд (0.12.0, тест: Корвус набрал два успеха за один ход героя —
        // заявка атаки и бросок атаки — два запроса, два спасброска).
        let due = std::mem::take(&mut self.death_save_due);
        if self.combat.is_none() || !due {
            return Vec::new();
        }
        let in_fight: Vec<String> = self
            .combat
            .iter()
            .flat_map(|c| c.fighters.iter())
            .map(|f| f.party_id.clone())
            .filter(|id| !id.is_empty())
            .collect();
        let ids: Vec<String> = self
            .party
            .iter()
            .filter(|c| c.kind == CharacterKind::Companion)
            .filter(|c| in_fight.contains(&c.id))
            .filter(|c| c.hit_points.current == 0 && !c.is_dead() && !c.is_stable())
            .map(|c| c.id.clone())
            .collect();
        let mut out = Vec::new();
        for id in ids {
            let natural = i64::from(crate::rng::DiceRng::roll_die(&mut self.rng, 20));
            if let Ok(line) = self.death_save(&id, natural) {
                out.push(format!("{line} (бросил движок)"));
            }
        }
        out
    }

    /// Спасбросок от смерти героя или спутника на 0 хитов (0.11.2): `natural` — значение d20.
    /// 10+ — успех, ниже — провал; 1 — два провала; 20 — 1 хит и в сознании. Три успеха —
    /// стабилен, три провала — смерть (мастеру строка, решает он).
    pub fn death_save(&mut self, id: &str, natural: i64) -> Result<String, EngineError> {
        let c = self.character_mut(id)?;
        // Истощение 2024 уменьшает и спасбросок от смерти (тест d20); 20 и 1 — по кубу (0.11.2).
        let penalty = i64::from(c.exhaustion_penalty());
        if c.hit_points.current > 0 {
            return Err(EngineError::Combat(format!(
                "{}: хиты {} — спасбросок от смерти не нужен",
                c.name, c.hit_points.current
            )));
        }
        if c.is_dead() {
            return Err(EngineError::Combat(format!("{} мёртв — спасбросков нет", c.name)));
        }
        if c.is_stable() {
            return Err(EngineError::Combat(format!(
                "{} стабилен — спасбросков от смерти больше нет",
                c.name
            )));
        }
        let p = &mut c.profile;
        let outcome = match natural {
            20 => {
                c.hit_points.current = 1;
                p.death_successes = 0;
                p.death_failures = 0;
                p.conditions.retain(|x| {
                    let x = x.to_lowercase();
                    !x.contains("без сознания") && !x.starts_with("стабил")
                });
                "натуральная 20 — 1 хит, в сознании".to_string()
            }
            1 => {
                p.death_failures = (p.death_failures + 2).min(3);
                "натуральная 1 — два провала".to_string()
            }
            n if n - penalty >= 10 => {
                p.death_successes = (p.death_successes + 1).min(3);
                format!("{} — успех", total_text(n, penalty))
            }
            n => {
                p.death_failures = (p.death_failures + 1).min(3);
                format!("{} — провал", total_text(n, penalty))
            }
        };
        let mut line = format!("{}: спасбросок от смерти {outcome}", c.name);
        if c.hit_points.current == 0 {
            line.push_str(&format!(" ({})", death_line(&c.profile)));
            if c.profile.death_successes >= 3 {
                c.profile.death_successes = 0;
                c.profile.death_failures = 0;
                c.profile.conditions.push("Стабилен".into());
                line.push_str(" — стабилен: без сознания, но больше не бросает");
            } else if c.profile.death_failures >= 3 {
                mark_dead(&mut c.profile);
                line.push_str(" — три провала: мёртв");
            }
        }
        self.log(line.clone());
        self.sync_party_fighter(id);
        Ok(line)
    }

    /// Кости хитов на коротком отдыхе по броску игрока (0.11.2: мастер лечил словами, а кости
    /// не тратились): `count` костей `die` (0 — с любым запасом) уходят, хиты растут на `total`
    /// (кубы + ТЕЛ к каждой, не меньше 0). Костей меньше, чем брошено, — отказ (0.11.3: «2d8» на
    /// коротком отдыхе списали одну кость).
    pub fn spend_hit_die(
        &mut self,
        id: &str,
        die: u32,
        count: u32,
        total: i64,
    ) -> Result<String, EngineError> {
        let c = self.character_mut(id)?;
        let name = c.name.clone();
        let count = count.max(1);
        let fits = |d: &crate::profile::HitDice| die == 0 || d.die == die;
        let have: u32 = c.profile.hit_dice.iter().filter(|d| fits(d)).map(|d| d.current).sum();
        if have < count {
            return Err(EngineError::Combat(if have == 0 {
                format!("у {name} не осталось костей хитов")
            } else {
                format!("у {name} осталось костей хитов: {have}, а брошено {count}")
            }));
        }
        let mut left = count;
        for d in c.profile.hit_dice.iter_mut().filter(|d| fits(d)) {
            let take = d.current.min(left);
            d.current -= take;
            left -= take;
        }
        let rest = c
            .profile
            .hit_dice
            .iter()
            .map(|d| format!("{}/{} d{}", d.current, d.total, d.die))
            .collect::<Vec<_>>()
            .join(", ");
        let heal = u32::try_from(total.max(0)).unwrap_or(0);
        let hp = &mut c.hit_points;
        let was_down = hp.current == 0;
        hp.current = (hp.current + heal).min(hp.max);
        if was_down && heal > 0 {
            c.profile.death_successes = 0;
            c.profile.death_failures = 0;
        }
        let spent = if count > 1 {
            format!("кости хитов ({count})")
        } else {
            "кость хитов".into()
        };
        let line = format!(
            "{name}: {spent} — лечение {heal} → хиты {}, костей хитов {rest}",
            hp_line(c.hit_points)
        );
        self.log(line.clone());
        Ok(line)
    }

    /// Трата (`delta` < 0) или восстановление (`delta` > 0) ресурса по ID или названию.
    pub fn adjust_resource(
        &mut self,
        id: &str,
        resource: &str,
        delta: i32,
    ) -> Result<ResourcePool, EngineError> {
        let c = self.character_mut(id)?;
        let name = c.name.clone();
        let result = find_resource(c, resource).and_then(|pool| {
            match delta {
                0 => return Err(EngineError::ZeroAmount),
                d if d < 0 => pool.spend(d.unsigned_abs())?,
                d => pool.restore(d.unsigned_abs())?,
            };
            Ok(pool.clone())
        });
        let verb = if delta < 0 { "потрачено" } else { "восстановлено" };
        self.logged(
            result,
            |p| {
                format!(
                    "{name}: {} — {verb} {}, {}/{}",
                    p.name(),
                    delta.abs(),
                    p.current(),
                    p.max()
                )
            },
            || format!("ресурс «{resource}», {name}"),
        )
    }

    /// Добавляет или снимает состояние.
    pub fn set_condition(
        &mut self,
        id: &str,
        condition: &str,
        active: bool,
    ) -> Result<Vec<String>, EngineError> {
        let c = self.character_mut(id)?;
        let name = c.name.clone();
        let result = c.set_condition(condition, active);
        self.logged(result, Clone::clone, || format!("состояние, {name}"))?;
        Ok(self.character(id)?.profile.conditions.clone())
    }

    // ───────────────────────────── инвентарь ─────────────────────────────

    /// Добавляет предмет в контейнер (по ID или названию; пусто — «При себе»).
    pub fn add_item(
        &mut self,
        id: &str,
        name: &str,
        quantity: u32,
        container: Option<&str>,
        category: &str,
        notes: &str,
    ) -> Result<String, EngineError> {
        let c = self.character_mut(id)?;
        let who = c.name.clone();
        let result = (|| {
            let target = match container {
                Some(q) if !q.trim().is_empty() => c.inventory.find_container(q)?.clone(),
                _ => c
                    .inventory
                    .containers
                    .first()
                    .cloned()
                    .ok_or_else(|| EngineError::UnknownContainer("При себе".into()))?,
            };
            c.inventory.add(NewItem {
                name: name.to_string(),
                quantity,
                container: target.id.clone(),
                category: category.to_string(),
                notes: notes.to_string(),
            })?;
            Ok(target.name)
        })();
        self.logged(
            result,
            |place| format!("{who}: получен предмет «{}» ×{quantity} → {place}", name.trim()),
            || format!("предмет «{name}», {who}"),
        )
    }

    /// Убирает предмет (израсходован, отдан, потерян).
    pub fn remove_item(&mut self, id: &str, item: &str, quantity: u32) -> Result<u32, EngineError> {
        let c = self.character_mut(id)?;
        let who = c.name.clone();
        let result = c.inventory.find_item(item).map(|i| (i.id.clone(), i.name.clone())).and_then(
            |(item_id, item_name)| Ok((c.inventory.remove(&item_id, quantity)?, item_name)),
        );
        self.logged(
            result,
            |(left, item_name)| {
                format!("{who}: убран предмет «{item_name}» ×{quantity}, осталось {left}")
            },
            || format!("предмет «{item}», {who}"),
        )
        .map(|(left, _)| left)
    }

    /// Перекладывает предмет в другой контейнер.
    pub fn move_item(
        &mut self,
        id: &str,
        item: &str,
        quantity: u32,
        to: &str,
    ) -> Result<(), EngineError> {
        let c = self.character_mut(id)?;
        let who = c.name.clone();
        let result = (|| {
            let found = c.inventory.find_item(item)?.clone();
            let target = c.inventory.find_container(to)?.clone();
            let quantity = if quantity == 0 { found.quantity } else { quantity };
            c.inventory.move_item(&found.id, quantity, &target.id)?;
            Ok(format!("{who}: «{}» ×{quantity} → {}", found.name, target.name))
        })();
        self.logged(result, Clone::clone, || format!("перенос «{item}», {who}")).map(|_| ())
    }

    // ─────────────────────────────── казна ───────────────────────────────

    /// Приход (`quantity` > 0) или расход ценности в месте хранения казны.
    pub fn master_treasury_entry(
        &mut self,
        asset: &str,
        location: &str,
        quantity: i64,
        reason: &str,
    ) -> Result<u64, EngineError> {
        let result = (|| {
            let asset = self.treasury.ensure_coin(asset)?.clone();
            let place = self.treasury.find_location(location)?.clone();
            let id = self.treasury.record(NewEntry {
                day: self.scene.day,
                time: self.scene.time.clone(),
                asset_id: asset.id.clone(),
                location_id: place.id.clone(),
                quantity,
                reason: reason.trim().to_string(),
                source: EntrySource::Master,
            })?;
            Ok((id, asset.name, place.name))
        })();
        self.logged(
            result,
            |(_, a, p)| {
                let sign = if quantity > 0 { "+" } else { "" };
                format!("Казна: {a} {sign}{quantity} ({p}) — {}", reason.trim())
            },
            || format!("казна, «{asset}»"),
        )
        .map(|(id, _, _)| id)
    }

    /// Сводку «СЕЙЧАС» мастер прислал в последнем завершённом ходу (её можно сверять со сценой).
    pub fn scene_now_from_last_turn(&self) -> bool {
        self.master_turn > 0 && self.now_turn == Some(self.master_turn - 1)
    }

    /// Живая сводка «что сейчас»: мастер обновляет её каждый ход, игрок может поправить руками.
    /// Пустой текст очищает сводку.
    pub fn set_scene_now(&mut self, text: &str) {
        self.now_turn = Some(self.master_turn);
        let text = text.trim();
        let short: Vec<&str> =
            text.lines().map(str::trim).filter(|l| !l.is_empty()).take(6).collect();
        self.scene.now = short.join("\n");
    }

    /// Покупка со сдачей: движок сам подбирает монеты и возвращает сдачу.
    ///
    /// Мастер называет вещь, цену («1 см», «2 зм 5 см») и, если нужно, место хранения (без места —
    /// кошелёк, а если там не хватает — Кольцо Теневого Хранилища). Движок списывает
    /// монеты, начиная с мелких; если мелочи не хватает, платит монетой покрупнее и записывает
    /// сдачу золотом, серебром и медью.
    pub fn master_buy(
        &mut self,
        what: &str,
        price: &str,
        location: &str,
    ) -> Result<String, EngineError> {
        let result = (|| {
            let cost = crate::treasury::parse_price(price)
                .ok_or_else(|| EngineError::UnknownAsset(format!("цена «{price}»")))?;
            let place = self.purchase_location(location, cost)?;
            let coins = self.treasury.coins_at(&place.id);
            let purse: Copper = coins.iter().map(|(.., value, qty)| value * qty).sum();
            if purse < cost {
                return Err(EngineError::InsufficientFunds {
                    asset: "монеты".into(),
                    location: place.name.clone(),
                    held: purse,
                    requested: cost,
                });
            }
            // Платим как в жизни: сначала крупные монеты, мелочь добивает остаток.
            let mut left = cost;
            let mut paid: Vec<(String, String, Copper, i64)> = Vec::new();
            for (id, name, value, qty) in coins.iter().rev() {
                let take = (left / value).min(*qty);
                if take > 0 {
                    paid.push((id.clone(), name.clone(), *value, take));
                    left -= take * value;
                }
            }
            if left > 0 {
                // Мелочь кончилась — доплачиваем самой мелкой из оставшихся монет.
                let spare = coins
                    .iter()
                    .find(|(id, _, value, qty)| {
                        *value > left
                            && *qty > paid.iter().find(|(p, ..)| p == id).map_or(0, |(.., n)| *n)
                    })
                    .ok_or_else(|| EngineError::InsufficientFunds {
                        asset: "монеты".into(),
                        location: place.name.clone(),
                        held: purse,
                        requested: cost,
                    })?
                    .clone();
                match paid.iter_mut().find(|(id, ..)| *id == spare.0) {
                    Some((.., count)) => *count += 1,
                    None => paid.push((spare.0, spare.1, spare.2, 1)),
                }
                left -= spare.2;
            }
            let change = -left;
            let reason = format!("Покупка: {}", what.trim());
            let mut given: Vec<String> = Vec::new();
            for (id, name, value, count) in &paid {
                self.treasury.record(NewEntry {
                    day: self.scene.day,
                    time: self.scene.time.clone(),
                    asset_id: id.clone(),
                    location_id: place.id.clone(),
                    quantity: -count,
                    reason: reason.clone(),
                    source: EntrySource::Master,
                })?;
                given.push(format!("{} × {count}", short_coin(name, *value)));
            }
            // Сдача — золотом, серебром и медью.
            let mut back: Vec<String> = Vec::new();
            let mut rest = change;
            for id in ["gp", "sp", "cp"] {
                let coin = crate::treasury::COINS.iter().find(|c| c.id == id).expect("монета");
                let count = rest / coin.unit_value;
                if count == 0 {
                    continue;
                }
                rest -= count * coin.unit_value;
                self.treasury.ensure_coin(id)?;
                self.treasury.record(NewEntry {
                    day: self.scene.day,
                    time: self.scene.time.clone(),
                    asset_id: id.to_string(),
                    location_id: place.id.clone(),
                    quantity: count,
                    reason: format!("Сдача: {}", what.trim()),
                    source: EntrySource::Master,
                })?;
                back.push(format!("{} × {count}", short_coin(coin.name, coin.unit_value)));
            }
            let mut line = format!("{} за {}", what.trim(), price_text(cost));
            line.push_str(&format!(" — отдано {}", given.join(", ")));
            if !back.is_empty() {
                line.push_str(&format!(", сдача {}", back.join(", ")));
            }
            line.push_str(&format!(" ({})", place.name));
            Ok(line)
        })();
        self.logged(result, |line| format!("Покупка: {line}"), || format!("покупка «{what}»"))
    }

    /// Покупка по прайсу кнопкой игрока (0.13.0, решение владельца 11.12.2026): цена — из строки
    /// товара в ответе мастера, `quantity` штук. Деньги — из того, что при себе (как `buy` без
    /// места), предмет — в «При себе» героя, оружие — в атаки листа. Мастер видит покупку в
    /// «[ЖУРНАЛ ДВИЖКА]» следующего хода. Возвращает строки для чата.
    pub fn player_buy(
        &mut self,
        item: &str,
        unit_price: &str,
        quantity: u32,
    ) -> Result<Vec<String>, EngineError> {
        let item = item.trim();
        if item.is_empty() {
            return Err(EngineError::Purchase("товар без названия".into()));
        }
        if self.combat().is_some() {
            return Err(EngineError::Purchase("идёт бой — покупка заявкой мастеру".into()));
        }
        let quantity = quantity.max(1);
        let unit = crate::treasury::parse_price(unit_price)
            .filter(|c| *c > 0)
            .ok_or_else(|| EngineError::Purchase(format!("непонятная цена «{unit_price}»")))?;
        let hero = self
            .party
            .iter()
            .find(|c| c.kind == CharacterKind::Player)
            .map(|c| c.id.clone())
            .ok_or_else(|| EngineError::CharacterNotFound("персонаж игрока".into()))?;
        let total = price_text(unit * Copper::from(quantity));
        let what = if quantity > 1 { format!("{item} ×{quantity}") } else { item.to_string() };
        let paid = self.master_buy(&what, &total, "")?;
        self.add_item(&hero, item, quantity, None, "", "")?;
        let mut lines = vec![format!("Куплено по прайсу: {paid}")];
        // Мастеру — что покупка уже проведена: не повторять её командами.
        self.log(format!(
            "Игрок купил кнопкой по твоему прайсу: {paid} — оплачено и лежит «При себе», buy и item не присылай"
        ));
        lines.extend(self.weapon_attack_for_item(&hero, item).unwrap_or_default());
        Ok(lines)
    }

    /// Откуда платить. Место названо — оно. Не названо («», «auto») — первое из мест «при себе»
    /// (кошелёк, затем Кольцо Теневого Хранилища), где монет хватает на покупку; если не хватает
    /// нигде — кошелёк (покупка не пройдёт с понятной ошибкой).
    fn purchase_location(&self, location: &str, cost: Copper) -> Result<Location, EngineError> {
        let query = location.trim();
        if !query.is_empty() && !query.eq_ignore_ascii_case("auto") {
            return Ok(self.treasury.find_location(query)?.clone());
        }
        let on_hand: Vec<&Location> = ON_HAND
            .iter()
            .filter_map(|id| self.treasury.locations().iter().find(|l| l.id == *id))
            .collect();
        let money = |place: &Location| -> Copper {
            self.treasury.coins_at(&place.id).iter().map(|(.., value, qty)| value * qty).sum()
        };
        on_hand
            .iter()
            .find(|place| money(place) >= cost)
            .or_else(|| on_hand.first())
            .map(|place| (*place).clone())
            .or_else(|| self.treasury.locations().first().cloned())
            .ok_or_else(|| EngineError::UnknownLocation("место хранения".into()))
    }

    /// Перемещение ценности между местами хранения.
    pub fn master_treasury_transfer(
        &mut self,
        asset: &str,
        quantity: i64,
        from: &str,
        to: &str,
        reason: &str,
    ) -> Result<u64, EngineError> {
        let result = (|| {
            let asset = self.treasury.find_asset(asset)?.clone();
            let src = self.treasury.find_location(from)?.clone();
            let dst = self.treasury.find_location(to)?.clone();
            let id = self.treasury.transfer(
                self.scene.day,
                self.scene.time.clone(),
                &asset.id,
                quantity,
                &src.id,
                &dst.id,
                reason.trim(),
                EntrySource::Master,
            )?;
            Ok((id, format!("Казна: {} ×{quantity}: {} → {}", asset.name, src.name, dst.name)))
        })();
        self.logged(result, |(_, text)| text.clone(), || format!("перемещение «{asset}»"))
            .map(|(id, _)| id)
    }

    /// Новая ценность в казне (трофей, покупка).
    pub fn master_new_asset(
        &mut self,
        name: &str,
        kind: AssetKind,
        unit_value_gp: i64,
    ) -> Result<String, EngineError> {
        let base: String =
            normalize(name).chars().map(|ch| if ch.is_alphanumeric() { ch } else { '_' }).collect();
        let mut id = format!("new.{base}");
        let mut n = 2;
        while self.treasury.assets().iter().any(|a| a.id == id) {
            id = format!("new.{base}.{n}");
            n += 1;
        }
        let result = self
            .treasury
            .add_asset(Asset {
                id: id.clone(),
                name: name.trim().to_string(),
                kind,
                unit_value: unit_value_gp * 100,
            })
            .map(|()| id);
        self.logged(
            result,
            |_| format!("Казна: новая ценность «{}» ({unit_value_gp} ЗМ за шт.)", name.trim()),
            || format!("новая ценность «{name}»"),
        )
    }

    // ───────────────────────────── сцена ─────────────────────────────

    /// Отказ команды сцены — в журнал движка.
    fn scene_refusal(&mut self, e: EngineError) -> EngineError {
        self.log(format!("Отказ (сцена): {e}"));
        e
    }

    /// Время из команды `scene` в часах «ЧЧ:ММ» (решение владельца 23.11.2026: мастер видит часть
    /// суток и пишет время словом). Слово своей же части суток часы не трогает; слово о части,
    /// которая в этот день уже прошла, — отказ: время назад словом не идёт.
    fn scene_time_of(&mut self, time: &str, day: Option<u32>) -> Result<String, EngineError> {
        let time = time.trim();
        if time.is_empty() {
            return Ok(String::new());
        }
        if let Some(m) = crate::clock::minutes(time) {
            return Ok(crate::clock::hhmm(m));
        }
        let Some((part, reference)) = crate::clock::day_part_word(time) else {
            return Err(self.scene_refusal(EngineError::SceneAdvance(format!(
                "«{time}» — не часть суток: пиши «утро», «позднее утро», «полдень», «вечер», \
«ночь» или промежуток в «advance»"
            ))));
        };
        let same_day = day.is_none_or(|d| d == self.scene.day);
        let now = self.scene.time.as_deref().and_then(crate::clock::minutes);
        match now {
            Some(now) if same_day && crate::clock::day_part(now).name == part.name => {
                Ok(crate::clock::hhmm(now))
            }
            Some(now) if same_day && reference < now => {
                let current = crate::clock::day_part(now).name;
                Err(self.scene_refusal(EngineError::SceneAdvance(format!(
                    "«{time}» в День {} уже прошло, сейчас {current}: настал следующий день — \
добавь \"day\":{}; прошло время — \"advance\"",
                    self.scene.day,
                    self.scene.day + 1
                ))))
            }
            _ => Ok(crate::clock::hhmm(reference)),
        }
    }

    /// Меняет день, время, место или обстановку сцены. Перемещение сцены переносит туда и
    /// персонажа игрока.
    pub fn change_scene(&mut self, mut change: SceneChange) -> Result<Scene, EngineError> {
        if change == SceneChange::default() {
            return Err(EngineError::ZeroAmount);
        }
        // «Прошло 30 минут»: часы считает движок, а не модель.
        // И «time», и «advance» (лог 30.11.2026): часы двигает «advance», «time» только
        // сверяется — без отказа и лишнего запроса к модели.
        let mut named_part = None;
        if change.advance.is_some()
            && self.scene.time.as_deref().and_then(crate::clock::minutes).is_some()
        {
            if let Some(time) = change.time.take() {
                named_part = Some(time);
            }
        } else if change.advance.is_some() && change.time.is_some() {
            change.advance = None;
        }
        let advanced = change.advance;
        if let Some(advance) = change.advance.take() {
            let clock_now = self.scene.time.as_deref().and_then(crate::clock::minutes);
            let now = match (&change.time, clock_now) {
                (Some(_), _) => unreachable!("time и advance разведены выше"),
                (None, None) => {
                    return Err(self.scene_refusal(EngineError::SceneAdvance(
                        "время сцены не указано: пришли «time» — часть суток («утро», «вечер»)"
                            .into(),
                    )))
                }
                (None, Some(now)) => now,
            };
            if advance <= 0 {
                return Err(self
                    .scene_refusal(EngineError::SceneAdvance("время идёт только вперёд".into())));
            }
            let total = now + advance;
            let days = u32::try_from(total / crate::clock::DAY_MINUTES).unwrap_or(0);
            change.time = Some(crate::clock::hhmm(total));
            if let Some(named) = named_part {
                let got = crate::clock::day_part(total.rem_euclid(crate::clock::DAY_MINUTES)).name;
                let same = crate::clock::day_part_of(&named).is_none_or(|p| p.name == got);
                if !same {
                    self.log(format!(
                        "Сцена: «{}» не сошлось с прошедшим временем — по «advance» сейчас {got}",
                        named.trim()
                    ));
                }
            }
            if days > 0 {
                change.day = Some(change.day.unwrap_or(self.scene.day) + days);
            }
        }
        if let Some(time) = change.time.take() {
            change.time = Some(self.scene_time_of(&time, change.day)?);
        }
        // Место — только название (0.11.3, Haiku: «Третий пирс: лодка Йоста у свай, люк у воды
        // за пакгаузом, наблюдатель на крыше…»): после «:» — одно уточнение до запятой,
        // остальное — в «ситуацию» сцены, если её не прислали.
        if let Some(raw) = change.location.take() {
            let (place, tail) = place_and_tail(&raw);
            if let Some(tail) = tail {
                if change.situation.is_none() {
                    change.situation = Some(tail);
                }
            }
            change.location = Some(place);
        }
        let moved = change.location.is_some() || change.day.is_some();
        let (day_before, time_before, place_before) =
            (self.scene.day, self.scene.time.clone(), self.scene.location.clone());
        if let Some(day) = change.day {
            if day < self.scene.day {
                let e = EngineError::DayInPast { current: self.scene.day, requested: day };
                return Err(self.scene_refusal(e));
            }
            if day != self.scene.day {
                self.turns_since_time = 0;
            }
            self.scene.day = day;
        }
        if let Some(time) = change.time {
            let time = time.trim().to_string();
            if self.scene.time.as_deref() != Some(time.as_str()) {
                self.turns_since_time = 0;
            }
            self.scene.time = (!time.is_empty()).then_some(time);
        }
        if let Some(location) = change.location {
            let location = self.place_name(location.trim());
            if !location.is_empty() {
                let player_id = self.player_id();
                // Отряд идёт с героем: спутник, который был там же, где сцена, и без поручения,
                // переходит вместе с ней (0.12.0, тест на Sonnet: «отряд, все пятеро, идём на
                // Канатный ряд» — сцена ушла, спутники остались в доме, и бой в проулке открылся
                // одним героем). Оставить спутника — команда move.
                let followers: Vec<String> = self
                    .party
                    .iter()
                    .filter(|c| c.id != player_id && c.kind == CharacterKind::Companion)
                    .filter(|c| !self.tasks.iter().any(|t| t.character == c.id))
                    .filter(|c| !stays_in_story(&self.turn_story, &c.name))
                    .filter(|c| {
                        self.same_place(&c.location, &place_before)
                            || self.same_place(&c.location, &location)
                    })
                    .map(|c| c.id.clone())
                    .collect();
                for c in self.party.iter_mut() {
                    if c.id == player_id || followers.contains(&c.id) {
                        c.location = location.clone();
                    }
                }
                self.scene.location = location;
            }
        }
        let situation_given = change.situation.is_some();
        if let Some(situation) = change.situation {
            self.scene.situation = situation.trim().to_string();
        }
        // Новое место, новый день или скачок времени больше чем на час: прежняя «ситуация»
        // устарела, а мастер её почти не обновляет (утренняя висела до вечера, лог 22.11).
        // Сцену описывает живая сводка «СЕЙЧАС».
        let stale = self.scene.day != day_before
            || self.scene.location != place_before
            || crate::combat::time_jump(time_before.as_deref(), self.scene.time.as_deref());
        if stale && !situation_given {
            self.scene.situation.clear();
        }
        if stale {
            self.scene_jump_turn = Some(self.master_turn);
        }
        // Явный признак конца боя: новое место, новый день, время ушло больше чем на час,
        // мастер сменил настроение с боя на другое.
        if self.combat.is_some() {
            let reason = if self.scene.day != day_before {
                Some("новый день")
            } else if self.scene.location != place_before {
                Some("новое место")
            } else if crate::combat::time_jump(time_before.as_deref(), self.scene.time.as_deref()) {
                Some("прошло больше часа")
            } else if matches!(change.mood, Some(m) if m != Mood::Battle) {
                Some("мастер сменил настроение сцены")
            } else {
                None
            };
            if let Some(r) = reason {
                self.close_combat_if(r);
            }
        }
        match change.mood {
            Some(mood) => self.scene.mood = mood,
            // Новое место или новый день — бой и дорога позади, пока мастер не скажет иначе.
            None if moved && self.scene.mood == Mood::Battle => self.scene.mood = Mood::Calm,
            None => {}
        }
        let s = &self.scene;
        let time = match s.time.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => format!(", {}", crate::clock::shown(Some(t))),
            None => String::new(),
        };
        let time = match advanced {
            Some(m) => format!(", +{}{time}", crate::clock::duration_label(m)),
            None => time,
        };
        let mood = match s.mood {
            Mood::Calm => String::new(),
            m => format!(" ({})", m.label()),
        };
        let place = self.card_title(&s.location);
        self.log(format!("Сцена: День {}{time} — {place}{mood}", s.day));
        Ok(self.scene.clone())
    }

    /// Бой затих: три хода подряд без урона — музыка боя выключается сама.
    ///
    /// Мастер обязан менять настроение командой, но забывает, когда бой кончается не победой:
    /// герой сбежал, враги отступили, стороны договорились.
    fn cool_down_battle(&mut self) {
        const QUIET_TURNS: u8 = 3;
        // Идёт бой командой combat: музыка и бой закрываются только явным концом.
        if self.scene.mood != Mood::Battle || self.combat.is_some() {
            self.turn_damage = false;
            self.quiet_battle_turns = 0;
            return;
        }
        if self.turn_damage {
            self.quiet_battle_turns = 0;
        } else {
            self.quiet_battle_turns += 1;
            if self.quiet_battle_turns >= QUIET_TURNS {
                self.scene.mood = Mood::Calm;
                self.quiet_battle_turns = 0;
                self.log("Бой затих — музыка спокойной сцены");
            }
        }
        self.turn_damage = false;
    }

    pub(crate) fn player_id(&self) -> String {
        self.party
            .iter()
            .find(|c| c.kind == crate::character::CharacterKind::Player)
            .map(|c| c.id.clone())
            .unwrap_or_default()
    }

    /// Перемещает спутника или фамильяра.
    pub fn move_character(&mut self, id: &str, location: &str) -> Result<(), EngineError> {
        let location = location.trim();
        if location.is_empty() {
            return Err(EngineError::UnknownLocation(String::new()));
        }
        let c = self.character_mut(id)?;
        c.location = location.to_string();
        let name = c.name.clone();
        // Герой перешёл — сцена там же, где он (0.12.0, тест: мастер увёл отряд в сад командами
        // move, место сцены осталось «дом», и в бой попал Брокк из подвала, а не спутники из сада).
        if id == self.player_id() {
            let place = self.place_name(location);
            if !place.is_empty() {
                self.scene.location = place;
            }
        }
        self.log(format!("{name} → {location}"));
        if let Some(line) = self.join_combat_if_here(id) {
            self.log(line);
        }
        self.close_task_if_back(id);
        Ok(())
    }

    /// Минуты игры сейчас: день × сутки + время сцены (без времени — полдень).
    fn game_minutes(&self) -> i64 {
        let time = self.scene.time.as_deref().and_then(crate::clock::minutes).unwrap_or(12 * 60);
        i64::from(self.scene.day) * crate::clock::DAY_MINUTES + time
    }

    /// Длительный отдых слишком рано (0.11.2, Haiku: «днём отдыхаю» — второй длительный отдых
    /// через 10 часов после первого): по правилам — один длительный отдых за сутки; движок
    /// пускает следующий, когда с начала прошлого прошло 16 часов (8 часов сна и 8 бодрствования).
    pub fn long_rest_too_soon(&self) -> Option<String> {
        let last = self.last_long_rest?;
        let passed = self.game_minutes() - last;
        (passed < 16 * 60).then(|| {
            format!(
                "длительный отдых был {} ч назад — следующий не раньше чем через 16 ч: пока — короткий отдых \
или просто прошедшее время (scene advance)",
                passed.max(0) / 60
            )
        })
    }

    /// Отдых отряда с записью в журнал.
    /// Возвращает строки восстановленного по персонажам и строку выплаты опыта (длительный отдых
    /// выплачивает журнал опыта, 0.11.1).
    pub fn master_rest(&mut self, kind: RestKind) -> (Vec<String>, Option<String>) {
        self.close_combat_if("отдых");
        if kind == RestKind::Long {
            // После сна прежняя сводка «СЕЙЧАС» устарела (если мастер не прислал новую).
            self.scene_jump_turn = Some(self.master_turn);
        }
        if self.scene.mood == Mood::Battle {
            self.scene.mood = Mood::Calm;
        }
        if kind == RestKind::Long {
            self.last_long_rest = Some(self.game_minutes());
        }
        let hp_before: Vec<(String, u32)> =
            self.party.iter().map(|c| (c.id.clone(), c.hit_points.current)).collect();
        let result = self.take_rest(kind);
        let label = match kind {
            RestKind::Short => "Короткий отдых",
            RestKind::Long => "Длительный отдых",
        };
        let restored: usize = result.characters.iter().map(|c| c.restored.len()).sum();
        // Хиты отдых тоже вернул — строка «ресурсы и так полны» при 9 → 35 хитах путала (0.11.2).
        let healed: Vec<String> = self
            .party
            .iter()
            .filter_map(|c| {
                let (_, was) = hp_before.iter().find(|(id, _)| *id == c.id)?;
                (c.hit_points.current > *was)
                    .then(|| format!("{} {was} → {}", c.name, c.hit_points.current))
            })
            .collect();
        let hp = if healed.is_empty() {
            String::new()
        } else {
            format!("; хиты: {}", healed.join(", "))
        };
        // Кости хитов раненых спутников — по слову игрока (0.12.0). Строкой раньше итога отдыха:
        // к итогу команда rest дописывает восстановленное по персонажам.
        if kind == RestKind::Short {
            self.hit_dice_offer_turn = Some(self.master_turn);
            let list = self.hit_dice_candidates();
            if !list.is_empty() {
                self.log(format!("Кости хитов спутников — спросить игрока: {}", list.join("; ")));
            }
        } else {
            self.hit_dice_offer_turn = None;
        }
        // «— 0» читалось как ошибка (0.11.2).
        if restored == 0 {
            self.log(format!("{label}: ресурсы и так полны{hp}"));
        } else {
            self.log(format!("{label}: восстановлено ресурсов — {restored}{hp}"));
        }
        // Короткий отдых — час (0.11.2: Haiku отдыхал час в караульной, а часы стояли на 11:20).
        // Мастер в этом ходу уже двигал время — не трогаем.
        if kind == RestKind::Short && self.turns_since_time > 0 && self.scene.time.is_some() {
            let change = SceneChange { advance: Some(60), ..SceneChange::default() };
            if self.change_scene(change).is_ok() {
                self.log(format!("После отдыха: {}", self.scene.time_shown()));
            }
        }
        // Ночной сон двигает часы до утра (0.11.2, Haiku: «ночь проходит тихо», а сцена осталась
        // в 23:00 Дня 20). Время сцены днём — мастер уже назвал утро: не трогаем.
        if kind == RestKind::Long {
            let now = self.scene.time.as_deref().and_then(crate::clock::minutes);
            let to_morning = match now {
                Some(t) if t >= 18 * 60 => Some(crate::clock::DAY_MINUTES - t + 7 * 60),
                Some(t) if t < 5 * 60 => Some(7 * 60 - t),
                _ => None,
            };
            if let Some(advance) = to_morning {
                let change = SceneChange { advance: Some(advance), ..SceneChange::default() };
                if self.change_scene(change).is_ok() {
                    self.log(format!(
                        "После сна: День {}, {}",
                        self.scene.day,
                        self.scene.time_shown()
                    ));
                }
            }
        }
        let lines = result
            .characters
            .into_iter()
            .filter(|c| !c.restored.is_empty())
            .map(|c| format!("{}: {}", c.name, c.restored.join(", ")))
            .collect();
        (lines, result.xp)
    }
}

/// «Место: уточнение, пересказ…» → («Место: уточнение», «пересказ…»). Без «:» место не режется
/// («Вейденбург, Нижняя Гавань» — тоже название).
fn place_and_tail(raw: &str) -> (String, Option<String>) {
    let raw = raw.trim();
    let Some((head, rest)) = raw.split_once(':') else { return (raw.to_string(), None) };
    let Some((inner, tail)) = rest.split_once(',') else { return (raw.to_string(), None) };
    let tail = tail.trim().trim_end_matches('.').trim();
    let place = format!("{}: {}", head.trim(), inner.trim());
    (place, (!tail.is_empty()).then(|| tail.to_string()))
}

/// «12» или «12 − 4 (истощение) = 8».
fn total_text(natural: i64, penalty: i64) -> String {
    if penalty == 0 {
        natural.to_string()
    } else {
        format!("{natural} − {penalty} (истощение) = {}", natural - penalty)
    }
}

/// Короткое название монеты для журнала: «зм», «см», «мм», иначе — полное название.
fn short_coin(name: &str, value: Copper) -> String {
    match value {
        1_000 => "пм".into(),
        100 => "зм".into(),
        50 => "эм".into(),
        10 => "см".into(),
        1 => "мм".into(),
        _ => name.to_string(),
    }
}

/// Цена словами: «2 зм 5 см».
fn price_text(mut cost: Copper) -> String {
    let mut parts: Vec<String> = Vec::new();
    for coin in crate::treasury::COINS.iter() {
        let count = cost / coin.unit_value;
        if count > 0 {
            parts.push(format!("{count} {}", short_coin(coin.name, coin.unit_value)));
            cost -= count * coin.unit_value;
        }
    }
    if parts.is_empty() {
        "0 мм".into()
    } else {
        parts.join(" ")
    }
}

/// «успехи 2, провалы 1».
/// Смерть по трём провалам (0.11.3): «Мёртв» вместо «Без сознания» и «Стабилен».
impl Session {
    /// Срок гибели членов отряда (0.11.3: Гюнтер отказал в «Возрождении» — «бой шёл дольше
    /// минуты», хотя Валерия пала за 4–5 раундов до конца). Только что погибший — 0 раундов и
    /// время гибели; дальше раунд — ход мастера в бою, где действовал кто-то кроме героя, вне боя
    /// — каждый ход. Ожил — отметка снимается.
    fn age_deaths(&mut self) {
        let round = self.combat.is_none() || self.turn_others_acted;
        self.turn_others_acted = false;
        // Раунд прошёл — в начале следующего хода спутники на 0 хитов бросают спасбросок от
        // смерти (один раз за раунд, а не на каждую заявку героя).
        self.death_save_due = round;
        let now = (self.scene.day, self.scene.time.as_deref().and_then(crate::clock::minutes));
        let now = (now.0, now.1.and_then(|m| u32::try_from(m).ok()));
        for c in &mut self.party {
            let dead = c.is_dead();
            let p = &mut c.profile;
            if !dead {
                p.dead_rounds = None;
                p.dead_at = None;
                continue;
            }
            match p.dead_rounds {
                None => {
                    p.dead_rounds = Some(0);
                    p.dead_at = Some(now);
                }
                Some(n) if round => p.dead_rounds = Some(n.saturating_add(1)),
                Some(_) => {}
            }
        }
    }

    /// Члены отряда на 0 хитов вне боя (0.12.0, тест: бой закрылся, Валерия осталась на 0, а
    /// мастер рассказал, что она «медленно поднимается»): строка мастеру в «[СЦЕНА]».
    /// Раненые спутники рядом с героем, у которых есть кости хитов: «Гюнтер — хиты 71/104,
    /// кости 10/10 d10».
    fn hit_dice_candidates(&self) -> Vec<String> {
        self.party
            .iter()
            .filter(|c| c.kind == CharacterKind::Companion)
            .filter(|c| c.hit_points.current > 0 && c.hit_points.current < c.hit_points.max)
            .filter(|c| self.same_place(&c.location, &self.scene.location))
            .filter(|c| c.profile.hit_dice.iter().any(|d| d.current > 0))
            .map(|c| {
                let dice = c
                    .profile
                    .hit_dice
                    .iter()
                    .map(|d| format!("{}/{} d{}", d.current, d.total, d.die))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "{} ({}) — хиты {}/{}, кости {dice}",
                    c.name, c.id, c.hit_points.current, c.hit_points.max
                )
            })
            .collect()
    }

    /// Короткий отдых только что был: мастеру — спросить игрока, сколько костей хитов тратят
    /// раненые спутники (решение владельца 10.12.2026: «спрашивать игрока»). Строка живёт ход
    /// отдыха и следующий.
    pub fn hit_dice_offer_lines(&self) -> Vec<String> {
        let Some(turn) = self.hit_dice_offer_turn else { return Vec::new() };
        if turn + 1 < self.master_turn || self.combat.is_some() {
            return Vec::new();
        }
        let list = self.hit_dice_candidates();
        if list.is_empty() {
            return Vec::new();
        }
        vec![format!(
            "Короткий отдых: раненые спутники могут потратить кости хитов — спроси игрока, кто \
сколько тратит, затем {{\"cmd\":\"hit_dice\",\"character\":\"npc.…\",\"count\":N}} (бросит \
движок): {}",
            list.join("; ")
        )]
    }

    /// Спутник тратит кости хитов на коротком отдыхе: кубы бросает движок, к каждому — модификатор
    /// ТЕЛ (не меньше 0).
    pub fn spend_companion_hit_dice(
        &mut self,
        id: &str,
        count: u32,
    ) -> Result<String, EngineError> {
        let c = self.character(id)?;
        let name = c.name.clone();
        let before = c.hit_points.current;
        let con = c.abilities.modifier(crate::Ability::Constitution);
        let die = c
            .profile
            .hit_dice
            .iter()
            .find(|d| d.current > 0)
            .map(|d| d.die)
            .ok_or_else(|| EngineError::Combat(format!("у {name} не осталось костей хитов")))?;
        let have =
            c.profile.hit_dice.iter().filter(|d| d.die == die).map(|d| d.current).sum::<u32>();
        let count = count.clamp(1, have.max(1));
        let rolls: Vec<u32> = (0..count).map(|_| self.rng.roll_die(die)).collect();
        let total: i64 = rolls.iter().map(|r| (i64::from(*r) + i64::from(con)).max(0)).sum();
        let line = self.spend_hit_die(id, die, count, total)?;
        let dice = rolls.iter().map(u32::to_string).collect::<Vec<_>>().join(", ");
        let line = format!("{line} (кубы движка {count}d{die}: {dice}, ТЕЛ {con:+} к каждому)");
        // Строка для игрока под рассказом (решение владельца 10.12.2026: итог был только в листе).
        let hp = self.character(id)?.hit_points;
        let short = name.split(['«', '(']).next().unwrap_or(&name).trim().to_string();
        Ok(format!(
            "{line}\n✚ Кости хитов: {short} +{} ({dice}, ТЕЛ {con:+}) → {}/{}",
            hp.current - before,
            hp.current,
            hp.max
        ))
    }

    pub fn downed_lines(&self) -> Vec<String> {
        // В бою — счёт спасбросков и напоминание о лечении (0.12.0, тест на Sonnet: Никис три
        // хода лежал под болтами убийцы, а паладин с Наложением рук 50/50 рубил охранника).
        if self.combat.is_some() {
            return self
                .party
                .iter()
                .filter(|c| {
                    c.hit_points.current == 0
                        && !c.is_dead()
                        && c.kind != crate::character::CharacterKind::Familiar
                })
                .map(|c| {
                    // Герой без сознания приказов не даёт: спутник с лечением идёт поднимать его
                    // сам, даже с поста или поручения (решение владельца 11.12.2026; тест на
                    // Sonnet: Гюнтер с Наложением рук четыре хода стерёг пленного у двери).
                    let who = if c.kind == crate::character::CharacterKind::Player {
                        "герой без сознания приказов не даёт — спутник с лечением (заклинание, \
Наложение рук, зелье) сам идёт поднимать его в свой ход, даже с поста или поручения"
                    } else {
                        "спутник с лечением может сделать это в свой ход"
                    };
                    // Стабилен — спасбросков нет, но лежит без сознания до лечения: строка
                    // остаётся (0.12.1, тест: стабильный Никис три хода лежал в бою, а Гюнтер
                    // с Наложением рук стерёг выход — строки о подъёме не было).
                    if c.is_stable() {
                        return format!(
                            "{} на 0 хитов в бою, стабилен(а), без сознания: удар по лежащему — снова спасброски. Поднять — любым лечением: {who}",
                            c.name
                        );
                    }
                    format!(
                        "{} на 0 хитов в бою: спасброски от смерти — успехов {}, провалов {} из 3; удар по лежащему — провал. Поднять — любым лечением: {who}",
                        c.name, c.profile.death_successes, c.profile.death_failures
                    )
                })
                .collect();
        }
        self.party
            .iter()
            .filter(|c| c.hit_points.current == 0 && !c.is_dead() && c.kind != crate::character::CharacterKind::Familiar)
            .map(|c| {
                if c.is_stable() {
                    format!(
                        "{} на 0 хитов, без сознания, стабилен(а): очнётся с 1 хитом через 1d4 ч или от лечения",
                        c.name
                    )
                } else {
                    // Вне боя спасброски не кончаются: герой бросает, пока его не стабилизируют
                    // (0.12.0, тест на Sonnet: мастер счёл бросок героя «не к месту» — бой
                    // кончился — и стабилизировал его рассказом, без отметки в листе).
                    let saves = if c.kind == crate::character::CharacterKind::Player {
                        format!(
                            "; пока не стабилизирован — спасбросок от смерти каждый ход (expect_roll «спасбросок от смерти»; успехов {}, провалов {} из 3); спутник рядом сам идёт его поднимать",
                            c.profile.death_successes, c.profile.death_failures
                        )
                    } else {
                        String::new()
                    };
                    format!(
                        "{} на 0 хитов, без сознания и не стабилизирован(а): сам(а) не встаёт — нужно лечение или Медицина КС 10 (успех — condition «Стабилен»){saves}",
                        c.name
                    )
                }
            })
            .collect()
    }

    /// Строки мастеру о погибших членах отряда: сколько прошло и действует ли ещё
    /// «Возрождение» (10 раундов — минута; сменился день или часы ушли дальше минуты — нет).
    /// Член отряда погиб меньше минуты назад (10 раундов, тот же день и не больше минуты по
    /// часам сцены): «Возрождение» ещё действует.
    pub fn revival_open(&self, id: &str) -> bool {
        let Ok(c) = self.character(id) else { return false };
        if !c.is_dead() {
            return false;
        }
        let now_min = self.scene.time.as_deref().and_then(crate::clock::minutes);
        let p = &c.profile;
        let clock_gone = p.dead_at.is_some_and(|(day, at)| {
            day != self.scene.day
                || matches!((at, now_min), (Some(a), Some(n)) if n - i64::from(a) >= 1)
        });
        p.dead_rounds.unwrap_or(0) <= 10 && !clock_gone
    }

    pub fn revival_lines(&self) -> Vec<String> {
        self.party
            .iter()
            .filter(|c| c.is_dead())
            .map(|c| {
                let p = &c.profile;
                let word = if p.gender == "f" { "мертва" } else { "мёртв" };
                let rounds = p.dead_rounds.unwrap_or(0);
                if self.revival_open(&c.id) {
                    // Герой: кампания ещё не окончена — спутник с «Возрождением» идёт к нему сам
                    // (решения владельца 11.12.2026).
                    let hero = if c.kind == crate::character::CharacterKind::Player {
                        "; герой приказов не даёт — спутник с «Возрождением» сам идёт к нему в \
свой ход; не вернут за минуту — кампания окончена"
                    } else {
                        ""
                    };
                    format!(
                        "{} {word} около {rounds} раунд(ов), меньше минуты: «Возрождение» (3 круг, \
алмаз 300 зм) ещё вернёт — срок 10 раундов (вернул: condition remove «Мёртв», hp heal 1){hero}",
                        c.name
                    )
                } else {
                    format!(
                        "{} {word} дольше минуты: «Возрождение» уже не поможет — «Оживление мёртвых» \
(5 круг, до 10 дней) или сильнее",
                        c.name
                    )
                }
            })
            .collect()
    }
}

pub(crate) fn mark_dead(p: &mut crate::profile::Profile) {
    p.conditions.retain(|x| {
        let x = x.to_lowercase();
        !x.contains("без сознания") && !x.starts_with("стабил")
    });
    if !p.conditions.iter().any(|x| x.to_lowercase().replace('ё', "е").starts_with("мертв"))
    {
        p.conditions.push("Мёртв".into());
    }
}

pub(crate) fn death_line(p: &crate::profile::Profile) -> String {
    format!("успехи {}, провалы {}", p.death_successes, p.death_failures)
}

/// Рассказ хода оставляет спутника на месте: фраза с его именем и «остаётся», «стережёт»,
/// «сторожит», «караулит», «охраняет» (0.12.0, тест на Sonnet: «Валерия остаётся с графиней» —
/// поручения мастер не прислал, и Валерия ушла со сценой в бой у архива).
pub(crate) fn stays_in_story(story: &str, name: &str) -> bool {
    const STAY: [&str; 6] = ["оста", "стереж", "сторож", "карау", "охраня", "при пленн"];
    let fold = |s: &str| s.to_lowercase().replace('ё', "е");
    let first = name
        .split_whitespace()
        .find(|w| {
            w.chars().count() >= 4 && !matches!(fold(w).as_str(), "сестра" | "брат" | "сэр" | "сир")
        })
        .unwrap_or(name);
    let stem: String = fold(first).chars().take(4).collect();
    if stem.chars().count() < 4 {
        return false;
    }
    // Фразы и их части через запятую; короткая часть из одного-двух слов — начало перечня
    // («Корвус, Брокк и Валерия остаются») — идёт вместе со следующей.
    let story = fold(story);
    let mut clauses: Vec<String> = Vec::new();
    let mut carry = String::new();
    for part in story.split(['.', '!', '?', '\n', ',', ';']) {
        let joined = format!("{carry} {part}");
        if part.split_whitespace().count() <= 2 && !part.trim().is_empty() {
            carry = joined;
        } else {
            clauses.push(joined);
            carry.clear();
        }
    }
    clauses.push(carry);
    clauses.iter().any(|s| {
        s.split(|c: char| !c.is_alphabetic()).any(|w| w.starts_with(&stem))
            && STAY.iter().any(|k| s.contains(k))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::NoteLayer;
    use crate::rng::Xoshiro256;
    use crate::session::ExpectedRoll;

    fn session() -> Session {
        Session::demo(Xoshiro256::from_seed(1))
    }

    #[test]
    fn night_sleep_moves_the_clock_to_morning() {
        let mut s = session();
        let day = s.scene.day;
        s.scene.time = Some("23:00".into());
        s.master_rest(RestKind::Long);
        assert_eq!(s.scene.day, day + 1);
        assert_eq!(s.scene.time.as_deref(), Some("07:00"));
        // Мастер уже назвал утро — сон часы не двигает.
        s.scene.day += 1;
        s.scene.time = Some("08:00".into());
        let today = s.scene.day;
        s.master_rest(RestKind::Long);
        assert_eq!((s.scene.day, s.scene.time.as_deref()), (today, Some("08:00")));
    }

    #[test]
    fn second_long_rest_waits_for_a_day() {
        let mut s = session();
        s.scene.time = Some("22:00".into());
        assert!(s.long_rest_too_soon().is_none());
        s.master_rest(RestKind::Long);
        // Сон перевёл часы на утро следующего дня.
        s.scene.time = Some("08:00".into());
        assert!(s.long_rest_too_soon().is_some(), "10 часов спустя — рано");
        s.scene.time = Some("21:00".into());
        assert!(s.long_rest_too_soon().is_none(), "через сутки без часа — можно");
    }

    #[test]
    fn battle_music_stops_when_nobody_is_hurt() {
        let mut s = session();
        let id = s.party()[1].id.clone();
        s.change_scene(SceneChange { mood: Some(Mood::Battle), ..Default::default() }).unwrap();
        // Пока идёт урон — бой продолжается.
        for _ in 0..4 {
            s.change_hp(&id, HpChange::Damage(1)).unwrap();
            s.commit_master_turn(s.checkpoint(), Vec::new());
            assert_eq!(s.scene().mood, Mood::Battle);
        }
        // Герой сбежал: мастер про музыку забыл, движок гасит её через три тихих хода.
        s.commit_master_turn(s.checkpoint(), Vec::new());
        s.commit_master_turn(s.checkpoint(), Vec::new());
        assert_eq!(s.scene().mood, Mood::Battle);
        s.commit_master_turn(s.checkpoint(), Vec::new());
        assert_eq!(s.scene().mood, Mood::Calm);
    }

    #[test]
    fn buying_gives_change() {
        let mut s = Session::demo(crate::rng::Xoshiro256::from_seed(7));
        // Утром Дня 98 золото Никиса — в Кольце Теневого Хранилища; в кошель — горсть монет.
        s.master_treasury_transfer("gp", 20, "shadow_ring", "purse", "На мелкие расходы").unwrap();
        let gold = s.treasury().quantity("gp", "purse");
        // Свеча за медяк: в кошеле только золото — движок отдаёт монету и берёт сдачу.
        let line = s.master_buy("свеча", "1 мм", "purse").unwrap();
        assert!(line.contains("сдача"), "{line}");
        assert_eq!(s.treasury().quantity("gp", "purse"), gold - 1);
        assert_eq!(s.treasury().quantity("sp", "purse"), 9);
        assert_eq!(s.treasury().quantity("cp", "purse"), 9);
        // Теперь мелочь есть: серебро уходит без сдачи.
        let line = s.master_buy("вторая свеча", "1 см", "purse").unwrap();
        assert!(!line.contains("сдача"), "{line}");
        assert_eq!(s.treasury().quantity("sp", "purse"), 8);
        assert_eq!(s.treasury().quantity("gp", "purse"), gold - 1);
        // Непонятная цена и нехватка денег — отказ.
        assert!(s.master_buy("замок", "бесплатно", "purse").is_err());
        assert!(s.master_buy("замок", "1000000 зм", "purse").is_err());
    }

    #[test]
    fn buying_without_location_pays_from_what_is_at_hand() {
        let mut s = Session::demo(crate::rng::Xoshiro256::from_seed(7));
        // Утром Дня 98 в кошеле нет монет: платит Кольцо Теневого Хранилища.
        let ring = s.treasury().quantity("gp", "shadow_ring");
        let line = s.master_buy("плащ", "5 зм", "").unwrap();
        assert!(line.contains("Кольцо Теневого Хранилища"), "{line}");
        assert_eq!(s.treasury().quantity("gp", "shadow_ring"), ring - 5);
        // В кошеле появилось золото — теперь сначала платит он.
        s.master_treasury_transfer("gp", 10, "shadow_ring", "purse", "На расходы").unwrap();
        let line = s.master_buy("обед", "2 зм", "auto").unwrap();
        assert!(line.contains("При себе"), "{line}");
        assert_eq!(s.treasury().quantity("gp", "purse"), 8);
        // На дорогую покупку кошеля не хватает — снова кольцо.
        let line = s.master_buy("конь", "75 зм", "").unwrap();
        assert!(line.contains("Кольцо"), "{line}");
        // Не хватает нигде — понятный отказ.
        assert!(s.master_buy("замок", "1000000 зм", "").is_err());
    }

    #[test]
    fn player_buys_from_a_price_list() {
        let mut s = Session::demo(crate::rng::Xoshiro256::from_seed(7));
        let ring = s.treasury().quantity("gp", "shadow_ring");
        let lines = s.player_buy("Кинжал", "2 зм", 2).unwrap();
        assert!(lines[0].contains("Кинжал ×2 за 4 зм"), "{lines:?}");
        assert_eq!(s.treasury().quantity("gp", "shadow_ring"), ring - 4);
        assert!(s.engine_log().iter().any(|l| l.contains("купил кнопкой")));
        let hero = s.party().iter().find(|c| c.kind == CharacterKind::Player).unwrap();
        assert!(hero.inventory.find_item("Кинжал").is_ok());
        assert!(s.player_buy("Замок", "бесплатно", 1).is_err());
        assert!(s.player_buy("Замок", "1000000 зм", 1).is_err());
    }

    #[test]
    fn damage_uses_temporary_hp_first_and_heal_caps() {
        let mut s = session();
        // 11 временных хитов (Благословение Тёмного) принимают урон первыми.
        let hp = s.change_hp("pc.nikis", HpChange::Damage(10)).unwrap();
        assert_eq!((hp.current, hp.temporary), (59, 1));
        let hp = s.change_hp("pc.nikis", HpChange::Damage(10)).unwrap();
        assert_eq!((hp.current, hp.temporary), (50, 0));
        let hp = s.change_hp("pc.nikis", HpChange::Heal(100)).unwrap();
        assert_eq!(hp.current, 59);
        let hp = s.change_hp("pc.nikis", HpChange::Temporary(5)).unwrap();
        assert_eq!(hp.temporary, 5);
        let hp = s.change_hp("pc.nikis", HpChange::Damage(200)).unwrap();
        assert_eq!(hp.current, 0);
        assert!(s.engine_log().last().unwrap().ends_with("без сознания"));
        assert!(s.change_hp("pc.nikis", HpChange::Heal(0)).is_err());
    }

    #[test]
    fn resources_by_name_and_conditions() {
        let mut s = session();
        let p = s.adjust_resource("pc.nikis", "Везунчик", -4).unwrap();
        assert_eq!(p.current(), 1);
        assert!(s.adjust_resource("pc.nikis", "Везунчик", -2).is_err());
        assert!(s.engine_log().last().unwrap().starts_with("Отказ"));
        let p = s.adjust_resource("pc.nikis", "feat.lucky", 5).unwrap();
        assert_eq!(p.current(), 5);
        let p = s.adjust_resource("pc.nikis", "Героическое вдохновение", -1).unwrap();
        assert_eq!(p.current(), 0);
        let list = s.set_condition("npc.corvus", "испуган", true).unwrap();
        assert_eq!(list, vec!["Испуган".to_string()]);
    }

    #[test]
    fn items_and_treasury_by_names() {
        let mut s = session();
        s.add_item("pc.nikis", "Карта шахт", 1, Some("Кольцо Теневого"), "Документы", "").unwrap();
        s.move_item("pc.nikis", "Карта шахт", 0, "сейф особняка").unwrap();
        assert_eq!(s.remove_item("pc.nikis", "Карта шахт", 1).unwrap(), 0);
        assert!(s.remove_item("pc.nikis", "Зелье", 1).is_err());
        assert_eq!(s.remove_item("pc.nikis", "Зелье Героизма", 1).unwrap(), 0);

        let before = s.treasury_view().total;
        s.master_treasury_entry("Золотые монеты", "Кольцо Теневого", -80, "Ужин").unwrap();
        assert_eq!(s.treasury_view().total, before - 8_000);
        s.master_treasury_transfer("gp", 100, "Сокровищница", "При себе", "На расходы").unwrap();
        assert_eq!(s.treasury().quantity("gp", "purse"), 100);
        assert!(s.master_treasury_entry("gp", "purse", -1_000_000, "x").is_err());
        let id = s.master_new_asset("Изумруд Шпиля", AssetKind::Gem, 500).unwrap();
        s.master_treasury_entry(&id, "purse", 1, "Трофей").unwrap();
        assert_eq!(s.treasury().quantity(&id, "purse"), 1);
    }

    #[test]
    fn scene_moves_player_and_rejects_past_days() {
        let mut s = session();
        let scene = s
            .change_scene(SceneChange {
                time: Some("полдень".into()),
                location: Some("Серебряный Шпиль".into()),
                ..SceneChange::default()
            })
            .unwrap();
        assert_eq!(scene.time.as_deref(), Some("12:00"));
        assert_eq!(s.character("pc.nikis").unwrap().location, "Серебряный Шпиль");
        assert!(s.change_scene(SceneChange { day: Some(10), ..SceneChange::default() }).is_err());
        s.move_character("npc.valeria", "Серебряный Шпиль").unwrap();
        assert!(s.party_view().members.iter().find(|m| m.id == "npc.valeria").unwrap().in_scene);
    }

    #[test]
    fn scene_advance_counts_minutes_and_days() {
        let mut s = session();
        let at = |time: &str| SceneChange { time: Some(time.into()), ..SceneChange::default() };
        let go = |m: i64| SceneChange { advance: Some(m), ..SceneChange::default() };
        s.change_scene(at("18:10")).unwrap();
        let day = s.scene().day;
        s.change_scene(go(25)).unwrap();
        assert_eq!(s.scene().time.as_deref(), Some("18:35"));
        s.change_scene(go(6 * 60)).unwrap();
        assert_eq!(s.scene().time.as_deref(), Some("00:35"));
        assert_eq!(s.scene().day, day + 1);
        // И «time», и «advance»: часы двигает «advance», расхождение — в журнал, без отказа.
        s.change_scene(SceneChange { advance: Some(10), ..at("утро") }).unwrap();
        assert_eq!(s.scene().time.as_deref(), Some("00:45"));
        assert!(s.engine_log().iter().any(|l| l.contains("не сошлось")));
        // Слово — опорный час части суток; та же часть — часы не меняются.
        s.change_scene(at("утро")).unwrap();
        assert_eq!(s.scene().time.as_deref(), Some("07:00"));
        s.change_scene(go(30)).unwrap();
        s.change_scene(at("утро")).unwrap();
        assert_eq!(s.scene().time.as_deref(), Some("07:30"));
        s.change_scene(at("вечер")).unwrap();
        assert_eq!(s.scene().time.as_deref(), Some("19:00"));
        assert!(s.engine_log().last().unwrap().contains("вечер"));
        // Утро этого дня уже прошло — без «day» отказ, с новым днём — опорный час.
        assert!(s.change_scene(at("утро")).is_err());
        assert_eq!(s.scene().time.as_deref(), Some("19:00"));
        let day = s.scene().day;
        s.change_scene(SceneChange { day: Some(day + 1), ..at("утро") }).unwrap();
        assert_eq!(s.scene().time.as_deref(), Some("07:00"));
        assert!(s.change_scene(at("когда-нибудь")).is_err());
        s.change_scene(go(20)).unwrap();
        assert!(s.engine_log().last().unwrap().contains("+20 мин, утро"));
    }

    #[test]
    fn stale_summary_clears_after_jump_without_new_one() {
        let mut s = session();
        let at = |time: &str| SceneChange { time: Some(time.into()), ..SceneChange::default() };
        s.change_scene(at("19:00")).unwrap();
        // Ход 1: мастер пишет сводку.
        let before = s.checkpoint();
        s.set_scene_now("Малый зал, ужин");
        s.commit_master_turn(before, Vec::new());
        // Ход 2: полчаса без новой сводки — прежняя остаётся.
        let before = s.checkpoint();
        s.change_scene(at("19:30")).unwrap();
        s.commit_master_turn(before, Vec::new());
        assert_eq!(s.scene().now, "Малый зал, ужин");
        // Ход 3: длительный отдых, сводки нет — прежняя снимается.
        let before = s.checkpoint();
        s.master_rest(crate::resource::RestKind::Long);
        s.commit_master_turn(before, Vec::new());
        assert!(s.scene().now.is_empty());
        // Ход 4: новое утро и сводка того же хода (двухшаговый ход пишет сводку раньше команд).
        let before = s.checkpoint();
        s.set_scene_now("Апартаменты, утро");
        let next = s.scene().day + 1;
        s.change_scene(SceneChange { day: Some(next), ..at("06:30") }).unwrap();
        s.commit_master_turn(before, Vec::new());
        assert_eq!(s.scene().now, "Апартаменты, утро");
    }

    #[test]
    fn stale_situation_clears_on_new_place_or_time_jump() {
        let mut s = session();
        let at = |time: &str| SceneChange { time: Some(time.into()), ..SceneChange::default() };
        s.change_scene(SceneChange {
            situation: Some("Подвал особняка".into()), ..at("08:00")
        })
        .unwrap();
        s.change_scene(at("08:30")).unwrap();
        assert_eq!(s.scene().situation, "Подвал особняка");
        s.change_scene(at("16:00")).unwrap();
        assert!(s.scene().situation.is_empty());
        s.change_scene(SceneChange {
            location: Some("Кротовая Нора".into()),
            situation: Some("Логово Крота".into()),
            ..SceneChange::default()
        })
        .unwrap();
        assert_eq!(s.scene().situation, "Логово Крота");
        s.change_scene(SceneChange { location: Some("Порт".into()), ..SceneChange::default() })
            .unwrap();
        assert!(s.scene().situation.is_empty());
    }

    #[test]
    fn repaired_commands_join_the_master_turn() {
        let mut s = session();
        let hp = s.character("pc.nikis").unwrap().hit_points.current;
        let before = s.checkpoint();
        s.change_hp("pc.nikis", HpChange::Damage(3)).unwrap();
        s.commit_master_turn(before, vec!["урон 3".into()]);
        let before = s.checkpoint();
        s.change_hp("pc.nikis", HpChange::Damage(2)).unwrap();
        s.extend_master_turn(before, vec!["урон 2".into()]);
        assert_eq!(s.master_undo_info().unwrap().actions, vec!["урон 3", "урон 2"]);
        s.undo_master_turn().unwrap();
        assert_eq!(s.character("pc.nikis").unwrap().hit_points.current, hp);
    }

    #[test]
    fn undo_returns_the_roll_declared_before_the_turn() {
        let mut s = session();
        let roll = ExpectedRoll {
            what: "атака: Длинный меч".into(), ..ExpectedRoll::default()
        };
        s.set_expected_roll(Some(roll.clone()));
        s.mark_turn_start();
        // Запрос мастеру снимает объявленный бросок; ход мастера меняет мир.
        s.set_expected_roll(None);
        let before = s.take_turn_start();
        s.change_hp("pc.nikis", HpChange::Damage(3)).unwrap();
        s.commit_master_turn(before, vec!["урон 3".into()]);
        assert!(s.expected_roll().is_none());
        // Повтор хода (переспрос мастера) — бросок героя снова объявлен, ход — тот же.
        let turn = s.master_turn;
        s.undo_master_turn().unwrap();
        assert_eq!(s.expected_roll(), Some(&roll));
        assert_eq!(s.master_turn + 1, turn);
    }

    #[test]
    fn short_rest_offers_companion_hit_dice() {
        let mut s = session();
        let here = s.scene.location.clone();
        s.move_character("npc.gunther", &here).unwrap();
        s.change_hp("npc.gunther", HpChange::Damage(30)).unwrap();
        s.master_rest(RestKind::Short);
        let offer = s.hit_dice_offer_lines().join("\n");
        assert!(offer.contains("npc.gunther") && offer.contains("спроси игрока"), "{offer}");
        let before = s.character("npc.gunther").unwrap().hit_points.current;
        let line = s.spend_companion_hit_dice("npc.gunther", 2).unwrap();
        assert!(line.contains("кубы движка 2d10"), "{line}");
        assert!(line.contains("\n✚ Кости хитов: Сир Гюнтер +"), "{line}");
        assert!(s.character("npc.gunther").unwrap().hit_points.current > before);
        // Через ход строка уходит.
        s.master_turn += 2;
        assert!(s.hit_dice_offer_lines().is_empty());
    }

    #[test]
    fn party_follows_the_scene_unless_left_elsewhere() {
        let mut s = session();
        let home = s.scene.location.clone();
        let ids: Vec<String> = s
            .party
            .iter()
            .filter(|c| c.kind == CharacterKind::Companion)
            .map(|c| c.id.clone())
            .collect();
        for id in &ids {
            s.move_character(id, &home).unwrap();
        }
        // Один остался в другом месте.
        s.move_character(&ids[0], "Нойштадт").unwrap();
        let lane = "Вейденбург, Канатный ряд";
        s.change_scene(SceneChange { location: Some(lane.into()), ..Default::default() }).unwrap();
        let here = s.scene().location.clone();
        assert_eq!(s.character(&ids[0]).unwrap().location, "Нойштадт");
        for id in &ids[1..] {
            assert_eq!(s.character(id).unwrap().location, here, "{id} идёт с отрядом");
        }
        // По рассказу хода спутник остаётся — со сценой не уходит.
        let stay = s.character(&ids[1]).unwrap().name.clone();
        let short = stay.split_whitespace().find(|w| w.chars().count() >= 4).unwrap().to_string();
        s.note_turn_story(&format!("{short} остаётся с пленными. Вы уходите к архиву."));
        s.change_scene(SceneChange {
            location: Some("Нойштадт, архив".into()),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(s.character(&ids[1]).unwrap().location, here, "{stay} остался");
        assert_eq!(s.character(&ids[2]).unwrap().location, "Нойштадт, архив");
        assert!(!super::stays_in_story("Корвус идёт первым, Гюнтер остаётся.", "Корвус «Немой»"));
        assert!(super::stays_in_story(
            "Корвус, Брокк и Валерия остаются в трюме.",
            "Корвус «Немой»"
        ));
        assert!(super::stays_in_story(
            "Валерия остаётся с графиней и лодочником.",
            "Сестра Валерия «Пепельная Дева»"
        ));
        assert!(super::stays_in_story(
            "Корвус, Брокк и Валерия остаются в трюме.",
            "Корвус «Немой»"
        ));
        assert!(super::stays_in_story(
            "Валерия остаётся с графиней и лодочником.",
            "Сестра Валерия «Пепельная Дева»"
        ));
    }

    #[test]
    fn mood_follows_master_and_battle_ends_on_move_or_rest() {
        let mut s = session();
        assert_eq!(s.scene().mood, Mood::Calm);
        s.change_scene(SceneChange { mood: Some(Mood::Battle), ..SceneChange::default() }).unwrap();
        assert_eq!(s.scene().mood, Mood::Battle);
        assert!(s.engine_log().last().unwrap().contains("(бой)"));
        s.change_scene(SceneChange {
            location: Some("Тракт".into()), ..SceneChange::default()
        })
        .unwrap();
        assert_eq!(s.scene().mood, Mood::Calm);
        s.change_scene(SceneChange { mood: Some(Mood::Travel), ..SceneChange::default() }).unwrap();
        s.change_scene(SceneChange { day: Some(99), ..SceneChange::default() }).unwrap();
        assert_eq!(s.scene().mood, Mood::Travel, "дорога продолжается на следующий день");
        s.change_scene(SceneChange { mood: Some(Mood::Battle), ..SceneChange::default() }).unwrap();
        s.master_rest(RestKind::Short);
        assert_eq!(s.scene().mood, Mood::Calm);
    }

    #[test]
    fn undo_restores_state_and_refuses_when_stale() {
        let mut s = session();
        assert_eq!(s.undo_master_turn(), Err(EngineError::NothingToUndo));
        let before = s.checkpoint();
        s.change_hp("pc.nikis", HpChange::Damage(20)).unwrap();
        s.add_note(NoteLayer::Player, "Пароль", "Серый рассвет").unwrap();
        s.commit_master_turn(before, vec!["урон".into(), "запись".into()]);
        assert!(s.master_undo_info().unwrap().available);
        let actions = s.undo_master_turn().unwrap();
        assert_eq!(actions.len(), 2);
        let hp = s.character("pc.nikis").unwrap().hit_points;
        assert_eq!((hp.current, hp.temporary), (59, 11));
        assert!(s.notes().is_empty());
        assert!(s.engine_log().last().unwrap().starts_with("Отменён ход мастера"));

        let before = s.checkpoint();
        s.change_hp("pc.nikis", HpChange::Damage(5)).unwrap();
        s.commit_master_turn(before, vec!["урон".into()]);
        s.lucky_reroll().unwrap();
        assert!(!s.master_undo_info().unwrap().available);
        assert_eq!(s.undo_master_turn(), Err(EngineError::UndoStale));

        // Ход без изменений не создаёт точку отмены.
        let mut fresh = session();
        let cp = fresh.checkpoint();
        fresh.commit_master_turn(cp, vec![]);
        assert!(fresh.master_undo_info().is_none());
    }

    #[test]
    fn rest_is_logged() {
        let mut s = session();
        s.adjust_resource("pc.nikis", "Везунчик", -1).unwrap();
        let (lines, _) = s.master_rest(RestKind::Long);
        assert!(lines.iter().any(|l| l.contains("Везунчик")));
        assert!(s.engine_log().last().unwrap().starts_with("Длительный отдых"));
    }

    #[test]
    fn scene_place_is_only_a_name() {
        let mut s = session();
        let change = SceneChange {
            location: Some(
                "Третий пирс: лодка Йоста у свай, люк у воды за пакгаузом, наблюдатель на крыше"
                    .into(),
            ),
            ..SceneChange::default()
        };
        s.change_scene(change).unwrap();
        assert_eq!(s.scene().location, "Третий пирс: лодка Йоста у свай");
        assert_eq!(s.scene().situation, "люк у воды за пакгаузом, наблюдатель на крыше");
        let plain = SceneChange {
            location: Some("Вейденбург, Нижняя Гавань".into()),
            ..SceneChange::default()
        };
        s.change_scene(plain).unwrap();
        assert_eq!(s.scene().location, "Вейденбург, Нижняя Гавань");
    }

    #[test]
    fn short_rest_takes_an_hour() {
        let mut s = session();
        s.change_scene(SceneChange { time: Some("10:00".into()), ..SceneChange::default() })
            .unwrap();
        // Время задано в этом ходу — отдых его не двигает.
        s.master_rest(RestKind::Short);
        assert_eq!(s.scene().time.as_deref(), Some("10:00"));
        s.commit_master_turn(s.checkpoint(), Vec::new());
        s.master_rest(RestKind::Short);
        assert_eq!(s.scene().time.as_deref(), Some("11:00"));
    }

    #[test]
    fn wizard_copies_scroll_into_spellbook() {
        use crate::spellcasting::{Caster, Preparation, Progression, ScrollStack};
        use crate::spells::SpellClass;
        let mut s = session();
        let c = s.character_mut("pc.nikis").unwrap();
        let sc = c.spellcasting.as_mut().unwrap();
        sc.casters = vec![Caster::new(
            "wizard",
            "Волшебник",
            SpellClass::Wizard,
            crate::character::Ability::Intelligence,
            5,
            Progression::Full,
            Preparation::Spellbook,
        )
        .known(None, &["magic-missile"])];
        sc.scrolls =
            vec![ScrollStack { spell_id: "shield".into(), level: 1, count: 1, container: None }];
        s.master_treasury_transfer("gp", 100, "shadow_ring", "purse", "На чернила").unwrap();
        // Не со свитка без свитка, заговор, чужой список, уже в книге, слишком высокий круг.
        assert_eq!(
            s.copy_spell("pc.nikis", "fireball", true),
            Err(EngineError::NoScroll("Огненный шар".into()))
        );
        assert!(matches!(
            s.copy_spell("pc.nikis", "fire-bolt", false),
            Err(EngineError::CantripNotCopied(_))
        ));
        assert!(matches!(
            s.copy_spell("pc.nikis", "cure-wounds", false),
            Err(EngineError::NotOnClassList { .. })
        ));
        assert!(matches!(
            s.copy_spell("pc.nikis", "magic-missile", false),
            Err(EngineError::AlreadyInSpellbook(_))
        ));
        assert!(matches!(
            s.copy_spell("pc.nikis", "wish", false),
            Err(EngineError::SpellLevelTooHigh { .. })
        ));
        let line = s.copy_spell("pc.nikis", "shield", true).unwrap();
        assert!(line.contains("50 зм") && line.contains("2 ч"), "{line}");
        let sc = s.character("pc.nikis").unwrap().spellcasting.as_ref().unwrap();
        assert!(sc.casters[0].known.iter().any(|k| k == "shield"));
        assert!(sc.scrolls.is_empty());
        // Не волшебник книгу не пополняет.
        assert!(matches!(
            s.copy_spell("npc.valeria", "shield", false),
            Err(EngineError::NoSpellbook(_))
        ));
    }
}
