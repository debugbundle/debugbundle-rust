//! Single-decision bodies for a trusted server queue. No project transport or relay.
use hmac::{Hmac, Mac};
use serde_json::json;
use sha2::Sha256;

pub struct Security {
    key: Option<[u8; 32]>,
    version: u16,
    tenant: String,
}
fn valid(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
}
pub fn security_framework() -> Security {
    Security {
        key: None,
        version: 0,
        tenant: String::new(),
    }
}
pub fn security(key: &str, version: u16, tenant: &str) -> Option<Security> {
    if key.len() != 64
        || !key
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        || version == 0
        || !valid(tenant)
    {
        return None;
    }
    let mut bytes = [0u8; 32];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&key[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(Security {
        key: Some(bytes),
        version,
        tenant: tenant.to_owned(),
    })
}
impl Security {
    pub fn sign_in_failed(&self, account_ref: Option<&str>) -> Option<String> {
        self.body("auth.sign_in_failed", "account", account_ref, None)
    }
    pub fn access_denied(&self, actor_ref: &str, action: &str) -> Option<String> {
        if !matches!(action, "data_export" | "role_change" | "api_key_create") {
            return None;
        }
        self.body(
            "admin.action_denied",
            "actor",
            Some(actor_ref),
            Some(action),
        )
    }
    pub fn framework_decision(&self, action: &str) -> Option<String> {
        match action {
            "sign_in_failed" | "access_denied" | "account_locked" | "csrf_rejected" => {
                self.body("framework.decision", "framework", None, Some(action))
            }
            _ => None,
        }
    }
    pub fn credential_revoked_use(&self, credential_ref: &str) -> Option<String> {
        self.body(
            "auth.revoked_credential_presented",
            "credential",
            Some(credential_ref),
            None,
        )
    }
    fn body(
        &self,
        name: &str,
        purpose: &str,
        id: Option<&str>,
        action: Option<&str>,
    ) -> Option<String> {
        let mut e = json!({"name":name,"schema_version":1,"event_id":crate::new_evidence_id()?,"occurred_at":chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis,true)});
        if let Some(value) = id {
            let key = self.key.as_ref()?;
            if !valid(value) {
                return None;
            }
            let mut mac = Hmac::<Sha256>::new_from_slice(key).ok()?;
            mac.update(
                format!(
                    "debugbundle.security.v1\0{}\0{}\0{}\0{}",
                    self.version, purpose, self.tenant, value
                )
                .as_bytes(),
            );
            e[format!("{purpose}_ref")] = json!({"key_version":self.version,"digest":format!("{:x}",mac.finalize().into_bytes())});
        }
        if let Some(a) = action {
            e["action"] = json!(a);
        }
        serde_json::to_string(&json!({"events":[e]})).ok()
    }
}
