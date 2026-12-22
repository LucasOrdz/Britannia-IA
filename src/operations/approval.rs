//! Flujo de aprobación y confirmación de planes (Fase 4).
//!
//! Un plan no se ejecuta hasta que un usuario autorizado lo apruebe. Las
//! operaciones destructivas (eliminaciones) y los planes masivos requieren
//! una confirmación adicional y específica. Si falta confirmación, el plan
//! se queda en modo de solo lectura / vista previa.

use crate::operations::plan::{Plan, PlanState};
use crate::operations::validation::ValidationReport;

/// Resultado de intentar aprobar un plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalOutcome {
    /// El plan fue aprobado y está listo para ejecutarse.
    Approved,
    /// El plan requiere confirmación adicional por operaciones destructivas.
    RequiresDestructiveConfirmation {
        /// IDs de las operaciones de eliminación pendientes de confirmar.
        destructive_operation_ids: Vec<String>,
    },
    /// El plan requiere confirmación adicional por ser una operación masiva.
    RequiresMassConfirmation {
        /// Número total de operaciones.
        operation_count: usize,
    },
    /// El plan ya fue aprobado o no está en estado pendiente.
    AlreadyProcessed,
    /// El plan no es válido: no se puede aprobar.
    Invalid { report: ValidationReport },
}

/// Resultado de confirmar operaciones destructivas o masivas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmationOutcome {
    /// La confirmación fue aceptada y el plan queda aprobado.
    Confirmed,
    /// La confirmación fue rechazada: el plan queda cancelado.
    Rejected,
    /// Las eliminaciones se confirmaron, pero el plan también es masivo y
    /// necesita una segunda confirmación con el número exacto de recursos.
    RequiresMassConfirmation { operation_count: usize },
    /// El plan no requiere esta confirmación o ya fue procesado.
    NotApplicable,
}

/// Gestor del flujo de aprobación de un plan.
#[derive(Debug, Clone)]
pub struct ApprovalFlow {
    /// ID del usuario autorizado que aprobó (o debería aprobar) el plan.
    pub approver_user_id: Option<u64>,
    /// ID del servidor al que aplica el plan.
    pub guild_id: u64,
    /// Versión del plan contra la cual se valida la aprobación.
    pub plan_version: u32,
}

impl ApprovalFlow {
    /// Crea un flujo de aprobación para un plan concreto.
    pub fn for_plan(guild_id: u64, plan_version: u32) -> Self {
        Self {
            approver_user_id: None,
            guild_id,
            plan_version,
        }
    }

    /// Intenta aprobar un plan pendiente.
    ///
    /// Valida que:
    /// - el plan esté en estado `Pending`,
    /// - el usuario esté autorizado (`is_authorized`),
    /// - el servidor y la versión coincidan con el plan,
    /// - el plan sea válido según el reporte de validación.
    ///
    /// Si el plan tiene operaciones destructivas o es masivo, devuelve el
    /// estado correspondiente para solicitar confirmación adicional.
    pub fn approve(
        &self,
        plan: &Plan,
        _user_id: u64,
        is_authorized: bool,
        validation: &ValidationReport,
    ) -> ApprovalOutcome {
        if !is_authorized {
            return ApprovalOutcome::Invalid {
                report: ValidationReport {
                    valid: false,
                    errors: vec![crate::operations::validation::ValidationError::EmptyPlan],
                },
            };
        }

        if plan.state != PlanState::Pending {
            return ApprovalOutcome::AlreadyProcessed;
        }

        if plan.guild_id != self.guild_id || plan.version != self.plan_version {
            return ApprovalOutcome::AlreadyProcessed;
        }

        if !validation.valid {
            return ApprovalOutcome::Invalid {
                report: validation.clone(),
            };
        }

        // Operaciones destructivas (eliminaciones) requieren confirmación extra.
        let destructive: Vec<&str> = plan
            .operations
            .iter()
            .filter(|op| {
                matches!(
                    op.r#type,
                    crate::operations::plan::OperationType::DeleteChannel { .. }
                )
            })
            .map(|op| op.id.as_str())
            .collect();

        if !destructive.is_empty() {
            return ApprovalOutcome::RequiresDestructiveConfirmation {
                destructive_operation_ids: destructive
                    .into_iter()
                    .map(|id| id.to_string())
                    .collect(),
            };
        }

        // Plan masivo requiere confirmación extra.
        if plan.summary.mass_operations {
            return ApprovalOutcome::RequiresMassConfirmation {
                operation_count: plan.summary.total_operations,
            };
        }

        ApprovalOutcome::Approved
    }

    /// Confirma (o rechaza) operaciones destructivas o masivas tras la
    /// aprobación inicial.
    pub fn confirm(
        &self,
        plan: &mut Plan,
        confirmed: bool,
        kind: ConfirmationKind,
    ) -> ConfirmationOutcome {
        if plan.state != PlanState::Pending {
            return ConfirmationOutcome::NotApplicable;
        }

        match kind {
            ConfirmationKind::Destructive { operation_ids } => {
                let pending_destructive: Vec<&str> = plan
                    .operations
                    .iter()
                    .filter(|op| {
                        matches!(
                            op.r#type,
                            crate::operations::plan::OperationType::DeleteChannel { .. }
                        )
                    })
                    .map(|op| op.id.as_str())
                    .collect();

                let all_confirmed = !pending_destructive.is_empty()
                    && pending_destructive.iter().all(|id| {
                        operation_ids
                            .iter()
                            .any(|provided| provided.as_str() == *id)
                    })
                    && operation_ids
                        .iter()
                        .all(|id| pending_destructive.contains(&id.as_str()));

                if !confirmed || !all_confirmed {
                    plan.state = PlanState::Cancelled;
                    return ConfirmationOutcome::Rejected;
                }

                // Si además es masivo, se exige una segunda confirmación con
                // el número exacto de recursos afectados.
                if plan.summary.mass_operations {
                    return ConfirmationOutcome::RequiresMassConfirmation {
                        operation_count: plan.summary.total_operations,
                    };
                }
            }
            ConfirmationKind::Mass { operation_count } => {
                if !confirmed || plan.summary.total_operations != operation_count {
                    plan.state = PlanState::Cancelled;
                    return ConfirmationOutcome::Rejected;
                }
            }
        }

        plan.state = PlanState::Approved;
        plan.approved_at = Some(std::time::SystemTime::now());
        ConfirmationOutcome::Confirmed
    }
}

/// Tipo de confirmación adicional requerida.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmationKind {
    /// Confirmar eliminaciones específicas por su ID de operación.
    Destructive { operation_ids: Vec<String> },
    /// Confirmar un plan masivo indicando la cantidad de operaciones.
    Mass { operation_count: usize },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations::plan::{Operation, OperationState, OperationType};

    fn plan() -> Plan {
        Plan::new_pending(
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
                state: OperationState::Pending,
                last_error: None,
            }],
        )
    }

    fn destructive_plan() -> Plan {
        Plan::new_pending(
            "plan-2".to_string(),
            100,
            1,
            vec![Operation {
                id: "op-del".to_string(),
                r#type: OperationType::DeleteChannel { channel_id: 5 },
                reason: "eliminar canal obsoleto".to_string(),
                depends_on: Vec::new(),
                state: OperationState::Pending,
                last_error: None,
            }],
        )
    }

    fn valid_report() -> ValidationReport {
        ValidationReport {
            valid: true,
            errors: Vec::new(),
        }
    }

    fn invalid_report() -> ValidationReport {
        ValidationReport {
            valid: false,
            errors: vec![crate::operations::validation::ValidationError::EmptyPlan],
        }
    }

    #[test]
    fn approving_a_pending_valid_plan_by_authorized_user_succeeds() {
        let plan = plan();
        let flow = ApprovalFlow::for_plan(100, 1);

        let outcome = flow.approve(&plan, 42, true, &valid_report());
        assert_eq!(outcome, ApprovalOutcome::Approved);
    }

    #[test]
    fn unauthorized_user_cannot_approve() {
        let plan = plan();
        let flow = ApprovalFlow::for_plan(100, 1);

        let outcome = flow.approve(&plan, 42, false, &valid_report());
        assert!(matches!(outcome, ApprovalOutcome::Invalid { .. }));
    }

    #[test]
    fn wrong_guild_or_version_is_rejected() {
        let plan = plan();
        let flow = ApprovalFlow::for_plan(999, 1);

        let outcome = flow.approve(&plan, 42, true, &valid_report());
        assert_eq!(outcome, ApprovalOutcome::AlreadyProcessed);
    }

    #[test]
    fn invalid_plan_cannot_be_approved() {
        let plan = plan();
        let flow = ApprovalFlow::for_plan(100, 1);

        let outcome = flow.approve(&plan, 42, true, &invalid_report());
        assert!(matches!(outcome, ApprovalOutcome::Invalid { .. }));
    }

    #[test]
    fn destructive_plan_requires_confirmation() {
        let plan = destructive_plan();
        let flow = ApprovalFlow::for_plan(100, 1);

        let outcome = flow.approve(&plan, 42, true, &valid_report());
        assert!(matches!(
            outcome,
            ApprovalOutcome::RequiresDestructiveConfirmation { .. }
        ));
    }

    #[test]
    fn confirming_destructive_operations_approves_the_plan() {
        let mut plan = destructive_plan();
        let flow = ApprovalFlow::for_plan(100, 1);

        let outcome = flow.confirm(
            &mut plan,
            true,
            ConfirmationKind::Destructive {
                operation_ids: vec!["op-del".to_string()],
            },
        );
        assert_eq!(outcome, ConfirmationOutcome::Confirmed);
        assert_eq!(plan.state, PlanState::Approved);
    }

    #[test]
    fn rejecting_destructive_confirmation_cancels_the_plan() {
        let mut plan = destructive_plan();
        let flow = ApprovalFlow::for_plan(100, 1);

        let outcome = flow.confirm(
            &mut plan,
            false,
            ConfirmationKind::Destructive {
                operation_ids: vec!["op-del".to_string()],
            },
        );
        assert_eq!(outcome, ConfirmationOutcome::Rejected);
        assert_eq!(plan.state, PlanState::Cancelled);
    }

    #[test]
    fn confirming_wrong_operation_id_is_rejected() {
        let mut plan = destructive_plan();
        let flow = ApprovalFlow::for_plan(100, 1);

        let outcome = flow.confirm(
            &mut plan,
            true,
            ConfirmationKind::Destructive {
                operation_ids: vec!["no-existe".to_string()],
            },
        );
        assert_eq!(outcome, ConfirmationOutcome::Rejected);
        assert_eq!(plan.state, PlanState::Cancelled);
    }

    fn mass_destructive_plan() -> Plan {
        let operations = vec![
            Operation {
                id: "op-del-1".to_string(),
                r#type: OperationType::DeleteChannel { channel_id: 5 },
                reason: "canal obsoleto".to_string(),
                depends_on: Vec::new(),
                state: OperationState::Pending,
                last_error: None,
            },
            Operation {
                id: "op-del-2".to_string(),
                r#type: OperationType::DeleteChannel { channel_id: 6 },
                reason: "canal duplicado".to_string(),
                depends_on: Vec::new(),
                state: OperationState::Pending,
                last_error: None,
            },
            Operation {
                id: "op-del-3".to_string(),
                r#type: OperationType::DeleteChannel { channel_id: 7 },
                reason: "canal vacío".to_string(),
                depends_on: Vec::new(),
                state: OperationState::Pending,
                last_error: None,
            },
        ];
        Plan::new_pending("plan-mass".to_string(), 100, 1, operations)
    }

    #[test]
    fn destructive_plan_without_extra_confirmation_is_not_approved() {
        let plan = destructive_plan();
        let flow = ApprovalFlow::for_plan(100, 1);

        let outcome = flow.approve(&plan, 42, true, &valid_report());
        assert_eq!(
            outcome,
            ApprovalOutcome::RequiresDestructiveConfirmation {
                destructive_operation_ids: vec!["op-del".to_string()]
            }
        );
        assert_eq!(plan.state, PlanState::Pending);
    }

    #[test]
    fn mass_plan_requires_exact_confirmation_count() {
        let mut plan = mass_destructive_plan();
        let flow = ApprovalFlow::for_plan(100, 1);

        let outcome = flow.confirm(
            &mut plan,
            true,
            ConfirmationKind::Mass { operation_count: 2 },
        );
        assert_eq!(outcome, ConfirmationOutcome::Rejected);
        assert_eq!(plan.state, PlanState::Cancelled);

        let mut plan = mass_destructive_plan();
        let outcome = flow.confirm(
            &mut plan,
            true,
            ConfirmationKind::Mass { operation_count: 3 },
        );
        assert_eq!(outcome, ConfirmationOutcome::Confirmed);
        assert_eq!(plan.state, PlanState::Approved);
    }

    #[test]
    fn non_destructive_mass_plan_requires_mass_confirmation() {
        let operations = (0..6)
            .map(|i| Operation {
                id: format!("op-{i}"),
                r#type: OperationType::CreateCategory {
                    name: format!("Cat {i}"),
                    position: None,
                },
                reason: "prueba".to_string(),
                depends_on: Vec::new(),
                state: OperationState::Pending,
                last_error: None,
            })
            .collect();
        let plan = Plan::new_pending("plan-mass".to_string(), 100, 1, operations);
        let flow = ApprovalFlow::for_plan(100, 1);

        let outcome = flow.approve(&plan, 42, true, &valid_report());
        assert!(matches!(
            outcome,
            ApprovalOutcome::RequiresMassConfirmation { operation_count: 6 }
        ));
    }

    #[test]
    fn mass_destructive_plan_needs_two_confirmations() {
        let mut plan = mass_destructive_plan();
        let flow = ApprovalFlow::for_plan(100, 1);

        let outcome = flow.confirm(
            &mut plan,
            true,
            ConfirmationKind::Destructive {
                operation_ids: vec![
                    "op-del-1".to_string(),
                    "op-del-2".to_string(),
                    "op-del-3".to_string(),
                ],
            },
        );
        assert_eq!(
            outcome,
            ConfirmationOutcome::RequiresMassConfirmation { operation_count: 3 }
        );
        assert_eq!(plan.state, PlanState::Pending);

        let outcome = flow.confirm(
            &mut plan,
            true,
            ConfirmationKind::Mass { operation_count: 3 },
        );
        assert_eq!(outcome, ConfirmationOutcome::Confirmed);
        assert_eq!(plan.state, PlanState::Approved);
    }

    #[test]
    fn partial_destructive_confirmation_is_rejected() {
        let mut plan = mass_destructive_plan();
        let flow = ApprovalFlow::for_plan(100, 1);

        let outcome = flow.confirm(
            &mut plan,
            true,
            ConfirmationKind::Destructive {
                operation_ids: vec!["op-del-1".to_string()],
            },
        );
        assert_eq!(outcome, ConfirmationOutcome::Rejected);
        assert_eq!(plan.state, PlanState::Cancelled);
    }

    #[test]
    fn already_approved_plan_cannot_be_confirmed_again() {
        let mut plan = plan();
        plan.state = PlanState::Approved;
        let flow = ApprovalFlow::for_plan(100, 1);

        let outcome = flow.confirm(
            &mut plan,
            true,
            ConfirmationKind::Mass { operation_count: 1 },
        );
        assert_eq!(outcome, ConfirmationOutcome::NotApplicable);
    }

    #[test]
    fn kind_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<ApprovalFlow>();
    }
}
