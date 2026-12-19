//! Verificación de permisos de usuario para los slash commands.

use poise::serenity_prelude as serenity;

use crate::bot::Context;
use crate::discord::permissions::{ANALYZE_REQUIRED, describe, satisfies};

/// Resultado de comprobar si el autor puede usar un comando.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermissionOutcome {
    Allowed,
    /// El comando se invocó fuera de un servidor.
    OutsideGuild,
    /// El servidor no está en la caché del bot.
    GuildUnavailable,
    /// No se pudo obtener el miembro que invocó el comando.
    MemberUnavailable,
    /// Faltan permisos; incluye el nombre legible del permiso requerido.
    Denied {
        missing: String,
    },
}

impl PermissionOutcome {
    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allowed)
    }

    /// Mensaje en español para responder al usuario cuando no está permitido.
    pub fn denial_message(&self, command: &str) -> Option<String> {
        match self {
            Self::Allowed => None,
            Self::OutsideGuild => Some(format!(
                "El comando `/{command}` solo se puede usar dentro de un servidor."
            )),
            Self::GuildUnavailable => Some(
                "No pude leer este servidor desde la caché del bot. Inténtalo de nuevo en unos segundos."
                    .to_string(),
            ),
            Self::MemberUnavailable => Some(
                "No pude comprobar tus permisos en este servidor. Inténtalo de nuevo en unos segundos."
                    .to_string(),
            ),
            Self::Denied { missing } => Some(format!(
                "No tienes permiso para usar `/{command}`. Necesitas el permiso **{missing}** (o **Administrador**)."
            )),
        }
    }
}

/// Comprueba que el autor de `/analyze` tenga `Gestionar servidor` o
/// `Administrador` (el dueño del servidor también pasa).
pub async fn check_analyze(ctx: Context<'_>) -> PermissionOutcome {
    check_guild_permission(ctx, ANALYZE_REQUIRED).await
}

/// Comprueba un permiso a nivel de servidor para el autor del comando.
pub async fn check_guild_permission(
    ctx: Context<'_>,
    required: serenity::Permissions,
) -> PermissionOutcome {
    let guild_id = match ctx.guild_id() {
        Some(guild_id) => guild_id,
        None => return PermissionOutcome::OutsideGuild,
    };

    let member = match ctx.author_member().await {
        Some(member) => member.into_owned(),
        None => return PermissionOutcome::MemberUnavailable,
    };

    let Some(guild) = guild_id.to_guild_cached(ctx.serenity_context()) else {
        return PermissionOutcome::GuildUnavailable;
    };

    let permissions = guild.member_permissions(&member);
    if satisfies(permissions, required) {
        PermissionOutcome::Allowed
    } else {
        PermissionOutcome::Denied {
            missing: describe(required),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denial_messages_are_in_spanish_and_mention_the_command() {
        assert!(
            PermissionOutcome::Allowed
                .denial_message("analyze")
                .is_none()
        );

        let denied = PermissionOutcome::Denied {
            missing: "Gestionar servidor".to_string(),
        };
        let message = denied.denial_message("analyze").unwrap();
        assert!(message.contains("/analyze"));
        assert!(message.contains("Gestionar servidor"));

        let outside = PermissionOutcome::OutsideGuild
            .denial_message("status")
            .unwrap();
        assert!(outside.contains("/status"));
        assert!(outside.contains("servidor"));

        assert!(!PermissionOutcome::GuildUnavailable.is_allowed());
    }
}
