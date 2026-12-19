//! Permisos básicos usados por los comandos y por la lectura de canales.

use poise::serenity_prelude::Permissions;

/// Permiso mínimo para ejecutar `/analyze`: Gestionar servidor.
/// Un administrador o el dueño del servidor también lo cumplen.
pub const ANALYZE_REQUIRED: Permissions = Permissions::MANAGE_GUILD;

/// Permisos "básicos" que se resumen al leer las sobrescrituras de un canal.
const BASIC_PERMISSIONS: &[(Permissions, &str)] = &[
    (Permissions::VIEW_CHANNEL, "Ver canal"),
    (Permissions::SEND_MESSAGES, "Enviar mensajes"),
    (Permissions::READ_MESSAGE_HISTORY, "Leer historial"),
    (Permissions::MANAGE_CHANNELS, "Gestionar canal"),
    (Permissions::MANAGE_MESSAGES, "Gestionar mensajes"),
    (Permissions::CONNECT, "Conectar a voz"),
    (Permissions::SPEAK, "Hablar en voz"),
    (Permissions::ADMINISTRATOR, "Administrador"),
];

/// Indica si unos permisos efectivos satisfacen el permiso requerido.
///
/// `ADMINISTRATOR` concede todos los permisos. El dueño del servidor recibe
/// todos los permisos cuando `serenity` calcula los permisos efectivos.
pub fn satisfies(user_permissions: Permissions, required: Permissions) -> bool {
    user_permissions.contains(Permissions::ADMINISTRATOR) || user_permissions.contains(required)
}

/// Nombre legible en español de un permiso conocido.
pub fn describe(permission: Permissions) -> String {
    if permission == Permissions::ADMINISTRATOR {
        return "Administrador".to_string();
    }
    if permission == Permissions::MANAGE_GUILD {
        return "Gestionar servidor".to_string();
    }
    BASIC_PERMISSIONS
        .iter()
        .find(|(candidate, _)| *candidate == permission)
        .map(|(_, label)| (*label).to_string())
        .unwrap_or_else(|| format!("{permission:?}"))
}

/// Lista los permisos básicos afectados por una sobrescritura, separando
/// los permitidos y los denegados.
pub fn describe_overwrite(allow: u64, deny: u64) -> (Vec<&'static str>, Vec<&'static str>) {
    let allow = Permissions::from_bits_truncate(allow);
    let deny = Permissions::from_bits_truncate(deny);

    let mut allowed = Vec::new();
    let mut denied = Vec::new();

    for (permission, label) in BASIC_PERMISSIONS {
        if deny.contains(*permission) {
            denied.push(*label);
        } else if allow.contains(*permission) {
            allowed.push(*label);
        }
    }

    (allowed, denied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn administrator_satisfies_any_requirement() {
        assert!(satisfies(Permissions::ADMINISTRATOR, ANALYZE_REQUIRED));
        assert!(satisfies(
            Permissions::ADMINISTRATOR,
            Permissions::MANAGE_CHANNELS
        ));
    }

    #[test]
    fn required_permission_must_be_present_without_administrator() {
        assert!(satisfies(Permissions::MANAGE_GUILD, ANALYZE_REQUIRED));
        assert!(!satisfies(Permissions::VIEW_CHANNEL, ANALYZE_REQUIRED));
        assert!(!satisfies(
            Permissions::MANAGE_CHANNELS | Permissions::SEND_MESSAGES,
            ANALYZE_REQUIRED
        ));
    }

    #[test]
    fn overwrite_description_separates_allow_and_deny() {
        let allow = (Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES).bits();
        let deny = Permissions::READ_MESSAGE_HISTORY.bits();

        let (allowed, denied) = describe_overwrite(allow, deny);

        assert_eq!(allowed, vec!["Ver canal", "Enviar mensajes"]);
        assert_eq!(denied, vec!["Leer historial"]);
    }

    #[test]
    fn describe_known_and_unknown_permissions() {
        assert_eq!(describe(Permissions::ADMINISTRATOR), "Administrador");
        assert_eq!(describe(Permissions::MANAGE_GUILD), "Gestionar servidor");
        assert_eq!(
            describe(Permissions::BAN_MEMBERS),
            format!("{:?}", Permissions::BAN_MEMBERS)
        );
    }
}
