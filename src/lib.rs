//! Britannia AI: agente de administración de servidores Discord.
//!
//! La IA propone y Rust ejecuta. La Fase 2 conecta el bot a Discord con
//! intents mínimos y ofrece `/status` y `/analyze`; la Fase 3 añade los
//! proveedores de IA (OpenRouter y NVIDIA) con JSON validado y reintentos;
//! la Fase 4 añade el agente de planificación y la ejecución de planes.

pub mod ai;
pub mod bot;
pub mod config;
pub mod database;
pub mod discord;
pub mod operations;
pub mod organization;
pub mod utils;
