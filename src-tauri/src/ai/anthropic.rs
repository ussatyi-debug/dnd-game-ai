//! Claude (Anthropic): Messages API и список моделей.
//!
//! Главное отличие от других провайдеров — явное кэширование: кодекс и снимок сцены
//! помечаются `cache_control`, и внутри сцены повторный ход стоит заметно дешевле.

use serde_json::{json, Value};

use super::{
    cache_write_tokens, cached_tokens, output_tokens, prompt_tokens, ChatMessage, Generated,
    ModelInfo, Role,
};

const BASE_URL: &str = "https://api.anthropic.com/v1";
const API_VERSION: &str = "2023-06-01";
/// Часовой срок жизни кэша — отдельная возможность API; заголовок не мешает, если она уже общая.
const CACHE_BETA: &str = "extended-cache-ttl-2025-04-11";
/// Лимит ответа: у новых моделей в него входят и размышления (документация: `max_tokens` —
/// общий потолок размышлений и текста), 8192 не хватало — ответ обрывался (тест 29.11.2026).
const MAX_TOKENS: u32 = 16_000;

/// Сильные модели Claude (Fable, Opus, Sonnet): по умолчанию низкая глубина размышлений и
/// потоковый ответ (решение владельца 30.11.2026); Haiku — как у модели.
pub fn is_strong(model: &str) -> bool {
    ["fable", "opus", "sonnet", "mythos"].iter().any(|k| model.contains(k))
}

/// Модели, принимающие `output_config.effort` (семейство Claude 5).
fn takes_effort(model: &str) -> bool {
    ["fable-5", "opus-5", "sonnet-5", "haiku-5", "mythos-5"].iter().any(|k| model.contains(k))
}

/// Глубина размышлений для запроса: из настройки, иначе низкая у сильных моделей.
pub fn effort_for(model: &str, setting: Option<&str>) -> Option<String> {
    if !takes_effort(model) {
        return None;
    }
    match setting.map(str::trim) {
        Some("default") => None,
        Some(e @ ("low" | "medium" | "high")) => Some(e.to_string()),
        _ => is_strong(model).then(|| "low".to_string()),
    }
}

/// Получатель текста по мере написания (потоковый ответ).
pub type TextSink<'a> = Option<&'a (dyn Fn(&str) + Send + Sync)>;

/// Модели, пригодные для текстового диалога.
pub async fn list_models(client: &reqwest::Client, key: &str) -> Result<Vec<ModelInfo>, String> {
    let response = client
        .get(format!("{BASE_URL}/models?limit=100"))
        .header("x-api-key", key)
        .header("anthropic-version", API_VERSION)
        .send()
        .await
        .map_err(network_error)?;
    let status = response.status();
    let body: Value = response.json().await.map_err(|e| format!("Неверный ответ Claude: {e}"))?;
    if !status.is_success() {
        return Err(api_error(status.as_u16(), &body));
    }
    Ok(parse_models(&body))
}

/// Один запрос: текст ответа, причина остановки и тело с учётом токенов.
struct Call {
    text: String,
    stop: String,
    usage: Value,
}

async fn call(
    client: &reqwest::Client,
    key: &str,
    body: &Value,
    sink: TextSink<'_>,
    prefix: &str,
) -> Result<Call, String> {
    let mut body = body.clone();
    if sink.is_some() {
        body["stream"] = json!(true);
    }
    let response = client
        .post(format!("{BASE_URL}/messages"))
        .header("x-api-key", key)
        .header("anthropic-version", API_VERSION)
        .header("anthropic-beta", CACHE_BETA)
        .json(&body)
        .send()
        .await
        .map_err(network_error)?;
    let status = response.status();
    let Some(sink) = sink.filter(|_| status.is_success()) else {
        let body: Value =
            response.json().await.map_err(|e| format!("Неверный ответ Claude: {e}"))?;
        if !status.is_success() {
            return Err(api_error(status.as_u16(), &body));
        }
        return Ok(Call {
            text: reply_text(&body),
            stop: body["stop_reason"].as_str().unwrap_or_default().to_string(),
            usage: json!({ "usage": body["usage"].clone() }),
        });
    };
    // Потоковый ответ (server-sent events): текст уходит игроку по мере написания.
    let mut response = response;
    let mut buffer: Vec<u8> = Vec::new();
    let mut stream = StreamState::default();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        buffer.extend_from_slice(&chunk);
        while let Some(end) = find_event_end(&buffer) {
            let event: Vec<u8> = buffer.drain(..end).collect();
            let event = String::from_utf8_lossy(&event);
            if stream.feed(&event)? {
                sink(&format!("{prefix}{}", stream.text));
            }
        }
    }
    let event = String::from_utf8_lossy(&buffer).to_string();
    if stream.feed(&event)? {
        sink(&format!("{prefix}{}", stream.text));
    }
    Ok(Call { text: stream.text, stop: stream.stop, usage: json!({ "usage": stream.usage }) })
}

/// Конец события потока: пустая строка («\n\n»).
fn find_event_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(2).position(|w| w == b"\n\n").map(|i| i + 2)
}

/// Разбор событий потока Messages API: текст, причина остановки, учёт токенов.
#[derive(Default)]
struct StreamState {
    text: String,
    stop: String,
    usage: serde_json::Map<String, Value>,
}

impl StreamState {
    /// Событие потока; `true` — текст пополнился.
    fn feed(&mut self, event: &str) -> Result<bool, String> {
        let Some(data) = event.lines().find_map(|l| l.strip_prefix("data:")) else {
            return Ok(false);
        };
        let Ok(data) = serde_json::from_str::<Value>(data.trim()) else { return Ok(false) };
        match data["type"].as_str() {
            Some("message_start") => {
                if let Some(u) = data["message"]["usage"].as_object() {
                    self.usage.extend(u.clone());
                }
                Ok(false)
            }
            Some("content_block_delta") if data["delta"]["type"] == "text_delta" => {
                self.text.push_str(data["delta"]["text"].as_str().unwrap_or_default());
                Ok(true)
            }
            Some("message_delta") => {
                if let Some(stop) = data["delta"]["stop_reason"].as_str() {
                    self.stop = stop.to_string();
                }
                if let Some(u) = data["usage"].as_object() {
                    for (k, v) in u {
                        if !v.is_null() {
                            self.usage.insert(k.clone(), v.clone());
                        }
                    }
                }
                Ok(false)
            }
            Some("error") => Err(format!(
                "Сбой на стороне Claude: {}",
                data["error"]["message"].as_str().unwrap_or("без объяснения")
            )),
            _ => Ok(false),
        }
    }
}

fn sum(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (None, None) => None,
        (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
    }
}

/// Ответ модели на историю диалога. `effort` — глубина размышлений (`output_config.effort`);
/// `sink` — потоковый ответ (текст по мере написания).
///
/// Весь лимит ушёл на размышления, а текста нет — повтор с низкой глубиной; ответ оборван
/// по лимиту посреди текста — мастер дописывает его с места обрыва (тест 29.11.2026: команды
/// обрывались на полуслове).
#[allow(clippy::too_many_arguments)]
pub async fn generate(
    client: &reqwest::Client,
    key: &str,
    model: &str,
    system: &[String],
    history: &[ChatMessage],
    cache_upto: Option<usize>,
    effort: Option<&str>,
    sink: TextSink<'_>,
) -> Result<Generated, String> {
    let body = request_body(model, system, history, cache_upto, effort);
    let mut out = call(client, key, &body, sink, "").await?;
    let mut usage = vec![out.usage.clone()];
    if out.text.trim().is_empty() && out.stop == "max_tokens" && effort != Some("low") {
        let low = request_body(model, system, history, cache_upto, Some("low"));
        out = call(client, key, &low, sink, "").await?;
        usage.push(out.usage.clone());
    }
    if out.stop == "max_tokens" && !out.text.trim().is_empty() {
        let mut more = history.to_vec();
        more.push(ChatMessage { role: Role::Master, text: out.text.clone() });
        more.push(ChatMessage {
            role: Role::Player,
            text: "[ДВИЖОК] Твой ответ оборвался по лимиту длины. Продолжи ровно с места обрыва, \
не повторяя написанного: только недостающее продолжение."
                .into(),
        });
        let body = request_body(model, system, &more, cache_upto, effort);
        if let Ok(next) = call(client, key, &body, sink, &out.text).await {
            usage.push(next.usage.clone());
            out.text.push_str(&next.text);
            out.stop = next.stop;
        }
    }
    // Оборван на середине отказом — половину рассказа не применяем (0.12.0, тест на Sonnet:
    // ход кончился на «[[»).
    if out.stop == "refusal" && !out.text.trim().is_empty() {
        return Err("Claude прервал ответ на середине — повторите ход".into());
    }
    let text = if out.text.trim().is_empty() {
        return Err(match out.stop.as_str() {
            "max_tokens" => "Ответ Claude оборвался по лимиту длины: модель потратила его на \
размышления. Повторите ход или выберите в «Модели ИИ» глубину размышлений пониже."
                .into(),
            "refusal" => "Claude отказался отвечать".into(),
            _ => "Claude вернул пустой ответ".into(),
        });
    } else {
        out.text
    };
    // Строгий JSON задаёт просьба в запросе: новые модели Claude не принимают начало ответа
    // от нас («assistant message prefill»); JSON из ответа достаёт движок.
    let first = &usage[0];
    Ok(Generated {
        text,
        prompt_tokens: prompt_tokens(first),
        cached_tokens: cached_tokens(first),
        cache_write_tokens: usage.iter().map(cache_write_tokens).fold(None, sum),
        output_tokens: usage.iter().map(output_tokens).fold(None, sum),
    })
}

pub(crate) fn parse_models(body: &Value) -> Vec<ModelInfo> {
    body["data"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|m| {
            let id = m["id"].as_str()?;
            Some(ModelInfo {
                id: id.to_string(),
                name: m["display_name"].as_str().unwrap_or(id).to_string(),
                description: "Платная модель: расходует кредиты аккаунта Anthropic".into(),
                input_token_limit: None,
            })
        })
        .collect()
}

/// Метка кэша на час, а не на пять минут по умолчанию: между ходами игрок думает дольше пяти
/// минут, и короткий кэш успевает истечь — тогда за запись платим, а скидки не получаем.
fn cache_mark() -> Value {
    json!({ "type": "ephemeral", "ttl": "1h" })
}

/// Тело запроса Messages API.
///
/// Каждый блок `system` — со своей меткой кэша: кодекс не меняется всю игру, снимок сцены —
/// до смены сцены, и при смене сцены перезаписывается только снимок. `cache_upto` — номер
/// сообщения истории, до которого включительно история тоже кэшируется (последнее перед
/// текущим ходом). Меток не больше четырёх: два блока и история. Последним всегда идёт
/// слово игрока: начало ответа за модель новые Claude не принимают (400, «prefill»).
pub(crate) fn request_body(
    model: &str,
    system: &[String],
    history: &[ChatMessage],
    cache_upto: Option<usize>,
    effort: Option<&str>,
) -> Value {
    let mut messages: Vec<Value> = history
        .iter()
        .enumerate()
        .filter(|(_, m)| !m.text.trim().is_empty())
        .skip_while(|(_, m)| m.role == Role::Master)
        .map(|(i, m)| {
            let role = match m.role {
                Role::Player => "user",
                Role::Master => "assistant",
            };
            if Some(i) == cache_upto {
                json!({
                    "role": role,
                    "content": [{ "type": "text", "text": m.text.trim(), "cache_control": cache_mark() }],
                })
            } else {
                json!({ "role": role, "content": m.text.trim() })
            }
        })
        .collect();
    // Messages API требует, чтобы последним было слово игрока.
    if messages.last().and_then(|m| m["role"].as_str()) == Some("assistant") {
        messages.push(json!({ "role": "user", "content": "Продолжай." }));
    }
    let mut body = json!({
        "model": model,
        "max_tokens": MAX_TOKENS,
        "system": system
            .iter()
            .filter(|part| !part.trim().is_empty())
            .map(|part| json!({ "type": "text", "text": part, "cache_control": cache_mark() }))
            .collect::<Vec<_>>(),
        "messages": messages,
    });
    if let Some(effort) = effort {
        body["output_config"] = json!({ "effort": effort });
    }
    body
}

/// Текст ответа (размышления модели не берутся).
fn reply_text(body: &Value) -> String {
    let mut text = String::new();
    for part in body["content"].as_array().map(Vec::as_slice).unwrap_or_default() {
        if part["type"] == "text" {
            text.push_str(part["text"].as_str().unwrap_or_default());
        }
    }
    text
}

pub(crate) fn api_error(status: u16, body: &Value) -> String {
    let message = body["error"]["message"].as_str().unwrap_or("без объяснения");
    match status {
        401 => format!("Claude не принял ключ (401): {message}"),
        403 => format!("У ключа нет доступа к этой модели (403): {message}"),
        404 => format!("Модель не найдена (404): {message}"),
        429 => format!("Слишком частые запросы к Claude (429): {message}"),
        400 => format!("Claude не принял запрос (400): {message}"),
        500..=599 => format!("Сбой на стороне Claude ({status}): {message}"),
        _ => format!("Claude вернул ошибку {status}: {message}"),
    }
}

fn network_error(e: reqwest::Error) -> String {
    if e.is_timeout() {
        return format!(
            "Claude не ответил за {} минут: мастер думал слишком долго. Повторите ход; если \
повторяется — понизьте глубину размышлений в «Модели ИИ»",
            super::REQUEST_TIMEOUT_SECS / 60
        );
    }
    format!("Не удалось связаться с Claude: {e}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(role: Role, text: &str) -> ChatMessage {
        ChatMessage { role, text: text.into() }
    }

    #[test]
    fn system_is_cached_and_history_starts_with_player() {
        let history = [msg(Role::Master, "Вступление"), msg(Role::Player, "Осматриваюсь")];
        let body = request_body("claude-sonnet-4", &["КОДЕКС".into()], &history, None, None);
        assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
        assert_eq!(body["system"][0]["cache_control"]["ttl"], "1h");
        assert_eq!(body["messages"].as_array().unwrap().len(), 1);
        assert_eq!(body["messages"][0]["role"], "user");
    }

    #[test]
    fn codex_snapshot_and_history_get_their_own_cache_marks() {
        let history = [
            msg(Role::Player, "Иду в порт"),
            msg(Role::Master, "Порт шумит."),
            msg(Role::Player, "Ищу корабль"),
        ];
        let system = ["КОДЕКС".to_string(), "СНИМОК".to_string()];
        let body = request_body("claude-sonnet-4", &system, &history, Some(1), None);
        assert_eq!(body["system"].as_array().unwrap().len(), 2);
        assert_eq!(body["system"][1]["text"], "СНИМОК");
        assert_eq!(body["system"][1]["cache_control"]["ttl"], "1h");
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages[1]["content"][0]["cache_control"]["ttl"], "1h");
        assert_eq!(messages[1]["content"][0]["text"], "Порт шумит.");
        assert_eq!(messages[2]["content"], "Ищу корабль");
    }

    #[test]
    fn the_request_never_ends_with_a_master_prefill() {
        // Второй шаг (строгий JSON) тоже кончается словом игрока: «prefill» новые Claude
        // отклоняют с ошибкой 400.
        let history = [msg(Role::Player, "Что в сумке?")];
        let body = request_body("claude-haiku-5-5", &["КОДЕКС".into()], &history, None, None);
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages.last().unwrap()["role"], "user");
        let history = [msg(Role::Player, "Иду"), msg(Role::Master, "Порт шумит.")];
        let body = request_body("claude-haiku-5-5", &["КОДЕКС".into()], &history, None, None);
        assert_eq!(body["messages"].as_array().unwrap().last().unwrap()["role"], "user");
    }

    #[test]
    fn models_and_errors_are_parsed() {
        let body = json!({ "data": [{ "id": "claude-opus-4", "display_name": "Claude Opus 4" }] });
        let models = parse_models(&body);
        assert_eq!(models[0].id, "claude-opus-4");
        assert_eq!(models[0].name, "Claude Opus 4");
        let error = json!({ "error": { "message": "invalid x-api-key" } });
        assert!(api_error(401, &error).contains("не принял ключ"));
        assert_eq!(
            reply_text(&json!({ "content": [
                { "type": "thinking", "thinking": "…" },
                { "type": "text", "text": "Привет" }
            ] })),
            "Привет"
        );
    }

    #[test]
    fn effort_low_for_strong_models_and_stream_events() {
        assert_eq!(effort_for("claude-fable-5-2", None).as_deref(), Some("low"));
        assert_eq!(effort_for("claude-sonnet-5-5", Some("high")).as_deref(), Some("high"));
        assert_eq!(effort_for("claude-opus-5-5", Some("default")), None);
        assert_eq!(effort_for("claude-haiku-5-5", None), None);
        assert_eq!(effort_for("claude-sonnet-4", Some("low")), None);
        let body =
            request_body("claude-fable-5-2", &[], &[msg(Role::Player, "Иду")], None, Some("low"));
        assert_eq!(body["output_config"]["effort"], "low");
        assert_eq!(body["max_tokens"], MAX_TOKENS);
        let mut s = StreamState::default();
        let start = r#"event: message_start
data: {"type":"message_start","message":{"usage":{"input_tokens":10,"cache_read_input_tokens":90}}}"#;
        assert!(!s.feed(start).unwrap());
        let delta = r#"event: content_block_delta
data: {"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Туман"}}"#;
        assert!(s.feed(delta).unwrap());
        let thinking = r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"хм"}}"#;
        assert!(!s.feed(thinking).unwrap());
        let end = r#"data: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5}}"#;
        s.feed(end).unwrap();
        assert_eq!((s.text.as_str(), s.stop.as_str()), ("Туман", "end_turn"));
        let usage = json!({ "usage": s.usage });
        assert_eq!(prompt_tokens(&usage), Some(100));
        assert_eq!(output_tokens(&usage), Some(5));
        assert_eq!(find_event_end(b"data: 1\n\ndata: 2"), Some(9));
        assert!(s.feed(r#"data: {"type":"error","error":{"message":"overloaded"}}"#).is_err());
    }
}
