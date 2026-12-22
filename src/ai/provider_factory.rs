//! Construye el proveedor de IA a partir de la configuración y los secretos.
//!
//! Las claves se leen exclusivamente de variables de entorno; los modelos
//! (principal y respaldos) salen de `config/default.toml`.

use std::sync::Arc;
use std::time::Duration;

use crate::config::{
    AiSettings, GEMINI_API_KEY_ENV, NVIDIA_API_KEY_ENV, OPENROUTER_API_KEY_ENV, Secrets,
};

use super::openai_compatible::{OpenAiCompatibleConfig, OpenAiCompatibleProvider};
use super::provider::{LlmProvider, ProviderError};

/// Proveedores soportados. Gemini usa su endpoint compatible con OpenAI.
pub const SUPPORTED_PROVIDERS: [&str; 3] = ["openrouter", "nvidia", "gemini"];

const OPENROUTER_BASE_URL: &str = "https://openrouter.ai/api/v1";
const NVIDIA_BASE_URL: &str = "https://integrate.api.nvidia.com/v1";
const GEMINI_OPENAI_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta/openai";

/// Crea el proveedor configurado en `[ai]`.
///
/// Devuelve un error claro si falta la clave de API, si el proveedor no está
/// soportado o si la configuración no permite construir el cliente.
pub fn build_provider(
    settings: &AiSettings,
    secrets: &Secrets,
) -> Result<Arc<dyn LlmProvider>, ProviderError> {
    let provider = settings.provider.trim().to_ascii_lowercase();

    match provider.as_str() {
        "openrouter" => {
            let api_key = secrets
                .openrouter_api_key()
                .ok_or_else(|| missing_api_key("openrouter", OPENROUTER_API_KEY_ENV))?;
            build_openai_compatible("openrouter", OPENROUTER_BASE_URL, api_key, settings)
        }
        "nvidia" => {
            let api_key = secrets
                .nvidia_api_key()
                .ok_or_else(|| missing_api_key("nvidia", NVIDIA_API_KEY_ENV))?;
            build_openai_compatible("nvidia", NVIDIA_BASE_URL, api_key, settings)
        }
        "gemini" => {
            let api_key = secrets
                .gemini_api_key()
                .ok_or_else(|| missing_api_key("gemini", GEMINI_API_KEY_ENV))?;
            build_openai_compatible("gemini", GEMINI_OPENAI_BASE_URL, api_key, settings)
        }
        other => Err(ProviderError::UnsupportedProvider {
            provider: other.to_string(),
            details: format!(
                "Proveedores disponibles: {}.",
                SUPPORTED_PROVIDERS.join(", ")
            ),
        }),
    }
}

fn build_openai_compatible(
    provider_name: &str,
    base_url: &str,
    api_key: &str,
    settings: &AiSettings,
) -> Result<Arc<dyn LlmProvider>, ProviderError> {
    if settings.max_tokens == 0 {
        return Err(ProviderError::InvalidConfig(
            "ai.max_tokens debe ser mayor que 0".to_string(),
        ));
    }
    if settings.timeout_seconds == 0 {
        return Err(ProviderError::InvalidConfig(
            "ai.timeout_seconds debe ser mayor que 0".to_string(),
        ));
    }

    let config = OpenAiCompatibleConfig {
        provider_name: provider_name.to_string(),
        base_url: base_url.to_string(),
        api_key: api_key.to_string(),
        models: model_list(settings),
        max_tokens: settings.max_tokens,
        timeout: Duration::from_secs(settings.timeout_seconds),
    };

    let provider = OpenAiCompatibleProvider::new(config)?;
    Ok(Arc::new(provider))
}

/// Modelo principal seguido de los respaldos, sin vacíos ni duplicados.
fn model_list(settings: &AiSettings) -> Vec<String> {
    let mut models: Vec<String> = Vec::new();

    for model in std::iter::once(&settings.model).chain(settings.fallback_models.iter()) {
        let model = model.trim();
        if !model.is_empty() && !models.iter().any(|existing| existing == model) {
            models.push(model.to_string());
        }
    }

    models
}

fn missing_api_key(provider: &str, env: &'static str) -> ProviderError {
    ProviderError::MissingApiKey {
        provider: provider.to_string(),
        env,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(provider: &str, model: &str, fallbacks: &[&str]) -> AiSettings {
        AiSettings {
            provider: provider.to_string(),
            model: model.to_string(),
            fallback_models: fallbacks.iter().map(|model| model.to_string()).collect(),
            max_tokens: 512,
            timeout_seconds: 15,
        }
    }

    fn secrets(pairs: &[(&str, &str)]) -> Secrets {
        Secrets::from_vars(|name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        })
    }

    #[test]
    fn builds_openrouter_with_configured_models_and_dedupes_fallbacks() {
        let secrets = secrets(&[(OPENROUTER_API_KEY_ENV, "sk-or-test")]);

        let provider = build_provider(
            &settings(
                "openrouter",
                "modelo/a",
                &["modelo/b", "modelo/a", "modelo/b"],
            ),
            &secrets,
        )
        .expect("construye");

        assert_eq!(provider.name(), "openrouter");
        assert_eq!(provider.models(), &["modelo/a", "modelo/b"]);
        assert!(!format!("{provider:?}").contains("sk-or-test"));
    }

    #[test]
    fn builds_nvidia_with_its_own_key() {
        let secrets = secrets(&[(NVIDIA_API_KEY_ENV, "nvapi-test")]);

        let provider =
            build_provider(&settings("nvidia", "meta/llama", &[]), &secrets).expect("construye");

        assert_eq!(provider.name(), "nvidia");
        assert_eq!(provider.models(), &["meta/llama"]);
    }

    #[test]
    fn provider_name_is_case_insensitive() {
        let secrets = secrets(&[(OPENROUTER_API_KEY_ENV, "sk-or-test")]);

        let provider =
            build_provider(&settings("OpenRouter", "modelo", &[]), &secrets).expect("construye");

        assert_eq!(provider.name(), "openrouter");
    }

    #[test]
    fn reports_a_missing_key_with_the_env_var_name() {
        let secrets = secrets(&[]);

        let error = build_provider(&settings("openrouter", "modelo", &[]), &secrets)
            .expect_err("sin clave");

        assert!(matches!(error, ProviderError::MissingApiKey { .. }));
        assert!(error.to_string().contains("OPENROUTER_API_KEY"));
        assert!(!error.to_string().contains("sk-"));
    }

    #[test]
    fn builds_gemini_with_its_own_key() {
        let secrets = secrets(&[(GEMINI_API_KEY_ENV, "gemini-test")]);

        let provider = build_provider(
            &settings(
                "gemini",
                "gemini-3.5-flash-lite",
                &["gemini-flash-lite-latest"],
            ),
            &secrets,
        )
        .expect("construye");

        assert_eq!(provider.name(), "gemini");
        assert_eq!(
            provider.models(),
            &["gemini-3.5-flash-lite", "gemini-flash-lite-latest"]
        );
        assert!(!format!("{provider:?}").contains("gemini-test"));
    }

    #[test]
    fn gemini_reports_the_expected_env_var_when_key_is_missing() {
        let secrets = secrets(&[]);

        let error = build_provider(&settings("gemini", "gemini-3.5-flash-lite", &[]), &secrets)
            .expect_err("sin clave");

        assert!(matches!(error, ProviderError::MissingApiKey { .. }));
        assert!(error.to_string().contains("GEMINI_API_KEY"));
    }

    #[test]
    fn unknown_provider_lists_the_available_ones() {
        let secrets = secrets(&[]);

        let error =
            build_provider(&settings("otro", "modelo", &[]), &secrets).expect_err("desconocido");

        assert!(error.to_string().contains("openrouter"));
        assert!(error.to_string().contains("nvidia"));
        assert!(error.to_string().contains("gemini"));
    }
}
