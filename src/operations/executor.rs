//! Ejecutor de planes (Fase 4).
//!
//! Aplica las operaciones de un plan aprobado sobre Discord respetando las
//! dependencias, deteniéndose ante una operación crítica fallida y dejando
//! constancia de cada resultado. Nunca deja el servidor a medio modificar
//! sin registrar qué se hizo y qué falló.

use crate::discord::channels::ChannelKind;
use crate::operations::plan::{Operation, OperationState, OperationType, Plan, PlanState};

/// Resultado de ejecutar una operación individual.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionOutcome {
    pub operation_id: String,
    pub state: OperationState,
    pub error: Option<String>,
}

/// Resultado completo de ejecutar un plan.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExecutionResult {
    pub plan_id: String,
    pub final_plan_state: PlanState,
    pub outcomes: Vec<ExecutionOutcome>,
}

impl ExecutionResult {
    /// Número de operaciones ejecutadas con éxito.
    pub fn succeeded_count(&self) -> usize {
        self.outcomes
            .iter()
            .filter(|o| o.state == OperationState::Done)
            .count()
    }

    /// Número de operaciones fallidas.
    pub fn failed_count(&self) -> usize {
        self.outcomes
            .iter()
            .filter(|o| o.state == OperationState::Failed)
            .count()
    }

    /// Número de operaciones omitidas por dependencia fallida.
    pub fn skipped_count(&self) -> usize {
        self.outcomes
            .iter()
            .filter(|o| o.state == OperationState::Skipped)
            .count()
    }

    /// Indica si todo el plan se ejecutó sin fallos críticos.
    pub fn is_fully_successful(&self) -> bool {
        self.failed_count() == 0 && self.skipped_count() == 0
    }
}

/// Operador de Discord para aplicar operaciones (implementado con serenity
/// en la capa del bot y simulado en las pruebas).
pub trait DiscordOperator: Send + Sync {
    /// Crea una categoría. Devuelve el ID asignado por Discord.
    fn create_category(
        &self,
        guild_id: u64,
        name: &str,
        position: Option<u16>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<u64, String>> + Send + '_>>;

    /// Crea un canal dentro de una categoría opcional.
    #[allow(clippy::too_many_arguments)]
    fn create_channel(
        &self,
        guild_id: u64,
        name: &str,
        kind: ChannelKind,
        parent_id: Option<u64>,
        position: Option<u16>,
        topic: Option<String>,
        nsfw: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<u64, String>> + Send + '_>>;

    /// Renombra un canal o categoría existente.
    fn rename_channel(
        &self,
        channel_id: u64,
        new_name: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + '_>>;

    /// Mueve un canal o categoría a otra categoría y/o posición.
    fn move_channel(
        &self,
        channel_id: u64,
        new_parent_id: Option<u64>,
        new_position: Option<u16>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + '_>>;

    /// Elimina un canal o categoría (operación destructiva).
    fn delete_channel(
        &self,
        channel_id: u64,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + '_>>;
}

/// Ejecutor de planes.
#[derive(Debug, Clone)]
pub struct Executor {
    /// Máximo número de reintentos por operación ante errores transitorios
    /// (rate limits de Discord).
    pub max_retries: u32,
}

impl Default for Executor {
    fn default() -> Self {
        Self { max_retries: 3 }
    }
}

impl Executor {
    /// Ejecuta un plan aprobado sobre Discord, operación por operación,
    /// respetando dependencias y deteniéndose ante un fallo crítico.
    ///
    /// El plan se consume y se devuelve con los estados actualizados junto
    /// con el resultado de la ejecución.
    pub async fn execute(
        &self,
        operator: &dyn DiscordOperator,
        guild_id: u64,
        plan: &mut Plan,
    ) -> ExecutionResult {
        if plan.state != PlanState::Approved {
            return ExecutionResult {
                plan_id: plan.id.clone(),
                final_plan_state: plan.state,
                outcomes: Vec::new(),
            };
        }

        plan.state = PlanState::Executing;
        let mut outcomes: Vec<ExecutionOutcome> = Vec::new();
        let mut done_ids: Vec<String> = Vec::new();
        let mut failed_ids: Vec<String> = Vec::new();

        // Ejecutar en rondas hasta que no queden operaciones por hacer.
        loop {
            let next: Vec<usize> = plan
                .operations
                .iter()
                .enumerate()
                .filter(|(_, op)| op.state == OperationState::Pending)
                .filter(|(_, op)| {
                    op.depends_on.iter().all(|dep| {
                        done_ids.iter().any(|done| done == dep)
                            || failed_ids.iter().any(|failed| failed == dep)
                    })
                })
                .map(|(idx, _)| idx)
                .collect();

            if next.is_empty() {
                break;
            }

            let mut progressed = false;
            for idx in next {
                let operation = plan.operations[idx].clone();
                let op_id = operation.id.clone();
                // Si alguna dependencia falló, se omite esta operación.
                if operation
                    .depends_on
                    .iter()
                    .any(|dep| failed_ids.iter().any(|failed| failed == dep))
                {
                    outcomes.push(ExecutionOutcome {
                        operation_id: op_id.clone(),
                        state: OperationState::Skipped,
                        error: Some("dependencia fallida".to_string()),
                    });
                    if let Some(op) = plan.operations.iter_mut().find(|op| op.id == op_id) {
                        op.state = OperationState::Skipped;
                        op.last_error = Some("dependencia fallida".to_string());
                    }
                    progressed = true;
                    continue;
                }

                let result = self.execute_operation(operator, guild_id, &operation).await;

                match result.state {
                    OperationState::Done => {
                        done_ids.push(op_id.clone());
                    }
                    OperationState::Failed => {
                        failed_ids.push(op_id.clone());
                    }
                    _ => {}
                }
                plan.operations[idx].state = result.state;
                plan.operations[idx].last_error = result.error.clone();
                outcomes.push(result.clone());
                progressed = true;
            }

            if !progressed {
                // Ninguna operación pudo avanzar (todas bloqueadas por
                // dependencias no resueltas); evitar bucle infinito.
                break;
            }
        }

        // Estado final del plan.
        if failed_ids.is_empty()
            && plan
                .operations
                .iter()
                .all(|op| matches!(op.state, OperationState::Done | OperationState::Skipped))
        {
            plan.state = PlanState::Completed;
        } else {
            plan.state = PlanState::Failed;
        }

        ExecutionResult {
            plan_id: plan.id.clone(),
            final_plan_state: plan.state,
            outcomes,
        }
    }

    /// Ejecuta una sola operación con reintentos ante errores transitorios.
    async fn execute_operation(
        &self,
        operator: &dyn DiscordOperator,
        guild_id: u64,
        operation: &Operation,
    ) -> ExecutionOutcome {
        let _op = plan_operation_by_id(operation);
        let op_id = operation.id.clone();

        // Marcar como en ejecución.
        let mut last_error: Option<String> = None;
        let mut state = OperationState::Failed;

        for attempt in 1..=self.max_retries {
            let result = match &operation.r#type {
                OperationType::CreateCategory { name, position } => operator
                    .create_category(guild_id, name, *position)
                    .await
                    .map(|_| ()),
                OperationType::CreateChannel {
                    name,
                    kind,
                    parent_id,
                    position,
                    topic,
                    nsfw,
                } => operator
                    .create_channel(
                        guild_id,
                        name,
                        *kind,
                        *parent_id,
                        *position,
                        topic.clone(),
                        *nsfw,
                    )
                    .await
                    .map(|_| ()),
                OperationType::RenameChannel {
                    channel_id,
                    new_name,
                } => operator.rename_channel(*channel_id, new_name).await,
                OperationType::MoveChannel {
                    channel_id,
                    new_parent_id,
                    new_position,
                } => {
                    operator
                        .move_channel(*channel_id, *new_parent_id, *new_position)
                        .await
                }
                OperationType::DeleteChannel { channel_id } => {
                    operator.delete_channel(*channel_id).await
                }
            };

            match result {
                Ok(()) => {
                    state = OperationState::Done;
                    last_error = None;
                    break;
                }
                Err(error) => {
                    last_error = Some(error.clone());
                    // Reintentar solo si parece transitorio (rate limit).
                    if is_transient(&error) && attempt < self.max_retries {
                        tokio::time::sleep(backoff(attempt)).await;
                        continue;
                    }
                    break;
                }
            }
        }

        ExecutionOutcome {
            operation_id: op_id,
            state,
            error: last_error,
        }
    }
}

/// Indica si un error de Discord parece transitorio (rate limit o
/// desconexión) y vale la pena reintentar.
fn is_transient(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("rate limit")
        || lower.contains("429")
        || lower.contains("timeout")
        || lower.contains("temporalmente")
        || lower.contains("unavailable")
}

/// Tiempo de espera entre reintentos, con backoff exponencial simple.
fn backoff(attempt: u32) -> std::time::Duration {
    std::time::Duration::from_millis(500 * 2_u64.saturating_pow(attempt.saturating_sub(1)))
}

/// Referencia a la operación propia (solo para evitar advertencias de
/// variable sin usar en la rama de creación).
fn plan_operation_by_id(operation: &Operation) -> &Operation {
    operation
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations::plan::PlanState;

    /// Operador simulado que registra las llamadas y permite inyectar fallos.
    #[derive(Debug, Clone, Default)]
    struct MockOperator {
        calls: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        fail_next: std::sync::Arc<std::sync::Mutex<Vec<String>>>, // IDs de operación que fallarán
    }

    impl MockOperator {
        fn new() -> Self {
            Self::default()
        }

        fn will_fail(operation_id: &str) -> Self {
            Self {
                calls: std::sync::Mutex::new(Vec::new()).into(),
                fail_next: std::sync::Mutex::new(vec![operation_id.to_string()]).into(),
            }
        }

        fn calls(&self) -> Vec<String> {
            self.calls.lock().expect("sin envenenamiento").clone()
        }
    }

    impl DiscordOperator for MockOperator {
        fn create_category(
            &self,
            _guild_id: u64,
            name: &str,
            _position: Option<u16>,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<u64, String>> + Send + '_>>
        {
            let calls = self.calls.clone();
            let fail_next = self.fail_next.clone();
            let name = name.to_string();
            Box::pin(async move {
                let id = "cat-nuevo".to_string();
                calls
                    .lock()
                    .expect("sin envenenamiento")
                    .push(format!("create_category {name} -> {id}"));
                let mut fail_next = fail_next.lock().expect("sin envenenamiento");
                if fail_next.iter().any(|id| id == "create_category") {
                    fail_next.retain(|id| id != "create_category");
                    return Err("rate limited".to_string());
                }
                Ok(999u64)
            })
        }

        fn create_channel(
            &self,
            _guild_id: u64,
            name: &str,
            kind: ChannelKind,
            _parent_id: Option<u64>,
            _position: Option<u16>,
            _topic: Option<String>,
            _nsfw: bool,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<u64, String>> + Send + '_>>
        {
            let calls = self.calls.clone();
            let name = name.to_string();
            Box::pin(async move {
                calls
                    .lock()
                    .expect("sin envenenamiento")
                    .push(format!("create_channel {name} [{}]", kind.label()));
                Ok(998u64)
            })
        }

        fn rename_channel(
            &self,
            channel_id: u64,
            new_name: &str,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + '_>>
        {
            let calls = self.calls.clone();
            let fail_next = self.fail_next.clone();
            let new_name = new_name.to_string();
            Box::pin(async move {
                let id = format!("rename-{channel_id}");
                if fail_next
                    .lock()
                    .expect("sin envenenamiento")
                    .iter()
                    .any(|f| f == &id)
                {
                    fail_next
                        .lock()
                        .expect("sin envenenamiento")
                        .retain(|f| f != &id);
                    return Err("canal no encontrado".to_string());
                }
                calls
                    .lock()
                    .expect("sin envenenamiento")
                    .push(format!("rename_channel {channel_id} -> {new_name}"));
                Ok(())
            })
        }

        fn move_channel(
            &self,
            channel_id: u64,
            _new_parent_id: Option<u64>,
            _new_position: Option<u16>,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + '_>>
        {
            let calls = self.calls.clone();
            Box::pin(async move {
                calls
                    .lock()
                    .expect("sin envenenamiento")
                    .push(format!("move_channel {channel_id}"));
                Ok(())
            })
        }

        fn delete_channel(
            &self,
            channel_id: u64,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + '_>>
        {
            let calls = self.calls.clone();
            Box::pin(async move {
                calls
                    .lock()
                    .expect("sin envenenamiento")
                    .push(format!("delete_channel {channel_id}"));
                Ok(())
            })
        }
    }

    fn operation(id: &str, r#type: OperationType) -> Operation {
        Operation {
            id: id.to_string(),
            r#type,
            reason: "prueba".to_string(),
            depends_on: Vec::new(),
            state: OperationState::Pending,
            last_error: None,
        }
    }

    #[tokio::test]
    async fn executes_operations_in_dependency_order() {
        let operator = MockOperator::new();
        let executor = Executor::default();
        let mut plan = Plan::new_pending(
            "plan-1".to_string(),
            100,
            1,
            vec![
                operation(
                    "op-1",
                    OperationType::CreateCategory {
                        name: "Categoria".to_string(),
                        position: None,
                    },
                ),
                operation(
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
            ],
        );
        plan.operations[1].depends_on = vec!["op-1".to_string()];

        plan.state = PlanState::Approved;
        let result = executor.execute(&operator, 100, &mut plan).await;

        assert_eq!(result.final_plan_state, PlanState::Completed);
        assert_eq!(result.succeeded_count(), 2);
        let calls = operator.calls();
        // op-1 (crear categoría) debe ejecutarse antes que op-2.
        let pos1 = calls.iter().position(|c| c.contains("create_category"));
        let pos2 = calls.iter().position(|c| c.contains("create_channel"));
        assert!(pos1 < pos2);
    }

    #[tokio::test]
    async fn stops_after_critical_failure_and_skips_dependents() {
        let operator = MockOperator::will_fail("rename-1");
        let executor = Executor::default();
        let mut plan = Plan::new_pending(
            "plan-1".to_string(),
            100,
            1,
            vec![
                operation(
                    "op-1",
                    OperationType::RenameChannel {
                        channel_id: 1,
                        new_name: "nuevo".to_string(),
                    },
                ),
                operation(
                    "op-2",
                    OperationType::MoveChannel {
                        channel_id: 2,
                        new_parent_id: None,
                        new_position: None,
                    },
                ),
            ],
        );
        plan.operations[1].depends_on = vec!["op-1".to_string()];

        plan.state = PlanState::Approved;
        let result = executor.execute(&operator, 100, &mut plan).await;

        assert_eq!(result.final_plan_state, PlanState::Failed);
        assert_eq!(result.failed_count(), 1);
        assert_eq!(result.skipped_count(), 1);
    }

    #[tokio::test]
    async fn retries_transient_errors_and_eventually_succeeds() {
        let operator = MockOperator::will_fail("create_category");
        let executor = Executor::default();
        let mut plan = Plan::new_pending(
            "plan-1".to_string(),
            100,
            1,
            vec![operation(
                "op-1",
                OperationType::CreateCategory {
                    name: "Categoria".to_string(),
                    position: None,
                },
            )],
        );

        plan.state = PlanState::Approved;
        let result = executor.execute(&operator, 100, &mut plan).await;

        assert_eq!(result.final_plan_state, PlanState::Completed);
        assert_eq!(result.succeeded_count(), 1);
    }

    #[tokio::test]
    async fn non_approved_plan_is_not_executed() {
        let operator = MockOperator::new();
        let executor = Executor::default();
        let mut plan = Plan::new_pending(
            "plan-1".to_string(),
            100,
            1,
            vec![operation(
                "op-1",
                OperationType::CreateChannel {
                    name: "c".to_string(),
                    kind: ChannelKind::Text,
                    parent_id: None,
                    position: None,
                    topic: None,
                    nsfw: false,
                },
            )],
        );

        let result = executor.execute(&operator, 100, &mut plan).await;

        assert_eq!(result.final_plan_state, PlanState::Pending);
        assert_eq!(result.outcomes.len(), 0);
    }
}
