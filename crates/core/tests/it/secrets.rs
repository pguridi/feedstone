//! Secrets in memory, which keep the same promises as those of a system.

use std::sync::Arc;
use std::thread;

use feedstone_core::secrets::{InMemory, Secret, SecretError, SecretId, SecretKind, Secrets};

const KEY: &str = "sk-made-up-1234";

fn id(kind: SecretKind, place: &str) -> SecretId {
    SecretId::new(kind, place).unwrap()
}

fn server() -> SecretId {
    id(SecretKind::SyncServer, "https://rss.example/api/ ana")
}

fn secret(text: &str) -> Secret {
    Secret::new(text).unwrap()
}

fn read(secrets: &dyn Secrets, id: &SecretId) -> Option<String> {
    let secret = secrets.get(id).unwrap();
    secret.map(|secret| secret.reveal().to_owned())
}

#[test]
fn a_secret_is_replaced_whole() {
    let secrets = InMemory::default();
    assert_eq!(read(&secrets, &server()), None);
    for text in ["a long first password", "short", "contraseña ñ 密码 🔑"] {
        secrets.set(&server(), &secret(text)).unwrap();
        assert_eq!(read(&secrets, &server()).as_deref(), Some(text));
    }
}

#[test]
fn deleting_nothing_is_fine() {
    let secrets = InMemory::default();
    assert_eq!(secrets.delete(&server()), Ok(()));
    secrets.set(&server(), &secret(KEY)).unwrap();
    assert_eq!(secrets.delete(&server()), Ok(()));
    assert_eq!(read(&secrets, &server()), None);
    assert_eq!(secrets.delete(&server()), Ok(()));
}

#[test]
fn another_place_has_another_secret() {
    let secrets = InMemory::default();
    let place = "https://a.example/v1";
    let ids = [
        id(SecretKind::Ai, place),
        id(SecretKind::Ai, "https://a.example/v2"),
        id(SecretKind::AiSignIn, place),
        id(SecretKind::SyncServer, place),
    ];
    for (number, id) in ids.iter().enumerate() {
        assert_eq!(read(&secrets, id), None);
        secrets.set(id, &secret(&number.to_string())).unwrap();
    }
    secrets.delete(&ids[0]).unwrap();
    let left = ids.map(|id| read(&secrets, &id));
    assert_eq!(
        left,
        [None, Some("1".into()), Some("2".into()), Some("3".into())]
    );
}

#[test]
fn an_empty_or_huge_text_is_no_secret() {
    assert!(Secret::new("").is_none());
    assert!(Secret::new("a".repeat(Secret::MAX_BYTES)).is_some());
    assert!(Secret::new("a".repeat(Secret::MAX_BYTES + 1)).is_none());
    // Bytes count, not letters.
    assert!(Secret::new("ñ".repeat(Secret::MAX_BYTES / 2 + 1)).is_none());
}

/// Bytes that end a name early, or that nobody sees, would make one place look like another.
#[test]
fn a_place_without_clear_words_is_refused() {
    let longest = "a".repeat(SecretId::MAX_PLACE);
    for place in [
        "https://a.example/ ana",
        "https://ñ.example/ José 🔑",
        &longest,
    ] {
        let id = SecretId::new(SecretKind::Ai, place).unwrap();
        assert!(id.kind() == SecretKind::Ai && id.place() == place);
    }
    let too_long = "a".repeat(SecretId::MAX_PLACE + 1);
    for place in ["", "a\0b", "a\nb", "a\u{7f}", "a\u{85}b", &too_long] {
        assert!(SecretId::new(SecretKind::Ai, place).is_none(), "{place:?}");
    }
}

#[test]
fn a_failed_read_or_delete_changes_nothing() {
    let secrets = InMemory::default();
    secrets.set(&server(), &secret(KEY)).unwrap();
    for error in [SecretError::Denied, SecretError::Unavailable] {
        secrets.fail(Some(error));
        assert_eq!(secrets.delete(&server()), Err(error));
        assert_eq!(secrets.get(&server()).err(), Some(error));
    }
    secrets.fail(None);
    assert_eq!(read(&secrets, &server()).as_deref(), Some(KEY));
}

/// The Keychain can lose the old one, so what is tested with this has to bear it.
#[test]
fn a_failed_replacement_loses_the_old_secret() {
    let secrets = InMemory::default();
    let other = id(SecretKind::Ai, "https://a.example/");
    secrets.set(&server(), &secret(KEY)).unwrap();
    secrets.set(&other, &secret("stays")).unwrap();
    secrets.fail(Some(SecretError::Denied));
    let refused = secrets.set(&server(), &secret("new"));
    assert_eq!(refused, Err(SecretError::Denied));
    secrets.fail(None);
    assert_eq!(read(&secrets, &server()), None);
    assert_eq!(read(&secrets, &other).as_deref(), Some("stays"));
}

#[test]
fn two_calls_at_once_leave_one_whole_secret() {
    let secrets: Arc<dyn Secrets> = Arc::new(InMemory::default());
    let texts = ["a".repeat(5000), "b".repeat(5000)];
    thread::scope(|scope| {
        for text in &texts {
            scope.spawn(|| secrets.set(&server(), &secret(text)).unwrap());
        }
    });
    assert!(texts.contains(&read(&*secrets, &server()).unwrap()));
}

/// Does not compile when the type can do one of these.
macro_rules! cannot {
    ($type:ty: $($trait:path),+) => {$({
        trait Either<A> {
            fn only_one() {}
        }
        struct Can;
        impl<T: ?Sized> Either<()> for T {}
        impl<T: ?Sized + $trait> Either<Can> for T {}
        <$type as Either<_>>::only_one();
    })+};
}

/// What has none of these cannot be written into a log, an error or the message of a panic: `unwrap`,
/// `assert_eq!` and `format!` need one of them.
#[test]
fn a_secret_cannot_be_shown() {
    cannot!(Secret: std::fmt::Debug, std::fmt::Display, serde::Serialize);
    cannot!(InMemory: std::fmt::Debug);
    // It names a server and who logs in there.
    cannot!(SecretId: std::fmt::Debug, std::fmt::Display);
}
