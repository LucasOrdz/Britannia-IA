use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::utils::errors::ConfigError;

/// Variable de entorno con una ruta alternativa al archivo de configuración TOML.
pub const CONFIG_PATH_ENV: &str = "BRITANNIA_CONFIG";
/// Ruta por defecto del archivo de configuración (relativa al directorio de trabajo).
pub const DEFAULT_CONFIG_PATH: &str = "config/default.toml";
/// Token del bot de Discord. Solo se lee de variables de entorno.
pub const DISCORD_TOKEN_ENV: &str = "DISCORD_TOKEN";
/// Clave de la API de OpenRouter. Solo se lee de variables de entorno.
pub const OPENROUTER_API_KEY_ENV: &str = "OPENROUTER_API_KEY";
/// Clave de la API de NVIDIA NIM. Solo se lee de variables de entorno.
pub const NVIDIA_API_KEY_ENV: &str = "NVIDIA_API_KEY";
/// Clave de la API de Gemini. Solo se lee de variables de entorno (Fase 11).
pub const GEMINI_API_KEY_ENV: &str = "GEMINI_API_KEY";

const VALID_LOG_LEVELS: [&str; 5] = ["error", "warn", "info", "debug", "trace"];
const MAX_TOKENS_LIMIT: u32 = 32_768;
const TIMEOUT_SECONDS_LIMIT: u64 = 600;

/// Entorno de ejecución declarado en la configuración.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
    Development,
    Testing,
    Production,
}

/// Formato de salida de los logs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    Pretty,
    Json,
}

/// Configuración completa no secreta, leída desde TOML.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub app: AppSettings,
    #[serde(default)]
    pub discord: DiscordSettings,
    pub ai: AiSettings,
    pub database: DatabaseSettings,
    pub logging: LoggingSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppSettings {
    pub name: String,
    pub environment: Environment,
}

/// Configuración no secreta de Discord.
///
/// El token nunca va aquí: se lee de `DISCORD_TOKEN`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscordSettings {
    /// Si se indica, los slash commands se registran solo en ese servidor
    /// (disponibles al instante, útil para pruebas). Si se omite, se
    /// registran globalmente.
    #[serde(default)]
    pub guild_id: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiSettings {
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub fallback_models: Vec<String>,
    pub max_tokens: u32,
    pub timeout_seconds: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseSettings {
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoggingSettings {
    pub level: String,
    pub format: LogFormat,
}

/// Ruta del archivo de configuración a cargar.
///
/// Usa `BRITANNIA_CONFIG` si está definida y no vacía; si no, `config/default.toml`.
pub fn config_path() -> PathBuf {
    std::env::var_os(CONFIG_PATH_ENV)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG_PATH))
}

impl Settings {
    /// Carga la configuración desde la ruta resuelta por [`config_path`].
    ///
    /// Devuelve la configuración y la ruta usada, útil para los logs de arranque.
    pub fn load() -> Result<(Self, PathBuf), ConfigError> {
        let path = config_path();
        let settings = Self::load_from_path(&path)?;
        Ok((settings, path))
    }

    /// Lee, parsea y valida el archivo TOML indicado.
    pub fn load_from_path(path: &Path) -> Result<Self, ConfigError> {
        let raw = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_path_buf(),
            source,
        })?;

        let settings: Self = toml::from_str(&raw).map_err(|source| ConfigError::Parse {
            path: path.to_path_buf(),
            source,
        })?;

        settings.validate()?;
        Ok(settings)
    }

    /// Comprueba que los valores tengan sentido antes de arrancar.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let mut problems: Vec<String> = Vec::new();

        if self.app.name.trim().is_empty() {
            problems.push("app.name no puede estar vacío".to_string());
        }

        if self.discord.guild_id == Some(0) {
            problems.push("discord.guild_id debe ser mayor que 0 si se indica".to_string());
        }

        if self.ai.provider.trim().is_empty() {
            problems.push("ai.provider no puede estar vacío".to_string());
        }
        if self.ai.model.trim().is_empty() {
            problems.push("ai.model no puede estar vacío".to_string());
        }
        if self
            .ai
            .fallback_models
            .iter()
            .any(|model| model.trim().is_empty())
        {
            problems.push("ai.fallback_models no puede contener modelos vacíos".to_string());
        }
        if self.ai.max_tokens == 0 || self.ai.max_tokens > MAX_TOKENS_LIMIT {
            problems.push(format!(
                "ai.max_tokens debe estar entre 1 y {MAX_TOKENS_LIMIT}"
            ));
        }
        if self.ai.timeout_seconds == 0 || self.ai.timeout_seconds > TIMEOUT_SECONDS_LIMIT {
            problems.push(format!(
                "ai.timeout_seconds debe estar entre 1 y {TIMEOUT_SECONDS_LIMIT}"
            ));
        }

        if self.database.url.trim().is_empty() {
            problems.push("database.url no puede estar vacío".to_string());
        }

        let level = self.logging.level.trim().to_ascii_lowercase();
        if !VALID_LOG_LEVELS.contains(&level.as_str()) {
            problems.push(format!(
                "logging.level debe ser uno de: {}",
                VALID_LOG_LEVELS.join(", ")
            ));
        }

        if problems.is_empty() {
            Ok(())
        } else {
            Err(ConfigError::Validation(problems.join("; ")))
        }
    }
}

/// Secretos leídos exclusivamente de variables de entorno.
///
/// El `Debug` está redactado a propósito para que nunca aparezcan en logs.
#[derive(Clone, Default)]
pub struct Secrets {
    discord_token: Option<String>,
    openrouter_api_key: Option<String>,
    nvidia_api_key: Option<String>,
    gemini_api_key: Option<String>,
}

impl Secrets {
    /// Lee los secretos del entorno del proceso.
    pub fn from_env() -> Self {
        Self::from_vars(|name| std::env::var(name).ok())
    }

    pub(crate) fn from_vars(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let read = |name: &str| {
            lookup(name)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };

        Self {
            discord_token: read(DISCORD_TOKEN_ENV),
            openrouter_api_key: read(OPENROUTER_API_KEY_ENV),
            nvidia_api_key: read(NVIDIA_API_KEY_ENV),
            gemini_api_key: read(GEMINI_API_KEY_ENV),
        }
    }

    pub fn discord_token(&self) -> Option<&str> {
        self.discord_token.as_deref()
    }

    pub fn openrouter_api_key(&self) -> Option<&str> {
        self.openrouter_api_key.as_deref()
    }

    pub fn nvidia_api_key(&self) -> Option<&str> {
        self.nvidia_api_key.as_deref()
    }

    pub fn gemini_api_key(&self) -> Option<&str> {
        self.gemini_api_key.as_deref()
    }
}

impl fmt::Debug for Secrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown = |value: &Option<String>| {
            if value.is_some() {
                "***"
            } else {
                "no definido"
            }
        };

        f.debug_struct("Secrets")
            .field("discord_token", &shown(&self.discord_token))
            .field("openrouter_api_key", &shown(&self.openrouter_api_key))
            .field("nvidia_api_key", &shown(&self.nvidia_api_key))
            .field("gemini_api_key", &shown(&self.gemini_api_key))
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secrets_from(pairs: &[(&str, &str)]) -> Secrets {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        Secrets::from_vars(|name| {
            pairs
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        })
    }

    #[test]
    fn secrets_reads_trimmed_values_and_ignores_empty_ones() {
        let secrets = secrets_from(&[
            (DISCORD_TOKEN_ENV, "  token-123  "),
            (OPENROUTER_API_KEY_ENV, "   "),
            (NVIDIA_API_KEY_ENV, " nvapi-123 "),
            (GEMINI_API_KEY_ENV, ""),
        ]);

        assert_eq!(secrets.discord_token(), Some("token-123"));
        assert_eq!(secrets.openrouter_api_key(), None);
        assert_eq!(secrets.nvidia_api_key(), Some("nvapi-123"));
        assert_eq!(secrets.gemini_api_key(), None);
    }

    #[test]
    fn secrets_debug_never_exposes_values() {
        let secrets = secrets_from(&[
            (DISCORD_TOKEN_ENV, "super-secret"),
            (OPENROUTER_API_KEY_ENV, "sk-secret"),
            (NVIDIA_API_KEY_ENV, "nvapi-secret"),
            (GEMINI_API_KEY_ENV, "gemini-secret"),
        ]);
        let rendered = format!("{secrets:?}");

        assert!(!rendered.contains("super-secret"));
        assert!(!rendered.contains("sk-secret"));
        assert!(!rendered.contains("nvapi-secret"));
        assert!(!rendered.contains("gemini-secret"));
        assert!(rendered.contains("***"));
    }
}
