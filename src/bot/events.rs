//! Manejo central de errores del framework de comandos.

use tracing::error;

use crate::bot::{BotData, Error};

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
