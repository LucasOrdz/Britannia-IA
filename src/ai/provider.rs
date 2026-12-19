//! Contrato común de los proveedores de IA.
//!
//! La IA propone y Rust ejecuta: este módulo solo transporta mensajes y
//! devuelve texto. La validación del plan corresponde a fases posteriores.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use thiserror::Error;

use super::messages::ChatMessage;

/// Futuro devuelto por [`LlmProvider::complete`].
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Solicitud enviada al proveedor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmRequest {
    pub messages: Vec<ChatMessage>,
}

impl LlmRequest {
    pub fn new(messages: Vec<ChatMessage>) -> Self {
        Self { messages }
    }
}

/// Respuesta de texto del proveedor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmResponse {
    /// Texto devuelto por el modelo (puede incluir bloques de código).
    pub content: String,
    /// Modelo que respondió realmente (puede ser un modelo de respaldo).
    pub model: String,
    /// Consumo de tokens si el proveedor lo informa.
    pub usage: Option<Usage>,
}

/// Consumo de tokens informado por el proveedor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Usage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
}

/// Proveedor de IA intercambiable.
///
/// El futuro es `Send` para poder usar el proveedor desde el runtime de tokio.
pub trait LlmProvider: fmt::Debug + Send + Sync {
    /// Nombre del proveedor tal como aparece en la configuración.
    fn name(&self) -> &str;

    /// Modelos en orden de preferencia (principal y respaldos).
    fn models(&self) -> &[String];

    /// Envía la conversación y devuelve la respuesta de texto del modelo.
    fn complete<'a>(
        &'a self,
        request: &'a LlmRequest,
    ) -> BoxFuture<'a, Result<LlmResponse, ProviderError>>;
}

/// Errores de configuración, transporte y respuesta de un proveedor.
#[derive(Debug, Error)]
pub enum ProviderError {
    #[error(
        "no hay clave de API para el proveedor '{provider}': define la variable de entorno {env}"
    )]
    MissingApiKey { provider: String, env: &'static str },

    #[error("proveedor de IA no soportado: '{provider}'. {details}")]
    UnsupportedProvider { provider: String, details: String },

    #[error("configuración de IA inválida: {0}")]
    InvalidConfig(String),

    #[error("no se pudo crear el cliente HTTP para el proveedor '{provider}': {source}")]
    ClientBuild {
        provider: String,
        #[source]
        source: reqwest::Error,
    },

    #[error("error de red al llamar a {provider} con el modelo '{model}': {source}")]
    Transport {
        provider: String,
        model: String,
        #[source]
        source: reqwest::Error,
    },

    #[error("{provider} limitó la solicitud (HTTP 429) para el modelo '{model}': {message}")]
    RateLimited {
        provider: String,
        model: String,
        message: String,
        retry_after: Option<Duration>,
    },

    #[error("{provider} devolvió un error HTTP {status} para el modelo '{model}': {message}")]
    Http {
        provider: String,
        model: String,
        status: u16,
        message: String,
    },

    #[error("{provider} devolvió una respuesta inesperada para el modelo '{model}': {message}")]
    InvalidResponse {
        provider: String,
        model: String,
        message: String,
    },

    #[error("todos los modelos configurados fallaron en {provider}: {last_error}")]
    AllModelsFailed {
        provider: String,
        #[source]
        last_error: Box<ProviderError>,
    },
}

impl ProviderError {
    /// Indica si tiene sentido reintentar después de una espera.
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Transport { .. } | Self::RateLimited { .. } => true,
            Self::Http { status, .. } => *status >= 500,
            _ => false,
        }
    }

    /// Tiempo pedido por el proveedor (cabecera `Retry-After`), si lo hay.
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::RateLimited { retry_after, .. } => *retry_after,
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn retryable(error: ProviderError) -> bool {
        error.is_retryable()
    }

    #[test]
    fn rate_limits_and_network_errors_are_retryable() {
        assert!(retryable(ProviderError::RateLimited {
            provider: "openrouter".into(),
            model: "modelo".into(),
            message: "límite".into(),
            retry_after: Some(Duration::from_secs(2)),
        }));
        assert!(retryable(ProviderError::Http {
            provider: "openrouter".into(),
            model: "modelo".into(),
            status: 503,
            message: "no disponible".into(),
        }));
        assert!(!retryable(ProviderError::Http {
            provider: "openrouter".into(),
            model: "modelo".into(),
            status: 400,
            message: "solicitud inválida".into(),
        }));
    }

    #[test]
    fn retry_after_is_only_exposed_for_rate_limits() {
        let error = ProviderError::RateLimited {
            provider: "openrouter".into(),
            model: "modelo".into(),
            message: "límite".into(),
            retry_after: Some(Duration::from_secs(3)),
        };

        assert_eq!(error.retry_after(), Some(Duration::from_secs(3)));
    }
}
