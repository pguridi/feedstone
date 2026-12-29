//! The store of the system for passwords and keys: the Keychain on macOS. Other systems have none yet.

use std::sync::Arc;

use feedstone_core::secrets::Secrets;
use tauri::Config;

/// Where this app keeps its secrets. Each channel has its own, as with the data folder.
pub fn secrets_of(config: &Config) -> Arc<dyn Secrets> {
    let service = service(config);
    #[cfg(target_os = "macos")]
    let secrets = macos::Keychain::new(service);
    #[cfg(not(target_os = "macos"))]
    let secrets = {
        let _ = service;
        none::NoStore
    };
    Arc::new(secrets)
}

/// The name that the Keychain and its questions show.
fn service(config: &Config) -> &str {
    &config.identifier
}

#[cfg(target_os = "macos")]
mod macos {
    use std::{error::Error as StdError, sync::Mutex};

    use apple_native_keyring_store::keychain::{Cred, MacKeychainDomain, decode_error};
    use feedstone_core::secrets::{Secret, SecretError, SecretId, SecretKind, Secrets};
    use keyring_core::{Error, api::CredentialApi};

    use crate::backend::lock;

    /// Held during a call. Storing looks for the entry first, so two at once would both add it, and one
    /// would fail. It also keeps two questions of macOS from opening at once.
    static TURN: Mutex<()> = Mutex::new(());

    /// The login Keychain of the user.
    pub struct Keychain {
        service: String,
    }

    impl Keychain {
        pub fn new(service: &str) -> Keychain {
            Keychain {
                service: service.to_owned(),
            }
        }

        /// Not through `keyring_core::Entry`, which writes the account into the log.
        fn entry(&self, id: &SecretId) -> Cred {
            Cred {
                domain: MacKeychainDomain::User,
                service: self.service.clone(),
                account: account(id),
            }
        }
    }

    impl Secrets for Keychain {
        fn set(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
            let _turn = lock(&TURN);
            let entry = self.entry(id);
            entry.set_secret(secret.reveal().as_bytes()).map_err(why)
        }

        fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
            let _turn = lock(&TURN);
            found(self.entry(id).get_secret())
        }

        fn delete(&self, id: &SecretId) -> Result<(), SecretError> {
            let _turn = lock(&TURN);
            deleted(self.entry(id).delete_credential())
        }
    }

    /// Published apps find their secrets by this, so it never changes. It is never empty, which would
    /// mean every account.
    fn account(id: &SecretId) -> String {
        let kind = match id.kind {
            SecretKind::SyncServer => "sync",
            SecretKind::Ai => "ai",
            SecretKind::AiSignIn => "ai-sign-in",
        };
        format!("{kind}:{}", id.place)
    }

    /// What is no text, empty or too long was written by another program, or is damaged.
    fn found(answer: Result<Vec<u8>, Error>) -> Result<Option<Secret>, SecretError> {
        match answer {
            Ok(bytes) => Ok(String::from_utf8(bytes).ok().and_then(Secret::new)),
            Err(Error::NoEntry) => Ok(None),
            Err(error) => Err(why(error)),
        }
    }

    fn deleted(answer: Result<(), Error>) -> Result<(), SecretError> {
        match answer {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(error) => Err(why(error)),
        }
    }

    /// The library does not tell a "no" of the user from a Keychain that is broken, so the number of
    /// macOS decides. Nothing else of the error goes on: it can hold the bytes of the secret.
    fn why(error: Error) -> SecretError {
        let cause = error
            .source()
            .and_then(|cause| made_from(decode_error, cause));
        match cause.map(|cause| cause.code()) {
            Some(
                -61 // errSecWrPerm
                | -128 // errSecUserCanceled
                | -25243 // errSecNoAccessForItem
                | -25244 // errSecInvalidOwnerEdit
                | -25293 // errSecAuthFailed
                // errSecDuplicateItem: while storing, the entry is there and may not be read.
                | -25299
                | -25308 // errSecInteractionNotAllowed
                | -25315, // errSecInteractionRequired
            ) => SecretError::Denied,
            _ => SecretError::Unavailable,
        }
    }

    /// The error that `_convert` takes, if `cause` is one. So its type, of the crate
    /// `security-framework`, needs no name here, and that crate is no dependency of ours.
    fn made_from<'a, E: StdError + 'static>(
        _convert: fn(E) -> Error,
        cause: &'a (dyn StdError + 'static),
    ) -> Option<&'a E> {
        cause.downcast_ref()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// An error as the Keychain gives it.
        fn macos(number: i32) -> Error {
            decode_error(number.into())
        }

        #[test]
        fn each_kind_and_place_has_its_own_account() {
            let kinds = [
                (SecretKind::SyncServer, "sync:"),
                (SecretKind::Ai, "ai:"),
                (SecretKind::AiSignIn, "ai-sign-in:"),
            ];
            for (kind, prefix) in kinds {
                for place in ["", "https://a.example/ ana"] {
                    let place = place.to_owned();
                    let expected = format!("{prefix}{place}");
                    assert_eq!(account(&SecretId { kind, place }), expected);
                }
            }
        }

        #[test]
        fn an_entry_that_cannot_be_ours_is_none() {
            let huge = vec![b'a'; Secret::MAX_BYTES + 1];
            for bytes in [vec![], vec![0xff, 0xfe], b"sk-\xc3".to_vec(), huge] {
                assert!(matches!(found(Ok(bytes)), Ok(None)));
            }
            let ours = found(Ok("contraseña".into())).ok().flatten().unwrap();
            assert_eq!(ours.reveal(), "contraseña");
        }

        #[test]
        fn a_missing_entry_is_no_error() {
            assert!(matches!(found(Err(macos(-25300))), Ok(None)));
            assert_eq!(deleted(Err(macos(-25300))), Ok(()));
            assert_eq!(deleted(Ok(())), Ok(()));
        }

        #[test]
        fn a_refusal_is_not_a_broken_keychain() {
            let refused = [-61, -128, -25243, -25244, -25293, -25299, -25308, -25315];
            for number in refused {
                assert_eq!(why(macos(number)), SecretError::Denied, "{number}");
            }
            assert_eq!(found(Err(macos(-128))).err(), Some(SecretError::Denied));
            assert_eq!(deleted(Err(macos(-128))), Err(SecretError::Denied));
            // No Keychain, a read-only or damaged one, and what nobody thought of.
            for number in [-25291, -25292, -25294, -25295, -25307, -1] {
                assert_eq!(why(macos(number)), SecretError::Unavailable, "{number}");
            }
        }

        /// Two errors of the library carry the bytes that it read.
        #[test]
        fn no_error_has_the_secret() {
            let bytes = || b"sk-made-up".to_vec();
            for error in [
                Error::BadEncoding(bytes()),
                Error::BadDataFormat(bytes(), "sk-made-up".into()),
                Error::PlatformFailure("sk-made-up".into()),
            ] {
                let error = found(Err(error)).err().unwrap();
                assert_eq!(error, SecretError::Unavailable);
                assert_eq!(error.to_string(), "no working store for secrets");
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod none {
    use feedstone_core::secrets::{Secret, SecretError, SecretId, Secrets};

    /// Says so, instead of keeping a secret where it is not safe.
    pub struct NoStore;

    impl Secrets for NoStore {
        fn set(&self, _: &SecretId, _: &Secret) -> Result<(), SecretError> {
            Err(SecretError::Unavailable)
        }

        fn get(&self, _: &SecretId) -> Result<Option<Secret>, SecretError> {
            Err(SecretError::Unavailable)
        }

        fn delete(&self, _: &SecretId) -> Result<(), SecretError> {
            Err(SecretError::Unavailable)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use feedstone_core::secrets::SecretKind;

        #[test]
        fn a_system_without_a_store_says_so() {
            let id = SecretId {
                kind: SecretKind::Ai,
                place: "https://a.example/".into(),
            };
            let secret = Secret::new("made up").unwrap();
            assert_eq!(NoStore.set(&id, &secret), Err(SecretError::Unavailable));
            assert_eq!(NoStore.get(&id).err(), Some(SecretError::Unavailable));
            assert_eq!(NoStore.delete(&id), Err(SecretError::Unavailable));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn each_channel_has_its_own_service() {
        let services: HashSet<String> = [
            include_str!("../tauri.conf.json"),
            include_str!("../channels/dev.json"),
            include_str!("../channels/stable.json"),
        ]
        .map(|file| {
            let file: serde_json::Value = serde_json::from_str(file).unwrap();
            let config = Config {
                identifier: file["identifier"].as_str().unwrap().into(),
                ..Config::default()
            };
            service(&config).to_owned()
        })
        .into();
        assert_eq!(services.len(), 3);
        assert!(
            services
                .iter()
                .all(|name| name.starts_with("dev.feedstone.app"))
        );
    }
}
