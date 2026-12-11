//! Веб-версия движка.
//!
//! Крейт компилируется в wasm32 и затем переводится в обычный JavaScript (wasm2js), поэтому
//! в браузере работает тот же код на Rust, что и в приложении. Интерфейс — JSON-строки:
//!
//! - запрос: `{"cmd":"roll_expression","expression":"2d6+3","critical":false}`;
//! - ответ: `{"ok": <результат>}` или `{"err": "<текст ошибки>"}`.
//!
//! Имена команд совпадают с командами приложения Tauri, имена полей — в camelCase,
//! как их передаёт интерфейс.

use std::cell::RefCell;

use dnd_engine::{
    validate_hero, Campaign, CardDraft, CardFact, HeroSpec, KbCard, LevelGain, NewNote, NoteEdit,
    NoteKind, NoteLayer, SaveData, Scene, Session, SheetEdit, SlotRef, Xoshiro256,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Запрос к движку.
#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum Request {
    RollExpression {
        expression: String,
        critical: bool,
    },
    LuckyReroll,
    CharacterSheet {
        id: String,
    },
    Party,
    Treasury,
    SaveState,
    /// Запрос мастеру на этот ход: системный текст сцены и последняя реплика игрока.
    /// `query` — заявка игрока, `kb_extra` — подходящие к ней карточки базы знаний.
    MasterContext {
        #[serde(default)]
        query: String,
        #[serde(default)]
        kb_extra: String,
        #[serde(default)]
        two_step: bool,
        /// Короткий лист в снимке: навыки без владения и владения не уходят мастеру.
        #[serde(default)]
        short_sheet: bool,
        /// Длина рассказа: "short", "normal", "long".
        #[serde(default)]
        narration: String,
    },
    /// Двухшаговый ход: рассказ для игрока и команды, которые мастер написал в нём.
    MasterNarration {
        text: String,
    },
    /// Бойцы с готовыми атаками, не сходившие в ходе мастера (пак 0.12.0): строка повтора хода.
    PreparedReask {
        text: String,
    },
    /// После переспроса бойцы всё ещё не сходили (0.12.0): спутник бьёт сам, противник выжидает.
    PreparedFill {
        text: String,
    },
    /// Ход для истории мастера (H1, 0.11.3): ответ модели с тегами пула, без блоков команд и
    /// «СЕЙЧАС». Состояние не меняет.
    MasterHistoryText {
        text: String,
    },
    /// Двухшаговый ход, второй шаг: запрос модели «рассказ → команды движка».
    MasterUpdateRequest {
        player: String,
        narration: String,
        #[serde(default)]
        written: String,
    },
    /// Двухшаговый ход: выполняет команды из ответа второго шага.
    MasterUpdateApply {
        text: String,
        /// Повтор после отказов: дописывается к ходу.
        #[serde(default)]
        repair: bool,
    },
    /// Покупка по прайсу кнопкой игрока (0.13.0).
    PlayerBuy {
        item: String,
        price: String,
        quantity: u32,
    },
    TreasuryAddManual {
        asset_id: String,
        location_id: String,
        quantity: i64,
        reason: String,
    },
    Spellbook {
        id: String,
    },
    PreparationOptions {
        id: String,
        caster_id: String,
    },
    PrepareSpells {
        id: String,
        caster_id: String,
        spells: Vec<String>,
    },
    CopySpell {
        id: String,
        spell_id: String,
        from_scroll: bool,
    },
    ChangeSlot {
        id: String,
        slot: SlotRef,
        spend: bool,
    },
    RestoreSlot {
        id: String,
        item_id: String,
        slot: SlotRef,
    },
    EngineLog,
    /// Бросок, объявленный мастером (очередь лотка).
    ExpectedRoll,
    /// Итог броска игрока этого хода (лог лотка).
    PlayerRoll,
    /// Настройка игры «Броски только через лоток».
    SetTrayOnly {
        on: bool,
    },
    /// Спокойное начало новой кампании: ходов вступления (0 — выключить).
    SetOpeningTurns {
        turns: u32,
    },
    /// Полный лист персонажа: спасброски, навыки, атаки, умения.
    CharacterDetails {
        id: String,
    },
    /// Инвентарь по местам хранения.
    Inventory {
        id: String,
    },
    /// Записи мастера в базу знаний.
    MasterNotes,
    /// Последний ход мастера, который можно отменить.
    MasterUndoInfo,
    UndoMasterTurn,
    /// Указатель карточек базы знаний (передаётся при запуске).
    SetKbCards {
        cards: Vec<KbCard>,
    },
    /// Статусы карточек, изменённые по ходу игры.
    KbOverrides,
    /// Запись игрока в базу знаний.
    AddNote {
        layer: NoteLayer,
        title: String,
        text: String,
        card: Option<String>,
        #[serde(default)]
        kind: Option<NoteKind>,
        #[serde(default)]
        due_day: Option<u32>,
    },
    UpdateNote {
        id: u64,
        title: Option<String>,
        text: Option<String>,
        card: Option<String>,
        layer: Option<NoteLayer>,
        #[serde(default)]
        kind: Option<NoteKind>,
        #[serde(default)]
        due_day: Option<u32>,
        #[serde(default)]
        done: Option<bool>,
    },
    /// Правка листа игроком.
    EditSheet {
        id: String,
        edit: SheetEdit,
    },
    /// Вернуть поле листа как в приложении.
    RevertSheetEdit {
        id: String,
        key: String,
    },
    /// Предложения мастера изменить лист.
    SheetProposals,
    /// Можно ли принять спутника и какого уровня.
    RecruitInfo,
    /// Опыт отряда и журнал опыта.
    XpStatus,
    /// Живая сводка «что сейчас»: правка игроком.
    SetSceneNow {
        text: String,
    },
    /// Повышение уровня по листу нового уровня.
    LevelUp {
        spec: Value,
    },
    /// Повышение уровня в выбранном классе (мультикласс, отряд «Дома Стрэндж»).
    LevelUpClass {
        id: String,
        gain: Value,
    },
    /// Предложения мастера принять персонажа в отряд.
    RecruitRequests,
    /// Принять спутника по листу (необязательно — по предложению мастера).
    AddMember {
        spec: Value,
        request: Option<u64>,
    },
    DismissRecruit {
        id: u64,
    },
    ResolveProposal {
        id: u64,
        accept: bool,
    },
    /// Карточки базы, созданные по ходу игры.
    CustomCards,
    CreateCard {
        card: CardInput,
    },
    UpdateCard {
        id: String,
        card: CardInput,
    },
    DeleteCard {
        id: String,
    },
    DeleteNote {
        id: u64,
    },
    /// Загрузка сохранения (часть `engine` файла).
    LoadState {
        save: Value,
    },
    /// Проверка листа героя из мастера создания: список нарушений (пусто — лист в порядке).
    ValidateHero {
        spec: Value,
    },
    /// Новая своя кампания вместо текущей игры.
    StartCampaign {
        campaign: Value,
        scene: Value,
        gold: u32,
    },
    /// Кампания «Дом Стрэндж» с начала.
    RestartDemo,
    /// Выполняет команды движка из ответа мастера и возвращает текст без них.
    MasterApply {
        text: String,
        /// Значения кубов, брошенных движком за мастера в этом ходу.
        #[serde(default)]
        rolled: Vec<u32>,
        /// Заявка игрока: числа из неё — его собственные броски.
        #[serde(default)]
        player: String,
    },
    /// Выполняет запросы бросков мастера; `null` — запросов в ответе нет.
    MasterRolls {
        text: String,
    },
    /// Выражения пула кубов `[[1d8+3]]` в рассказе мастера: итоги подставляются в текст;
    /// `apply` — урон по отряду (`[[… > id]]`) возвращается командами для этого же хода.
    MasterPool {
        text: String,
        #[serde(default)]
        apply: bool,
    },
    /// Исправленные мастером команды после отказов движка — в тот же ход.
    MasterRepair {
        text: String,
    },
    /// Проверка хода: время суток в рассказе или место в сводке не те, что в сцене (просьба
    /// мастеру или null).
    MasterTurnCheck {
        text: String,
    },
    /// Ответ мастера на проверку хода: команды и, если ход переписан, новый текст.
    MasterApplyTurnCheck {
        text: String,
    },
    /// Старый чат вне окна истории мастера — для поиска `query chat`.
    ChatArchive {
        lines: Vec<dnd_engine::ChatLine>,
    },
}

/// Карточка из формы интерфейса.
#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct CardInput {
    pub layer: Option<String>,
    pub section: Option<String>,
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub summary: Option<String>,
    pub facts: Option<Vec<CardFact>>,
    pub status: Option<String>,
    pub text: Option<String>,
    pub parent: Option<String>,
    pub goal: Option<dnd_engine::GoalEdit>,
    pub group: Option<String>,
}

impl From<CardInput> for CardDraft {
    fn from(c: CardInput) -> Self {
        CardDraft {
            layer: c.layer,
            section: c.section,
            title: c.title,
            subtitle: c.subtitle,
            summary: c.summary,
            facts: c.facts,
            status: c.status,
            text: c.text,
            parent: c.parent,
            goal: c.goal,
            group: c.group,
        }
    }
}

/// Обрабатывает JSON-запрос и возвращает JSON-ответ.
pub fn handle(session: &mut Session, request: &str) -> String {
    let result = serde_json::from_str::<Request>(request)
        .map_err(|e| format!("Неверный запрос к движку: {e}"))
        .and_then(|req| dispatch(session, req));
    match result {
        Ok(value) => json!({ "ok": value }),
        Err(message) => json!({ "err": message }),
    }
    .to_string()
}

fn dispatch(session: &mut Session, request: Request) -> Result<Value, String> {
    match request {
        Request::RollExpression { expression, critical } => {
            to_value(session.roll_expression(&expression, critical).map_err(|e| e.to_string())?)
        }
        Request::LuckyReroll => to_value(session.lucky_reroll().map_err(|e| e.to_string())?),
        Request::CharacterSheet { id } => to_value(session.sheet(&id).map_err(|e| e.to_string())?),
        Request::Party => to_value(session.party_view()),
        Request::Treasury => to_value(session.treasury_view()),
        Request::SaveState => to_value(session.save_state()),
        Request::MasterContext { query, kb_extra, two_step, short_sheet, narration } => {
            to_value(dnd_master::master_request_narrated(
                session,
                &query,
                &kb_extra,
                two_step,
                short_sheet,
                &narration,
            ))
        }
        Request::MasterNarration { text } => {
            // Ответ вне игры «((…))»: мир стоит — без сводки и второго шага; учёт («начисли
            // опыт») движок выполняет сразу.
            let out_of_game = dnd_master::out_of_game_reply(&text);
            if out_of_game {
                let turn = dnd_master::apply_directives(session, &text);
                return Ok(json!({
                    "text": turn.text,
                    "written": "",
                    "no_changes": true,
                    "out_of_game": true,
                    "actions": turn.actions,
                }));
            }
            let now = dnd_master::scene_now(&text);
            if !now.is_empty() {
                session.set_scene_now(&now);
            }
            let (text, written, no_changes) = dnd_master::narration_parts(&text);
            session.note_met_in_narration(&text);
            dnd_master::narration_rolls(session, &written);
            Ok(json!({
                "text": text,
                "written": written,
                "no_changes": no_changes,
                "out_of_game": false,
            }))
        }
        Request::MasterUpdateRequest { player, narration, written } => {
            to_value(dnd_master::update_request(session, &player, &narration, &written))
        }
        Request::MasterUpdateApply { text, repair } => {
            let commands = dnd_master::update_commands(&text);
            if repair {
                to_value(dnd_master::apply_repair(session, &commands))
            } else {
                to_value(dnd_master::apply_directives(session, &commands))
            }
        }
        Request::PlayerBuy { item, price, quantity } => {
            to_value(session.player_buy(&item, &price, quantity).map_err(|e| e.to_string())?)
        }
        Request::TreasuryAddManual { asset_id, location_id, quantity, reason } => to_value(
            session
                .add_manual_treasury_entry(&asset_id, &location_id, quantity, &reason)
                .map_err(|e| e.to_string())?,
        ),
        Request::Spellbook { id } => to_value(session.spellbook(&id).map_err(|e| e.to_string())?),
        Request::PreparationOptions { id, caster_id } => {
            to_value(session.preparation_options(&id, &caster_id).map_err(|e| e.to_string())?)
        }
        Request::PrepareSpells { id, caster_id, spells } => {
            to_value(session.prepare_spells(&id, &caster_id, &spells).map_err(|e| e.to_string())?)
        }
        Request::CopySpell { id, spell_id, from_scroll } => {
            to_value(session.copy_spell(&id, &spell_id, from_scroll).map_err(|e| e.to_string())?)
        }
        Request::ChangeSlot { id, slot, spend } => {
            to_value(session.change_slot(&id, slot, spend).map_err(|e| e.to_string())?)
        }
        Request::RestoreSlot { id, item_id, slot } => {
            to_value(session.restore_slot_with(&id, &item_id, slot).map_err(|e| e.to_string())?)
        }
        Request::EngineLog => to_value(session.engine_log()),
        Request::ExpectedRoll => to_value(session.expected_roll()),
        Request::PlayerRoll => to_value(dnd_master::player_roll_line(session)),
        Request::SetTrayOnly { on } => {
            session.set_tray_only(on);
            to_value(on)
        }
        Request::SetOpeningTurns { turns } => {
            session.set_opening_turns(turns);
            to_value(turns)
        }
        Request::CharacterDetails { id } => {
            to_value(session.details(&id).map_err(|e| e.to_string())?)
        }
        Request::Inventory { id } => to_value(session.inventory(&id).map_err(|e| e.to_string())?),
        Request::MasterNotes => to_value(session.notes()),
        Request::MasterUndoInfo => to_value(session.master_undo_info()),
        Request::SetKbCards { cards } => {
            session.set_kb_cards(cards);
            to_value(true)
        }
        Request::KbOverrides => to_value(session.kb_overrides()),
        Request::AddNote { layer, title, text, card, kind, due_day } => to_value(
            session
                .create_note(NewNote {
                    card,
                    by_player: true,
                    kind: kind.unwrap_or_default(),
                    due_day,
                    ..NewNote::new(layer, &title, &text)
                })
                .map_err(|e| e.to_string())?,
        ),
        Request::CustomCards => to_value(session.custom_cards()),
        Request::EditSheet { id, edit } => {
            session.edit_sheet(&id, edit).map_err(|e| e.to_string())?;
            to_value(true)
        }
        Request::RevertSheetEdit { id, key } => {
            session.revert_sheet_edit(&id, &key).map_err(|e| e.to_string())?;
            to_value(true)
        }
        Request::SheetProposals => to_value(session.sheet_proposals()),
        Request::RecruitInfo => to_value(session.recruit_info()),
        Request::XpStatus => to_value(session.xp_status()),
        Request::SetSceneNow { text } => {
            session.set_scene_now(&text);
            to_value(session.party_view())
        }
        Request::LevelUpClass { id, gain } => {
            let gain: LevelGain = serde_json::from_value(gain)
                .map_err(|e| format!("Новый уровень не прочитан: {e}"))?;
            session.level_up_class(&id, gain).map_err(|e| e.to_string()).and_then(to_value)
        }
        Request::LevelUp { spec } => {
            let spec: HeroSpec =
                serde_json::from_value(spec).map_err(|e| format!("Лист героя не прочитан: {e}"))?;
            session.level_up(spec).map_err(|e| e.to_string()).and_then(to_value)
        }
        Request::RecruitRequests => to_value(session.recruit_requests()),
        Request::AddMember { spec, request } => {
            let spec: HeroSpec =
                serde_json::from_value(spec).map_err(|e| format!("Лист героя не прочитан: {e}"))?;
            session.add_member(spec, request).map_err(|e| e.to_string()).and_then(to_value)
        }
        Request::DismissRecruit { id } => to_value(session.dismiss_recruit(id)),
        Request::ResolveProposal { id, accept } => {
            session.resolve_proposal(id, accept).map_err(|e| e.to_string())?;
            to_value(true)
        }
        Request::CreateCard { card } => {
            to_value(session.create_card(card.into(), true).map_err(|e| e.to_string())?)
        }
        Request::UpdateCard { id, card } => {
            session.update_card(&id, card.into()).map_err(|e| e.to_string())?;
            to_value(true)
        }
        Request::DeleteCard { id } => {
            session.delete_card(&id).map_err(|e| e.to_string())?;
            to_value(true)
        }
        Request::UpdateNote { id, title, text, card, layer, kind, due_day, done } => to_value(
            session
                .update_note(
                    id,
                    NoteEdit { title, text, card, layer, kind, due_day: due_day.map(Some), done },
                )
                .map_err(|e| e.to_string())?,
        ),
        Request::DeleteNote { id } => {
            session.delete_note(id).map_err(|e| e.to_string())?;
            to_value(true)
        }
        Request::LoadState { save } => {
            let data: SaveData = serde_json::from_value(save)
                .map_err(|e| format!("Сохранение не загружено: файл повреждён ({e})"))?;
            to_value(session.load(data).map_err(|e| e.to_string())?)
        }
        Request::ValidateHero { spec } => {
            let spec: HeroSpec =
                serde_json::from_value(spec).map_err(|e| format!("Лист героя не прочитан: {e}"))?;
            to_value(validate_hero(&spec))
        }
        Request::StartCampaign { campaign, scene, gold } => {
            let campaign: Campaign = serde_json::from_value(campaign)
                .map_err(|e| format!("Кампания не прочитана: {e}"))?;
            let scene: Scene =
                serde_json::from_value(scene).map_err(|e| format!("Сцена не прочитана: {e}"))?;
            session.start_campaign(campaign, scene, gold).map_err(|e| e.to_string())?;
            to_value(session.party_view())
        }
        Request::RestartDemo => {
            session.restart_demo();
            to_value(session.party_view())
        }
        Request::UndoMasterTurn => to_value(session.undo_master_turn().map_err(|e| e.to_string())?),
        Request::MasterApply { text, rolled, player } => {
            let mut turn = dnd_master::apply_directives(session, &text);
            turn.fabricated =
                dnd_master::fabricated_rolls_for(session, &turn.text, &rolled, &player);
            to_value(turn)
        }
        Request::MasterRolls { text } => to_value(dnd_master::run_rolls(session, &text)),
        Request::MasterPool { text, apply } => {
            to_value(dnd_master::resolve_pool(session, &text, apply))
        }
        Request::MasterRepair { text } => to_value(dnd_master::apply_repair(session, &text)),
        Request::MasterTurnCheck { text } => to_value(dnd_master::turn_check(session, &text)),
        Request::MasterHistoryText { text } => to_value(dnd_master::narration_parts(&text).0),
        Request::PreparedReask { text } => to_value(session.prepared_reask(&text)),
        Request::PreparedFill { text } => to_value(session.prepared_fill(&text)),
        Request::MasterApplyTurnCheck { text } => {
            to_value(dnd_master::apply_turn_check(session, &text))
        }
        Request::ChatArchive { lines } => {
            session.set_chat_archive(lines);
            to_value(true)
        }
    }
}

fn to_value<T: Serialize>(value: T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|e| format!("Ошибка сериализации ответа: {e}"))
}

thread_local! {
    static SESSION: RefCell<Session> = RefCell::new(Session::demo(Xoshiro256::from_seed(0)));
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Начинает новую сессию с зерном генератора от браузера (`crypto.getRandomValues`).
#[no_mangle]
pub extern "C" fn engine_init(seed_hi: u32, seed_lo: u32) {
    let seed = (u64::from(seed_hi) << 32) | u64::from(seed_lo);
    SESSION.with(|s| *s.borrow_mut() = Session::demo(Xoshiro256::from_seed(seed)));
}

/// Выделяет буфер под запрос. Буфер освобождается вызовом [`engine_free`].
#[no_mangle]
pub extern "C" fn engine_alloc(len: usize) -> *mut u8 {
    let mut buffer = Vec::<u8>::with_capacity(len.max(1));
    let ptr = buffer.as_mut_ptr();
    std::mem::forget(buffer);
    ptr
}

/// Освобождает буфер, выделенный [`engine_alloc`].
///
/// # Safety
/// `ptr` и `len` должны быть ровно теми, что использовались при вызове `engine_alloc`.
#[no_mangle]
pub unsafe extern "C" fn engine_free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        drop(Vec::from_raw_parts(ptr, 0, len.max(1)));
    }
}

/// Выполняет запрос из буфера `ptr..ptr+len` и возвращает длину ответа. Сам ответ
/// читается по адресу [`engine_output_ptr`] и действителен до следующего вызова.
///
/// # Safety
/// `ptr` должен указывать на `len` инициализированных байт.
#[no_mangle]
pub unsafe extern "C" fn engine_call(ptr: *const u8, len: usize) -> usize {
    let bytes = std::slice::from_raw_parts(ptr, len);
    let response = match std::str::from_utf8(bytes) {
        Ok(text) => SESSION.with(|s| handle(&mut s.borrow_mut(), text)),
        Err(_) => json!({ "err": "Запрос к движку не в кодировке UTF-8" }).to_string(),
    };
    OUTPUT.with(|out| {
        let mut out = out.borrow_mut();
        *out = response.into_bytes();
        out.len()
    })
}

/// Адрес последнего ответа.
#[no_mangle]
pub extern "C" fn engine_output_ptr() -> *const u8 {
    OUTPUT.with(|out| out.borrow().as_ptr())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        Session::demo(Xoshiro256::from_seed(5))
    }

    fn call(session: &mut Session, request: Value) -> Value {
        serde_json::from_str(&handle(session, &request.to_string())).unwrap()
    }

    #[test]
    fn roll_expression_returns_breakdown() {
        let mut s = session();
        let r = call(
            &mut s,
            json!({ "cmd": "roll_expression", "expression": "3d6", "critical": false }),
        );
        let total = r["ok"]["total"].as_i64().unwrap();
        assert!((3..=18).contains(&total));
        assert_eq!(r["ok"]["expression"], "3d6");
        assert_eq!(r["ok"]["groups"][0]["values"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn character_sheet_has_lucky_and_derived_values() {
        let mut s = session();
        let r = call(&mut s, json!({ "cmd": "character_sheet", "id": "pc.nikis" }));
        let sheet = &r["ok"];
        assert_eq!(sheet["name"], "Сэр Никис Стрэндж");
        assert_eq!(sheet["level"], 12);
        assert_eq!(sheet["proficiency_bonus"], 5);
        assert_eq!(sheet["abilities"][3]["label"], "ИНТ");
        assert_eq!(sheet["abilities"][3]["modifier"], 4);
        assert_eq!(sheet["resources"][0]["id"], "feat.lucky");
        assert_eq!(sheet["resources"][0]["current"], 5);
    }

    #[test]
    fn lucky_reroll_and_rest() {
        let mut s = session();
        let r = call(&mut s, json!({ "cmd": "lucky_reroll" }));
        let value = r["ok"]["value"].as_u64().unwrap();
        assert!((1..=20).contains(&value));
        assert_eq!(r["ok"]["lucky"]["current"], 4);

        // Отдых — только командой мастера (кнопок отдыха нет с 0.13.0).
        let rested = call(
            &mut s,
            json!({ "cmd": "master_apply", "text": "Ночлег.\n```engine\n{\"cmd\":\"rest\",\"kind\":\"long\"}\n```", "rolled": [], "player": "" }),
        );
        assert!(rested["ok"].is_object(), "{rested}");
        let sheet = call(&mut s, json!({ "cmd": "character_sheet", "id": "pc.nikis" }));
        assert_eq!(sheet["ok"]["resources"][0]["current"], 5);
    }

    #[test]
    fn lucky_without_charges_is_an_error() {
        let mut s = session();
        for _ in 0..5 {
            assert!(call(&mut s, json!({ "cmd": "lucky_reroll" }))["ok"].is_object());
        }
        let r = call(&mut s, json!({ "cmd": "lucky_reroll" }));
        assert!(r["err"].as_str().unwrap().contains("Везунчик"));
    }

    #[test]
    fn spellbook_cast_and_slots() {
        let mut s = session();
        let book = call(&mut s, json!({ "cmd": "spellbook", "id": "pc.nikis" }));
        assert_eq!(book["ok"]["slots"][0]["pact"], true);
        assert_eq!(book["ok"]["casters"][0]["save_dc"], 17);

        let changed = call(
            &mut s,
            json!({ "cmd": "change_slot", "id": "pc.nikis", "slot": "pact", "spend": true }),
        );
        assert_eq!(changed["ok"]["slots"][0]["pool"]["current"], 1);
        let changed = call(
            &mut s,
            json!({ "cmd": "change_slot", "id": "npc.valeria", "slot": { "level": 3 }, "spend": true }),
        );
        assert!(changed["ok"]["slots"].is_array());
        let restored = call(
            &mut s,
            json!({ "cmd": "restore_slot", "id": "pc.nikis", "itemId": "item.pact_rod.slot", "slot": "pact" }),
        );
        assert_eq!(restored["ok"]["slot"]["current"], 2);

        let options = call(
            &mut s,
            json!({ "cmd": "preparation_options", "id": "npc.valeria", "casterId": "cleric" }),
        );
        assert!(options["ok"].as_array().unwrap().len() > 40);
        let prepared = call(
            &mut s,
            json!({ "cmd": "prepare_spells", "id": "npc.valeria", "casterId": "cleric", "spells": ["bless"] }),
        );
        assert!(prepared["err"].as_str().unwrap().contains("длительного отдыха"));

        let log = call(&mut s, json!({ "cmd": "engine_log" }));
        assert!(log["ok"].as_array().unwrap().len() >= 4);

        let applied = call(
            &mut s,
            json!({ "cmd": "master_apply", "text": "Готово.\n```engine\n{\"cmd\":\"cast\",\"character\":\"pc.nikis\",\"spell\":\"eldritch-blast\"}\n```" }),
        );
        assert_eq!(applied["ok"]["text"], "Готово.");
        assert_eq!(applied["ok"]["actions"][0]["ok"], true);
    }

    #[test]
    fn party_treasury_and_save() {
        let mut s = session();
        let party = call(&mut s, json!({ "cmd": "party" }));
        assert_eq!(party["ok"]["members"].as_array().unwrap().len(), 6);
        assert_eq!(party["ok"]["scene"]["day"], 98);
        let treasury = call(&mut s, json!({ "cmd": "treasury" }));
        assert_eq!(treasury["ok"]["total"], party["ok"]["treasury_total"]);
        assert!(treasury["ok"]["entries"].as_array().unwrap().len() > 20);
        let save = call(&mut s, json!({ "cmd": "save_state" }));
        assert_eq!(save["ok"]["format_version"], 10);
        assert_eq!(save["ok"]["party"][1]["id"], "npc.corvus");
        let added = call(
            &mut s,
            json!({
                "cmd": "treasury_add_manual",
                "assetId": "gp",
                "locationId": "shadow_ring",
                "quantity": -5,
                "reason": "Подаяние"
            }),
        );
        assert_eq!(added["ok"]["entries"][0]["source"], "manual");
        let missing = call(&mut s, json!({ "cmd": "character_sheet", "id": "x" }));
        assert!(missing["err"].is_string());
    }

    #[test]
    fn master_context_is_scene_system_and_turn() {
        let mut s = session();
        let r = call(&mut s, json!({ "cmd": "master_context", "query": "Иду в порт" }));
        let system = r["ok"]["system"].as_str().unwrap();
        assert!(system.starts_with("Ты — мастер"));
        assert!(system.contains("Сэр Никис Стрэндж"));
        assert!(system.contains("\"cmd\":\"hp\""));
        let turn = r["ok"]["turn"].as_str().unwrap();
        assert!(turn.contains("[ИЗМЕНЕНИЯ С НАЧАЛА СЦЕНЫ]"));
        assert!(turn.contains("[ЗАЯВКА ИГРОКА]\nИду в порт"));
    }

    #[test]
    fn engine_errors_are_returned_as_err() {
        let mut s = session();
        let r = call(
            &mut s,
            json!({ "cmd": "roll_expression", "expression": "2d7", "critical": false }),
        );
        assert!(r["err"].as_str().unwrap().contains("d7"));
        assert!(r.get("ok").is_none());
    }

    #[test]
    fn malformed_requests_are_rejected() {
        let mut s = session();
        let r: Value = serde_json::from_str(&handle(&mut s, "не json")).unwrap();
        assert!(r["err"].as_str().unwrap().starts_with("Неверный запрос"));
        let r = call(&mut s, json!({ "cmd": "unknown" }));
        assert!(r["err"].is_string());
    }

    #[test]
    fn ffi_round_trip() {
        engine_init(0, 42);
        let request = json!({ "cmd": "character_sheet", "id": "pc.nikis" }).to_string();
        let bytes = request.as_bytes();
        let ptr = engine_alloc(bytes.len());
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
            let len = engine_call(ptr, bytes.len());
            engine_free(ptr, bytes.len());
            let out = std::slice::from_raw_parts(engine_output_ptr(), len);
            let value: Value = serde_json::from_slice(out).unwrap();
            assert_eq!(value["ok"]["resources"][0]["name"], "Везунчик");
        }
    }

    #[test]
    fn save_round_trip_through_json() {
        let mut s = session();
        call(
            &mut s,
            json!({ "cmd": "add_note", "layer": "player", "title": "Пароль", "text": "Серый рассвет", "card": null }),
        );
        call(&mut s, json!({ "cmd": "lucky_reroll" }));
        let save = call(&mut s, json!({ "cmd": "save_state" }))["ok"].clone();
        let mut other = session();
        let report = call(&mut other, json!({ "cmd": "load_state", "save": save }));
        assert!(report["ok"]["supplemented"].as_array().unwrap().is_empty(), "{report}");
        let notes = call(&mut other, json!({ "cmd": "master_notes" }));
        assert_eq!(notes["ok"][0]["by_player"], true);
        let sheet = call(&mut other, json!({ "cmd": "character_sheet", "id": "pc.nikis" }));
        let lucky = sheet["ok"]["resources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == "feat.lucky")
            .unwrap()
            .clone();
        assert_eq!(lucky["current"], 4);
        let bad = call(&mut other, json!({ "cmd": "load_state", "save": { "format_version": 4 } }));
        assert!(bad["err"].as_str().unwrap().contains("повреждён"));
    }
}
