//! Verificación posterior a la ejecución de un plan (Fase 5).
//!
//! Después de aplicar las operaciones se vuelve a leer el servidor y se
//! compara el estado real con el esperado. Cualquier diferencia se reporta de
//! forma explícita; nunca se da por buena una ejecución sin comprobarla.

use std::collections::BTreeMap;

use crate::discord::channels::{ChannelInfo, ChannelKind};
use crate::discord::guild::GuildSnapshot;
use crate::operations::plan::{OperationState, OperationType, Plan};

/// Diferencia detectada entre lo esperado y lo que realmente quedó en Discord.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationDifference {
    pub operation_id: String,
    pub message: String,
}

/// Resultado de verificar la ejecución de un plan.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VerificationReport {
    /// Operaciones comprobadas contra el estado real del servidor.
    pub checked: usize,
    /// Diferencias o fallos encontrados.
    pub differences: Vec<VerificationDifference>,
}

impl VerificationReport {
    /// Indica si todo lo esperado se aplicó correctamente.
    pub fn verified(&self) -> bool {
        self.differences.is_empty()
    }
}

/// Compara el estado real del servidor después de ejecutar con lo esperado
/// por el plan.
///
/// `created_ids` asocia cada operación de creación con el ID devuelto por
/// Discord. Si falta (por ejemplo en una verificación aislada), se busca un
/// recurso nuevo equivalente entre las instantáneas anterior y posterior.
pub fn verify_execution(
    before: &GuildSnapshot,
    after: &GuildSnapshot,
    plan: &Plan,
    created_ids: &BTreeMap<String, u64>,
) -> VerificationReport {
    let mut report = VerificationReport::default();

    for operation in &plan.operations {
        match operation.state {
            OperationState::Done => {
                report.checked += 1;
                let problem = match &operation.r#type {
                    OperationType::CreateCategory { name, .. } => verify_created_category(
                        before,
                        after,
                        name,
                        created_ids.get(&operation.id).copied(),
                    ),
                    OperationType::CreateChannel {
                        name,
                        kind,
                        parent_id,
                        ..
                    } => verify_created_channel(
                        before,
                        after,
                        name,
                        *kind,
                        *parent_id,
                        created_ids.get(&operation.id).copied(),
                    ),
                    OperationType::RenameChannel {
                        channel_id,
                        new_name,
                    } => match find_channel(after, *channel_id) {
                        None => Some(format!(
                            "el canal {channel_id} no existe tras el renombrado"
                        )),
                        Some(channel) if channel.name != *new_name => Some(format!(
                            "el canal {channel_id} se llama '{}' y se esperaba '{new_name}'",
                            channel.name
                        )),
                        Some(_) => None,
                    },
                    OperationType::MoveChannel {
                        channel_id,
                        new_parent_id,
                        new_position,
                    } => match find_channel(after, *channel_id) {
                        None => Some(format!(
                            "el canal {channel_id} no existe tras el movimiento"
                        )),
                        Some(channel) if channel.parent_id != *new_parent_id => Some(format!(
                            "el canal {channel_id} está en la categoría {:?} y se esperaba {:?}",
                            channel.parent_id, new_parent_id
                        )),
                        Some(channel)
                            if new_position
                                .is_some_and(|position| channel.position != position) =>
                        {
                            Some(format!(
                                "el canal {channel_id} quedó en la posición {} y se esperaba {}",
                                channel.position,
                                new_position.unwrap_or_default()
                            ))
                        }
                        Some(_) => None,
                    },
                    OperationType::DeleteChannel { channel_id } => {
                        if find_channel(after, *channel_id).is_some() {
                            Some(format!(
                                "el canal {channel_id} debía eliminarse y sigue existiendo"
                            ))
                        } else {
                            None
                        }
                    }
                };

                if let Some(message) = problem {
                    report.differences.push(VerificationDifference {
                        operation_id: operation.id.clone(),
                        message,
                    });
                }
            }
            OperationState::Failed => report.differences.push(VerificationDifference {
                operation_id: operation.id.clone(),
                message: format!(
                    "la operación falló: {}",
                    operation
                        .last_error
                        .as_deref()
                        .unwrap_or("sin detalle del error")
                ),
            }),
            OperationState::Skipped => report.differences.push(VerificationDifference {
                operation_id: operation.id.clone(),
                message: format!(
                    "la operación se omitió: {}",
                    operation
                        .last_error
                        .as_deref()
                        .unwrap_or("dependencia fallida")
                ),
            }),
            OperationState::Pending | OperationState::Running => {
                report.differences.push(VerificationDifference {
                    operation_id: operation.id.clone(),
                    message: "la operación no llegó a ejecutarse".to_string(),
                });
            }
        }
    }

    report
}

fn find_channel(snapshot: &GuildSnapshot, channel_id: u64) -> Option<&ChannelInfo> {
    snapshot
        .channels
        .iter()
        .find(|channel| channel.id == channel_id)
}

fn verify_created_category(
    before: &GuildSnapshot,
    after: &GuildSnapshot,
    name: &str,
    created_id: Option<u64>,
) -> Option<String> {
    if let Some(id) = created_id {
        return match find_channel(after, id) {
            Some(channel) if channel.kind == ChannelKind::Category && channel.name == name => None,
            Some(channel) => Some(format!(
                "la categoría creada con ID {id} quedó como '{}' ({:?}) y se esperaba '{name}' (categoría)",
                channel.name, channel.kind
            )),
            None => Some(format!(
                "la categoría '{name}' con ID {id} no existe tras la ejecución"
            )),
        };
    }

    let existed_before = before
        .channels
        .iter()
        .any(|channel| channel.kind == ChannelKind::Category && channel.name == name);
    let exists_after = after
        .channels
        .iter()
        .any(|channel| channel.kind == ChannelKind::Category && channel.name == name);
    if !existed_before && exists_after {
        None
    } else if existed_before {
        // Sin ID de creación no se puede distinguir una categoría nueva de
        // una que ya existía con el mismo nombre.
        Some(format!(
            "no se pudo confirmar la creación de la categoría '{name}': ya existía una con ese nombre"
        ))
    } else {
        Some(format!(
            "no se encontró la categoría '{name}' tras la ejecución"
        ))
    }
}

fn verify_created_channel(
    before: &GuildSnapshot,
    after: &GuildSnapshot,
    name: &str,
    kind: ChannelKind,
    parent_id: Option<u64>,
    created_id: Option<u64>,
) -> Option<String> {
    if let Some(id) = created_id {
        return match find_channel(after, id) {
            Some(channel)
                if channel.name == name
                    && channel.kind == kind
                    && channel.parent_id == parent_id =>
            {
                None
            }
            Some(channel) => Some(format!(
                "el canal creado con ID {id} quedó como '{}' ({:?}, padre {:?}) y se esperaba '{name}' ({:?}, padre {:?})",
                channel.name, channel.kind, channel.parent_id, kind, parent_id
            )),
            None => Some(format!(
                "el canal '{name}' con ID {id} no existe tras la ejecución"
            )),
        };
    }

    let matches = |channel: &ChannelInfo| {
        channel.kind == kind && channel.name == name && channel.parent_id == parent_id
    };
    let existed_before = before.channels.iter().any(matches);
    let exists_after = after.channels.iter().any(matches);
    if !existed_before && exists_after {
        None
    } else if existed_before {
        Some(format!(
            "no se pudo confirmar la creación del canal '{name}': ya existía uno equivalente"
        ))
    } else {
        Some(format!(
            "no se encontró el canal '{name}' ({:?}) tras la ejecución",
            kind
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations::plan::{Operation, PlanState};

    fn channel(
        id: u64,
        name: &str,
        kind: ChannelKind,
        parent: Option<u64>,
        position: u16,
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

    fn snapshot(channels: Vec<ChannelInfo>) -> GuildSnapshot {
        GuildSnapshot {
            id: 100,
            name: "Servidor de prueba".to_string(),
            owner_id: 1,
            role_count: 1,
            channels,
        }
    }

    fn op(id: &str, r#type: OperationType, state: OperationState) -> Operation {
        Operation {
            id: id.to_string(),
            r#type,
            reason: "prueba".to_string(),
            depends_on: Vec::new(),
            state,
            last_error: None,
        }
    }

    #[test]
    fn verification_passes_when_server_matches_expected_changes() {
        let before = snapshot(vec![
            channel(1, "general", ChannelKind::Text, None, 0),
            channel(2, "viejo", ChannelKind::Text, None, 1),
            channel(3, "sobra", ChannelKind::Text, None, 2),
        ]);
        let after = snapshot(vec![
            channel(1, "chat", ChannelKind::Text, Some(10), 0),
            channel(10, "Comunidad", ChannelKind::Category, None, 0),
            channel(20, "nuevo", ChannelKind::Voice, Some(10), 0),
        ]);

        let plan = Plan::new_pending(
            "plan-1".to_string(),
            100,
            1,
            vec![
                op(
                    "op-create-cat",
                    OperationType::CreateCategory {
                        name: "Comunidad".to_string(),
                        position: None,
                    },
                    OperationState::Done,
                ),
                op(
                    "op-create-ch",
                    OperationType::CreateChannel {
                        name: "nuevo".to_string(),
                        kind: ChannelKind::Voice,
                        parent_id: Some(10),
                        position: None,
                        topic: None,
                        nsfw: false,
                    },
                    OperationState::Done,
                ),
                op(
                    "op-rename",
                    OperationType::RenameChannel {
                        channel_id: 1,
                        new_name: "chat".to_string(),
                    },
                    OperationState::Done,
                ),
                op(
                    "op-move",
                    OperationType::MoveChannel {
                        channel_id: 1,
                        new_parent_id: Some(10),
                        new_position: Some(0),
                    },
                    OperationState::Done,
                ),
                op(
                    "op-delete",
                    OperationType::DeleteChannel { channel_id: 3 },
                    OperationState::Done,
                ),
            ],
        );
        let mut created = BTreeMap::new();
        created.insert("op-create-cat".to_string(), 10);
        created.insert("op-create-ch".to_string(), 20);

        let report = verify_execution(&before, &after, &plan, &created);
        assert!(report.verified(), "diferencias: {:?}", report.differences);
        assert_eq!(report.checked, 5);
    }

    #[test]
    fn verification_detects_a_rename_that_did_not_apply() {
        let before = snapshot(vec![channel(1, "general", ChannelKind::Text, None, 0)]);
        let after = snapshot(vec![channel(1, "general", ChannelKind::Text, None, 0)]);
        let plan = Plan::new_pending(
            "plan-1".to_string(),
            100,
            1,
            vec![op(
                "op-rename",
                OperationType::RenameChannel {
                    channel_id: 1,
                    new_name: "chat".to_string(),
                },
                OperationState::Done,
            )],
        );

        let report = verify_execution(&before, &after, &plan, &BTreeMap::new());
        assert!(!report.verified());
        assert_eq!(report.differences.len(), 1);
        assert_eq!(report.differences[0].operation_id, "op-rename");
        assert!(report.differences[0].message.contains("chat"));
    }

    #[test]
    fn verification_detects_a_deletion_that_left_the_channel_alive() {
        let before = snapshot(vec![channel(3, "sobra", ChannelKind::Text, None, 0)]);
        let after = before.clone();
        let plan = Plan::new_pending(
            "plan-1".to_string(),
            100,
            1,
            vec![op(
                "op-delete",
                OperationType::DeleteChannel { channel_id: 3 },
                OperationState::Done,
            )],
        );

        let report = verify_execution(&before, &after, &plan, &BTreeMap::new());
        assert!(!report.verified());
        assert!(report.differences[0].message.contains("sigue existiendo"));
    }

    #[test]
    fn verification_reports_failed_and_skipped_operations() {
        let snapshot = snapshot(vec![]);
        let mut failed = op(
            "op-fail",
            OperationType::CreateCategory {
                name: "X".to_string(),
                position: None,
            },
            OperationState::Failed,
        );
        failed.last_error = Some("sin permisos".to_string());
        let skipped = op(
            "op-skip",
            OperationType::CreateCategory {
                name: "Y".to_string(),
                position: None,
            },
            OperationState::Skipped,
        );
        let plan = Plan::new_pending("plan-1".to_string(), 100, 1, vec![failed, skipped]);

        let report = verify_execution(&snapshot, &snapshot, &plan, &BTreeMap::new());
        assert!(!report.verified());
        assert_eq!(report.differences.len(), 2);
        assert!(report.differences[0].message.contains("sin permisos"));
    }

    #[test]
    fn verification_accepts_created_resources_without_explicit_ids() {
        let before = snapshot(vec![]);
        let after = snapshot(vec![channel(
            10,
            "Comunidad",
            ChannelKind::Category,
            None,
            0,
        )]);
        let plan = Plan::new_pending(
            "plan-1".to_string(),
            100,
            1,
            vec![op(
                "op-create",
                OperationType::CreateCategory {
                    name: "Comunidad".to_string(),
                    position: None,
                },
                OperationState::Done,
            )],
        );

        let report = verify_execution(&before, &after, &plan, &BTreeMap::new());
        assert!(report.verified(), "diferencias: {:?}", report.differences);
        assert_eq!(plan.state, PlanState::Pending);
    }
}
