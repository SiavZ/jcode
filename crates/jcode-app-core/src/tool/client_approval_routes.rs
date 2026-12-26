// Purpose: Hold which connections answer a session's tool approvals, and move that between hosts, their absence and a person.
// Invariants: Change a route only inside `exclusive`, never touch the disk under the routes lock, and note a host only once its attach is bound.
use super::notes::{self, exclusive};
use super::{ClientInputRequest, back};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, RwLock, RwLockReadGuard, RwLockWriteGuard};
use tokio::sync::mpsc::UnboundedSender;

pub(super) type Client = UnboundedSender<ClientInputRequest>;

/// A connection that answers a session's approvals.
pub(super) struct Host {
    pub(super) client: Client,
    /// Whether it grants full access; `None` asks it at each turn start.
    pub(super) grant: Option<bool>,
    /// The access it last declared. `None` until its attach is bound: a failed
    /// one was never this session's host.
    pub(super) full: Option<bool>,
    /// A bridge that has not said yet whether it routes. It drops what it is
    /// asked until then, so it never answers.
    pub(super) mute: bool,
    /// Calls waited for the word of this mute one, and do not wait again.
    late: bool,
    /// A person prompted since this mute one came: its silence refuses nothing.
    waived: bool,
    /// The session had no host's note before this one's attach, and this one
    /// has not routed yet.
    first: bool,
}

#[derive(Default)]
pub(super) struct Route {
    /// The last one answers. It took over from those before it, which answer
    /// again when it leaves.
    hosts: Vec<Host>,
    /// One more clone per open approval.
    pub(super) open: Arc<()>,
    /// The answering host left with an approval open. The others are asked
    /// again only after a new route or a person's prompt.
    pub(super) refused: bool,
}

impl Host {
    /// Attached, not only attaching, and not gone without a word.
    fn there(&self) -> bool {
        self.full.is_some() && !self.client.is_closed()
    }
}

impl Route {
    pub(super) fn answering(&self) -> Option<&Host> {
        self.last().filter(|_| !self.refused)
    }

    pub(super) fn answering_mut(&mut self) -> Option<&mut Host> {
        let mut hosts = self.hosts.iter_mut();
        hosts.rfind(|host| !host.mute).filter(|_| !self.refused)
    }

    fn last(&self) -> Option<&Host> {
        self.hosts.iter().rfind(|host| !host.mute)
    }

    /// Nobody answers, and a bridge that may is still to say so.
    fn silent(&self) -> bool {
        let mut hosts = self.hosts.iter();
        self.answering().is_none() && hosts.any(|host| host.mute && !host.waived)
    }

    /// Whether a host is responsible. One that is still attaching may fail to.
    fn hosted(&self) -> bool {
        self.hosts.iter().any(Host::there)
    }

    /// Drop `client` and every closed connection. Returns the access to note
    /// when an older host answers from now on.
    fn drop_hosts(&mut self, client: Option<&Client>) -> Option<bool> {
        let before = self.answering().map(|host| host.client.clone());
        let same = |host: &Host| client.is_some_and(|client| host.client.same_channel(client));
        self.hosts
            .retain(|host| !host.client.is_closed() && !same(host));
        let before = before?;
        let last = self.last();
        if last.is_some_and(|host| host.client.same_channel(&before)) {
            return None;
        }
        self.refused = Arc::strong_count(&self.open) > 1;
        self.fall_back()
    }

    fn fall_back(&mut self) -> Option<bool> {
        let host = self.answering_mut()?;
        // Its grant was for an earlier prompt: ask, or take none.
        host.grant = host.grant.map(|_| false);
        host.full
    }
}

/// Session id -> the connections that answer its approvals. Kept apart from
/// the Agent, whose input channel may belong to another attached client.
static ROUTES: LazyLock<RwLock<HashMap<String, Route>>> = LazyLock::new(Default::default);

pub(super) fn routes() -> RwLockWriteGuard<'static, HashMap<String, Route>> {
    ROUTES.write().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn read() -> RwLockReadGuard<'static, HashMap<String, Route>> {
    ROUTES.read().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn save_host(session_id: &str, full: bool) {
    if let Err(error) = notes::host(session_id, full) {
        crate::logging::warn(&format!(
            "Gated calls of {session_id} are refused once its host leaves: {error:#}"
        ));
    }
}

/// Before `client` attaches to a session whose approvals it is going to route:
/// it is asked from now on, after the host that answers already. This is on
/// disk only once the attach is [`bound`]. `mute`: an older bridge, which may
/// route and is asked only after it said so.
pub fn route_during_setup(session_id: &str, client: Client, mute: bool) {
    exclusive(session_id, || {
        let mut routes = routes();
        let route = routes.entry(session_id.to_string()).or_default();
        let answering = route.answering().map(|host| host.client.clone());
        let mut hosts = route.hosts.iter();
        let place =
            answering.and_then(|client| hosts.position(|host| host.client.same_channel(&client)));
        let place = place.unwrap_or(route.hosts.len());
        let host = Host {
            client,
            grant: None,
            full: None,
            mute,
            late: false,
            waived: false,
            first: false,
        };
        route.hosts.insert(place, host);
    });
}

/// The attach that [`route_during_setup`] announced succeeded. A mute bridge
/// may be a host that asks until it says that it is none.
pub fn bound(session_id: &str, client: &Client) {
    exclusive(session_id, || {
        // It has not named its access yet.
        let noted = notes::full(session_id);
        let mut routes = routes();
        let hosts = routes.get_mut(session_id).map(|route| &mut route.hosts);
        let mut hosts = hosts.into_iter().flatten();
        let ours = hosts.find(|host| host.client.same_channel(client));
        let Some(host) = ours else { return };
        if host.mute && (host.waived || noted.is_some()) {
            return;
        }
        let full = noted == Some(true);
        host.full = (!host.mute).then_some(full);
        host.first = noted.is_none();
        drop(routes);
        save_host(session_id, full);
    });
    back();
}

/// Route this session's approvals to `client` (`set_tool_approval`). Without a
/// `full_access` it declares none, and the one last declared stays noted.
/// Returns whether nobody answered them until now.
pub fn route(session_id: &str, client: Client, full_access: Option<bool>) -> bool {
    let new = exclusive(session_id, || {
        let full = full_access.unwrap_or_else(|| notes::full(session_id) == Some(true));
        save_host(session_id, full);
        let mut routes = routes();
        let route = routes.entry(session_id.to_string()).or_default();
        let new = route.answering().is_none();
        route
            .hosts
            .retain(|host| !host.client.is_closed() && !host.client.same_channel(&client));
        for host in &mut route.hosts {
            host.first = false;
        }
        route.hosts.push(Host {
            client,
            grant: full_access,
            full: Some(full),
            mute: false,
            late: false,
            waived: false,
            first: false,
        });
        route.refused = false;
        let open = Arc::strong_count(&route.open) > 1;
        drop(routes);
        if !open {
            notes::none_open(session_id);
        }
        new
    });
    back();
    new
}

/// The connection of `client` ended. The notes stay: only a host's next route
/// or a person's prompt lifts what they refuse. A newer connection's route
/// stays too.
pub fn unroute(session_id: &str, client: &Client) {
    leave(session_id, client, false);
}

/// `client` stays connected and stops routing. If it never routed, it was never
/// this session's host.
pub fn stop_routing(session_id: &str, client: &Client) {
    leave(session_id, client, true);
}

fn leave(session_id: &str, client: &Client, stays: bool) {
    exclusive(session_id, || {
        let mut routes = routes();
        let Some(route) = routes.get_mut(session_id) else {
            return;
        };
        let mut hosts = route.hosts.iter();
        let first = hosts.any(|host| host.client.same_channel(client) && host.first);
        let full = route.drop_hosts(Some(client));
        let open = Arc::strong_count(&route.open) > 1;
        let never_hosted = stays && first && !open && !route.hosted();
        if route.hosts.is_empty() {
            routes.remove(session_id);
        }
        drop(routes);
        if let Some(full) = full {
            save_host(session_id, full);
        } else if never_hosted {
            notes::no_host(session_id);
        }
    });
    back();
}

/// A person's prompt starts a turn. With no host routing, that takes the
/// session over from one that is gone.
pub fn turn_starts(session_id: &str) {
    let taken_over = exclusive(session_id, || {
        let mut routes = routes();
        let mut full = None;
        let mut hosted = false;
        if let Some(route) = routes.get_mut(session_id) {
            for host in &mut route.hosts {
                host.waived = true;
            }
            full = route.drop_hosts(None);
            hosted = route.hosted();
            if std::mem::take(&mut route.refused) {
                full = route.fall_back();
            } else if hosted {
                drop(routes);
                if let Some(full) = full {
                    save_host(session_id, full);
                }
                return false;
            }
            if route.hosts.is_empty() {
                routes.remove(session_id);
            }
        }
        drop(routes);
        if hosted {
            notes::none_open(session_id);
            if let Some(full) = full {
                save_host(session_id, full);
            }
        } else if let Err(error) = notes::release(session_id) {
            crate::logging::warn(&format!(
                "Gated calls of {session_id} stay refused: {error:#}"
            ));
        }
        true
    });
    if taken_over {
        back();
    }
}

/// Whether a host that finished its attach answers the session's approvals.
pub(super) fn answers(session_id: &str) -> bool {
    let routes = read();
    let host = routes.get(session_id).and_then(Route::answering);
    host.is_some_and(Host::there)
}

/// Whether an automatic turn's gated calls are refused, because the session's
/// host is gone and did not leave it full access. Work that a refusal would
/// use up waits for [`super::host_or_person`].
pub(crate) fn waits_for_host(session_id: &str) -> bool {
    exclusive(session_id, || {
        let hosted = {
            let routes = read();
            let route = routes.get(session_id).filter(|route| !route.refused);
            route.is_some_and(Route::hosted)
        };
        !hosted && refuses(session_id).unwrap_or(true)
    })
}

/// Whether gated calls are refused while nobody answers them. Silence is no
/// permission: a mute bridge may be a host that asks.
pub(super) fn refuses(session_id: &str) -> anyhow::Result<bool> {
    let silent = read().get(session_id).is_some_and(Route::silent);
    Ok(notes::refuse(session_id)? || (silent && notes::full(session_id) != Some(true)))
}

/// Whether a call should wait for the word of a mute bridge.
pub(super) fn word_due(session_id: &str) -> bool {
    let routes = read();
    let Some(route) = routes.get(session_id).filter(|route| !route.refused) else {
        return false;
    };
    let due = route.hosts.iter().any(|host| host.mute && !host.late);
    route.answering().is_none() && due
}

/// The mute bridges did not say in time whether they route.
pub(super) fn word_is_late(session_id: &str) {
    exclusive(session_id, || {
        if let Some(route) = routes().get_mut(session_id) {
            route.hosts.iter_mut().for_each(|host| host.late = true);
        }
    });
}
