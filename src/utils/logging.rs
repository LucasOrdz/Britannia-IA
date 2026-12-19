use anyhow::Context;
use tracing_subscriber::EnvFilter;

use crate::config::{LogFormat, LoggingSettings};

/// Inicializa `tracing` con el nivel y el formato de la configuración.
///
/// Si `RUST_LOG` está definida y no vacía, tiene prioridad sobre `logging.level`.
pub fn init_logging(settings: &LoggingSettings) -> anyhow::Result<()> {
    let filter = match std::env::var("RUST_LOG") {
        Ok(value) if !value.trim().is_empty() => {
            EnvFilter::try_new(value).context("RUST_LOG no es un filtro de log válido")?
        }
        _ => EnvFilter::try_new(settings.level.trim())
            .context("logging.level no es un nivel de log válido")?,
    };

    let result = match settings.format {
        LogFormat::Pretty => tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_target(false)
            .try_init(),
        LogFormat::Json => tracing_subscriber::fmt()
            .json()
            .with_env_filter(filter)
            .with_target(false)
            .try_init(),
    };

    result.map_err(|error| anyhow::anyhow!("no se pudo inicializar el logging: {error}"))
}
