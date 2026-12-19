//! Agrupación de canales por categoría y posición.

use crate::discord::categories::CategoryInfo;
use crate::discord::channels::{ChannelInfo, ChannelKind};

/// Estructura del servidor: categorías ordenadas con sus canales y canales
/// sin categoría.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StructureSummary {
    pub categories: Vec<CategorySection>,
    pub uncategorized: Vec<ChannelInfo>,
}

/// Una categoría con los canales que cuelgan de ella.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategorySection {
    pub category: CategoryInfo,
    pub channels: Vec<ChannelInfo>,
}

impl StructureSummary {
    /// Construye la estructura a partir de la lista plana de canales.
    ///
    /// Las categorías y los canales se ordenan por posición (y luego por
    /// nombre e ID para que el resultado sea estable). Un canal cuyo
    /// `parent_id` no corresponde a ninguna categoría existente se trata
    /// como "sin categoría".
    pub fn from_channels(channels: &[ChannelInfo]) -> Self {
        let mut categories: Vec<CategoryInfo> = channels
            .iter()
            .filter_map(CategoryInfo::from_channel)
            .collect();
        categories.sort_by(|a, b| {
            a.position
                .cmp(&b.position)
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });

        let mut sections: Vec<CategorySection> = categories
            .into_iter()
            .map(|category| CategorySection {
                category,
                channels: Vec::new(),
            })
            .collect();

        let mut uncategorized = Vec::new();
        for channel in channels
            .iter()
            .filter(|channel| channel.kind != ChannelKind::Category)
        {
            let parent = channel
                .parent_id
                .and_then(|parent_id| sections.iter_mut().find(|s| s.category.id == parent_id));

            match parent {
                Some(section) => section.channels.push(channel.clone()),
                None => uncategorized.push(channel.clone()),
            }
        }

        for section in &mut sections {
            sort_channels(&mut section.channels);
        }
        sort_channels(&mut uncategorized);

        Self {
            categories: sections,
            uncategorized,
        }
    }

    /// Total de canales (sin contar categorías).
    pub fn channel_count(&self) -> usize {
        self.categories
            .iter()
            .map(|section| section.channels.len())
            .sum::<usize>()
            + self.uncategorized.len()
    }
}

fn sort_channels(channels: &mut [ChannelInfo]) {
    channels.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then_with(|| a.position.cmp(&b.position))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(
        id: u64,
        name: &str,
        kind: ChannelKind,
        position: u16,
        parent: Option<u64>,
    ) -> ChannelInfo {
        ChannelInfo {
            id,
            name: name.to_string(),
            kind,
            position,
            parent_id: parent,
            topic: None,
            nsfw: false,
            user_limit: None,
            last_message_id: None,
            permission_overwrites: Vec::new(),
        }
    }

    #[test]
    fn groups_channels_under_their_categories_in_order() {
        let channels = vec![
            channel(10, "info", ChannelKind::Category, 2, None),
            channel(11, "general", ChannelKind::Text, 0, Some(10)),
            channel(12, "reglas", ChannelKind::Text, 1, Some(10)),
            channel(1, "inicio", ChannelKind::Category, 0, None),
            channel(2, "bienvenida", ChannelKind::Text, 0, Some(1)),
            channel(3, "suelto", ChannelKind::Text, 0, None),
        ];

        let summary = StructureSummary::from_channels(&channels);

        assert_eq!(summary.categories.len(), 2);
        assert_eq!(summary.categories[0].category.name, "inicio");
        assert_eq!(summary.categories[0].channels[0].name, "bienvenida");
        assert_eq!(summary.categories[1].category.name, "info");
        assert_eq!(summary.categories[1].channels[0].name, "general");
        assert_eq!(summary.categories[1].channels[1].name, "reglas");
        assert_eq!(summary.uncategorized.len(), 1);
        assert_eq!(summary.uncategorized[0].name, "suelto");
        assert_eq!(summary.channel_count(), 4);
    }

    #[test]
    fn orphan_channels_fall_back_to_uncategorized_and_empty_categories_remain() {
        let channels = vec![
            channel(1, "vacia", ChannelKind::Category, 0, None),
            channel(2, "huerfano", ChannelKind::Voice, 0, Some(999)),
        ];

        let summary = StructureSummary::from_channels(&channels);

        assert_eq!(summary.categories.len(), 1);
        assert!(summary.categories[0].channels.is_empty());
        assert_eq!(summary.uncategorized.len(), 1);
        assert_eq!(summary.uncategorized[0].name, "huerfano");
    }
}
