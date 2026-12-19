//! Obtención de JSON validado a partir de un proveedor de IA.
//!
//! Los modelos gratuitos a veces envuelven el JSON en bloques de código o
//! agregan texto. Primero se intenta extraer el valor; si el esquema no es
//! válido, se reintenta una vez explicándole al modelo el error concreto.

use serde::de::DeserializeOwned;
use thiserror::Error;

use super::messages::ChatMessage;
use super::provider::{LlmProvider, LlmRequest, LlmResponse, ProviderError};

const DEFAULT_ATTEMPTS: usize = 2;
const MAX_SNIPPET_CHARS: usize = 200;

/// Resultado de una respuesta validada: el valor tipado y la respuesta cruda.
#[derive(Debug, Clone)]
pub struct JsonCompletion<T> {
    pub value: T,
    pub raw: LlmResponse,
}

/// Errores al obtener y validar JSON.
#[derive(Debug, Error)]
pub enum JsonError {
    #[error(transparent)]
    Provider(#[from] ProviderError),

    #[error(
        "el modelo no devolvió JSON válido tras {attempts} intento(s): {source} (inicio de la respuesta: {snippet})"
    )]
    InvalidJson {
        attempts: usize,
        #[source]
        source: serde_json::Error,
        snippet: String,
    },
}

/// Envuelve un proveedor y valida que su respuesta sea JSON del tipo pedido.
pub struct JsonRequester<'a> {
    provider: &'a dyn LlmProvider,
    attempts: usize,
}

impl<'a> JsonRequester<'a> {
    pub fn new(provider: &'a dyn LlmProvider) -> Self {
        Self {
            provider,
            attempts: DEFAULT_ATTEMPTS,
        }
    }

    /// Envía la conversación y deserializa la respuesta como `T`.
    ///
    /// Si el JSON no es válido, se reintenta una vez agregando el error al
    /// contexto. Un fallo del proveedor no se reintenta aquí: el proveedor ya
    /// aplica su propio backoff y respaldos.
    pub async fn complete<T: DeserializeOwned>(
        &self,
        messages: &[ChatMessage],
    ) -> Result<JsonCompletion<T>, JsonError> {
        let attempts = self.attempts.max(1);
        let mut conversation = messages.to_vec();

        for attempt in 1..=attempts {
            let response = self
                .provider
                .complete(&LlmRequest::new(conversation.clone()))
                .await?;

            match parse_json::<T>(&response.content) {
                Ok(value) => {
                    return Ok(JsonCompletion {
                        value,
                        raw: response,
                    });
                }
                Err(error) => {
                    if attempt == attempts {
                        return Err(JsonError::InvalidJson {
                            attempts,
                            source: error,
                            snippet: snippet(&response.content),
                        });
                    }

                    conversation.push(ChatMessage::assistant(response.content));
                    conversation.push(ChatMessage::user(format!(
                        "Tu respuesta anterior no era JSON válido para el esquema esperado ({error}). \
                         Responde únicamente con un objeto JSON válido, sin bloques de código ni texto adicional."
                    )));
                }
            }
        }

        // `attempts` siempre es >= 1, así que el bucle retorna en la última vuelta.
        unreachable!("el bucle de intentos siempre devuelve un resultado")
    }
}

fn parse_json<T: DeserializeOwned>(raw: &str) -> Result<T, serde_json::Error> {
    let trimmed = raw.trim();
    let mut last_error = match serde_json::from_str::<T>(trimmed) {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };

    if let Some(inner) = strip_code_fence(trimmed) {
        match serde_json::from_str::<T>(inner) {
            Ok(value) => return Ok(value),
            Err(error) => last_error = error,
        }
    }

    if let Some(candidate) = extract_json_value(trimmed) {
        match serde_json::from_str::<T>(candidate) {
            Ok(value) => return Ok(value),
            Err(error) => last_error = error,
        }
    }

    Err(last_error)
}

/// Quita un bloque ```json ... ``` o ``` ... ``` que envuelva todo el texto.
fn strip_code_fence(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("```")?;
    let rest = rest.trim_start();
    let rest = rest
        .strip_prefix("json")
        .or_else(|| rest.strip_prefix("JSON"))
        .unwrap_or(rest);
    let rest = rest.trim_start_matches(['\r', '\n']);
    let end = rest.rfind("```")?;

    if end == 0 {
        return None;
    }

    Some(rest[..end].trim())
}

/// Extrae el primer objeto o arreglo JSON y descarta el texto de alrededor.
fn extract_json_value(text: &str) -> Option<&str> {
    let start = text.find(['{', '['])?;
    let opener = text[start..].chars().next()?;
    let closer = if opener == '{' { '}' } else { ']' };
    let end = text.rfind(closer)?;

    if end <= start {
        return None;
    }

    Some(&text[start..=end])
}

fn snippet(text: &str) -> String {
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = compact.chars();
    let mut result: String = chars.by_ref().take(MAX_SNIPPET_CHARS).collect();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde::Deserialize;

    use super::*;
    use crate::ai::provider::{BoxFuture, ProviderError};

    #[derive(Debug, Deserialize, PartialEq, Eq)]
    struct Payload {
        ok: bool,
    }

    #[derive(Debug)]
    struct ScriptedProvider {
        replies: Mutex<VecDeque<String>>,
        calls: AtomicUsize,
    }

    impl ScriptedProvider {
        fn new(replies: &[&str]) -> Self {
            Self {
                replies: Mutex::new(replies.iter().map(|reply| reply.to_string()).collect()),
                calls: AtomicUsize::new(0),
            }
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl LlmProvider for ScriptedProvider {
        fn name(&self) -> &str {
            "mock"
        }

        fn models(&self) -> &[String] {
            &[]
        }

        fn complete<'a>(
            &'a self,
            _request: &'a LlmRequest,
        ) -> BoxFuture<'a, Result<LlmResponse, ProviderError>> {
            Box::pin(async move {
                self.calls.fetch_add(1, Ordering::SeqCst);
                let content = self
                    .replies
                    .lock()
                    .expect("sin envenenamiento")
                    .pop_front()
                    .unwrap_or_default();

                Ok(LlmResponse {
                    content,
                    model: "mock".to_string(),
                    usage: None,
                })
            })
        }
    }

    #[derive(Debug)]
    struct FailingProvider;

    impl LlmProvider for FailingProvider {
        fn name(&self) -> &str {
            "fallido"
        }

        fn models(&self) -> &[String] {
            &[]
        }

        fn complete<'a>(
            &'a self,
            _request: &'a LlmRequest,
        ) -> BoxFuture<'a, Result<LlmResponse, ProviderError>> {
            Box::pin(async move {
                Err(ProviderError::InvalidConfig(
                    "fallo simulado del proveedor".to_string(),
                ))
            })
        }
    }

    #[tokio::test]
    async fn accepts_plain_json() {
        let provider = ScriptedProvider::new(&[r#"{"ok":true}"#]);
        let requester = JsonRequester::new(&provider);

        let result = requester
            .complete::<Payload>(&[ChatMessage::user("responde")])
            .await
            .expect("JSON válido");

        assert_eq!(result.value, Payload { ok: true });
        assert_eq!(provider.calls(), 1);
    }

    #[tokio::test]
    async fn extracts_json_from_a_code_fence_with_prose() {
        let provider = ScriptedProvider::new(&[
            "Claro, aquí está:\n```json\n{\"ok\":true}\n```\nEspero que sirva.",
        ]);
        let requester = JsonRequester::new(&provider);

        let result = requester
            .complete::<Payload>(&[ChatMessage::user("responde")])
            .await
            .expect("JSON válido");

        assert_eq!(result.value, Payload { ok: true });
    }

    #[tokio::test]
    async fn retries_once_with_the_parse_error_and_then_succeeds() {
        let provider = ScriptedProvider::new(&["esto no es json", r#"{"ok":true}"#]);
        let requester = JsonRequester::new(&provider);

        let result = requester
            .complete::<Payload>(&[ChatMessage::user("responde")])
            .await
            .expect("el reintento funciona");

        assert_eq!(result.value, Payload { ok: true });
        assert_eq!(provider.calls(), 2);
    }

    #[tokio::test]
    async fn gives_up_after_a_single_retry() {
        let provider = ScriptedProvider::new(&["tampoco", "sigue sin ser json"]);
        let requester = JsonRequester::new(&provider);

        let error = requester
            .complete::<Payload>(&[ChatMessage::user("responde")])
            .await
            .expect_err("falla tras el reintento");

        match error {
            JsonError::InvalidJson { attempts, .. } => assert_eq!(attempts, 2),
            other => panic!("error inesperado: {other}"),
        }
        assert_eq!(provider.calls(), 2);
    }

    #[tokio::test]
    async fn provider_errors_are_not_retried_by_the_json_layer() {
        let requester = JsonRequester::new(&FailingProvider);

        let error = requester
            .complete::<Payload>(&[ChatMessage::user("responde")])
            .await
            .expect_err("el proveedor falla");

        assert!(matches!(error, JsonError::Provider(_)));
    }

    #[test]
    fn extracts_an_object_from_prose_without_a_code_fence() {
        let raw = "La respuesta es {\"ok\": true} y nada más";

        let payload: Payload = parse_json(raw).expect("extrae");

        assert!(payload.ok);
    }

    #[test]
    fn extracts_an_array_from_prose() {
        let raw = "Resultado: [1, 2, 3] fin";

        let payload: Vec<u8> = parse_json(raw).expect("extrae");

        assert_eq!(payload, vec![1, 2, 3]);
    }
}
