//! Manejo central de eventos e interacciones del framework de comandos.

use poise::serenity_prelude::{FullEvent, Interaction};
use tracing::error;

use crate::bot::{BotData, Error};

/// Punto de entrada de eventos no gestionados por poise (botones de planes).
pub fn handle_event<'a>(
    framework: poise::FrameworkContext<'a, BotData, Error>,
    event: &'a FullEvent,
) -> poise::BoxFuture<'a, Result<(), Error>> {
    Box::pin(async move {
        if let FullEvent::InteractionCreate {
            interaction: Interaction::Component(component),
        } = event
            && let Err(error) =
                crate::bot::interactions::handle_component(framework, component).await
        {
            error!(%error, "error al manejar una interacción de botón");
        }
        Ok(())
    })
}

/// Traduce los errores de poise a logs y respuestas claras en español.
pub async fn on_error(error: poise::FrameworkError<'_, BotData, Error>) {
    match error {
        poise::FrameworkError::Setup { error, .. } => {
            error!(%error, "fallo al preparar el bot de Discord");
        }
        poise::FrameworkError::Command { error, ctx, .. } => {
            error!(
                command = %ctx.command().qualified_name,
                %error,
                "error inesperado al ejecutar un comando"
            );
            let _ = ctx
                .send(
                    poise::CreateReply::default()
                        .content("Ocurrió un error inesperado al ejecutar el comando. Inténtalo de nuevo.")
                        .ephemeral(true),
                )
                .await;
        }
        poise::FrameworkError::CommandPanic { ctx, payload, .. } => {
            error!(
                command = %ctx.command().qualified_name,
                payload = ?payload,
                "panic al ejecutar un comando"
            );
            let _ = ctx
                .send(
                    poise::CreateReply::default()
                        .content("Ocurrió un error interno al ejecutar el comando.")
                        .ephemeral(true),
                )
                .await;
        }
        poise::FrameworkError::GuildOnly { ctx, .. } => {
            let _ = ctx
                .send(
                    poise::CreateReply::default()
                        .content("Este comando solo se puede usar dentro de un servidor.")
                        .ephemeral(true),
                )
                .await;
        }
        poise::FrameworkError::MissingUserPermissions {
            missing_permissions,
            ctx,
            ..
        } => {
            let missing = missing_permissions
                .map(|permissions| format!(" Faltan: {permissions:?}."))
                .unwrap_or_default();
            let _ = ctx
                .send(
                    poise::CreateReply::default()
                        .content(format!(
                            "No tienes permisos suficientes para usar este comando.{missing}"
                        ))
                        .ephemeral(true),
                )
                .await;
        }
        other => {
            if let Err(error) = poise::builtins::on_error(other).await {
                error!(%error, "error al manejar un error del framework");
            }
        }
    }
}
