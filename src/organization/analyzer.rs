//! Análisis completo del servidor a partir de una instantánea.
//!
//! Produce un resumen legible para Discord sin usar IA ni tocar la API de
//! escritura. Todo es determinista y se puede probar sin conexión.

use std::fmt::Write as _;

use crate::discord::channels::{ChannelInfo, ChannelKind};
use crate::discord::guild::GuildSnapshot;
use crate::organization::duplicates::{DuplicateGroup, SimilarPair, find_duplicates, find_similar};
use crate::organization::structure::StructureSummary;

/// Límite propio por debajo de los 2000 caracteres de Discord.
pub const MAX_MESSAGE_CHARS: usize = 1900;

const MAX_CATEGORIES_LISTED: usize = 12;
const MAX_CHANNELS_PER_SECTION: usize = 12;
const MAX_EMPTY_LISTED: usize = 15;
const MAX_DUPLICATE_GROUPS_LISTED: usize = 10;
const MAX_SIMILAR_PAIRS_LISTED: usize = 10;

/// Resultado del análisis determinista de un servidor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerAnalysis {
    pub guild_name: String,
    pub category_count: usize,
    pub text_channel_count: usize,
    pub voice_channel_count: usize,
    pub other_channel_count: usize,
    pub channels_with_overwrites: usize,
    pub total_overwrite_rules: usize,
    pub structure: StructureSummary,
    pub empty_text_channels: Vec<ChannelInfo>,
    pub duplicate_groups: Vec<DuplicateGroup>,
    pub similar_pairs: Vec<SimilarPair>,
}

impl ServerAnalysis {
    /// Analiza la instantánea completa del servidor.
    pub fn from_snapshot(snapshot: &GuildSnapshot) -> Self {
        let structure = StructureSummary::from_channels(&snapshot.channels);
        let duplicate_groups = find_duplicates(&snapshot.channels);
        let similar_pairs = find_similar(&snapshot.channels, &duplicate_groups);

        let mut category_count = 0;
        let mut text_channel_count = 0;
        let mut voice_channel_count = 0;
        let mut other_channel_count = 0;
        let mut channels_with_overwrites = 0;
        let mut total_overwrite_rules = 0;
        let mut empty_text_channels = Vec::new();

        for channel in &snapshot.channels {
            match channel.kind {
                ChannelKind::Category => category_count += 1,
                kind if kind.is_text() => {
                    text_channel_count += 1;
                    if channel.last_message_id.is_none() {
                        empty_text_channels.push(channel.clone());
                    }
                }
                ChannelKind::Voice => voice_channel_count += 1,
                _ => other_channel_count += 1,
            }

            let rules = channel.overwrite_count();
            if rules > 0 {
                channels_with_overwrites += 1;
                total_overwrite_rules += rules;
            }
        }

        Self {
            guild_name: snapshot.name.clone(),
            category_count,
            text_channel_count,
            voice_channel_count,
            other_channel_count,
            channels_with_overwrites,
            total_overwrite_rules,
            structure,
            empty_text_channels,
            duplicate_groups,
            similar_pairs,
        }
    }

    /// Número total de canales (sin contar categorías).
    pub fn total_channels(&self) -> usize {
        self.text_channel_count + self.voice_channel_count + self.other_channel_count
    }

    /// Genera el texto que se envía como respuesta de `/analyze`.
    ///
    /// El resultado siempre cabe en [`MAX_MESSAGE_CHARS`].
    pub fn to_discord_message(&self) -> String {
        let mut message = String::new();

        let _ = writeln!(
            message,
            "**Análisis de {}**",
            display_name(&self.guild_name)
        );
        let _ = writeln!(
            message,
            "Categorías: {} · Texto: {} · Voz: {} · Otros: {} · Total: {}",
            self.category_count,
            self.text_channel_count,
            self.voice_channel_count,
            self.other_channel_count,
            self.total_channels()
        );
        let _ = writeln!(
            message,
            "Canales con permisos propios: {} ({} reglas)",
            self.channels_with_overwrites, self.total_overwrite_rules
        );

        // Estructura
        message.push_str("\n**Estructura**\n");
        let listed_categories = self
            .structure
            .categories
            .iter()
            .take(MAX_CATEGORIES_LISTED)
            .count();
        for section in self.structure.categories.iter().take(MAX_CATEGORIES_LISTED) {
            let _ = writeln!(
                message,
                "▸ {} ({})",
                display_name(&section.category.name),
                section.channels.len()
            );
            write_channel_list(&mut message, &section.channels, "  ");
        }
        if self.structure.categories.len() > listed_categories {
            let _ = writeln!(
                message,
                "  … y {} categorías más",
                self.structure.categories.len() - listed_categories
            );
        }
        if !self.structure.uncategorized.is_empty() {
            let _ = writeln!(
                message,
                "▸ Sin categoría ({})",
                self.structure.uncategorized.len()
            );
            write_channel_list(&mut message, &self.structure.uncategorized, "  ");
        }

        // Canales vacíos
        let _ = writeln!(
            message,
            "\n**Canales de texto sin mensajes registrados ({})**",
            self.empty_text_channels.len()
        );
        if self.empty_text_channels.is_empty() {
            message.push_str("Ninguno.\n");
        } else {
            for channel in self.empty_text_channels.iter().take(MAX_EMPTY_LISTED) {
                let _ = writeln!(
                    message,
                    "- {} ({}, ID {})",
                    display_name(&channel.name),
                    channel.kind.label(),
                    channel.id
                );
            }
            if self.empty_text_channels.len() > MAX_EMPTY_LISTED {
                let _ = writeln!(
                    message,
                    "… y {} canales más",
                    self.empty_text_channels.len() - MAX_EMPTY_LISTED
                );
            }
        }

        // Nombres duplicados
        let _ = writeln!(
            message,
            "\n**Nombres duplicados ({})**",
            self.duplicate_groups.len()
        );
        if self.duplicate_groups.is_empty() {
            message.push_str("Ninguno.\n");
        } else {
            for group in self
                .duplicate_groups
                .iter()
                .take(MAX_DUPLICATE_GROUPS_LISTED)
            {
                let channels: Vec<String> = group
                    .channels
                    .iter()
                    .map(|channel| {
                        format!(
                            "{} ({}, ID {})",
                            display_name(&channel.name),
                            channel.kind.label(),
                            channel.id
                        )
                    })
                    .collect();
                let _ = writeln!(
                    message,
                    "- {}: {}",
                    display_name(&group.normalized_name),
                    channels.join(", ")
                );
            }
            if self.duplicate_groups.len() > MAX_DUPLICATE_GROUPS_LISTED {
                let _ = writeln!(
                    message,
                    "… y {} grupos más",
                    self.duplicate_groups.len() - MAX_DUPLICATE_GROUPS_LISTED
                );
            }
        }

        // Nombres similares
        let _ = writeln!(
            message,
            "\n**Nombres similares ({})**",
            self.similar_pairs.len()
        );
        if self.similar_pairs.is_empty() {
            message.push_str("Ninguno.\n");
        } else {
            for pair in self.similar_pairs.iter().take(MAX_SIMILAR_PAIRS_LISTED) {
                let _ = writeln!(
                    message,
                    "- {} ~ {} ({}, diferencia de {} carácter)",
                    display_name(&pair.first.name),
                    display_name(&pair.second.name),
                    pair.first.kind.label(),
                    pair.distance
                );
            }
            if self.similar_pairs.len() > MAX_SIMILAR_PAIRS_LISTED {
                let _ = writeln!(
                    message,
                    "… y {} pares más",
                    self.similar_pairs.len() - MAX_SIMILAR_PAIRS_LISTED
                );
            }
        }

        truncate_message(message.trim_end(), MAX_MESSAGE_CHARS)
    }
}

fn write_channel_list(message: &mut String, channels: &[ChannelInfo], indent: &str) {
    if channels.is_empty() {
        let _ = writeln!(message, "{indent}(sin canales)");
        return;
    }

    for channel in channels.iter().take(MAX_CHANNELS_PER_SECTION) {
        let _ = writeln!(
            message,
            "{indent}- {} [{}]",
            display_name(&channel.name),
            channel.kind.label()
        );
    }

    if channels.len() > MAX_CHANNELS_PER_SECTION {
        let _ = writeln!(
            message,
            "{indent}… y {} más",
            channels.len() - MAX_CHANNELS_PER_SECTION
        );
    }
}

/// Sanea un nombre de Discord para mostrarlo como dato literal.
///
/// Sustituye caracteres de control y saltos de línea por espacios y las
/// comillas invertidas por comillas simples, y lo envuelve en un bloque de
/// código en línea para que el markdown del nombre no se interprete.
fn display_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|character| match character {
            '`' => '\'',
            c if c.is_control() || c == '\n' || c == '\r' => ' ',
            c => c,
        })
        .collect();
    let cleaned = cleaned.trim();
    let short: String = cleaned.chars().take(80).collect();
    format!("`{short}`")
}

/// Recorta un texto a `max_chars` caracteres (no bytes) añadiendo un aviso.
pub fn truncate_message(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    if text.chars().count() <= max_chars {
        return text.to_string();
    }

    const SUFFIX: &str = "\n… (resumen truncado)";
    let suffix_len = SUFFIX.chars().count();
    if max_chars <= suffix_len {
        return text.chars().take(max_chars).collect();
    }

    let mut truncated: String = text.chars().take(max_chars - suffix_len).collect();
    truncated.push_str(SUFFIX);
    truncated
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
        last_message: Option<u64>,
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
            last_message_id: last_message,
            permission_overwrites: Vec::new(),
        }
    }

    fn sample_snapshot() -> GuildSnapshot {
        let mut general = channel(10, "general", ChannelKind::Text, 0, Some(1), None);
        general
            .permission_overwrites
            .push(crate::discord::channels::OverwriteInfo {
                target: crate::discord::channels::OverwriteTarget::Role(5),
                allow: 1,
                deny: 0,
            });

        GuildSnapshot {
            id: 100,
            name: "Britannia".to_string(),
            owner_id: 1,
            role_count: 4,
            channels: vec![
                channel(1, "Inicio", ChannelKind::Category, 0, None, None),
                general,
                channel(11, "anuncio", ChannelKind::Text, 1, Some(1), Some(999)),
                channel(12, "anuncios", ChannelKind::Text, 2, Some(1), Some(999)),
                channel(2, "Voz", ChannelKind::Category, 1, None, None),
                channel(20, "sala", ChannelKind::Voice, 0, Some(2), None),
                channel(30, "general", ChannelKind::Voice, 1, Some(2), None),
                channel(40, "General", ChannelKind::Text, 3, Some(1), Some(999)),
            ],
        }
    }

    #[test]
    fn analysis_counts_and_detections() {
        let analysis = ServerAnalysis::from_snapshot(&sample_snapshot());

        assert_eq!(analysis.guild_name, "Britannia");
        assert_eq!(analysis.category_count, 2);
        assert_eq!(analysis.text_channel_count, 4);
        assert_eq!(analysis.voice_channel_count, 2);
        assert_eq!(analysis.other_channel_count, 0);
        assert_eq!(analysis.total_channels(), 6);
        assert_eq!(analysis.channels_with_overwrites, 1);
        assert_eq!(analysis.total_overwrite_rules, 1);
        assert_eq!(analysis.empty_text_channels.len(), 1);
        assert_eq!(analysis.empty_text_channels[0].name, "general");
        assert_eq!(analysis.duplicate_groups.len(), 1);
        assert_eq!(analysis.duplicate_groups[0].normalized_name, "general");
        assert_eq!(analysis.duplicate_groups[0].channels.len(), 2);
        assert_eq!(analysis.similar_pairs.len(), 1);
        assert_eq!(analysis.similar_pairs[0].first.name, "anuncio");
        assert_eq!(analysis.similar_pairs[0].second.name, "anuncios");
    }

    #[test]
    fn message_contains_all_sections() {
        let analysis = ServerAnalysis::from_snapshot(&sample_snapshot());
        let message = analysis.to_discord_message();

        for expected in [
            "Análisis de `Britannia`",
            "**Estructura**",
            "Canales de texto sin mensajes registrados (1)",
            "Nombres duplicados (1)",
            "Nombres similares (1)",
            "`anuncio` ~ `anuncios`",
            "`Inicio`",
            "`general`",
        ] {
            assert!(
                message.contains(expected),
                "falta {expected:?} en:\n{message}"
            );
        }
        assert!(message.chars().count() <= MAX_MESSAGE_CHARS);
    }

    #[test]
    fn message_reports_when_nothing_is_found() {
        let snapshot = GuildSnapshot {
            id: 1,
            name: "Limpio".to_string(),
            owner_id: 1,
            role_count: 1,
            channels: vec![channel(1, "general", ChannelKind::Text, 0, None, Some(5))],
        };
        let message = ServerAnalysis::from_snapshot(&snapshot).to_discord_message();

        assert!(message.contains("Canales de texto sin mensajes registrados (0)"));
        assert!(message.contains("Ninguno."));
        assert!(message.contains("Nombres duplicados (0)"));
        assert!(message.contains("Nombres similares (0)"));
    }

    #[test]
    fn garbage_names_are_sanitized_and_do_not_break_markdown() {
        let snapshot = GuildSnapshot {
            id: 1,
            name: "Servidor".to_string(),
            owner_id: 1,
            role_count: 1,
            channels: vec![channel(
                1,
                "`@everyone`\n**malo**",
                ChannelKind::Text,
                0,
                None,
                None,
            )],
        };
        let message = ServerAnalysis::from_snapshot(&snapshot).to_discord_message();

        assert!(!message.contains("`@everyone`"));
        assert!(message.contains("`'@everyone' **malo**`"));
    }

    #[test]
    fn large_servers_stay_within_discord_limit() {
        let mut channels = Vec::new();
        for index in 0..200u64 {
            channels.push(channel(
                index + 1,
                &format!("canal-muy-largo-de-prueba-{index}"),
                ChannelKind::Text,
                0,
                None,
                None,
            ));
        }
        let snapshot = GuildSnapshot {
            id: 1,
            name: "Grande".to_string(),
            owner_id: 1,
            role_count: 1,
            channels,
        };

        let message = ServerAnalysis::from_snapshot(&snapshot).to_discord_message();
        assert!(message.chars().count() <= MAX_MESSAGE_CHARS);
        assert!(message.contains("Grupos") || message.contains("Nombres duplicados"));
    }

    #[test]
    fn truncation_counts_characters_not_bytes() {
        let text = "áéíóú".repeat(20);
        let truncated = truncate_message(&text, 50);

        assert_eq!(truncated.chars().count(), 50);
        assert!(truncated.ends_with("(resumen truncado)"));
    }
}
