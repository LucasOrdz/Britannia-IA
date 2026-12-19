//! Detección determinista de nombres duplicados y similares entre canales.
//!
//! Solo se comparan canales del mismo tipo: un canal de texto "general" y
//! uno de voz "general" suelen ser una pareja intencional, no un duplicado.

use std::collections::BTreeMap;

use crate::discord::channels::{ChannelInfo, ChannelKind};

/// Grupo de canales cuyo nombre normalizado coincide exactamente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateGroup {
    pub normalized_name: String,
    pub channels: Vec<ChannelInfo>,
}

/// Par de canales con nombres muy parecidos (sin ser duplicados exactos).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimilarPair {
    pub first: ChannelInfo,
    pub second: ChannelInfo,
    pub distance: usize,
}

/// Normaliza un nombre para compararlo: minúsculas, sin espacios al borde y
/// con espacios, guiones y guiones bajos tratados como un solo espacio.
pub fn normalize_name(name: &str) -> String {
    let mut normalized = String::new();
    let mut pending_space = false;

    for character in name.trim().chars().flat_map(char::to_lowercase) {
        if character.is_whitespace() || character == '-' || character == '_' {
            if !normalized.is_empty() {
                pending_space = true;
            }
        } else {
            if pending_space {
                normalized.push(' ');
                pending_space = false;
            }
            normalized.push(character);
        }
    }

    normalized
}

/// Forma compacta (sin espacios) usada para medir parecido.
fn compact_name(normalized: &str) -> String {
    normalized.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Busca grupos de canales del mismo tipo con el mismo nombre normalizado.
pub fn find_duplicates(channels: &[ChannelInfo]) -> Vec<DuplicateGroup> {
    let mut buckets: BTreeMap<(ChannelKind, String), Vec<ChannelInfo>> = BTreeMap::new();

    for channel in channels {
        let normalized = normalize_name(&channel.name);
        if normalized.is_empty() {
            continue;
        }
        buckets
            .entry((channel.kind, normalized))
            .or_default()
            .push(channel.clone());
    }

    let mut groups: Vec<DuplicateGroup> = buckets
        .into_iter()
        .filter(|(_, grouped)| grouped.len() > 1)
        .map(|((_, normalized_name), mut grouped)| {
            grouped.sort_by(|a, b| {
                a.position
                    .cmp(&b.position)
                    .then_with(|| a.name.cmp(&b.name))
                    .then_with(|| a.id.cmp(&b.id))
            });
            DuplicateGroup {
                normalized_name,
                channels: grouped,
            }
        })
        .collect();

    groups.sort_by(|a, b| {
        a.normalized_name
            .cmp(&b.normalized_name)
            .then_with(|| a.channels[0].kind.cmp(&b.channels[0].kind))
            .then_with(|| a.channels[0].id.cmp(&b.channels[0].id))
    });

    groups
}

/// Busca pares de canales del mismo tipo con nombres distintos pero a
/// distancia de edición 1 (por ejemplo "anuncio" y "anuncios").
///
/// Se ignoran los nombres con menos de 4 caracteres y los pares que ya son
/// duplicados exactos.
pub fn find_similar(channels: &[ChannelInfo], duplicates: &[DuplicateGroup]) -> Vec<SimilarPair> {
    let mut candidates: Vec<(ChannelInfo, String)> = channels
        .iter()
        .filter_map(|channel| {
            let normalized = normalize_name(&channel.name);
            let compact = compact_name(&normalized);
            (compact.chars().count() >= 4).then_some((channel.clone(), compact))
        })
        .collect();

    candidates.sort_by(|a, b| {
        a.0.kind
            .cmp(&b.0.kind)
            .then_with(|| a.0.position.cmp(&b.0.position))
            .then_with(|| a.0.name.cmp(&b.0.name))
            .then_with(|| a.0.id.cmp(&b.0.id))
    });

    let exact_duplicates = |a: &ChannelInfo, b: &ChannelInfo| {
        normalize_name(&a.name) == normalize_name(&b.name)
            || duplicates.iter().any(|group| {
                group.channels.iter().any(|c| c.id == a.id)
                    && group.channels.iter().any(|c| c.id == b.id)
            })
    };

    let mut pairs = Vec::new();
    for (index, (first, first_compact)) in candidates.iter().enumerate() {
        for (second, second_compact) in candidates.iter().skip(index + 1) {
            if first.kind != second.kind || first.id == second.id {
                continue;
            }
            if exact_duplicates(first, second) {
                continue;
            }

            let first_len = first_compact.chars().count();
            let second_len = second_compact.chars().count();
            if first_len.abs_diff(second_len) > 1 {
                continue;
            }

            let distance = edit_distance(first_compact, second_compact);
            if distance == 1 {
                pairs.push(SimilarPair {
                    first: first.clone(),
                    second: second.clone(),
                    distance,
                });
            }
        }
    }

    pairs
}

/// Distancia de Levenshtein entre dos textos, contada en caracteres.
fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();

    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }

    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0; b.len() + 1];

    for (i, a_char) in a.iter().enumerate() {
        current[0] = i + 1;
        for (j, b_char) in b.iter().enumerate() {
            let cost = usize::from(a_char != b_char);
            current[j + 1] = (previous[j + 1] + 1)
                .min(current[j] + 1)
                .min(previous[j] + cost);
        }
        std::mem::swap(&mut previous, &mut current);
    }

    previous[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(id: u64, name: &str, kind: ChannelKind) -> ChannelInfo {
        ChannelInfo {
            id,
            name: name.to_string(),
            kind,
            position: 0,
            parent_id: None,
            topic: None,
            nsfw: false,
            user_limit: None,
            last_message_id: None,
            permission_overwrites: Vec::new(),
        }
    }

    #[test]
    fn normalize_lowercases_and_unifies_separators() {
        assert_eq!(normalize_name("  General  "), "general");
        assert_eq!(
            normalize_name("Reglas--Del_Servidor"),
            "reglas del servidor"
        );
        assert_eq!(normalize_name("sala   de   VOZ"), "sala de voz");
        assert_eq!(normalize_name("--__"), "");
    }

    #[test]
    fn exact_duplicates_are_grouped_within_the_same_kind() {
        let channels = vec![
            channel(1, "general", ChannelKind::Text),
            channel(2, "General", ChannelKind::Text),
            channel(3, "general", ChannelKind::Voice),
            channel(4, "reglas", ChannelKind::Text),
        ];

        let groups = find_duplicates(&channels);

        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].normalized_name, "general");
        assert_eq!(groups[0].channels.len(), 2);
        assert!(
            groups[0]
                .channels
                .iter()
                .all(|c| c.kind == ChannelKind::Text)
        );
    }

    #[test]
    fn similar_names_are_detected_but_not_exact_duplicates() {
        let channels = vec![
            channel(1, "anuncio", ChannelKind::Text),
            channel(2, "anuncios", ChannelKind::Text),
            channel(3, "general", ChannelKind::Text),
            channel(4, "general", ChannelKind::Text),
            channel(5, "chat", ChannelKind::Text),
            channel(6, "chat", ChannelKind::Text),
            channel(7, "voz", ChannelKind::Text),
            channel(8, "voz", ChannelKind::Voice),
        ];

        let duplicates = find_duplicates(&channels);
        assert_eq!(duplicates.len(), 2);
        assert_eq!(duplicates[0].normalized_name, "chat");
        assert_eq!(duplicates[1].normalized_name, "general");

        let pairs = find_similar(&channels, &duplicates);
        let names: Vec<(&str, &str)> = pairs
            .iter()
            .map(|pair| (pair.first.name.as_str(), pair.second.name.as_str()))
            .collect();

        assert!(names.contains(&("anuncio", "anuncios")));
        assert!(
            !names
                .iter()
                .any(|(a, b)| *a == "general" && *b == "general")
        );
        assert!(!names.iter().any(|(a, b)| *a == "chat" && *b == "chat"));
        assert!(!names.iter().any(|(a, b)| *a == "voz" && *b == "voz"));
    }

    #[test]
    fn short_names_are_not_compared() {
        let channels = vec![
            channel(1, "ab", ChannelKind::Text),
            channel(2, "ac", ChannelKind::Text),
        ];

        assert!(find_similar(&channels, &[]).is_empty());
    }

    #[test]
    fn edit_distance_handles_insertions_and_unicode() {
        assert_eq!(edit_distance("anuncio", "anuncios"), 1);
        assert_eq!(edit_distance("casa", "cama"), 1);
        assert_eq!(edit_distance("casa", "perro"), 5);
        assert_eq!(edit_distance("café", "cafe"), 1);
    }
}
