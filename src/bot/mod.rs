//! Conexión con Discord, slash commands y estado del bot.

pub mod commands;
pub mod events;
pub mod execution;
pub mod interactions;
pub mod permissions;

use std::sync::Arc;
use std::time::Instant;

use anyhow::Context as _;
use poise::serenity_prelude as serenity;
use serenity::{ClientBuilder, CreateAllowedMentions, GatewayIntents, GuildId};
use sqlx::SqlitePool;
use tracing::{info, warn};

use crate::ai::LlmProvider;
use crate::config::Settings;

/// Error común de los comandos de poise.
pub type Error = Box<dyn std::error::Error + Send + Sync>;
/// Contexto que reciben los comandos.
pub type Context<'a> = poise::Context<'a, BotData, Error>;

/// Datos compartidos entre invocaciones de comandos.
#[derive(Debug)]
pub struct BotData {
    pub settings: Settings,
    pub started_at: Instant,
    /// Proveedor de IA listo para usarse en fases posteriores.
    pub ai: Option<Arc<dyn LlmProvider>>,
    /// Pool de SQLite donde se persisten los planes por servidor.
    pub db: SqlitePool,
}

/// Conecta el bot a Discord usando únicamente el intent `GUILDS`.
///
/// Con ese intent basta para leer categorías, canales, posiciones, permisos y
/// roles. No se piden intents privilegiados (`MESSAGE_CONTENT` o
/// `GUILD_MEMBERS`).
pub async fn run(
    settings: Settings,
    token: &str,
    ai: Option<Arc<dyn LlmProvider>>,
    db: SqlitePool,
) -> anyhow::Result<()> {
    let guild_id = settings.discord.guild_id;
    let intents = GatewayIntents::GUILDS;

    let options = poise::FrameworkOptions {
        commands: vec![
            commands::status(),
            commands::analyze(),
            commands::organize(),
            commands::plan(),
            commands::approve(),
            commands::cancel(),
        ],
        event_handler: events::handle_event,
        on_error: |error| Box::pin(events::on_error(error)),
        // Los mensajes del bot nunca deben mencionar a @everyone, roles ni usuarios.
        allowed_mentions: Some(
            CreateAllowedMentions::new()
                .everyone(false)
                .all_roles(false)
                .all_users(false),
        ),
        ..Default::default()
    };

    let framework = poise::Framework::builder()
        .options(options)
        .setup(move |ctx, ready, framework| {
            Box::pin(async move {
                let registered_commands = &framework.options().commands;
                match guild_id {
                    Some(id) => {
                        let id = GuildId::new(id);
                        poise::builtins::register_in_guild(ctx, registered_commands, id).await?;
                        info!(
                            guild_id = id.get(),
                            "slash commands registrados en el servidor de pruebas"
                        );

                        // Al registrar solo en el servidor de pruebas, se borran
                        // los comandos globales para evitar duplicados en Discord.
                        serenity::Command::set_global_commands(&ctx.http, Vec::new())
                            .await
                            .context(
                                "no se pudieron limpiar los slash commands globales de Discord",
                            )?;
                        info!(
                            "slash commands globales anteriores eliminados (solo quedan los del servidor de pruebas)"
                        );
                    }
                    None => {
                        poise::builtins::register_globally(ctx, registered_commands).await?;
                        info!(
                            "slash commands registrados globalmente (Discord puede tardar en mostrarlos)"
                        );
                    }
                }

                info!(bot = %ready.user.name, bot_id = ready.user.id.get(), "conectado a Discord");

                Ok(BotData {
                    settings,
                    started_at: Instant::now(),
                    ai,
                    db,
                })
            })
        })
        .build();

    let mut client = ClientBuilder::new(token, intents)
        .framework(framework)
        .await
        .context("no se pudo crear el cliente de Discord (revisa DISCORD_TOKEN y la conexión)")?;

    warn!("cliente de Discord iniciado; esperando eventos");
    client
        .start()
        .await
        .context("el cliente de Discord se detuvo con un error")?;

    Ok(())
}
