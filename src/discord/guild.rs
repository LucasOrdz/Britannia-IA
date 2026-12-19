//! Instantánea del servidor leída desde la caché de serenity.

use poise::serenity_prelude as serenity;

use crate::discord::channels::{ChannelInfo, from_guild_channel};

/// Copia inmutable de la estructura del servidor, sin conexión a Discord.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildSnapshot {
    pub id: u64,
    pub name: String,
    pub owner_id: u64,
    pub role_count: usize,
    pub channels: Vec<ChannelInfo>,
}

impl GuildSnapshot {
    /// Construye la instantánea a partir de un `Guild` de serenity.
    ///
    /// Solo usa datos que llegan con el intent `GUILDS`: canales, categorías,
    /// posiciones, permisos y roles. No lee mensajes ni miembros.
    pub fn from_guild(guild: &serenity::Guild) -> Self {
        let mut channels: Vec<ChannelInfo> =
            guild.channels.values().map(from_guild_channel).collect();

        channels.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.id.cmp(&b.id)));

        Self {
            id: guild.id.get(),
            name: guild.name.clone(),
            owner_id: guild.owner_id.get(),
            role_count: guild.roles.len(),
            channels,
        }
    }

    /// Número total de canales, sin contar las categorías.
    pub fn channel_count(&self) -> usize {
        self.channels
            .iter()
            .filter(|channel| channel.kind != crate::discord::channels::ChannelKind::Category)
            .count()
    }

    /// Número de categorías.
    pub fn category_count(&self) -> usize {
        self.channels
            .iter()
            .filter(|channel| channel.kind == crate::discord::channels::ChannelKind::Category)
            .count()
    }
}
