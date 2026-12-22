//! Repositorio SQLite de planes (Fase 4).
//!
//! Todas las consultas filtran por `guild_id` para que los datos de un
//! servidor nunca se mezclen con los de otro. Las operaciones se guardan
//! tanto dentro de `plan_json` (fuente de verdad para reconstruir el plan)
//! como en `plan_operations` (consulta y auditoría).

use std::path::Path;
use std::str::FromStr;

use sqlx::Row;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};

use crate::operations::plan::{OperationType, Plan, PlanState};

use super::models::StoredPlan;

/// Esquema inicial embebido en el binario.
const SCHEMA: &str = include_str!("../../migrations/001_initial.sql");

/// Error del repositorio de planes.
#[derive(Debug, thiserror::Error)]
pub enum DatabaseError {
    #[error("error de SQLite: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("error al serializar o deserializar el plan: {0}")]
    Json(#[from] serde_json::Error),
    #[error("error al preparar los directorios de la base de datos: {0}")]
    Io(#[from] std::io::Error),
    #[error("la URL de la base de datos no es válida: {0}")]
    InvalidUrl(String),
    #[error("el plan '{id}' guardado no es coherente: {reason}")]
    CorruptPlan { id: String, reason: String },
}

/// Crea el pool de SQLite y aplica el esquema (idempotente).
///
/// La URL llega desde `[database].url` (por ejemplo
/// `sqlite://data/britannia.db?mode=rwc`). Si la base de datos es un archivo,
/// se crean los directorios que falten.
pub async fn init_pool(database_url: &str) -> Result<SqlitePool, DatabaseError> {
    ensure_parent_directory(database_url)?;

    let options = SqliteConnectOptions::from_str(database_url)
        .map_err(|error| DatabaseError::InvalidUrl(error.to_string()))?
        .create_if_missing(true)
        .foreign_keys(true);

    // Una base de datos en memoria vive por conexión; con una sola conexión
    // garantizamos que todas las consultas vean el mismo esquema y datos.
    let max_connections = if is_in_memory(database_url) { 1 } else { 5 };

    let pool = SqlitePoolOptions::new()
        .max_connections(max_connections)
        .connect_with(options)
        .await?;

    // El esquema usa `CREATE ... IF NOT EXISTS`, así que puede aplicarse en
    // cada arranque sin duplicar tablas ni perder datos existentes.
    sqlx::raw_sql(SCHEMA).execute(&pool).await?;

    Ok(pool)
}

/// Guarda (o actualiza) un plan y sus operaciones en una sola transacción.
pub async fn save_plan(
    pool: &SqlitePool,
    plan: &Plan,
    created_by: u64,
) -> Result<(), DatabaseError> {
    let plan_json = serde_json::to_string(plan)?;
    let guild_id = discord_id_to_i64(plan.guild_id);
    let created_by = discord_id_to_i64(created_by);
    let version = i64::from(plan.version);

    let mut transaction = pool.begin().await?;

    sqlx::query(
        "INSERT INTO plans (id, guild_id, version, state, plan_json, created_by)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(guild_id, id) DO UPDATE SET
             version = excluded.version,
             state = excluded.state,
             plan_json = excluded.plan_json,
             created_by = excluded.created_by,
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
    )
    .bind(&plan.id)
    .bind(guild_id)
    .bind(version)
    .bind(plan.state.as_str())
    .bind(&plan_json)
    .bind(created_by)
    .execute(&mut *transaction)
    .await?;

    // Se reemplazan las operaciones para que una actualización del plan no
    // deje filas viejas de una versión anterior.
    sqlx::query("DELETE FROM plan_operations WHERE guild_id = ? AND plan_id = ?")
        .bind(guild_id)
        .bind(&plan.id)
        .execute(&mut *transaction)
        .await?;

    for (position, operation) in plan.operations.iter().enumerate() {
        let depends_on_json = serde_json::to_string(&operation.depends_on)?;
        sqlx::query(
            "INSERT INTO plan_operations
                 (guild_id, plan_id, operation_id, position, operation_type, state,
                  reason, depends_on_json, last_error)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(guild_id)
        .bind(&plan.id)
        .bind(&operation.id)
        .bind(position as i64)
        .bind(operation_type_key(&operation.r#type))
        .bind(operation.state.as_str())
        .bind(&operation.reason)
        .bind(&depends_on_json)
        .bind(&operation.last_error)
        .execute(&mut *transaction)
        .await?;
    }

    transaction.commit().await?;
    Ok(())
}

/// Guarda el progreso de un plan ya existente (estado, operaciones y errores)
/// sin crear filas nuevas ni cambiar su autor.
///
/// Devuelve `Ok(false)` si el plan no existe o cambió de versión.
pub async fn save_plan_progress(pool: &SqlitePool, plan: &Plan) -> Result<bool, DatabaseError> {
    let plan_json = serde_json::to_string(plan)?;
    let guild_id = discord_id_to_i64(plan.guild_id);
    let version = i64::from(plan.version);

    let mut transaction = pool.begin().await?;

    let updated = sqlx::query(
        "UPDATE plans
         SET state = ?, plan_json = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE guild_id = ? AND id = ? AND version = ?",
    )
    .bind(plan.state.as_str())
    .bind(&plan_json)
    .bind(guild_id)
    .bind(&plan.id)
    .bind(version)
    .execute(&mut *transaction)
    .await?;

    if updated.rows_affected() == 0 {
        return Ok(false);
    }

    sqlx::query("DELETE FROM plan_operations WHERE guild_id = ? AND plan_id = ?")
        .bind(guild_id)
        .bind(&plan.id)
        .execute(&mut *transaction)
        .await?;

    for (position, operation) in plan.operations.iter().enumerate() {
        let depends_on_json = serde_json::to_string(&operation.depends_on)?;
        sqlx::query(
            "INSERT INTO plan_operations
                 (guild_id, plan_id, operation_id, position, operation_type, state,
                  reason, depends_on_json, last_error)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(guild_id)
        .bind(&plan.id)
        .bind(&operation.id)
        .bind(position as i64)
        .bind(operation_type_key(&operation.r#type))
        .bind(operation.state.as_str())
        .bind(&operation.reason)
        .bind(&depends_on_json)
        .bind(&operation.last_error)
        .execute(&mut *transaction)
        .await?;
    }

    transaction.commit().await?;
    Ok(true)
}

/// Busca un plan por servidor e identificador. Devuelve `None` si no existe.
pub async fn get_plan(
    pool: &SqlitePool,
    guild_id: u64,
    plan_id: &str,
) -> Result<Option<StoredPlan>, DatabaseError> {
    let row = sqlx::query(
        "SELECT id, guild_id, version, state, plan_json, created_by, created_at, updated_at
         FROM plans
         WHERE guild_id = ? AND id = ?",
    )
    .bind(discord_id_to_i64(guild_id))
    .bind(plan_id)
    .fetch_optional(pool)
    .await?;

    row.as_ref().map(row_to_stored_plan).transpose()
}

/// Resultado de intentar cambiar el estado de un plan de forma atómica.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanTransitionOutcome {
    /// El estado se actualizó y el plan devuelto ya refleja el nuevo estado.
    Updated(Box<StoredPlan>),
    /// El plan no existe en el servidor indicado.
    NotFound,
    /// La versión indicada no coincide con la guardada (plan desactualizado).
    VersionMismatch { current_version: u32 },
    /// El plan está en un estado desde el que no se permite la transición.
    NotAllowed { current_state: PlanState },
}

/// Cambia el estado de un plan validando servidor, ID, versión y estado origen.
///
/// La comprobación y la escritura ocurren dentro de la misma transacción para
/// evitar que dos interacciones simultáneas aprueben o cancelen el mismo plan
/// dos veces. La columna `plan_json` se actualiza junto con `state` (y con
/// `approved_at` cuando el nuevo estado es `Approved`).
pub async fn transition_plan_state(
    pool: &SqlitePool,
    guild_id: u64,
    plan_id: &str,
    expected_version: u32,
    allowed_from: &[PlanState],
    new_state: PlanState,
) -> Result<PlanTransitionOutcome, DatabaseError> {
    let guild_id = discord_id_to_i64(guild_id);
    let expected_version = i64::from(expected_version);
    let mut transaction = pool.begin().await?;

    let row = sqlx::query(
        "SELECT id, guild_id, version, state, plan_json, created_by, created_at, updated_at
         FROM plans
         WHERE guild_id = ? AND id = ?",
    )
    .bind(guild_id)
    .bind(plan_id)
    .fetch_optional(&mut *transaction)
    .await?;

    let Some(row) = row else {
        return Ok(PlanTransitionOutcome::NotFound);
    };
    let mut stored = row_to_stored_plan(&row)?;

    if i64::from(stored.version) != expected_version {
        return Ok(PlanTransitionOutcome::VersionMismatch {
            current_version: stored.version,
        });
    }
    if !allowed_from.contains(&stored.state) {
        return Ok(PlanTransitionOutcome::NotAllowed {
            current_state: stored.state,
        });
    }

    stored.plan.state = new_state;
    if new_state == PlanState::Approved {
        stored.plan.approved_at = Some(std::time::SystemTime::now());
    }
    let plan_json = serde_json::to_string(&stored.plan)?;

    sqlx::query(
        "UPDATE plans
         SET state = ?, plan_json = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE guild_id = ? AND id = ? AND version = ?",
    )
    .bind(new_state.as_str())
    .bind(plan_json)
    .bind(guild_id)
    .bind(plan_id)
    .bind(expected_version)
    .execute(&mut *transaction)
    .await?;

    let updated_row = sqlx::query(
        "SELECT id, guild_id, version, state, plan_json, created_by, created_at, updated_at
         FROM plans
         WHERE guild_id = ? AND id = ?",
    )
    .bind(guild_id)
    .bind(plan_id)
    .fetch_one(&mut *transaction)
    .await?;
    let updated = row_to_stored_plan(&updated_row)?;

    transaction.commit().await?;
    Ok(PlanTransitionOutcome::Updated(Box::new(updated)))
}

/// Lista los últimos planes de un servidor (más recientes primero).
pub async fn list_plans(
    pool: &SqlitePool,
    guild_id: u64,
    limit: u32,
) -> Result<Vec<StoredPlan>, DatabaseError> {
    let limit = i64::from(limit.clamp(1, 100));
    let rows = sqlx::query(
        "SELECT id, guild_id, version, state, plan_json, created_by, created_at, updated_at
         FROM plans
         WHERE guild_id = ?
         ORDER BY created_at DESC, id DESC
         LIMIT ?",
    )
    .bind(discord_id_to_i64(guild_id))
    .bind(limit)
    .fetch_all(pool)
    .await?;

    rows.iter().map(row_to_stored_plan).collect()
}

/// Convierte una fila de `plans` en un `StoredPlan` validando coherencia.
fn row_to_stored_plan(row: &sqlx::sqlite::SqliteRow) -> Result<StoredPlan, DatabaseError> {
    let id: String = row.try_get("id")?;
    let guild_id: i64 = row.try_get("guild_id")?;
    let version: i64 = row.try_get("version")?;
    let state: String = row.try_get("state")?;
    let plan_json: String = row.try_get("plan_json")?;
    let created_by: i64 = row.try_get("created_by")?;
    let created_at: String = row.try_get("created_at")?;
    let updated_at: String = row.try_get("updated_at")?;

    let plan: Plan = serde_json::from_str(&plan_json)?;

    // Las columnas indexadas deben coincidir con el JSON guardado; si no,
    // preferimos un error claro antes que operar sobre un plan inconsistente.
    if plan.id != id {
        return Err(DatabaseError::CorruptPlan {
            id,
            reason: "el id del JSON no coincide con la columna id".to_string(),
        });
    }
    if plan.guild_id != i64_to_discord_id(guild_id) {
        return Err(DatabaseError::CorruptPlan {
            id: plan.id.clone(),
            reason: "el guild_id del JSON no coincide con la columna guild_id".to_string(),
        });
    }
    if plan.version != u32::try_from(version).unwrap_or_default() {
        return Err(DatabaseError::CorruptPlan {
            id: plan.id.clone(),
            reason: "la versión del JSON no coincide con la columna version".to_string(),
        });
    }
    if plan.state.as_str() != state {
        return Err(DatabaseError::CorruptPlan {
            id: plan.id.clone(),
            reason: "el estado del JSON no coincide con la columna state".to_string(),
        });
    }

    Ok(StoredPlan {
        id: plan.id.clone(),
        guild_id: plan.guild_id,
        version: plan.version,
        state: plan.state,
        plan,
        created_by: i64_to_discord_id(created_by),
        created_at,
        updated_at,
    })
}

/// Convierte un ID de Discord en el entero con signo que usa SQLite.
///
/// Los snowflakes actuales caben holgadamente en `i64`; este `debug_assert`
/// documenta la suposición y falla solo en desarrollo si llegara un valor
/// imposible.
fn discord_id_to_i64(id: u64) -> i64 {
    i64::try_from(id).expect("un ID de Discord siempre cabe en i64")
}

/// Reinterpreta la columna entera como ID de Discord no negativo.
fn i64_to_discord_id(value: i64) -> u64 {
    u64::try_from(value).unwrap_or_default()
}

/// Nombre estable del tipo de operación para la tabla de operaciones.
fn operation_type_key(operation_type: &OperationType) -> &'static str {
    match operation_type {
        OperationType::CreateCategory { .. } => "create_category",
        OperationType::CreateChannel { .. } => "create_channel",
        OperationType::RenameChannel { .. } => "rename_channel",
        OperationType::MoveChannel { .. } => "move_channel",
        OperationType::DeleteChannel { .. } => "delete_channel",
    }
}

/// Indica si la URL apunta a una base de datos en memoria.
fn is_in_memory(database_url: &str) -> bool {
    database_url.contains(":memory:")
}

/// Crea los directorios del archivo SQLite si la URL no es en memoria.
fn ensure_parent_directory(database_url: &str) -> Result<(), DatabaseError> {
    if is_in_memory(database_url) {
        return Ok(());
    }

    let without_scheme = database_url
        .strip_prefix("sqlite://")
        .or_else(|| database_url.strip_prefix("sqlite:"))
        .unwrap_or(database_url);
    let path = without_scheme.split('?').next().unwrap_or(without_scheme);

    if path.is_empty() {
        return Ok(());
    }

    if let Some(parent) = Path::new(path).parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discord::channels::ChannelKind;
    use crate::operations::plan::{Operation, OperationState, OperationType, PlanState};

    fn sample_plan(guild_id: u64, plan_id: &str) -> Plan {
        Plan::new_pending(
            plan_id.to_string(),
            guild_id,
            1,
            vec![
                Operation {
                    id: "op-1".to_string(),
                    r#type: OperationType::CreateCategory {
                        name: "Inicio".to_string(),
                        position: Some(0),
                    },
                    reason: "agrupar canales principales".to_string(),
                    depends_on: Vec::new(),
                    state: OperationState::Pending,
                    last_error: None,
                },
                Operation {
                    id: "op-2".to_string(),
                    r#type: OperationType::CreateChannel {
                        name: "general".to_string(),
                        kind: ChannelKind::Text,
                        parent_id: Some(10),
                        position: None,
                        topic: Some("Canal principal".to_string()),
                        nsfw: false,
                    },
                    reason: "canal principal".to_string(),
                    depends_on: vec!["op-1".to_string()],
                    state: OperationState::Pending,
                    last_error: None,
                },
            ],
        )
    }

    async fn memory_pool() -> SqlitePool {
        init_pool("sqlite::memory:").await.expect("pool en memoria")
    }

    #[tokio::test]
    async fn saves_and_reads_a_plan() {
        let pool = memory_pool().await;
        let plan = sample_plan(100, "plan-1");

        save_plan(&pool, &plan, 42).await.expect("guardar plan");

        let stored = get_plan(&pool, 100, "plan-1")
            .await
            .expect("consultar plan")
            .expect("plan existente");

        assert_eq!(stored.id, "plan-1");
        assert_eq!(stored.guild_id, 100);
        assert_eq!(stored.version, 1);
        assert_eq!(stored.state, PlanState::Pending);
        assert_eq!(stored.created_by, 42);
        assert_eq!(stored.plan, plan);
        assert_eq!(stored.operation_count(), 2);
    }

    #[tokio::test]
    async fn missing_plan_returns_none() {
        let pool = memory_pool().await;

        let stored = get_plan(&pool, 100, "no-existe")
            .await
            .expect("consulta válida");

        assert!(stored.is_none());
    }

    #[tokio::test]
    async fn guilds_are_isolated() {
        let pool = memory_pool().await;
        save_plan(&pool, &sample_plan(100, "plan-1"), 1)
            .await
            .expect("guardar en servidor 100");
        save_plan(&pool, &sample_plan(200, "plan-1"), 1)
            .await
            .expect("guardar en servidor 200");
        save_plan(&pool, &sample_plan(100, "plan-2"), 1)
            .await
            .expect("segundo plan del servidor 100");

        let only_100 = list_plans(&pool, 100, 10).await.expect("listar 100");
        let only_200 = list_plans(&pool, 200, 10).await.expect("listar 200");

        assert_eq!(only_100.len(), 2);
        assert!(only_100.iter().all(|stored| stored.guild_id == 100));
        assert_eq!(only_200.len(), 1);
        assert_eq!(only_200[0].guild_id, 200);

        // Un plan de otro servidor no debe poder leerse con el guild_id
        // equivocado, aunque el id coincida.
        let from_wrong_guild = get_plan(&pool, 300, "plan-1")
            .await
            .expect("consulta válida");
        assert!(from_wrong_guild.is_none());
    }

    #[tokio::test]
    async fn saving_again_updates_the_same_plan() {
        let pool = memory_pool().await;
        let mut plan = sample_plan(100, "plan-1");
        save_plan(&pool, &plan, 1).await.expect("guardado inicial");

        plan.version = 2;
        plan.state = PlanState::Approved;
        plan.operations[0].state = OperationState::Done;
        plan.operations[0].last_error = Some("aviso de prueba".to_string());
        save_plan(&pool, &plan, 2).await.expect("actualización");

        let stored = get_plan(&pool, 100, "plan-1")
            .await
            .expect("consultar")
            .expect("plan existente");
        assert_eq!(stored.version, 2);
        assert_eq!(stored.state, PlanState::Approved);
        assert_eq!(stored.created_by, 2);
        assert_eq!(stored.plan.operations[0].state, OperationState::Done);
        assert_eq!(
            stored.plan.operations[0].last_error.as_deref(),
            Some("aviso de prueba")
        );

        // No deben quedar operaciones duplicadas de la versión anterior.
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM plan_operations WHERE guild_id = ? AND plan_id = ?",
        )
        .bind(100_i64)
        .bind("plan-1")
        .fetch_one(&pool)
        .await
        .expect("contar operaciones");
        assert_eq!(count, 2);
    }

    #[tokio::test]
    async fn transitions_plan_state_and_validates_version_and_origin() {
        let pool = memory_pool().await;
        let plan = sample_plan(100, "plan-1");
        save_plan(&pool, &plan, 42).await.expect("guardar plan");

        let wrong_version = transition_plan_state(
            &pool,
            100,
            "plan-1",
            2,
            &[PlanState::Pending],
            PlanState::Approved,
        )
        .await
        .expect("transición");
        assert_eq!(
            wrong_version,
            PlanTransitionOutcome::VersionMismatch { current_version: 1 }
        );

        let wrong_guild = transition_plan_state(
            &pool,
            200,
            "plan-1",
            1,
            &[PlanState::Pending],
            PlanState::Approved,
        )
        .await
        .expect("transición");
        assert_eq!(wrong_guild, PlanTransitionOutcome::NotFound);

        let approved = transition_plan_state(
            &pool,
            100,
            "plan-1",
            1,
            &[PlanState::Pending],
            PlanState::Approved,
        )
        .await
        .expect("transición");
        let PlanTransitionOutcome::Updated(approved) = approved else {
            panic!("debería actualizarse");
        };
        assert_eq!(approved.state, PlanState::Approved);
        assert_eq!(approved.plan.state, PlanState::Approved);
        assert!(approved.plan.approved_at.is_some());

        let read_back = get_plan(&pool, 100, "plan-1")
            .await
            .expect("consultar")
            .expect("plan existente");
        assert_eq!(read_back.plan, approved.plan);
        assert_eq!(read_back.state, PlanState::Approved);

        let not_allowed = transition_plan_state(
            &pool,
            100,
            "plan-1",
            1,
            &[PlanState::Pending],
            PlanState::Cancelled,
        )
        .await
        .expect("transición");
        assert_eq!(
            not_allowed,
            PlanTransitionOutcome::NotAllowed {
                current_state: PlanState::Approved
            }
        );

        let cancelled = transition_plan_state(
            &pool,
            100,
            "plan-1",
            1,
            &[PlanState::Pending, PlanState::Approved],
            PlanState::Cancelled,
        )
        .await
        .expect("transición");
        assert!(matches!(
            cancelled,
            PlanTransitionOutcome::Updated(stored) if stored.state == PlanState::Cancelled
        ));
    }

    #[tokio::test]
    async fn saving_progress_updates_state_and_operations_of_existing_plan() {
        let pool = memory_pool().await;
        let mut plan = sample_plan(100, "plan-1");
        save_plan(&pool, &plan, 42).await.expect("guardar plan");

        plan.state = PlanState::Executing;
        plan.operations[0].state = OperationState::Done;
        assert!(save_plan_progress(&pool, &plan).await.expect("progreso"));

        plan.state = PlanState::Completed;
        plan.operations[1].state = OperationState::Skipped;
        plan.operations[1].last_error = Some("dependencia fallida".to_string());
        assert!(save_plan_progress(&pool, &plan).await.expect("resultado"));

        let stored = get_plan(&pool, 100, "plan-1")
            .await
            .expect("consultar")
            .expect("plan existente");
        assert_eq!(stored.state, PlanState::Completed);
        assert_eq!(stored.created_by, 42);
        assert_eq!(stored.plan.operations[0].state, OperationState::Done);
        assert_eq!(stored.plan.operations[1].state, OperationState::Skipped);

        let mut missing = sample_plan(100, "no-existe");
        missing.state = PlanState::Failed;
        assert!(!save_plan_progress(&pool, &missing).await.expect("ausente"));
    }

    #[test]
    fn state_keys_are_stable_english_snake_case() {
        assert_eq!(PlanState::Pending.as_str(), "pending");
        assert_eq!(PlanState::Cancelled.as_str(), "cancelled");
        assert_eq!(OperationState::Skipped.as_str(), "skipped");
    }

    #[test]
    fn parent_directories_are_derived_from_the_url() {
        assert!(ensure_parent_directory("sqlite::memory:").is_ok());
        assert!(ensure_parent_directory("sqlite://data/britannia.db?mode=rwc").is_ok());
    }
}
