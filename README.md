# Britannia AI

Agente de administración de servidores de Discord escrito en **Rust**, diseñado para funcionar con modelos de IA gratuitos bajo el principio de seguridad **«la IA propone, Rust ejecuta»**.

## Principios clave

- **Validación determinista:** El modelo nunca toca Discord directamente; devuelve un plan en JSON que Rust valida contra el estado real del servidor.
- **Aprobación explícita:** Ningún cambio se aplica sin confirmación de un usuario autorizado (con confirmación extra para eliminaciones).
- **Modelos intercambiables:** Arquitectura desacoplada mediante el trait LlmProvider (OpenRouter / API compatible con OpenAI, con respaldo entre modelos).
- **Seguridad por diseño:** Credenciales solo por variables de entorno y contenido de Discord tratado como dato no confiable.

## Stack

- **Lenguaje:** Rust (stable), Tokio (sync/await)
- **Discord:** serenity + poise
- **IA:** OpenRouter / API compatible con OpenAI (eqwest, serde, serde_json)
- **Persistencia:** SQLite + sqlx
- **Configuración y logs:** dotenvy, TOML, 	racing

## Estado del proyecto (MVP)

- [x] **Fase 1:** Fundación, configuración y logging
- [x] **Fase 2:** Conexión base con Discord, lectura del servidor y /analyze
- [x] **Fase 3:** Proveedor de IA con reintentos y validación JSON
- [x] **Fase 4:** Agente planificador, validación de planes y persistencia base (**93 tests pasando**)
- [ ] **Fase 5:** Aprobación interactiva con botones y ejecución verificada *(en progreso)*
- [ ] **Fase 6:** Snapshots, /backup, /restore y auditoría
- [ ] **Fase 7:** Endurecimiento de seguridad y rate limiting
- [ ] **Fase 8:** Pulido final y documentación completa
