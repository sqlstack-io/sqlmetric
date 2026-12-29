//! Signing callers in by token: a bearer token that is a caller's token signs that caller in, and it reads that caller's views.

use std::sync::Arc;

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::dev::models::{Generation, SignedInCaller};
use crate::dev::types::Served;

/// Who may sign in: the callers of the generation `served` holds now, each by its token.
#[derive(Debug)]
pub(crate) struct SignIn {
    pub(crate) served: Served,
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
