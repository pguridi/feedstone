//! The store of the system for passwords and keys: the Keychain on macOS. Other systems have none yet.

use std::{
    sync::{Arc, Mutex},
    thread,
};

use feedstone_core::secrets::{Secret, SecretError, Secrets};
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use tauri::{
    Config,
    async_runtime::{spawn, spawn_blocking},
};
use tokio::sync::oneshot;

use crate::backend::lock;

/// Ends with the call that was begun last. One for the whole program, so that nobody has to share a store.
static LAST: Mutex<Option<oneshot::Receiver<()>>> = Mutex::new(None);

/// The only way to the secrets of this app.
#[derive(Clone)]
pub struct SecretStore(Arc<dyn Secrets>);

impl SecretStore {
    /// Each channel has its own, as with the data folder.
    pub fn of(config: &Config) -> SecretStore {
        let service = service(config);
        #[cfg(target_os = "macos")]
        let secrets = macos::Keychain::new(service);
        #[cfg(not(target_os = "macos"))]
        let secrets = {
            let _ = service;
            none::NoStore
        };
        SecretStore(Arc::new(secrets))
    }

    /// For tests, with secrets in memory.
    pub fn with(secrets: Arc<dyn Secrets>) -> SecretStore {
        SecretStore(secrets)
    }

    /// Forgets everything at the end.
    #[cfg(test)]
    pub fn in_memory() -> SecretStore {
        SecretStore::with(Arc::new(feedstone_core::secrets::InMemory::default()))
    }

    /// Does `work` on a thread where it may wait, because macOS may ask the user and the question can stay
    /// open for as long as they like. Meanwhile only what needs the secrets waits, and the app goes on.
    ///
    /// **The order is that of the calls of `run`,** one after the other, also when nobody waits for the
    /// answer any more. So a `delete` also removes what an earlier call has still to store. Whoever stores
    /// something after waiting for something else, such as renewed tokens, looks inside the same `work`
    /// whether the connection still exists, and disconnecting notes that before it calls `run`.
    ///
    /// # Panics
    ///
    /// When the answer is awaited on the main thread, where a question would stop the windows.
    pub fn run<T, E, W>(&self, work: W) -> impl Future<Output = Result<T, E>> + use<T, E, W>
    where
        T: Send + 'static,
        E: From<SecretError> + Send + 'static,
        W: FnOnce(&dyn Secrets) -> Result<T, E> + Send + 'static,
    {
        let secrets = Arc::clone(&self.0);
        let (done, ended) = oneshot::channel();
        let before = lock(&LAST).replace(ended);
        let running = spawn(async move {
            if let Some(before) = before {
                // An error is an end too: that call panicked.
                let _ = before.await;
            }
            let answer = spawn_blocking(move || work(&*secrets)).await;
            let _ = done.send(());
            answer
        });
        async move {
            // By its name, so that a test can be it. Rust names no other thread so.
            let is_main = thread::current().name() == Some("main");
            assert!(!is_main, "waiting for secrets on the main thread");
            // Only a panic in `work` gives no answer.
            running
                .await
                .flatten()
                .unwrap_or_else(|_| Err(SecretError::Unavailable.into()))
        }
    }
}

/// The name that the Keychain and its questions show.
fn service(config: &Config) -> &str {
    &config.identifier
}

#[cfg(target_os = "macos")]
mod macos {
    use feedstone_core::secrets::{Secret, SecretError, SecretId, SecretKind, Secrets};
    use security_framework::{
        base::Error,
        item::{ItemClass, ItemSearchOptions},
        os::macos::keychain::{SecKeychain, SecPreferencesDomain},
    };

    // `errSecItemNotFound` and `errSecInvalidItemRef`.
    const NOT_FOUND: i32 = -25300;
    /// Somebody changed it past the Keychain.
    const INVALID_ITEM: i32 = -25304;

    /// The three questions to macOS, so that a test can answer them. An error is the number of macOS.
    pub trait Items: Send + Sync {
        fn find(&self, service: &str, account: &str) -> Result<Vec<u8>, i32>;
        fn add(&self, service: &str, account: &str, secret: &[u8]) -> Result<(), i32>;
        fn delete(&self, service: &str, account: &str) -> Result<(), i32>;
    }

    /// The default Keychain of the user, which mostly is "login".
    pub struct OfUser;

    impl OfUser {
        fn open() -> Result<SecKeychain, i32> {
            SecKeychain::default_for_domain(SecPreferencesDomain::User).map_err(Error::code)
        }
    }

    impl Items for OfUser {
        fn find(&self, service: &str, account: &str) -> Result<Vec<u8>, i32> {
            let found = OfUser::open()?.find_generic_password(service, account);
            let (secret, _) = found.map_err(Error::code)?;
            Ok(secret.to_owned())
        }

        fn add(&self, service: &str, account: &str, secret: &[u8]) -> Result<(), i32> {
            let added = OfUser::open()?.add_generic_password(service, account, secret);
            added.map_err(Error::code)
        }

        fn delete(&self, service: &str, account: &str) -> Result<(), i32> {
            let deleted = ItemSearchOptions::new()
                .keychains(&[OfUser::open()?])
                .class(ItemClass::generic_password())
                .service(service)
                .account(account)
                .delete();
            deleted.map_err(Error::code)
        }
    }

    pub struct Keychain<I = OfUser> {
        service: String,
        items: I,
    }

    impl Keychain {
        pub fn new(service: &str) -> Keychain {
            Keychain {
                service: service.to_owned(),
                items: OfUser,
            }
        }
    }

    impl<I: Items> Secrets for Keychain<I> {
        fn set(&self, id: &SecretId, secret: &Secret) -> Result<(), SecretError> {
            // Reading or changing the old entry would ask after an update, and it would go on trusting
            // the old app instead of this one.
            self.delete(id)?;
            let secret = secret.reveal().as_bytes();
            self.items
                .add(&self.service, &account(id), secret)
                .map_err(why)
        }

        fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
            match self.items.find(&self.service, &account(id)) {
                // What is no text, empty or too long was written by another program, or is damaged.
                Ok(bytes) => Ok(String::from_utf8(bytes).ok().and_then(Secret::new)),
                Err(NOT_FOUND | INVALID_ITEM) => Ok(None),
                Err(number) => Err(why(number)),
            }
        }

        fn delete(&self, id: &SecretId) -> Result<(), SecretError> {
            match self.items.delete(&self.service, &account(id)) {
                Ok(()) | Err(NOT_FOUND) => Ok(()),
                Err(number) => Err(why(number)),
            }
        }
    }

    /// Published apps find their secrets by this, so it never changes.
    fn account(id: &SecretId) -> String {
        let kind = match id.kind() {
            SecretKind::SyncServer => "sync",
            SecretKind::Ai => "ai",
            SecretKind::AiSignIn => "ai-sign-in",
        };
        format!("{kind}:{}", id.place())
    }

    /// The names are those of `SecBase.h`.
    fn why(number: i32) -> SecretError {
        match number {
            -61 // errSecWrPerm
            | -128 // errSecUserCanceled
            | -25243 // errSecNoAccessForItem
            | -25244 // errSecInvalidOwnerEdit, also when the user renamed the app
            | -25293 // errSecAuthFailed
            | -25299 // errSecDuplicateItem: another program was faster
            | -25308 // errSecInteractionNotAllowed
            | -25315 // errSecInteractionRequired
            | -25320 // errSecInDarkWake
            => SecretError::Denied,
            _ => SecretError::Unavailable,
        }
    }

    #[cfg(test)]
    mod tests {
        use std::{collections::HashMap, sync::Mutex};

        use super::*;

        const SERVICE: &str = "dev.feedstone.test";

        /// Keeps entries as the Keychain does: adding does not replace.
        #[derive(Default)]
        struct Made {
            entries: Mutex<HashMap<(String, String), Vec<u8>>>,
            /// The number that a call gives instead of doing its work.
            find: Option<i32>,
            add: Option<i32>,
            delete: Option<i32>,
        }

        fn key(service: &str, account: &str) -> (String, String) {
            (service.to_owned(), account.to_owned())
        }

        impl Items for Made {
            fn find(&self, service: &str, account: &str) -> Result<Vec<u8>, i32> {
                self.find.map_or(Ok(()), Err)?;
                let entries = self.entries.lock().unwrap();
                entries
                    .get(&key(service, account))
                    .cloned()
                    .ok_or(NOT_FOUND)
            }

            fn add(&self, service: &str, account: &str, secret: &[u8]) -> Result<(), i32> {
                self.add.map_or(Ok(()), Err)?;
                let mut entries = self.entries.lock().unwrap();
                if entries.contains_key(&key(service, account)) {
                    return Err(-25299);
                }
                entries.insert(key(service, account), secret.to_owned());
                Ok(())
            }

            fn delete(&self, service: &str, account: &str) -> Result<(), i32> {
                self.delete.map_or(Ok(()), Err)?;
                let mut entries = self.entries.lock().unwrap();
                entries
                    .remove(&key(service, account))
                    .map(drop)
                    .ok_or(NOT_FOUND)
            }
        }

        fn keychain(items: Made) -> Keychain<Made> {
            Keychain {
                service: SERVICE.into(),
                items,
            }
        }

        fn id() -> SecretId {
            SecretId::new(SecretKind::Ai, "https://a.example/ key").unwrap()
        }

        /// A Keychain with this in the entry of `id`.
        fn holding(bytes: &[u8]) -> Made {
            let made = Made::default();
            let place = key(SERVICE, "ai:https://a.example/ key");
            made.entries.lock().unwrap().insert(place, bytes.to_owned());
            made
        }

        fn secret(text: &str) -> Secret {
            Secret::new(text).unwrap()
        }

        fn read(keychain: &Keychain<Made>) -> Option<String> {
            let secret = keychain.get(&id()).unwrap();
            secret.map(|secret| secret.reveal().to_owned())
        }

        #[test]
        fn each_kind_has_its_own_account_under_our_service() {
            let keychain = keychain(Made::default());
            for kind in [SecretKind::SyncServer, SecretKind::Ai, SecretKind::AiSignIn] {
                let id = SecretId::new(kind, "https://a.example/").unwrap();
                keychain.set(&id, &secret("made up")).unwrap();
            }
            let entries = keychain.items.entries.lock().unwrap();
            let mut names: Vec<_> = entries.keys().cloned().collect();
            names.sort();
            let expected = ["ai-sign-in:", "ai:", "sync:"]
                .map(|kind| key(SERVICE, &format!("{kind}https://a.example/")));
            assert_eq!(names, expected);
        }

        #[test]
        fn replacing_makes_a_new_entry_without_reading() {
            let keychain = keychain(Made {
                find: Some(-128),
                ..holding(b"old")
            });
            assert_eq!(keychain.set(&id(), &secret("new")), Ok(()));
            let entries = keychain.items.entries.lock().unwrap();
            assert_eq!(entries.values().collect::<Vec<_>>(), [b"new"]);
        }

        #[test]
        fn an_old_entry_that_may_not_go_stays() {
            let mut keychain = keychain(Made {
                delete: Some(-25244),
                ..holding(b"old")
            });
            assert_eq!(
                keychain.set(&id(), &secret("new")),
                Err(SecretError::Denied)
            );
            assert_eq!(keychain.delete(&id()), Err(SecretError::Denied));
            assert_eq!(read(&keychain).as_deref(), Some("old"));
            keychain.items.delete = None;
            keychain.items.add = Some(-25291);
            let failed = keychain.set(&id(), &secret("new"));
            assert_eq!(failed, Err(SecretError::Unavailable));
            assert_eq!(read(&keychain), None);
        }

        #[test]
        fn deleting_deletes_also_when_there_is_none() {
            let keychain = keychain(holding(b"old"));
            for _ in 0..2 {
                assert_eq!(keychain.delete(&id()), Ok(()));
                assert!(keychain.items.entries.lock().unwrap().is_empty());
            }
        }

        #[test]
        fn an_entry_that_cannot_be_ours_is_none_and_can_be_replaced() {
            let huge = vec![b'a'; Secret::MAX_BYTES + 1];
            for bytes in [&b""[..], b"\xff\xfe", b"sk-\xc3", &huge] {
                let keychain = keychain(holding(bytes));
                assert_eq!(read(&keychain), None);
                keychain.set(&id(), &secret("contraseña")).unwrap();
                assert_eq!(read(&keychain).as_deref(), Some("contraseña"));
            }
            for number in [NOT_FOUND, INVALID_ITEM] {
                let find = Some(number);
                assert_eq!(
                    read(&keychain(Made {
                        find,
                        ..holding(b"old")
                    })),
                    None
                );
            }
        }

        #[test]
        fn a_refusal_is_not_a_broken_keychain() {
            let refused = [
                -61, -128, -25243, -25244, -25293, -25299, -25308, -25315, -25320,
            ];
            for number in refused {
                assert_eq!(why(number), SecretError::Denied, "{number}");
            }
            // No Keychain, a read-only or damaged one, and what nobody thought of.
            for number in [-25291, -25292, -25294, -25295, -25307, -1] {
                assert_eq!(why(number), SecretError::Unavailable, "{number}");
            }
            let find = Some(-128);
            let keychain = keychain(Made {
                find,
                ..holding(b"old")
            });
            assert_eq!(keychain.get(&id()).err(), Some(SecretError::Denied));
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
            let id = SecretId::new(SecretKind::Ai, "https://a.example/").unwrap();
            let secret = Secret::new("made up").unwrap();
            assert_eq!(NoStore.set(&id, &secret), Err(SecretError::Unavailable));
            assert_eq!(NoStore.get(&id).err(), Some(SecretError::Unavailable));
            assert_eq!(NoStore.delete(&id), Err(SecretError::Unavailable));
        }
    }
}

/// A password or a key from the UI. It has no `Debug`, and the error for something else does not repeat it.
pub struct Entered(pub(crate) Option<Secret>);

impl<'de> Deserialize<'de> for Entered {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match Value::deserialize(deserializer) {
            Ok(Value::String(text)) => Ok(Entered(Secret::new(text))),
            _ => Err(serde::de::Error::custom("not a password")),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, sync::mpsc, time::Duration};

    use feedstone_core::secrets::{Secret, SecretId, SecretKind};
    use tauri::async_runtime::block_on;

    use super::*;

    fn store() -> SecretStore {
        SecretStore::in_memory()
    }

    fn id() -> SecretId {
        SecretId::new(SecretKind::SyncServer, "https://rss.example/ ana").unwrap()
    }

    fn set(secrets: &dyn Secrets) -> Result<(), SecretError> {
        secrets.set(&id(), &Secret::new("made up").unwrap())
    }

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

    /// The user disconnects while macOS still asks whether the password may be stored, and whoever wanted
    /// to store it has given up.
    #[test]
    fn a_late_set_brings_nothing_back_after_a_delete() {
        let store = store();
        let question = Duration::from_millis(100);
        let (stored, is_stored) = mpsc::channel();
        drop(store.run(move |secrets| {
            thread::sleep(question);
            let _ = stored.send(set(secrets));
            Ok::<_, SecretError>(())
        }));
        let deleted = store.run(|secrets| secrets.delete(&id()));
        assert_eq!(block_on(deleted), Ok(()));
        // A `set` that did not hold up the `delete` comes only now.
        assert_eq!(is_stored.recv(), Ok(Ok(())));
        let left = block_on(store.run(|secrets| secrets.get(&id())));
        assert!(matches!(left, Ok(None)));
    }

    #[test]
    fn a_panic_is_an_error_and_lets_the_next_one_through() {
        let store = store();
        let broken = store.run(|_| -> Result<(), _> { panic!("made up") });
        let next = store.run(set);
        assert_eq!(block_on(broken), Err(SecretError::Unavailable));
        assert_eq!(block_on(next), Ok(()));
    }

    #[test]
    fn the_main_thread_may_not_wait() {
        let waits = |name: &str| {
            let thread = thread::Builder::new().name(name.into());
            let waiting = thread.spawn(|| block_on(store().run(set)));
            waiting.unwrap().join()
        };
        assert!(waits("main").is_err());
        assert_eq!(waits("other").unwrap(), Ok(()));
    }

    /// Tauri shows the error of an argument to the page.
    #[test]
    fn what_is_no_password_is_not_repeated() {
        for wrong in [r#"["hunter2"]"#, r#"{"hunter2":1}"#, "4242", "null", "true"] {
            let error = serde_json::from_str::<Entered>(wrong).err().unwrap();
            let error = error.to_string();
            assert!(
                !error.contains("hunter2") && !error.contains("4242"),
                "{error}"
            );
        }
        let empty: Entered = serde_json::from_str("\"\"").ok().unwrap();
        assert!(empty.0.is_none());
        let good: Entered = serde_json::from_str("\"hunter2\"").ok().unwrap();
        assert_eq!(good.0.unwrap().reveal(), "hunter2");
    }
}
