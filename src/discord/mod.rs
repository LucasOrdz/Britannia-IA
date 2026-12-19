//! Lectura de la estructura del servidor de Discord.
//!
//! Esta capa convierte los objetos de `serenity` en instantáneas propias
//! (`GuildSnapshot`, `ChannelInfo`, ...) para que el análisis sea determinista
//! y se pueda probar sin conexión a Discord.

pub mod categories;
pub mod channels;
pub mod guild;
pub mod permissions;
