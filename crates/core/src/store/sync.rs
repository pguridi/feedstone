//! Queries for the sync server and for where its password is.

use jiff::Timestamp;
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use url::Url;
use uuid::Uuid;

use super::server_items::forget_all;
use super::{Id, Link, Store, StoreError, Time, readable};
use crate::fetch::is_upgrade;
use crate::sync::protocol::{Kind, Print};

/// The connected server. It has no `Debug`, because it names a server at home and who logs in there.
#[derive(Clone)]
pub struct Server {
    /// A new one each time the user connects, also to the same server.
    pub id: Uuid,
    pub kind: Kind,
    pub address: Url,
    pub name: String,
    /// Whether the user confirmed it as one at home.
    pub is_home: bool,
    /// Why nothing is asked until the user acts.
    pub stopped: Option<Stop>,
    /// What the last login showed, when it is not `kind`. Nothing is asked until the user chooses, because
    /// the known IDs are those of the old program.
    pub new_kind: Option<Kind>,
    /// Whether the user has yet to choose what the first sync does, or has to choose anew. Until then no feed
    /// and no mark goes in either direction: see `Store::choose_first_sync`.
    pub needs_choice: bool,
}

impl Server {
    /// Why nothing is asked until the user acts. `None` when a sync may run.
    pub fn waits(&self) -> Option<Waits> {
        let stopped = self.stopped.map(Waits::Stopped);
        stopped.or(self.new_kind.map(Waits::OtherKind))
    }
}

/// What the user has to do something about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waits {
    /// The login has to be entered again.
    Stopped(Stop),
    /// Another program answers there now, so the known IDs mean nothing to it.
    OtherKind(Kind),
}

/// Why a server is not asked until the user acts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// Its password is not stored.
    NoPassword,
    /// The user or the system does not let us read the password.
    NoAccess,
    /// The server does not take the login.
    Refused,
}

/// A server to which a login worked.
pub struct NewServer<'a> {
    pub id: Uuid,
    pub kind: Kind,
    pub address: &'a Url,
    pub name: &'a str,
    pub is_home: bool,
}

impl Store {
    /// `None` when none is connected.
    pub fn server(&self) -> Result<Option<Server>, StoreError> {
        Ok(server(&self.conn())?)
    }

    /// Notes that a password is about to be stored for this address and name. A connected server with the
    /// same ones has none from now on, because the old one can be gone when storing fails.
    pub fn expect_password(&self, address: &Url, name: &str) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO server_password (address, name) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
            params![address.as_str(), name],
        )?;
        tx.execute(
            "UPDATE server SET stopped = ?3 WHERE address = ?1 AND name = ?2",
            params![address.as_str(), name, Stop::NoPassword],
        )?;
        Ok(tx.commit()?)
    }

    /// Notes that a password that works was stored there. A server with this address and name can be asked
    /// again, but not by what still has the old password: `id` is its new one.
    pub fn accept_password(&self, id: Uuid, address: &Url, name: &str) -> Result<(), StoreError> {
        let sql = "UPDATE server SET stopped = NULL, id = ?1 WHERE address = ?2 AND name = ?3";
        self.conn()
            .execute(sql, params![Id(id), address.as_str(), name])?;
        Ok(())
    }

    /// Connects a server whose password is stored. What is known of the server before stays only if it is
    /// the same one: with the same name and address, or the same address with `https`.
    pub fn connect_server(&self, new: &NewServer) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let old = server(&tx)?.filter(|old| {
            old.name == new.name
                && (old.address == *new.address || is_upgrade(&old.address, new.address))
        });
        if let Some(old) = old {
            // Its IDs are those of the old program until the user chooses.
            let new_kind = (old.kind != new.kind).then_some(new.kind);
            tx.execute(
                "UPDATE server SET id = ?1, address = ?2, is_home = ?3, connected_at = ?4, new_kind = ?5,
                     stopped = NULL, failures = 0, paused_until = NULL, last_error = NULL, moved_to = NULL",
                params![
                    Id(new.id),
                    new.address.as_str(),
                    new.is_home,
                    Time(Timestamp::now()),
                    new_kind
                ],
            )?;
        } else {
            forget(&tx)?;
            tx.execute(
                "INSERT INTO server (only_row, id, kind, address, name, is_home, connected_at, print_form)
                 VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    Id(new.id),
                    new.kind,
                    new.address.as_str(),
                    new.name,
                    new.is_home,
                    Time(Timestamp::now()),
                    Print::FORM
                ],
            )?;
        }
        Ok(tx.commit()?)
    }

    /// Forgets the server and all that is known of it. Its password is one of `left_passwords` then.
    pub fn disconnect_server(&self) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        forget(&tx)?;
        Ok(tx.commit()?)
    }

    /// Notes why the server with this ID is asked nothing more. Nothing happens when the user has connected
    /// or disconnected since.
    pub fn stop_server(&self, id: Uuid, why: Stop) -> Result<(), StoreError> {
        let sql = "UPDATE server SET stopped = ?2 WHERE id = ?1";
        self.conn().execute(sql, params![Id(id), why])?;
        Ok(())
    }

    /// Notes that a login showed another program, as `stop_server` does. What is known stays until the user
    /// chooses.
    pub fn note_other_kind(&self, id: Uuid, kind: Kind) -> Result<(), StoreError> {
        let sql = "UPDATE server SET new_kind = ?2 WHERE id = ?1";
        self.conn().execute(sql, params![Id(id), kind])?;
        Ok(())
    }

    /// The addresses and names of passwords that may still be stored and belong to no server.
    pub fn left_passwords(&self) -> Result<Vec<(String, String)>, StoreError> {
        let conn = self.conn();
        let server = server(&conn)?;
        let is_used = |(address, name): &(String, String)| {
            let server = server.as_ref();
            server.is_some_and(|server| server.address.as_str() == address && server.name == *name)
        };
        let mut statement = conn.prepare("SELECT address, name FROM server_password")?;
        let places = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut places: Vec<_> = places.collect::<Result<_, _>>()?;
        places.retain(|place| !is_used(place));
        Ok(places)
    }

    /// To be called once a password is deleted.
    pub fn forget_password(&self, address: &str, name: &str) -> Result<(), StoreError> {
        let sql = "DELETE FROM server_password WHERE address = ?1 AND name = ?2";
        self.conn().execute(sql, [address, name])?;
        Ok(())
    }
}

/// A damaged one counts as none: then the user connects again.
pub(super) fn server(conn: &Connection) -> rusqlite::Result<Option<Server>> {
    let sql = "SELECT id, kind, address, name, is_home, stopped, new_kind,
             choice IS NULL OR new_kind IS NOT NULL OR was_restored AS needs_choice
         FROM server";
    let found = conn.query_row(sql, [], read).optional();
    Ok(readable(found)?.flatten())
}

fn read(row: &Row) -> rusqlite::Result<Server> {
    Ok(Server {
        id: row.get::<_, Id>("id")?.0,
        kind: row.get("kind")?,
        address: row.get::<_, Link>("address")?.0,
        name: row.get("name")?,
        is_home: row.get("is_home")?,
        stopped: row.get("stopped")?,
        new_kind: row.get("new_kind")?,
        needs_choice: row.get("needs_choice")?,
    })
}

fn forget(conn: &Connection) -> rusqlite::Result<()> {
    forget_all(conn)?;
    conn.execute("DELETE FROM server_feed", [])?;
    conn.execute("DELETE FROM server", [])?;
    Ok(())
}

impl ToSql for Kind {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        let name = match self {
            Kind::FreshRss => "freshrss",
            Kind::Miniflux => "miniflux",
        };
        name.to_sql(to)
    }
}

impl FromSql for Kind {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        Ok(match value.as_str()? {
            "freshrss" => Kind::FreshRss,
            "miniflux" => Kind::Miniflux,
            _ => return Err(FromSqlError::InvalidType),
        })
    }
}

impl ToSql for Stop {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        let name = match self {
            Stop::NoPassword => "no_password",
            Stop::NoAccess => "no_access",
            Stop::Refused => "refused",
        };
        name.to_sql(to)
    }
}

/// One that we do not know has stopped it all the same.
impl FromSql for Stop {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        Ok(match value.as_str()? {
            "no_access" => Stop::NoAccess,
            "refused" => Stop::Refused,
            _ => Stop::NoPassword,
        })
    }
}
