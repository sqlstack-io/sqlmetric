//! Signing clients in by token: each client's password is a caller's token, and it reads that caller's views.

use std::fmt::Debug;
use std::sync::Arc;

use async_trait::async_trait;
use futures::{Sink, SinkExt};
use pgwire::api::auth::noop::NoopStartupHandler;
use pgwire::api::auth::{
    DefaultServerParameterProvider, LoginInfo, ServerParameterProvider, StartupHandler,
    protocol_negotiation, save_startup_parameters_to_metadata,
};
use pgwire::api::{ClientInfo, PgWireConnectionState};
use pgwire::error::{ErrorInfo, PgWireError, PgWireResult};
use pgwire::messages::response::{ReadyForQuery, TransactionStatus};
use pgwire::messages::startup::{
    Authentication, BackendKeyData, ParameterStatus, Password, PasswordMessageFamily,
};
use pgwire::messages::{PgWireBackendMessage, PgWireFrontendMessage};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::dev::_helpers::postgres::handlers::DevStartup;
use crate::dev::constants::{INVALID_AUTHORIZATION, TLS_REQUIRED};
use crate::dev::models::{Generation, SignedInCaller};
use crate::dev::types::Served;

/// Who may sign in: the callers of the generation `served` holds now, each by its token, and whether only a client over TLS may try.
#[derive(Debug)]
pub(crate) struct SignIn {
    pub(crate) served: Served,
    pub(crate) tls: bool,
}

impl SignIn {
    /// The generation clients sign in to now; the one before it when a thread panicked replacing it.
    pub(crate) fn current(&self) -> Arc<Generation> {
        let held = match self.served.read() {
            Ok(held) => held,
            Err(poisoned) => poisoned.into_inner(),
        };
        Arc::clone(&held)
    }

    /// The caller of the current generation whose token is `token`.
    pub(crate) fn caller(&self, token: &str) -> Option<SignedInCaller> {
        self.current().caller(token).cloned()
    }
}

impl Generation {
    /// The caller whose token is `token`: its SHA-256 compared with every caller's in constant time, so how long the check takes tells nothing of which bytes matched.
    pub(crate) fn caller(&self, token: &str) -> Option<&SignedInCaller> {
        let presented: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        let mut found: Option<&SignedInCaller> = None;
        for caller in &self.callers {
            if bool::from(caller.token_sha256.ct_eq(&presented)) {
                found = Some(caller);
            }
        }
        found
    }
}

/// Starts each client as `dev` does, after asking for its password and signing it in when `sign_in` is given: a client over plain TCP to a server with TLS is refused with 28000, and a password that is no caller's token with 28P01, before anything else is answered. A signed-in client reads its caller's views only, kept apart from what the client can set, where `engine_relations` finds them; it is then registered for cancelling and sent `AuthenticationOk`, the server's parameters, its cancel key and dev's own reports (`post_startup`, given a password message without the token) before `ReadyForQuery`, as pgwire's own startup sends them.
pub(crate) struct SignInStartup {
    pub(crate) dev: DevStartup,
    pub(crate) sign_in: Option<Arc<SignIn>>,
}

#[async_trait]
impl StartupHandler for SignInStartup {
    async fn on_startup<C>(
        &self,
        client: &mut C,
        message: PgWireFrontendMessage,
    ) -> PgWireResult<()>
    where
        C: ClientInfo + Sink<PgWireBackendMessage> + Unpin + Send + Sync,
        C::Error: Debug,
        PgWireError: From<<C as Sink<PgWireBackendMessage>>::Error>,
    {
        let Some(sign_in) = &self.sign_in else {
            return self.dev.on_startup(client, message).await;
        };
        match message {
            PgWireFrontendMessage::Startup(ref startup) => {
                if sign_in.tls && !client.is_secure() {
                    return Err(PgWireError::UserError(Box::new(ErrorInfo::new(
                        "FATAL".to_owned(),
                        INVALID_AUTHORIZATION.to_owned(),
                        TLS_REQUIRED.to_owned(),
                    ))));
                }
                protocol_negotiation(client, startup).await?;
                save_startup_parameters_to_metadata(client, startup);
                client.set_state(PgWireConnectionState::AuthenticationInProgress);
                client
                    .send(PgWireBackendMessage::Authentication(
                        Authentication::CleartextPassword,
                    ))
                    .await?;
            }
            PgWireFrontendMessage::PasswordMessageFamily(password) => {
                let token: String = password.into_password()?.password;
                let Some(caller) = sign_in.caller(&token) else {
                    let user: String = LoginInfo::from_client_info(client)
                        .user()
                        .unwrap_or_default()
                        .to_owned();
                    return Err(PgWireError::InvalidPassword(user));
                };
                client.session_extensions().insert(caller.catalog.clone());
                let (pid, secret_key) = self.dev.pid_secret_key_generator().generate(client);
                client.set_pid_and_secret_key(pid, secret_key.clone());
                if let Some(connections) = self.dev.connection_manager() {
                    let (handle, guard) = connections.register(pid, secret_key.clone());
                    client.session_extensions().insert(handle);
                    client.session_extensions().insert(guard);
                }
                client
                    .feed(PgWireBackendMessage::Authentication(Authentication::Ok))
                    .await?;
                let parameters =
                    DefaultServerParameterProvider::default().server_parameters(client);
                for (name, value) in parameters.unwrap_or_default() {
                    client
                        .feed(PgWireBackendMessage::ParameterStatus(ParameterStatus::new(
                            name, value,
                        )))
                        .await?;
                }
                client
                    .feed(PgWireBackendMessage::BackendKeyData(BackendKeyData::new(
                        pid, secret_key,
                    )))
                    .await?;
                let without_token: PgWireFrontendMessage =
                    PgWireFrontendMessage::PasswordMessageFamily(PasswordMessageFamily::Password(
                        Password::new(String::new()),
                    ));
                self.dev.post_startup(client, without_token).await?;
                client
                    .send(PgWireBackendMessage::ReadyForQuery(ReadyForQuery::new(
                        TransactionStatus::Idle,
                    )))
                    .await?;
                client.set_state(PgWireConnectionState::ReadyForQuery);
            }
            _ => {}
        }
        Ok(())
    }
}
