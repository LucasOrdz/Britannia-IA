//! Proveedores de IA (Fase 3) y agente de planificación (Fase 4).
//!
//! La IA propone y Rust ejecuta. Aquí solo se transportan mensajes y se
//! obtiene JSON validado; la planificación y ejecución llegan en la Fase 4.

pub mod agent;
pub mod json;
pub mod messages;
pub mod openai_compatible;
pub mod provider;
pub mod provider_factory;

pub use agent::{AgentError, PlanProposal, PlannerAgent, ProposedOperation};
pub use json::{JsonCompletion, JsonError, JsonRequester};
pub use messages::{ChatMessage, Role};
pub use openai_compatible::{OpenAiCompatibleConfig, OpenAiCompatibleProvider};
pub use provider::{BoxFuture, LlmProvider, LlmRequest, LlmResponse, ProviderError, Usage};
pub use provider_factory::{SUPPORTED_PROVIDERS, build_provider};
