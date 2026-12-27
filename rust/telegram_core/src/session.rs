//! The session `grammers` works on: held in memory, saved when a key or the home
//! datacenter changes.
//!
//! It never prints: authorization keys are the account.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::net::{Ipv4Addr, SocketAddrV4, SocketAddrV6};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use grammers_session::types::{
    ChannelState, DcOption, PeerId, PeerInfo, UpdateState, UpdatesState,
};
use grammers_session::{BoxFuture, Session, SessionData};
use serde::{Deserialize, Serialize};

use crate::files::{read_private, write_private, FileError, SessionLock};
use crate::{Env, Kind};

/// Format of the stored session.
const VERSION: u32 = 1;

/// The test servers are not in the library's table of addresses.
const TEST_DCS: [(i32, Ipv4Addr); 3] = [
    (1, Ipv4Addr::new(149, 154, 175, 10)),
    (2, Ipv4Addr::new(149, 154, 167, 40)),
    (3, Ipv4Addr::new(149, 154, 175, 117)),
];

#[derive(Debug, PartialEq, Eq)]
pub enum SessionError {
    Files(FileError),
    /// Damaged, or a field is missing. The parser's message is dropped: it can
    /// quote the file.
    Corrupt,
    Version(u32),
    WrongEnv(Env),
    WrongKind(Kind),
    Poisoned,
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Files(error) => error.fmt(f),
            Self::Corrupt => f.write_str("the session file is damaged or incomplete"),
            Self::Version(found) => write!(f, "unknown session format {found}"),
            Self::WrongEnv(found) => write!(f, "this session belongs to the {found:?} servers"),
            Self::WrongKind(found) => write!(f, "this session is a {found:?} session"),
            Self::Poisoned => f.write_str("the session is unusable after a crash"),
        }
    }
}

impl std::error::Error for SessionError {}

impl From<FileError> for SessionError {
    fn from(error: FileError) -> Self {
        Self::Files(error)
    }
}

#[derive(Deserialize)]
struct Header {
    version: u32,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    version: u32,
    env: Env,
    kind: Kind,
    home_dc: i32,
    dcs: Vec<DcOption>,
}

/// Receives the whole stored form each time it has to change.
pub type Save = Box<dyn Fn(&[u8]) -> Result<(), FileError> + Send + Sync>;

/// What a restart must find again.
type Identity = (i32, Vec<(i32, [u8; 256])>);

struct Data {
    home_dc: i32,
    dcs: BTreeMap<i32, DcOption>,
    peers: HashMap<PeerId, PeerInfo>,
    updates: UpdatesState,
    saved: Identity,
}

impl Data {
    fn identity(&self) -> Identity {
        let keys = self
            .dcs
            .values()
            .filter_map(|dc| Some((dc.id, dc.auth_key?)));
        (self.home_dc, keys.collect())
    }
}

pub struct TgSession {
    env: Env,
    kind: Kind,
    data: Mutex<Data>,
    save: Save,
    lock: Option<Arc<SessionLock>>,
    /// Where it is stored, and whether nothing was there when it was opened.
    path: Option<PathBuf>,
    new: bool,
    /// Addresses used instead of the real ones, by datacenter.
    routes: BTreeMap<i32, SocketAddrV4>,
}

impl fmt::Debug for TgSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TgSession")
            .field("env", &self.env)
            .finish_non_exhaustive()
    }
}

fn option(id: i32, ip: Ipv4Addr) -> DcOption {
    DcOption {
        id,
        ipv4: SocketAddrV4::new(ip, 443),
        ipv6: SocketAddrV6::new(ip.to_ipv6_mapped(), 443, 0, 0),
        auth_key: None,
    }
}

fn defaults(env: Env) -> BTreeMap<i32, DcOption> {
    match env {
        Env::Prod => SessionData::default().dc_options.into_iter().collect(),
        Env::Test => TEST_DCS
            .iter()
            .map(|&(id, ip)| (id, option(id, ip)))
            .collect(),
    }
}

impl TgSession {
    /// An account session from the stored form (`None`: not signed in yet).
    pub fn new(env: Env, stored: Option<&[u8]>, save: Save) -> Result<Self, SessionError> {
        Self::new_as(Kind::Account, env, stored, save)
    }

    /// The kind a stored form was written for.
    pub fn stored_kind(stored: &[u8]) -> Result<Kind, SessionError> {
        #[derive(Deserialize)]
        struct Signed {
            kind: Kind,
        }
        serde_json::from_slice::<Signed>(stored)
            .map(|signed| signed.kind)
            .map_err(|_| SessionError::Corrupt)
    }

    pub fn new_as(
        kind: Kind,
        env: Env,
        stored: Option<&[u8]>,
        save: Save,
    ) -> Result<Self, SessionError> {
        let mut data = Data {
            home_dc: 2,
            dcs: defaults(env),
            peers: HashMap::new(),
            updates: UpdatesState::default(),
            saved: (2, Vec::new()),
        };
        if let Some(bytes) = stored {
            let header: Header =
                serde_json::from_slice(bytes).map_err(|_| SessionError::Corrupt)?;
            if header.version != VERSION {
                return Err(SessionError::Version(header.version));
            }
            let stored: Stored =
                serde_json::from_slice(bytes).map_err(|_| SessionError::Corrupt)?;
            if stored.env != env {
                return Err(SessionError::WrongEnv(stored.env));
            }
            if stored.kind != kind {
                return Err(SessionError::WrongKind(stored.kind));
            }
            data.home_dc = stored.home_dc;
            data.dcs
                .extend(stored.dcs.into_iter().map(|dc| (dc.id, dc)));
            data.saved = data.identity();
        }
        Ok(Self {
            env,
            kind,
            data: Mutex::new(data),
            save,
            lock: None,
            path: None,
            new: stored.is_none(),
            routes: BTreeMap::new(),
        })
    }

    /// The account session file at `path`, locked until this session and its
    /// connections are gone.
    pub fn open(path: &Path, env: Env) -> Result<Self, SessionError> {
        Self::open_as(Kind::Account, path, env)
    }

    pub fn open_as(kind: Kind, path: &Path, env: Env) -> Result<Self, SessionError> {
        let lock = SessionLock::acquire(path)?;
        let stored = read_private(path)?;
        let target = path.to_owned();
        let save: Save = Box::new(move |bytes| write_private(&target, bytes));
        let mut session = Self::new_as(kind, env, stored.as_deref(), save)?;
        session.lock = Some(Arc::new(lock));
        session.path = Some(path.to_owned());
        Ok(session)
    }

    pub fn is_new(&self) -> bool {
        self.new
    }

    /// Removes the stored file while this session still holds its lock.
    pub fn delete(self) -> Result<(), SessionError> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(FileError::from(error).into())
            }
            _ => Ok(()),
        }
    }

    /// Sends each datacenter's connections to another address, for a probe's
    /// relay. From then on nothing is saved, so no such address is ever stored.
    pub fn route(&mut self, routes: BTreeMap<i32, SocketAddrV4>) {
        self.routes = routes;
        self.save = Box::new(|_| Ok(()));
    }

    /// Addresses (and keys) of datacenters given from outside, for tests. A key
    /// already known stays; nothing is saved by this.
    pub fn preset(&self, dcs: &[DcOption]) -> Result<(), SessionError> {
        let mut data = self.data()?;
        for dc in dcs {
            let mut dc = dc.clone();
            dc.auth_key = dc
                .auth_key
                .or_else(|| data.dcs.get(&dc.id).and_then(|old| old.auth_key));
            data.dcs.insert(dc.id, dc);
        }
        data.saved = data.identity();
        Ok(())
    }

    pub fn env(&self) -> Env {
        self.env
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub(crate) fn lock(&self) -> Option<Arc<SessionLock>> {
        self.lock.clone()
    }

    fn data(&self) -> Result<MutexGuard<'_, Data>, SessionError> {
        self.data.lock().map_err(|_| SessionError::Poisoned)
    }

    fn encode(&self, data: &Data) -> Result<Vec<u8>, SessionError> {
        let stored = Stored {
            version: VERSION,
            env: self.env,
            kind: self.kind,
            home_dc: data.home_dc,
            dcs: data.dcs.values().cloned().collect(),
        };
        serde_json::to_vec(&stored).map_err(|_| SessionError::Corrupt)
    }

    /// The stored form as it is now.
    pub fn stored(&self) -> Result<Vec<u8>, SessionError> {
        self.encode(&*self.data()?)
    }

    /// Applies a change and saves while still holding the data, so an older copy
    /// never lands on top of a newer one. A failed save is retried by the next change.
    fn change(&self, apply: impl FnOnce(&mut Data)) -> Result<(), SessionError> {
        let mut data = self.data()?;
        apply(&mut data);
        let identity = data.identity();
        if identity == data.saved {
            return Ok(());
        }
        let mut bytes = self.encode(&data)?;
        let saved = (self.save)(&bytes);
        bytes.fill(0);
        std::hint::black_box(&bytes);
        saved?;
        data.saved = identity;
        Ok(())
    }
}

impl Session for TgSession {
    type Error = SessionError;

    fn home_dc_id(&self) -> Result<i32, SessionError> {
        Ok(self.data()?.home_dc)
    }

    fn set_home_dc_id(&self, dc_id: i32) -> BoxFuture<'_, Result<(), SessionError>> {
        Box::pin(async move { self.change(|data| data.home_dc = dc_id) })
    }

    fn dc_option(&self, dc_id: i32) -> Result<Option<DcOption>, SessionError> {
        if self.env == Env::Test && !(1..=3).contains(&dc_id) {
            return Ok(None);
        }
        let mut dc = self.data()?.dcs.get(&dc_id).cloned();
        if let (Some(dc), Some(&route)) = (dc.as_mut(), self.routes.get(&dc_id)) {
            dc.ipv4 = route;
        }
        Ok(dc)
    }

    fn set_dc_option(&self, dc_option: &DcOption) -> BoxFuture<'_, Result<(), SessionError>> {
        let mut dc = dc_option.clone();
        Box::pin(async move {
            self.change(|data| {
                // The library writes back what it read before connecting, and
                // another datacenter's pool may have stored a key meanwhile.
                let known = data.dcs.get(&dc.id).and_then(|old| old.auth_key);
                dc.auth_key = dc.auth_key.or(known);
                data.dcs.insert(dc.id, dc);
            })
        })
    }

    // Peers and update state live only as long as the process.
    fn peer(&self, peer: PeerId) -> BoxFuture<'_, Result<Option<PeerInfo>, SessionError>> {
        Box::pin(async move { Ok(self.data()?.peers.get(&peer).cloned()) })
    }

    fn cache_peer(&self, peer: PeerInfo) -> BoxFuture<'_, Result<(), SessionError>> {
        Box::pin(async move {
            self.data()?
                .peers
                .entry(peer.id())
                .or_insert_with(|| peer.clone())
                .extend_info(&peer);
            Ok(())
        })
    }

    fn updates_state(&self) -> BoxFuture<'_, Result<UpdatesState, SessionError>> {
        Box::pin(async move { Ok(self.data()?.updates.clone()) })
    }

    fn set_update_state(&self, update: UpdateState) -> BoxFuture<'_, Result<(), SessionError>> {
        Box::pin(async move {
            let mut data = self.data()?;
            let state = &mut data.updates;
            match update {
                UpdateState::All(all) => *state = all,
                UpdateState::Primary { pts, date, seq } => {
                    state.pts = pts;
                    state.date = date;
                    state.seq = seq;
                }
                UpdateState::Secondary { qts } => state.qts = qts,
                UpdateState::Channel { id, pts } => {
                    state.channels.retain(|channel| channel.id != id);
                    state.channels.push(ChannelState { id, pts });
                }
            }
            Ok(())
        })
    }
}
