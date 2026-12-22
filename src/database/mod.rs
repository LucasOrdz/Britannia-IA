//! Persistencia en SQLite (Fase 4).
//!
//! Aquí viven los modelos almacenados, el repositorio de planes y la
//! inicialización del pool con su migración inicial. Todo queda aislado por
//! `guild_id`.

pub mod models;
pub mod repository;

pub use models::StoredPlan;
pub use repository::{
    DatabaseError, PlanTransitionOutcome, get_plan, init_pool, list_plans, save_plan,
    transition_plan_state,
};
