use std::path::PathBuf;

use thiserror::Error;

/// Errores al cargar o validar la configuración del proyecto.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("no se pudo leer el archivo de configuración '{path}': {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("TOML inválido en '{path}': {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },

    #[error("configuración inválida: {0}")]
    Validation(String),
}
