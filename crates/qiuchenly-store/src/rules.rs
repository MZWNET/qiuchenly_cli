//! Uninstall-rule subscription and composition endpoints.

use serde_json::Value;

use crate::client::Client;
use crate::{Result, StoreError};

impl Client {
    /// Fetches uninstall-rule collections subscribed by the current user.
    ///
    /// # Errors
    ///
    /// Returns an error if the HTTP request fails or the API envelope reports failure.
    pub async fn uninstall_rule_subscriptions(&self) -> Result<Vec<Value>> {
        let raw: Value = self.get("/uninstall-rules/subscriptions/me", &[]).await?;
        Ok(match raw {
            Value::Array(items) => items,
            item => vec![item],
        })
    }

    /// Composes an uninstall-rule JSON document from the given `collection_ids`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::MissingComposedRulesDocument`] if the response omits `document`, or
    /// any underlying request or API envelope error.
    pub async fn compose_uninstall_rules(&self, collection_ids: &[String]) -> Result<String> {
        let composed: Value = self
            .post(
                "/uninstall-rules/compose",
                &serde_json::json!({ "collectionIds": collection_ids }),
            )
            .await?;

        composed
            .get("document")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or(StoreError::MissingComposedRulesDocument)
    }
}
