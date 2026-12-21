//! Modelos de persistencia (Fase 4).
//!
//! `StoredPlan` es un plan validado junto con los metadatos de su fila en
//! SQLite. El plan tipado completo se guarda como JSON en `plans.plan_json`
//! y se reconstruye al leerlo.

use crate::operations::plan::{Plan, PlanState};

/// Un plan guardado en SQLite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPlan {
    /// Identificador del plan dentro del servidor.
    pub id: String,
    /// Servidor al que pertenece (aislamiento por servidor).
    pub guild_id: u64,
    /// Versión del plan.
    pub version: u32,
    /// Estado del plan (coincide con el del JSON).
    pub state: PlanState,
    /// Plan tipado reconstruido desde `plan_json`.
    pub plan: Plan,
    /// Usuario de Discord que originó el plan.
    pub created_by: u64,
    /// Momento de creación en UTC (ISO-8601).
    pub created_at: String,
    /// Momento de la última actualización en UTC (ISO-8601).
    pub updated_at: String,
}

impl StoredPlan {
    /// Número de operaciones del plan.
    pub fn operation_count(&self) -> usize {
        self.plan.operations.len()
    }
}
