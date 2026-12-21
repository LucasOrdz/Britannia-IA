//! Modelo de datos de los planes y sus operaciones (Fase 4).
//!
//! Un plan es una lista de operaciones tipadas que la IA propone y Rust
//! valida antes de ejecutar. Cada operación referencia a canales o
//! categorías por su ID real de Discord, nunca por nombre inventado.

use std::time::SystemTime;

use crate::discord::channels::ChannelKind;

/// Identificador único de una operación dentro de un plan.
pub type OperationId = String;
/// Identificador de un plan.
pub type PlanId = String;
/// Identificador de un servidor de Discord.
pub type GuildId = u64;

/// Estado de un plan, siguiendo el ciclo de vida del AGENTS.md.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanState {
    #[default]
    /// La IA propuso el plan y Rust lo validó; pendiente de aprobación.
    Pending,
    /// El usuario autorizado lo aprobó.
    Approved,
    /// Se está ejecutando (snapshot guardado antes).
    Executing,
    /// Todas las operaciones terminaron y se verificaron.
    Completed,
    /// Falló una operación crítica y se detuvieron las siguientes.
    Failed,
    /// El usuario rechazó o canceló el plan.
    Cancelled,
}

impl PlanState {
    /// Clave estable en inglés para guardar en SQLite.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Executing => "executing",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

impl std::fmt::Display for PlanState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pending => write!(f, "pendiente"),
            Self::Approved => write!(f, "aprobado"),
            Self::Executing => write!(f, "ejecutando"),
            Self::Completed => write!(f, "completado"),
            Self::Failed => write!(f, "fallido"),
            Self::Cancelled => write!(f, "cancelado"),
        }
    }
}

/// Estado individual de cada operación dentro de un plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationState {
    #[default]
    /// Esperando a ejecutarse (o a que se resuelvan sus dependencias).
    Pending,
    /// Actualmente en ejecución.
    Running,
    /// Terminado con éxito.
    Done,
    /// No se pudo ejecutar y se detuvieron las dependientes.
    Failed,
    /// Se omitió porque una operación previa falló.
    Skipped,
}

impl OperationState {
    /// Clave estable en inglés para guardar en SQLite.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }
}

impl std::fmt::Display for OperationState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pending => write!(f, "pendiente"),
            Self::Running => write!(f, "ejecutando"),
            Self::Done => write!(f, "hecho"),
            Self::Failed => write!(f, "fallido"),
            Self::Skipped => write!(f, "omitido"),
        }
    }
}

/// Tipo de operación que el plan puede contener.
///
/// Todas las variantes usan siempre IDs reales del servidor y nunca
/// nombres inventados para referirse a un recurso existente.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationType {
    /// Crear una categoría nueva.
    CreateCategory { name: String, position: Option<u16> },
    /// Crear un canal de texto, voz u otro tipo dentro de una categoría.
    CreateChannel {
        name: String,
        kind: ChannelKind,
        parent_id: Option<u64>,
        position: Option<u16>,
        topic: Option<String>,
        nsfw: bool,
    },
    /// Renombrar un canal o categoría existente (por ID real).
    RenameChannel { channel_id: u64, new_name: String },
    /// Mover un canal o categoría a otra categoría y/o posición.
    MoveChannel {
        channel_id: u64,
        new_parent_id: Option<u64>,
        new_position: Option<u16>,
    },
    /// Eliminar un canal o categoría (operación destructiva).
    DeleteChannel { channel_id: u64 },
}

/// Una operación individual dentro de un plan.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Operation {
    /// Identificador único de la operación dentro del plan (ej. "op-1").
    pub id: OperationId,
    /// Tipo de operación.
    pub r#type: OperationType,
    /// Motivo legible en español para el usuario.
    pub reason: String,
    /// IDs de operaciones que deben completarse antes que esta.
    pub depends_on: Vec<OperationId>,
    /// Estado actual de la operación.
    pub state: OperationState,
    /// Último error si la operación falló.
    pub last_error: Option<String>,
}

/// Resumen legible del plan, para mostrar al usuario antes de aprobar.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct PlanSummary {
    pub total_operations: usize,
    pub creations: usize,
    pub moves: usize,
    pub renames: usize,
    pub deletions: usize,
    pub destructive_operations: bool,
    pub mass_operations: bool,
}

impl PlanSummary {
    pub fn from_operations(operations: &[Operation]) -> Self {
        let mut summary = Self {
            total_operations: operations.len(),
            ..Default::default()
        };
        for operation in operations {
            match operation.r#type {
                OperationType::CreateCategory { .. } | OperationType::CreateChannel { .. } => {
                    summary.creations += 1;
                }
                OperationType::MoveChannel { .. } => summary.moves += 1,
                OperationType::RenameChannel { .. } => summary.renames += 1,
                OperationType::DeleteChannel { .. } => {
                    summary.deletions += 1;
                    summary.destructive_operations = true;
                }
            }
        }
        // Operación masiva: más de 5 cambios o más de 2 eliminaciones.
        summary.mass_operations = summary.total_operations > 5 || summary.deletions > 2;
        summary
    }
}

/// Un plan completo propuesto por la IA y validado por Rust.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Plan {
    /// Identificador único del plan.
    pub id: PlanId,
    /// ID del servidor de Discord al que aplica.
    pub guild_id: GuildId,
    /// Versión del plan (se incrementa en cada regeneración).
    pub version: u32,
    /// Estado del plan.
    pub state: PlanState,
    /// Operaciones a ejecutar, en orden lógico (las dependencias van primero).
    pub operations: Vec<Operation>,
    /// Resumen para mostrar al usuario.
    pub summary: PlanSummary,
    /// Momento de creación del plan.
    pub created_at: SystemTime,
    /// Momento de aprobación, si corresponde.
    pub approved_at: Option<SystemTime>,
}

impl Plan {
    /// Crea un plan pendiente a partir de una propuesta de la IA.
    pub fn new_pending(
        id: PlanId,
        guild_id: GuildId,
        version: u32,
        operations: Vec<Operation>,
    ) -> Self {
        let summary = PlanSummary::from_operations(&operations);
        Self {
            id,
            guild_id,
            version,
            state: PlanState::Pending,
            operations,
            summary,
            created_at: SystemTime::now(),
            approved_at: None,
        }
    }

    /// Devuelve las operaciones que aún no se han ejecutado y cuyas
    /// dependencias ya están hechas, en orden de aparición.
    pub fn next_operations(&self) -> Vec<&Operation> {
        let done: Vec<&Operation> = self
            .operations
            .iter()
            .filter(|op| op.state == OperationState::Done)
            .collect();
        let done_ids: Vec<&str> = done.iter().map(|op| op.id.as_str()).collect();

        self.operations
            .iter()
            .filter(|op| op.state == OperationState::Pending)
            .filter(|op| {
                op.depends_on
                    .iter()
                    .all(|dep| done_ids.contains(&dep.as_str()))
            })
            .collect()
    }

    /// Devuelve las operaciones ya completadas.
    pub fn completed_operations(&self) -> Vec<&Operation> {
        self.operations
            .iter()
            .filter(|op| op.state == OperationState::Done)
            .collect()
    }

    /// Devuelve las operaciones fallidas.
    pub fn failed_operations(&self) -> Vec<&Operation> {
        self.operations
            .iter()
            .filter(|op| op.state == OperationState::Failed)
            .collect()
    }

    /// Indica si el plan ya se puede considerar terminado (todas hechas o
    /// todas las posibles falladas/omitidas).
    pub fn is_finished(&self) -> bool {
        self.operations.iter().all(|op| {
            matches!(
                op.state,
                OperationState::Done | OperationState::Failed | OperationState::Skipped
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(id: &str, r#type: OperationType) -> Operation {
        Operation {
            id: id.to_string(),
            r#type,
            reason: "prueba".to_string(),
            depends_on: Vec::new(),
            state: OperationState::Pending,
            last_error: None,
        }
    }

    #[test]
    fn summary_counts_operation_types() {
        let operations = vec![
            op(
                "a",
                OperationType::CreateCategory {
                    name: "Cat".to_string(),
                    position: None,
                },
            ),
            op(
                "b",
                OperationType::CreateChannel {
                    name: "canal".to_string(),
                    kind: ChannelKind::Text,
                    parent_id: None,
                    position: None,
                    topic: None,
                    nsfw: false,
                },
            ),
            op(
                "c",
                OperationType::RenameChannel {
                    channel_id: 1,
                    new_name: "nuevo".to_string(),
                },
            ),
            op(
                "d",
                OperationType::MoveChannel {
                    channel_id: 2,
                    new_parent_id: None,
                    new_position: None,
                },
            ),
            op("e", OperationType::DeleteChannel { channel_id: 3 }),
            op("f", OperationType::DeleteChannel { channel_id: 4 }),
            op("g", OperationType::DeleteChannel { channel_id: 5 }),
        ];

        let summary = PlanSummary::from_operations(&operations);

        assert_eq!(summary.total_operations, 7);
        assert_eq!(summary.creations, 2);
        assert_eq!(summary.moves, 1);
        assert_eq!(summary.renames, 1);
        assert_eq!(summary.deletions, 3);
        assert!(summary.destructive_operations);
        assert!(summary.mass_operations);
    }

    #[test]
    fn next_operations_respects_dependencies() {
        let operations = vec![
            op(
                "op-1",
                OperationType::CreateCategory {
                    name: "Cat".to_string(),
                    position: None,
                },
            ),
            op(
                "op-2",
                OperationType::CreateChannel {
                    name: "canal".to_string(),
                    kind: ChannelKind::Text,
                    parent_id: None,
                    position: None,
                    topic: None,
                    nsfw: false,
                },
            ),
            op(
                "op-3",
                OperationType::CreateChannel {
                    name: "canal 2".to_string(),
                    kind: ChannelKind::Text,
                    parent_id: None,
                    position: None,
                    topic: None,
                    nsfw: false,
                },
            ),
        ];
        // op-2 y op-3 dependen de op-1 (crear categoría primero).
        let mut operations = operations;
        operations[1].depends_on = vec!["op-1".to_string()];
        operations[2].depends_on = vec!["op-1".to_string()];

        let plan = Plan::new_pending("plan-1".to_string(), 100, 1, operations);

        let next = plan.next_operations();
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].id, "op-1");
    }

    #[test]
    fn plan_is_finished_when_all_operations_are_terminal() {
        let mut operations = vec![op(
            "a",
            OperationType::CreateChannel {
                name: "c".to_string(),
                kind: ChannelKind::Text,
                parent_id: None,
                position: None,
                topic: None,
                nsfw: false,
            },
        )];
        operations[0].state = OperationState::Done;

        let plan = Plan::new_pending("plan-1".to_string(), 100, 1, operations);
        assert!(plan.is_finished());
    }

    #[test]
    fn plan_not_finished_with_pending_operations() {
        let operations = vec![op(
            "a",
            OperationType::CreateChannel {
                name: "c".to_string(),
                kind: ChannelKind::Text,
                parent_id: None,
                position: None,
                topic: None,
                nsfw: false,
            },
        )];
        let plan = Plan::new_pending("plan-1".to_string(), 100, 1, operations);
        assert!(!plan.is_finished());
    }
}
