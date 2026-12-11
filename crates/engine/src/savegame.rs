//! Загрузка сохранения.
//!
//! Правило кампании: из файла берётся только то, что меняется в игре (хиты, ресурсы,
//! подготовка, свитки, состояния, инвентарь, место, сцена, казна, записи). Постоянная часть
//! листа — владения, спасброски, навыки, атаки, умения, известные заклинания — берётся из
//! приложения, поэтому исправления листа не пропадают при загрузке старого файла. Чего нет
//! в файле, дополняется из приложения, и загрузка сообщает, что именно дополнено.

use crate::character::{Character, HitPoints};
use crate::creation::{build_party, Campaign};
use crate::error::EngineError;
use crate::fixtures::demo_party;
use crate::inventory::Inventory;
use crate::knowledge::{CustomCard, KbOverride, MasterNote};
use crate::profile::HitDice;
use crate::resource::ResourcePool;
use crate::session::{Scene, Session, MIN_SAVE_FORMAT, SAVE_FORMAT_VERSION};
use crate::sheet_edits::{rebuild, SheetEdit, SheetProposal};
use crate::spellcasting::ScrollStack;
use crate::spells;
use crate::treasury::Treasury;

/// Значение пула ресурса в файле.
#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedPool {
    pub id: String,
    pub current: u32,
}

/// Подготовленные заклинания класса в файле.
#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedCaster {
    pub id: String,
    #[cfg_attr(feature = "serde", serde(default))]
    pub prepared: Vec<String>,
}

#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SavedSpellcasting {
    #[cfg_attr(feature = "serde", serde(default))]
    pub casters: Vec<SavedCaster>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub scrolls: Vec<ScrollStack>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub can_prepare: bool,
}

#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SavedProfile {
    #[cfg_attr(feature = "serde", serde(default))]
    pub conditions: Vec<String>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub exhaustion: u8,
    #[cfg_attr(feature = "serde", serde(default))]
    pub hit_dice: Vec<HitDice>,
    /// Опыт (с 0.9.8; у героев своей кампании — ещё и в листе кампании).
    #[cfg_attr(feature = "serde", serde(default))]
    pub xp: Option<u32>,
    /// Спасброски от смерти: успехи, провалы (0.11.2).
    #[cfg_attr(feature = "serde", serde(default))]
    pub death_successes: u8,
    #[cfg_attr(feature = "serde", serde(default))]
    pub death_failures: u8,
}

/// Персонаж в файле: только то, что меняется в игре (лишние поля файла не читаются).
#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedCharacter {
    pub id: String,
    #[cfg_attr(feature = "serde", serde(default))]
    pub hit_points: Option<HitPoints>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub location: Option<String>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub resources: Option<Vec<SavedPool>>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub spellcasting: Option<SavedSpellcasting>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub profile: Option<SavedProfile>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub inventory: Option<Inventory>,
    /// Правки листа игроком.
    #[cfg_attr(feature = "serde", serde(default))]
    pub edits: Vec<SheetEdit>,
}

/// Состояние движка из файла сохранения.
#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveData {
    pub format_version: u32,
    pub scene: Scene,
    #[cfg_attr(feature = "serde", serde(default))]
    pub party: Vec<SavedCharacter>,
    pub treasury: Treasury,
    #[cfg_attr(feature = "serde", serde(default))]
    pub engine_log: Vec<String>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub notes: Vec<MasterNote>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub kb_overrides: Vec<KbOverride>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub custom_cards: Vec<CustomCard>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub turns_without_notes: u32,
    #[cfg_attr(feature = "serde", serde(default))]
    pub proposals: Vec<SheetProposal>,
    /// Своя кампания с листами созданных героев (формат 8+); нет — «Дом Стрэндж».
    #[cfg_attr(feature = "serde", serde(default))]
    pub campaign: Option<Campaign>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub xp_log: Vec<crate::experience::XpNote>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub level_up_open: Vec<String>,
    /// Текущий бой (0.10.1); старые сейвы — без боя.
    #[cfg_attr(feature = "serde", serde(default))]
    pub combat: Option<crate::combat::Combat>,
    /// Очередь инициативы текущего боя.
    #[cfg_attr(feature = "serde", serde(default))]
    pub initiative: Vec<crate::combat::InitiativeEntry>,
    /// Поручения спутников (0.10.2).
    #[cfg_attr(feature = "serde", serde(default))]
    pub tasks: Vec<crate::tasks::CompanionTask>,
    /// Снимок сцены мастера (0.10.2): после загрузки изменения сцены не теряются.
    #[cfg_attr(feature = "serde", serde(default))]
    pub master_memo: Option<crate::session::MasterMemo>,
    /// Бросок игрока, объявленный мастером (0.10.8); старые сейвы — без него.
    #[cfg_attr(feature = "serde", serde(default))]
    pub expected_roll: Option<crate::session::ExpectedRoll>,
    /// Отдыхов за игру — часть ключа сцены снимка.
    #[cfg_attr(feature = "serde", serde(default))]
    pub rests: u64,
    /// Спокойное начало кампании: ходов вступления осталось (0.11.1).
    #[cfg_attr(feature = "serde", serde(default))]
    pub opening_turns: u32,
    /// Предложения мастера принять в отряд, ждущие игрока (0.11.2: пропадали при загрузке).
    #[cfg_attr(feature = "serde", serde(default))]
    pub recruits: Vec<crate::recruit::RecruitRequest>,
    /// Закрытый бой без пометки опыта: что за бой и опыт по бестиарию (0.11.2: после загрузки
    /// напоминание пропадало).
    #[cfg_attr(feature = "serde", serde(default))]
    pub unrewarded_battle: Option<(String, u32)>,
    /// Начало последнего длительного отдыха в минутах игры (0.11.2: Haiku отдыхал дважды
    /// за сутки).
    #[cfg_attr(feature = "serde", serde(default))]
    pub last_long_rest: Option<i64>,
    /// Серия атак героя до броска урона (0.12.0).
    #[cfg_attr(feature = "serde", serde(default))]
    pub hero_series: Option<(String, Vec<(bool, String)>)>,
    /// Броски мастера прошлого хода (0.13.0).
    #[cfg_attr(feature = "serde", serde(default))]
    pub last_turn_rolls: Vec<String>,
}

/// Итог загрузки.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadReport {
    pub format_version: u32,
    pub day: u32,
    pub location: String,
    /// Что дополнено из приложения или исправлено при загрузке.
    pub supplemented: Vec<String>,
}

pub(crate) fn apply_character(c: &mut Character, saved: SavedCharacter, report: &mut Vec<String>) {
    let name = c.name.clone();
    // Сначала правки листа игроком (они могут менять максимум хитов), затем то, что менялось в игре.
    if !saved.edits.is_empty() {
        c.edits = saved.edits.clone();
        report.extend(rebuild(c));
    }

    match saved.hit_points {
        Some(hp) => {
            let max = c.hit_points.max;
            if hp.current > max {
                report
                    .push(format!("{name}: хиты {} больше максимума {max} — снижены", hp.current));
            }
            c.hit_points = HitPoints { current: hp.current.min(max), max, temporary: hp.temporary };
        }
        None => report.push(format!("{name}: хиты — из приложения")),
    }
    if let Some(location) = saved.location.filter(|l| !l.trim().is_empty()) {
        c.location = location;
    }

    match saved.resources {
        Some(pools) => {
            let mut missing = Vec::new();
            c.resources = c
                .resources
                .iter()
                .map(|pool| match pools.iter().find(|p| p.id == pool.id()) {
                    Some(p) => ResourcePool::with_current(
                        pool.id(),
                        pool.name(),
                        p.current.min(pool.max()),
                        pool.max(),
                        pool.recovery(),
                    )
                    .unwrap_or_else(|_| pool.clone()),
                    None => {
                        missing.push(pool.name().to_string());
                        pool.clone()
                    }
                })
                .collect();
            if !missing.is_empty() {
                report.push(format!("{name}: ресурсы из приложения — {}", missing.join(", ")));
            }
        }
        None => report.push(format!("{name}: ресурсы — из приложения")),
    }

    if let (Some(sc), Some(saved_sc)) = (c.spellcasting.as_mut(), saved.spellcasting) {
        for caster in &mut sc.casters {
            if let Some(sv) = saved_sc.casters.iter().find(|s| s.id == caster.id) {
                let (known, unknown): (Vec<String>, Vec<String>) =
                    sv.prepared.iter().cloned().partition(|id| spells::spell(id).is_some());
                if !unknown.is_empty() {
                    report.push(format!(
                        "{name}: неизвестные заклинания пропущены — {}",
                        unknown.join(", ")
                    ));
                }
                // Всегда подготовленные — не в списке подготовки (0.11.2): место освобождается.
                caster.prepared =
                    known.into_iter().filter(|id| !caster.always.contains(id)).collect();
            }
        }
        let (scrolls, unknown): (Vec<ScrollStack>, Vec<ScrollStack>) =
            saved_sc.scrolls.into_iter().partition(|s| spells::spell(&s.spell_id).is_some());
        if !unknown.is_empty() {
            let ids: Vec<String> = unknown.into_iter().map(|s| s.spell_id).collect();
            report.push(format!(
                "{name}: свитки неизвестных заклинаний пропущены — {}",
                ids.join(", ")
            ));
        }
        sc.scrolls = scrolls;
        sc.can_prepare = saved_sc.can_prepare;
    }

    match saved.profile {
        Some(p) => {
            c.profile.conditions = p.conditions;
            c.profile.exhaustion = p.exhaustion.min(6);
            c.profile.death_successes = p.death_successes.min(3);
            c.profile.death_failures = p.death_failures.min(3);
            if let Some(xp) = p.xp {
                c.profile.xp = Some(xp);
            }
            for dice in &mut c.profile.hit_dice {
                if let Some(saved) = p.hit_dice.iter().find(|d| d.die == dice.die) {
                    dice.current = saved.current.min(dice.total);
                }
            }
        }
        None => report.push(format!("{name}: состояния и кости хитов — из приложения")),
    }

    match saved.inventory {
        Some(mut inv) => match inv.validate_loaded() {
            Ok(()) => c.inventory = inv,
            Err(e) => report.push(format!("{name}: инвентарь из приложения ({e})")),
        },
        None => report.push(format!("{name}: инвентарь — из приложения")),
    }
}

impl Session {
    /// Загружает сохранение вместо текущей игры. При ошибке игра не меняется.
    /// Генератор кубов и указатель базы знаний остаются текущими, отмена хода сбрасывается.
    pub fn load(&mut self, save: SaveData) -> Result<LoadReport, EngineError> {
        if save.format_version < MIN_SAVE_FORMAT {
            return Err(EngineError::InvalidSave(format!(
                "формат {} — сохранения до версии 0.9.14 не поддерживаются",
                save.format_version
            )));
        }
        if save.format_version > SAVE_FORMAT_VERSION {
            return Err(EngineError::InvalidSave(format!(
                "формат {} из более новой версии приложения (эта понимает до {SAVE_FORMAT_VERSION}) — обновите приложение",
                save.format_version
            )));
        }
        let mut treasury = save.treasury;
        treasury.validate_loaded()?;

        let mut report = Vec::new();
        let mut party = match &save.campaign {
            Some(campaign) => build_party(campaign, &save.scene.location)
                .map_err(|e| EngineError::InvalidSave(e.to_string()))?,
            None => demo_party(),
        };
        let mut saved_party = save.party;
        for c in &mut party {
            match saved_party.iter().position(|s| s.id == c.id) {
                Some(i) => apply_character(c, saved_party.remove(i), &mut report),
                None => report.push(format!("{}: нет в файле — взят из приложения", c.name)),
            }
        }
        for s in saved_party {
            report.push(format!("Персонаж «{}» из файла не найден в приложении — пропущен", s.id));
        }

        let mut notes = save.notes;
        notes.sort_by_key(|n| n.id);
        notes.dedup_by_key(|n| n.id);
        let next_note_id = notes.last().map_or(1, |n| n.id + 1);

        self.scene = save.scene;
        // Время словом («утро», до 0.10.6) — опорный час части суток: внутри движок считает минуты.
        self.scene.normalize_time();
        self.party = party;
        // Место «loc.mines — выход из штольни» (до 0.11.1) — с названием карточки вместо id.
        self.scene.location = self.place_name(&self.scene.location);
        let places: Vec<String> = self.party.iter().map(|c| self.place_name(&c.location)).collect();
        for (c, place) in self.party.iter_mut().zip(places) {
            c.location = place;
        }
        self.treasury = treasury;
        self.engine_log = save.engine_log;
        self.notes = notes;
        self.next_note_id = next_note_id;
        self.kb_overrides = save.kb_overrides;
        self.custom_cards = save.custom_cards;
        self.turns_without_notes = save.turns_without_notes;
        self.next_proposal_id = save.proposals.iter().map(|p| p.id).max().unwrap_or(0) + 1;
        self.proposals = save.proposals;
        self.undo = None;
        self.campaign = save.campaign;
        self.turn_start = None;
        self.turn_start_snapshot = crate::session::TurnStart::default();
        self.acted_since_hero.clear();
        self.double_acted.clear();
        self.hero_roll_applied = None;
        self.rest_xp = None;
        self.sync_weapon_attacks_on_load();
        self.xp_log = save.xp_log;
        // Фамильяр опыт не копит: старые сейвы (до 0.10.5) давали ему опыт и повышение уровня.
        for c in self.party.iter_mut().filter(|c| !Session::earns_xp(c)) {
            c.profile.xp = None;
            c.profile.xp_next = None;
        }
        let ids: Vec<String> =
            self.party.iter().filter(|c| Session::earns_xp(c)).map(|c| c.id.clone()).collect();
        self.level_up_open = save.level_up_open.into_iter().filter(|id| ids.contains(id)).collect();
        // Снимок сцены из сейва: тот же ключ сцены — мастер видит те же изменения, что до
        // загрузки; старые сейвы без снимка собирают его заново.
        self.master_memo = save.master_memo;
        self.expected_roll = save.expected_roll;
        self.rests = save.rests;
        self.opening_turns = save.opening_turns;
        self.next_recruit_id = save.recruits.iter().map(|r| r.id).max().unwrap_or(0);
        self.recruits = save.recruits;
        self.battle_unrewarded = save.unrewarded_battle.is_some();
        self.battle_unrewarded_turns = 0;
        let (label, xp) = save.unrewarded_battle.unwrap_or_default();
        self.combat_xp_label = label;
        self.combat_xp_hint = xp;
        self.last_long_rest = save.last_long_rest;
        // Возраст серии считается от загрузки: счётчик ходов мастера в сейв не идёт.
        self.hero_series = save.hero_series.map(|(label, hits)| (self.master_turn, label, hits));
        self.city = None;
        self.tasks = save.tasks.into_iter().filter(|t| ids.contains(&t.character)).collect();
        self.chat_archive.clear();
        self.repair_links();
        self.repair_player_sections();
        self.turn_note_start = u64::MAX;
        self.met_unknown.clear();
        // Бой и очередь инициативы восстанавливаются: загрузка посреди боя продолжает его.
        self.initiative = save.initiative.into_iter().map(|e| (e.name, e.value)).collect();
        self.combat = save.combat;
        self.turn_out_of_game = false;
        self.turn_rolls.clear();
        self.last_turn_rolls = save.last_turn_rolls;
        self.chronicle_from = self.scene.day;
        self.turns_since_chronicle = 0;
        self.log(format!("Загружено сохранение: День {}", self.scene.day));

        Ok(LoadReport {
            format_version: save.format_version,
            day: self.scene.day,
            location: self.scene.location.clone(),
            supplemented: report,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::NoteLayer;
    use crate::master_ops::HpChange;
    use crate::rng::Xoshiro256;
    use crate::spellcasting::CastRequest;

    fn session() -> Session {
        Session::demo(Xoshiro256::from_seed(1))
    }

    /// Сохранение текущей сессии в виде, в каком его прочитает загрузка.
    fn round_trip(s: &Session) -> SaveData {
        let state = s.save_state();
        SaveData {
            format_version: state.format_version,
            scene: state.scene,
            party: state
                .party
                .iter()
                .map(|c| SavedCharacter {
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
                })
                .collect(),
            treasury: state.treasury,
            engine_log: state.engine_log,
            notes: state.notes,
            kb_overrides: state.kb_overrides,
            custom_cards: state.custom_cards,
            turns_without_notes: state.turns_without_notes,
            proposals: state.proposals,
            campaign: state.campaign,
            xp_log: state.xp_log,
            level_up_open: state.level_up_open,
            combat: state.combat,
            initiative: state.initiative,
            tasks: state.tasks,
            master_memo: state.master_memo,
            expected_roll: state.expected_roll,
            rests: state.rests,
            opening_turns: state.opening_turns,
            recruits: state.recruits,
            unrewarded_battle: state.unrewarded_battle,
            last_long_rest: state.last_long_rest,
            hero_series: state.hero_series,
            last_turn_rolls: state.last_turn_rolls,
        }
    }

    #[test]
    fn strange_level_up_in_chosen_class_survives_round_trip() {
        use crate::multiclass::{LevelCasting, LevelGain};
        use crate::profile::Feature;
        use crate::resource::RestKind;
        use crate::spellcasting::{Preparation, Progression};
        use crate::spells::SpellClass;
        let mut s = session();
        let need = {
            let m = s.xp_status().members.into_iter().find(|m| m.id == "pc.nikis").unwrap();
            m.xp_next.unwrap() - m.xp
        };
        s.award_xp(need, "проба").unwrap();
        s.take_rest(RestKind::Long);
        let before = s.character("pc.nikis").unwrap().clone();
        let gain = LevelGain {
            class: "warlock".into(),
            class_name: "Колдун".into(),
            subclass: None,
            hit_die: 8,
            hp_roll: None,
            hp_bonus: 0,
            casting: Some(LevelCasting {
                spell_class: SpellClass::Warlock,
                ability: crate::character::Ability::Charisma,
                progression: Progression::Pact,
                preparation: Preparation::Known,
                max_cantrips: 4,
                max_known: Some(10),
                max_prepared: None,
            }),
            features: vec![Feature {
                name: "Покровитель (Колдун 10)".into(),
                source: "Колдун 10".into(),
                text: "Умение 10 уровня.".into(),
                resource_id: None,
            }],
            proficiencies: Vec::new(),
        };
        let line = s.level_up_class("pc.nikis", gain).unwrap();
        assert!(line.contains("13 уровень"), "{line}");
        let after = s.character("pc.nikis").unwrap().clone();
        assert_eq!(after.level(), 13);
        let warlock = after.classes.iter().find(|c| c.class == "Колдун").unwrap();
        assert_eq!(warlock.level, 10);
        let con = before.abilities.modifier(crate::character::Ability::Constitution);
        assert_eq!(after.hit_points.max, before.hit_points.max + (5 + con) as u32);
        assert_eq!(after.profile.hit_dice[0].total, 13);
        assert_eq!(after.spellcasting.as_ref().unwrap().casters[0].level, 10);
        assert!(after.profile.features.iter().any(|f| f.name == "Покровитель (Колдун 10)"));
        // Новый уровень переживает сохранение: лист «Дома Стрэндж» пересобирается из правок.
        let save = round_trip(&s);
        let mut loaded = Session::demo(Xoshiro256::from_seed(9));
        let report = loaded.load(save).unwrap();
        assert!(report.supplemented.is_empty(), "{:?}", report.supplemented);
        let nikis = loaded.character("pc.nikis").unwrap();
        assert_eq!(nikis.level(), 13);
        assert_eq!(nikis.hit_points.max, after.hit_points.max);
        assert_eq!(nikis.profile.hit_dice[0].total, 13);
        assert_eq!(nikis.resource("pact.slots").unwrap().max(), 2);
        // Повышение закрыто до следующего порога.
        assert!(!loaded.xp_status().members.iter().find(|m| m.id == "pc.nikis").unwrap().open);
    }

    #[test]
    fn dynamic_state_survives_round_trip() {
        let mut s = session();
        s.change_hp("pc.nikis", HpChange::Damage(20)).unwrap();
        s.cast_spell("pc.nikis", &CastRequest::new("far-step")).unwrap();
        s.cast_spell(
            "pc.nikis",
            &CastRequest::new("counterspell").with_method(crate::CastMethod::Scroll),
        )
        .unwrap();
        s.set_condition("npc.corvus", "Отравлен", true).unwrap();
        s.add_item("pc.nikis", "Печать Вернера", 1, None, "Документы", "").unwrap();
        s.add_note(NoteLayer::Player, "Пароль", "Серый рассвет").unwrap();
        s.master_treasury_entry("gp", "shadow_ring", -80, "Ужин").unwrap();
        let save = round_trip(&s);

        let mut loaded = Session::demo(Xoshiro256::from_seed(9));
        let report = loaded.load(save).unwrap();
        assert!(report.supplemented.is_empty(), "{:?}", report.supplemented);
        let nikis = loaded.character("pc.nikis").unwrap();
        assert_eq!(nikis.hit_points.current, s.character("pc.nikis").unwrap().hit_points.current);
        assert_eq!(nikis.resource("pact.slots").unwrap().current(), 1);
        let scrolls = &nikis.spellcasting.as_ref().unwrap().scrolls;
        assert_eq!(scrolls.iter().find(|x| x.spell_id == "counterspell").unwrap().count, 1);
        assert!(nikis.inventory.find_item("Печать Вернера").is_ok());
        assert_eq!(loaded.character("npc.corvus").unwrap().profile.conditions, vec!["Отравлен"]);
        assert_eq!(loaded.treasury_view().total, s.treasury_view().total);
        assert_eq!(loaded.notes().len(), 1);
        // Номера продолжаются после загруженных.
        let id = loaded.add_note(NoteLayer::Master, "Ещё", "x").unwrap();
        assert_eq!(id, 2);
        assert!(loaded.master_undo_info().is_none());
    }

    #[test]
    fn static_sheet_comes_from_app_and_gaps_are_reported() {
        let s = session();
        let mut save = round_trip(&s);
        let gunther = save.party.iter_mut().find(|c| c.id == "npc.gunther").unwrap();
        gunther.resources = None;
        gunther.hit_points = Some(HitPoints { current: 500, max: 500, temporary: 0 });
        save.party.retain(|c| c.id != "npc.brokk");
        save.party.push(SavedCharacter {
            id: "npc.ghost".into(),
            hit_points: None,
            location: None,
            resources: None,
            spellcasting: None,
            profile: None,
            inventory: None,
            edits: Vec::new(),
        });
        let mut loaded = session();
        let report = loaded.load(save).unwrap();
        let gunther = loaded.character("npc.gunther").unwrap();
        assert_eq!(gunther.hit_points.current, 104);
        assert_eq!(gunther.hit_points.max, 104);
        assert_eq!(gunther.details().saves[0].total, 7);
        let text = report.supplemented.join("\n");
        assert!(text.contains("хиты 500"));
        assert!(text.contains("ресурсы — из приложения"));
        assert!(text.contains("Брокк"));
        assert!(text.contains("npc.ghost"));
    }

    #[test]
    fn nikis_level_twelve_2024() {
        let s = session();
        let n = s.character("pc.nikis").unwrap();
        assert_eq!(n.level(), 12);
        assert_eq!(n.proficiency_bonus(), 5);
        assert_eq!((n.hit_points.current, n.hit_points.max, n.hit_points.temporary), (59, 59, 11));
        assert_eq!(n.armor_class, 18);
        assert_eq!(n.profile.xp, Some(106_500));
        let book = n.spellbook().unwrap();
        assert_eq!(book.casters[0].save_dc, 17);
        assert_eq!(book.casters[0].attack_bonus, 9);
        assert_eq!(n.skill_total(crate::Skill::Deception), 12);
        assert_eq!(n.skill_total(crate::Skill::SleightOfHand), 17);
        assert_eq!(n.skill_total(crate::Skill::Perception), 6);
        let max = |id: &str| n.resource(id).unwrap().max();
        assert_eq!(max("feat.lucky"), 5);
        assert_eq!(max("species.heroic_inspiration"), 1);
        assert_eq!(max("warlock.magical_cunning"), 1);
        assert_eq!(max("invocation.tomb_of_levistus"), 1);
        assert_eq!(max("rogue.wails_from_the_grave"), 5);
        assert_eq!(max("feat.metamagic_adept"), 2);
        let pact = book.slots.iter().find(|s| s.pact).unwrap();
        assert_eq!((pact.level, pact.pool.max()), (5, 2));
        assert_eq!(n.profile.hit_dice[0].total, 12);
    }

    #[test]
    fn brokk_ram_2024() {
        let s = session();
        let b = s.character("npc.brokk").unwrap();
        let d = b.details();
        assert_eq!(b.proficiency_bonus(), 4);
        assert_eq!(
            d.saves.iter().find(|x| x.ability == crate::Ability::Strength).unwrap().total,
            9
        );
        assert_eq!(b.skill_total(crate::Skill::Athletics), 9);
        assert_eq!(b.skill_total(crate::Skill::Perception), 5);
        let hammer = &d.attacks[0];
        assert_eq!(hammer.to_hit, 10);
        assert_eq!(hammer.damage, "1d8+8 дробящий");
        assert_eq!(d.attacks[1].to_hit, 9);
        assert_eq!(b.resource("fighter.indomitable").unwrap().max(), 1);
        assert_eq!(b.resource("fighter.second_wind").unwrap().max(), 4);
        assert_eq!(b.resource("fighter.superiority").unwrap().max(), 5);
        assert_eq!((b.hit_points.max, b.armor_class, b.speed_ft), (124, 20, 30));
    }

    #[test]
    fn valeria_sheet_matches_rules() {
        let s = session();
        let v = s.character("npc.valeria").unwrap();
        let d = v.details();
        let attack = |name: &str| d.attacks.iter().find(|a| a.name == name).unwrap().clone();
        assert_eq!(attack("Кадило-булава").to_hit, 5);
        assert_eq!(attack("Кадило-булава").damage, "1d6+1 дробящий");
        let toll = attack("Погребальный звон");
        assert_eq!(toll.save_dc, Some(17));
        assert!(toll.damage.starts_with("2d8+5 некротический"));
        let book = v.spellbook().unwrap();
        assert_eq!(book.casters[0].save_dc, 17);
        assert_eq!(book.casters[0].attack_bonus, 10);
        assert_eq!(book.casters[0].prepared_count, Some(15));
        assert_eq!(v.skill_total(crate::Skill::Perception), 9);
        assert_eq!(v.skill_total(crate::Skill::Religion), 10);
        assert_eq!(v.skill_total(crate::Skill::Arcana), 6);
        assert_eq!(v.skill_total(crate::Skill::Persuasion), 4);
        assert_eq!(v.resource("cleric.channel_divinity").unwrap().max(), 3);
        assert_eq!(v.resource("cleric.divine_intervention").unwrap().max(), 1);
        assert_eq!(v.resource("slots.5").unwrap().max(), 2);
        assert_eq!(v.resource("cleric.sentinel").unwrap().max(), 5);
        assert_eq!(v.resource("cleric.eyes_of_grave").unwrap().max(), 5);
    }

    #[test]
    fn custom_campaign_round_trip_rebuilds_heroes() {
        use crate::creation::tests::wizard_spec;
        use crate::creation::Campaign;
        let campaign =
            Campaign {
                id: "camp.test".into(), title: "Проба".into(), heroes: vec![wizard_spec()]
            };
        let scene = Scene {
            day: 30,
            time: None,
            location: "Перекрёсток".into(),
            situation: String::new(),
            now: String::new(),
            mood: crate::session::Mood::Calm,
        };
        let mut s = Session::new_campaign(Xoshiro256::from_seed(4), campaign, scene, 30).unwrap();
        assert_eq!(s.party().len(), 1);
        assert_eq!(s.treasury().quantity("gp", "purse"), 30);
        s.character_mut("pc.hero").unwrap().hit_points.current = 7;
        let save = round_trip(&s);
        assert!(save.campaign.is_some());

        let mut other = session();
        let report = other.load(save).unwrap();
        assert_eq!(report.day, 30);
        assert_eq!(other.party().len(), 1);
        let hero = other.character("pc.hero").unwrap();
        assert_eq!(hero.hit_points.current, 7);
        assert_eq!(hero.hit_points.max, 20);
        assert_eq!(other.campaign().map(|c| c.title.as_str()), Some("Проба"));
        // Миграции «Дома Стрэндж» к своей кампании не применяются.
        assert!(report.supplemented.iter().all(|r| !r.contains("Валерия")));
        assert!(report.supplemented.iter().all(|r| !r.contains("правилам 2024 года")));
        assert!(other.party().iter().all(|c| !c.id.starts_with("npc.") && c.id != "pc.nikis"));
    }

    #[test]
    fn bad_saves_are_rejected_without_changes() {
        let mut s = session();
        let mut old = round_trip(&s);
        old.format_version = 2;
        assert!(matches!(s.load(old), Err(EngineError::InvalidSave(_))));
        let mut future = round_trip(&s);
        future.format_version = SAVE_FORMAT_VERSION + 1;
        assert!(s.load(future).is_err());
        let before = s.checkpoint();
        let mut broken = round_trip(&s);
        broken.treasury.record_unchecked_for_test("gp", "purse", -1_000_000);
        assert!(s.load(broken).is_err());
        assert_eq!(s.checkpoint(), before);
    }

    #[test]
    fn scene_memo_tasks_and_rests_survive_load() {
        let mut s = session();
        let companion = s
            .party()
            .iter()
            .find(|c| c.kind == crate::character::CharacterKind::Companion)
            .unwrap()
            .id
            .clone();
        s.move_character(&companion, "ратуша").unwrap();
        s.set_task(&companion, "найти капитана стражи").unwrap();
        s.take_rest(crate::resource::RestKind::Short);
        s.set_master_memo(crate::session::MasterMemo {
            key: "ключ".into(),
            system: "снимок".into(),
            baseline: vec![("pc|хиты".into(), "10".into())],
            last_note_id: 3,
        });
        let save = round_trip(&s);
        let mut t = session();
        t.load(save).unwrap();
        assert_eq!(t.master_memo().unwrap().key, "ключ");
        assert_eq!(t.master_memo().unwrap().baseline.len(), 1);
        assert_eq!(t.rest_count(), 1);
        assert_eq!(t.task_of(&companion).unwrap().text, "найти капитана стражи");
    }

    #[test]
    fn expected_roll_survives_round_trip() {
        let mut s = session();
        let roll = crate::session::ExpectedRoll {
            what: "Внимательность".into(),
            dice: String::new(),
            mode: "advantage".into(),
            count: 0,
            level: 0,
            target: "Арбалетчик".into(),
            ..Default::default()
        };
        s.set_expected_roll(Some(roll.clone()));
        let save = round_trip(&s);
        let mut t = session();
        t.load(save).unwrap();
        assert_eq!(t.expected_roll(), Some(&roll));
        s.set_expected_roll(None);
        let save = round_trip(&s);
        t.load(save).unwrap();
        assert_eq!(t.expected_roll(), None);
    }

    #[test]
    fn unrewarded_battle_survives_loading() {
        let mut s = session();
        let bandit =
            crate::NewFighter { name: "Бандит".into(), xp: 25, ..Default::default() };
        s.start_combat(vec![bandit], false, &[]).unwrap();
        s.end_combat("победа", None).unwrap();
        let mut t = session();
        t.load(round_trip(&s)).unwrap();
        assert!(t.battle_unrewarded());
        assert_eq!(t.combat_xp_hint(), 25);
        assert!(t.combat_xp_label.contains("Бандит"), "{}", t.combat_xp_label);
    }

    #[test]
    fn hero_series_survives_loading() {
        let mut s = session();
        s.master_turn = 7;
        let hits = vec![(true, "Арбалетчик 1".to_string()), (false, "Арбалетчик 2".to_string())];
        s.hero_series = Some((7, "атака: Палящий луч → Арбалетчик 1, 2".into(), hits));
        let mut t = session();
        t.load(round_trip(&s)).unwrap();
        assert_eq!(t.hero_series_hits("урон: Палящий луч (5 круг)"), Some(vec![true, false]));
    }
}
