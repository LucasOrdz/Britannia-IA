-- Migración inicial (Fase 4): persistencia de planes por servidor.
--
-- `guild_id` forma parte de la clave primaria de ambas tablas: todos los
-- datos de un servidor quedan aislados de los de cualquier otro.
-- El estado completo del plan se guarda también como JSON en `plans.plan_json`
-- para poder reconstruirlo aunque el esquema de operaciones evolucione.

CREATE TABLE IF NOT EXISTS plans (
    id          TEXT    NOT NULL,
    guild_id    INTEGER NOT NULL,
    version     INTEGER NOT NULL,
    state       TEXT    NOT NULL,
    plan_json   TEXT    NOT NULL,
    created_by  INTEGER NOT NULL,
    created_at  TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at  TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (guild_id, id),
    CHECK (version > 0)
);

CREATE INDEX IF NOT EXISTS idx_plans_guild_created
    ON plans (guild_id, created_at DESC);

CREATE TABLE IF NOT EXISTS plan_operations (
    guild_id        INTEGER NOT NULL,
    plan_id         TEXT    NOT NULL,
    operation_id    TEXT    NOT NULL,
    position        INTEGER NOT NULL,
    operation_type  TEXT    NOT NULL,
    state           TEXT    NOT NULL,
    reason          TEXT    NOT NULL,
    depends_on_json TEXT    NOT NULL DEFAULT '[]',
    last_error      TEXT,
    PRIMARY KEY (guild_id, plan_id, operation_id),
    FOREIGN KEY (guild_id, plan_id) REFERENCES plans (guild_id, id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_plan_operations_plan
    ON plan_operations (guild_id, plan_id, position);
