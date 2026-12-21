//! Planificación y ejecución de cambios en el servidor (Fase 4).
//!
//! La IA propone un plan en JSON; este módulo lo valida contra la
//! instantánea real del servidor, lo guarda, lo ejecuta respetando
//! dependencias y registra el resultado. Nada se ejecuta sin la
//! aprobación explícita del usuario.

pub mod approval;
pub mod executor;
pub mod plan;
pub mod validation;

pub use approval::ApprovalFlow;
pub use executor::{ExecutionOutcome, ExecutionResult, Executor};
pub use plan::{Operation, OperationState, OperationType, Plan, PlanState, PlanSummary};
pub use validation::{
    BotAuthority, RoleTarget, ValidationError, ValidationReport, validate_plan,
    validate_plan_with_authority,
};
