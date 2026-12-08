//! Свой сервер с OpenAI-совместимым API (0.11.1): oMLX, LM Studio, llama.cpp, vLLM и подобные.
//! Модели — `GET {адрес}/models`, ход — `POST {адрес}/chat/completions`.
//!
//! Ключ провайдера — адрес и, через пробел, необязательный API-ключ:
//! «http://10.49.0.3:8000/v1» или «http://10.49.0.3:8000/v1 sk-…». Запрос делает ядро игры на
//! этом устройстве: сервер в VPN доступен, только если VPN включён здесь же (на телефоне — на
//! телефоне).

use serde_json::{json, Value};

use super::{
    cache_write_tokens, cached_tokens, output_tokens, prompt_tokens, yandex, ChatMessage,
    Generated, ModelInfo,
};

/// Адрес сервера и API-ключ (если нужен).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomServer {
    pub url: String,
    pub api_key: Option<String>,
}

impl CustomServer {
    /// «адрес [ключ]»: адрес без схемы — http://, без пути — с /v1.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut parts = text.split_whitespace();
        let raw = parts.next().ok_or(
            "Введите адрес сервера, например http://10.49.0.3:8000/v1 (через пробел — API-ключ, если нужен)",
        )?;
        let api_key = parts.next().map(str::to_string);
        let raw = raw.trim_end_matches('/');
        let url = if raw.starts_with("http://") || raw.starts_with("https://") {
            raw.to_string()
        } else {
            format!("http://{raw}")
        };
        let rest = url.split("://").nth(1).unwrap_or_default();
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        if host.is_empty() || host.contains(char::is_whitespace) {
            return Err(format!(
                "Неверный адрес сервера: «{raw}». Пример: http://10.49.0.3:8000/v1"
            ));
        }
        let url = if path.is_empty() { format!("{url}/v1") } else { url };
        Ok(Self { url, api_key })
    }

    /// Как хранится в настройках: «адрес» или «адрес ключ».
    pub fn stored(&self) -> String {
        match &self.api_key {
            Some(k) => format!("{} {k}", self.url),
            None => self.url.clone(),
        }
    }

    fn auth(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.api_key {
            Some(k) => request.bearer_auth(k),
            None => request,
        }
    }
}

fn network_error(url: &str, error: &reqwest::Error) -> String {
    if error.is_timeout() {
        format!("Сервер {url} не ответил вовремя: модель ещё загружается или слишком велика")
    } else {
        format!(
            "Нет связи с сервером {url}: проверьте, что он запущен и что VPN включён на этом \
устройстве ({error})"
        )
    }
}

fn api_error(url: &str, status: u16, body: &Value) -> String {
    let message = body["error"]["message"]
        .as_str()
        .or_else(|| body["error"].as_str())
        .or_else(|| body["message"].as_str())
        .or_else(|| body["detail"].as_str())
        .unwrap_or("без подробностей");
    match status {
        401 | 403 => format!("Сервер {url} не принял ключ ({status}): {message}"),
        404 => format!(
            "Сервер {url} не знает адрес ({message}): нужен OpenAI-совместимый API — обычно адрес \
оканчивается на /v1"
        ),
        _ => format!("Ошибка сервера {url} ({status}): {message}"),
    }
}

/// Модели сервера.
pub async fn list_models(client: &reqwest::Client, key: &str) -> Result<Vec<ModelInfo>, String> {
    let server = CustomServer::parse(key)?;
    let response = server
        .auth(client.get(format!("{}/models", server.url)))
        .send()
        .await
        .map_err(|e| network_error(&server.url, &e))?;
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(api_error(&server.url, status.as_u16(), &body));
    }
    Ok(parse_models(&body))
}

pub(crate) fn parse_models(body: &Value) -> Vec<ModelInfo> {
    let mut out: Vec<ModelInfo> = body["data"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|m| {
            let id = m["id"].as_str()?;
            Some(ModelInfo {
                id: id.to_string(),
                name: id.to_string(),
                description: "Модель на своём сервере".into(),
                input_token_limit: m["context_length"]
                    .as_u64()
                    .or_else(|| m["max_context_length"].as_u64()),
            })
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.dedup_by(|a, b| a.id == b.id);
    out
}

/// Ответ модели на историю диалога.
pub async fn generate(
    client: &reqwest::Client,
    key: &str,
    model: &str,
    system: &str,
    history: &[ChatMessage],
    json_mode: bool,
) -> Result<Generated, String> {
    let server = CustomServer::parse(key)?;
    let mut body = yandex::request_body(model, system, history);
    // Строгий JSON второго шага — если сервер понимает response_format; не понял — без него.
    if json_mode {
        body["response_format"] = json!({ "type": "json_object" });
    }
    let mut result = send(client, &server, &body).await;
    if json_mode && matches!(&result, Err((400 | 422, _))) {
        if let Some(map) = body.as_object_mut() {
            map.remove("response_format");
        }
        result = send(client, &server, &body).await;
    }
    let reply = result.map_err(|(_, e)| e)?;
    let text = yandex::parse_reply(&reply)
        .map_err(|e| e.replace("Яндекса", "сервера").replace("Яндекс", "Сервер"))?;
    Ok(Generated {
        text,
        prompt_tokens: prompt_tokens(&reply),
        cached_tokens: cached_tokens(&reply),
        cache_write_tokens: cache_write_tokens(&reply),
        output_tokens: output_tokens(&reply),
    })
}

/// Запрос хода; ошибка — с кодом ответа (0 — нет связи).
async fn send(
    client: &reqwest::Client,
    server: &CustomServer,
    body: &Value,
) -> Result<Value, (u16, String)> {
    let response = server
        .auth(client.post(format!("{}/chat/completions", server.url)))
        .json(body)
        .send()
        .await
        .map_err(|e| (0, network_error(&server.url, &e)))?;
    let status = response.status();
    let reply: Value = response
        .json()
        .await
        .map_err(|e| (status.as_u16(), format!("Неверный ответ сервера {}: {e}", server.url)))?;
    if !status.is_success() {
        return Err((status.as_u16(), api_error(&server.url, status.as_u16(), &reply)));
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_and_key_are_parsed() {
        let s = CustomServer::parse("http://10.49.0.3:8000/v1").unwrap();
        assert_eq!(s.url, "http://10.49.0.3:8000/v1");
        assert_eq!(s.api_key, None);
        let s = CustomServer::parse(" 10.49.0.3:8000/ sk-local42 ").unwrap();
        assert_eq!(s.url, "http://10.49.0.3:8000/v1");
        assert_eq!(s.api_key.as_deref(), Some("sk-local42"));
        assert_eq!(s.stored(), "http://10.49.0.3:8000/v1 sk-local42");
        let s = CustomServer::parse("https://llm.example.org/api/v1").unwrap();
        assert_eq!(s.url, "https://llm.example.org/api/v1");
        assert!(CustomServer::parse("").is_err());
    }

    #[test]
    fn models_are_listed() {
        let body = json!({ "data": [
            { "id": "qwen3-30b", "context_length": 32768 },
            { "id": "gemma-4-12b" },
            { "id": "qwen3-30b" }
        ]});
        let models = parse_models(&body);
        assert_eq!(models.len(), 2);
        assert_eq!(models[1].id, "qwen3-30b");
        assert_eq!(models[1].input_token_limit, Some(32768));
    }

    #[test]
    fn errors_name_the_server() {
        let e = api_error("http://10.49.0.3:8000/v1", 404, &json!({ "detail": "Not Found" }));
        assert!(e.contains("10.49.0.3") && e.contains("/v1"), "{e}");
    }
}
