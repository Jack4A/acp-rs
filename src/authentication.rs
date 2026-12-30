//! Observable protocol-driven authentication. The SDK never opens a browser or stores tokens.
use crate::{Agent, Error, Result, schema::*};
use serde::Serialize;
use serde_json::json;
use tokio::sync::watch;

#[derive(Debug, Clone, Serialize)]
pub enum AuthenticationStatus {
    /// Existing credentials may work; initialize alone is not proof of authentication.
    Unverified,
    Required,
    Authenticating {
        method_id: AuthMethodId,
    },
    /// The Agent completed authenticate or a native adapter verified a signed-in account.
    /// This does not verify a particular model entitlement.
    Authenticated {
        method_id: AuthMethodId,
    },
    Failed(Error),
    Closed,
}
impl Agent {
    pub fn auth_methods(&self) -> &[AuthMethod] {
        &self.info().auth_methods
    }
    pub fn authentication(&self) -> AuthenticationStatus {
        self.0.connection.authentication.borrow().clone()
    }
    pub fn watch_authentication(&self) -> watch::Receiver<AuthenticationStatus> {
        self.0.connection.authentication.subscribe()
    }
    pub async fn authenticate(&self, method_id: impl Into<String>) -> Result<AuthenticateResponse> {
        if self.is_closed() {
            return Err(Error::Closed);
        }
        let method_id = method_id.into();
        let method = self
            .auth_methods()
            .iter()
            .find(|m| m.id().to_string() == method_id)
            .ok_or_else(|| {
                Error::Unsupported(format!(
                    "authentication method {method_id} was not advertised"
                ))
            })?;
        if !matches!(method, AuthMethod::Agent(_)) {
            return Err(Error::Unsupported("interactive terminal login is not implemented; use the Agent's native login program".into()));
        }
        let id = method.id().clone();
        let accepted = self.0.connection.authentication.send_if_modified(|state| {
            if matches!(
                state,
                AuthenticationStatus::Authenticating { .. } | AuthenticationStatus::Closed
            ) {
                return false;
            }
            *state = AuthenticationStatus::Authenticating {
                method_id: id.clone(),
            };
            true
        });
        if !accepted {
            return Err(if self.is_closed() {
                Error::Closed
            } else {
                Error::Busy
            });
        }
        let connection = self.0.connection.clone();
        // Preserve lifecycle and state if a caller drops only its awaiter.
        tokio::spawn(async move {
            let response = connection
                .request::<_, AuthenticateResponse>("authenticate", json!({"methodId":id}))
                .await;
            connection.authentication.send_if_modified(|state| {
                if matches!(state, AuthenticationStatus::Closed) || *connection.closed.borrow() {
                    return false;
                }
                *state = match &response {
                    Ok(_) => AuthenticationStatus::Authenticated { method_id: id },
                    Err(Error::Rpc { code: -32000, .. }) => AuthenticationStatus::Required,
                    Err(error) => AuthenticationStatus::Failed(error.clone()),
                };
                true
            });
            response
        })
        .await
        .map_err(|e| Error::Io(e.to_string()))?
    }
}
