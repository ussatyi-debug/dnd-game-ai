//! Приложение Tauri: связывает интерфейс с игровым движком и ИИ-мастером.
//!
//! Логика игры — в `dnd_engine::Session`, ИИ — в модуле [`ai`]; здесь только тонкие
//! команды-обёртки.

mod ai;
mod tts;

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use ai::{
    AiSettings, AiSettingsView, ChatMessage, MasterReply, ModelInfo, Provider, SettingsStore,
};
use dnd_engine::{
    validate_hero as check_hero, Campaign, CardDraft, CharacterSheet, CustomCard, ExprRoll,
    HeroSpec, InventoryView, KbCard, KbOverride, LevelGain, LoadReport, LuckyReroll, MasterNote,
    NewNote, NoteEdit, NoteKind, NoteLayer, PartyView, SaveData, SaveState, Scene, Session,
    SheetDetails, SheetEdit, SheetProposal, SlotRef, SlotRestoreOutcome, SpellEntry, SpellbookView,
    TreasuryView, UndoInfo,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use tauri::{Emitter, Manager, State};

type SessionState = Mutex<Session>;

struct AiState {
    client: reqwest::Client,
    settings: Mutex<AiSettings>,
    store: SettingsStore,
}

fn lock<'a, T>(mutex: &'a Mutex<T>) -> Result<MutexGuard<'a, T>, String> {
    mutex.lock().map_err(|_| "Состояние приложения повреждено, перезапустите его".to_string())
}

#[tauri::command]
fn roll_expression(
    expression: String,
    critical: bool,
    state: State<'_, SessionState>,
) -> Result<ExprRoll, String> {
    lock(&state)?.roll_expression(&expression, critical).map_err(|e| e.to_string())
}

#[tauri::command]
fn lucky_reroll(state: State<'_, SessionState>) -> Result<LuckyReroll, String> {
    lock(&state)?.lucky_reroll().map_err(|e| e.to_string())
}

#[tauri::command]
fn character_sheet(id: String, state: State<'_, SessionState>) -> Result<CharacterSheet, String> {
    lock(&state)?.sheet(&id).map_err(|e| e.to_string())
}

#[tauri::command]
fn party(state: State<'_, SessionState>) -> Result<PartyView, String> {
    Ok(lock(&state)?.party_view())
}

#[tauri::command]
fn treasury(state: State<'_, SessionState>) -> Result<TreasuryView, String> {
    Ok(lock(&state)?.treasury_view())
}

#[tauri::command]
fn save_state(state: State<'_, SessionState>) -> Result<SaveState, String> {
    Ok(lock(&state)?.save_state())
}

#[tauri::command]
fn treasury_add_manual(
    asset_id: String,
    location_id: String,
    quantity: i64,
    reason: String,
    state: State<'_, SessionState>,
) -> Result<TreasuryView, String> {
    lock(&state)?
        .add_manual_treasury_entry(&asset_id, &location_id, quantity, &reason)
        .map_err(|e| e.to_string())
}

/// Покупка по прайсу кнопкой игрока у строки товара в ответе мастера (0.13.0).
#[tauri::command]
fn player_buy(
    item: String,
    price: String,
    quantity: u32,
    state: State<'_, SessionState>,
) -> Result<Vec<String>, String> {
    lock(&state)?.player_buy(&item, &price, quantity).map_err(|e| e.to_string())
}

#[tauri::command]
fn spellbook(id: String, state: State<'_, SessionState>) -> Result<SpellbookView, String> {
    lock(&state)?.spellbook(&id).map_err(|e| e.to_string())
}

#[tauri::command]
fn preparation_options(
    id: String,
    caster_id: String,
    state: State<'_, SessionState>,
) -> Result<Vec<SpellEntry>, String> {
    lock(&state)?.preparation_options(&id, &caster_id).map_err(|e| e.to_string())
}

#[tauri::command]
fn copy_spell(
    id: String,
    spell_id: String,
    from_scroll: bool,
    state: State<'_, SessionState>,
) -> Result<String, String> {
    lock(&state)?.copy_spell(&id, &spell_id, from_scroll).map_err(|e| e.to_string())
}

#[tauri::command]
fn prepare_spells(
    id: String,
    caster_id: String,
    spells: Vec<String>,
    state: State<'_, SessionState>,
) -> Result<SpellbookView, String> {
    lock(&state)?.prepare_spells(&id, &caster_id, &spells).map_err(|e| e.to_string())
}

#[tauri::command]
fn change_slot(
    id: String,
    slot: SlotRef,
    spend: bool,
    state: State<'_, SessionState>,
) -> Result<SpellbookView, String> {
    lock(&state)?.change_slot(&id, slot, spend).map_err(|e| e.to_string())
}

#[tauri::command]
fn restore_slot(
    id: String,
    item_id: String,
    slot: SlotRef,
    state: State<'_, SessionState>,
) -> Result<SlotRestoreOutcome, String> {
    lock(&state)?.restore_slot_with(&id, &item_id, slot).map_err(|e| e.to_string())
}

#[tauri::command]
fn character_details(id: String, state: State<'_, SessionState>) -> Result<SheetDetails, String> {
    lock(&state)?.details(&id).map_err(|e| e.to_string())
}

#[tauri::command]
fn inventory(id: String, state: State<'_, SessionState>) -> Result<InventoryView, String> {
    lock(&state)?.inventory(&id).map_err(|e| e.to_string())
}

#[tauri::command]
fn master_notes(state: State<'_, SessionState>) -> Result<Vec<MasterNote>, String> {
    Ok(lock(&state)?.notes().to_vec())
}

/// Старый чат вне окна истории мастера — для поиска `query chat` (интерфейс шлёт его перед
/// ходом мастера).
#[tauri::command]
fn chat_archive(
    lines: Vec<dnd_engine::ChatLine>,
    state: State<'_, SessionState>,
) -> Result<bool, String> {
    lock(&state)?.set_chat_archive(lines);
    Ok(true)
}

/// Команды хода без запроса к модели: второй шаг не удался и пропущен — движок выполняет
/// команды, которые мастер написал в рассказе сам (`repair` — как исправление отказов).
#[tauri::command]
fn master_update_apply(
    text: String,
    repair: Option<bool>,
    state: State<'_, SessionState>,
) -> Result<serde_json::Value, String> {
    let commands = dnd_master::update_commands(&text);
    let mut session = lock(&state)?;
    let value = if repair.unwrap_or(false) {
        serde_json::to_value(dnd_master::apply_repair(&mut session, &commands))
    } else {
        serde_json::to_value(dnd_master::apply_directives(&mut session, &commands))
    };
    value.map_err(|e| e.to_string())
}

#[tauri::command]
fn master_undo_info(state: State<'_, SessionState>) -> Result<Option<UndoInfo>, String> {
    Ok(lock(&state)?.master_undo_info())
}

#[tauri::command]
fn set_kb_cards(cards: Vec<KbCard>, state: State<'_, SessionState>) -> Result<bool, String> {
    lock(&state)?.set_kb_cards(cards);
    Ok(true)
}

#[tauri::command]
fn kb_overrides(state: State<'_, SessionState>) -> Result<Vec<KbOverride>, String> {
    Ok(lock(&state)?.kb_overrides().to_vec())
}

#[tauri::command]
fn add_note(
    layer: NoteLayer,
    title: String,
    text: String,
    card: Option<String>,
    kind: Option<NoteKind>,
    due_day: Option<u32>,
    state: State<'_, SessionState>,
) -> Result<u64, String> {
    lock(&state)?
        .create_note(NewNote {
            card,
            by_player: true,
            kind: kind.unwrap_or_default(),
            due_day,
            ..NewNote::new(layer, &title, &text)
        })
        .map_err(|e| e.to_string())
}

// Поля команды приходят из интерфейса отдельными аргументами.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
fn update_note(
    id: u64,
    title: Option<String>,
    text: Option<String>,
    card: Option<String>,
    layer: Option<NoteLayer>,
    kind: Option<NoteKind>,
    due_day: Option<u32>,
    done: Option<bool>,
    state: State<'_, SessionState>,
) -> Result<MasterNote, String> {
    let edit = NoteEdit { title, text, card, layer, kind, due_day: due_day.map(Some), done };
    lock(&state)?.update_note(id, edit).map_err(|e| e.to_string())
}

#[tauri::command]
fn edit_sheet(id: String, edit: SheetEdit, state: State<'_, SessionState>) -> Result<bool, String> {
    lock(&state)?.edit_sheet(&id, edit).map(|()| true).map_err(|e| e.to_string())
}

#[tauri::command]
fn revert_sheet_edit(
    id: String,
    key: String,
    state: State<'_, SessionState>,
) -> Result<bool, String> {
    lock(&state)?.revert_sheet_edit(&id, &key).map(|()| true).map_err(|e| e.to_string())
}

#[tauri::command]
fn sheet_proposals(state: State<'_, SessionState>) -> Result<Vec<SheetProposal>, String> {
    Ok(lock(&state)?.sheet_proposals().to_vec())
}

#[tauri::command]
fn resolve_proposal(id: u64, accept: bool, state: State<'_, SessionState>) -> Result<bool, String> {
    lock(&state)?.resolve_proposal(id, accept).map(|()| true).map_err(|e| e.to_string())
}

#[tauri::command]
fn custom_cards(state: State<'_, SessionState>) -> Result<Vec<CustomCard>, String> {
    Ok(lock(&state)?.custom_cards().to_vec())
}

#[tauri::command]
fn create_card(card: CardDraft, state: State<'_, SessionState>) -> Result<String, String> {
    lock(&state)?.create_card(card, true).map_err(|e| e.to_string())
}

#[tauri::command]
fn update_card(
    id: String,
    card: CardDraft,
    state: State<'_, SessionState>,
) -> Result<bool, String> {
    lock(&state)?.update_card(&id, card).map(|()| true).map_err(|e| e.to_string())
}

#[tauri::command]
fn delete_card(id: String, state: State<'_, SessionState>) -> Result<bool, String> {
    lock(&state)?.delete_card(&id).map(|()| true).map_err(|e| e.to_string())
}

#[tauri::command]
fn delete_note(id: u64, state: State<'_, SessionState>) -> Result<bool, String> {
    lock(&state)?.delete_note(id).map(|()| true).map_err(|e| e.to_string())
}

/// Загрузка сохранения: часть `engine` файла. При ошибке игра не меняется.
#[tauri::command]
fn load_state(
    save: serde_json::Value,
    state: State<'_, SessionState>,
) -> Result<LoadReport, String> {
    let data: SaveData = serde_json::from_value(save)
        .map_err(|e| format!("Сохранение не загружено: файл повреждён ({e})"))?;
    lock(&state)?.load(data).map_err(|e| e.to_string())
}

/// Проверка листа героя из мастера создания: список нарушений (пусто — лист в порядке).
#[tauri::command]
fn validate_hero(spec: serde_json::Value) -> Result<Vec<String>, String> {
    let spec: HeroSpec =
        serde_json::from_value(spec).map_err(|e| format!("Лист героя не прочитан: {e}"))?;
    Ok(check_hero(&spec))
}

/// Опыт отряда и журнал опыта мастера.
#[tauri::command]
fn xp_status(state: State<'_, SessionState>) -> Result<dnd_engine::XpStatus, String> {
    Ok(lock(&state)?.xp_status())
}

/// Повышение уровня по листу нового уровня из мастера создания.
#[tauri::command]
fn level_up(spec: serde_json::Value, state: State<'_, SessionState>) -> Result<String, String> {
    let spec: HeroSpec =
        serde_json::from_value(spec).map_err(|e| format!("Лист героя не прочитан: {e}"))?;
    lock(&state)?.level_up(spec).map_err(|e| e.to_string())
}

/// Повышение уровня в выбранном классе: мультикласс и отряд «Дома Стрэндж».
#[tauri::command]
fn level_up_class(
    id: String,
    gain: serde_json::Value,
    state: State<'_, SessionState>,
) -> Result<String, String> {
    let gain: LevelGain =
        serde_json::from_value(gain).map_err(|e| format!("Новый уровень не прочитан: {e}"))?;
    lock(&state)?.level_up_class(&id, gain).map_err(|e| e.to_string())
}

/// Живая сводка «что сейчас»: правка игроком.
#[tauri::command]
fn set_scene_now(text: String, state: State<'_, SessionState>) -> Result<PartyView, String> {
    let mut session = lock(&state)?;
    session.set_scene_now(&text);
    Ok(session.party_view())
}

/// Можно ли принять спутника и какого уровня.
#[tauri::command]
fn recruit_info(state: State<'_, SessionState>) -> Result<dnd_engine::RecruitInfo, String> {
    Ok(lock(&state)?.recruit_info())
}

/// Предложения мастера принять персонажа в отряд.
#[tauri::command]
fn recruit_requests(
    state: State<'_, SessionState>,
) -> Result<Vec<dnd_engine::RecruitRequest>, String> {
    Ok(lock(&state)?.recruit_requests().to_vec())
}

/// Принять спутника по листу (необязательно — по предложению мастера `request`).
#[tauri::command]
fn add_member(
    spec: serde_json::Value,
    request: Option<u64>,
    state: State<'_, SessionState>,
) -> Result<String, String> {
    let spec: HeroSpec =
        serde_json::from_value(spec).map_err(|e| format!("Лист героя не прочитан: {e}"))?;
    lock(&state)?.add_member(spec, request).map_err(|e| e.to_string())
}

#[tauri::command]
fn dismiss_recruit(id: u64, state: State<'_, SessionState>) -> Result<bool, String> {
    Ok(lock(&state)?.dismiss_recruit(id))
}

/// Новая своя кампания вместо текущей игры.
#[tauri::command]
fn start_campaign(
    campaign: serde_json::Value,
    scene: serde_json::Value,
    gold: u32,
    state: State<'_, SessionState>,
) -> Result<PartyView, String> {
    let campaign: Campaign =
        serde_json::from_value(campaign).map_err(|e| format!("Кампания не прочитана: {e}"))?;
    let scene: Scene =
        serde_json::from_value(scene).map_err(|e| format!("Сцена не прочитана: {e}"))?;
    let mut session = lock(&state)?;
    session.start_campaign(campaign, scene, gold).map_err(|e| e.to_string())?;
    Ok(session.party_view())
}

/// Кампания «Дом Стрэндж» с начала.
#[tauri::command]
fn restart_demo(state: State<'_, SessionState>) -> Result<PartyView, String> {
    let mut session = lock(&state)?;
    session.restart_demo();
    Ok(session.party_view())
}

/// Автосохранение: файл `auto-N.json` и сведения о нём `auto-N.meta.json`
/// в папке данных приложения.
#[derive(serde::Serialize, serde::Deserialize)]
struct AutosaveMeta {
    slot: u8,
    saved_at: String,
    day: Option<u32>,
    location: String,
    /// Название ручного сохранения (у автосохранений пусто).
    #[serde(default)]
    name: String,
}

/// Ячейки 0–4 — автосохранения по кругу, 10–19 — ручные сохранения игрока.
const AUTOSAVE_SLOTS: u8 = 5;
const MANUAL_SLOTS: std::ops::Range<u8> = 10..20;

fn all_slots() -> impl Iterator<Item = u8> {
    (0..AUTOSAVE_SLOTS).chain(MANUAL_SLOTS)
}

/// ID кампании для имени папки: «strange» — «Дом Стрэндж» (старая папка), иначе своя.
fn check_campaign(campaign: &str) -> Result<(), String> {
    let ok = !campaign.is_empty()
        && campaign.len() <= 40
        && campaign
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err(format!("Недопустимый ID кампании «{campaign}»"))
    }
}

fn data_dir(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    app.path().app_data_dir().map_err(|e| format!("Нет папки данных приложения: {e}"))
}

fn autosave_dir(app: &tauri::AppHandle, campaign: &str) -> Result<std::path::PathBuf, String> {
    check_campaign(campaign)?;
    let root = data_dir(app)?.join("autosaves");
    let dir = if campaign == "strange" { root } else { root.join(campaign) };
    std::fs::create_dir_all(&dir).map_err(|e| format!("Не создать папку автосохранений: {e}"))?;
    Ok(dir)
}

fn check_slot(slot: u8) -> Result<(), String> {
    if slot < AUTOSAVE_SLOTS || MANUAL_SLOTS.contains(&slot) {
        Ok(())
    } else {
        Err(format!("Нет ячейки автосохранения {slot}"))
    }
}

#[tauri::command]
fn autosave_list(app: tauri::AppHandle, campaign: String) -> Result<Vec<AutosaveMeta>, String> {
    let dir = autosave_dir(&app, &campaign)?;
    Ok(all_slots()
        .filter_map(|slot| {
            let text = std::fs::read_to_string(dir.join(format!("auto-{slot}.meta.json"))).ok()?;
            let meta: AutosaveMeta = serde_json::from_str(&text).ok()?;
            dir.join(format!("auto-{slot}.json")).exists().then_some(meta)
        })
        .collect())
}

#[tauri::command]
// Аргументы команды приходят из интерфейса по именам — структура тут ничего не упростит.
#[allow(clippy::too_many_arguments)]
fn autosave_write(
    app: tauri::AppHandle,
    campaign: String,
    slot: u8,
    json: String,
    saved_at: String,
    day: Option<u32>,
    location: String,
    name: Option<String>,
) -> Result<bool, String> {
    check_slot(slot)?;
    let dir = autosave_dir(&app, &campaign)?;
    let tmp = dir.join(format!("auto-{slot}.json.tmp"));
    std::fs::write(&tmp, json).map_err(|e| format!("Автосохранение не записано: {e}"))?;
    std::fs::rename(&tmp, dir.join(format!("auto-{slot}.json")))
        .map_err(|e| format!("Автосохранение не записано: {e}"))?;
    let name: String = name.unwrap_or_default().chars().take(80).collect();
    let meta = AutosaveMeta { slot, saved_at, day, location, name };
    let text = serde_json::to_string(&meta).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(format!("auto-{slot}.meta.json")), text)
        .map_err(|e| format!("Автосохранение не записано: {e}"))?;
    Ok(true)
}

#[tauri::command]
fn autosave_read(app: tauri::AppHandle, campaign: String, slot: u8) -> Result<String, String> {
    check_slot(slot)?;
    std::fs::read_to_string(autosave_dir(&app, &campaign)?.join(format!("auto-{slot}.json")))
        .map_err(|e| format!("Автосохранение не прочитано: {e}"))
}

/// Сохранение в файл: в приложениях ссылка «скачать» не работает, файл пишет Rust.
/// ПК — папка «Загрузки», Android — общая папка Download (Android 11+ разрешает приложению
/// создавать в ней свои файлы без разрешений). Возвращает полный путь к файлу.
#[tauri::command]
fn export_save(app: tauri::AppHandle, name: String, json: String) -> Result<String, String> {
    let safe: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || " -_.()".contains(c) { c } else { '_' })
        .collect::<String>()
        .trim()
        .trim_start_matches('.')
        .to_string();
    let safe = if safe.is_empty() { "sheet.json".to_string() } else { safe };
    // Сохранения и листы — .json; лист для Word — .doc (HTML), для печати — .html; PDF — текстовый
    // (ASCII); журнал «Логирования» — .txt.
    let known = [".json", ".doc", ".html", ".pdf", ".txt"].iter().any(|ext| safe.ends_with(ext));
    let safe = if known { safe } else { format!("{safe}.json") };
    let dir = export_dir(&app)?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Нет папки для сохранения ({}): {e}", dir.display()))?;
    let path = dir.join(&safe);
    std::fs::write(&path, json)
        .map_err(|e| format!("Файл не записан ({}): {e}", path.display()))?;
    Ok(path.display().to_string())
}

#[cfg(target_os = "android")]
fn export_dir(_app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(std::path::PathBuf::from("/storage/emulated/0/Download/DnD Game AI"))
}

#[cfg(not(target_os = "android"))]
fn export_dir(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    app.path()
        .download_dir()
        .or_else(|_| app.path().document_dir())
        .map_err(|e| format!("Нет папки «Загрузки»: {e}"))
}

/// Удаление сохранения из ячейки (автосохранения или ручного).
#[tauri::command]
fn autosave_delete(app: tauri::AppHandle, campaign: String, slot: u8) -> Result<bool, String> {
    check_slot(slot)?;
    let dir = autosave_dir(&app, &campaign)?;
    for file in [format!("auto-{slot}.json"), format!("auto-{slot}.meta.json")] {
        match std::fs::remove_file(dir.join(file)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Сохранение не удалено: {e}")),
        }
    }
    Ok(true)
}

/// Удаляет папку сохранений своей кампании целиком.
#[tauri::command]
fn campaign_delete_saves(app: tauri::AppHandle, campaign: String) -> Result<bool, String> {
    check_campaign(&campaign)?;
    if campaign == "strange" {
        return Err("Сохранения «Дома Стрэндж» удаляются по одному".into());
    }
    let dir = data_dir(&app)?.join("autosaves").join(&campaign);
    match std::fs::remove_dir_all(dir) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(format!("Сохранения кампании не удалены: {e}")),
    }
}

/// Список своих кампаний (`campaigns.json` в папке данных; ведёт интерфейс).
#[tauri::command]
fn campaigns_read(app: tauri::AppHandle) -> Result<String, String> {
    let path = data_dir(&app)?.join("campaigns.json");
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok("[]".into()),
        Err(e) => Err(format!("Список кампаний не прочитан: {e}")),
    }
}

#[tauri::command]
fn campaigns_write(app: tauri::AppHandle, json: String) -> Result<bool, String> {
    serde_json::from_str::<serde_json::Value>(&json)
        .map_err(|e| format!("Список кампаний повреждён: {e}"))?;
    let dir = data_dir(&app)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("Нет папки данных: {e}"))?;
    let tmp = dir.join("campaigns.json.tmp");
    std::fs::write(&tmp, json).map_err(|e| format!("Список кампаний не записан: {e}"))?;
    std::fs::rename(&tmp, dir.join("campaigns.json"))
        .map_err(|e| format!("Список кампаний не записан: {e}"))?;
    Ok(true)
}

/// Ссылка открывается в системном браузере (окно приложения внешние ссылки не открывает).
#[tauri::command]
fn open_url(app: tauri::AppHandle, url: String) -> Result<bool, String> {
    use tauri_plugin_opener::OpenerExt;
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Открываются только веб-ссылки".into());
    }
    app.opener().open_url(url, None::<&str>).map(|()| true).map_err(|e| e.to_string())
}

#[tauri::command]
fn undo_master_turn(state: State<'_, SessionState>) -> Result<Vec<String>, String> {
    lock(&state)?.undo_master_turn().map_err(|e| e.to_string())
}

// ───────────────────────────── озвучка ─────────────────────────────

/// Встроенный Silero (Windows): модель грузится при первой фразе; раздача в сеть — по кнопке.
#[derive(Default)]
struct TtsState {
    #[cfg(windows)]
    silero: Mutex<Option<std::sync::Arc<Mutex<tts::silero::Silero>>>>,
    #[cfg(windows)]
    share: Mutex<Option<tts::share::Share>>,
}

#[cfg(windows)]
fn silero_engine(
    app: &tauri::AppHandle,
    state: &TtsState,
) -> Result<std::sync::Arc<Mutex<tts::silero::Silero>>, String> {
    let mut slot = lock(&state.silero)?;
    if let Some(engine) = slot.as_ref() {
        return Ok(engine.clone());
    }
    let dir = app.path().resource_dir().map_err(|e| format!("Нет папки приложения: {e}"))?;
    let engine = std::sync::Arc::new(Mutex::new(tts::silero::Silero::load(&dir)?));
    *slot = Some(engine.clone());
    Ok(engine)
}

#[tauri::command]
fn tts_silero_available(app: tauri::AppHandle) -> bool {
    #[cfg(windows)]
    {
        app.path().resource_dir().map(|d| tts::silero::installed(&d)).unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        false
    }
}

#[tauri::command]
async fn tts_silero_voices(
    app: tauri::AppHandle,
    state: State<'_, TtsState>,
) -> Result<Vec<tts::VoiceInfo>, String> {
    #[cfg(windows)]
    {
        let engine = silero_engine(&app, &state)?;
        let voices = lock(&*engine)?.voices();
        Ok(voices)
    }
    #[cfg(not(windows))]
    {
        let _ = (app, state);
        Err("Встроенный Silero есть только в версии для Windows".into())
    }
}

#[tauri::command]
async fn tts_silero_synth(
    app: tauri::AppHandle,
    state: State<'_, TtsState>,
    voice: String,
    text: String,
    rate: f32,
) -> Result<tauri::ipc::Response, String> {
    #[cfg(windows)]
    {
        let engine = silero_engine(&app, &state)?;
        let wav = tauri::async_runtime::spawn_blocking(move || -> Result<Vec<u8>, String> {
            let pcm = lock(&*engine)?.synth(&text, &voice, rate)?;
            Ok(tts::wav_from_f32(&pcm, tts::silero::SAMPLE_RATE))
        })
        .await
        .map_err(|e| format!("Silero: {e}"))??;
        Ok(tauri::ipc::Response::new(wav))
    }
    #[cfg(not(windows))]
    {
        let _ = (app, state, voice, text, rate);
        Err("Встроенный Silero есть только в версии для Windows".into())
    }
}

/// Состояние раздачи озвучки в сеть (`running: false` — выключена или недоступна).
#[tauri::command]
fn tts_share_status(state: State<'_, TtsState>) -> Result<serde_json::Value, String> {
    #[cfg(windows)]
    {
        let share = lock(&state.share)?;
        let mut status = match share.as_ref() {
            Some(s) => serde_json::to_value(s.status()).map_err(|e| e.to_string())?,
            None => {
                serde_json::json!({ "running": false, "port": tts::share::DEFAULT_PORT, "address": null })
            }
        };
        let port = status["port"].as_u64().unwrap_or(u64::from(tts::share::DEFAULT_PORT)) as u16;
        // Телефон может быть в другой сети, чем основной маршрут, — показываем все адреса ПК.
        status["addresses"] = serde_json::json!(tts::share::lan_addresses()
            .into_iter()
            .map(|ip| format!("http://{ip}:{port}"))
            .collect::<Vec<_>>());
        status["firewall"] = serde_json::json!(tts::share::firewall_allowed(port));
        Ok(status)
    }
    #[cfg(not(windows))]
    {
        let _ = state;
        Ok(
            serde_json::json!({ "running": false, "port": 5150, "address": null, "addresses": [], "firewall": true }),
        )
    }
}

/// Разрешает порт раздачи озвучки в брандмауэре Windows (игрок подтверждает запрос прав).
#[tauri::command]
fn tts_share_firewall(state: State<'_, TtsState>) -> Result<bool, String> {
    #[cfg(windows)]
    {
        let port =
            lock(&state.share)?.as_ref().map_or(tts::share::DEFAULT_PORT, |s| s.status().port);
        tts::share::firewall_allow(port)?;
        Ok(true)
    }
    #[cfg(not(windows))]
    {
        let _ = state;
        Err("Брандмауэр настраивается только в версии для Windows".into())
    }
}

#[tauri::command]
fn tts_share_start(
    app: tauri::AppHandle,
    state: State<'_, TtsState>,
    port: u16,
) -> Result<serde_json::Value, String> {
    #[cfg(windows)]
    {
        let engine = silero_engine(&app, &state)?;
        let for_voices = engine.clone();
        let voices: tts::share::VoicesFn = std::sync::Arc::new(move || {
            let list = lock(&*for_voices)?.voices();
            serde_json::to_string(&tts::ServerVoices { engine: "silero".into(), voices: list })
                .map_err(|e| e.to_string())
        });
        let synth: tts::share::SynthFn = std::sync::Arc::new(move |voice, text, rate| {
            let pcm = lock(&*engine)?.synth(text, voice, rate)?;
            Ok(tts::wav_from_f32(&pcm, tts::silero::SAMPLE_RATE))
        });
        let mut share = lock(&state.share)?;
        *share = None;
        let started = tts::share::Share::start(port, voices, synth)?;
        let status = started.status();
        *share = Some(started);
        serde_json::to_value(status).map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = (app, state, port);
        Err("Раздача озвучки в сеть есть только в версии для Windows".into())
    }
}

#[tauri::command]
fn tts_share_stop(state: State<'_, TtsState>) -> Result<bool, String> {
    #[cfg(windows)]
    {
        Ok(lock(&state.share)?.take().is_some())
    }
    #[cfg(not(windows))]
    {
        let _ = state;
        Ok(false)
    }
}

#[tauri::command]
async fn tts_cloud_models(
    provider: Provider,
    ai: State<'_, AiState>,
) -> Result<Vec<String>, String> {
    let settings = lock(&ai.settings)?.clone();
    tts::cloud_models(&ai.client, &settings, provider).await
}

#[tauri::command]
async fn tts_cloud_synth(
    provider: Provider,
    model: String,
    voice: String,
    text: String,
    rate: f32,
    ai: State<'_, AiState>,
) -> Result<tauri::ipc::Response, String> {
    let settings = lock(&ai.settings)?.clone();
    let bytes =
        tts::cloud_synth(&ai.client, &settings, provider, &model, &voice, &text, rate).await?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
async fn tts_server_voices(
    url: String,
    ai: State<'_, AiState>,
) -> Result<tts::ServerVoices, String> {
    tts::server_voices(&ai.client, &url).await
}

#[tauri::command]
async fn tts_server_synth(
    url: String,
    voice: String,
    text: String,
    rate: f32,
    ai: State<'_, AiState>,
) -> Result<tauri::ipc::Response, String> {
    Ok(tauri::ipc::Response::new(tts::server_synth(&ai.client, &url, &voice, &text, rate).await?))
}

#[tauri::command]
fn ai_settings(ai: State<'_, AiState>) -> Result<AiSettingsView, String> {
    Ok(lock(&ai.settings)?.view())
}

#[tauri::command]
fn ai_set_key(
    provider: Provider,
    key: String,
    ai: State<'_, AiState>,
) -> Result<AiSettingsView, String> {
    let mut settings = lock(&ai.settings)?;
    settings.set_key(provider, &key)?;
    ai.store.save(&settings)?;
    Ok(settings.view())
}

#[tauri::command]
fn ai_select_model(
    provider: Provider,
    model: String,
    ai: State<'_, AiState>,
) -> Result<AiSettingsView, String> {
    let mut settings = lock(&ai.settings)?;
    settings.provider = provider;
    settings.model = Some(model);
    ai.store.save(&settings)?;
    Ok(settings.view())
}

/// После переспроса бойцы всё ещё не сходили (решение владельца 10.12.2026): спутник бьёт сам,
/// противник выжидает. Строки — в конец рассказа.
#[tauri::command]
fn prepared_fill(text: String, state: State<'_, SessionState>) -> Result<Vec<String>, String> {
    Ok(lock(&state)?.prepared_fill(&text))
}

/// Бойцы с готовыми атаками, не сходившие в ходе мастера (пак 0.12.0): строка для повтора хода.
#[tauri::command]
fn prepared_reask(text: String, state: State<'_, SessionState>) -> Result<Option<String>, String> {
    let session = lock(&state)?;
    Ok(session.prepared_reask(&text))
}

/// Итог броска игрока этого хода — для лога лотка.
#[tauri::command]
fn player_roll(state: State<'_, SessionState>) -> Result<Option<String>, String> {
    let session = lock(&state)?;
    Ok(dnd_master::player_roll_line(&session))
}

/// Бросок, объявленный мастером (`expect_roll`): лоток ставит его в очередь.
#[tauri::command]
fn expected_roll(
    state: State<'_, SessionState>,
) -> Result<Option<dnd_engine::ExpectedRoll>, String> {
    Ok(lock(&state)?.expected_roll().cloned())
}

/// Настройка игры «Броски только через лоток»: число, набранное рукой, — не бросок.
#[tauri::command]
fn set_tray_only(on: bool, state: State<'_, SessionState>) -> Result<(), String> {
    lock(&state)?.set_tray_only(on);
    Ok(())
}

/// Спокойное начало новой кампании: сколько ходов мастера идёт вступление (0 — выключить).
#[tauri::command]
fn set_opening_turns(turns: u32, state: State<'_, SessionState>) -> Result<(), String> {
    lock(&state)?.set_opening_turns(turns);
    Ok(())
}

/// Глубина размышлений Claude: "low", "medium", "high", "default"; пустая — по умолчанию.
#[tauri::command]
fn ai_set_claude_effort(effort: String, ai: State<'_, AiState>) -> Result<AiSettingsView, String> {
    let mut settings = lock(&ai.settings)?;
    if !["", "low", "medium", "high", "default"].contains(&effort.trim()) {
        return Err(format!("неизвестная глубина размышлений «{effort}»"));
    }
    settings.set_claude_effort(&effort);
    ai.store.save(&settings)?;
    Ok(settings.view())
}

/// Модель второго шага (данные движка) для провайдера; пустая строка — та же, что у мастера.
#[tauri::command]
fn ai_select_update_model(
    provider: Provider,
    model: String,
    ai: State<'_, AiState>,
) -> Result<AiSettingsView, String> {
    let mut settings = lock(&ai.settings)?;
    settings.set_update_model(provider, &model);
    ai.store.save(&settings)?;
    Ok(settings.view())
}

/// Текст потокового ответа для игрока: рассказ прошлых кругов и новый текст без блоков
/// команд («```engine»), выражений пула («[[…]]» → 🎲) и недописанной разметки.
fn stream_view(before: &str, text: &str) -> String {
    let text = text.split("```").next().unwrap_or("");
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("[[") {
        out.push_str(&rest[..start]);
        match rest[start..].find("]]") {
            Some(end) => {
                out.push('🎲');
                rest = &rest[start + end + 2..];
            }
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    let out = out.trim_end_matches(['[', '`']).trim();
    if before.trim().is_empty() {
        out.to_string()
    } else {
        format!("{}\n\n{out}", before.trim())
    }
}

/// Сложить учёт токенов запроса к модели в итог хода.
fn add_usage(total: &mut MasterReply, part: &MasterReply) {
    let sum = |a: Option<u64>, b: Option<u64>| match (a, b) {
        (None, None) => None,
        (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
    };
    total.output_tokens = sum(total.output_tokens, part.output_tokens);
    total.fresh_tokens = sum(total.fresh_tokens, part.fresh_tokens);
    total.requests += part.requests;
}

#[tauri::command]
async fn ai_list_models(
    provider: Provider,
    ai: State<'_, AiState>,
) -> Result<Vec<ModelInfo>, String> {
    let settings = lock(&ai.settings)?.clone();
    ai::list_models(&ai.client, &settings, provider).await
}

/// Ответ мастера. Провайдер и модель берутся из настроек в момент вызова — так работает
/// горячее переключение моделей.
///
/// Мастер получает системный текст сцены (кодекс, снимок, хроника — неизменный до смены
/// сцены) и последнюю реплику с изменениями за ход и заявкой. Запросы бросков и запросы к
/// движку обслуживаются по ходу; рассказ до них не теряется. При `two_step` команды движка
/// не выполняются: рассказ уходит игроку сразу, данные обновляет [`ai_update`].
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn ai_chat(
    history: Vec<ChatMessage>,
    kb_extra: Option<String>,
    two_step: Option<bool>,
    short_sheet: Option<bool>,
    narration: Option<String>,
    app: tauri::AppHandle,
    ai: State<'_, AiState>,
    session: State<'_, SessionState>,
) -> Result<MasterReply, String> {
    let settings = lock(&ai.settings)?.clone();
    let two_step = two_step.unwrap_or(false);
    let player_text = history
        .iter()
        .rev()
        .find(|m| m.role == ai::Role::Player)
        .map(|m| m.text.clone())
        .unwrap_or_default();
    let request = dnd_master::master_request_narrated(
        &mut *lock(&session)?,
        &player_text,
        kb_extra.as_deref().unwrap_or(""),
        two_step,
        short_sheet.unwrap_or(false),
        narration.as_deref().unwrap_or(""),
    );
    let system = request.system_parts;
    let hero_roll = request.hero_roll;
    let mut history = history;
    if let Some(last) = history.iter_mut().rev().find(|m| m.role == ai::Role::Player) {
        last.text = request.turn;
    }
    // История до текущего хода не меняется между ходами (интерфейс сдвигает её порциями) —
    // у Claude она кэшируется; броски и исправления дописываются после метки.
    let cache_upto = history.len().checked_sub(2);
    let blocks = prompt_blocks(&system, &history);
    let mut usage: Option<MasterReply> = None;
    let mut rolls = Vec::new();
    let mut raw = Vec::new();
    let mut prose: Vec<String> = Vec::new();
    let mut carried = String::new();
    let mut prompt_tokens = None;
    let mut cached_tokens = None;
    let mut cache_write_tokens = None;
    let mut prompt_chars = 0;
    let mut round = 0;
    let mut reply = loop {
        // Потоковый ответ сильных моделей Claude: рассказ виден по мере написания
        // (решение владельца 30.11.2026). Служебная разметка игроку не показывается.
        let shown_before = prose.join("\n\n");
        let last_len = AtomicUsize::new(0);
        let sink = |text: &str| {
            let view = stream_view(&shown_before, text);
            let before = last_len.load(Ordering::Relaxed);
            if view.len() >= before + 40
                || (view.len() > before && view.ends_with(['.', '!', '?', '\n']))
            {
                last_len.store(view.len(), Ordering::Relaxed);
                let _ = app.emit("master-stream", view);
            }
        };
        let reply =
            ai::chat_with(&ai.client, &settings, &system, &history, false, cache_upto, Some(&sink))
                .await?;
        match usage.as_mut() {
            Some(total) => add_usage(total, &reply),
            None => usage = Some(reply.clone()),
        }
        prompt_tokens = prompt_tokens.max(reply.prompt_tokens);
        cached_tokens = cached_tokens.max(reply.cached_tokens);
        cache_write_tokens = cache_write_tokens.max(reply.cache_write_tokens);
        prompt_chars = prompt_chars.max(reply.prompt_chars);
        raw.push(reply.text.clone());
        // Запросы бросков и сведений: движок отвечает, мастер продолжает ход с места остановки.
        if round < dnd_master::MAX_ROLL_ROUNDS {
            let rolled = dnd_master::run_rolls(&mut *lock(&session)?, &reply.text);
            if let Some(r) = rolled {
                round += 1;
                history.push(ai::ChatMessage { role: ai::Role::Master, text: reply.text });
                history.push(ai::ChatMessage { role: ai::Role::Player, text: r.feedback });
                rolls.extend(r.rolls);
                if !r.prose.is_empty() {
                    prose.push(r.prose);
                }
                if !r.carried.is_empty() {
                    carried.push_str(&r.carried);
                    carried.push('\n');
                }
                continue;
            }
        }
        break reply;
    };
    // Часть до запроса броска, которую продолжение пересказало, — не дважды (0.11.2).
    let mut full = dnd_master::join_rounds(&prose, &reply.text);
    // История мастера — его ответ с тегами пула, а не текст чата (H1, 0.11.3).
    reply.history_text = dnd_master::narration_parts(&full).0;
    reply.prompt_tokens = prompt_tokens;
    reply.cached_tokens = cached_tokens;
    reply.cache_write_tokens = cache_write_tokens;
    reply.prompt_chars = prompt_chars;
    if let Some(total) = usage {
        reply.output_tokens = total.output_tokens;
        reply.fresh_tokens = total.fresh_tokens;
        reply.requests = total.requests;
    }
    reply.blocks = blocks;
    reply.hero_roll = hero_roll;
    // Выражения пула кубов [[1d8+3]]: итог считает движок из кубов хода и подставляет в текст.
    // В двухшаговом ходе урон по отряду учтёт второй шаг по числам из рассказа.
    let pooled = dnd_master::resolve_pool(&mut *lock(&session)?, &full, !two_step);
    full = pooled.text;
    if !pooled.commands.is_empty() {
        carried.push_str(&pooled.commands);
        carried.push('\n');
    }
    rolls.extend(pooled.rolls);
    reply.rolls = rolls;
    reply.raw = raw;
    // Числа пула мастер видел заранее и мог назвать прямо («d20 14 из пула») — это не выдумка.
    let mut engine_faces = dnd_master::rolled_faces(&reply.rolls);
    engine_faces.extend(lock(&session)?.dice_pool().faces());
    // Очередь инициативы: мастер называет её числа («инициатива — 17») — это не выдумка.
    engine_faces.extend(
        lock(&session)?.initiative_order().iter().filter_map(|(_, v)| u32::try_from(*v).ok()),
    );
    if two_step {
        // Ответ вне игры «((…))»: мир стоит — без сводки и второго шага.
        let out_of_game = dnd_master::out_of_game_reply(&full);
        let now = dnd_master::scene_now(&full);
        if !now.is_empty() && !out_of_game {
            lock(&session)?.set_scene_now(&now);
        }
        let (text, written, no_changes) = dnd_master::narration_parts(&full);
        if out_of_game {
            // Вне игры второго шага нет: учёт («начисли опыт») движок выполняет сразу.
            let turn = dnd_master::apply_directives(&mut *lock(&session)?, &full);
            reply.fabricated = Vec::new();
            reply.text = turn.text;
            reply.actions = turn.actions;
            reply.written_commands = String::new();
            reply.no_changes = true;
            reply.pending_update = false;
            return Ok(reply);
        }
        lock(&session)?.note_met_in_narration(&text);
        dnd_master::narration_rolls(&mut *lock(&session)?, &written);
        reply.fabricated =
            dnd_master::fabricated_rolls_for(&*lock(&session)?, &text, &engine_faces, &player_text);
        reply.text = text;
        reply.written_commands = format!("{carried}{written}").trim().to_string();
        reply.no_changes = no_changes && carried.trim().is_empty();
        reply.pending_update = true;
        return Ok(reply);
    }
    full.push('\n');
    full.push_str(&carried);
    let mut turn = dnd_master::apply_directives(&mut *lock(&session)?, &full);
    let base_history = history.len();
    // Отказы движка: один повтор — мастер присылает исправленные команды, они входят в тот же ход.
    if let Some(request) = dnd_master::repair_request(&turn.actions) {
        history.push(ai::ChatMessage { role: ai::Role::Master, text: reply.text.clone() });
        history.push(ai::ChatMessage { role: ai::Role::Player, text: request });
        if let Ok(fix) = ai::chat(&ai.client, &settings, &system, &history, false, cache_upto).await
        {
            add_usage(&mut reply, &fix);
            reply.raw.push(fix.text.clone());
            let fixed = dnd_master::apply_repair(&mut *lock(&session)?, &fix.text);
            turn.actions.extend(fixed.into_iter().map(|mut a| {
                a.summary = format!("исправлено: {}", a.summary);
                a
            }));
        }
    }
    // Рассказчик сменил время суток или герой (по сводке) ушёл, а сцена — нет: до показа игроку
    // мастер присылает время и место или переписывает ход (решения 23.11.2026).
    let check = dnd_master::turn_check(&*lock(&session)?, &turn.text);
    if let Some(request) = check {
        history.truncate(base_history);
        history.push(ai::ChatMessage { role: ai::Role::Master, text: reply.text.clone() });
        history.push(ai::ChatMessage { role: ai::Role::Player, text: request });
        if let Ok(fix) = ai::chat(&ai.client, &settings, &system, &history, false, cache_upto).await
        {
            add_usage(&mut reply, &fix);
            reply.raw.push(fix.text.clone());
            let fixed = dnd_master::apply_turn_check(&mut *lock(&session)?, &fix.text);
            if let Some(text) = fixed.text {
                turn.text = text;
                reply.history_text = dnd_master::narration_parts(&fix.text).0;
            }
            turn.actions.extend(fixed.actions.into_iter().map(|mut a| {
                a.summary = format!("проверка хода: {}", a.summary);
                a
            }));
        }
    }
    reply.fabricated = dnd_master::fabricated_rolls_for(
        &*lock(&session)?,
        &turn.text,
        &engine_faces,
        &player_text,
    );
    reply.text = turn.text;
    reply.actions = turn.actions;
    Ok(reply)
}

/// Второй шаг двухшагового хода: модель переводит рассказ мастера в команды движка
/// (ответ JSON, где провайдер это умеет), движок их выполняет. Один повтор при отказах.
#[tauri::command]
async fn ai_update(
    player_text: String,
    narration: String,
    written: Option<String>,
    ai: State<'_, AiState>,
    session: State<'_, SessionState>,
) -> Result<MasterReply, String> {
    let main = lock(&ai.settings)?.clone();
    // Второй шаг — отдельной, обычно дешёвой моделью: он только переводит рассказ в команды.
    let mut settings = main.clone();
    if let Some(model) = main.update_model() {
        settings.model = Some(model);
    }
    let request = dnd_master::update_request(
        &*lock(&session)?,
        &player_text,
        &narration,
        written.as_deref().unwrap_or(""),
    );
    let mut history = vec![ai::ChatMessage { role: ai::Role::Player, text: request.turn }];
    let blocks = prompt_blocks(&request.system_parts, &history);
    let first_try =
        ai::chat(&ai.client, &settings, &request.system_parts, &history, true, None).await;
    let mut reply = match first_try {
        Ok(reply) => reply,
        // Модель второго шага недоступна (нет в аккаунте, неверное имя) — ход не теряется:
        // шаг повторяется моделью мастера.
        Err(e) if settings.model != main.model => {
            settings = main.clone();
            let mut reply =
                ai::chat(&ai.client, &settings, &request.system_parts, &history, true, None)
                    .await?;
            reply.raw.push(format!("Модель второго шага не ответила ({e}) — взята модель мастера"));
            reply
        }
        Err(e) => return Err(e),
    };
    reply.blocks = blocks;
    let first = reply.text.clone();
    let mut turn =
        dnd_master::apply_directives(&mut *lock(&session)?, &dnd_master::update_commands(&first));
    reply.raw.insert(0, first.clone());
    if let Some(repair) = dnd_master::repair_request(&turn.actions) {
        history.push(ai::ChatMessage { role: ai::Role::Master, text: first });
        history.push(ai::ChatMessage {
            role: ai::Role::Player,
            text: format!(
                "{repair}\nОтветь JSON {{\"commands\":[...]}} только с исправленными командами."
            ),
        });
        if let Ok(fix) =
            ai::chat(&ai.client, &settings, &request.system_parts, &history, true, None).await
        {
            add_usage(&mut reply, &fix);
            reply.raw.push(fix.text.clone());
            let fixed = dnd_master::apply_repair(
                &mut *lock(&session)?,
                &dnd_master::update_commands(&fix.text),
            );
            turn.actions.extend(fixed.into_iter().map(|mut a| {
                a.summary = format!("исправлено: {}", a.summary);
                a
            }));
        }
    }
    reply.text = String::new();
    reply.actions = turn.actions;
    Ok(reply)
}

/// Разбивка запроса по блокам для «Логирования»: кодекс, снимок сцены, история, ход.
fn prompt_blocks(system: &[String], history: &[ai::ChatMessage]) -> Vec<ai::PromptBlock> {
    let chars = |s: &str| s.chars().count();
    let mut out: Vec<ai::PromptBlock> = match system {
        [codex, snapshot, rest @ ..] => {
            let mut blocks = vec![
                ai::PromptBlock { name: "кодекс".into(), chars: chars(codex) },
                ai::PromptBlock { name: "снимок сцены".into(), chars: chars(snapshot) },
            ];
            // Третий блок — правила хода боя, пока бой идёт (0.12.1).
            if let Some(fight) = rest.first() {
                blocks.push(ai::PromptBlock {
                    name: "правила боя".into(), chars: chars(fight)
                });
            }
            blocks
        }
        _ => vec![ai::PromptBlock {
            name: "системный текст".into(),
            chars: system.iter().map(|s| s.chars().count()).sum(),
        }],
    };
    let (turn, earlier) = history.split_last().map_or((0, 0), |(last, rest)| {
        (chars(&last.text), rest.iter().map(|m| chars(&m.text)).sum::<usize>())
    });
    out.push(ai::PromptBlock { name: "история".into(), chars: earlier });
    out.push(ai::PromptBlock { name: "сообщение хода".into(), chars: turn });
    out
}

/// «Выход» на главном экране.
#[tauri::command]
fn exit_app(app: tauri::AppHandle) {
    app.exit(0);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    // Одна копия игры на ПК: две копии писали бы автосохранения одной кампании (25.11.2026).
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
        if let Some(window) = app.webview_windows().into_values().next() {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
    }));
    builder
        .plugin(tauri_plugin_opener::init())
        // Сигнал готовности системным уведомлением, когда игра свёрнута (0.13.0).
        .plugin(tauri_plugin_notification::init())
        .manage(Mutex::new(Session::default()))
        .setup(|app| {
            let path = app.path().app_config_dir().ok().map(|dir| dir.join("ai-settings.json"));
            let store = SettingsStore::new(path);
            let settings = store.load();
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(ai::REQUEST_TIMEOUT_SECS))
                .build()
                .map_err(|e| format!("Не удалось создать HTTP-клиент: {e}"))?;
            app.manage(AiState { client, settings: Mutex::new(settings), store });
            app.manage(TtsState::default());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            roll_expression,
            prepared_reask,
            prepared_fill,
            chat_archive,
            master_update_apply,
            exit_app,
            lucky_reroll,
            character_sheet,
            party,
            treasury,
            save_state,
            treasury_add_manual,
            player_buy,
            spellbook,
            preparation_options,
            prepare_spells,
            copy_spell,
            change_slot,
            restore_slot,
            character_details,
            inventory,
            master_notes,
            master_undo_info,
            undo_master_turn,
            set_kb_cards,
            kb_overrides,
            add_note,
            update_note,
            delete_note,
            custom_cards,
            edit_sheet,
            revert_sheet_edit,
            sheet_proposals,
            xp_status,
            level_up,
            level_up_class,
            set_scene_now,
            recruit_info,
            recruit_requests,
            add_member,
            dismiss_recruit,
            resolve_proposal,
            create_card,
            update_card,
            delete_card,
            autosave_list,
            autosave_write,
            autosave_read,
            autosave_delete,
            campaign_delete_saves,
            campaigns_read,
            campaigns_write,
            export_save,
            validate_hero,
            start_campaign,
            restart_demo,
            open_url,
            load_state,
            ai_settings,
            ai_set_key,
            ai_select_model,
            ai_select_update_model,
            ai_set_claude_effort,
            set_tray_only,
            set_opening_turns,
            expected_roll,
            player_roll,
            ai_list_models,
            ai_chat,
            ai_update,
            tts_silero_available,
            tts_silero_voices,
            tts_silero_synth,
            tts_share_status,
            tts_share_firewall,
            tts_share_start,
            tts_share_stop,
            tts_cloud_models,
            tts_cloud_synth,
            tts_server_voices,
            tts_server_synth
        ])
        .run(tauri::generate_context!())
        .expect("не удалось запустить приложение");
}
