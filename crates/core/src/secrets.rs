//! Passwords and keys, which only the store of the system for them keeps: never our database.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// A password, a key, or the tokens of a sign-in. Nothing can show it by accident: it has no `Debug`,
/// `Display` or `Serialize`.
///
/// Its memory is not wiped when it goes. The page where it was typed, the HTTP client and the system
/// hold copies that we cannot reach, so wiping this one would only look safe.
pub struct Secret(String);

impl Secret {
    /// The tokens of a sign-in need some thousands.
    pub const MAX_BYTES: usize = 64 * 1024;

    /// `None` when it is empty or longer than [`Secret::MAX_BYTES`].
    pub fn new(text: impl Into<String>) -> Option<Secret> {
        let text = text.into();
        (1..=Secret::MAX_BYTES)
            .contains(&text.len())
            .then_some(Secret(text))
    }

    /// Only for the request that needs it, and for the store.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecretKind {
    /// The password for a sync server.
    SyncServer,
    /// The key or the tokens for an AI.
    Ai,
    /// What stays of a sign-in after disconnecting.
    AiSignIn,
}

/// Which secret. It has no `Debug`, because it can name a server at home and who logs in there.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct SecretId {
    kind: SecretKind,
    place: String,
}

impl SecretId {
    /// The most bytes of a place.
    pub const MAX_PLACE: usize = 2000;

    /// `place` is all that locks the secret, such as the whole address and the name: with another place
    /// there is no secret. Two places must never give the same text, so put between the parts what the
    /// first cannot contain, such as a space after an address. The system shows it, so it holds nothing
    /// secret.
    ///
    /// `None` when it is empty, longer than [`SecretId::MAX_PLACE`] or has a control character: the
    /// Keychain ends a name at a NUL in some calls and not in others.
    pub fn new(kind: SecretKind, place: impl Into<String>) -> Option<SecretId> {
        let place = place.into();
        let is_clear = !place.chars().any(char::is_control);
        (is_clear && (1..=SecretId::MAX_PLACE).contains(&place.len()))
            .then_some(SecretId { kind, place })
    }

    pub fn kind(&self) -> SecretKind {
        self.kind
    }

    pub fn place(&self) -> &str {
        &self.place
    }
}

/// Why the store of the system did not do it. It says nothing of what the system said.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SecretError {
    /// The user or the system said no, or the store is locked. The secret may be there. Do not ask again
    /// by yourself, because each time can open a question of the system.
    #[error("no access to the stored secrets")]
    Denied,
    /// There is no store for secrets here, or it does not work.
    #[error("no working store for secrets")]
    Unavailable,
}

/// The store of the system for secrets. Every call can wait for minutes, because the system may ask the
/// user. So the app reaches it only through `SecretStore` in `desktop`, and what uses it here is no async
/// function.
pub trait Secrets: Send + Sync {
    /// Takes the place of the one before, if there is one. After an error that one can be gone, so the
    /// user has to enter it again: the Keychain asks nothing only when the old one is deleted first.
    fn set(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError>;
    /// `None` when there is none, and also when what is there cannot be ours: then the user enters it
    /// again, and `set` replaces it.
    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError>;
    /// Also `Ok` when there is none.
    fn delete(&self, id: &SecretId) -> Result<(), SecretError>;
}

/// For tests: forgets everything at the end, and fails when told to.
#[derive(Default)]
pub struct InMemory(Mutex<State>);

#[derive(Default)]
struct State {
    secrets: HashMap<SecretId, String>,
    error: Option<SecretError>,
}

impl InMemory {
    /// From now on every call gives this error, until `None`. As in the worst case of the Keychain, a
    /// `set` that fails still loses the old secret.
    pub fn fail(&self, error: Option<SecretError>) {
        self.lock().error = error;
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn working(&self) -> Result<MutexGuard<'_, State>, SecretError> {
        let state = self.lock();
        state.error.map_or(Ok(state), Err)
    }
}

impl Secrets for InMemory {
    fn set(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
        let mut state = self.lock();
        state.secrets.remove(id);
        state.error.map_or(Ok(()), Err)?;
        let text = secret.reveal().to_owned();
        state.secrets.insert(id.clone(), text);
        Ok(())
    }

    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        let state = self.working()?;
        Ok(state.secrets.get(id).and_then(Secret::new))
    }

    fn delete(&self, id: &SecretId) -> Result<(), SecretError> {
        self.working()?.secrets.remove(id);
        Ok(())
    }
}
