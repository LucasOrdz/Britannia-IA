//! Ejecución real de planes aprobados y verificación posterior (Fase 5).
//!
//! Orquesta el paso `Approved -> Executing -> Completed/Failed` en SQLite,
//! aplica las operaciones con `serenity`, vuelve a leer los canales del
//! servidor y compara lo real con lo esperado.

use std::fmt::Write as _;

use poise::serenity_prelude as serenity;
use serenity::GuildId;
use sqlx::SqlitePool;

use crate::database::StoredPlan;
use crate::database::repository::{self, PlanTransitionOutcome};
use crate::discord::channels::from_guild_channel;
use crate::discord::guild::GuildSnapshot;
use crate::operations::executor::{ExecutionResult, Executor, SerenityOperator};
use crate::operations::plan::{Operation, OperationState, OperationType, Plan, PlanState};
use crate::operations::verification::{
    VerificationDifference, VerificationReport, verify_execution,
};

const DISCORD_MESSAGE_LIMIT: usize = 2000;

/// Resultado completo de ejecutar y verificar un plan aprobado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanExecutionReport {
    pub plan: Plan,
    pub execution: ExecutionResult,
    pub verification: VerificationReport,
}

impl PlanExecutionReport {
    /// Mensaje legible para Discord con lo aplicado, los fallos y la
    /// verificación posterior.
    pub fn to_discord_message(&self) -> String {
        format_execution_report(self)
    }
}

/// Lee los canales actuales del servidor directamente desde la API de Discord.
async fn read_snapshot(
    http: &serenity::http::Http,
    guild_id: u64,
) -> Result<GuildSnapshot, String> {
    let channels = GuildId::new(guild_id)
        .channels(http)
        .await
        .map_err(|error| format!("no se pudo leer el servidor desde Discord: {error}"))?;

    let mut channels: Vec<_> = channels.values().map(from_guild_channel).collect();
    channels.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.id.cmp(&b.id)));

    Ok(GuildSnapshot {
        id: guild_id,
        name: String::new(),
        owner_id: 0,
        role_count: 0,
        channels,
    })
}

/// Ejecuta un plan que ya fue aprobado en SQLite y verifica el resultado.
///
/// El estado se persiste como `Executing` antes de tocar Discord y como
/// `Completed` o `Failed` al terminar, junto con el estado de cada operación.
pub async fn execute_approved_plan(
    serenity_ctx: &serenity::Context,
    db: &SqlitePool,
    stored: &StoredPlan,
) -> Result<PlanExecutionReport, String> {
    let http = serenity_ctx.http.clone();
    let guild_id = stored.guild_id;

    let before = read_snapshot(http.as_ref(), guild_id).await?;

    let executing = match repository::transition_plan_state(
        db,
        guild_id,
        &stored.id,
        stored.version,
        &[PlanState::Approved],
        PlanState::Executing,
    )
    .await
    .map_err(|error| format!("no se pudo marcar el plan como ejecutando: {error}"))?
    {
        PlanTransitionOutcome::Updated(updated) => *updated,
        PlanTransitionOutcome::NotFound => {
            return Err("el plan ya no existe en este servidor".to_string());
        }
        PlanTransitionOutcome::VersionMismatch { current_version } => {
            return Err(format!(
                "la versión del plan cambió (actual: {current_version})"
            ));
        }
        PlanTransitionOutcome::NotAllowed { current_state } => {
            return Err(format!(
                "el plan no está aprobado (estado actual: {current_state})"
            ));
        }
    };

    let mut plan = executing.plan;
    let operator = SerenityOperator::new(http.clone());
    let executor = Executor::default();
    let mut execution = executor.execute(&operator, guild_id, &mut plan).await;

    let verification = match read_snapshot(http.as_ref(), guild_id).await {
        Ok(after) => verify_execution(&before, &after, &plan, &execution.created_ids),
        Err(error) => VerificationReport {
            checked: 0,
            differences: vec![VerificationDifference {
                operation_id: "*".to_string(),
                message: error,
            }],
        },
    };

    if !verification.verified() {
        plan.state = PlanState::Failed;
        execution.final_plan_state = PlanState::Failed;
    }

    let persisted = repository::save_plan_progress(db, &plan)
        .await
        .map_err(|error| {
            format!("el plan se ejecutó, pero no se pudo guardar su estado: {error}")
        })?;
    if !persisted {
        return Err(
            "el plan se ejecutó, pero ya no existe o cambió de versión en SQLite".to_string(),
        );
    }

    Ok(PlanExecutionReport {
        plan,
        execution,
        verification,
    })
}

/// Formatea el reporte de ejecución y verificación para Discord.
pub fn format_execution_report(report: &PlanExecutionReport) -> String {
    let mut message = String::new();
    let _ = writeln!(
        message,
        "**Resultado del plan `{}`** · estado final: **{}**",
        report.plan.id.replace('`', "'"),
        report.plan.state
    );
    let _ = writeln!(
        message,
        "Operaciones: {} hechas · {} fallidas · {} omitidas",
        report.execution.succeeded_count(),
        report.execution.failed_count(),
        report.execution.skipped_count()
    );

    let mut applied: Vec<String> = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    for outcome in &report.execution.outcomes {
        let operation = report
            .plan
            .operations
            .iter()
            .find(|operation| operation.id == outcome.operation_id);
        let description = operation
            .map(describe_operation)
            .unwrap_or_else(|| outcome.operation_id.replace('`', "'"));
        match outcome.state {
            OperationState::Done => applied.push(format!(
                "- ✅ `{}`: {description}",
                outcome.operation_id.replace('`', "'")
            )),
            OperationState::Failed => problems.push(format!(
                "- ❌ `{}`: {description} — {}",
                outcome.operation_id.replace('`', "'"),
                outcome.error.as_deref().unwrap_or("error desconocido")
            )),
            OperationState::Skipped => problems.push(format!(
                "- ⏭️ `{}`: {description} — {}",
                outcome.operation_id.replace('`', "'"),
                outcome.error.as_deref().unwrap_or("omitida")
            )),
            OperationState::Pending | OperationState::Running => problems.push(format!(
                "- ⚠️ `{}`: {description} — no llegó a ejecutarse",
                outcome.operation_id.replace('`', "'")
            )),
        }
    }

    if !applied.is_empty() {
        message.push_str("\n**Aplicado correctamente:**\n");
        for line in applied {
            let _ = writeln!(message, "{line}");
        }
    }
    if !problems.is_empty() {
        message.push_str("\n**Fallos u operaciones no aplicadas:**\n");
        for line in problems {
            let _ = writeln!(message, "{line}");
        }
    }

    if report.verification.verified() {
        let _ = writeln!(
            message,
            "\n✅ **Verificación posterior:** {} operación(es) comprobada(s) contra el servidor; todo coincide con lo esperado.",
            report.verification.checked
        );
    } else {
        let _ = writeln!(
            message,
            "\n⚠️ **Verificación posterior:** se encontraron {} diferencia(s) entre el estado real y el esperado:",
            report.verification.differences.len()
        );
        for difference in &report.verification.differences {
            let _ = writeln!(
                message,
                "- `{}`: {}",
                difference.operation_id.replace('`', "'"),
                difference.message
            );
        }
    }

    truncate_message(message, DISCORD_MESSAGE_LIMIT)
}

fn describe_operation(operation: &Operation) -> String {
    match &operation.r#type {
        OperationType::CreateCategory { name, .. } => {
            format!("crear categoría '{name}'")
        }
        OperationType::CreateChannel { name, kind, .. } => {
            format!("crear canal '{}' ({})", name, kind.label())
        }
        OperationType::RenameChannel {
            channel_id,
            new_name,
        } => format!("renombrar canal {channel_id} a '{new_name}'"),
        OperationType::MoveChannel {
            channel_id,
            new_parent_id,
            ..
        } => match new_parent_id {
            Some(parent_id) => format!("mover canal {channel_id} a categoría {parent_id}"),
            None => format!("mover canal {channel_id} sin categoría"),
        },
        OperationType::DeleteChannel { channel_id } => format!("eliminar canal {channel_id}"),
    }
}

fn truncate_message(mut message: String, max_chars: usize) -> String {
    if message.chars().count() <= max_chars {
        return message;
    }
    let suffix = "\n… (reporte truncado)";
    let keep = max_chars.saturating_sub(suffix.chars().count());
    let cut = message
        .char_indices()
        .nth(keep)
        .map(|(index, _)| index)
        .unwrap_or(message.len());
    message.truncate(cut);
    message.push_str(suffix);
    message
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    use crate::discord::channels::ChannelKind;
    use crate::operations::executor::ExecutionOutcome;

    #[test]
    fn report_lists_applied_operations_and_successful_verification() {
        let plan = Plan::new_pending(
            "plan-1".to_string(),
            100,
            1,
            vec![Operation {
                id: "op-1".to_string(),
                r#type: OperationType::RenameChannel {
                    channel_id: 1,
                    new_name: "chat".to_string(),
                },
                reason: "prueba".to_string(),
                depends_on: Vec::new(),
                state: OperationState::Done,
                last_error: None,
            }],
        );
        let report = PlanExecutionReport {
            plan,
            execution: ExecutionResult {
                plan_id: "plan-1".to_string(),
                final_plan_state: PlanState::Completed,
                outcomes: vec![ExecutionOutcome {
                    operation_id: "op-1".to_string(),
                    state: OperationState::Done,
                    error: None,
                    created_id: None,
                }],
                created_ids: BTreeMap::new(),
            },
            verification: VerificationReport {
                checked: 1,
                differences: Vec::new(),
            },
        };

        let message = report.to_discord_message();
        assert!(message.contains("Aplicado correctamente"));
        assert!(message.contains("Verificación posterior"));
        assert!(message.contains("todo coincide"));
    }

    #[test]
    fn report_shows_differences_and_failures() {
        let plan = Plan::new_pending(
            "plan-1".to_string(),
            100,
            1,
            vec![Operation {
                id: "op-1".to_string(),
                r#type: OperationType::DeleteChannel { channel_id: 3 },
                reason: "prueba".to_string(),
                depends_on: Vec::new(),
                state: OperationState::Failed,
                last_error: Some("sin permisos".to_string()),
            }],
        );
        let report = PlanExecutionReport {
            plan,
            execution: ExecutionResult {
                plan_id: "plan-1".to_string(),
                final_plan_state: PlanState::Failed,
                outcomes: vec![ExecutionOutcome {
                    operation_id: "op-1".to_string(),
                    state: OperationState::Failed,
                    error: Some("sin permisos".to_string()),
                    created_id: None,
                }],
                created_ids: BTreeMap::new(),
            },
            verification: VerificationReport {
                checked: 0,
                differences: vec![VerificationDifference {
                    operation_id: "op-1".to_string(),
                    message: "la operación falló: sin permisos".to_string(),
                }],
            },
        };

        let message = report.to_discord_message();
        assert!(message.contains("sin permisos"));
        assert!(message.contains("diferencia(s)"));
        assert!(!message.contains("todo coincide"));
    }

    #[test]
    fn channel_kind_is_used_in_created_channel_description() {
        let operation = Operation {
            id: "op".to_string(),
            r#type: OperationType::CreateChannel {
                name: "voz".to_string(),
                kind: ChannelKind::Voice,
                parent_id: None,
                position: None,
                topic: None,
                nsfw: false,
            },
            reason: "prueba".to_string(),
            depends_on: Vec::new(),
            state: OperationState::Done,
            last_error: None,
        };
        assert!(describe_operation(&operation).contains("voz"));
    }
}
