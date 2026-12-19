//! Categorías del servidor derivadas de la instantánea de canales.

use crate::discord::channels::{ChannelInfo, ChannelKind};

/// Datos mínimos de una categoría.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryInfo {
    pub id: u64,
    pub name: String,
    pub position: u16,
}

impl CategoryInfo {
    /// Devuelve la categoría si el canal es de tipo `Category`.
    pub fn from_channel(channel: &ChannelInfo) -> Option<Self> {
        (channel.kind == ChannelKind::Category).then(|| Self {
            id: channel.id,
            name: channel.name.clone(),
            position: channel.position,
        })
    }
}
