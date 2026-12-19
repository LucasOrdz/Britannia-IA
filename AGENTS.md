# Britannia AI: plan completo del proyecto

Agente de administración de servidores Discord, escrito en Rust, pensado para funcionar con modelos de IA gratuitos. Primer uso: la comunidad de Minecraft **Britannia** (servidor pequeño).

> Este archivo es la referencia general. Se trabaja **una fase a la vez** y no se avanza sin confirmación del dueño del proyecto.

---

## 1. Principios de diseño

1. **La IA propone, Rust ejecuta.** El modelo nunca toca Discord directamente: solo devuelve un plan en JSON que Rust valida.
2. **Rust hace el trabajo pesado.** Lectura del servidor, detección de duplicados y validaciones son código determinista. La IA solo clasifica, propone y explica.
3. **Pocas llamadas al modelo.** Máximo 1 a 3 por solicitud, por los límites de los modelos gratuitos.
4. **JSON validado en vez de tool calling nativo.** Los modelos gratis lo manejan mal. Se valida con serde y se reintenta una vez.
5. **Todo contenido de Discord es dato no confiable.** Nombres, topics y mensajes nunca se tratan como instrucciones.
6. **Aprobación explícita** antes de modificar, y confirmación extra antes de eliminar.
7. **Nada de ejecutar código generado por la IA ni comandos del sistema.**
8. **Credenciales solo por variables de entorno.** Nunca en logs ni en la base de datos.
9. **Honestidad:** si algo no está implementado o no se pudo verificar, se dice. Borrar un canal no se puede revertir y no se promete conservar su historial.
10. **Modelos intercambiables** por configuración; nada fijo en el código.

---

## 2. Mapa general del flujo

```mermaid
flowchart TD
    U["Usuario en Discord"] --> SC["Comando slash: /analyze, /organize, ..."]
    SC --> AUTH{"Usuario autorizado?"}
    AUTH -- "No" --> DENY["Respuesta: sin permiso"]
    AUTH -- "Si" --> AG["Agente"]

    AG --> RD["Lectura del servidor via Discord API"]
    RD --> AN["Analizador en Rust: duplicados, canales vacios, estructura"]
    AN --> SUM["Resumen compacto del servidor"]
    SUM --> MEM["Contexto: preferencias y decisiones previas desde SQLite"]
    MEM --> LLM["Proveedor de IA: OpenRouter, modelos gratis con respaldo"]

    LLM --> JS{"JSON valido?"}
    JS -- "No, 1 reintento" --> LLM
    JS -- "No, falla definitiva" --> ERR["Error claro al usuario"]
    JS -- "Si" --> VAL["Validacion en Rust: IDs reales, jerarquia, limites"]

    VAL --> PLAN["Plan guardado en SQLite, version 1"]
    PLAN --> EMB["Embed con resumen y botones"]
    EMB --> BTN{"Decision"}
    BTN -- "Rechazar o Cancelar" --> CAN["Plan cancelado"]
    BTN -- "Aprobar" --> CHK{"Usuario, servidor, plan y version coinciden?"}
    CHK -- "No" --> DENY
    CHK -- "Si" --> DEL{"Incluye eliminaciones?"}
    DEL -- "Si" --> CONF["Confirmacion extra por recurso"]
    CONF --> SNAP
    DEL -- "No" --> SNAP["Snapshot de la estructura actual"]

    SNAP --> EX["Ejecutor: respeta dependencias"]
    EX --> OPOK{"Operacion critica fallo?"}
    OPOK -- "Si" --> STOP["Detener operaciones siguientes"]
    OPOK -- "No" --> VER["Verificacion: releer el servidor y comparar"]
    STOP --> AUD
    VER --> AUD["Auditoria en SQLite"]
    AUD --> RES["Respuesta final al usuario"]
```

---

## 3. Mapa de módulos

```mermaid
flowchart LR
    subgraph BOT["bot/"]
        CMD["commands"]
        INT["interactions: botones"]
        PERM["permissions"]
    end

    subgraph AI["ai/"]
        AGENT["agent"]
        PROV["provider: trait LlmProvider"]
        OR["openrouter"]
        GEM["gemini (futuro)"]
    end

    subgraph DISC["discord/"]
        GLD["guild, channels, categories"]
        ROL["roles, permissions (fase posterior)"]
    end

    subgraph ORG["organization/"]
        ANA["analyzer"]
        DUP["duplicates"]
    end

    subgraph OPS["operations/"]
        PLN["plan"]
        APR["approval"]
        EXE["executor"]
        RBK["rollback"]
    end

    subgraph SEC["security/"]
        AUTHZ["authorization"]
        VALID["validation"]
    end

    DB[("database/ SQLite")]
    MCP["mcp/ (fase posterior)"]

    CMD --> AGENT
    INT --> APR
    CMD --> AUTHZ
    AGENT --> PROV
    PROV --> OR
    PROV -.-> GEM
    AGENT --> ANA
    ANA --> DUP
    ANA --> GLD
    AGENT --> PLN
    PLN --> VALID
    APR --> AUTHZ
    APR --> EXE
    EXE --> GLD
    EXE --> RBK
    PLN --> DB
    APR --> DB
    EXE --> DB
    RBK --> DB
    AGENT -.-> MCP
```

---

## 4. Ciclo de vida de un plan

```mermaid
stateDiagram-v2
    [*] --> Pending: la IA propone, Rust valida
    Pending --> Approved: usuario autorizado aprueba
    Pending --> Cancelled: rechazo o cancelacion
    Approved --> Executing: snapshot guardado
    Executing --> Completed: todo ok y verificado
    Executing --> Failed: fallo una operacion critica
    Completed --> [*]
    Failed --> [*]
    Cancelled --> [*]
```

Cada operación dentro del plan tiene además su propio estado (`pending`, `running`, `done`, `failed`, `skipped`).

---

## 5. Estructura de carpetas

```
britannia-ai/
├── Cargo.toml
├── README.md
├── .env.example
├── .gitignore
├── config/
│   └── default.toml
├── migrations/
│   └── 001_initial.sql
├── data/
├── src/
│   ├── main.rs
│   ├── lib.rs
│   ├── config/        (mod.rs, settings.rs)
│   ├── bot/           (commands.rs, events.rs, interactions.rs, permissions.rs)
│   ├── ai/            (agent.rs, provider.rs, provider_factory.rs, messages.rs,
│   │                   planner.rs, openrouter.rs, gemini.rs)
│   ├── discord/       (guild.rs, channels.rs, categories.rs, roles.rs,
│   │                   permissions.rs, messages.rs, audit.rs)
│   ├── organization/  (analyzer.rs, classifier.rs, recommendations.rs,
│   │                   cleanup.rs, structure.rs)
│   ├── operations/    (plan.rs, operation.rs, approval.rs, execution.rs, rollback.rs)
│   ├── memory/        (conversation.rs, context.rs)
│   ├── database/      (models.rs, repository.rs)
│   ├── security/      (authorization.rs, validation.rs, policies.rs)
│   ├── mcp/           (fase posterior)
│   └── utils/         (errors.rs)
└── tests/
```

Se puede ajustar si hay una razón técnica, conservando la separación de responsabilidades. Los módulos de fases posteriores se crean solo cuando se llega a ellas.

---

## 6. Stack

| Área | Tecnología |
|---|---|
| Lenguaje | Rust stable, tokio, async/await |
| Discord | serenity + poise (slash commands) |
| IA | OpenRouter (modelos gratis), reqwest, serde, serde_json |
| Persistencia | SQLite + sqlx con migraciones |
| Configuración | dotenvy + TOML |
| Logging | tracing + tracing-subscriber |
| Errores | anyhow + thiserror |

Reglas: versiones exactas en `Cargo.toml`, leer la documentación de **esas** versiones, evitar dependencias innecesarias.

---

## 7. Fases del MVP (1 a 8)

### Fase 1: Fundación
**Objetivo:** proyecto base que compila.
- Inspeccionar el entorno y el directorio actual (no sobrescribir nada existente).
- Crear `Cargo.toml` con dependencias y versiones exactas.
- Crear la estructura de carpetas.
- Configurar Tokio y logging con `tracing`.
- Implementar la carga de configuración (`config/default.toml` + `.env`).
- Crear `.env.example` y `.gitignore`.

**Aceptación:** `cargo check` y `cargo fmt --check` pasan; el programa arranca, lee la config y registra un log.

### Fase 2: Discord base
**Objetivo:** bot conectado que lee el servidor sin usar IA.
- Conectar el bot con intents mínimos.
- Registrar los slash commands con poise.
- Leer categorías, canales de texto y de voz, posiciones y permisos básicos.
- Implementar `/analyze` solo con lógica determinista: estructura actual, canales vacíos, nombres duplicados o similares.
- Implementar `/status`.
- Verificación de permisos para cada comando.

**Aceptación:** `/analyze` devuelve un resumen real del servidor de pruebas.

### Fase 3: Proveedor de IA
**Objetivo:** comunicarse con modelos gratuitos de forma robusta.
- Trait `LlmProvider` simple (enviar mensajes, pedir respuesta JSON).
- Implementación de OpenRouter (API compatible con OpenAI).
- Modelo y lista de modelos de respaldo en configuración.
- Manejo de errores HTTP y de límites (429) con backoff y paso al siguiente modelo.
- Parseo y validación del JSON con serde; un reintento con el error y luego fallo claro.
- Presupuesto máximo de tokens y timeout por llamada.

**Aceptación:** tests con un mock del proveedor; prueba manual opcional con una clave real configurada localmente.

### Fase 4: Agente y planificación
**Objetivo:** que `/organize` genere un plan válido.
- Construir el resumen compacto del servidor (nunca el volcado crudo).
- Prompt del sistema que trata el contenido de Discord como dato no confiable.
- La IA devuelve un plan en JSON: operaciones (crear, renombrar, mover, eliminar), motivo de cada una y dependencias.
- Validación en Rust: IDs que existen, nombres válidos, límites de Discord, jerarquía de roles.
- Modelo de datos del plan y estados (`Pending`, `Approved`, `Executing`, `Completed`, `Failed`, `Cancelled`).
- Guardar el plan en SQLite.
- `/plan` para consultar planes.

**Aceptación:** tests del planificador con planes válidos e inválidos; un plan con IDs inventados es rechazado.

### Fase 5: Aprobación y ejecución
**Objetivo:** aplicar cambios de forma segura.
- Embed con el resumen (cantidad de categorías nuevas, canales movidos, renombrados y eliminaciones) y botones: Ver plan completo, Aprobar, Rechazar, Cancelar.
- La aprobación valida usuario autorizado, servidor, plan y versión del plan.
- Confirmación adicional y específica para eliminaciones, mostrando nombre, ID, tipo, motivo, riesgos y alternativas. Para eliminaciones masivas, segunda confirmación con el número de recursos afectados.
- Ejecutor que respeta dependencias y se detiene si falla una operación crítica.
- Verificación posterior: releer el servidor y comparar con lo esperado.
- `/approve` y `/cancel`.

**Aceptación:** tests de aprobaciones (usuario sin permiso, versión desactualizada, eliminación sin confirmación extra) y una ejecución completa sobre un servidor de pruebas.

### Fase 6: Snapshots, persistencia y auditoría
**Objetivo:** poder volver atrás lo reversible y rastrear todo.
- Snapshot JSON de la estructura (categorías, canales, nombres, posiciones, tipos, temas y permisos) antes de cada plan ejecutado.
- `/backup` para generarlo a mano.
- `/restore` para revertir cambios técnicamente reversibles (renombres, movimientos, posiciones). Las eliminaciones **no** se restauran, y se advierte siempre.
- Registro de auditoría de planes, operaciones, aprobaciones y resultados (`/audit`).
- Memoria por servidor: preferencias y decisiones anteriores (`/memory` para consultar y borrar).
- Aislamiento total de datos entre servidores.

**Aceptación:** tests de persistencia; un restore revierte un renombre y un movimiento.

### Fase 7: Seguridad y endurecimiento
**Objetivo:** cerrar los riesgos principales.
- Lista de administradores autorizados en configuración (decidir criterio: permiso `ADMINISTRATOR`, un rol específico o lista de IDs).
- Rate limiting por usuario y por servidor.
- Límite de operaciones por plan.
- Protección contra prompt injection: contenido de Discord delimitado y tratado como dato.
- Validación estricta de todo argumento que venga de la IA.
- Revisión de logs para garantizar que no expongan tokens ni claves.
- `/settings` y `/provider` (seleccionar proveedor y modelo).

**Aceptación:** tests de seguridad, incluyendo un intento de prompt injection desde un nombre de canal que no altera el plan.

### Fase 8: Pulido del MVP
**Objetivo:** dejarlo usable y documentado.
- Suite de tests completa: agente, planificador, clasificador, duplicados, permisos, aprobaciones, operaciones destructivas y persistencia.
- `cargo fmt`, `cargo check`, `cargo test` y `cargo clippy -- -D warnings` sin errores.
- README con guía de instalación, configuración (cómo crear el bot, intents, permisos y variables de entorno), uso de comandos y límites conocidos.

**Aceptación:** todo compila en Rust stable y las pruebas pasan.

---

## 8. Fases posteriores (después del MVP)

Cada una se hace solo cuando el MVP esté estable.

### Fase 9: Administración ampliada
- Roles: listar, crear, renombrar, colores, permisos, posiciones, detectar redundantes (respetando la jerarquía).
- Permisos: analizar sobrescrituras, detectar canales expuestos y permisos excesivos.
- Canales de voz: límites y bitrate.
- Foros e hilos: consultar, crear, archivar.
- Mensajes: leer accesibles, enviar, editar propios, anuncios, reacciones.

### Fase 10: Autonomía y limpieza avanzada
- Tres niveles de autonomía configurables por servidor:
  1. **Análisis:** solo consulta y recomienda.
  2. **Asistido:** prepara planes y ejecuta los aprobados.
  3. **Autonomía controlada:** cambios no destructivos dentro de límites aprobados; nunca elimina sin confirmación explícita y nunca puede cambiar su propio nivel.
- `/autonomy` para configurarlo.
- `/clean`: detección de duplicados considerando nombre, descripción, finalidad y actividad; propuestas de fusión lógica (reubicar, resumir, archivar), siempre justificadas.

### Fase 11: Más proveedores
- Gemini mediante su API nativa, normalizando mensajes y llamadas a funciones.
- `ProviderFactory` para elegir proveedor según configuración.

### Fase 12: Cliente MCP
- Inspeccionar el repositorio `SaseQ/discord-mcp` (licencia, seguridad, dependencias Java).
- Cliente MCP en Rust con los transportes oficiales.
- Registro de herramientas MCP con clasificación (solo lectura, modificación, destructiva, administrativa) y lista de servidores confiables.
- Las herramientas externas pasan por el mismo sistema de autorización que las nativas.

### Fase 13: Futuro
Moderación inteligente, tickets, eventos, estadísticas de actividad, sugerencias, economía de Minecraft, APIs externas y panel web.

---

## 9. Comandos slash

| Comando | Función | Fase |
|---|---|---|
| `/status` | Estado del sistema | 2 |
| `/analyze` | Analizar la estructura del servidor | 2 |
| `/organize` | Preparar una reorganización | 4 |
| `/plan` | Consultar planes | 4 |
| `/approve` | Aprobar un plan | 5 |
| `/cancel` | Cancelar un plan | 5 |
| `/backup` | Generar un snapshot | 6 |
| `/restore` | Restaurar cambios reversibles | 6 |
| `/audit` | Consultar registros | 6 |
| `/memory` | Consultar o borrar memoria | 6 |
| `/settings` | Configurar el agente | 7 |
| `/provider` | Elegir proveedor y modelo | 7 |
| `/ai` | Conversar con el agente | 9 |
| `/autonomy` | Nivel de autonomía | 10 |
| `/clean` | Duplicados y elementos innecesarios | 10 |

---

## 10. Reglas de trabajo para el agente de programación

- Escribir código real que compile; no dejar funciones centrales simuladas. Si algo no está hecho, decirlo.
- Código e identificadores en inglés; mensajes al usuario en español.
- No inventar APIs; consultar la documentación de las versiones fijadas.
- Corregir errores antes de continuar.
- Las pruebas nunca tocan un servidor de producción: usar mocks o un servidor de pruebas.
- No pedir tokens ni contraseñas en mensajes; indicar cómo configurarlos localmente.
- Al terminar cada fase, informar: qué se implementó, qué archivos se crearon, qué pruebas se ejecutaron y sus resultados, qué falta y qué configuración externa se necesita. Luego esperar confirmación.
