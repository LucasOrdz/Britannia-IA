//! Representación propia de los canales leídos desde Discord.

use poise::serenity_prelude as serenity;
use serenity::{ChannelType, GuildChannel, PermissionOverwrite, PermissionOverwriteType};

/// Tipo de canal relevante para el análisis.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    Text,
    News,
    Voice,
    Stage,
    Forum,
    Category,
    Thread,
    Other,
}

impl ChannelKind {
    pub fn from_channel_type(kind: ChannelType) -> Self {
        match kind {
            ChannelType::Text => Self::Text,
            ChannelType::News => Self::News,
            ChannelType::Voice => Self::Voice,
            ChannelType::Stage => Self::Stage,
            ChannelType::Forum => Self::Forum,
            ChannelType::Category => Self::Category,
            ChannelType::NewsThread | ChannelType::PublicThread | ChannelType::PrivateThread => {
                Self::Thread
            }
            _ => Self::Other,
        }
    }

    /// Etiqueta en español para mostrar al usuario.
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "texto",
            Self::News => "anuncios",
            Self::Voice => "voz",
            Self::Stage => "escenario",
            Self::Forum => "foro",
            Self::Category => "categoría",
            Self::Thread => "hilo",
            Self::Other => "otro",
        }
    }

    /// Canales que se cuentan como "de texto" en el resumen.
    pub fn is_text(self) -> bool {
        matches!(self, Self::Text | Self::News)
    }
}

/// Destinatario de una sobrescritura de permisos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OverwriteTarget {
    Role(u64),
    Member(u64),
}

/// Sobrescritura de permisos de un canal, con los bits crudos de Discord.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverwriteInfo {
    pub target: OverwriteTarget,
    pub allow: u64,
    pub deny: u64,
}

/// Datos de un canal (o categoría) del servidor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelInfo {
    pub id: u64,
    pub name: String,
    pub kind: ChannelKind,
    pub position: u16,
    pub parent_id: Option<u64>,
    pub topic: Option<String>,
    pub nsfw: bool,
    pub user_limit: Option<u32>,
    /// Último mensaje conocido del canal. `None` en canales de texto indica
    /// que Discord no registra mensajes en él (canal vacío o recién creado).
    pub last_message_id: Option<u64>,
    pub permission_overwrites: Vec<OverwriteInfo>,
}

impl ChannelInfo {
    /// Número de reglas de permisos propias del canal.
    pub fn overwrite_count(&self) -> usize {
        self.permission_overwrites.len()
    }
}

/// Convierte un `GuildChannel` de serenity en nuestra instantánea.
pub fn from_guild_channel(channel: &GuildChannel) -> ChannelInfo {
    let permission_overwrites = channel
        .permission_overwrites
        .iter()
        .filter_map(overwrite_from_serenity)
        .collect();

    ChannelInfo {
        id: channel.id.get(),
        name: channel.name.clone(),
        kind: ChannelKind::from_channel_type(channel.kind),
        position: channel.position,
        parent_id: channel.parent_id.map(|id| id.get()),
        topic: channel.topic.clone(),
        nsfw: channel.nsfw,
        user_limit: channel.user_limit,
        last_message_id: channel.last_message_id.map(|id| id.get()),
        permission_overwrites,
    }
}

fn overwrite_from_serenity(overwrite: &PermissionOverwrite) -> Option<OverwriteInfo> {
    let target = match overwrite.kind {
        PermissionOverwriteType::Role(id) => OverwriteTarget::Role(id.get()),
        PermissionOverwriteType::Member(id) => OverwriteTarget::Member(id.get()),
        _ => return None,
    };

    Some(OverwriteInfo {
        target,
        allow: overwrite.allow.bits(),
        deny: overwrite.deny.bits(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_types_map_to_kinds() {
        assert_eq!(
            ChannelKind::from_channel_type(ChannelType::Text),
            ChannelKind::Text
        );
        assert_eq!(
            ChannelKind::from_channel_type(ChannelType::Voice),
            ChannelKind::Voice
        );
        assert_eq!(
            ChannelKind::from_channel_type(ChannelType::Category),
            ChannelKind::Category
        );
        assert_eq!(
            ChannelKind::from_channel_type(ChannelType::PublicThread),
            ChannelKind::Thread
        );
        assert_eq!(
            ChannelKind::from_channel_type(ChannelType::Forum),
            ChannelKind::Forum
        );
    }

    #[test]
    fn only_text_and_news_count_as_text() {
        assert!(ChannelKind::Text.is_text());
        assert!(ChannelKind::News.is_text());
        assert!(!ChannelKind::Voice.is_text());
        assert!(!ChannelKind::Category.is_text());
    }
}
