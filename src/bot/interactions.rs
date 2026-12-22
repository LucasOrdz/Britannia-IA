//! Embed resumen de planes, botones de interacción y su manejo (Fase 5).
//!
//! Los botones llevan en su `custom_id` el servidor, la versión y el ID del
//! plan. Cada clic se valida contra SQLite (servidor, plan, versión y estado)
//! y contra los permisos del usuario antes de modificar nada.

use std::fmt::Write as _;

use poise::serenity_prelude as serenity;
use serenity::{
    ButtonStyle, Colour, ComponentInteraction, CreateActionRow, CreateButton, CreateEmbed,
    CreateEmbedFooter, CreateInteractionResponse, CreateInteractionResponseMessage,
    EditInteractionResponse,
};

use crate::bot::execution::execute_approved_plan;
use crate::bot::{BotData, Error};
use crate::database::StoredPlan;
use crate::database::repository::{self, PlanTransitionOutcome};
use crate::discord::guild::GuildSnapshot;
use crate::discord::permissions::{ANALYZE_REQUIRED, describe, satisfies};
use crate::operations::approval::{ApprovalFlow, ApprovalOutcome};
use crate::operations::plan::{OperationType, Plan, PlanState};
use crate::operations::validation::{BotAuthority, validate_plan_with_authority};

const CUSTOM_ID_PREFIX: &str = "britannia-plan";
const DISCORD_MESSAGE_LIMIT: usize = 2000;

/// Acción asociada a un botón del embed de un plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanAction {
    View,
    Approve,
    Reject,
    Cancel,
}

impl PlanAction {
    fn key(self) -> &'static str {
        match self {
            Self::View => "view",
            Self::Approve => "approve",
            Self::Reject => "reject",
            Self::Cancel => "cancel",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        match key {
            "view" => Some(Self::View),
            "approve" => Some(Self::Approve),
            "reject" => Some(Self::Reject),
            "cancel" => Some(Self::Cancel),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::View => "Ver plan completo",
            Self::Approve => "Aprobar",
            Self::Reject => "Rechazar",
            Self::Cancel => "Cancelar",
        }
    }

    fn style(self) -> ButtonStyle {
        match self {
            Self::View => ButtonStyle::Secondary,
            Self::Approve => ButtonStyle::Success,
            Self::Reject => ButtonStyle::Danger,
            Self::Cancel => ButtonStyle::Secondary,
        }
    }
}

/// Datos que viajan en el `custom_id` de un botón de plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonContext {
    pub action: PlanAction,
    pub guild_id: u64,
    pub version: u32,
    pub plan_id: String,
}

/// Construye el `custom_id` de un botón para un plan concreto.
pub fn build_custom_id(action: PlanAction, guild_id: u64, version: u32, plan_id: &str) -> String {
    format!(
        "{CUSTOM_ID_PREFIX}:{}:{guild_id}:{version}:{plan_id}",
        action.key()
    )
}

/// Interpreta el `custom_id` de un botón. Devuelve `None` si no es nuestro.
pub fn parse_custom_id(raw: &str) -> Option<ButtonContext> {
    let mut parts = raw.splitn(5, ':');
    if parts.next()? != CUSTOM_ID_PREFIX {
        return None;
    }
    let action = PlanAction::from_key(parts.next()?)?;
    let guild_id = parts.next()?.parse::<u64>().ok()?;
    let version = parts.next()?.parse::<u32>().ok()?;
    let plan_id = parts.next()?;
    if plan_id.is_empty() {
        return None;
    }
    Some(ButtonContext {
        action,
        guild_id,
        version,
        plan_id: plan_id.to_string(),
    })
}

/// Conteos que se muestran en el embed resumen del plan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanEmbedCounts {
    pub new_categories: usize,
    pub new_channels: usize,
    pub moved_channels: usize,
    pub renamed_channels: usize,
    pub deletions: usize,
}

/// Calcula los conteos del embed a partir de las operaciones del plan.
pub fn plan_embed_counts(plan: &Plan) -> PlanEmbedCounts {
    let mut counts = PlanEmbedCounts::default();
    for operation in &plan.operations {
        match operation.r#type {
            OperationType::CreateCategory { .. } => counts.new_categories += 1,
            OperationType::CreateChannel { .. } => counts.new_channels += 1,
            OperationType::MoveChannel { .. } => counts.moved_channels += 1,
            OperationType::RenameChannel { .. } => counts.renamed_channels += 1,
            OperationType::DeleteChannel { .. } => counts.deletions += 1,
        }
    }
    counts
}

fn state_colour(state: PlanState) -> Colour {
    match state {
        PlanState::Pending => Colour::from_rgb(52, 152, 219),
        PlanState::Approved => Colour::from_rgb(46, 204, 113),
        PlanState::Executing => Colour::from_rgb(241, 196, 15),
        PlanState::Completed => Colour::from_rgb(39, 174, 96),
        PlanState::Failed => Colour::from_rgb(231, 76, 60),
        PlanState::Cancelled => Colour::from_rgb(149, 165, 166),
    }
}

/// Construye el embed resumen de un plan.
pub fn plan_summary_embed(plan: &Plan) -> CreateEmbed {
    let counts = plan_embed_counts(plan);
    let mut description = String::new();
    let _ = writeln!(
        description,
        "Plan `{}` · versión {} · estado **{}**",
        plan.id.replace('`', "'"),
        plan.version,
        plan.state
    );
    let _ = writeln!(description, "Servidor ID: {}", plan.guild_id);

    if plan.summary.destructive_operations {
        description.push_str(
            "\n⚠️ Este plan incluye **eliminaciones** (operación destructiva irreversible).\n",
        );
    }
    if plan.summary.mass_operations {
        description.push_str(
            "\n⚠️ Este plan es **masivo** (más de 5 operaciones o más de 2 eliminaciones).\n",
        );
    }

    CreateEmbed::new()
        .title("Resumen del plan de reorganización")
        .colour(state_colour(plan.state))
        .description(description.trim_end().to_string())
        .field("Categorías nuevas", counts.new_categories.to_string(), true)
        .field("Canales nuevos", counts.new_channels.to_string(), true)
        .field("Canales movidos", counts.moved_channels.to_string(), true)
        .field(
            "Canales renombrados",
            counts.renamed_channels.to_string(),
            true,
        )
        .field("Eliminaciones", counts.deletions.to_string(), true)
        .field(
            "Total de operaciones",
            plan.summary.total_operations.to_string(),
            true,
        )
        .footer(CreateEmbedFooter::new(
            "Britannia AI · aprueba o cancela el plan con los botones o con /approve y /cancel",
        ))
}

/// Botones disponibles para el estado actual del plan.
pub fn plan_action_components(plan: &Plan) -> Vec<CreateActionRow> {
    let available: Vec<PlanAction> = match plan.state {
        PlanState::Pending => vec![
            PlanAction::View,
            PlanAction::Approve,
            PlanAction::Reject,
            PlanAction::Cancel,
        ],
        PlanState::Approved => vec![PlanAction::View, PlanAction::Cancel],
        _ => Vec::new(),
    };

    if available.is_empty() {
        return Vec::new();
    }

    let buttons = available
        .into_iter()
        .map(|action| {
            CreateButton::new(build_custom_id(
                action,
                plan.guild_id,
                plan.version,
                &plan.id,
            ))
            .label(action.label())
            .style(action.style())
        })
        .collect();

    vec![CreateActionRow::Buttons(buttons)]
}

/// Texto completo del plan para el botón «Ver plan completo».
pub fn complete_plan_text(plan: &Plan) -> String {
    let mut message = String::new();
    let _ = writeln!(message, "**Plan `{}`**", plan.id.replace('`', "'"));
    let _ = writeln!(
        message,
        "Estado: {} · Versión: {} · Servidor ID: {}",
        plan.state, plan.version, plan.guild_id
    );
    let _ = writeln!(message, "Operaciones:");
    for operation in &plan.operations {
        let _ = writeln!(
            message,
            "- `{}` ({}) · {} · {}",
            operation.id.replace('`', "'"),
            operation_type_label(&operation.r#type),
            operation.state,
            operation.reason
        );
        if let Some(error) = &operation.last_error {
            let _ = writeln!(message, "  último error: {error}");
        }
    }
    truncate_message(message, DISCORD_MESSAGE_LIMIT)
}

/// Separa los IDs de operación introducidos por el usuario en la confirmación
/// de eliminaciones (acepta comas, punto y coma o espacios).
pub fn parse_confirmation_ids(raw: &str) -> Vec<String> {
    raw.split([',', ';', ' ', '\n'])
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect()
}

/// Detalle completo de las eliminaciones de un plan: nombre, ID, tipo, motivo,
/// riesgos y alternativas. Se muestra antes de pedir confirmación explícita.
pub fn destructive_details_text(plan: &Plan, snapshot: &GuildSnapshot) -> String {
    let mut message = String::new();
    let _ = writeln!(
        message,
        "⚠️ **Confirmación de eliminaciones requerida** para el plan `{}`",
        plan.id.replace('`', "'")
    );
    message.push_str(
        "Las eliminaciones son irreversibles: Discord no permite recuperar el canal ni su historial, y `/restore` no restaura eliminaciones.\n",
    );

    for operation in &plan.operations {
        let OperationType::DeleteChannel { channel_id } = operation.r#type else {
            continue;
        };
        let channel = snapshot
            .channels
            .iter()
            .find(|channel| channel.id == channel_id);
        let name = channel
            .map(|channel| channel.name.replace('`', "'"))
            .unwrap_or_else(|| "(no encontrado en la caché)".to_string());
        let kind = channel
            .map(|channel| channel.kind.label())
            .unwrap_or("desconocido");
        let _ = writeln!(
            message,
            "\n- Operación `{}` — **{name}** · ID `{channel_id}` · tipo: {kind}\n  Motivo: {}\n  Riesgos: se elimina el recurso y su historial/configuración de forma permanente.",
            operation.id.replace('`', "'"),
            operation.reason.replace('`', "'")
        );
        let alternative = match channel {
            Some(channel) if channel.kind == crate::discord::channels::ChannelKind::Category => {
                "revisa los canales que contiene y considera renombrarla o conservarla si sigue en uso."
            }
            Some(channel) if channel.last_message_id.is_none() => {
                "el canal no registra mensajes; si solo sobra, considera moverlo o renombrarlo antes de eliminarlo."
            }
            Some(_) => {
                "considera archivar/mover el canal o fusionar su contenido en otro antes de eliminarlo."
            }
            None => "comprueba que el canal siga existiendo antes de confirmar la eliminación.",
        };
        let _ = writeln!(message, "  Alternativas: {alternative}");
    }

    let ids = plan
        .operations
        .iter()
        .filter_map(|operation| match operation.r#type {
            OperationType::DeleteChannel { .. } => Some(operation.id.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(",");
    let _ = writeln!(
        message,
        "\nPara confirmar, usa `/approve id:{} confirmar_eliminacion:{}`{}",
        plan.id.replace('`', "'"),
        ids,
        if plan.summary.mass_operations {
            format!(
                " y además `confirmar_masivo:{}`.",
                plan.summary.total_operations
            )
        } else {
            ".".to_string()
        }
    );
    truncate_message(message, DISCORD_MESSAGE_LIMIT)
}

/// Texto de la confirmación masiva: exige el número exacto de recursos
/// afectados antes de aprobar un plan masivo.
pub fn mass_confirmation_text(plan: &Plan) -> String {
    format!(
        "⚠️ **Confirmación masiva requerida** para el plan `{}`\n\
         Este plan es masivo y afecta a **{} recursos/operaciones** ({} eliminaciones).\n\
         Para confirmar explícitamente, usa `/approve id:{} confirmar_masivo:{}` \
         con el número exacto de recursos afectados. Si el número no coincide, el plan se rechazará y quedará cancelado.",
        plan.id.replace('`', "'"),
        plan.summary.total_operations,
        plan.summary.deletions,
        plan.id.replace('`', "'"),
        plan.summary.total_operations
    )
}

fn operation_type_label(operation_type: &OperationType) -> &'static str {
    match operation_type {
        OperationType::CreateCategory { .. } => "crear categoría",
        OperationType::CreateChannel { .. } => "crear canal",
        OperationType::RenameChannel { .. } => "renombrar",
        OperationType::MoveChannel { .. } => "mover",
        OperationType::DeleteChannel { .. } => "eliminar",
    }
}

pub(crate) fn truncate_message(mut message: String, max_chars: usize) -> String {
    if message.chars().count() <= max_chars {
        return message;
    }
    let suffix = "\n… (plan truncado)";
    let keep = max_chars.saturating_sub(suffix.chars().count());
    let cut = message
        .char_indices()
        .nth(keep)
        .map(|(index, _)| index)
        .unwrap_or(message.len());
    message.truncate(cut);
    message.push_str(suffix);
    message
}

/// Motivo por el que se rechaza el clic en un botón.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ButtonDenial {
    InvalidCustomId,
    OutsideGuild,
    GuildMismatch { expected: u64, actual: Option<u64> },
    Unauthorized,
    PlanNotFound,
    PlanIdMismatch { expected: String, actual: String },
    VersionMismatch { expected: u32, actual: u32 },
    AlreadyProcessed { state: PlanState },
    CannotCancel { state: PlanState },
}

impl ButtonDenial {
    /// Mensaje en español para responder al usuario que pulsó el botón.
    pub fn message(&self) -> String {
        match self {
            Self::InvalidCustomId => {
                "Este botón no pertenece a Britannia AI o sus datos son inválidos.".to_string()
            }
            Self::OutsideGuild => {
                "Este botón solo se puede usar dentro de un servidor.".to_string()
            }
            Self::GuildMismatch { expected, actual } => format!(
                "El botón pertenece al servidor {expected}, pero esta interacción llegó desde {}.",
                actual
                    .map(|id| id.to_string())
                    .unwrap_or_else(|| "un mensaje directo".to_string())
            ),
            Self::Unauthorized => format!(
                "No tienes permiso para esta acción. Necesitas el permiso **{}** (o **Administrador**).",
                describe(ANALYZE_REQUIRED)
            ),
            Self::PlanNotFound => {
                "No encontré este plan en el servidor (puede haber sido eliminado).".to_string()
            }
            Self::PlanIdMismatch { expected, actual } => format!(
                "El botón apunta al plan `{}`, pero SQLite devolvió `{}`.",
                expected.replace('`', "'"),
                actual.replace('`', "'")
            ),
            Self::VersionMismatch { expected, actual } => format!(
                "El botón corresponde a la versión {expected} del plan, pero la versión actual es {actual}. Pide un plan nuevo con `/organize`."
            ),
            Self::AlreadyProcessed { state } => {
                format!("Este plan ya no está pendiente (estado actual: {state}).")
            }
            Self::CannotCancel { state } => {
                format!("El plan no se puede cancelar en su estado actual ({state}).")
            }
        }
    }
}

/// Valida un clic de botón contra usuario, servidor, plan, versión y estado.
pub fn validate_button_target(
    button: &ButtonContext,
    interaction_guild_id: Option<u64>,
    stored: Option<&StoredPlan>,
    is_authorized: bool,
) -> Result<(), ButtonDenial> {
    let Some(actual_guild) = interaction_guild_id else {
        return Err(ButtonDenial::OutsideGuild);
    };
    if actual_guild != button.guild_id {
        return Err(ButtonDenial::GuildMismatch {
            expected: button.guild_id,
            actual: Some(actual_guild),
        });
    }
    if !is_authorized {
        return Err(ButtonDenial::Unauthorized);
    }
    let Some(stored) = stored else {
        return Err(ButtonDenial::PlanNotFound);
    };
    if stored.id != button.plan_id {
        return Err(ButtonDenial::PlanIdMismatch {
            expected: button.plan_id.clone(),
            actual: stored.id.clone(),
        });
    }
    if stored.version != button.version {
        return Err(ButtonDenial::VersionMismatch {
            expected: button.version,
            actual: stored.version,
        });
    }
    match button.action {
        PlanAction::View => Ok(()),
        PlanAction::Approve | PlanAction::Reject => {
            if stored.state == PlanState::Pending {
                Ok(())
            } else {
                Err(ButtonDenial::AlreadyProcessed {
                    state: stored.state,
                })
            }
        }
        PlanAction::Cancel => match stored.state {
            PlanState::Pending | PlanState::Approved => Ok(()),
            state => Err(ButtonDenial::CannotCancel { state }),
        },
    }
}

fn is_authorized_member(
    serenity_ctx: &serenity::Context,
    guild_id: u64,
    member: Option<&serenity::Member>,
) -> bool {
    let Some(member) = member else {
        return false;
    };
    let permissions = member.permissions.or_else(|| {
        serenity::GuildId::new(guild_id)
            .to_guild_cached(&serenity_ctx.cache)
            .map(|guild| guild.member_permissions(member))
    });
    permissions.is_some_and(|permissions| satisfies(permissions, ANALYZE_REQUIRED))
}

fn snapshot_and_authority(
    serenity_ctx: &serenity::Context,
    guild_id: u64,
) -> Option<(GuildSnapshot, Option<BotAuthority>)> {
    let guild = serenity::GuildId::new(guild_id).to_guild_cached(&serenity_ctx.cache)?;
    let snapshot = GuildSnapshot::from_guild(&guild);
    let bot_id = serenity_ctx.cache.current_user().id;
    let authority = guild.members.get(&bot_id).map(|member| {
        let permissions = guild.member_permissions(member);
        let top_role_position = member
            .roles
            .iter()
            .filter_map(|role_id| guild.roles.get(role_id))
            .map(|role| role.position)
            .max()
            .unwrap_or(0);
        BotAuthority {
            can_manage_channels: satisfies(permissions, serenity::Permissions::MANAGE_CHANNELS),
            top_role_position,
            target_roles: Vec::new(),
        }
    });
    Some((snapshot, authority))
}

/// Maneja un evento de interacción de componente (clic en botón) de un plan.
pub async fn handle_component(
    framework: poise::FrameworkContext<'_, BotData, Error>,
    component: &ComponentInteraction,
) -> Result<(), Error> {
    let Some(button) = parse_custom_id(&component.data.custom_id) else {
        return Ok(());
    };
    let serenity_ctx = framework.serenity_context;
    let data = framework.user_data;
    let interaction_guild_id = component.guild_id.map(|id| id.get());
    let is_authorized = interaction_guild_id.is_some_and(|guild_id| {
        is_authorized_member(serenity_ctx, guild_id, component.member.as_ref())
    });

    // Negativas tempranas antes de tocar SQLite.
    if let Err(denial) = validate_button_target(&button, interaction_guild_id, None, is_authorized)
    {
        // `PlanNotFound` es esperable aquí: todavía no consultamos el plan.
        if !matches!(denial, ButtonDenial::PlanNotFound) {
            return respond_ephemeral(component, serenity_ctx, denial.message()).await;
        }
    }

    let stored = match repository::get_plan(&data.db, button.guild_id, &button.plan_id).await {
        Ok(stored) => stored,
        Err(error) => {
            return respond_ephemeral(
                component,
                serenity_ctx,
                format!("No se pudo leer el plan desde SQLite: {error}"),
            )
            .await;
        }
    };

    if let Err(denial) = validate_button_target(
        &button,
        interaction_guild_id,
        stored.as_ref(),
        is_authorized,
    ) {
        return respond_ephemeral(component, serenity_ctx, denial.message()).await;
    }
    let stored = stored.expect("validado como existente");

    match button.action {
        PlanAction::View => {
            respond_ephemeral(component, serenity_ctx, complete_plan_text(&stored.plan)).await
        }
        PlanAction::Approve => {
            let Some((snapshot, authority)) = snapshot_and_authority(serenity_ctx, button.guild_id)
            else {
                return respond_ephemeral(
                    component,
                    serenity_ctx,
                    "No pude leer este servidor desde la caché del bot. Inténtalo de nuevo en unos segundos.",
                )
                .await;
            };
            let validation =
                validate_plan_with_authority(&stored.plan, &snapshot, false, authority.as_ref());
            let flow = ApprovalFlow::for_plan(button.guild_id, button.version);
            let user_id = component.user.id.get();

            match flow.approve(&stored.plan, user_id, is_authorized, &validation) {
                ApprovalOutcome::Approved => {
                    approve_and_execute_component(
                        component,
                        serenity_ctx,
                        &data.db,
                        &stored,
                        user_id,
                    )
                    .await
                }
                ApprovalOutcome::RequiresDestructiveConfirmation { .. } => {
                    let mut detail = destructive_details_text(&stored.plan, &snapshot);
                    if stored.plan.summary.mass_operations {
                        detail.push_str("\n\n");
                        detail.push_str(&mass_confirmation_text(&stored.plan));
                    }
                    respond_ephemeral(
                        component,
                        serenity_ctx,
                        truncate_message(detail, DISCORD_MESSAGE_LIMIT),
                    )
                    .await
                }
                ApprovalOutcome::RequiresMassConfirmation { .. } => {
                    respond_ephemeral(
                        component,
                        serenity_ctx,
                        mass_confirmation_text(&stored.plan),
                    )
                    .await
                }
                ApprovalOutcome::AlreadyProcessed => {
                    respond_ephemeral(
                        component,
                        serenity_ctx,
                        ButtonDenial::AlreadyProcessed {
                            state: stored.state,
                        }
                        .message(),
                    )
                    .await
                }
                ApprovalOutcome::Invalid { report } => {
                    respond_ephemeral(
                        component,
                        serenity_ctx,
                        format!(
                            "El plan no pasó la validación:\n{}",
                            format_validation_errors(&report)
                        ),
                    )
                    .await
                }
            }
        }
        PlanAction::Reject => {
            transition_and_respond(
                component,
                serenity_ctx,
                &data.db,
                &stored,
                &[PlanState::Pending],
                PlanState::Cancelled,
                "Plan rechazado: quedó cancelado y no se ejecutará.".to_string(),
            )
            .await
        }
        PlanAction::Cancel => {
            transition_and_respond(
                component,
                serenity_ctx,
                &data.db,
                &stored,
                &[PlanState::Pending, PlanState::Approved],
                PlanState::Cancelled,
                "Plan cancelado: no se ejecutará.".to_string(),
            )
            .await
        }
    }
}

async fn approve_and_execute_component(
    component: &ComponentInteraction,
    serenity_ctx: &serenity::Context,
    db: &sqlx::SqlitePool,
    stored: &StoredPlan,
    user_id: u64,
) -> Result<(), Error> {
    let transition = repository::transition_plan_state(
        db,
        stored.guild_id,
        &stored.id,
        stored.version,
        &[PlanState::Pending],
        PlanState::Approved,
    )
    .await;

    match transition {
        Ok(PlanTransitionOutcome::Updated(updated)) => {
            component.defer(serenity_ctx).await?;
            let response = match execute_approved_plan(serenity_ctx, db, &updated).await {
                Ok(report) => EditInteractionResponse::new()
                    .content(truncate_message(
                        format!(
                            "Plan aprobado por el usuario {user_id} y ejecutado.\n{}",
                            report.to_discord_message()
                        ),
                        DISCORD_MESSAGE_LIMIT,
                    ))
                    .embed(plan_summary_embed(&report.plan))
                    .components(plan_action_components(&report.plan)),
                Err(error) => EditInteractionResponse::new().content(format!(
                    "Plan aprobado, pero no se pudo completar la ejecución: {error}"
                )),
            };
            component.edit_response(serenity_ctx, response).await?;
            Ok(())
        }
        Ok(PlanTransitionOutcome::NotFound) => {
            respond_ephemeral(
                component,
                serenity_ctx,
                ButtonDenial::PlanNotFound.message(),
            )
            .await
        }
        Ok(PlanTransitionOutcome::VersionMismatch { current_version }) => {
            respond_ephemeral(
                component,
                serenity_ctx,
                ButtonDenial::VersionMismatch {
                    expected: stored.version,
                    actual: current_version,
                }
                .message(),
            )
            .await
        }
        Ok(PlanTransitionOutcome::NotAllowed { current_state }) => {
            respond_ephemeral(
                component,
                serenity_ctx,
                ButtonDenial::AlreadyProcessed {
                    state: current_state,
                }
                .message(),
            )
            .await
        }
        Err(error) => {
            respond_ephemeral(
                component,
                serenity_ctx,
                format!("No se pudo guardar el estado aprobado en SQLite: {error}"),
            )
            .await
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn transition_and_respond(
    component: &ComponentInteraction,
    serenity_ctx: &serenity::Context,
    db: &sqlx::SqlitePool,
    stored: &StoredPlan,
    allowed_from: &[PlanState],
    new_state: PlanState,
    content: String,
) -> Result<(), Error> {
    match repository::transition_plan_state(
        db,
        stored.guild_id,
        &stored.id,
        stored.version,
        allowed_from,
        new_state,
    )
    .await
    {
        Ok(PlanTransitionOutcome::Updated(updated)) => {
            let response = CreateInteractionResponseMessage::new()
                .content(content)
                .embed(plan_summary_embed(&updated.plan))
                .components(plan_action_components(&updated.plan));
            component
                .create_response(
                    serenity_ctx,
                    CreateInteractionResponse::UpdateMessage(response),
                )
                .await?;
            Ok(())
        }
        Ok(PlanTransitionOutcome::NotFound) => {
            respond_ephemeral(
                component,
                serenity_ctx,
                ButtonDenial::PlanNotFound.message(),
            )
            .await
        }
        Ok(PlanTransitionOutcome::VersionMismatch { current_version }) => {
            respond_ephemeral(
                component,
                serenity_ctx,
                ButtonDenial::VersionMismatch {
                    expected: stored.version,
                    actual: current_version,
                }
                .message(),
            )
            .await
        }
        Ok(PlanTransitionOutcome::NotAllowed { current_state }) => {
            let denial = if new_state == PlanState::Cancelled {
                ButtonDenial::CannotCancel {
                    state: current_state,
                }
            } else {
                ButtonDenial::AlreadyProcessed {
                    state: current_state,
                }
            };
            respond_ephemeral(component, serenity_ctx, denial.message()).await
        }
        Err(error) => {
            respond_ephemeral(
                component,
                serenity_ctx,
                format!("No se pudo actualizar el plan en SQLite: {error}"),
            )
            .await
        }
    }
}

/// Responde solo al usuario que pulsó el botón sin modificar el embed original.
pub async fn respond_ephemeral(
    component: &ComponentInteraction,
    serenity_ctx: &serenity::Context,
    content: impl Into<String>,
) -> Result<(), Error> {
    let response = CreateInteractionResponseMessage::new()
        .content(content)
        .ephemeral(true);
    component
        .create_response(serenity_ctx, CreateInteractionResponse::Message(response))
        .await?;
    Ok(())
}

/// Formatea los errores de validación como lista legible.
pub fn format_validation_errors(
    report: &crate::operations::validation::ValidationReport,
) -> String {
    if report.errors.is_empty() {
        return "- error de validación desconocido".to_string();
    }
    report
        .errors
        .iter()
        .map(|error| format!("- {error}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations::plan::{Operation, OperationState, PlanSummary};

    fn op(id: &str, r#type: OperationType) -> Operation {
        Operation {
            id: id.to_string(),
            r#type,
            reason: "motivo".to_string(),
            depends_on: Vec::new(),
            state: OperationState::Pending,
            last_error: None,
        }
    }

    fn full_plan(state: PlanState) -> Plan {
        let mut plan = Plan::new_pending(
            "plan-100-1".to_string(),
            100,
            3,
            vec![
                op(
                    "op-1",
                    OperationType::CreateCategory {
                        name: "Comunidad".to_string(),
                        position: None,
                    },
                ),
                op(
                    "op-2",
                    OperationType::CreateChannel {
                        name: "anuncios".to_string(),
                        kind: crate::discord::channels::ChannelKind::Text,
                        parent_id: None,
                        position: None,
                        topic: None,
                        nsfw: false,
                    },
                ),
                op(
                    "op-3",
                    OperationType::MoveChannel {
                        channel_id: 10,
                        new_parent_id: Some(5),
                        new_position: Some(1),
                    },
                ),
                op(
                    "op-4",
                    OperationType::RenameChannel {
                        channel_id: 11,
                        new_name: "charla".to_string(),
                    },
                ),
                op("op-5", OperationType::DeleteChannel { channel_id: 12 }),
            ],
        );
        plan.state = state;
        plan
    }

    fn stored_plan(state: PlanState) -> StoredPlan {
        let plan = full_plan(state);
        StoredPlan {
            id: plan.id.clone(),
            guild_id: plan.guild_id,
            version: plan.version,
            state: plan.state,
            plan,
            created_by: 1,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            updated_at: "2026-01-01T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn custom_id_roundtrips_for_every_action() {
        for action in [
            PlanAction::View,
            PlanAction::Approve,
            PlanAction::Reject,
            PlanAction::Cancel,
        ] {
            let raw = build_custom_id(action, 123456789, 4, "plan-123-999");
            let parsed = parse_custom_id(&raw).expect("custom_id válido");
            assert_eq!(
                parsed,
                ButtonContext {
                    action,
                    guild_id: 123456789,
                    version: 4,
                    plan_id: "plan-123-999".to_string(),
                }
            );
        }
    }

    #[test]
    fn invalid_custom_ids_are_ignored() {
        assert!(parse_custom_id("otra-cosa:view:1:1:plan").is_none());
        assert!(parse_custom_id("britannia-plan:unknown:1:1:plan").is_none());
        assert!(parse_custom_id("britannia-plan:view:x:1:plan").is_none());
        assert!(parse_custom_id("britannia-plan:view:1:x:plan").is_none());
        assert!(parse_custom_id("britannia-plan:view:1:1:").is_none());
        assert!(parse_custom_id("britannia-plan:view:1:1").is_none());
    }

    #[test]
    fn embed_counts_cover_all_operation_types() {
        let plan = full_plan(PlanState::Pending);
        let counts = plan_embed_counts(&plan);
        assert_eq!(
            counts,
            PlanEmbedCounts {
                new_categories: 1,
                new_channels: 1,
                moved_channels: 1,
                renamed_channels: 1,
                deletions: 1,
            }
        );
    }

    #[test]
    fn pending_plan_has_all_four_buttons() {
        let plan = full_plan(PlanState::Pending);
        let rows = plan_action_components(&plan);
        assert_eq!(rows.len(), 1);
        let CreateActionRow::Buttons(buttons) = &rows[0] else {
            panic!("debería ser una fila de botones");
        };
        let labels: Vec<_> = buttons
            .iter()
            .map(|button| {
                let json = serde_json::to_value(button).expect("serializar botón");
                json.get("label")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default()
                    .to_string()
            })
            .collect();
        assert_eq!(
            labels,
            vec!["Ver plan completo", "Aprobar", "Rechazar", "Cancelar",]
        );
    }

    #[test]
    fn terminal_plan_has_no_buttons_and_approved_only_allows_cancel() {
        assert!(plan_action_components(&full_plan(PlanState::Cancelled)).is_empty());
        assert!(plan_action_components(&full_plan(PlanState::Completed)).is_empty());
        let rows = plan_action_components(&full_plan(PlanState::Approved));
        let CreateActionRow::Buttons(buttons) = &rows[0] else {
            panic!("debería ser una fila de botones");
        };
        assert_eq!(buttons.len(), 2);
    }

    #[test]
    fn button_validation_checks_user_guild_plan_version_and_state() {
        let stored = stored_plan(PlanState::Pending);
        let button = ButtonContext {
            action: PlanAction::Approve,
            guild_id: 100,
            version: 3,
            plan_id: "plan-100-1".to_string(),
        };

        assert_eq!(
            validate_button_target(&button, Some(100), Some(&stored), true),
            Ok(())
        );
        assert_eq!(
            validate_button_target(&button, None, Some(&stored), true),
            Err(ButtonDenial::OutsideGuild)
        );
        assert_eq!(
            validate_button_target(&button, Some(200), Some(&stored), true),
            Err(ButtonDenial::GuildMismatch {
                expected: 100,
                actual: Some(200)
            })
        );
        assert_eq!(
            validate_button_target(&button, Some(100), Some(&stored), false),
            Err(ButtonDenial::Unauthorized)
        );
        assert_eq!(
            validate_button_target(&button, Some(100), None, true),
            Err(ButtonDenial::PlanNotFound)
        );

        let mut wrong_version = stored.clone();
        wrong_version.version = 4;
        assert_eq!(
            validate_button_target(&button, Some(100), Some(&wrong_version), true),
            Err(ButtonDenial::VersionMismatch {
                expected: 3,
                actual: 4
            })
        );

        let cancelled = stored_plan(PlanState::Cancelled);
        assert_eq!(
            validate_button_target(&button, Some(100), Some(&cancelled), true),
            Err(ButtonDenial::AlreadyProcessed {
                state: PlanState::Cancelled
            })
        );

        let cancel_button = ButtonContext {
            action: PlanAction::Cancel,
            ..button.clone()
        };
        let approved = stored_plan(PlanState::Approved);
        assert_eq!(
            validate_button_target(&cancel_button, Some(100), Some(&approved), true),
            Ok(())
        );
        let completed = stored_plan(PlanState::Completed);
        assert_eq!(
            validate_button_target(&cancel_button, Some(100), Some(&completed), true),
            Err(ButtonDenial::CannotCancel {
                state: PlanState::Completed
            })
        );
    }

    #[test]
    fn complete_plan_text_is_truncated_safely() {
        let mut plan = full_plan(PlanState::Pending);
        plan.operations[0].reason = "á".repeat(5000);
        let text = complete_plan_text(&plan);
        assert!(text.chars().count() <= DISCORD_MESSAGE_LIMIT);
        assert!(text.contains("truncado"));
    }

    #[test]
    fn destructive_details_include_resource_reason_risks_and_alternatives() {
        let plan = full_plan(PlanState::Pending);
        let mut snapshot = crate::discord::guild::GuildSnapshot {
            id: 100,
            name: "Prueba".to_string(),
            owner_id: 1,
            role_count: 1,
            channels: Vec::new(),
        };
        snapshot
            .channels
            .push(crate::discord::channels::ChannelInfo {
                id: 12,
                name: "canal-viejo".to_string(),
                kind: crate::discord::channels::ChannelKind::Text,
                position: 0,
                parent_id: None,
                topic: None,
                nsfw: false,
                user_limit: None,
                last_message_id: None,
                permission_overwrites: Vec::new(),
            });

        let detail = destructive_details_text(&plan, &snapshot);
        assert!(detail.contains("canal-viejo"));
        assert!(detail.contains("12"));
        assert!(detail.contains("texto"));
        assert!(detail.contains("motivo"));
        assert!(detail.contains("Riesgos"));
        assert!(detail.contains("Alternativas"));
        assert!(detail.contains("confirmar_eliminacion:op-5"));

        assert_eq!(
            parse_confirmation_ids(" op-5, op-6 ;op-7 "),
            vec!["op-5".to_string(), "op-6".to_string(), "op-7".to_string()]
        );
    }

    #[test]
    fn mass_confirmation_text_shows_exact_count() {
        let mut plan = full_plan(PlanState::Pending);
        plan.operations.extend((0..2).map(|i| {
            op(
                &format!("op-extra-{i}"),
                OperationType::CreateCategory {
                    name: format!("Extra {i}"),
                    position: None,
                },
            )
        }));
        plan.summary = PlanSummary::from_operations(&plan.operations);
        let text = mass_confirmation_text(&plan);
        assert!(text.contains("7"));
        assert!(text.contains("confirmar_masivo:7"));
    }

    #[test]
    fn summary_matches_manual_counts() {
        let plan = full_plan(PlanState::Pending);
        assert_eq!(plan.summary, PlanSummary::from_operations(&plan.operations));
    }
}
