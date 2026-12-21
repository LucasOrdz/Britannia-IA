//! Validación de un plan propuesto por la IA contra la realidad del
//! servidor (Fase 4).
//!
//! Toda validación es determinista y se hace en Rust: la IA nunca tiene
//! la última palabra sobre qué IDs existen ni qué cambios son permitidos.

use crate::discord::channels::{ChannelInfo, ChannelKind};
use crate::discord::guild::GuildSnapshot;
use crate::operations::plan::{Operation, OperationType, Plan};

/// Límite de caracteres de Discord para el nombre de un canal o categoría.
const DISCORD_NAME_MAX_LEN: usize = 100;
/// Límite propio de operaciones por plan para evitar cambios masivos
/// accidentales.
const MAX_OPERATIONS_PER_PLAN: usize = 50;

/// Resultado de la validación: si el plan es válido y por qué no lo es.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationReport {
    pub valid: bool,
    pub errors: Vec<ValidationError>,
}

/// Rol que el plan afectaría directamente.
///
/// Las operaciones actuales (Fase 4) solo tocan canales, así que esta lista
/// queda vacía; se usará cuando existan operaciones sobre roles (Fase 9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleTarget {
    pub id: u64,
    pub name: String,
    pub position: u16,
}

/// Contexto opcional sobre los permisos del bot y su jerarquía de roles.
///
/// Si se pasa a [`validate_plan_with_authority`], la validación comprueba que
/// el bot pueda gestionar canales y que ningún rol objetivo esté por encima de
/// su rol más alto. Sin este contexto, la validación sigue siendo puramente
/// estructural (comportamiento de [`validate_plan`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BotAuthority {
    /// El bot tiene `GESTIONAR CANALES` en el servidor.
    pub can_manage_channels: bool,
    /// Posición del rol más alto del bot.
    pub top_role_position: u16,
    /// Roles que el plan modificaría, si corresponde.
    pub target_roles: Vec<RoleTarget>,
}

/// Errores de validación de un plan.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ValidationError {
    /// El plan no contiene operaciones.
    #[error("el plan no contiene operaciones")]
    EmptyPlan,
    /// Demasiadas operaciones para un solo plan.
    #[error("demasiadas operaciones ({count} > {max}) para un solo plan")]
    TooManyOperations { count: usize, max: usize },
    /// Una operación depende de una operación que no existe.
    #[error("la operación '{operation_id}' depende de '{dependency_id}' que no existe")]
    UnknownDependency {
        operation_id: String,
        dependency_id: String,
    },
    /// Hay una dependencia circular entre operaciones.
    #[error("hay una dependencia circular entre las operaciones del plan")]
    CircularDependency,
    /// Se referencia a un canal o categoría que no existe en el servidor.
    #[error(
        "la operación '{operation_id}' referencia al canal {channel_id} que no existe en el servidor"
    )]
    UnknownChannel {
        operation_id: String,
        channel_id: u64,
    },
    /// Se referencia a una categoría como padre que no es categoría.
    #[error(
        "la operación '{operation_id}' usa como padre al canal {parent_id}, que no es una categoría"
    )]
    ParentIsNotCategory {
        operation_id: String,
        parent_id: u64,
    },
    /// El nombre propuesto está vacío o es demasiado largo.
    #[error("la operación '{operation_id}' tiene un nombre inválido: {reason}")]
    InvalidName {
        operation_id: String,
        name: String,
        reason: String,
    },
    /// El tipo de canal no es válido para crear.
    #[error("la operación '{operation_id}' usa un tipo de canal no creable: {kind}")]
    InvalidChannelKind { operation_id: String, kind: String },
    /// La operación sería destructiva (eliminación) y el plan no está
    /// marcado para requerir confirmación adicional.
    #[error(
        "la operación '{operation_id}' elimina el canal {channel_id} y requiere confirmación adicional"
    )]
    DestructiveWithoutConfirmation {
        operation_id: String,
        channel_id: u64,
    },
    /// No se puede mover un canal dentro de sí mismo.
    #[error("la operación '{operation_id}' intenta mover el canal {channel_id} dentro de sí mismo")]
    SelfMove {
        operation_id: String,
        channel_id: u64,
    },
    /// El bot no tiene el permiso necesario para ejecutar la operación.
    #[error(
        "el bot no tiene el permiso '{permission}' necesario para la operación '{operation_id}'"
    )]
    MissingBotPermission {
        operation_id: String,
        permission: String,
    },
    /// El plan intentaría operar sobre un rol igual o superior al del bot.
    #[error(
        "el rol '{role_name}' (ID {role_id}, posición {role_position}) está en o por encima del rol más alto del bot (posición {bot_top_position})"
    )]
    RoleAboveBotHierarchy {
        role_id: u64,
        role_name: String,
        role_position: u16,
        bot_top_position: u16,
    },
}

/// Valida un plan completo contra la instantánea del servidor.
///
/// Comprueba:
/// - que no esté vacío ni exceda el límite de operaciones,
/// - que las dependencias existan y no formen ciclos,
/// - que cada ID referenciado exista realmente en el servidor,
/// - que los padres sean categorías válidas,
/// - que los nombres respeten los límites de Discord,
/// - que las eliminaciones estén marcadas para requerir confirmación.
pub fn validate_plan(
    plan: &Plan,
    snapshot: &GuildSnapshot,
    require_destructive_confirmation: bool,
) -> ValidationReport {
    validate_plan_with_authority(plan, snapshot, require_destructive_confirmation, None)
}

/// Valida un plan e incluye, si se proporciona, la autoridad y jerarquía de
/// roles del bot.
///
/// Además de las comprobaciones estructurales de [`validate_plan`]:
/// - exige `GESTIONAR CANALES` para las operaciones sobre canales;
/// - rechaza cualquier rol objetivo cuya posición sea igual o superior a la
///   del rol más alto del bot (no se puede operar por encima de la jerarquía).
pub fn validate_plan_with_authority(
    plan: &Plan,
    snapshot: &GuildSnapshot,
    require_destructive_confirmation: bool,
    authority: Option<&BotAuthority>,
) -> ValidationReport {
    let mut errors: Vec<ValidationError> = Vec::new();

    if plan.operations.is_empty() {
        errors.push(ValidationError::EmptyPlan);
        return ValidationReport {
            valid: false,
            errors,
        };
    }

    if plan.operations.len() > MAX_OPERATIONS_PER_PLAN {
        errors.push(ValidationError::TooManyOperations {
            count: plan.operations.len(),
            max: MAX_OPERATIONS_PER_PLAN,
        });
    }

    let operation_ids: Vec<&str> = plan.operations.iter().map(|op| op.id.as_str()).collect();

    // Índice de canales reales por ID.
    let channel_by_id: std::collections::HashMap<u64, &ChannelInfo> = snapshot
        .channels
        .iter()
        .map(|channel| (channel.id, channel))
        .collect();

    // 1. Dependencias: deben existir y no haber ciclos.
    for operation in &plan.operations {
        for dependency in &operation.depends_on {
            if !operation_ids.contains(&dependency.as_str()) {
                errors.push(ValidationError::UnknownDependency {
                    operation_id: operation.id.clone(),
                    dependency_id: dependency.clone(),
                });
            }
        }
    }
    if has_circular_dependency(&plan.operations) {
        errors.push(ValidationError::CircularDependency);
    }

    // 2. Cada operación: IDs reales, nombres válidos, tipos válidos.
    for operation in &plan.operations {
        validate_operation(
            operation,
            &channel_by_id,
            require_destructive_confirmation,
            &mut errors,
        );
    }

    // 3. Permisos del bot y jerarquía de roles, si se conoce.
    if let Some(authority) = authority {
        validate_authority(plan, authority, &mut errors);
    }

    ValidationReport {
        valid: errors.is_empty(),
        errors,
    }
}

/// Comprueba permisos del bot y que los roles objetivo estén por debajo de su
/// rol más alto.
fn validate_authority(plan: &Plan, authority: &BotAuthority, errors: &mut Vec<ValidationError>) {
    if !authority.can_manage_channels
        && let Some(operation) = plan
            .operations
            .iter()
            .find(|operation| requires_manage_channels(&operation.r#type))
    {
        errors.push(ValidationError::MissingBotPermission {
            operation_id: operation.id.clone(),
            permission: "Gestionar canales".to_string(),
        });
    }

    for role in &authority.target_roles {
        if role.position >= authority.top_role_position {
            errors.push(ValidationError::RoleAboveBotHierarchy {
                role_id: role.id,
                role_name: role.name.clone(),
                role_position: role.position,
                bot_top_position: authority.top_role_position,
            });
        }
    }
}

/// Indica si una operación requiere `GESTIONAR CANALES`.
///
/// Las cinco operaciones de la Fase 4 crean, renombran, mueven o eliminan
/// canales/categorías, así que todas exigen ese permiso.
fn requires_manage_channels(operation_type: &OperationType) -> bool {
    matches!(
        operation_type,
        OperationType::CreateCategory { .. }
            | OperationType::CreateChannel { .. }
            | OperationType::RenameChannel { .. }
            | OperationType::MoveChannel { .. }
            | OperationType::DeleteChannel { .. }
    )
}

/// Valida una operación individual y acumula errores.
fn validate_operation(
    operation: &Operation,
    channel_by_id: &std::collections::HashMap<u64, &ChannelInfo>,
    require_destructive_confirmation: bool,
    errors: &mut Vec<ValidationError>,
) {
    match &operation.r#type {
        OperationType::CreateCategory { name, .. } => {
            validate_name(operation, name, errors);
        }
        OperationType::CreateChannel {
            name,
            kind,
            parent_id,
            ..
        } => {
            validate_name(operation, name, errors);
            if !is_creatable_kind(kind) {
                errors.push(ValidationError::InvalidChannelKind {
                    operation_id: operation.id.clone(),
                    kind: format!("{kind:?}"),
                });
            }
            if let Some(parent_id) = parent_id {
                validate_parent(channel_by_id, operation, *parent_id, errors);
            }
        }
        OperationType::RenameChannel {
            channel_id,
            new_name,
        } => {
            validate_channel_exists(channel_by_id, operation, *channel_id, errors);
            validate_name(operation, new_name, errors);
        }
        OperationType::MoveChannel {
            channel_id,
            new_parent_id,
            ..
        } => {
            validate_channel_exists(channel_by_id, operation, *channel_id, errors);
            if let Some(parent_id) = new_parent_id {
                if *channel_id == *parent_id {
                    errors.push(ValidationError::SelfMove {
                        operation_id: operation.id.clone(),
                        channel_id: *channel_id,
                    });
                } else {
                    validate_parent(channel_by_id, operation, *parent_id, errors);
                }
            }
        }
        OperationType::DeleteChannel { channel_id } => {
            validate_channel_exists(channel_by_id, operation, *channel_id, errors);
            if require_destructive_confirmation {
                errors.push(ValidationError::DestructiveWithoutConfirmation {
                    operation_id: operation.id.clone(),
                    channel_id: *channel_id,
                });
            }
        }
    }
}

/// Valida que un nombre propuesto respete los límites de Discord.
fn validate_name(operation: &Operation, name: &str, errors: &mut Vec<ValidationError>) {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        errors.push(ValidationError::InvalidName {
            operation_id: operation.id.clone(),
            name: name.to_string(),
            reason: "el nombre no puede estar vacío".to_string(),
        });
        return;
    }
    if trimmed.chars().count() > DISCORD_NAME_MAX_LEN {
        errors.push(ValidationError::InvalidName {
            operation_id: operation.id.clone(),
            name: name.to_string(),
            reason: format!("el nombre excede los {DISCORD_NAME_MAX_LEN} caracteres de Discord"),
        });
    }
}

/// Valida que un canal referenciado exista en el servidor.
fn validate_channel_exists(
    channel_by_id: &std::collections::HashMap<u64, &ChannelInfo>,
    operation: &Operation,
    channel_id: u64,
    errors: &mut Vec<ValidationError>,
) {
    if !channel_by_id.contains_key(&channel_id) {
        errors.push(ValidationError::UnknownChannel {
            operation_id: operation.id.clone(),
            channel_id,
        });
    }
}

/// Valida que un ID de padre sea una categoría existente.
fn validate_parent(
    channel_by_id: &std::collections::HashMap<u64, &ChannelInfo>,
    operation: &Operation,
    parent_id: u64,
    errors: &mut Vec<ValidationError>,
) {
    match channel_by_id.get(&parent_id) {
        Some(channel) if channel.kind == ChannelKind::Category => {}
        Some(_) => {
            errors.push(ValidationError::ParentIsNotCategory {
                operation_id: operation.id.clone(),
                parent_id,
            });
        }
        None => {
            errors.push(ValidationError::UnknownChannel {
                operation_id: operation.id.clone(),
                channel_id: parent_id,
            });
        }
    }
}

/// Indica si un tipo de canal puede ser creado por el plan.
fn is_creatable_kind(kind: &ChannelKind) -> bool {
    matches!(
        kind,
        ChannelKind::Text | ChannelKind::Voice | ChannelKind::Forum | ChannelKind::News
    )
}

/// Detecta ciclos en el grafo de dependencias de las operaciones.
fn has_circular_dependency(operations: &[Operation]) -> bool {
    use std::collections::{HashMap, VecDeque};

    let id_to_index: HashMap<&str, usize> = operations
        .iter()
        .enumerate()
        .map(|(i, op)| (op.id.as_str(), i))
        .collect();

    // Número de dependencias pendientes por operación (grado de entrada).
    let mut indegree = vec![0usize; operations.len()];
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); operations.len()];

    for (i, operation) in operations.iter().enumerate() {
        for dependency in &operation.depends_on {
            if let Some(&j) = id_to_index.get(dependency.as_str()) {
                indegree[i] += 1;
                dependents[j].push(i);
            }
        }
    }

    let mut queue: VecDeque<usize> = (0..operations.len())
        .filter(|&i| indegree[i] == 0)
        .collect();
    let mut visited = 0;

    while let Some(i) = queue.pop_front() {
        visited += 1;
        for &dependent in &dependents[i] {
            indegree[dependent] -= 1;
            if indegree[dependent] == 0 {
                queue.push_back(dependent);
            }
        }
    }

    visited != operations.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discord::channels::{OverwriteInfo, OverwriteTarget};
    use crate::operations::OperationState;

    fn channel(id: u64, name: &str, kind: ChannelKind, parent: Option<u64>) -> ChannelInfo {
        ChannelInfo {
            id,
            name: name.to_string(),
            kind,
            position: 0,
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

    fn plan(operations: Vec<Operation>) -> Plan {
        Plan::new_pending("plan-1".to_string(), 100, 1, operations)
    }

    fn create_channel_op(id: &str, channel_id: u64) -> Operation {
        Operation {
            id: id.to_string(),
            r#type: OperationType::RenameChannel {
                channel_id,
                new_name: "nuevo nombre".to_string(),
            },
            reason: "prueba".to_string(),
            depends_on: Vec::new(),
            state: OperationState::Pending,
            last_error: None,
        }
    }

    #[test]
    fn valid_plan_passes() {
        let snapshot = snapshot(vec![channel(1, "general", ChannelKind::Text, None)]);
        let plan = plan(vec![Operation {
            id: "op-1".to_string(),
            r#type: OperationType::RenameChannel {
                channel_id: 1,
                new_name: "chat".to_string(),
            },
            reason: "renombrar canal principal".to_string(),
            depends_on: Vec::new(),
            state: OperationState::Pending,
            last_error: None,
        }]);

        let report = validate_plan(&plan, &snapshot, true);
        assert!(report.valid, "plan válido: {:?}", report.errors);
    }

    #[test]
    fn unknown_channel_id_is_rejected() {
        let snapshot = snapshot(vec![channel(1, "general", ChannelKind::Text, None)]);
        let plan = plan(vec![create_channel_op("op-1", 999)]);

        let report = validate_plan(&plan, &snapshot, true);
        assert!(!report.valid);
        assert!(report.errors.iter().any(|e| matches!(
            e,
            ValidationError::UnknownChannel {
                channel_id: 999,
                ..
            }
        )));
    }

    #[test]
    fn empty_plan_is_rejected() {
        let snapshot = snapshot(vec![]);
        let plan = plan(vec![]);

        let report = validate_plan(&plan, &snapshot, true);
        assert!(!report.valid);
        assert!(matches!(report.errors[0], ValidationError::EmptyPlan));
    }

    #[test]
    fn too_many_operations_are_rejected() {
        let snapshot = snapshot(vec![]);
        let mut operations = Vec::new();
        for i in 0..MAX_OPERATIONS_PER_PLAN + 1 {
            operations.push(Operation {
                id: format!("op-{i}"),
                r#type: OperationType::CreateCategory {
                    name: format!("Cat {i}"),
                    position: None,
                },
                reason: "prueba".to_string(),
                depends_on: Vec::new(),
                state: OperationState::Pending,
                last_error: None,
            });
        }
        let plan = plan(operations);

        let report = validate_plan(&plan, &snapshot, true);
        assert!(!report.valid);
        assert!(matches!(
            report.errors[0],
            ValidationError::TooManyOperations { .. }
        ));
    }

    #[test]
    fn unknown_dependency_is_rejected() {
        let snapshot = snapshot(vec![]);
        let plan = plan(vec![Operation {
            id: "op-1".to_string(),
            r#type: OperationType::CreateCategory {
                name: "Cat".to_string(),
                position: None,
            },
            reason: "prueba".to_string(),
            depends_on: vec!["no-existe".to_string()],
            state: OperationState::Pending,
            last_error: None,
        }]);

        let report = validate_plan(&plan, &snapshot, true);
        assert!(!report.valid);
        assert!(
            report
                .errors
                .iter()
                .any(|e| matches!(e, ValidationError::UnknownDependency { .. }))
        );
    }

    #[test]
    fn circular_dependency_is_rejected() {
        let snapshot = snapshot(vec![]);
        let plan = plan(vec![
            Operation {
                id: "a".to_string(),
                r#type: OperationType::CreateCategory {
                    name: "Cat A".to_string(),
                    position: None,
                },
                reason: "prueba".to_string(),
                depends_on: vec!["b".to_string()],
                state: OperationState::Pending,
                last_error: None,
            },
            Operation {
                id: "b".to_string(),
                r#type: OperationType::CreateCategory {
                    name: "Cat B".to_string(),
                    position: None,
                },
                reason: "prueba".to_string(),
                depends_on: vec!["a".to_string()],
                state: OperationState::Pending,
                last_error: None,
            },
        ]);

        let report = validate_plan(&plan, &snapshot, true);
        assert!(!report.valid);
        assert!(matches!(
            report.errors[0],
            ValidationError::CircularDependency
        ));
    }

    #[test]
    fn parent_must_be_a_category() {
        let snapshot = snapshot(vec![
            channel(1, "general", ChannelKind::Text, None),
            channel(2, "canal hijo", ChannelKind::Text, None),
        ]);
        // Mover el canal 2 como padre del canal 1, pero 2 no es categoría.
        let plan = plan(vec![Operation {
            id: "op-1".to_string(),
            r#type: OperationType::MoveChannel {
                channel_id: 1,
                new_parent_id: Some(2),
                new_position: None,
            },
            reason: "prueba".to_string(),
            depends_on: Vec::new(),
            state: OperationState::Pending,
            last_error: None,
        }]);

        let report = validate_plan(&plan, &snapshot, true);
        assert!(!report.valid);
        assert!(
            report
                .errors
                .iter()
                .any(|e| matches!(e, ValidationError::ParentIsNotCategory { parent_id: 2, .. }))
        );
    }

    #[test]
    fn empty_name_is_rejected() {
        let snapshot = snapshot(vec![channel(1, "general", ChannelKind::Text, None)]);
        let plan = plan(vec![Operation {
            id: "op-1".to_string(),
            r#type: OperationType::RenameChannel {
                channel_id: 1,
                new_name: "   ".to_string(),
            },
            reason: "prueba".to_string(),
            depends_on: Vec::new(),
            state: OperationState::Pending,
            last_error: None,
        }]);

        let report = validate_plan(&plan, &snapshot, true);
        assert!(!report.valid);
        assert!(
            report
                .errors
                .iter()
                .any(|e| matches!(e, ValidationError::InvalidName { .. }))
        );
    }

    #[test]
    fn name_too_long_is_rejected() {
        let snapshot = snapshot(vec![channel(1, "general", ChannelKind::Text, None)]);
        let long_name = "a".repeat(DISCORD_NAME_MAX_LEN + 1);
        let plan = plan(vec![Operation {
            id: "op-1".to_string(),
            r#type: OperationType::RenameChannel {
                channel_id: 1,
                new_name: long_name.clone(),
            },
            reason: "prueba".to_string(),
            depends_on: Vec::new(),
            state: OperationState::Pending,
            last_error: None,
        }]);

        let report = validate_plan(&plan, &snapshot, true);
        assert!(!report.valid);
        assert!(
            report.errors.iter().any(
                |e| matches!(e, ValidationError::InvalidName { name, .. } if *name == long_name)
            )
        );
    }

    #[test]
    fn self_move_is_rejected() {
        let snapshot = snapshot(vec![channel(1, "general", ChannelKind::Text, None)]);
        let plan = plan(vec![Operation {
            id: "op-1".to_string(),
            r#type: OperationType::MoveChannel {
                channel_id: 1,
                new_parent_id: Some(1),
                new_position: None,
            },
            reason: "prueba".to_string(),
            depends_on: Vec::new(),
            state: OperationState::Pending,
            last_error: None,
        }]);

        let report = validate_plan(&plan, &snapshot, true);
        assert!(!report.valid);
        assert!(matches!(
            report.errors[0],
            ValidationError::SelfMove { channel_id: 1, .. }
        ));
    }

    #[test]
    fn delete_requires_confirmation_flag() {
        let snapshot = snapshot(vec![channel(1, "general", ChannelKind::Text, None)]);
        let plan = plan(vec![Operation {
            id: "op-1".to_string(),
            r#type: OperationType::DeleteChannel { channel_id: 1 },
            reason: "prueba".to_string(),
            depends_on: Vec::new(),
            state: OperationState::Pending,
            last_error: None,
        }]);

        // Sin confirmación de destrucción requerida => error.
        let report = validate_plan(&plan, &snapshot, true);
        assert!(!report.valid);
        assert!(matches!(
            report.errors[0],
            ValidationError::DestructiveWithoutConfirmation { channel_id: 1, .. }
        ));

        // Con confirmación => válido.
        let report = validate_plan(&plan, &snapshot, false);
        assert!(
            report.valid,
            "plan válido con confirmación: {:?}",
            report.errors
        );
    }

    #[test]
    fn unknown_kind_for_creation_is_rejected() {
        let snapshot = snapshot(vec![]);
        let plan = plan(vec![Operation {
            id: "op-1".to_string(),
            r#type: OperationType::CreateChannel {
                name: "nuevo".to_string(),
                kind: ChannelKind::Category,
                parent_id: None,
                position: None,
                topic: None,
                nsfw: false,
            },
            reason: "prueba".to_string(),
            depends_on: Vec::new(),
            state: OperationState::Pending,
            last_error: None,
        }]);

        let report = validate_plan(&plan, &snapshot, false);
        assert!(!report.valid);
        assert!(matches!(
            report.errors[0],
            ValidationError::InvalidChannelKind { .. }
        ));
    }

    #[test]
    fn overwrites_are_ignored_in_validation_but_stored() {
        let snapshot = snapshot(vec![channel(1, "general", ChannelKind::Text, None)]);
        let plan = plan(vec![Operation {
            id: "op-1".to_string(),
            r#type: OperationType::RenameChannel {
                channel_id: 1,
                new_name: "chat".to_string(),
            },
            reason: "prueba".to_string(),
            depends_on: Vec::new(),
            state: OperationState::Pending,
            last_error: None,
        }]);
        // El canal tiene sobrescrituras; la validación no debe fallar por eso.
        let mut snapshot_with_overwrites = snapshot;
        snapshot_with_overwrites.channels[0]
            .permission_overwrites
            .push(OverwriteInfo {
                target: OverwriteTarget::Role(5),
                allow: 1,
                deny: 0,
            });

        let report = validate_plan(&plan, &snapshot_with_overwrites, false);
        assert!(report.valid);
    }

    #[test]
    fn unknown_parent_channel_is_rejected() {
        let snapshot = snapshot(vec![channel(1, "general", ChannelKind::Text, None)]);
        let plan = plan(vec![Operation {
            id: "op-1".to_string(),
            r#type: OperationType::CreateChannel {
                name: "hijo".to_string(),
                kind: ChannelKind::Text,
                parent_id: Some(999),
                position: None,
                topic: None,
                nsfw: false,
            },
            reason: "prueba".to_string(),
            depends_on: Vec::new(),
            state: OperationState::Pending,
            last_error: None,
        }]);

        let report = validate_plan(&plan, &snapshot, false);
        assert!(!report.valid);
        assert!(matches!(
            report.errors[0],
            ValidationError::UnknownChannel {
                channel_id: 999,
                ..
            }
        ));
    }

    #[test]
    fn bot_without_manage_channels_is_rejected() {
        let snapshot = snapshot(vec![channel(1, "general", ChannelKind::Text, None)]);
        let plan = plan(vec![create_channel_op("op-1", 1)]);
        let authority = BotAuthority {
            can_manage_channels: false,
            ..Default::default()
        };

        let report = validate_plan_with_authority(&plan, &snapshot, false, Some(&authority));

        assert!(!report.valid);
        assert!(report.errors.iter().any(|error| matches!(
            error,
            ValidationError::MissingBotPermission { operation_id, .. }
                if operation_id == "op-1"
        )));
    }

    #[test]
    fn bot_with_manage_channels_passes_authority_check() {
        let snapshot = snapshot(vec![channel(1, "general", ChannelKind::Text, None)]);
        let plan = plan(vec![create_channel_op("op-1", 1)]);
        let authority = BotAuthority {
            can_manage_channels: true,
            top_role_position: 5,
            target_roles: Vec::new(),
        };

        let report = validate_plan_with_authority(&plan, &snapshot, false, Some(&authority));

        assert!(
            report.valid,
            "plan válido con permisos: {:?}",
            report.errors
        );
    }

    #[test]
    fn role_at_or_above_bot_hierarchy_is_rejected() {
        let snapshot = snapshot(vec![]);
        let plan = plan(vec![Operation {
            id: "op-1".to_string(),
            r#type: OperationType::CreateCategory {
                name: "Roles".to_string(),
                position: None,
            },
            reason: "prueba".to_string(),
            depends_on: Vec::new(),
            state: OperationState::Pending,
            last_error: None,
        }]);
        let authority = BotAuthority {
            can_manage_channels: true,
            top_role_position: 5,
            target_roles: vec![
                RoleTarget {
                    id: 10,
                    name: "Administrador".to_string(),
                    position: 8,
                },
                RoleTarget {
                    id: 11,
                    name: "Miembro".to_string(),
                    position: 2,
                },
            ],
        };

        let report = validate_plan_with_authority(&plan, &snapshot, false, Some(&authority));

        assert!(!report.valid);
        let hierarchy_errors: Vec<_> = report
            .errors
            .iter()
            .filter(|error| matches!(error, ValidationError::RoleAboveBotHierarchy { .. }))
            .collect();
        assert_eq!(hierarchy_errors.len(), 1);
        assert!(matches!(
            hierarchy_errors[0],
            ValidationError::RoleAboveBotHierarchy {
                role_id: 10,
                role_position: 8,
                bot_top_position: 5,
                ..
            }
        ));
    }
}
