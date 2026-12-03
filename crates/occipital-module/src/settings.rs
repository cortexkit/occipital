//! Chat Views' place in CortexKit's managed settings.
//!
//! The module has no settings: every limit it keeps is fixed in code. It still
//! declares an empty schema to the daemon, so the daemon lists it as adopted
//! and the apps' Settings page says it has no settings, rather than that it
//! isn't managed yet. The daemon wants a user file under the configuration
//! folder even for an empty schema; that file is normally absent, and the
//! module never opens it.

use std::path::PathBuf;

use serde_json::{json, Value};
use subc_client_rs::config::ConfigDeclareRequest;

/// The schema: an object with no settings, refusing any key.
pub fn schema() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "Chat Views",
        "type": "object",
        "properties": {},
        "unevaluatedProperties": false,
    })
}

/// `<config home>/cortexkit/occipital.jsonc`, the only path the daemon accepts
/// for this module's user file.
pub fn user_file() -> PathBuf {
    PathBuf::from(cortexkit_store_types::resolve_config_home())
        .join("cortexkit")
        .join(format!("{}.jsonc", crate::MODULE_ID))
}

/// What the module declares once per connection.
pub fn declaration() -> ConfigDeclareRequest {
    ConfigDeclareRequest::new(schema(), user_file().to_string_lossy(), vec![])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declaration_is_an_empty_schema_at_the_module_s_own_file() {
        let declared = serde_json::to_value(declaration()).unwrap();
        assert_eq!(declared["schema"], schema());
        assert_eq!(
            schema()["$schema"],
            "https://json-schema.org/draft/2020-12/schema"
        );
        let file = PathBuf::from(declared["user_file"].as_str().unwrap());
        assert!(file.ends_with("cortexkit/occipital.jsonc"), "{file:?}");
        assert_eq!(
            file.parent().unwrap().parent().unwrap(),
            std::path::Path::new(&cortexkit_store_types::resolve_config_home())
        );
    }
}
