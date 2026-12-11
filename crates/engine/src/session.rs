//! Игровая сессия: генератор кубов, сцена, отряд и казна.
//!
//! Один и тот же код обслуживает приложение (Tauri) и веб-версию, поэтому поведение
//! везде одинаковое.
//!
//! По механике кампании игрок сообщает только результат на кубе; модификаторы прибавляет
//! мастер, беря их из базы. Поэтому лоток кубов работает с «чистыми» бросками, а функции с
//! модификаторами ([`Session::roll_check`], [`Session::submit_player_roll`]) предназначены
//! для мастера и движка.

use crate::character::{Character, CharacterKind, CharacterSheet, HitPoints};
use crate::check::{roll_d20, D20Roll, Modifier, RollMode};
use crate::creation::{build_party, starting_treasury, Campaign};
use crate::error::EngineError;
use crate::expr::{DiceExpr, ExprRoll};
use crate::fixtures::{demo_party, demo_scene, demo_treasury};
use crate::knowledge::{CustomCard, KbCard, KbOverride, MasterNote};
use crate::master_ops::UndoPoint;
use crate::notation::resolve_player_d20;
use crate::resource::{ResourcePool, RestKind};
use crate::rng::{DiceRng, Xoshiro256};
use crate::sheet_edits::SheetProposal;
use crate::spellcasting::{
    CastOutcome, CastRequest, SlotRef, SlotRestoreOutcome, SpellEntry, SpellbookView,
};
use crate::treasury::{EntrySource, NewEntry, Treasury, TreasuryView};

/// ID ресурса черты «Везунчик».
pub const LUCKY_ID: &str = "feat.lucky";

/// Версия формата сохранения (10 — листы «Дома Стрэндж» по правилам 2024 года, День 98).
pub const SAVE_FORMAT_VERSION: u32 = 10;

/// Самый старый формат, который загружается (сохранения 0.9.14 / 0.10.0 — листы 2024 года).
pub const MIN_SAVE_FORMAT: u32 = 10;

/// Сколько последних записей журнала движка хранится (и передаётся мастеру).
pub const ENGINE_LOG_LIMIT: usize = 12;

/// Настроение сцены — по нему приложение выбирает фоновую музыку.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mood {
    /// Обычная сцена: разговоры, город, отдых.
    #[default]
    Calm,
    /// Путешествие (днём или ночью — по времени сцены).
    Travel,
    /// Бой.
    Battle,
}

impl Mood {
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_lowercase().as_str() {
            "calm" => Some(Self::Calm),
            "travel" => Some(Self::Travel),
            "battle" => Some(Self::Battle),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Calm => "спокойная сцена",
            Self::Travel => "путешествие",
            Self::Battle => "бой",
        }
    }
}

/// Текущая сцена.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scene {
    /// Игровой день кампании.
    pub day: u32,
    /// Время суток, если известно.
    pub time: Option<String>,
    /// Где находится персонаж игрока.
    pub location: String,
    /// Обстановка для мастера: что произошло накануне и что запланировано, чтобы ИИ
    /// начинал сцену с фактов кампании, а не придумывал её заново.
    #[cfg_attr(feature = "serde", serde(default))]
    pub situation: String,
    /// Живая сводка: 2–4 строки «что сейчас» — мастер обновляет её каждый ход, движок ставит
    /// её в конец запроса. Игрок видит сводку в «Обстановке» и может поправить.
    #[cfg_attr(feature = "serde", serde(default))]
    pub now: String,
    /// Настроение сцены (музыка).
    #[cfg_attr(feature = "serde", serde(default))]
    pub mood: Mood,
}

impl Scene {
    /// Время сцены в часах «ЧЧ:ММ»: слово («утро») — опорный час части суток, непонятная
    /// запись — без времени.
    pub fn normalize_time(&mut self) {
        if let Some(time) = self.time.take() {
            self.time = crate::clock::normalize(&time);
        }
    }

    /// Время для игрока и мастера: часть суток («позднее утро»).
    pub fn time_shown(&self) -> String {
        crate::clock::shown(self.time.as_deref())
    }
}

/// Второй куб d20 чертой «Везунчик» (правила 2024 года — преимущество: из двух кубов берётся
/// больший; сравнивает интерфейс, у которого есть первый бросок).
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LuckyReroll {
    /// Значение второго куба d20.
    pub value: u32,
    /// Состояние зарядов после переброса.
    pub lucky: ResourcePool,
}

/// Что восстановил отдых у одного персонажа.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestedCharacter {
    pub id: String,
    pub name: String,
    pub restored: Vec<String>,
}

/// Итог отдыха отряда.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestResult {
    pub kind: RestKind,
    pub characters: Vec<RestedCharacter>,
    /// Длительный отдых выплатил журнал опыта (0.11.1): строка начисления, как у мастера.
    pub xp: Option<String>,
}

/// Карточка персонажа в окне «Отряд».
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartyMember {
    pub id: String,
    pub kind: CharacterKind,
    pub name: String,
    /// «Плут 3 / Колдун 7» или вид для фамильяра.
    pub summary: String,
    /// Вид (раса): строка между именем и классом на карточке.
    pub race: String,
    /// Пол: «m», «f» или пусто.
    pub gender: String,
    pub level: u32,
    pub hit_points: HitPoints,
    pub armor_class: i32,
    pub location: String,
    /// Название места для окна «Отряд» (карточка базы по id места, иначе как записано).
    pub location_name: String,
    /// Находится ли персонаж там же, где персонаж игрока.
    pub in_scene: bool,
    /// Ресурсы для значков на карточке (не больше трёх).
    pub key_resources: Vec<ResourcePool>,
    /// Поручение спутника (зачем он ушёл из сцены).
    pub task: Option<String>,
    /// Погиб (три провала спасбросков от смерти или слово мастера), 0.11.3.
    pub dead: bool,
    /// Погиб меньше минуты назад: «Возрождение» ещё вернёт (решение владельца 11.12.2026 —
    /// гибель героя заканчивает кампанию, только когда окно прошло).
    #[cfg_attr(feature = "serde", serde(default))]
    pub revivable: bool,
}

/// Окно «Отряд»: сцена, участники, итог казны.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartyView {
    pub scene: Scene,
    /// Название места сцены (карточка базы по id, иначе как записано).
    pub place: String,
    pub members: Vec<PartyMember>,
    pub treasury_name: String,
    pub treasury_total: i64,
}

/// Состояние движка для файла сохранения.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveState {
    pub format_version: u32,
    pub scene: Scene,
    pub party: Vec<Character>,
    pub treasury: Treasury,
    pub engine_log: Vec<String>,
    pub notes: Vec<MasterNote>,
    pub kb_overrides: Vec<KbOverride>,
    pub custom_cards: Vec<CustomCard>,
    pub turns_without_notes: u32,
    pub proposals: Vec<SheetProposal>,
    /// Своя кампания с созданными героями; `None` — кампания «Дом Стрэндж».
    pub campaign: Option<Campaign>,
    /// Журнал опыта: пометки мастера до начисления.
    pub xp_log: Vec<crate::experience::XpNote>,
    /// Кому открыто повышение уровня (после длительного отдыха).
    pub level_up_open: Vec<String>,
    /// Текущий бой.
    pub combat: Option<crate::combat::Combat>,
    /// Очередь инициативы текущего боя.
    pub initiative: Vec<crate::combat::InitiativeEntry>,
    /// Поручения спутников.
    pub tasks: Vec<crate::tasks::CompanionTask>,
    /// Снимок сцены мастера: после загрузки «изменения с начала сцены» те же, что до неё.
    pub master_memo: Option<MasterMemo>,
    /// Бросок игрока, объявленный мастером (0.10.8).
    pub expected_roll: Option<ExpectedRoll>,
    /// Отдыхов за игру (часть ключа сцены снимка).
    pub rests: u64,
    /// Спокойное начало кампании (0.11.1): сколько ходов мастера ещё идёт вступление.
    pub opening_turns: u32,
    /// Предложения мастера принять в отряд (0.11.2).
    pub recruits: Vec<crate::recruit::RecruitRequest>,
    /// Закрытый бой без пометки опыта: что за бой и опыт по бестиарию (0.11.2).
    pub unrewarded_battle: Option<(String, u32)>,
    /// Начало последнего длительного отдыха в минутах игры (0.11.2).
    pub last_long_rest: Option<i64>,
    /// Серия атак героя (лучи, Дополнительная атака) до броска урона: подпись атаки и попадания
    /// с целями (0.12.0: после перезапуска урон «8d6» не раскладывался по лучам).
    pub hero_series: Option<(String, Vec<(bool, String)>)>,
    /// Броски мастера прошлого хода (0.13.0): после загрузки «[БРОСКИ ПРОШЛОГО ХОДА]» те же.
    pub last_turn_rolls: Vec<String>,
}

/// Заявка игрока этого хода — для проверки ответа мастера (25.11.2026). В сохранение не идёт.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TurnAsk {
    /// Бросок игрока, итог которого посчитал движок.
    pub roll: Option<PlayerRoll>,
    /// Игрок просит описать или продолжить сцену.
    pub describe: bool,
    /// Вступление новой игры.
    pub opening: bool,
}

/// Откуда взялся бросок игрока (0.10.8).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PlayerRollSource {
    /// Путь A: мастер объявил бросок (`expect_roll`), число — в заявке.
    #[default]
    Declared,
    /// Путь B: в заявке навык рядом с числом.
    Pair,
    /// Путь C: мастер попросил итог командой `roll_total`.
    Total,
}

/// Бросок игрока: кубы из заявки и модификатор по листу героя.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlayerRoll {
    /// «Внимательность», «спасбросок МДР», «урон: Длинный меч».
    pub label: String,
    /// Кубы, которые взял движок: d20 — один выбранный, урон — все кубы (или их сумма).
    pub dice: Vec<i32>,
    pub modifier: i32,
    /// Бросок d20 (а не урон).
    pub d20: bool,
    /// «с преимуществом (18 и 7)», «с помехой» — пусто без режима.
    pub mode: String,
    pub source: PlayerRollSource,
    /// Несколько бросков за раз (лучи, мультиатака, урон по попаданиям): кубы каждого броска
    /// суммой, без модификатора. Пусто — один бросок.
    pub each: Vec<i32>,
    /// Игрок назвал итог («17 общее»): число в `dice` — итог, модификатор не прибавляется.
    pub given_total: bool,
}

impl PlayerRoll {
    pub fn total(&self) -> i32 {
        if self.given_total {
            return self.dice.iter().sum();
        }
        if !self.each.is_empty() {
            return self.each.iter().map(|x| x + self.modifier).sum();
        }
        self.dice.iter().sum::<i32>() + self.modifier
    }

    /// Итоги по отдельности: несколько бросков — по каждому, один бросок — его итог.
    pub fn totals(&self) -> Vec<i32> {
        if self.each.is_empty() || self.given_total {
            vec![self.total()]
        } else {
            self.each.iter().map(|x| x + self.modifier).collect()
        }
    }

    /// Натуральный результат d20 (одного броска).
    pub fn natural(&self) -> Option<i32> {
        if self.d20 && self.each.is_empty() && !self.given_total {
            self.dice.first().copied()
        } else {
            None
        }
    }
}

/// Спокойное начало кампании: ходов мастера во вступлении и из них — ходов погружения.
pub const OPENING_TURNS: u32 = 8;
pub const OPENING_CALM: u32 = 5;

/// Серия атак героя одним броском: ход мастера, атака, по каждому попаданию — крит ли и цель.
pub(crate) type HeroSeries = (u64, String, Vec<(bool, String)>);

/// Короткоживущие следы хода, которые отмена хода возвращает к его началу (0.12.0): объявленный
/// бросок, положенный спасбросок спутников, серия атак героя прошлого хода.
#[derive(Debug, Clone, Default)]
pub(crate) struct TurnStart {
    pub(crate) expected: Option<ExpectedRoll>,
    pub(crate) death_save_due: bool,
    pub(crate) hero_series: Option<HeroSeries>,
    pub(crate) hero_last_attack: Option<(u64, bool)>,
    pub(crate) acted_since_hero: Vec<String>,
}

/// Бросок, объявленный мастером (`expect_roll`, 0.10.8): что бросает игрок. Живёт до
/// следующей заявки игрока; идёт в сохранение.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExpectedRoll {
    /// Навык, «спасбросок ЛОВ», характеристика, «атака: …», «урон: …».
    pub what: String,
    /// Кубы без модификатора («2d6», «d4»); пусто — d20.
    #[cfg_attr(feature = "serde", serde(default))]
    pub dice: String,
    /// "advantage", "disadvantage" или пусто.
    #[cfg_attr(feature = "serde", serde(default))]
    pub mode: String,
    /// Сколько бросков за раз (лучи, мультиатака, попадания); 0 и 1 — один.
    #[cfg_attr(feature = "serde", serde(default))]
    pub count: u32,
    /// Круг ячейки для заклинания (0 — по листу: договор — круг договора, иначе — круг заклинания).
    #[cfg_attr(feature = "serde", serde(default))]
    pub level: u8,
    /// Цель атаки или урона героя («атака: Кинжал → Арбалетчик», 0.11.1); пусто — не названа.
    #[cfg_attr(feature = "serde", serde(default))]
    pub target: String,
    /// d4 «Благословения» (+) или «Порчи» (−), брошенный движком при объявлении (0.13.0): идёт
    /// в итог броска героя.
    #[cfg_attr(feature = "serde", serde(default))]
    pub bonus: i32,
    /// Почему режим и прибавка: «помеха: атакующий лежит; +d4 «Благословения»».
    #[cfg_attr(feature = "serde", serde(default))]
    pub note: String,
}

/// Состояние сессии.
#[derive(Debug, Clone)]
pub struct Session {
    pub(crate) rng: Xoshiro256,
    pub(crate) scene: Scene,
    pub(crate) party: Vec<Character>,
    pub(crate) treasury: Treasury,
    /// Последние действия движка: что сделано, что отклонено и почему.
    pub(crate) engine_log: Vec<String>,
    /// Записи мастера в базу знаний.
    pub(crate) notes: Vec<MasterNote>,
    pub(crate) next_note_id: u64,
    /// Статусы карточек базы, изменённые по ходу игры.
    pub(crate) kb_overrides: Vec<KbOverride>,
    /// Указатель карточек базы (из интерфейса; в сохранение не попадает).
    pub(crate) kb_cards: Vec<KbCard>,
    /// Карточки, созданные по ходу игры.
    pub(crate) custom_cards: Vec<CustomCard>,
    /// Ходов мастера подряд без записей в базу (для напоминания).
    pub(crate) turns_without_notes: u32,
    /// Предложения мастера изменить лист, ждущие решения игрока.
    pub(crate) proposals: Vec<SheetProposal>,
    pub(crate) next_proposal_id: u64,
    /// Последний ход мастера, который можно отменить.
    pub(crate) undo: Option<Box<UndoPoint>>,
    /// Своя кампания; `None` — «Дом Стрэндж».
    pub(crate) campaign: Option<Campaign>,
    /// Снимок сцены для мастера (идёт в сохранение с 0.10.2).
    pub(crate) master_memo: Option<MasterMemo>,
    /// Отдыхов за игру: отдых начинает новую сцену для снимка.
    pub(crate) rests: u64,
    /// С какого дня в этой игре ведётся хроника по дням (новая игра или загрузка).
    pub(crate) chronicle_from: u32,
    /// Ходов мастера подряд без обновления пересказа текущего дня.
    pub(crate) turns_since_chronicle: u32,
    /// Сколько ходов подряд не менялись время суток и день: мастеру запрещено перематывать
    /// время, и он иногда держит сцену в одном «утре» всю игру.
    pub(crate) turns_since_time: u32,
    /// Номер хода мастера (растёт при каждом завершённом ходе; в сохранение не попадает).
    pub(crate) master_turn: u64,
    /// В каком ходу мастера записана сводка «СЕЙЧАС» (`None` — до загрузки или от игрока раньше).
    pub(crate) now_turn: Option<u64>,
    /// В каком ходу сцена «перескочила»: новое место, день, сон, скачок времени больше часа.
    pub(crate) scene_jump_turn: Option<u64>,
    /// Предложения мастера принять персонажа в отряд (ждут листа; в сохранение не попадают).
    pub(crate) recruits: Vec<crate::recruit::RecruitRequest>,
    pub(crate) next_recruit_id: u64,
    /// Журнал опыта: пометки мастера, за что положен опыт (до начисления).
    pub(crate) xp_log: Vec<crate::experience::XpNote>,
    /// Кому открыто повышение уровня (порог пройден и был длительный отдых).
    pub(crate) level_up_open: Vec<String>,
    /// Команды мастера, уже выполненные в текущем ходу (канонический JSON) — чтобы при
    /// исправлении отказов не выполнить то же самое второй раз. В сохранение не идёт.
    pub(crate) turn_commands: Vec<String>,
    /// Заявка игрока этого хода (бросок, просьба описать, вступление).
    pub(crate) turn_ask: TurnAsk,
    /// Бросок, объявленный мастером для следующей заявки игрока (идёт в сохранение).
    pub(crate) expected_roll: Option<ExpectedRoll>,
    /// В этом ходу кому-то нанесли урон — признак, что бой идёт.
    pub(crate) turn_damage: bool,
    /// Сколько ходов подряд в бою никто не получал урона: мастер мог забыть сменить музыку,
    /// когда бой кончился не победой (герой сбежал, враги разошлись).
    pub(crate) quiet_battle_turns: u8,
    /// В прошлый ход шёл бой (настроение «бой»).
    pub(crate) battle_seen: bool,
    /// Бой кончился, а пометки опыта за него ещё нет — движок напоминает мастеру.
    pub(crate) battle_unrewarded: bool,
    /// Ходов мастера с конца боя без пометки опыта; на третьем пометку пишет движок (0.11.2).
    pub(crate) battle_unrewarded_turns: u8,
    /// Чем был последний закрытый бой («Бой (место) с: …») — для пометки опыта движком.
    pub(crate) combat_xp_label: String,
    /// NPC из «Мира» или журнала мастера, названные в рассказе, без карточки игрока
    /// «Известные NPC»: id карточки и сколько ходов уже напоминали (в сохранение не идёт).
    pub(crate) met_unknown: Vec<(String, u8)>,
    /// Спутники, ушедшие или оставшиеся в рассказе прошлого хода без `move` (0.13.0; в
    /// сохранение не идёт).
    pub(crate) unmoved: Vec<String>,
    /// Номер первой записи базы в текущем ходу мастера.
    pub(crate) turn_note_start: u64,
    /// Броски мастера этого хода и прошлого (строки с подписями) — подсказка мастеру.
    pub(crate) turn_rolls: Vec<String>,
    pub(crate) last_turn_rolls: Vec<String>,
    /// Инициатива участников текущего боя (подписанные броски мастера) — подсказка мастеру.
    pub(crate) initiative: Vec<(String, i64)>,
    pub(crate) initiative_noted: bool,
    /// Пул кубов хода: движок бросает его заранее и показывает мастеру; выражения мастера
    /// `[[1d8+3]]` считаются из него по порядку (в сохранение не попадает).
    pub(crate) dice_pool: DicePool,
    /// Текущий бой (пак 0.10.1): участники, журнал, счёт урона. Идёт в сохранение.
    pub(crate) combat: Option<crate::combat::Combat>,
    /// Ход — разговор вне игры (счётчик затихшего боя стоит).
    pub(crate) turn_out_of_game: bool,
    /// Опыт за противников последнего закрытого боя по бестиарию.
    pub(crate) combat_xp_hint: u32,
    /// Настройка игры «Броски только через лоток» (не в сейве: настройка устройства).
    tray_only: bool,
    /// Поручения спутников (0.10.2).
    pub(crate) tasks: Vec<crate::tasks::CompanionTask>,
    /// Старый чат вне окна истории мастера — для поиска `query chat`. Не сохраняется: интерфейс
    /// присылает его перед ходом мастера.
    pub(crate) chat_archive: Vec<ChatLine>,
    /// Состояние до начала хода мастера (до бросков игрока и мастера): отмена хода откатывает
    /// и броски этого хода (0.11.1). Снимается при итоге хода; в сохранение не идёт.
    pub(crate) turn_start: Option<crate::master_ops::Checkpoint>,
    /// Следы хода к его началу (для отмены хода, 0.12.0).
    pub(crate) turn_start_snapshot: TurnStart,
    /// Ход мастера с коротким отдыхом: спросить игрока о костях хитов спутников (0.12.0).
    pub(crate) hit_dice_offer_turn: Option<u64>,
    /// Ход мастера последней пометки опыта: та же пометка ходом позже — повтор (0.12.0).
    pub(crate) last_xp_note_turn: Option<u64>,
    /// Бросок героя, уже внесённый в бой в этом ходу мастера (номер хода, ключ броска, строка
    /// для мастера, урон по цели) — повтор запроса после сбоя связи не вносит его второй раз.
    pub(crate) hero_roll_applied: Option<HeroRollApplied>,
    /// Атаки по участникам боя в этом и прошлом ходу мастера — урон после промаха движок не
    /// списывает (0.11.2).
    pub(crate) turn_attacks: Vec<crate::combat::AttackOutcome>,
    /// Рассказ мастера текущего хода (двухшаговый ход: второй шаг присылает только команды, а
    /// бросок, названный словами, движок ищет в рассказе — 0.11.2).
    pub(crate) turn_narration: String,
    /// Рассказ хода до команд: спутник, который по рассказу «остаётся» или «стережёт», со
    /// сценой не уходит (0.12.0).
    pub(crate) turn_story: String,
    /// Бойцы, что сходили готовыми атаками после последнего действия героя (0.12.0, тест на
    /// Sonnet: ветеран бил в конце хода и снова в начале следующего, до хода героя).
    pub(crate) acted_since_hero: Vec<String>,
    /// Бойцы, сходившие в последнем ходу мастера второй раз до хода героя — для переспроса.
    pub(crate) double_acted: Vec<String>,
    /// Строки исходов готовых атак этого хода: переписанный проверкой ход без них не берётся.
    pub(crate) turn_outcomes: Vec<String>,
    /// Команды, которые мастер написал в рассказе двухшагового хода (0.11.2): лечение, которое
    /// второй шаг потерял, движок выполняет сам. В сохранение не идёт.
    pub(crate) turn_written: String,
    /// Последняя атака героя: ход мастера и крит ли (натуральная 20). В сохранение не идёт.
    pub(crate) hero_last_attack: Option<(u64, bool)>,
    /// Попадания последней серии атак героя одним броском (лучи): ход мастера, атака, крит
    /// по каждому попаданию — урон за них игрок бросает одним броском (0.11.3). В сохранение
    /// идёт без хода мастера (0.12.0).
    pub(crate) hero_series: Option<HeroSeries>,
    /// Последний понятый город сцены: место без города («Обитель у Соляных ворот») берёт его.
    pub(crate) city: Option<String>,
    /// В этом ходу мастера в бою действовал кто-то кроме героя — прошёл раунд для срока
    /// «Возрождения» (0.11.3). В сохранение не идёт.
    pub(crate) turn_others_acted: bool,
    /// Прошёл раунд боя: спутники на 0 хитов бросят спасбросок от смерти в начале хода.
    pub(crate) death_save_due: bool,
    /// Готовые атаки бойцов этого хода мастера (пак 0.12.0, H2). В сохранение не идут.
    pub(crate) prepared: Option<crate::prepared::Prepared>,
    /// Начало последнего длительного отдыха в минутах игры (день × сутки + время), 0.11.2.
    pub(crate) last_long_rest: Option<i64>,
    /// Урон членам отряда по броскам пула, записанный движком в этом ходу: (ход, id, урон) —
    /// команда hp второго шага с тем же уроном не списывает его второй раз (0.11.2).
    pub(crate) pool_damage: Vec<(u64, String, u32)>,
    /// Длительный отдых в этом ходу мастера выплатил журнал опыта: (ход, опыт каждому).
    pub(crate) rest_xp: Option<(u64, u32)>,
    /// Спокойное начало кампании: сколько ходов мастера ещё идёт вступление (идёт в сохранение).
    pub(crate) opening_turns: u32,
}

/// Бросок героя, внесённый движком в бой в текущем ходу мастера.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeroRollApplied {
    pub turn: u64,
    pub key: String,
    pub note: Option<String>,
    /// Урон по цели: (имя цели, урон) — подписанный бросок мастера с тем же уроном героя не
    /// списывается второй раз.
    pub damage: Option<(String, i64)>,
    /// Лечение члена отряда по броску игрока: (id, хиты) — команда hp мастера с тем же
    /// лечением не лечит второй раз (0.11.2).
    pub heal: Option<(String, u32)>,
    /// Итог броска героя для чата игрока: «атака: Никис → Голем — 28 (попадание, крит)»
    /// (0.11.3: в рассказе были видны броски Корвуса, а атаки и урон героя — нет).
    pub shown: Option<String>,
}

/// Сообщение старого чата для поиска мастером.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChatLine {
    pub id: u64,
    /// «player» или «master».
    pub author: String,
    pub text: String,
}

/// Кубы пула хода: d20, d12, d10, d8, d6, d4.
pub const POOL_SIDES: [u32; 6] = [20, 12, 10, 8, 6, 4];

/// Заранее брошенные кубы хода. Значения берутся по порядку; израсходованные не возвращаются.
/// Кубы — по порядку [`POOL_SIDES`]; без кортежей и словарей: так wasm-сборка для веб-версии
/// не получает невыровненных записей в память.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DicePool {
    /// Значения каждого куба из [`POOL_SIDES`] (в порядке выдачи).
    pub values: Vec<Vec<u32>>,
    /// Сколько значений каждого куба уже взято.
    pub used: [usize; POOL_SIDES.len()],
}

impl DicePool {
    fn slot(sides: u32) -> Option<usize> {
        POOL_SIDES.iter().position(|&s| s == sides)
    }

    /// Значения куба, ещё не взятые.
    pub fn remaining(&self, sides: u32) -> &[u32] {
        let Some(i) = Self::slot(sides) else { return &[] };
        self.values.get(i).and_then(|v| v.get(self.used[i]..)).unwrap_or(&[])
    }

    /// Все значения пула (для проверки «чисел не от движка»).
    pub fn faces(&self) -> Vec<u32> {
        self.values.iter().flatten().copied().collect()
    }

    /// Пул строками: «d20: 14, 3, …».
    pub fn lines(&self) -> Vec<String> {
        POOL_SIDES
            .iter()
            .zip(&self.values)
            .map(|(sides, values)| {
                let values: Vec<String> = values.iter().map(u32::to_string).collect();
                format!("d{sides}: {}", values.join(", "))
            })
            .collect()
    }

    fn take(&mut self, sides: u32) -> Option<u32> {
        let value = self.remaining(sides).first().copied()?;
        if let Some(i) = Self::slot(sides) {
            self.used[i] += 1;
        }
        Some(value)
    }
}

/// Кубы из пула хода, а когда пул кончился — от генератора сессии.
struct PoolRng<'a> {
    pool: &'a mut DicePool,
    rng: &'a mut Xoshiro256,
}

impl DiceRng for PoolRng<'_> {
    fn roll_die(&mut self, sides: u32) -> u32 {
        self.pool.take(sides).unwrap_or_else(|| self.rng.roll_die(sides))
    }
}

/// Снимок сцены, который мастер получает неизменным до смены сцены, и состояние на момент
/// снимка — для списка изменений за ход. Формат содержимого задаёт крейт мастера.
/// Идёт в сохранение (0.10.2).
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MasterMemo {
    /// Ключ сцены: день, место, кто в сцене, отдыхи.
    pub key: String,
    /// Системный текст мастера на эту сцену.
    pub system: String,
    /// Состояние на момент снимка: «поле» → «значение».
    pub baseline: Vec<(String, String)>,
    /// Последний номер записи базы знаний на момент снимка.
    pub last_note_id: u64,
}

impl Session {
    /// Бросок одного куба генератором сессии (0.13.0: d4 «Благословения» героя).
    pub fn roll_die(&mut self, sides: u32) -> u32 {
        use crate::rng::DiceRng;
        self.rng.roll_die(sides)
    }

    pub fn new(
        rng: Xoshiro256,
        mut scene: Scene,
        party: Vec<Character>,
        treasury: Treasury,
    ) -> Self {
        scene.normalize_time();
        let day = scene.day;
        Self {
            rng,
            scene,
            party,
            treasury,
            engine_log: Vec::new(),
            notes: Vec::new(),
            next_note_id: 1,
            kb_overrides: Vec::new(),
            kb_cards: Vec::new(),
            custom_cards: Vec::new(),
            turns_without_notes: 0,
            proposals: Vec::new(),
            next_proposal_id: 1,
            undo: None,
            campaign: None,
            master_memo: None,
            rests: 0,
            chronicle_from: day,
            turns_since_chronicle: 0,
            turns_since_time: 0,
            master_turn: 0,
            now_turn: None,
            scene_jump_turn: None,
            recruits: Vec::new(),
            next_recruit_id: 0,
            xp_log: Vec::new(),
            level_up_open: Vec::new(),
            turn_commands: Vec::new(),
            turn_ask: TurnAsk::default(),
            expected_roll: None,
            turn_damage: false,
            quiet_battle_turns: 0,
            battle_seen: false,
            battle_unrewarded: false,
            battle_unrewarded_turns: 0,
            combat_xp_label: String::new(),
            met_unknown: Vec::new(),
            unmoved: Vec::new(),
            turn_note_start: u64::MAX,
            turn_rolls: Vec::new(),
            last_turn_rolls: Vec::new(),
            initiative: Vec::new(),
            initiative_noted: false,
            dice_pool: DicePool::default(),
            combat: None,
            turn_out_of_game: false,
            combat_xp_hint: 0,
            tray_only: false,
            tasks: Vec::new(),
            chat_archive: Vec::new(),
            turn_start: None,
            turn_start_snapshot: TurnStart::default(),
            hero_roll_applied: None,
            turn_attacks: Vec::new(),
            turn_narration: String::new(),
            turn_story: String::new(),
            acted_since_hero: Vec::new(),
            double_acted: Vec::new(),
            turn_outcomes: Vec::new(),
            turn_written: String::new(),
            hero_last_attack: None,
            hero_series: None,
            city: None,
            turn_others_acted: false,
            death_save_due: true,
            hit_dice_offer_turn: None,
            last_xp_note_turn: None,
            prepared: None,
            last_long_rest: None,
            pool_damage: Vec::new(),
            rest_xp: None,
            opening_turns: 0,
        }
    }

    /// Спокойное начало новой кампании (0.11.1): первые ходы мастера — погружение без
    /// навязанных заданий и сроков; `0` — выключить.
    pub fn set_opening_turns(&mut self, turns: u32) {
        self.opening_turns = turns.min(OPENING_TURNS);
    }

    /// Рассказ мастера текущего хода (до итога хода).
    pub fn turn_narration(&self) -> &str {
        &self.turn_narration
    }

    /// Команды из рассказа хода (двухшаговый ход).
    pub fn turn_written(&self) -> &str {
        &self.turn_written
    }

    pub fn set_turn_written(&mut self, written: &str) {
        self.turn_written = written.to_string();
    }

    /// Напоминание мастеру о спокойном начале кампании (пока идут ходы вступления).
    pub fn opening_hint(&self) -> Option<String> {
        if self.opening_turns == 0 {
            return None;
        }
        let n = OPENING_TURNS.saturating_sub(self.opening_turns) + 1;
        Some(if n <= OPENING_CALM {
            format!(
                "Начало кампании: погружение, ход {n} из {OPENING_CALM}. Обычный день героя по \
предыстории, 1–2 зацепки фоном (слух, деталь, обрывок разговора); без навязанных заданий от \
незнакомцев, без сроков и таймеров, без схваток, если герой не начнёт сам."
            )
        } else {
            format!(
                "Начало кампании: ход {n}. Если герой ещё ни за что не взялся — зацепка может \
подойти ближе (к нему обращаются, рядом что-то происходит), но с выбором и без угроз «до вечера»."
            )
        })
    }

    /// Снимок сцены мастера (если уже собран).
    pub fn master_memo(&self) -> Option<&MasterMemo> {
        self.master_memo.as_ref()
    }

    /// Запомнить снимок сцены мастера.
    pub fn set_master_memo(&mut self, memo: MasterMemo) {
        self.master_memo = Some(memo);
    }

    /// Старый чат вне окна истории мастера (интерфейс присылает его перед ходом).
    pub fn set_chat_archive(&mut self, lines: Vec<ChatLine>) {
        self.chat_archive = lines
            .into_iter()
            .filter(|l| {
                matches!(l.author.as_str(), "player" | "master") && !l.text.trim().is_empty()
            })
            .collect();
    }

    /// Старый чат для поиска `query chat`.
    pub fn chat_archive(&self) -> &[ChatLine] {
        &self.chat_archive
    }

    /// Сколько раз отряд отдыхал за игру.
    pub fn rest_count(&self) -> u64 {
        self.rests
    }

    /// Новая кампания с созданными героями: отряд собирается из листов, казна — из стартового
    /// золота. Место появления у всех героев — место сцены.
    pub fn new_campaign(
        rng: Xoshiro256,
        campaign: Campaign,
        scene: Scene,
        gold: u32,
    ) -> Result<Self, EngineError> {
        let party = build_party(&campaign, &scene.location)?;
        let treasury = starting_treasury(scene.day, gold);
        let mut session = Self::new(rng, scene, party, treasury);
        session.log(format!("Новая кампания «{}»: День {}", campaign.title, session.scene.day));
        session.campaign = Some(campaign);
        Ok(session)
    }

    /// Начинает свою кампанию вместо текущей игры. Генератор кубов и указатель базы знаний
    /// остаются текущими. При ошибке игра не меняется.
    pub fn start_campaign(
        &mut self,
        campaign: Campaign,
        scene: Scene,
        gold: u32,
    ) -> Result<(), EngineError> {
        let mut next = Self::new_campaign(self.rng.clone(), campaign, scene, gold)?;
        next.kb_cards = std::mem::take(&mut self.kb_cards);
        *self = next;
        Ok(())
    }

    /// Начинает кампанию «Дом Стрэндж» с начала (демо-данные приложения).
    pub fn restart_demo(&mut self) {
        let mut next = Self::demo(self.rng.clone());
        next.kb_cards = std::mem::take(&mut self.kb_cards);
        *self = next;
    }

    /// Своя кампания (если игра не «Дом Стрэндж»).
    pub fn campaign(&self) -> Option<&Campaign> {
        self.campaign.as_ref()
    }

    /// Сессия кампании «Дом Стрэндж» на утро Дня 98.
    pub fn demo(rng: Xoshiro256) -> Self {
        Self::new(rng, demo_scene(), demo_party(), demo_treasury())
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    pub fn party(&self) -> &[Character] {
        &self.party
    }

    fn player_mut(&mut self) -> Result<&mut Character, EngineError> {
        self.party
            .iter_mut()
            .find(|c| c.kind == CharacterKind::Player)
            .ok_or_else(|| EngineError::CharacterNotFound("персонаж игрока".into()))
    }

    pub(crate) fn character_mut(&mut self, id: &str) -> Result<&mut Character, EngineError> {
        self.party
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or_else(|| EngineError::CharacterNotFound(id.to_string()))
    }

    /// Начало нового хода мастера: список выполненных команд пуст.
    pub fn begin_turn_commands(&mut self) {
        self.turn_commands.clear();
        self.turn_note_start = self.next_note_id;
    }

    /// Такая команда уже выполнена в этом ходу.
    pub fn turn_command_done(&self, key: &str) -> bool {
        self.turn_commands.iter().any(|c| c == key)
    }

    /// Заявка игрока этого хода.
    pub fn turn_ask(&self) -> &TurnAsk {
        &self.turn_ask
    }

    /// Запоминает заявку игрока этого хода.
    pub fn set_turn_ask(&mut self, ask: TurnAsk) {
        self.turn_ask = ask;
    }

    /// Броски игрока — только записи лотка (настройка игры).
    pub fn tray_only(&self) -> bool {
        self.tray_only
    }

    pub fn set_tray_only(&mut self, on: bool) {
        self.tray_only = on;
    }

    /// Бросок, который мастер объявил для следующей заявки игрока.
    pub fn expected_roll(&self) -> Option<&ExpectedRoll> {
        self.expected_roll.as_ref()
    }

    /// Объявляет бросок игрока (новый заменяет старый) или снимает его (`None`).
    pub fn set_expected_roll(&mut self, roll: Option<ExpectedRoll>) {
        self.expected_roll = roll;
    }

    /// Выполненные команды этого хода (JSON по строке).
    pub fn turn_commands(&self) -> &[String] {
        &self.turn_commands
    }

    /// Запоминает выполненную команду хода.
    pub fn record_turn_command(&mut self, key: String) {
        self.turn_commands.push(key);
    }

    /// Бой кончился без пометки опыта.
    pub fn battle_unrewarded(&self) -> bool {
        self.battle_unrewarded
    }

    /// Сколько ходов мастера прошло без смены времени суток или дня.
    pub fn turns_since_time(&self) -> u32 {
        self.turns_since_time
    }

    /// Журнал движка (последние записи, старые — первыми).
    pub fn engine_log(&self) -> &[String] {
        &self.engine_log
    }

    /// Добавляет запись в журнал движка.
    pub fn log(&mut self, entry: impl Into<String>) {
        self.engine_log.push(entry.into());
        let excess = self.engine_log.len().saturating_sub(ENGINE_LOG_LIMIT);
        self.engine_log.drain(..excess);
    }

    pub(crate) fn logged<T>(
        &mut self,
        result: Result<T, EngineError>,
        ok: impl FnOnce(&T) -> String,
        context: impl FnOnce() -> String,
    ) -> Result<T, EngineError> {
        match &result {
            Ok(value) => {
                let entry = ok(value);
                self.log(entry);
            }
            Err(e) => {
                let entry = format!("Отказ ({}): {e}", context());
                self.log(entry);
            }
        }
        result
    }

    /// Книга заклинаний персонажа.
    pub fn spellbook(&self, id: &str) -> Result<SpellbookView, EngineError> {
        self.viewed(id, |c| {
            c.spellbook().ok_or_else(|| EngineError::NotASpellcaster(c.name.clone()))
        })?
    }

    /// Из чего класс персонажа может подготовить заклинания.
    pub fn preparation_options(
        &self,
        id: &str,
        caster_id: &str,
    ) -> Result<Vec<SpellEntry>, EngineError> {
        self.character(id)?.preparation_options(caster_id)
    }

    /// Подготовка заклинаний. Возвращает обновлённую книгу.
    pub fn prepare_spells(
        &mut self,
        id: &str,
        caster_id: &str,
        spells: &[String],
    ) -> Result<SpellbookView, EngineError> {
        let c = self.character_mut(id)?;
        let name = c.name.clone();
        let result = c.prepare_spells(caster_id, spells);
        self.logged(
            result,
            |_| format!("{name}: подготовлено заклинаний — {}", spells.len()),
            || format!("подготовка, {name}"),
        )?;
        self.spellbook(id)
    }

    /// Переписать заклинание в книгу волшебника: 50 зм за круг из кошелька отряда,
    /// 2 часа работы за круг (время сцены сдвигает мастер). Со свитка — свиток расходуется.
    pub fn copy_spell(
        &mut self,
        id: &str,
        spell_id: &str,
        from_scroll: bool,
    ) -> Result<String, EngineError> {
        let character = self.character(id)?;
        let who = character.name.clone();
        let checked = character.check_copy(spell_id, from_scroll);
        let (name, level) = match checked {
            Ok(v) => v,
            Err(e) => {
                self.log(format!("Отказ (переписывание, {who}): {e}"));
                return Err(e);
            }
        };
        let price = format!("{} зм", 50 * u32::from(level));
        self.master_buy(&format!("переписывание «{name}» в книгу"), &price, "purse")?;
        self.character_mut(id)?.copy_to_spellbook(spell_id, from_scroll)?;
        let source = if from_scroll {
            "со свитка (свиток израсходован)"
        } else {
            "из найденной книги"
        };
        let line = format!(
            "{who}: «{name}» ({level} круг) переписано в книгу заклинаний {source} — {price}, {} ч работы",
            2 * u32::from(level)
        );
        self.log(line.clone());
        Ok(line)
    }

    /// Накладывание заклинания с проверкой правил и списанием ячейки.
    pub fn cast_spell(
        &mut self,
        id: &str,
        request: &CastRequest,
    ) -> Result<CastOutcome, EngineError> {
        let c = self.character_mut(id)?;
        let name = c.name.clone();
        let result = c.cast_spell(request);
        self.logged(
            result,
            |o| o.summary.clone(),
            || format!("{name}, заклинание «{}»", request.spell_id),
        )
    }

    /// Ручная трата или возврат ячейки. Возвращает обновлённую книгу.
    pub fn change_slot(
        &mut self,
        id: &str,
        slot: SlotRef,
        spend: bool,
    ) -> Result<SpellbookView, EngineError> {
        let c = self.character_mut(id)?;
        let name = c.name.clone();
        let result = c.change_slot(slot, spend);
        let verb = if spend { "потрачена" } else { "возвращена" };
        self.logged(
            result,
            |p| format!("{name}: ячейка {verb} вручную — {} {}/{}", p.name(), p.current(), p.max()),
            || format!("ячейка, {name}"),
        )?;
        self.spellbook(id)
    }

    /// Ячейка, которую вернёт заряд предмета-восстановителя (см. [`Character::restorer_slot`]).
    pub fn restorer_slot(&self, id: &str, item_resource_id: &str) -> Option<SlotRef> {
        self.character(id).ok()?.restorer_slot(item_resource_id)
    }

    /// Восстановление ячейки предметом.
    pub fn restore_slot_with(
        &mut self,
        id: &str,
        item_resource_id: &str,
        slot: SlotRef,
    ) -> Result<SlotRestoreOutcome, EngineError> {
        let c = self.character_mut(id)?;
        let name = c.name.clone();
        let result = c.restore_slot_with(item_resource_id, slot);
        self.logged(result, |o| o.summary.clone(), || format!("восстановление ячейки, {name}"))
    }

    pub fn character(&self, id: &str) -> Result<&Character, EngineError> {
        self.party
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| EngineError::CharacterNotFound(id.to_string()))
    }

    /// Лист отряда «Дома Стрэндж» в своей кампании: они — NPC мира, их листы всегда видны
    /// в слое «Мир» (для встреч и боёв), но в отряд не входят и движком не меняются.
    pub fn world_character(&self, id: &str) -> Option<Character> {
        if self.campaign.is_none() || self.party.iter().any(|c| c.id == id) {
            return None;
        }
        crate::fixtures::demo_party().into_iter().find(|c| c.id == id)
    }

    /// Персонаж для просмотра листа: из отряда или (в своей кампании) из отряда Стрэнджей.
    pub(crate) fn viewed<T>(
        &self,
        id: &str,
        view: impl Fn(&Character) -> T,
    ) -> Result<T, EngineError> {
        match self.character(id) {
            Ok(c) => Ok(view(c)),
            Err(e) => self.world_character(id).map(|c| view(&c)).ok_or(e),
        }
    }

    /// Лист персонажа по ID.
    pub fn sheet(&self, id: &str) -> Result<CharacterSheet, EngineError> {
        self.viewed(id, Character::sheet)
    }

    /// Окно «Отряд».
    pub fn party_view(&self) -> PartyView {
        let members = self
            .party
            .iter()
            .map(|c| PartyMember {
                id: c.id.clone(),
                kind: c.kind,
                name: c.name.clone(),
                summary: if c.classes.is_empty() {
                    c.race.clone()
                } else {
                    c.classes
                        .iter()
                        .map(|cl| format!("{} {}", cl.class, cl.level))
                        .collect::<Vec<_>>()
                        .join(" / ")
                },
                race: c.race.clone(),
                gender: c.profile.gender.clone(),
                level: c.level(),
                hit_points: c.hit_points,
                armor_class: c.armor_class,
                location: c.location.clone(),
                location_name: self.card_title(&c.location),
                in_scene: self.same_place(&c.location, &self.scene.location),
                key_resources: c.resources().iter().take(3).cloned().collect(),
                task: self.task_of(&c.id).map(|t| t.text.clone()),
                dead: c.is_dead(),
                revivable: c.is_dead() && self.revival_open(&c.id),
            })
            .collect();
        PartyView {
            scene: self.scene.clone(),
            place: self.card_title(&self.scene.location),
            members,
            treasury_name: self.treasury.name().to_string(),
            treasury_total: self.treasury.view().total,
        }
    }

    pub fn treasury(&self) -> &Treasury {
        &self.treasury
    }

    pub fn treasury_view(&self) -> TreasuryView {
        self.treasury.view()
    }

    /// Запись казны, добавленная игроком вручную (помечается источником «вручную»).
    pub fn add_manual_treasury_entry(
        &mut self,
        asset_id: &str,
        location_id: &str,
        quantity: i64,
        reason: &str,
    ) -> Result<TreasuryView, EngineError> {
        let reason = reason.trim();
        self.treasury.record(NewEntry {
            day: self.scene.day,
            time: self.scene.time.clone(),
            asset_id: asset_id.to_string(),
            location_id: location_id.to_string(),
            quantity,
            reason: if reason.is_empty() {
                "Без пояснения".into()
            } else {
                reason.into()
            },
            source: EntrySource::Manual,
        })?;
        Ok(self.treasury.view())
    }

    /// Новый пул кубов хода: по `per_die` значений каждого куба из [`POOL_SIDES`].
    pub fn deal_dice_pool(&mut self, per_die: usize) -> &DicePool {
        // Новый ход: броски прошлого хода — подсказка мастеру, если игрок оспорит их.
        self.last_turn_rolls = std::mem::take(&mut self.turn_rolls);
        let values = POOL_SIDES
            .iter()
            .map(|&sides| (0..per_die).map(|_| self.rng.roll_die(sides)).collect())
            .collect();
        self.dice_pool = DicePool { values, used: [0; POOL_SIDES.len()] };
        &self.dice_pool
    }

    /// Бросок мастера в этом ходу (строка с подписью) — попадёт в «броски прошлого хода».
    pub fn note_master_roll(&mut self, line: &str) {
        self.turn_rolls.push(line.to_string());
    }

    /// Броски мастера прошлого хода.
    pub fn last_turn_rolls(&self) -> &[String] {
        &self.last_turn_rolls
    }

    /// Инициатива участника текущего боя, если уже брошена.
    pub fn initiative_of(&self, name: &str) -> Option<i64> {
        let key = name.trim().to_lowercase();
        self.initiative.iter().find(|(n, _)| n.to_lowercase() == key).map(|(_, v)| *v)
    }

    /// Запомнить инициативу участника (повтор не перезаписывает первое значение).
    pub fn note_initiative(&mut self, name: &str, value: i64) {
        self.initiative_noted = true;
        // Инициатива без команды боя — черновой бой, мастеру напоминание указать состав.
        self.ensure_draft_combat(name);
        if self.initiative_of(name).is_none() && !name.trim().is_empty() {
            self.initiative.push((name.trim().to_string(), value));
            let key = name.trim().to_lowercase().replace('ё', "е");
            let hero = self.party.iter().any(|c| {
                c.kind == CharacterKind::Player && crate::prepared::same_name(&c.name, &key)
            });
            let turn = self.master_turn;
            if let Some(c) = self.combat.as_mut().filter(|_| hero) {
                c.hero_init_turn.get_or_insert(turn);
            }
        }
    }

    /// Очередь инициативы текущего боя: от большей к меньшей.
    pub fn initiative_order(&self) -> Vec<(String, i64)> {
        let mut order = self.initiative.clone();
        order.sort_by_key(|(_, v)| std::cmp::Reverse(*v));
        order
    }

    /// Пул кубов текущего хода.
    pub fn dice_pool(&self) -> &DicePool {
        &self.dice_pool
    }

    /// Бросок выражения кубами пула по порядку (кончились — генератором движка).
    pub fn roll_from_pool(&mut self, expression: &str) -> Result<ExprRoll, EngineError> {
        let expr = DiceExpr::parse(expression)?;
        let mut rng = PoolRng { pool: &mut self.dice_pool, rng: &mut self.rng };
        Ok(expr.roll(&mut rng, false))
    }

    /// Бросок выражения, например `8d6`; `critical` удваивает кубы.
    pub fn roll_expression(
        &mut self,
        expression: &str,
        critical: bool,
    ) -> Result<ExprRoll, EngineError> {
        let expr = DiceExpr::parse(expression)?;
        Ok(expr.roll(&mut self.rng, critical))
    }

    /// Преимущество чертой «Везунчик» персонажа игрока: сначала списывается очко удачи,
    /// затем бросается второй куб. Без очков бросок не выполняется.
    pub fn lucky_reroll(&mut self) -> Result<LuckyReroll, EngineError> {
        let lucky = self.player_mut()?.resource_mut(LUCKY_ID)?;
        lucky.spend(1)?;
        let lucky = lucky.clone();
        Ok(LuckyReroll { value: self.rng.roll_die(20), lucky })
    }

    /// Бросок d20 с модификаторами кубом движка (для мастера).
    pub fn roll_check(
        &mut self,
        mode: RollMode,
        modifiers: Vec<Modifier>,
        crit_threshold: u32,
    ) -> Result<D20Roll, EngineError> {
        roll_d20(&mut self.rng, mode, modifiers, crit_threshold)
    }

    /// Заявка игрока «16», «12 - везунчик» с модификаторами, которые подставил мастер.
    pub fn submit_player_roll(
        &mut self,
        input: &str,
        mode: RollMode,
        modifiers: Vec<Modifier>,
        crit_threshold: u32,
    ) -> Result<D20Roll, EngineError> {
        let lucky = self.player_mut()?.resource_mut(LUCKY_ID)?;
        resolve_player_d20(input, mode, modifiers, crit_threshold, lucky)
    }

    /// Отдых всего отряда: каждый персонаж восстанавливает ресурсы по их правилам.
    pub fn take_rest(&mut self, kind: RestKind) -> RestResult {
        self.rests += 1;
        let characters = self
            .party
            .iter_mut()
            .map(|c| RestedCharacter {
                id: c.id.clone(),
                name: c.name.clone(),
                restored: c.apply_rest(kind),
            })
            .collect();
        let mut xp = None;
        if kind == RestKind::Long {
            // Журнал опыта выплачивает длительный отдых (0.11.1): мастер мог забыть — опыт
            // зависал в пометках. Выплата раньше проверки порога: окно повышения откроется сразу.
            xp = self.pay_xp_log();
            self.open_level_ups();
        }
        RestResult { kind, characters, xp }
    }

    /// Состояние для файла сохранения.
    pub fn save_state(&self) -> SaveState {
        SaveState {
            format_version: SAVE_FORMAT_VERSION,
            scene: self.scene.clone(),
            party: self.party.clone(),
            treasury: self.treasury.clone(),
            engine_log: self.engine_log.clone(),
            notes: self.notes.clone(),
            kb_overrides: self.kb_overrides.clone(),
            custom_cards: self.custom_cards.clone(),
            turns_without_notes: self.turns_without_notes,
            proposals: self.proposals.clone(),
            campaign: self.campaign.clone(),
            xp_log: self.xp_log.clone(),
            level_up_open: self.level_up_open.clone(),
            combat: self.combat.clone(),
            initiative: self.initiative_entries(),
            tasks: self.tasks.clone(),
            master_memo: self.master_memo.clone(),
            expected_roll: self.expected_roll.clone(),
            rests: self.rests,
            opening_turns: self.opening_turns,
            recruits: self.recruits.clone(),
            unrewarded_battle: self
                .battle_unrewarded
                .then(|| (self.combat_xp_label.clone(), self.combat_xp_hint)),
            last_long_rest: self.last_long_rest,
            hero_series: self
                .hero_series
                .as_ref()
                .map(|(_, label, hits)| (label.clone(), hits.clone())),
            // Свежие броски этого хода (сохранение после хода мастера) — они же «прошлые» для
            // следующего хода.
            last_turn_rolls: if self.turn_rolls.is_empty() {
                self.last_turn_rolls.clone()
            } else {
                self.turn_rolls.clone()
            },
        }
    }
}

impl Default for Session {
    fn default() -> Self {
        Self::demo(Xoshiro256::from_entropy())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(seed: u64) -> Session {
        Session::demo(Xoshiro256::from_seed(seed))
    }

    fn lucky_current(s: &Session) -> u32 {
        s.character("pc.nikis").unwrap().resource(LUCKY_ID).unwrap().current()
    }

    #[test]
    fn lucky_reroll_spends_charges_until_empty() {
        let mut s = session(3);
        for expected in [4, 3, 2, 1, 0] {
            let r = s.lucky_reroll().unwrap();
            assert!((1..=20).contains(&r.value));
            assert_eq!(r.lucky.current(), expected);
        }
        assert!(matches!(
            s.lucky_reroll(),
            Err(EngineError::ResourceDepleted { current: 0, max: 5, .. })
        ));
        assert_eq!(lucky_current(&s), 0);
    }

    #[test]
    fn party_rest_follows_each_resource_rule() {
        let mut s = session(4);
        s.lucky_reroll().unwrap();
        let short = s.take_rest(RestKind::Short);
        let nikis = short.characters.iter().find(|c| c.id == "pc.nikis").unwrap();
        assert!(!nikis.restored.contains(&"Везунчик".to_string()));
        assert_eq!(lucky_current(&s), 4);
        let long = s.take_rest(RestKind::Long);
        let nikis = long.characters.iter().find(|c| c.id == "pc.nikis").unwrap();
        assert!(nikis.restored.contains(&"Везунчик".to_string()));
        assert_eq!(lucky_current(&s), 5);
    }

    #[test]
    fn party_view_marks_who_is_in_scene() {
        let s = session(1);
        let view = s.party_view();
        assert_eq!(view.scene.day, 98);
        assert_eq!(view.members.len(), 6);
        let by_id = |id: &str| view.members.iter().find(|m| m.id == id).unwrap();
        assert_eq!(view.scene.location, "Вейденбург, ул. Зелёных Ив, 7");
        assert!(view.scene.situation.contains("Багряной отмели"));
        assert!(by_id("pc.nikis").in_scene);
        assert!(by_id("npc.corvus").in_scene);
        assert!(!by_id("npc.valeria").in_scene);
        assert!(!by_id("npc.gunther").in_scene);
        assert!(!by_id("npc.brokk").in_scene);
        assert!(!by_id("npc.yussach").in_scene);
        assert_eq!(by_id("npc.corvus").summary, "Монах 10");
        assert_eq!(by_id("npc.yussach").summary, "Исчадие (квазит)");
        assert!(by_id("pc.nikis").key_resources.len() <= 3);
        assert_eq!(view.treasury_total, s.treasury_view().total);
    }

    #[test]
    fn sheets_for_companions() {
        let s = session(1);
        let gunther = s.sheet("npc.gunther").unwrap();
        assert_eq!(gunther.level, 10);
        assert_eq!(gunther.proficiency_bonus, 4);
        assert_eq!(gunther.abilities[0].modifier, 4);
        assert!(matches!(s.sheet("npc.nobody"), Err(EngineError::CharacterNotFound(_))));
    }

    #[test]
    fn player_roll_with_master_modifiers_uses_player_lucky() {
        let mut s = session(1);
        let roll = s
            .submit_player_roll(
                "12 - везунчик",
                RollMode::Normal,
                vec![Modifier::new("Скрытность", 6)],
                20,
            )
            .unwrap();
        assert_eq!(roll.total, 18);
        assert_eq!(lucky_current(&s), 4);
    }

    #[test]
    fn expressions_are_reproducible_by_seed() {
        let mut a = session(8);
        let mut b = session(8);
        assert_eq!(a.roll_expression("8d6", false), b.roll_expression("8d6", false));
        assert_eq!(a.lucky_reroll(), b.lucky_reroll());
        assert_eq!(
            a.roll_check(RollMode::Advantage, vec![], 20),
            b.roll_check(RollMode::Advantage, vec![], 20)
        );
    }

    #[test]
    fn save_state_contains_everything() {
        let mut s = session(2);
        s.lucky_reroll().unwrap();
        let save = s.save_state();
        assert_eq!(save.format_version, SAVE_FORMAT_VERSION);
        assert_eq!(save.party.len(), 6);
        assert_eq!(save.party[0].resource(LUCKY_ID).unwrap().current(), 4);
        assert!(!save.treasury.entries().is_empty());
    }

    #[test]
    fn manual_treasury_entries_are_marked_and_validated() {
        let mut s = session(1);
        let before = s.treasury_view().total;
        let view = s
            .add_manual_treasury_entry("gp", "shadow_ring", -80, "  Ужин в «Золотом Фазане» ")
            .unwrap();
        assert_eq!(view.total, before - 8_000);
        assert_eq!(view.entries[0].source, EntrySource::Manual);
        assert_eq!(view.entries[0].day, 98);
        assert_eq!(view.entries[0].reason, "Ужин в «Золотом Фазане»");
        assert!(s.add_manual_treasury_entry("gp", "shadow_ring", -10_000, "").is_err());
        assert!(s.add_manual_treasury_entry("gp", "nowhere", 1, "").is_err());
    }

    #[test]
    fn spell_actions_are_logged_with_reasons() {
        let mut s = session(1);
        let out = s.cast_spell("pc.nikis", &CastRequest::new("far-step")).unwrap();
        assert_eq!(s.engine_log().last(), Some(&out.summary));
        assert!(s.cast_spell("pc.nikis", &CastRequest::new("cone-of-cold")).is_err());
        let refusal = s.engine_log().last().unwrap();
        assert!(refusal.starts_with("Отказ (Сэр Никис Стрэндж, заклинание «cone-of-cold»)"));
        assert!(s.prepare_spells("npc.valeria", "cleric", &[]).is_err());
        assert!(s.spellbook("npc.corvus").is_err());

        let book = s.change_slot("npc.valeria", SlotRef::Level(2), true).unwrap();
        let slot2 = book.slots.iter().find(|x| x.level == 2 && !x.pact).unwrap();
        assert_eq!(slot2.pool.current(), 2);
        for _ in 0..20 {
            s.log("x");
        }
        assert_eq!(s.engine_log().len(), ENGINE_LOG_LIMIT);
        assert_eq!(s.save_state().engine_log.len(), ENGINE_LOG_LIMIT);
    }

    #[test]
    fn errors_are_reported() {
        let mut s = session(1);
        assert!(s.roll_expression("2d7", false).is_err());
        assert!(s.roll_check(RollMode::Normal, vec![], 1).is_err());
        assert!(s.submit_player_roll("30", RollMode::Normal, vec![], 20).is_err());
        assert_eq!(lucky_current(&s), 5);
    }

    #[test]
    fn calm_opening_counts_master_turns() {
        let mut s = session(5);
        assert!(s.opening_hint().is_none());
        s.set_opening_turns(OPENING_TURNS);
        assert!(s.opening_hint().unwrap().contains("ход 1 из 5"));
        for _ in 0..5 {
            s.commit_master_turn(s.checkpoint(), Vec::new());
        }
        assert!(s.opening_hint().unwrap().contains("ход 6"));
        for _ in 0..3 {
            s.commit_master_turn(s.checkpoint(), Vec::new());
        }
        assert!(s.opening_hint().is_none());
    }
}
