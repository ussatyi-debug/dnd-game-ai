//! Контекст мастера по сценам.
//!
//! Мастер получает запрос из трёх частей:
//! - системный текст из двух блоков: кодекс со шпаргалкой (не меняется всю игру) и снимок
//!   сцены с хроникой (не меняется до смены сцены). Провайдеры кэшируют начало запроса, а
//!   Claude — каждый блок отдельно: при смене сцены перезаписывается только снимок;
//! - последние заявки игрока с ответами мастера (их отбирает интерфейс);
//! - последнюю реплику — день, время, место и хиты отряда сейчас, изменения с начала сцены,
//!   журнал движка, напоминания, карточки по заявке, пул кубов, подсказку и саму заявку.
//!
//! Недостающее мастер запрашивает у движка командой `query` ([`answer_query`]), пересказы
//! дней пишет командой `chronicle`. Двухшаговый ход: рассказ отдельно, команды движка по
//! рассказу — вторым запросом ([`update_request`]).

use std::collections::BTreeMap;

use dnd_engine::knowledge::{matches, query_stems};
use dnd_engine::{CharacterKind, CustomCard, MasterMemo, NoteKind, NoteLayer, Session};
use serde_json::{json, Value};

use crate::{kb_index, magic_context, note_json, sheet_context};

/// Сколько последних заявок игрока (с ответами мастера) уходит мастеру по умолчанию.
pub const HISTORY_TURNS_DEFAULT: usize = 6;
/// Границы настройки длины истории.
pub const HISTORY_TURNS_MIN: usize = 4;
pub const HISTORY_TURNS_MAX: usize = 20;
/// Сколько последних записей журнала мастера входит в снимок сцены.
const SNAPSHOT_JOURNAL: usize = 10;
/// Сколько последних записей слоя игрока входит в снимок сцены (остальные — по заявке и query).
const SNAPSHOT_PLAYER_NOTES: usize = 15;
/// Сколько созданных по ходу игры карточек, подходящих к заявке, добавляется к реплике.
const TURN_CARDS_FOUND: usize = 3;
/// Сколько записей журнала, подходящих к заявке, добавляется к реплике.
const TURN_JOURNAL_FOUND: usize = 5;
/// Сколько последних записей этой сцены идут в [ИЗМЕНЕНИЯ] полным текстом.
const NOTES_FULL_IN_CHANGES: usize = 4;
/// Сколько последних дней хроники идёт целиком; более ранние — первой фразой.
const CHRONICLE_FULL_DAYS: usize = 7;
/// Через сколько ходов без обновления пересказа текущего дня мастер получает напоминание.
pub const CHRONICLE_REMINDER_TURNS: u32 = 10;
/// Через сколько ходов без смены времени суток мастеру напоминают, что время идёт.
const TIME_REMINDER_TURNS: u32 = 8;

/// Запрос к модели: системный текст и последняя реплика игрока.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct MasterRequest {
    /// Весь системный текст одним куском (для провайдеров без раздельного кэша).
    pub system: String,
    /// Те же блоки по отдельности: кодекс (не меняется всю игру), снимок сцены с хроникой и,
    /// пока идёт бой, правила хода боя. Claude кэширует каждый блок своей меткой.
    pub system_parts: Vec<String>,
    pub turn: String,
    /// Итог броска героя, внесённого движком в бой, — строкой в чат игрока: «атака: Никис →
    /// Голем — 28 (попадание, крит на 19: Великий Окуляр)» (0.11.3).
    pub hero_roll: Option<String>,
}

impl MasterRequest {
    fn new(parts: Vec<String>, turn: String) -> Self {
        Self { system: parts.join("\n"), system_parts: parts, turn, hero_roll: None }
    }
}

/// Место сцены для ключа снимка: самая внешняя локация по цепочке `parent` (таверна и её
/// подвал — одна сцена). Без карточки места — само место.
fn scene_place(session: &Session) -> String {
    let parent_of = |key: &str| -> Option<(String, Option<String>)> {
        let key = key.trim();
        session
            .kb_cards()
            .iter()
            .find(|c| c.id == key || c.title.eq_ignore_ascii_case(key))
            .map(|c| (c.id.clone(), c.parent.clone()))
            .or_else(|| {
                session
                    .custom_cards()
                    .iter()
                    .find(|c| c.id == key || c.title.eq_ignore_ascii_case(key))
                    .map(|c| (c.id.clone(), c.parent.clone()))
            })
    };
    let mut place = session.scene().location.clone();
    let mut current = parent_of(&place);
    // Глубина ограничена: зацикленные `parent` не повесят ход.
    for _ in 0..6 {
        let Some((id, parent)) = current else { break };
        place = id;
        current = parent.as_deref().and_then(parent_of);
    }
    place
}

/// Ключ сцены: смена дня, места (соседние места одной локации — та же сцена), состава сцены
/// или отдых — новая сцена.
fn scene_key(session: &Session) -> String {
    let scene = session.scene();
    let mut here: Vec<&str> = session
        .party()
        .iter()
        .filter(|c| c.location == scene.location)
        .map(|c| c.id.as_str())
        .collect();
    here.sort_unstable();
    format!(
        "{}|{}|{}|{}|{}|{}",
        session.campaign().map_or("", |c| c.title.as_str()),
        scene.day,
        scene_place(session),
        here.join(","),
        session.party().len(),
        session.rest_count()
    )
}

/// Состояние для списка изменений: «id|поле» → значение.
fn state_lines(session: &Session) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let scene = session.scene();
    out.push(("сцена|время".to_string(), scene.time_shown()));
    out.push(("сцена|ситуация".to_string(), scene.situation.clone()));
    for c in session.party() {
        let id = &c.id;
        let hp = &c.hit_points;
        let mut hits = format!("{}/{}", hp.current, hp.max);
        if hp.temporary > 0 {
            hits.push_str(&format!(" (+{} врем.)", hp.temporary));
        }
        out.push((format!("{id}|хиты"), hits));
        out.push((format!("{id}|где"), c.location.clone()));
        let d = c.details();
        let mut conditions = d.conditions.join(", ");
        if d.exhaustion > 0 {
            if !conditions.is_empty() {
                conditions.push_str(", ");
            }
            conditions.push_str(&c.exhaustion_text().unwrap_or_default());
        }
        out.push((format!("{id}|состояния"), conditions));
        for r in c.resources() {
            out.push((format!("{id}|ресурс|{}", r.name()), format!("{}/{}", r.current(), r.max())));
        }
        if let Some(book) = c.spellbook() {
            for s in &book.slots {
                let label = if s.pact {
                    format!("ячейки договора {} круга", s.level)
                } else {
                    format!("ячейки {} круга", s.level)
                };
                out.push((
                    format!("{id}|ресурс|{label}"),
                    format!("{}/{}", s.pool.current(), s.pool.max()),
                ));
            }
        }
        for (place, items) in c.inventory_summary() {
            for item in items {
                out.push((format!("{id}|предмет|{place}: {item}"), "есть".to_string()));
            }
        }
    }
    for place in session.treasury_view().locations {
        for line in place.lines {
            out.push((format!("казна|{}|{}", place.name, line.name), line.quantity.to_string()));
        }
    }
    // База знаний: созданные карточки, статусы встроенных и записи — чтобы мастер видел
    // свои и чужие правки сразу, а не с новой сцены.
    for c in session.custom_cards() {
        out.push((format!("база|карточка|{}", c.id), card_line(c)));
    }
    for o in session.kb_overrides() {
        let note = if o.note.is_empty() { String::new() } else { format!(" ({})", o.note) };
        out.push((
            format!("база|статус|{}", o.card_id),
            format!("{}{note}", crate::status_label(&o.status)),
        ));
    }
    for n in session.notes() {
        let done = if n.done { " (отработано)" } else { "" };
        out.push((format!("база|запись|{}", n.id), format!("«{}»{done}: {}", n.title, n.text)));
    }
    out
}

/// Карточка одной строкой для списка изменений: название, id, статус, ход цели.
fn card_line(c: &CustomCard) -> String {
    let mut line = format!("«{}» [{}] {}/{}", c.title, c.id, c.layer, c.section);
    if let Some(link) = &c.link {
        line.push_str(&format!(" ↔ {link}"));
    }
    if let Some(s) = c.status.as_deref() {
        line.push_str(&format!(" — {}", crate::status_label(s)));
    }
    if let Some(g) = &c.goal {
        if !g.steps.is_empty() {
            let done = g.steps.iter().filter(|s| s.done).count();
            line.push_str(&format!("; шаги {done}/{}", g.steps.len()));
        }
        if let Some(last) = g.log.last() {
            line.push_str(&format!("; ход: {}", last.text));
        }
    }
    if !c.summary.is_empty() {
        line.push_str(&format!("; {}", c.summary));
    }
    line
}

/// Цель для снимка сцены и второго шага: всё, что нужно, чтобы её вести.
fn goal_json(c: &CustomCard) -> Value {
    let g = c.goal.clone().unwrap_or_default();
    json!({
        "id": c.id,
        "цель": c.title,
        "суть": c.summary,
        "статус": c.status.as_deref().map(crate::status_label),
        "заказчик": g.giver,
        "награда": g.reward,
        "срок_день": g.due_day,
        "шаги": g.steps.iter().enumerate().map(|(i, s)| format!("{}. {}{}", i + 1, s.text, if s.done { " — сделано" } else { "" })).collect::<Vec<_>>(),
        "ход": g.log.iter().rev().take(3).rev().map(|l| format!("День {}: {}", l.day, l.text)).collect::<Vec<_>>(),
    })
}

/// Изменения с момента снимка, строками для мастера.
fn changes(session: &Session, memo: &MasterMemo) -> Vec<String> {
    let names: BTreeMap<&str, &str> =
        session.party().iter().map(|c| (c.id.as_str(), c.name.as_str())).collect();
    let before: BTreeMap<&str, &str> =
        memo.baseline.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let now_lines = state_lines(session);
    let now: BTreeMap<&str, &str> =
        now_lines.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let who = |key: &str| -> (String, String) {
        let (owner, field) = key.split_once('|').unwrap_or((key, ""));
        let owner = match owner {
            "сцена" => "Сцена".to_string(),
            "казна" => "Казна".to_string(),
            id => names.get(id).map_or_else(|| id.to_string(), |n| (*n).to_string()),
        };
        let field = field.strip_prefix("ресурс|").unwrap_or(field);
        (owner, field.replace('|', " — "))
    };
    let mut out = Vec::new();
    for (key, value) in now.iter().filter(|(k, _)| !k.starts_with("база|")) {
        let (owner, field) = who(key);
        match before.get(key) {
            Some(old) if old == value => {}
            Some(old) => out.push(format!("{owner}: {field} {old} → {value}")),
            None if key.contains("|предмет|") => {
                let item = field.strip_prefix("предмет — ").unwrap_or(&field);
                out.push(format!("{owner}: получено — {item}"));
            }
            None => out.push(format!("{owner}: {field} — {value}")),
        }
    }
    for key in before.keys().filter(|k| !now.contains_key(*k) && !k.starts_with("база|")) {
        let (owner, field) = who(key);
        if key.contains("|предмет|") {
            let item = field.strip_prefix("предмет — ").unwrap_or(&field);
            out.push(format!("{owner}: больше нет — {item}"));
        } else if key.starts_with("казна|") {
            out.push(format!("{owner}: {field} — израсходовано полностью"));
        }
    }
    // База знаний. Записи этой сцены копятся с каждым ходом: полным текстом идут только
    // последние, остальные — заголовком (их писал сам мастер; текст — по запросу query).
    let kb = |map: &BTreeMap<&str, &str>, key: &str| map.get(key).map(|v| (*v).to_string());
    let mut touched: Vec<u64> = now
        .iter()
        .filter(|(k, v)| k.starts_with("база|запись|") && before.get(**k) != Some(*v))
        .filter_map(|(k, _)| k.rsplit('|').next()?.parse().ok())
        .collect();
    touched.sort_unstable();
    let full_from = touched.iter().rev().nth(NOTES_FULL_IN_CHANGES - 1).copied().unwrap_or(0);
    for (key, value) in now.iter().filter(|(k, _)| k.starts_with("база|")) {
        let old = kb(&before, key);
        if old.as_deref() == Some(*value) {
            continue;
        }
        let id = key.rsplit('|').next().unwrap_or_default();
        let new = old.is_none();
        if key.starts_with("база|карточка|") {
            out.push(format!(
                "{}: {value}",
                if new {
                    "Новая карточка"
                } else {
                    "Карточка изменена"
                }
            ));
        } else if key.starts_with("база|статус|") {
            out.push(format!("Статус карточки [{id}]: {value}"));
        } else if let Some(n) = session.notes().iter().find(|n| n.id.to_string() == id) {
            let layer = match n.layer {
                NoteLayer::Player => "игроку",
                NoteLayer::Master => "журнал мастера",
            };
            let who = if n.by_player { ", записал игрок" } else { "" };
            let compact: String;
            let value: &str = if n.id < full_from {
                let done = if n.done { " (отработано)" } else { "" };
                compact = format!("«{}»{done} — текст: query notes", n.title);
                &compact
            } else {
                value
            };
            if new {
                out.push(format!(
                    "Новая запись ({layer}, {}{who}) [запись {id}]: {value}",
                    n.kind.label()
                ));
            } else {
                out.push(format!("Запись изменена ({layer}{who}) [запись {id}]: {value}"));
            }
        }
    }
    for key in before.keys().filter(|k| k.starts_with("база|") && !now.contains_key(*k)) {
        let id = key.rsplit('|').next().unwrap_or_default();
        if key.starts_with("база|карточка|") {
            out.push(format!("Карточка удалена: {}", before[key]));
        } else if key.starts_with("база|статус|") {
            out.push(format!("Статус карточки [{id}] возвращён к исходному"));
        } else {
            out.push(format!("Запись удалена [запись {id}]: {}", before[key]));
        }
    }
    out
}

/// Снимок сцены: кто в сцене — с полными листами и магией, остальные — строкой.
fn snapshot(session: &Session, short: bool) -> Value {
    let party = session.party_view();
    let here = |id: &str| party.members.iter().any(|m| m.id == id && m.in_scene);
    let player =
        session.party().iter().find(|c| c.kind == CharacterKind::Player).map(|c| c.sheet());
    let journal: Vec<_> = session.notes().iter().filter(|n| n.layer == NoteLayer::Master).collect();
    let for_player: Vec<_> = session
        .notes()
        .iter()
        .filter(|n| n.layer == NoteLayer::Player && n.kind != NoteKind::Day)
        .collect();
    let player_from = for_player.len().saturating_sub(SNAPSHOT_PLAYER_NOTES);
    let recent = journal.len().saturating_sub(SNAPSHOT_JOURNAL);
    let timers: Vec<String> = session
        .notes()
        .iter()
        .filter(|n| n.kind == NoteKind::Timer && !n.done)
        .map(|n| format!("День {}: {} [запись {}]", n.due_day.unwrap_or(0), n.title, n.id))
        .collect();
    // Отдельно от большого json! ниже: вложенный объект внутри него делает выражение слишком
    // глубоким для wasm2js (веб-версия). Ключи — как в кодексе («situation»); место — на
    // начало сцены.
    let scene = json!({
        "day": party.scene.day,
        "location": party.scene.location,
        "situation": party.scene.situation,
    });
    json!({
        "своя_кампания": session.campaign().map(|c| c.title.clone()),
        // Время, место сейчас, сводка «СЕЙЧАС» и хиты — в блоке [СЦЕНА] каждого хода: здесь они
        // устаревали бы, а снимок кэшируется до смены сцены.
        "сцена": scene,
        "отряд": party.members.iter().map(|m| json!({
            "id": m.id,
            "имя": m.name,
            "вид": m.race,
            "пол": crate::gender_word(&m.gender),
            "кто": m.summary,
            "кд": m.armor_class,
            "где": m.location,
            "в_сцене": m.in_scene,
        })).collect::<Vec<_>>(),
        "персонаж_игрока": player,
        // Постоянная часть листов — в блоке «ЛИСТЫ ОТРЯДА» (кэш на всю игру), здесь — текущее.
        "листы_сейчас": session.party().iter().filter(|c| here(&c.id)).map(|c| (c.id.clone(), split_keys(sheet_context(c, short), SHEET_NOW).1)).collect::<serde_json::Map<_, _>>(),
        "магия_сейчас": session.party().iter().filter(|c| here(&c.id)).filter_map(|c| {
            let book = c.spellbook()?;
            Some((c.id.clone(), split_keys(magic_context(&book), MAGIC_NOW).1))
        }).collect::<serde_json::Map<_, _>>(),
        "казна_всего_зм": party.treasury_total / 100,
        "казна": session.treasury_view().locations.iter().filter(|l| !l.lines.is_empty()).map(|l| json!({
            "место": l.name,
            "id": l.id,
            "состав": l.lines.iter().map(holding_line).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "карточки_базы": kb_index(session),
        "цели_активные": session.active_goals().into_iter().map(goal_json).collect::<Vec<_>>(),
        "опыт": xp_context(session),
        "записи_базы_знаний": {
            "записи_игроку_последние": for_player[player_from..].iter().map(|n| note_json(session, n)).collect::<Vec<_>>(),
            "всего_записей_игроку": for_player.len(),
            "журнал_мастера_последние": journal[recent..].iter().map(|n| note_json(session, n)).collect::<Vec<_>>(),
            "всего_в_журнале": journal.len(),
        },
        "таймеры": timers,
    })
}

/// Поля листа, меняющиеся в игре: они идут в снимок сцены, остальное — в блок «ЛИСТЫ ОТРЯДА».
const SHEET_NOW: &[&str] = &["состояния", "истощение", "кости_хитов", "ресурсы", "инвентарь"];
/// Поля книги заклинаний, меняющиеся в игре.
const MAGIC_NOW: &[&str] = &["ячейки", "от_черт_и_предметов", "свитки", "подготовка_открыта"];

/// Объект JSON → (постоянные поля, поля из `now`).
fn split_keys(value: Value, now: &[&str]) -> (Value, Value) {
    let Value::Object(map) = value else { return (value, Value::Null) };
    let (dynamic, fixed): (serde_json::Map<_, _>, serde_json::Map<_, _>) =
        map.into_iter().partition(|(k, _)| now.contains(&k.as_str()));
    (Value::Object(fixed), Value::Object(dynamic))
}

/// Блок «ЛИСТЫ ОТРЯДА»: постоянная часть листов и заклинаний всего отряда. Меняется только
/// при повышении уровня, новом спутнике, подготовке заклинаний или настройке предмета, —
/// поэтому кэшируется вместе с кодексом, а не перезаписывается со снимком каждой сцены.
fn party_sheets(session: &Session, short: bool) -> String {
    let sheets: serde_json::Map<_, _> = session
        .party()
        .iter()
        .map(|c| (c.id.clone(), split_keys(sheet_context(c, short), SHEET_NOW).0))
        .collect();
    let magic: serde_json::Map<_, _> = session
        .party()
        .iter()
        .filter_map(|c| {
            Some((c.id.clone(), split_keys(magic_context(&c.spellbook()?), MAGIC_NOW).0))
        })
        .collect();
    let body = json!({ "листы": sheets, "магия": magic });
    format!(
        "\nЛИСТЫ ОТРЯДА (постоянная часть; текущее — «листы_сейчас», «магия_сейчас» в снимке и [СЦЕНА]):\n{}\n",
        serde_json::to_string(&body).unwrap_or_default()
    )
}

/// Хроника: главы из базы знаний кратко, дни этой игры — последние целиком.
fn chronicle_text(session: &Session) -> String {
    let mut out = String::new();
    let chapters: Vec<String> = session
        .kb_cards()
        .iter()
        .filter(|c| c.id.starts_with("chron."))
        .map(|c| {
            if c.summary.is_empty() {
                format!("- {}", c.title)
            } else {
                format!("- {}: {}", c.title, c.summary)
            }
        })
        .collect();
    if !chapters.is_empty() {
        out.push_str("Главы:\n");
        out.push_str(&chapters.join("\n"));
        out.push('\n');
    }
    let days = session.chronicle();
    let full_from = days.len().saturating_sub(CHRONICLE_FULL_DAYS);
    for (i, d) in days.iter().enumerate() {
        let text = if i < full_from { first_sentence(&d.text) } else { d.text.clone() };
        out.push_str(&format!("День {}: {text}\n", d.day));
    }
    if out.is_empty() {
        out.push_str("Пока пусто.\n");
    }
    out
}

fn first_sentence(text: &str) -> String {
    let end = text.find(['.', '!', '?']).map_or(text.len(), |i| i + 1);
    let cut: String = text[..end].chars().take(220).collect();
    if cut.len() < text.len() {
        format!("{cut} …")
    } else {
        cut
    }
}

/// Кодекс мастера: общая часть и слой кампании («Дом Стрэндж» или своя).
fn codex(session: &Session) -> String {
    let hero = session.party().iter().find(|p| p.kind == CharacterKind::Player);
    let hero_id = hero.map_or("pc.hero", |p| p.id.as_str());
    match session.campaign() {
        Some(c) => crate::codex::codex_text(
            Some((&c.title, hero.map_or("герой игрока", |p| p.name.as_str()))),
            hero_id,
        ),
        None => crate::codex::codex_text(None, hero_id),
    }
}

/// Правила хода боя для кампании сессии.
fn combat_rules(session: &Session) -> String {
    let hero = session.party().iter().find(|p| p.kind == CharacterKind::Player);
    let hero_id = hero.map_or("pc.hero", |p| p.id.as_str());
    crate::codex::combat_rules(session.campaign().is_none(), hero_id)
}

/// Снимок сцены с хроникой — второй блок системного текста: собирается при смене сцены,
/// иначе берётся готовый. Кодекс в нём не хранится: он собирается каждый ход заново и не
/// меняется всю игру.
fn scene_system(session: &mut Session, short: bool) -> MasterMemo {
    let key = format!("{}{}", scene_key(session), if short { "|короткий лист" } else { "" });
    if let Some(memo) = session.master_memo().filter(|m| m.key == key) {
        return memo.clone();
    }
    let snapshot = serde_json::to_string(&snapshot(session, short)).unwrap_or_default();
    let system =
        format!("СНИМОК СЦЕНЫ (JSON):\n{snapshot}\n\nХРОНИКА:\n{}", chronicle_text(session));
    let memo = MasterMemo {
        key,
        system,
        baseline: state_lines(session),
        last_note_id: session.notes().iter().map(|n| n.id).max().unwrap_or(0),
    };
    session.set_master_memo(memo.clone());
    memo
}

/// Подсказка движка по словам заявки: какие команды, скорее всего, понадобятся.
pub fn turn_hint(player_text: &str) -> Vec<&'static str> {
    if out_of_game(player_text) {
        return vec!["вне игры: ответ целиком в ((…)), без хода мира и команд"];
    }
    let t = player_text.to_lowercase().replace('ё', "е");
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    let mut out = Vec::new();
    if has(&["атак", "бью", "удар", "стреля", "рублю", "колю", "нападаю", "напада"])
    {
        out.push("атака: броски и урон противников и спутников — из пула [[…]]; урон отряду — [[… > id]]");
    }
    if has(&["колдую", "заклин", "читаю свит", "творю", "кастую"]) {
        out.push("заклинание: cast с ячейкой (или slot), эффекты — hp/condition");
    }
    if has(&[
        "провер",
        "ищу",
        "осматр",
        "убежда",
        "обман",
        "запуг",
        "краду",
        "крадусь",
        "прячусь",
        "взлам",
        "слуша",
    ]) {
        out.push("проверка: бросок героя — от игрока; противников и тайные — из пула [[…]]");
    }
    if has(&["который час", "сколько времени", "сколько сейчас времени", "на часы", "часы "])
    {
        out.push(
            "время: точные часы — {\"cmd\":\"query\",\"what\":\"time\"}; по памяти часы не называй",
        );
    }
    if has(&["отдых", "ночуем", "сплю", "привал", "ночлег"]) {
        out.push("отдых: rest short или long; при новом дне — chronicle прошедшего дня");
    }
    if has(&["покупа", "плачу", "заплат", "отдаю", "продаю", "куплю", "дарю", "беру", "забираю"])
    {
        out.push("покупка — buy; находки и награды — treasury; вещи — item add/remove/move");
    }
    if has(&[
        "задани",
        "поручени",
        "контракт",
        "заказ",
        "награда",
        "берусь",
        "соглашаюсь",
        "возьмусь",
        "принимаю",
    ]) {
        out.push(
            "задание: new_card player/goals (giver, reward, due_day, steps); подоплёка — note в журнал мастера",
        );
    }
    if has(&["иду", "едем", "идем", "отправля", "переход", "возвраща", "скачем", "плывем"])
    {
        out.push("перемещение: scene location (и time); спутник с заданием — move с task");
    }
    out
}

/// Заявка — разговор вне игры: «((…))» или «вне игры: …». Время мира стоит, бой не затихает.
pub fn out_of_game(player_text: &str) -> bool {
    let t = player_text.trim_start().to_lowercase();
    t.starts_with("((") || t.starts_with("вне игры") || t.starts_with("(вне игры")
}

/// Признаки нападения в заявке игрока: «атакую», «бью», «пинок», «стреляю», «режу»,
/// «кинжалом в…», бросок атаки или урона.
pub fn attack_signs(player_text: &str) -> bool {
    let t = player_text.to_lowercase().replace('ё', "е");
    [
        "атак",
        "бью ",
        "ударю",
        "ударяю",
        "пина",
        "пинок",
        "пинаю",
        "стреля",
        "выстрел",
        "режу",
        "рублю",
        "колю",
        "кинжалом в",
        "мечом в",
        "нападаю",
        "напада",
        "бросаюсь на",
        "заколоть",
        "убиваю",
        "душу ",
    ]
    .iter()
    .any(|w| t.contains(w))
}

/// Напоминание о пометке опыта за окончившийся бой: опыт по бестиарию — уже очками, с долей на
/// каждого члена отряда (раньше подсказка звала очки опыта «ПО»).
fn battle_xp_reminder(session: &Session) -> String {
    let party = session.xp_sharers();
    let hint = match session.combat_xp_hint() {
        0 => String::new(),
        xp => {
            let each = xp / party;
            format!(
                " (по бестиарию за противников всего {xp} опыта — по {each} на каждого из \
{party}: {{\"cmd\":\"xp_note\",\"text\":\"за что\",\"xp\":{each}}})"
            )
        }
    };
    format!(
        "бой окончен — оставь пометку опыта xp_note за противников: опыт по их опасности (ПО) по \
таблице из кодекса{hint}; бегство и переговоры тоже засчитываются по замыслу сцены. За проверки \
навыков опыт не даётся"
    )
}

/// Сколько значений каждого куба движок кладёт в пул хода.
pub const POOL_PER_DIE: usize = 8;

/// Блок [СЦЕНА]: день, время, место и хиты отряда сейчас — всё, что меняется внутри сцены и
/// потому не входит в кэшируемый снимок.
fn scene_now_lines(session: &Session) -> Vec<String> {
    let scene = session.scene();
    // Город сцены — прямо (0.12.0, тест на Sonnet: допрос в Вейденбурге, а пленник «Нойштадт
    // велик»; Коронная Палата — в Нойштадте, хотя шли в Вейденбург).
    let city = session.scene_city();
    // Город уже назван в месте: основа последнего слова названия («Вейденбург» → «вейденбу»).
    let mentioned = |place: &str, city: &str| {
        let low = place.to_lowercase().replace('ё', "е");
        let last = city.to_lowercase().replace('ё', "е");
        let last = last.split_whitespace().last().unwrap_or("").to_string();
        let n = last.chars().count();
        let stem: String = last.chars().take(if n > 5 { n - 2 } else { n }).collect();
        !stem.is_empty() && low.contains(&stem)
    };
    let own = session.place_city(&scene.location);
    let city_note = match (&city, &own) {
        (Some(c), _) if mentioned(&scene.location, c) => String::new(),
        (Some(c), Some(_)) => format!(", {c}"),
        (Some(c), None) => {
            format!(" (прошлая сцена была в городе {c}; если герой не уезжал — он там же)")
        }
        _ => String::new(),
    };
    let mut out = vec![format!(
        "День {}, {}; место — {}{city_note}",
        scene.day,
        scene.time_shown(),
        scene.location
    )];
    let party: Vec<String> = session
        .party()
        .iter()
        .map(|c| {
            let hp = &c.hit_points;
            let temp = if hp.temporary > 0 {
                format!(" +{} врем.", hp.temporary)
            } else {
                String::new()
            };
            // Не с героем — прямо: «, не здесь — …» (0.12.0, тест на Sonnet: Корвус остался у
            // звонницы обители, а в допросе дома «стоит у лестницы с доской»).
            let away = if session.same_place(&c.location, &scene.location) {
                String::new()
            } else {
                let other = session
                    .place_city(&c.location)
                    .filter(|o| Some(o) != city.as_ref() && !mentioned(&c.location, o))
                    .map(|o| format!(", {o}"))
                    .unwrap_or_default();
                format!(", не здесь — {}{other} (в сцене его нет)", c.location)
            };
            format!("{} [{}] хиты {}/{}{temp}{away}", c.name, c.id, hp.current, hp.max)
        })
        .collect();
    out.push(format!("отряд: {}", party.join("; ")));
    // Бюджет боя — всегда, не только когда бой начат (0.11.3: заказанный бой Haiku собрал на
    // глаз — «средний» вышел низким, опыт умножал ×2 по правилам 2014 года).
    if !session.in_combat() {
        if let Some(b) = session.encounter_budget() {
            out.push(format!(
                "бюджет боя по таблице 2024 года: {}; опыт противников — простая сумма по бестиарию, множителей за их число нет",
                b.line()
            ));
        }
    }
    // Погибшие — сколько прошло и действует ли «Возрождение» (0.11.3).
    out.extend(session.revival_lines());
    // Лежащие на 0 хитов вне боя (0.12.0).
    out.extend(session.downed_lines());
    out.extend(session.hit_dice_offer_lines());
    let tasks = session.task_lines();
    if !tasks.is_empty() {
        out.push(format!("поручения спутников: {}", tasks.join("; ")));
    }
    if let Some(opening) = session.opening_hint() {
        out.push(opening);
    }
    out
}

/// Последняя реплика игрока: сцена сейчас, изменения, напоминания, карточки по заявке, пул
/// кубов, подсказка, заявка.
fn turn_message(
    session: &Session,
    prepared: &[String],
    memo: &MasterMemo,
    player_text: &str,
    kb_extra: &str,
    two_step: bool,
    narration: &str,
) -> String {
    // Служебная часть — не от игрока: локальная модель отвечала на неё вне игры («Благодарю за
    // детальный технический блок», 25.11.2026).
    let mut out = String::from("[ДАННЫЕ ДВИЖКА — для тебя, не от игрока; не отвечай на них]\n\n");
    let block = |out: &mut String, title: &str, lines: &[String]| {
        if lines.is_empty() {
            return;
        }
        out.push_str(&format!("[{title}]\n"));
        for l in lines {
            out.push_str(&format!("- {l}\n"));
        }
        out.push('\n');
    };
    block(&mut out, "СЦЕНА", &scene_now_lines(session));
    let changed = changes(session, memo);
    if changed.is_empty() {
        out.push_str("[ИЗМЕНЕНИЯ С НАЧАЛА СЦЕНЫ]\n- нет\n\n");
    } else {
        block(&mut out, "ИЗМЕНЕНИЯ С НАЧАЛА СЦЕНЫ", &changed);
    }
    block(&mut out, "ЖУРНАЛ ДВИЖКА", session.engine_log());
    // Пленники отряда — каждый ход (0.11.2, Haiku путал, кто где лежит и куда их увели).
    let prisoners: Vec<String> = session
        .prisoners()
        .iter()
        .rev()
        .take(8)
        .map(|c| {
            let place = c
                .facts
                .iter()
                .find(|f| f.label == "Где")
                .map_or(String::new(), |f| format!("; где: {}", f.value));
            format!("{} [{}]: {}{place}", c.title, c.id, c.summary)
        })
        .collect();
    block(&mut out, "ПЛЕННИКИ", &prisoners);
    let due: Vec<String> = session
        .due_notes()
        .iter()
        .map(|n| format!("{} [запись {}]: {}", n.title, n.id, n.text))
        .collect();
    block(&mut out, "СРАБОТАВШИЕ ТАЙМЕРЫ", &due);
    let proposals: Vec<String> = session
        .sheet_proposals()
        .iter()
        .map(|p| format!("{} — {} ({})", p.character_name, p.summary, p.reason))
        .collect();
    block(&mut out, "ПРЕДЛОЖЕНИЯ ЛИСТА ЖДУТ ИГРОКА", &proposals);
    let mut reminders = Vec::new();
    for day in session.chronicle_missing() {
        reminders
            .push(format!("нет пересказа Дня {day} — запиши его в этом ходу командой chronicle"));
    }
    if session.turns_since_chronicle() >= CHRONICLE_REMINDER_TURNS {
        reminders.push(format!(
            "обнови пересказ текущего Дня {} командой chronicle",
            session.scene().day
        ));
    }
    // Двухшаговый ход: подготовку пишет второй шаг — в первом только сцена (вступление
    // локальной модели сводилось к двум фразам, 25.11.2026).
    let prep = if two_step { Vec::new() } else { session.start_prep_missing() };
    if !prep.is_empty() {
        reminders.push(format!(
            "подготовка новой игры не завершена — запиши в этом ходу командами: {}",
            prep.join("; ")
        ));
    }
    if session.battle_unrewarded() {
        reminders.push(battle_xp_reminder(session));
    }
    let ooc = out_of_game(player_text);
    if !session.in_combat() && !ooc {
        let rolls_say_fight = session.last_turn_rolls().iter().any(|r| {
            let r = r.to_lowercase();
            r.contains("атака:") || r.contains("урон:")
        });
        if attack_signs(player_text)
            || rolls_say_fight
            || session.scene().mood == dnd_engine::Mood::Battle
        {
            let budget = session.encounter_budget().map_or(String::new(), |b| {
                format!("; сила противников — по бюджету боя 2024 года: {}", b.line())
            });
            reminders.push(format!(
                "заявка похожа на нападение — если начинается бой, начни его командой \
{{\"cmd\":\"combat\",\"start\":true,\"foes\":[{{\"name\":\"…\",\"role\":\"простолюдин\",\"surprised\":true}}]}}: \
реши, кто застигнут врасплох, попроси у игрока инициативу героя и брось инициативу остальным{budget}"
            ));
        }
    }
    if session.combat_quiet_reminder() {
        reminders.push(
            "бой затих — если он кончился, закрой его {\"cmd\":\"combat\",\"end\":true,\"outcome\":\"…\"}; \
если бой идёт — продолжай по очереди"
                .to_string(),
        );
    }
    if let Some(reminder) = crate::timeline::summary_time_reminder(session) {
        reminders.push(reminder);
    }
    if session.turns_since_time() >= TIME_REMINDER_TURNS {
        reminders.push(format!(
            "время сцены не менялось {} ходов — если события заняли время (дорога, бой, обыск, разговоры), \
сдвинь его командой {{\"cmd\":\"scene\",\"advance\":\"30 мин\"}}; наступила ночь или новое утро — обнови и день",
            session.turns_since_time()
        ));
    }
    if session.turns_without_notes() >= dnd_engine::NOTE_REMINDER_TURNS {
        reminders.push(format!(
            "уже {} ходов без записей в базу знаний — запиши важное: события, тайны, планы NPC, таймеры",
            session.turns_without_notes()
        ));
    }
    for task in session.stale_tasks() {
        let name = session
            .character(&task.character)
            .map_or_else(|_| task.character.clone(), |c| c.name.clone());
        reminders.push(format!(
            "{name} выполняет поручение «{}» ({}) — время ушло: реши, чем оно кончилось (вернулся — \
move к герою; весть или задержка — расскажи; выполнено — move с \"done\":true)",
            task.text,
            task.since()
        ));
    }
    let met = session.met_unknown();
    if !met.is_empty() {
        reminders.push(met_reminder(&met));
    }
    for name in session.unmoved() {
        reminders.push(format!(
            "в рассказе прошлого хода {name} ушёл или остался в другом месте, а move не было — \
движок держит его с героем; если он не здесь, пришли {{\"cmd\":\"move\",\"character\":\"…\",\"location\":\"…\"}}"
        ));
    }
    block(&mut out, "НАПОМИНАНИЯ", &reminders);
    let found: Vec<String> = session
        .notes_matching(player_text, NoteLayer::Master)
        .into_iter()
        .filter(|n| n.id <= memo.last_note_id)
        .take(TURN_JOURNAL_FOUND)
        .map(|n| format!("«{}» [запись {}, День {}]: {}", n.title, n.id, n.day, n.text))
        .collect();
    block(&mut out, "ЖУРНАЛ МАСТЕРА ПО ЗАЯВКЕ", &found);
    // Старые записи игроку в снимок не входят — подходящие к заявке приходят сюда.
    let old_player: Vec<String> = session
        .notes_matching(player_text, NoteLayer::Player)
        .into_iter()
        .filter(|n| n.kind != NoteKind::Day)
        .take(TURN_JOURNAL_FOUND)
        .map(|n| format!("«{}» [запись {}, День {}]: {}", n.title, n.id, n.day, n.text))
        .collect();
    block(&mut out, "ЗАПИСИ ИГРОКУ ПО ЗАЯВКЕ", &old_player);
    block(&mut out, "КАРТОЧКИ ИГРЫ ПО ЗАЯВКЕ", &cards_matching(session, player_text));
    if !kb_extra.trim().is_empty() {
        out.push_str("[КАРТОЧКИ ПО ЗАЯВКЕ]\n");
        out.push_str(kb_extra.trim());
        out.push_str("\n\n");
    }
    if two_step {
        out.push_str(
            "[ДВУХШАГОВЫЙ ХОД]\nВ рассказе пиши только команды roll и query. Изменения состояния и записи \
движок соберёт по твоему рассказу отдельным шагом — поэтому называй в рассказе всё явно: урон и лечение \
числами, потраченное и полученное, кто куда ушёл, что герой узнал. Если ход ничего не изменил (чистый \
разговор, осмотр без находок), закончи ответ отдельной строкой «БЕЗ ИЗМЕНЕНИЙ» — игрок её не увидит, а \
движок пропустит второй шаг. Если изменилось хоть что-то, строку не пиши.\n\n",
        );
    }
    let pool = session.dice_pool().lines();
    if !pool.is_empty() {
        out.push_str("[ПУЛ КУБОВ]\n");
        for line in pool {
            out.push_str(&format!("{line}\n"));
        }
        out.push_str(
            "Выражения [[1d20+4 | атака: Вор → Оттокар]], [[1d8+2 > id | урон: Вор]], [[1d20+3 ? | Внимательность: Вор]] — \
движок берёт кубы отсюда по порядку и подставляет итог; после «|» — чей бросок и зачем.\n\n",
        );
    }
    if ooc {
        out.push_str(
            "[ВНЕ ИГРЫ]\nИгрок говорит с тобой вне игры (правила, механика, уточнения). Ответь целиком в \
двойных скобках ((…)), как мастер за столом: без хода мира, бросков, команд и строки «СЕЙЧАС».\n\n",
        );
    }
    let fight = session.combat_lines();
    if !fight.is_empty() {
        out.push_str("[БОЙ]\n");
        for line in &fight {
            out.push_str(line);
            out.push('\n');
        }
        out.push_str(
            "Хиты и КД противников знаешь только ты; игроку называй их состояние словами (цел, ранен, тяжело \
ранен, при смерти). Павшего на 0 хитов движок отмечает сам; мёртв, сбежал, сдался — combat set. Бой \
кончился — combat end с исходом.\n\n",
        );
    }
    if !prepared.is_empty() {
        out.push_str("[ГОТОВЫЕ АТАКИ — движок уже бросил атаки бойцов на этот ход]\n");
        for line in prepared {
            out.push_str(line);
            out.push('\n');
        }
        out.push_str(
            "Боец, чья очередь прошла, атакует только отсюда: в рассказе — метка [[Тролль 1: а1 → Гюнтер]] \
(номер атаки и цель); у атаки с вариантами — название варианта после номера: \
[[Жрец: а1 Лучистое пламя → Никис]], издалека — дальний вариант (без названия — первый, обычно ближний); сначала метка, за ней — описание этого удара; итог, исход и урон движок подставит сам. Исход описывай ровно таким, как в строке: \
«мимо» — промах, «крит» — крит; у каждой строки исхода — своя фраза действия, не голое «Попадание.» или \
«Мимо.». Состояния (лежит, ослеплён, «Благословение») движок учёл сам; укрытие и прочее, чего он не знает, — \
после «|»: [[Бандит 1: а1 → Никис | укрытие +2]]. Не атакует (бежит, колдует, ждёт) — [[Гидра: ждёт]]; заклинания и \
проверки — пулом. Отдельных бросков атаки и урона этим бойцам не пиши.\n\n",
        );
    }
    let order = session.initiative_order();
    if !order.is_empty() {
        let line: Vec<String> = order.iter().map(|(n, v)| format!("{n} — {v}")).collect();
        out.push_str(&format!(
            "[ИНИЦИАТИВА БОЯ]\n{}\nХоды — строго по этой очереди; инициативу не перебрасывай.\n\n",
            line.join(", ")
        ));
    }
    let last = session.last_turn_rolls();
    if !last.is_empty() {
        out.push_str("[БРОСКИ ПРОШЛОГО ХОДА]\n");
        for l in last {
            out.push_str(&format!("- {l}\n"));
        }
        out.push_str(
            "Если игрок оспаривает прошлый ход — сверься с этим списком: брось то, чего не было, верное не отменяй.\n\n",
        );
    }
    let hints = turn_hint(player_text);
    if !hints.is_empty() {
        out.push_str("[ПОДСКАЗКА ДВИЖКА]\n");
        for h in hints {
            out.push_str(&format!("- {h}\n"));
        }
        out.push('\n');
    }
    // Живая сводка — у самого конца запроса: модель держит в голове последнее лучше всего.
    // Первую строку — день, часы, время суток и место — пишет движок: время знает только он.
    out.push_str(&format!("[СЕЙЧАС]\n{}\n", crate::timeline::scene_clock_line(session)));
    if !session.scene().now.trim().is_empty() {
        out.push_str(&format!("{}\n", session.scene().now.trim()));
    }
    out.push('\n');
    if let Some(rule) = narration_rule(narration) {
        out.push_str(&format!("[ДЛИНА РАССКАЗА]\n{rule}\n\n"));
    }
    out.push_str("[ЗАЯВКА ИГРОКА]\n");
    out.push_str(player_text);
    out.push_str(
        "\n\n(Отвечай на заявку игрока; «((…))» — только если игрок сам спросил вне игры.)",
    );
    out
}

/// Длина рассказа из настроек игрока: "short", "long"; иначе — обычная (без указаний).
/// Ответ модели стоит в несколько раз дороже запроса, поэтому краткий рассказ — самая
/// заметная экономия.
fn narration_rule(narration: &str) -> Option<&'static str> {
    match narration {
        "short" => Some(
            "Кратко: 1–2 коротких абзаца, не больше 600–800 знаков. Только то, что произошло, и \
ответы NPC по делу; без описаний обстановки, которые игрок уже знает, и без пересказа его заявки. \
Записи в базу знаний — по 1–2 предложения. Броски, команды и блок «СЕЙЧАС» — как обычно.",
        ),
        "long" => Some(
            "Подробно: живое описание обстановки, звуков и деталей, реплики NPC целиком — до 5–6 абзацев.",
        ),
        _ => None,
    }
}

/// Созданные по ходу игры карточки, подходящие к заявке, с описанием.
fn cards_matching(session: &Session, query: &str) -> Vec<String> {
    let stems = query_stems(query);
    if stems.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(usize, &CustomCard)> = session
        .custom_cards()
        .iter()
        .map(|c| {
            let title = matches(&stems, &format!("{} {}", c.title, c.subtitle)) * 3;
            (title + matches(&stems, &format!("{} {}", c.summary, c.text)), c)
        })
        .filter(|(score, _)| *score >= 3)
        .collect();
    scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    scored
        .into_iter()
        .take(TURN_CARDS_FOUND)
        .map(|(_, c)| {
            let facts: Vec<String> =
                c.facts.iter().map(|f| format!("{}: {}", f.label, f.value)).collect();
            let text: String = c.text.chars().take(1200).collect();
            format!("{}. {} {}", card_line(c), facts.join("; "), text).trim().to_string()
        })
        .collect()
}

/// Запрос мастеру на ход: системный текст сцены и последняя реплика игрока.
pub fn master_request(
    session: &mut Session,
    player_text: &str,
    kb_extra: &str,
    two_step: bool,
    short_sheet: bool,
) -> MasterRequest {
    master_request_narrated(session, player_text, kb_extra, two_step, short_sheet, "")
}

/// То же с длиной рассказа из настроек игрока ("short", "normal", "long").
pub fn master_request_narrated(
    session: &mut Session,
    player_text: &str,
    kb_extra: &str,
    two_step: bool,
    short_sheet: bool,
    narration: &str,
) -> MasterRequest {
    // Отмена хода откатывает и броски этого хода — игрока и мастера (0.11.1).
    session.mark_turn_start();
    let memo = scene_system(session, short_sheet);
    session.set_turn_out_of_game(out_of_game(player_text));
    session.deal_dice_pool(POOL_PER_DIE);
    // Бросок игрока — итог по листу героя: мастер видит только итог (решения 25–26.11.2026).
    let (ask, player_text) = crate::ask::prepare(session, player_text);
    session.set_turn_ask(ask);
    // Бросок героя в бою движок вносит сам (0.11.1): инициатива — в очередь, урон — по цели.
    let mut player_text = match session.apply_hero_roll() {
        Some(note) => format!("{player_text}\n[ДВИЖОК: {note}]"),
        None => player_text,
    };
    // Спасброски от смерти спутников на 0 хитов — бросает движок в начале хода (0.11.3).
    let saves = session.companion_death_saves();
    for line in &saves {
        player_text.push_str(&format!("\n[ДВИЖОК: {line}]"));
    }
    // Герой погиб — кампания окончена: эпилог (решение владельца 09.12.2026).
    if hero_dead(session) {
        player_text.push_str(
            "\n[ДВИЖОК: герой игрока мёртв — кампания окончена. Напиши эпилог: что стало с его \
спутниками, делами и миром после его гибели, 3–5 абзацев; без бросков, вопросов игроку и команд \
движка]",
        );
    }
    // Объявленный бросок живёт только до следующей заявки игрока (0.10.8): использован он или
    // нет — снимается; новый объявит мастер командой expect_roll в этом ходу.
    session.set_expected_roll(None);
    // Готовые атаки бойцов на ход (пак 0.12.0, H2): исходы до рассказа.
    let prepared = session.prepare_attacks();
    let turn = turn_message(session, &prepared, &memo, &player_text, kb_extra, two_step, narration);
    let fixed = format!("{}{}", codex(session), party_sheets(session, short_sheet));
    let mut parts = vec![fixed, memo.system];
    // Правила хода боя — третьим блоком, только пока бой идёт (решение владельца 11.12.2026):
    // снимок сцены не пересобирается, когда бой начинается и кончается.
    if session.combat().is_some() {
        parts.push(combat_rules(session));
    }
    let mut request = MasterRequest::new(parts, turn);
    let shown: Vec<String> = session.hero_roll_shown().into_iter().chain(saves).collect();
    request.hero_roll = (!shown.is_empty()).then(|| shown.join("\n\n"));
    request
}

/// Герой игрока мёртв (0.11.3).
pub fn hero_dead(session: &Session) -> bool {
    // Меньше минуты после гибели — ещё не конец: «Возрождение» вернёт (решение владельца
    // 11.12.2026); мастер видит срок в строке отряда.
    session.party().iter().any(|c| {
        c.kind == dnd_engine::CharacterKind::Player && c.is_dead() && !session.revival_open(&c.id)
    })
}

/// Ответ движка на запрос мастера `query`.
pub fn answer_query(session: &Session, cmd: &Value) -> Result<String, String> {
    let what = cmd.get("what").and_then(Value::as_str).unwrap_or("").trim();
    let text_of = |key: &str| cmd.get(key).and_then(Value::as_str).map(str::trim).unwrap_or("");
    match what {
        "sheet" | "spells" => {
            let id = crate::directives::find_character(session, text_of("id"))?;
            let c = session.character(&id).map_err(|e| e.to_string())?;
            let value = if what == "sheet" {
                json!({ "кто": c.name, "лист": sheet_context(c, false), "хиты": format!("{}/{}", c.hit_points.current, c.hit_points.max), "кд": c.armor_class })
            } else {
                let book =
                    c.spellbook().ok_or_else(|| format!("у {} нет книги заклинаний", c.name))?;
                json!({ "кто": c.name, "магия": magic_context(&book) })
            };
            Ok(serde_json::to_string(&value).unwrap_or_default())
        }
        "card" => {
            let id = text_of("id");
            if let Some(card) = session.custom_cards().iter().find(|c| c.id == id) {
                return Ok(serde_json::to_string(card).unwrap_or_default());
            }
            let card = session
                .kb_cards()
                .iter()
                .find(|c| c.id == id || c.title.eq_ignore_ascii_case(id))
                .ok_or_else(|| format!("карточки «{id}» нет — id бери из «карточки_базы»"))?;
            let notes: Vec<String> = session
                .notes()
                .iter()
                .filter(|n| n.card.as_deref() == Some(card.id.as_str()))
                .map(|n| format!("«{}» [запись {}]: {}", n.title, n.id, n.text))
                .collect();
            let text = if card.text.is_empty() { card.summary.clone() } else { card.text.clone() };
            Ok(format!(
                "{} [{}]\n{text}\nЗаписи по карточке: {}",
                card.title,
                card.id,
                if notes.is_empty() { "нет".to_string() } else { notes.join("; ") }
            ))
        }
        "notes" => {
            let query = text_of("text");
            let found: Vec<String> = session
                .notes_matching(query, NoteLayer::Master)
                .into_iter()
                .chain(session.notes_matching(query, NoteLayer::Player))
                .take(8)
                .map(|n| format!("«{}» [запись {}, День {}]: {}", n.title, n.id, n.day, n.text))
                .collect();
            Ok(if found.is_empty() {
                format!("по «{query}» записей нет")
            } else {
                found.join("\n")
            })
        }
        "chronicle" => {
            let day =
                cmd.get("day").and_then(Value::as_u64).ok_or("для chronicle нужен \"day\"")?;
            Ok(session.chronicle().into_iter().find(|n| u64::from(n.day) == day).map_or_else(
                || format!("пересказа Дня {day} нет"),
                |n| format!("День {day}: {}", n.text),
            ))
        }
        "chat" => Ok(crate::recall::search_chat(session, text_of("text"))),
        "rules" => crate::codex::rules_topic(text_of("topic")),
        // Точные часы (решение 23.11.2026): мастер видит часть суток, а часы называет, только
        // когда герой может их узнать.
        "time" => {
            let scene = session.scene();
            Ok(match scene.time.as_deref().and_then(dnd_engine::clock::minutes) {
                Some(m) => format!(
                    "Точное время: День {}, {} ({}). Называй его, только если герой может его \
узнать: часы, колокол, солнце, звёзды.",
                    scene.day,
                    dnd_engine::clock::hhmm(m),
                    scene.time_shown()
                ),
                None => format!("Время сцены не указано: День {}.", scene.day),
            })
        }
        other => Err(format!(
            "неизвестный запрос «{other}»: sheet, spells, card, notes, chronicle, chat, rules, time"
        )),
    }
}

/// Второй шаг двухшагового хода: по рассказу мастера — только команды движка.
/// Ответ модели — JSON `{"commands":[…]}` ([`update_commands`] превращает его в блок команд).
pub fn update_request(
    session: &Session,
    player_text: &str,
    narration: &str,
    written: &str,
) -> MasterRequest {
    let party: Vec<String> = session
        .party()
        .iter()
        .map(|c| {
            let res: Vec<String> = c
                .resources()
                .iter()
                .map(|r| format!("{} [{}] {}/{}", r.name(), r.id(), r.current(), r.max()))
                .collect();
            format!(
                "{} [{}]: хиты {}/{}, где — {}{}",
                c.name,
                c.id,
                c.hit_points.current,
                c.hit_points.max,
                c.location,
                if res.is_empty() {
                    String::new()
                } else {
                    format!("; ресурсы: {}", res.join(", "))
                }
            )
        })
        .collect();
    let places: Vec<String> = session
        .treasury_view()
        .locations
        .iter()
        .map(|l| {
            let lines: Vec<String> = l
                .lines
                .iter()
                .map(|h| format!("{} [{}] ×{}", h.name, h.asset_id, h.quantity))
                .collect();
            format!("{} [{}]: {}", l.name, l.id, lines.join(", "))
        })
        .collect();
    let custom: Vec<String> = session.custom_cards().iter().map(card_line).collect();
    // Не всё оглавление: только карточки, подходящие по словам к заявке, рассказу и
    // командам мастера, — остальные второму шагу не нужны.
    let index = relevant_index(session, &format!("{player_text}\n{narration}\n{written}"));
    let goals = serde_json::to_string(
        &session.active_goals().into_iter().map(goal_json).collect::<Vec<_>>(),
    )
    .unwrap_or_default();
    let recent: Vec<String> = session
        .notes()
        .iter()
        .rev()
        .filter(|n| n.kind != NoteKind::Day)
        .take(12)
        .map(|n| format!("[запись {}] День {} «{}»", n.id, n.day, n.title))
        .collect();
    let scene = session.scene();
    let mut reminders = Vec::new();
    for day in session.chronicle_missing() {
        reminders.push(format!("нет пересказа Дня {day} — добавь chronicle"));
    }
    if session.turns_since_chronicle() + 1 >= CHRONICLE_REMINDER_TURNS {
        reminders.push(format!("обнови пересказ текущего Дня {} (chronicle)", scene.day));
    }
    let prep = session.start_prep_missing();
    if !prep.is_empty() {
        reminders.push(format!("подготовка новой игры: {}", prep.join("; ")));
    }
    let met = session.named_unknown(narration);
    if !met.is_empty() {
        reminders.push(met_reminder(&met));
    }
    // Бой окончен, а пометки опыта нет — и во втором шаге (0.11.2: Haiku закрыл бой
    // переговорами и опыт не отметил ни в этом, ни в следующем ходу).
    if session.battle_unrewarded() {
        reminders.push(battle_xp_reminder(session));
    }
    let system = format!(
        r#"Ты — модуль учёта игрового движка D&D. Мастер уже рассказал ход игроку. Твоя задача — перевести рассказ в команды движка, чтобы состояние игры совпало с рассказом. Сам ничего не придумывай.

Ответ — только JSON: {{"commands":[ ... ]}}. Если менять нечего — {{"commands":[]}}.

Команды:
- hp: {{"cmd":"hp","character":"id","damage":N}} / "heal":N / "temp":N — числа только из рассказа.
- resource: {{"cmd":"resource","character":"id","resource":"id ресурса","delta":-1}}
- condition: {{"cmd":"condition","character":"id","add":"Отравлен"}} / "remove"
- cast: {{"cmd":"cast","character":"id","spell":"id заклинания","slot":N}}; ячейка без заклинания: {{"cmd":"slot","character":"id","level":1,"spend":true}}
- item: {{"cmd":"item","character":"id","add":"Название","quantity":1}} / "remove" / "move","to"
- treasury: {{"cmd":"treasury","asset":"gp","location":"id места","quantity":-80,"reason":"..."}}; transfer: {{"cmd":"transfer","asset":"gp","quantity":N,"from":"id","to":"id","reason":"..."}}
- scene: {{"cmd":"scene","time":"вечер","location":"..."}} ("day" — только вперёд, если рассказ прямо говорит о новом дне); move: {{"cmd":"move","character":"id","location":"...","task":"поручение спутника, если он ушёл с заданием"}} (задание выполнено — "done":true)
- rest: {{"cmd":"rest","kind":"short"|"long"}} — только если в рассказе отряд отдыхает по заявке игрока; long — сон 8 часов (ночью или днём после бессонной ночи), не раньше чем через 16 ч после прошлого; час передышки — short.
- note: {{"cmd":"note","layer":"player","title":"...","text":"...","card":"id"}} — что герой узнал или решил; "layer":"master" — только скрытая от героя правда: "kind" secret (тайна), plan (план NPC), timer (событие на день, с "due_day").
- chronicle: {{"cmd":"chronicle","day":N,"text":"5–10 предложений о дне"}}
- card: {{"cmd":"card","card":"id","status":"done"}}; new_card: {{"cmd":"new_card","layer":"player","section":"known","title":"Имя NPC","summary":"кто он и что о нём знает герой"}}; правка: {{"cmd":"edit_card","card":"id","summary":"..."}}
- Разделы слоя игрока (видно игроку — только то, что знает герой): goals — Цели; personas — Личины (ТОЛЬКО обличья самого героя); secrets — Пароли и маршруты (пароль, условный знак, тайный ход); known — Известные NPC (каждый NPC, с которым герой встретился или о ком узнал); chronicle — Хроника; notes — Заметки (выводы, улики, зацепки). Слой master (schedule, threats, prisoners, secrets, journal) и world (npc, locations, factions, lore) — полная правда, в том числе неизвестная герою.
- задание, поручение или цель, которую герой принял: {{"cmd":"new_card","layer":"player","section":"goals","title":"...","summary":"что сделать","giver":"кто поручил","reward":"...","due_day":N,"steps":["...","..."]}} — отдельная карточка цели, не просто note.
- бой: начался — {{"cmd":"combat","start":true,"foes":[{{"name":"Нелла","role":"простолюдин","surprised":true}}]}} (role — роль безымянного NPC из бестиария; NPC, который дерётся на стороне героя, но не в отряде, — в том же списке с "side":"ally"); выбыл участник — {{"cmd":"combat","set":{{"name":"…","status":"down|dead|fled|surrendered"}}}}; бой кончился — {{"cmd":"combat","end":true,"outcome":"…"}}. Только если рассказ прямо начал или закончил бой.
- новый член отряда — только если рассказ прямо принял NPC в отряд по слову игрока: {{"cmd":"recruit","name":"Йост","class":"fighter","species":"human","level":2,"note":"кто и почему пошёл"}} (лист соберёт игрок).
- опыт: за бой, найденное, испытание, важное решение (не за проверки навыков) — {{"cmd":"xp_note","text":"за что","xp":N}} (N — оценка на каждого по таблице опыта правил). Начисление — только когда рассказ закрыл день, отряд отдыхает или игрок попросил: {{"cmd":"xp","each":N,"reason":"..."}}.
- ход активной цели (см. «Активные цели героя»): {{"cmd":"goal","card":"id цели","step_done":1,"log":"что продвинулось"}}; "add_step":"..."; итог — "status":"done" или "failed". Если рассказ продвинул или закрыл цель — команда goal обязательна.

Правила:
- Только то, что в рассказе произошло. Броски уже сделаны — не добавляй roll.
- Новый NPC в рассказе — карточка player/known (если её нет в «Карточках, созданных по ходу игры»); узнал о нём новое — edit_card этой карточки. Услышал пароль или тайный путь — player/secrets; важная улика или вывод — player/notes.
- Запись игроку (note player) — одна на важный поворот сцены, не на каждую реплику. Запись мастеру — только тайна, план или таймер, не пересказ записи игрока.
- Не дублируй команды, которые уже выполнены (см. журнал движка).

Сейчас: День {}, {}, {}.
Отряд:
{}
Казна:
{}
Карточки, созданные по ходу игры: {}
Карточки базы, подходящие к ходу (id для "card" бери только отсюда или из «Карточек, созданных по ходу игры»): {}
Активные цели героя: {}
Последние записи (не повторяй их): {}
Журнал движка: {}
{}"#,
        scene.day,
        scene.time_shown(),
        scene.location,
        party.join("\n"),
        places.join("\n"),
        if custom.is_empty() { "нет".to_string() } else { custom.join("; ") },
        if index.is_empty() { "нет".to_string() } else { index.join("; ") },
        goals,
        if recent.is_empty() { "нет".to_string() } else { recent.join("; ") },
        session.engine_log().join(" | "),
        if reminders.is_empty() {
            String::new()
        } else {
            format!("Напоминания: {}", reminders.join("; "))
        },
    );
    let mut turn = format!("ЗАЯВКА ИГРОКА:\n{player_text}\n\nРАССКАЗ МАСТЕРА:\n{narration}\n");
    if !written.trim().is_empty() {
        turn.push_str(&format!(
            "\nКоманды, которые мастер написал сам (проверь по рассказу и включи верные):\n{written}\n"
        ));
        if written.contains("expect_roll") {
            turn.push_str("expect_roll (объявленный бросок игрока) включи без изменений.\n");
        }
    }
    turn.push_str("\nОтветь JSON {\"commands\":[...]}.");
    MasterRequest::new(vec![system], turn)
}

/// Напоминание о встреченных NPC без карточки игрока.
fn met_reminder(met: &[String]) -> String {
    format!(
        "герой встретил: {} — у него нет их карточек в «Известных NPC»: заведи new_card \
layer player, section known с тем, что герой о них знает (правда о них — в «Мире» и у мастера, \
игроку её не пиши)",
        met.join(", ")
    )
}

/// Сколько карточек оглавления получает второй шаг.
const UPDATE_CARDS: usize = 12;

/// Карточки базы, подходящие к тексту хода: упомянутые по id или подходящие по словам
/// названия; строкой «название [id] — статус».
fn relevant_index(session: &Session, text: &str) -> Vec<String> {
    let stems = query_stems(text);
    let mut scored: Vec<(usize, String)> = session
        .kb_cards()
        .iter()
        .filter_map(|c| {
            let by_id = text.contains(c.id.as_str());
            let score = if by_id { 100 } else { matches(&stems, &c.title) };
            (score > 0).then(|| {
                let status = session
                    .kb_overrides()
                    .iter()
                    .find(|o| o.card_id == c.id)
                    .map(|o| o.status.clone())
                    .or_else(|| c.status.clone())
                    .map(|st| format!(" — {}", crate::status_label(&st)))
                    .unwrap_or_default();
                (score, format!("«{}» [{}]{status}", c.title, c.id))
            })
        })
        .collect();
    scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    scored.into_iter().take(UPDATE_CARDS).map(|(_, line)| line).collect()
}

/// Ответ второго шага → текст с блоком команд для [`crate::apply_directives`].
/// Понимает JSON `{"commands":[…]}`, массив команд и обычный ответ с блоками ```engine.
pub fn update_commands(reply: &str) -> String {
    let trimmed = reply.trim();
    let body = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .unwrap_or(trimmed)
        .trim();
    // Начало ответа за модель Claude больше не подставляем: она может начать с пояснения или
    // блока ```json посреди текста — тогда JSON берётся от первой «{» до последней «}».
    let embedded = body
        .find('{')
        .zip(body.rfind('}'))
        .filter(|(start, end)| start < end)
        .map(|(start, end)| &body[start..=end]);
    let parse = |text: &str| match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(map)) => map.get("commands").and_then(Value::as_array).cloned(),
        Ok(Value::Array(items)) => Some(items),
        _ => None,
    };
    let list = parse(body).or_else(|| embedded.and_then(parse));
    match list {
        Some(items) => {
            let lines: Vec<String> = items
                .iter()
                .filter(|v| {
                    v.get("cmd")
                        .and_then(Value::as_str)
                        .is_some_and(|c| !matches!(c, "roll" | "query" | "roll_total"))
                })
                .map(|v| v.to_string())
                .collect();
            if lines.is_empty() {
                String::new()
            } else {
                format!("```engine\n{}\n```", lines.join("\n"))
            }
        }
        None => reply.to_string(),
    }
}

/// Строка казны в снимке: у ценностей (векселя, самоцветы, слитки) — цена за штуку, иначе мастер
/// не знает номинала («векселя ×1», лог 22.11).
fn holding_line(h: &dnd_engine::treasury::HoldingLine) -> String {
    let base = format!("{} [{}] ×{}", h.name, h.asset_id, h.quantity);
    if h.kind == dnd_engine::AssetKind::Coin || h.unit_value <= 0 {
        return base;
    }
    let price = if h.unit_value % 100 == 0 {
        format!("{} зм", h.unit_value / 100)
    } else {
        format!("{} мм", h.unit_value)
    };
    format!("{base}, по {price}")
}

/// Опыт отряда для снимка сцены: уровень, опыт и порог; пометки журнала опыта.
fn xp_context(session: &Session) -> Value {
    let xp = session.xp_status();
    json!({
        "отряд": xp.members.iter().map(|m| format!(
            "{} — {} ур., опыт {}{}{}",
            m.name,
            m.level,
            m.xp,
            m.xp_next.map(|t| format!(" из {t}")).unwrap_or_default(),
            if m.ready { " (порог пройден — повышение на длительном отдыхе)" } else { "" },
        )).collect::<Vec<_>>(),
        "пометки": xp.notes.iter().map(|n| format!("День {}: {} ({})", n.day, n.text, n.xp)).collect::<Vec<_>>(),
        "оценка_по_пометкам_каждому": xp.pending,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dnd_engine::Xoshiro256;

    fn session() -> Session {
        Session::demo(Xoshiro256::from_seed(7))
    }

    #[test]
    fn queries_chat_and_rules_and_tasks_in_scene() {
        let mut s = session();
        s.set_chat_archive(vec![dnd_engine::ChatLine {
            id: 186,
            author: "player".into(),
            text: "Гюнтер, отправляйся в ратушу за капитаном стражи".into(),
        }]);
        let chat =
            answer_query(&s, &json!({"cmd":"query","what":"chat","text":"Гюнтер ратуша"})).unwrap();
        assert!(chat.contains("[сообщение 186]"), "{chat}");
        let rules =
            answer_query(&s, &json!({"cmd":"query","what":"rules","topic":"recruit"})).unwrap();
        assert!(rules.contains("\"cmd\":\"recruit\""));
        s.move_character("npc.gunther", "ратуша").unwrap();
        s.set_task("npc.gunther", "найти капитана стражи").unwrap();
        let request = master_request(&mut s, "Что с Гюнтером?", "", false, false);
        assert!(request.turn.contains("поручения спутников: "), "{}", request.turn);
        assert!(request.turn.contains("найти капитана стражи"));
    }

    #[test]
    fn system_text_is_stable_within_a_scene() {
        let mut s = session();
        let first = master_request(&mut s, "Осматриваюсь", "", false, false);
        let id = s.party()[0].id.clone();
        crate::apply_directives(
            &mut s,
            &format!("```engine\n{{\"cmd\":\"hp\",\"character\":\"{id}\",\"damage\":3}}\n```"),
        );
        let second = master_request(&mut s, "Иду дальше", "", false, false);
        assert_eq!(first.system, second.system);
        assert!(second.turn.contains("ИЗМЕНЕНИЯ С НАЧАЛА СЦЕНЫ"));
        assert!(second.turn.contains("хиты"), "{}", second.turn);
        assert!(second.turn.contains("[ЗАЯВКА ИГРОКА]\nИду дальше"));
    }

    #[test]
    fn codex_block_survives_scene_change_and_time_stays_in_turn() {
        let mut s = session();
        let first = master_request(&mut s, "Осматриваюсь", "", false, false);
        assert_eq!(first.system_parts.len(), 2);
        assert!(first.system_parts[0].contains("КОМАНДЫ ДВИЖКА"));
        assert!(!first.turn.contains("[ШПАРГАЛКА]"));
        assert!(first.turn.contains("[СЦЕНА]\n- День "), "{}", first.turn);
        assert!(first.turn.contains("[ПУЛ КУБОВ]\nd20: "), "{}", first.turn);
        // Смена времени суток — не новая сцена: системный текст тот же, время — в ходе.
        crate::apply_directives(
            &mut s,
            "```engine\n{\"cmd\":\"scene\",\"time\":\"глубокая ночь\"}\n```",
        );
        let night = master_request(&mut s, "Жду", "", false, false);
        assert_eq!(first.system, night.system);
        assert!(night.turn.contains("глубокая ночь"));
        // Новый день — новый снимок, но блок кодекса не меняется.
        let day = s.scene().day + 1;
        crate::apply_directives(
            &mut s,
            &format!("```engine\n{{\"cmd\":\"scene\",\"day\":{day},\"time\":\"утро\"}}\n```"),
        );
        let next = master_request(&mut s, "Утро", "", false, false);
        assert_ne!(first.system_parts[1], next.system_parts[1]);
        assert_eq!(first.system_parts[0], next.system_parts[0]);
    }

    #[test]
    fn combat_rules_come_as_a_third_block_while_the_fight_lasts() {
        let mut s = session();
        let calm = master_request(&mut s, "Осматриваюсь", "", false, false);
        assert_eq!(calm.system_parts.len(), 2);
        assert!(!calm.system.contains("[ГОТОВЫЕ АТАКИ]"));
        crate::apply_directives(
            &mut s,
            "```engine\n{\"cmd\":\"combat\",\"start\":true,\"foes\":[{\"name\":\"Бандит\",\"role\":\"бандит\"}]}\n```",
        );
        let fight = master_request(&mut s, "Бью бандита", "", false, false);
        assert_eq!(fight.system_parts.len(), 3);
        assert!(fight.system_parts[2].contains("[ГОТОВЫЕ АТАКИ]"));
        // Кодекс и снимок сцены те же — кэш не пересобирается.
        assert_eq!(calm.system_parts[..2], fight.system_parts[..2]);
        crate::apply_directives(
            &mut s,
            "```engine\n{\"cmd\":\"combat\",\"end\":true,\"outcome\":\"бандит бежал\"}\n```",
        );
        let after = master_request(&mut s, "Перевожу дух", "", false, false);
        assert_eq!(after.system_parts.len(), 2);
    }

    #[test]
    fn party_sheets_are_cached_with_codex_and_scene_notes_shrink() {
        let mut s = session();
        let first = master_request_narrated(&mut s, "Осматриваюсь", "", false, false, "short");
        assert!(first.system_parts[0].contains("ЛИСТЫ ОТРЯДА"));
        assert!(first.system_parts[0].contains("спасброски"));
        assert!(!first.system_parts[1].contains("спасброски"));
        assert!(first.system_parts[1].contains("листы_сейчас"));
        assert!(first.turn.contains("[ДЛИНА РАССКАЗА]\nКратко"), "{}", first.turn);
        // Урон и записи меняют текущее, но не блок кодекса с листами.
        let mut cmds = String::from("{\"cmd\":\"hp\",\"character\":\"pc.nikis\",\"damage\":3}");
        for i in 1..=6 {
            cmds.push_str(&format!(
                "\n{{\"cmd\":\"note\",\"title\":\"Улика {i}\",\"text\":\"длинный текст улики номер {i}\"}}"
            ));
        }
        crate::apply_directives(&mut s, &format!("```engine\n{cmds}\n```"));
        let next = master_request_narrated(&mut s, "Дальше", "", false, false, "normal");
        assert_eq!(first.system_parts[0], next.system_parts[0]);
        assert!(!next.turn.contains("[ДЛИНА РАССКАЗА]"));
        // Последние записи сцены — полным текстом, ранние — заголовком.
        assert!(next.turn.contains("длинный текст улики номер 6"), "{}", next.turn);
        assert!(next.turn.contains("длинный текст улики номер 3"));
        assert!(!next.turn.contains("длинный текст улики номер 2"));
        assert!(next.turn.contains("«Улика 1» — текст: query notes"));
    }

    #[test]
    fn rooms_of_one_place_share_the_scene() {
        let mut s = session();
        let card = |id: &str, title: &str, parent: Option<&str>| dnd_engine::KbCard {
            id: id.into(),
            title: title.into(),
            layer: "world".into(),
            status: None,
            summary: String::new(),
            text: String::new(),
            parent: parent.map(Into::into),
        };
        s.set_kb_cards(vec![
            card("loc.inn", "Таверна «Бочка»", None),
            card("loc.inn.cellar", "Подвал таверны", Some("loc.inn")),
            card("loc.port", "Порт", None),
        ]);
        let all: Vec<String> = s.party().iter().map(|c| c.id.clone()).collect();
        let go = |s: &mut Session, place: &str| {
            let mut cmds = format!("{{\"cmd\":\"scene\",\"location\":\"{place}\"}}");
            for id in &all {
                cmds.push_str(&format!(
                    "\n{{\"cmd\":\"move\",\"character\":\"{id}\",\"location\":\"{place}\"}}"
                ));
            }
            crate::apply_directives(s, &format!("```engine\n{cmds}\n```"));
        };
        go(&mut s, "Таверна «Бочка»");
        let inn = master_request(&mut s, "x", "", false, false);
        go(&mut s, "Подвал таверны");
        let cellar = master_request(&mut s, "x", "", false, false);
        assert_eq!(inn.system, cellar.system);
        assert!(cellar.turn.contains("место — Подвал таверны, Таверна «Бочка»"), "{}", cellar.turn);
        go(&mut s, "Порт");
        assert_ne!(inn.system, master_request(&mut s, "x", "", false, false).system);
    }

    #[test]
    fn rest_starts_a_new_scene() {
        let mut s = session();
        master_request(&mut s, "x", "", false, false);
        let id = s.party()[0].id.clone();
        crate::apply_directives(
            &mut s,
            &format!("```engine\n{{\"cmd\":\"hp\",\"character\":\"{id}\",\"damage\":2}}\n```"),
        );
        assert!(!master_request(&mut s, "x", "", false, false).turn.contains("- нет\n"));
        // Отдых — новая сцена: снимок собирается заново, изменений с её начала нет.
        crate::apply_directives(&mut s, "```engine\n{\"cmd\":\"rest\",\"kind\":\"short\"}\n```");
        let after = master_request(&mut s, "x", "", false, false);
        assert!(after.turn.contains("[ИЗМЕНЕНИЯ С НАЧАЛА СЦЕНЫ]\n- нет"), "{}", after.turn);
    }

    #[test]
    fn chronicle_is_written_and_asked_for() {
        let mut s = session();
        let today = s.scene().day;
        let turn = crate::apply_directives(
            &mut s,
            &format!("Ночь прошла.\n```engine\n{{\"cmd\":\"chronicle\",\"day\":{today},\"text\":\"Отряд прибыл в город.\"}}\n```"),
        );
        assert!(turn.actions.iter().all(|a| a.ok), "{:?}", turn.actions);
        crate::apply_directives(
            &mut s,
            &format!("```engine\n{{\"cmd\":\"scene\",\"day\":{}}}\n```", today + 2),
        );
        let req = master_request(&mut s, "x", "", false, false);
        assert!(req.system.contains("Отряд прибыл в город."));
        assert!(req.turn.contains(&format!("нет пересказа Дня {}", today + 1)));
    }

    #[test]
    fn scene_line_names_the_city() {
        let mut s = session();
        let go = |s: &mut Session, place: &str| {
            crate::apply_directives(
                s,
                &format!("```engine\n{{\"cmd\":\"scene\",\"location\":\"{place}\"}}\n```"),
            );
        };
        go(&mut s, "Вейденбург, Канатный ряд");
        go(&mut s, "Старая обитель у Соляных ворот");
        let line = &scene_now_lines(&s)[0];
        assert!(
            line.ends_with(
                "(прошлая сцена была в городе Вейденбург; если герой не уезжал — он там же)"
            ),
            "{line}"
        );
    }

    #[test]
    fn query_answers_sheet_and_unknown_card() {
        let s = session();
        let id = s.party()[0].id.clone();
        let sheet = answer_query(&s, &json!({"cmd":"query","what":"sheet","id":id})).unwrap();
        assert!(sheet.contains("лист"));
        assert!(answer_query(&s, &json!({"cmd":"query","what":"card","id":"нет.такой"})).is_err());
        // Часы — только по запросу; в сцене мастер видит часть суток.
        let time = answer_query(&s, &json!({"cmd":"query","what":"time"})).unwrap();
        assert!(time.contains("08:00 (утро)"), "{time}");
        assert!(!scene_now_lines(&s)[0].contains("08:00"), "{:?}", scene_now_lines(&s));
    }

    #[test]
    fn new_cards_and_goal_progress_reach_the_master_within_the_scene() {
        let mut s = session();
        master_request(&mut s, "x", "", false, false);
        let turn = crate::apply_directives(
            &mut s,
            "```engine\n{\"cmd\":\"new_card\",\"layer\":\"player\",\"section\":\"goals\",\"title\":\"Найти курьера\",\"summary\":\"Пропал у доков\",\"giver\":\"Хольм\",\"steps\":[\"Расспросить докеров\"]}\n```",
        );
        assert!(turn.actions.iter().all(|a| a.ok), "{:?}", turn.actions);
        let id = s.custom_cards()[0].id.clone();
        let req = master_request(&mut s, "x", "", false, false);
        assert!(
            req.turn.contains(&format!("Новая карточка: «Найти курьера» [{id}]")),
            "{}",
            req.turn
        );
        let turn = crate::apply_directives(
            &mut s,
            &format!("```engine\n{{\"cmd\":\"goal\",\"card\":\"{id}\",\"step_done\":1,\"log\":\"Докеры видели его\"}}\n```"),
        );
        assert!(turn.actions.iter().all(|a| a.ok), "{:?}", turn.actions);
        let req = master_request(&mut s, "Что с курьером?", "", false, false);
        assert!(req.turn.contains("шаги 1/1"), "{}", req.turn);
        assert!(req.turn.contains("[КАРТОЧКИ ИГРЫ ПО ЗАЯВКЕ]"), "{}", req.turn);
        // Новая сцена: цель уже в снимке.
        crate::apply_directives(&mut s, "```engine\n{\"cmd\":\"rest\",\"kind\":\"short\"}\n```");
        assert!(master_request(&mut s, "x", "", false, false).system.contains("цели_активные"));
        let update = update_request(&s, "x", "y", "");
        assert!(update.system.contains("Найти курьера"));
    }

    #[test]
    fn quest_words_hint_a_goal_card() {
        assert!(turn_hint("Хорошо, берусь за это поручение")
            .iter()
            .any(|h| h.starts_with("задание")));
    }

    #[test]
    fn hints_follow_player_words() {
        assert!(turn_hint("Атакую стражника мечом").iter().any(|h| h.starts_with("атака")));
        assert!(turn_hint("Ночуем в таверне").iter().any(|h| h.starts_with("отдых")));
        assert!(turn_hint("Смотрю на небо").is_empty());
    }

    #[test]
    fn update_reply_becomes_engine_block() {
        let text = update_commands("```json\n{\"commands\":[{\"cmd\":\"hp\",\"character\":\"pc.nikis\",\"damage\":4},{\"cmd\":\"roll\",\"dice\":\"1d20\"}]}\n```");
        assert!(text.starts_with("```engine\n"));
        assert!(text.contains("\"damage\":4"));
        assert!(!text.contains("roll"));
        assert_eq!(update_commands("{\"commands\":[]}"), "");
        // Без «prefill»: пояснение перед JSON и блок ```json посреди ответа.
        let text = update_commands(
            "Команды по рассказу:\n```json\n{\"commands\":[{\"cmd\":\"hp\",\"character\":\"pc.nikis\",\"heal\":2}]}\n```\nГотово.",
        );
        assert!(text.starts_with("```engine"), "{text}");
        assert!(text.contains("\"heal\":2"), "{text}");
    }

    #[test]
    fn declared_roll_lives_until_the_next_player_request() {
        let mut s = session();
        crate::apply_directives(
            &mut s,
            "Прислушайся к двери.\n```engine\n{\"cmd\":\"expect_roll\",\"what\":\"Внимательность\"}\n```",
        );
        assert!(s.expected_roll().is_some());
        let request = master_request(&mut s, "17", "", false, false);
        assert!(request.turn.contains("[ЗАЯВКА ИГРОКА]\n[БРОСОК ИГРОКА] Внимательность — итог"));
        assert!(!request.turn.contains("[ЗАЯВКА ИГРОКА]\n17"), "{}", request.turn);
        assert!(s.expected_roll().is_none());
        assert!(s.turn_ask().roll.is_some());
        // Следующая заявка без объявления: «17» — числа без броска, мастеру пометка.
        let next = master_request(&mut s, "17", "", false, false);
        assert!(next.turn.contains("[ЧИСЛА В ЗАЯВКЕ: 17 — бросок не определён;"), "{}", next.turn);
    }
}
