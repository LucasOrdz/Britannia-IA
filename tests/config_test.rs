use std::path::PathBuf;

use britannia_ai::config::{Environment, LogFormat, Settings};
use britannia_ai::utils::errors::ConfigError;
use britannia_ai::utils::logging::init_logging;

fn default_config_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("config/default.toml")
}

fn temp_config(name: &str, contents: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "britannia_ai_test_{}_{}.toml",
        std::process::id(),
        name
    ));
    std::fs::write(&path, contents).expect("debe poder escribir el TOML temporal");
    path
}

#[test]
fn default_config_loads_and_is_valid() {
    let settings = Settings::load_from_path(&default_config_path())
        .expect("config/default.toml debe ser válido");

    assert_eq!(settings.app.name, "britannia-ai");
    assert_eq!(settings.app.environment, Environment::Development);
    assert_eq!(settings.ai.provider, "gemini");
    assert!(!settings.ai.model.is_empty());
    assert!(!settings.ai.fallback_models.is_empty());
    assert!(settings.ai.model.starts_with("gemini-"));
    assert_eq!(settings.ai.max_tokens, 1024);
    assert_eq!(settings.ai.timeout_seconds, 30);
    assert!(settings.database.url.starts_with("sqlite://"));
    assert_eq!(settings.logging.level, "info");
    assert_eq!(settings.logging.format, LogFormat::Pretty);
}

#[test]
fn missing_file_is_reported_with_path() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("config/no_existe.toml");
    let error = Settings::load_from_path(&path).expect_err("el archivo no existe");

    match error {
        ConfigError::Read { path: reported, .. } => assert_eq!(reported, path),
        other => panic!("se esperaba ConfigError::Read, llegó: {other:?}"),
    }
}

#[test]
fn invalid_toml_is_rejected() {
    let path = temp_config("invalid_syntax", "[app\nname = \"roto\"");
    let error = Settings::load_from_path(&path).expect_err("el TOML está roto");
    let _ = std::fs::remove_file(&path);

    assert!(matches!(error, ConfigError::Parse { .. }));
}

#[test]
fn unknown_field_is_rejected() {
    let path = temp_config(
        "unknown_field",
        r#"
[app]
name = "britannia-ai"
environment = "development"
campo_inventado = true

[ai]
provider = "openrouter"
model = "modelo"
max_tokens = 1024
timeout_seconds = 30

[database]
url = "sqlite://data/test.db"

[logging]
level = "info"
format = "pretty"
"#,
    );
    let error = Settings::load_from_path(&path).expect_err("el campo desconocido debe fallar");
    let _ = std::fs::remove_file(&path);

    assert!(matches!(error, ConfigError::Parse { .. }));
}

#[test]
fn invalid_values_are_rejected_with_details() {
    let path = temp_config(
        "invalid_values",
        r#"
[app]
name = "  "
environment = "development"

[ai]
provider = "openrouter"
model = "modelo"
fallback_models = ["ok", " "]
max_tokens = 0
timeout_seconds = 9999

[database]
url = ""

[logging]
level = "verbose"
format = "pretty"
"#,
    );
    let error = Settings::load_from_path(&path).expect_err("los valores inválidos deben fallar");
    let _ = std::fs::remove_file(&path);

    let ConfigError::Validation(message) = error else {
        panic!("se esperaba ConfigError::Validation, llegó: {error:?}");
    };
    for expected in [
        "app.name",
        "ai.fallback_models",
        "ai.max_tokens",
        "ai.timeout_seconds",
        "database.url",
        "logging.level",
    ] {
        assert!(
            message.contains(expected),
            "el mensaje de validación debe mencionar {expected}: {message}"
        );
    }
}

#[test]
fn json_log_format_is_accepted() {
    let path = temp_config(
        "json_logging",
        r#"
[app]
name = "britannia-ai"
environment = "production"

[ai]
provider = "openrouter"
model = "modelo"
fallback_models = ["respaldo-1", "respaldo-2"]
max_tokens = 2048
timeout_seconds = 60

[database]
url = "sqlite://data/prod.db"

[logging]
level = "debug"
format = "json"
"#,
    );
    let settings = Settings::load_from_path(&path).expect("la configuración debe ser válida");
    let _ = std::fs::remove_file(&path);

    assert_eq!(settings.app.environment, Environment::Production);
    assert_eq!(settings.logging.format, LogFormat::Json);
    assert_eq!(settings.logging.level, "debug");
    assert_eq!(settings.ai.fallback_models.len(), 2);
}

#[test]
fn init_logging_accepts_configured_level() {
    let settings = Settings::load_from_path(&default_config_path()).unwrap();

    // En pruebas de integración cada test es un proceso distinto,
    // así que inicializar el logging aquí no choca con otros tests.
    init_logging(&settings.logging)
        .expect("el logging debe inicializarse con la config por defecto");
}
