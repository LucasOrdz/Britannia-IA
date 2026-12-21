use anyhow::Context;
use tracing::{info, warn};

use britannia_ai::ai::build_provider;
use britannia_ai::config::{Secrets, Settings};
use britannia_ai::utils::logging::init_logging;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Si no existe un archivo .env se continúa con el entorno del proceso.
    match dotenvy::dotenv() {
        Ok(_) | Err(dotenvy::Error::Io(_)) => {}
        Err(error) => eprintln!("Aviso: no se pudo interpretar el archivo .env: {error}"),
    }

    let (settings, config_path) = Settings::load().context("no se pudo cargar la configuración")?;

    init_logging(&settings.logging).context("no se pudo inicializar el logging")?;

    info!(
        app = %settings.app.name,
        environment = ?settings.app.environment,
        config = %config_path.display(),
        ai_provider = %settings.ai.provider,
        ai_model = %settings.ai.model,
        "Britannia AI: configuración cargada"
    );

    let secrets = Secrets::from_env();

    // Valida la configuración de IA y la presencia de la clave al arrancar.
    // Todavía no se hacen llamadas al modelo: eso llega con `/organize` (Fase 4).
    let ai = match build_provider(&settings.ai, &secrets) {
        Ok(provider) => {
            info!(
                provider = provider.name(),
                models = ?provider.models(),
                "proveedor de IA configurado (sin llamadas automáticas todavía)"
            );
            Some(provider)
        }
        Err(error) => {
            warn!("proveedor de IA no disponible: {error}");
            None
        }
    };

    let Some(token) = secrets.discord_token() else {
        warn!(
            "DISCORD_TOKEN no está definido; el bot no puede conectarse a Discord (ver .env.example)"
        );
        return Ok(());
    };

    // Base de datos SQLite: crea el archivo/directorios si faltan y aplica el
    // esquema idempotente antes de conectar con Discord.
    let db = britannia_ai::database::init_pool(&settings.database.url)
        .await
        .context("no se pudo inicializar la base de datos SQLite")?;
    info!("base de datos SQLite lista");

    info!("DISCORD_TOKEN detectado (valor oculto); conectando a Discord");
    britannia_ai::bot::run(settings, token, ai, db)
        .await
        .context("no se pudo ejecutar el bot de Discord")?;

    Ok(())
}
