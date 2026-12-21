// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Host keys of SFTP servers that wait for the user's confirmation (`TrustHostKey`,
//! `ReplaceHostKey`), and the
//! lines of Kestic's own `known_hosts` file that go when the last SFTP destination on a server is
//! removed. Only the daemon writes that file.

use crate::dbus_api::HostKeyDto;
use crate::service::error::KesticServiceErr;
use crate::service::state::DaemonCore;
use kestic_core::clock::Clock;
use kestic_core::destination::known_hosts::{
    HostKeyCheck, HostKeyReplacement, ScannedHostKey, forget, known_hosts_name, replace, trust,
};
use kestic_core::destination::sftp::ssh_host;
use kestic_core::model::{Destination, DestinationKind, ModelError, RunId};
use kestic_core::sync::LockUnpoisoned;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use time::OffsetDateTime;

/// How long a shown host key can be trusted.
const OFFER_LIFETIME: time::Duration = time::Duration::minutes(10);

/// What the user confirms: a key no file knows yet, or a new key in place of the old one in
/// Kestic's `known_hosts`.
#[derive(Clone)]
enum Offered {
    New(ScannedHostKey),
    Replacement(HostKeyReplacement),
    #[cfg(test)]
    TestNew,
    #[cfg(test)]
    TestReplacement,
}

struct Offer<T> {
    offered: T,
    expires_at: OffsetDateTime,
}

struct OfferMap<T> {
    offers: BTreeMap<String, Offer<T>>,
}

impl<T> Default for OfferMap<T> {
    fn default() -> Self {
        Self {
            offers: BTreeMap::new(),
        }
    }
}

impl<T> OfferMap<T> {
    fn insert_with(
        &mut self,
        offered: T,
        now: OffsetDateTime,
        generate_id: impl FnOnce() -> Result<RunId, ModelError>,
    ) -> Result<String, ModelError> {
        self.offers.retain(|_, offer| offer.expires_at > now);
        let id = generate_id()?.as_str().to_string();
        self.offers.insert(
            id.clone(),
            Offer {
                offered,
                expires_at: now + OFFER_LIFETIME,
            },
        );
        Ok(id)
    }

    fn lookup<R>(
        &mut self,
        host_key_id: &str,
        now: OffsetDateTime,
        accept: impl Fn(&T) -> Option<R>,
    ) -> Result<R, KesticServiceErr> {
        self.offers.retain(|_, offer| offer.expires_at > now);
        self.offers
            .get(host_key_id)
            .and_then(|offer| accept(&offer.offered))
            .ok_or_else(|| KesticServiceErr::NotFound(host_key_id.to_string()))
    }

    fn remove(&mut self, host_key_id: &str) {
        self.offers.remove(host_key_id);
    }
}

/// Shown host keys by `host_key_id`; they live only in one daemon's memory.
#[derive(Default)]
pub(in crate::service) struct HostKeyOffers {
    inner: OfferMap<Offered>,
}

/// Keeps `key` in `offers` for [`OFFER_LIFETIME`] and returns what the GUI shows of it.
pub(super) fn offer_host_key(
    offers: &Mutex<HostKeyOffers>,
    key: &ScannedHostKey,
    clock: &dyn Clock,
) -> Result<HostKeyDto, ModelError> {
    let id = offers.lock_unpoisoned().inner.insert_with(
        Offered::New(key.clone()),
        clock.now_utc(),
        RunId::generate,
    )?;
    Ok(HostKeyDto {
        host_key_id: id,
        host: key.host.clone(),
        port: key.port,
        key_type: key.key_type.clone(),
        fingerprint_sha256: key.fingerprint_sha256.clone(),
        old_key_type: None,
        old_fingerprint_sha256: None,
    })
}

/// Keeps the replacement of a changed key in `offers` for [`OFFER_LIFETIME`] and returns what the
/// GUI shows of it: the new key and the old one.
pub(super) fn offer_replacement(
    offers: &Mutex<HostKeyOffers>,
    replacement: &HostKeyReplacement,
    clock: &dyn Clock,
) -> Result<HostKeyDto, ModelError> {
    let new = &replacement.new;
    let id = offers.lock_unpoisoned().inner.insert_with(
        Offered::Replacement(replacement.clone()),
        clock.now_utc(),
        RunId::generate,
    )?;
    Ok(HostKeyDto {
        host_key_id: id,
        host: new.host.clone(),
        port: new.port,
        key_type: new.key_type.clone(),
        fingerprint_sha256: new.fingerprint_sha256.clone(),
        old_key_type: Some(replacement.old_key_type.clone()),
        old_fingerprint_sha256: Some(replacement.old_fingerprint_sha256.clone()),
    })
}

/// The offer under `host_key_id` if it has not expired and `accept` takes it; else `NotFound`.
/// Clones the clock and offer store under a brief `DaemonCore` lock so the two locks are never
/// nested.
fn take_offer<T>(
    shared: &Arc<Mutex<DaemonCore>>,
    host_key_id: &str,
    accept: impl Fn(&Offered) -> Option<T>,
) -> Result<(Arc<Mutex<HostKeyOffers>>, T), KesticServiceErr> {
    let (clock, offers) = {
        let guard = shared.lock_unpoisoned();
        (Arc::clone(&guard.clock), Arc::clone(&guard.host_key_offers))
    };
    let offered = offers
        .lock_unpoisoned()
        .inner
        .lookup(host_key_id, clock.now_utc(), accept)?;
    Ok((offers, offered))
}

/// `TrustHostKey`: writes exactly the key shown under `host_key_id` into Kestic's `known_hosts`.
/// An unknown or expired id, or one of a replacement, is `NotFound`; a key of the same type that
/// some file got meanwhile is a changed key.
pub(crate) fn trust_host_key_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    host_key_id: &str,
) -> Result<(), KesticServiceErr> {
    let (offers, key) = take_offer(shared, host_key_id, |offered| match offered {
        Offered::New(key) => Some(key.clone()),
        Offered::Replacement(_) => None,
        #[cfg(test)]
        Offered::TestNew | Offered::TestReplacement => None,
    })?;
    let paths = shared
        .lock_unpoisoned()
        .known_hosts_paths()
        .map_err(|e| KesticServiceErr::Internal(e.to_string()))?;
    match trust(&paths, &key).map_err(|e| KesticServiceErr::Internal(e.to_string()))? {
        HostKeyCheck::Changed(changed) => Err(KesticServiceErr::HostKeyChanged(
            changed.file.to_string_lossy().into_owned(),
        )),
        _ => {
            offers.lock_unpoisoned().inner.remove(host_key_id);
            Ok(())
        }
    }
}

/// `ReplaceHostKey`: puts the new key shown under `host_key_id` in place of the server's lines in
/// Kestic's `known_hosts`; `~/.ssh/known_hosts` stays as it is. An unknown or expired id, one of
/// a new key, or an old line that is gone meanwhile is `NotFound`; an entry for the server that
/// another file or Kestic's own got meanwhile is a changed key, and nothing is written.
pub(crate) fn replace_host_key_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    host_key_id: &str,
) -> Result<(), KesticServiceErr> {
    let (offers, replacement) = take_offer(shared, host_key_id, |offered| match offered {
        Offered::Replacement(r) => Some(r.clone()),
        Offered::New(_) => None,
        #[cfg(test)]
        Offered::TestNew | Offered::TestReplacement => None,
    })?;
    let paths = shared
        .lock_unpoisoned()
        .known_hosts_paths()
        .map_err(|e| KesticServiceErr::Internal(e.to_string()))?;
    let result =
        replace(&paths, &replacement).map_err(|e| KesticServiceErr::Internal(e.to_string()))?;
    offers.lock_unpoisoned().inner.remove(host_key_id);
    match result {
        HostKeyCheck::Known => Ok(()),
        HostKeyCheck::Changed(changed) => Err(KesticServiceErr::HostKeyChanged(
            changed.file.to_string_lossy().into_owned(),
        )),
        HostKeyCheck::Unknown(_) | HostKeyCheck::NoKey(_) => {
            Err(KesticServiceErr::NotFound(host_key_id.to_string()))
        }
    }
}

/// SFTP destinations being added or moved to another server right now: their server's lines in
/// Kestic's `known_hosts` were checked and must stay until the destination is saved or given up.
#[derive(Default)]
pub(in crate::service) struct SftpSetups {
    next: u64,
    running: HashMap<u64, Destination>,
}

impl SftpSetups {
    /// Registers `dest` while it is set up; `None` for a destination that is no SFTP one.
    fn begin(&mut self, dest: &Destination) -> Option<u64> {
        if !matches!(dest.kind, DestinationKind::Sftp { .. }) {
            return None;
        }
        self.next += 1;
        self.running.insert(self.next, dest.clone());
        Some(self.next)
    }

    /// Ends the setup that [`SftpSetups::begin`] returned `token` for.
    fn end(&mut self, token: Option<u64>) {
        if let Some(token) = token {
            self.running.remove(&token);
        }
    }
}

/// Keeps a destination registered in [`SftpSetups`] until dropped. Dropping it locks the daemon
/// state, so a function creates it before any other guard of that lock it holds at the same time
/// (locals are dropped in reverse order).
pub(super) struct SftpSetupGuard<'a> {
    shared: &'a Arc<Mutex<DaemonCore>>,
    token: Option<u64>,
}

impl<'a> SftpSetupGuard<'a> {
    /// Registers `dest` in `core`, the locked state of `shared`.
    pub(super) fn begin(
        shared: &'a Arc<Mutex<DaemonCore>>,
        core: &mut DaemonCore,
        dest: &Destination,
    ) -> Self {
        Self {
            shared,
            token: core.claims.sftp_setups.begin(dest),
        }
    }
}

impl Drop for SftpSetupGuard<'_> {
    fn drop(&mut self) {
        if self.token.is_some() {
            self.shared
                .lock_unpoisoned()
                .claims
                .sftp_setups
                .end(self.token);
        }
    }
}

/// The destinations that may need a line of Kestic's `known_hosts`: the saved ones and those
/// being set up.
fn host_key_users(core: &DaemonCore) -> Vec<Destination> {
    core.config
        .destinations
        .iter()
        .chain(core.claims.sftp_setups.running.values())
        .cloned()
        .collect()
}

/// Host, port and user of an SFTP destination.
fn sftp_login(dest: &Destination) -> Option<(&str, u16, &str)> {
    match &dest.kind {
        DestinationKind::Sftp {
            host, port, user, ..
        } => Some((host.as_str(), *port, user.as_str())),
        _ => None,
    }
}

/// After `removed` left the configuration: when no destination uses its SFTP server (host and
/// port) any more, removes the server's lines from Kestic's `known_hosts`. Asking ssh how it
/// resolves the servers may take a while, so it runs without the daemon state; the decision and
/// the removal then hold it, so a destination saved or set up meanwhile keeps its line.
/// `~/.ssh/known_hosts` is never written.
pub(super) fn forget_unused_host(shared: &Arc<Mutex<DaemonCore>>, removed: &Destination) {
    let DestinationKind::Sftp {
        host, port, user, ..
    } = &removed.kind
    else {
        return;
    };
    let server = ssh_host(host).to_ascii_lowercase();
    let same_server = |d: &Destination| {
        sftp_login(d)
            .is_some_and(|(h, p, _)| p == *port && ssh_host(h).to_ascii_lowercase() == server)
    };
    let (users, ssh_config) = {
        let core = shared.lock_unpoisoned();
        (host_key_users(&core), core.ssh_config.clone())
    };
    let ssh_config = ssh_config.as_deref();
    let name = known_hosts_name(host, *port, user, ssh_config);
    // The `known_hosts` name of every other server: an alias ssh resolves to the same name
    // still needs the line.
    let names: HashMap<(&str, u16, &str), String> = users
        .iter()
        .filter(|d| !same_server(d))
        .filter_map(|d| {
            sftp_login(d).map(|(h, p, u)| ((h, p, u), known_hosts_name(h, p, u, ssh_config)))
        })
        .collect();
    let core = shared.lock_unpoisoned();
    // A server saved or set up since the names were asked counts as the same one.
    let still_used = host_key_users(&core).iter().any(|d| {
        same_server(d)
            || sftp_login(d).is_some_and(|login| names.get(&login).is_none_or(|n| *n == name))
    });
    if still_used {
        return;
    }
    let result = core
        .known_hosts_paths()
        .map_err(|e| e.to_string())
        .and_then(|paths| forget(&paths, &name).map_err(|e| e.to_string()));
    if let Err(err) = result {
        eprintln!("kestic-daemon: could not remove the host key of {server}: {err}");
    }
}

#[cfg(test)]
mod tests;
