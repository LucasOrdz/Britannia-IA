//! Cliente para proveedores compatibles con la API de chat de OpenAI.
//!
//! OpenRouter, NVIDIA NIM y el endpoint compatible con OpenAI de Gemini hablan
//! el mismo protocolo (`/chat/completions`), así que comparten esta
//! implementación. El modelo y los respaldos siempre vienen de la
//! configuración; aquí no hay nombres de modelos fijos.

use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tracing::warn;

use super::messages::ChatMessage;
use super::provider::{BoxFuture, LlmProvider, LlmRequest, LlmResponse, ProviderError, Usage};

/// Intentos por modelo: el original más un reintento con espera.
const MAX_ATTEMPTS_PER_MODEL: u32 = 2;
const BASE_BACKOFF: Duration = Duration::from_millis(700);
const MAX_BACKOFF: Duration = Duration::from_secs(5);
const MAX_ERROR_CHARS: usize = 300;

/// Datos necesarios para construir el cliente.
#[derive(Clone)]
pub struct OpenAiCompatibleConfig {
    pub provider_name: String,
    pub base_url: String,
    pub api_key: String,
    pub models: Vec<String>,
    pub max_tokens: u32,
    pub timeout: Duration,
}

/// Proveedor HTTP compatible con la API de chat de OpenAI.
pub struct OpenAiCompatibleProvider {
    client: reqwest::Client,
    provider_name: String,
    endpoint: String,
    api_key: String,
    models: Vec<String>,
    max_tokens: u32,
}

impl OpenAiCompatibleProvider {
    pub fn new(config: OpenAiCompatibleConfig) -> Result<Self, ProviderError> {
        let models: Vec<String> = config
            .models
            .into_iter()
            .map(|model| model.trim().to_string())
            .filter(|model| !model.is_empty())
            .collect();

        if models.is_empty() {
            return Err(ProviderError::InvalidConfig(
                "ai.model no puede estar vacío".to_string(),
            ));
        }

        let base_url = config.base_url.trim().trim_end_matches('/');
        if base_url.is_empty() {
            return Err(ProviderError::InvalidConfig(
                "la URL base del proveedor no puede estar vacía".to_string(),
            ));
        }

        let client = reqwest::Client::builder()
            .timeout(config.timeout)
            .user_agent(concat!("britannia-ai/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|source| ProviderError::ClientBuild {
                provider: config.provider_name.clone(),
                source,
            })?;

        Ok(Self {
            client,
            provider_name: config.provider_name,
            endpoint: format!("{base_url}/chat/completions"),
            api_key: config.api_key,
            models,
            max_tokens: config.max_tokens,
        })
    }

    async fn send_once(
        &self,
        model: &str,
        messages: &[ChatMessage],
    ) -> Result<LlmResponse, ProviderError> {
        let body = ChatCompletionRequest {
            model,
            messages,
            max_tokens: self.max_tokens,
        };

        let response = self
            .client
            .post(&self.endpoint)
            .bearer_auth(&self.api_key)
            .json(&body)
            .send()
            .await
            .map_err(|source| ProviderError::Transport {
                provider: self.provider_name.clone(),
                model: model.to_string(),
                source,
            })?;

        let status = response.status();
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(parse_retry_after);

        let body = response
            .text()
            .await
            .map_err(|source| ProviderError::Transport {
                provider: self.provider_name.clone(),
                model: model.to_string(),
                source,
            })?;

        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(ProviderError::RateLimited {
                provider: self.provider_name.clone(),
                model: model.to_string(),
                message: error_message(&body),
                retry_after,
            });
        }

        if !status.is_success() {
            return Err(ProviderError::Http {
                provider: self.provider_name.clone(),
                model: model.to_string(),
                status: status.as_u16(),
                message: error_message(&body),
            });
        }

        parse_completion(&body, &self.provider_name, model)
    }
}

impl fmt::Debug for OpenAiCompatibleProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiCompatibleProvider")
            .field("provider_name", &self.provider_name)
            .field("endpoint", &self.endpoint)
            .field("api_key", &"***")
            .field("models", &self.models)
            .field("max_tokens", &self.max_tokens)
            .finish()
    }
}

impl LlmProvider for OpenAiCompatibleProvider {
    fn name(&self) -> &str {
        &self.provider_name
    }

    fn models(&self) -> &[String] {
        &self.models
    }

    fn complete<'a>(
        &'a self,
        request: &'a LlmRequest,
    ) -> BoxFuture<'a, Result<LlmResponse, ProviderError>> {
        Box::pin(async move {
            if request.messages.is_empty() {
                return Err(ProviderError::InvalidConfig(
                    "la solicitud no contiene mensajes".to_string(),
                ));
            }

            let mut last_error: Option<ProviderError> = None;

            for model in &self.models {
                for attempt in 0..MAX_ATTEMPTS_PER_MODEL {
                    match self.send_once(model, &request.messages).await {
                        Ok(response) => return Ok(response),
                        Err(error) => {
                            warn!(
                                provider = %self.provider_name,
                                model = %model,
                                attempt = attempt + 1,
                                error = %error,
                                "llamada al proveedor de IA falló"
                            );

                            if error.is_retryable() && attempt + 1 < MAX_ATTEMPTS_PER_MODEL {
                                let delay = error
                                    .retry_after()
                                    .unwrap_or_else(|| {
                                        BASE_BACKOFF.saturating_mul(2_u32.saturating_pow(attempt))
                                    })
                                    .min(MAX_BACKOFF);
                                tokio::time::sleep(delay).await;
                                continue;
                            }

                            last_error = Some(error);
                            break;
                        }
                    }
                }
            }

            Err(ProviderError::AllModelsFailed {
                provider: self.provider_name.clone(),
                last_error: Box::new(last_error.unwrap_or_else(|| {
                    ProviderError::InvalidConfig("no hay modelos configurados".to_string())
                })),
            })
        })
    }
}

#[derive(Debug, Serialize)]
struct ChatCompletionRequest<'a> {
    model: &'a str,
    messages: &'a [ChatMessage],
    max_tokens: u32,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionResponse {
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    choices: Vec<Choice>,
    #[serde(default)]
    usage: Option<UsageBody>,
}

#[derive(Debug, Deserialize)]
struct Choice {
    #[serde(default)]
    message: Option<ChoiceMessage>,
}

#[derive(Debug, Deserialize)]
struct ChoiceMessage {
    #[serde(default)]
    content: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct UsageBody {
    #[serde(default)]
    prompt_tokens: Option<u32>,
    #[serde(default)]
    completion_tokens: Option<u32>,
    #[serde(default)]
    total_tokens: Option<u32>,
}

fn parse_completion(
    body: &str,
    provider: &str,
    requested_model: &str,
) -> Result<LlmResponse, ProviderError> {
    let parsed: ChatCompletionResponse =
        serde_json::from_str(body).map_err(|error| ProviderError::InvalidResponse {
            provider: provider.to_string(),
            model: requested_model.to_string(),
            message: format!("JSON inválido: {error}"),
        })?;

    let choice =
        parsed
            .choices
            .into_iter()
            .next()
            .ok_or_else(|| ProviderError::InvalidResponse {
                provider: provider.to_string(),
                model: requested_model.to_string(),
                message: "la respuesta no contiene 'choices'".to_string(),
            })?;

    let content = choice
        .message
        .and_then(|message| message.content)
        .and_then(content_to_string)
        .ok_or_else(|| ProviderError::InvalidResponse {
            provider: provider.to_string(),
            model: requested_model.to_string(),
            message: "el mensaje no contiene 'content' de texto".to_string(),
        })?;

    if content.trim().is_empty() {
        return Err(ProviderError::InvalidResponse {
            provider: provider.to_string(),
            model: requested_model.to_string(),
            message: "el contenido del mensaje está vacío".to_string(),
        });
    }

    let usage = parsed.usage.map(|usage| Usage {
        prompt_tokens: usage.prompt_tokens.unwrap_or(0),
        completion_tokens: usage.completion_tokens.unwrap_or(0),
        total_tokens: usage.total_tokens.unwrap_or(0),
    });

    Ok(LlmResponse {
        content,
        model: parsed.model.unwrap_or_else(|| requested_model.to_string()),
        usage,
    })
}

/// Acepta `content` como texto o como lista de partes con `text`.
fn content_to_string(value: serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(text) => Some(text),
        serde_json::Value::Array(parts) => {
            let text = parts
                .into_iter()
                .filter_map(|part| match part {
                    serde_json::Value::String(text) => Some(text),
                    serde_json::Value::Object(object) => object
                        .get("text")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("");

            if text.is_empty() { None } else { Some(text) }
        }
        _ => None,
    }
}

fn parse_retry_after(value: &str) -> Option<Duration> {
    value.trim().parse::<u64>().ok().map(Duration::from_secs)
}

fn extract_error_message(body: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Envelope {
        error: Option<Detail>,
    }

    #[derive(Deserialize)]
    struct Detail {
        message: Option<String>,
        code: Option<serde_json::Value>,
    }

    let envelope: Envelope = serde_json::from_str(body).ok()?;
    let detail = envelope.error?;
    let message = detail
        .message
        .or_else(|| detail.code.map(|code| code.to_string()))
        .unwrap_or_default();
    let message = message.trim();

    if message.is_empty() {
        None
    } else {
        Some(truncate(message, MAX_ERROR_CHARS))
    }
}

fn error_message(body: &str) -> String {
    extract_error_message(body).unwrap_or_else(|| {
        let compact = body.split_whitespace().collect::<Vec<_>>().join(" ");
        if compact.is_empty() {
            "sin cuerpo de respuesta".to_string()
        } else {
            truncate(&compact, MAX_ERROR_CHARS)
        }
    })
}

fn truncate(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let mut result: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_standard_chat_completion() {
        let body = r#"{
            "model": "modelo/real",
            "choices": [
                { "message": { "role": "assistant", "content": "{\"ok\":true}" } }
            ],
            "usage": { "prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15 }
        }"#;

        let response = parse_completion(body, "openrouter", "modelo/pedido").expect("parsea");

        assert_eq!(response.content, "{\"ok\":true}");
        assert_eq!(response.model, "modelo/real");
        assert_eq!(
            response.usage,
            Some(Usage {
                prompt_tokens: 10,
                completion_tokens: 5,
                total_tokens: 15,
            })
        );
    }

    #[test]
    fn accepts_content_split_into_text_parts() {
        let body = r#"{
            "choices": [
                { "message": { "content": [ { "text": "hola " }, { "text": "mundo" } ] } }
            ]
        }"#;

        let response = parse_completion(body, "nvidia", "modelo").expect("parsea");

        assert_eq!(response.content, "hola mundo");
        assert_eq!(response.model, "modelo");
    }

    #[test]
    fn rejects_responses_without_usable_content() {
        let body = r#"{ "choices": [ { "message": { "content": null } } ] }"#;

        let error = parse_completion(body, "openrouter", "modelo").expect_err("falla");

        assert!(error.to_string().contains("'content' de texto"));
    }

    #[test]
    fn extracts_the_message_from_an_error_body() {
        let body = r#"{"error":{"message":"rate limit exceeded","code":429}}"#;

        assert_eq!(error_message(body), "rate limit exceeded".to_string());
    }

    #[test]
    fn falls_back_to_the_raw_body_for_unknown_errors() {
        assert_eq!(error_message("  servicio   caído "), "servicio caído");
    }

    #[test]
    fn retry_after_is_read_in_seconds() {
        assert_eq!(parse_retry_after("2"), Some(Duration::from_secs(2)));
        assert_eq!(parse_retry_after("Wed, 21 Oct 2015 07:28:00 GMT"), None);
    }

    #[test]
    fn provider_debug_redacts_the_api_key() {
        let config = OpenAiCompatibleConfig {
            provider_name: "openrouter".to_string(),
            base_url: "https://example.invalid/v1".to_string(),
            api_key: "sk-super-secreta".to_string(),
            models: vec!["modelo".to_string()],
            max_tokens: 10,
            timeout: Duration::from_secs(1),
        };
        let provider = OpenAiCompatibleProvider::new(config).expect("construye");
        let rendered = format!("{provider:?}");

        assert!(!rendered.contains("sk-super-secreta"));
        assert!(rendered.contains("***"));
    }
}
