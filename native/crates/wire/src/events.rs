//! Event pipeline: wraps the `sonos-sdk-state` reactive layer into one OS
//! pump thread that maps upstream property events to
//! `oto_core::ChangeEvent` and pushes them onto an unbounded
//! `std::sync::mpsc::Sender<ChangeEvent>`. The matching `Receiver` is
//! handed out via `SonosWire::take_event_stream`.
//!
//! Design (see `docs/ARCHITECTURE.md` § Live events + `docs/sonos-notes.md`
//! § Event model):
//!   - One thread total (not per-speaker).
//!   - AVTransport NOTIFYs filtered to coordinator-only; emitted with
//!     `GroupId` addressing via the wire's discover-built map.
//!   - `Position` is NOT watched (spike finding #7 - polling-derived).
//!
//! Each watch is a `WatchGuard` that holds its UPnP subscription open.
//! `SdkStack` owns every guard together with the `StateManager`: dropping a
//! guard unsubscribes, and dropping the manager with its last guard stops the
//! SDK's threads. There is no separate shutdown call.

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use oto_core::{ChangeEvent, GroupId, SpeakerId, WireError};

/// How often the pump thread checks the `stop` flag while waiting for an
/// upstream event. Doubles as the worst-case latency for `EventPump::Drop`
/// to join the pump thread. 250 ms is well under any human-perceptible
/// shutdown wait and well over typical event arrival cadence - the timeout
/// rarely fires on a busy LAN.
const POLL_INTERVAL: Duration = Duration::from_millis(250);

/// How long the pump waits before it makes its last subscription, which is
/// how it learns whether the SDK's event worker survived startup. See
/// [`SdkStack::finish_watching`]. A failing worker exits within milliseconds.
const STARTUP_CHECK_DELAY: Duration = Duration::from_secs(1);

/// How long `TopologyFilter` stays `dirty` (dropping group-addressed events)
/// with no self-heal. Normally a real regroup's `dirty` window is brief: the
/// Dart `TopologyController` debounces and re-pulls, which spawns a fresh
/// pump (and a fresh, non-dirty `TopologyFilter`) within a couple of
/// seconds. But if BOTH the fast re-pull (`refresh_topology`) and the full
/// re-discover fallback fail (e.g. the household is genuinely unreachable),
/// no fresh pump is ever built, and without this timeout the installed
/// wire would drop every `Playback`/`Track`/`GroupVolume`/`GroupMute` event
/// for the rest of its life - silently and with no way to recover short of
/// a manual re-discover. 60s gives normal regroup recovery generous margin
/// (it should never fire in the common case) while still bounding the
/// worst case. Self-healing here trades a bounded window of possibly-stale
/// routing for never going permanently silent; a fresh, correctly-routed
/// pump supersedes this filter the moment any re-discover does succeed.
const DIRTY_TIMEOUT: Duration = Duration::from_secs(60);

/// Inputs the pump needs from the wire's discover-built caches.
///
/// Built by `SonosWire::snapshot_for_pump` from the wire's
/// interior-mutable cache state. Passed by value into `EventPump::spawn`.
pub(crate) struct PumpInputs {
    /// All speakers to watch (from the discover snapshot). IP is needed
    /// so the SDK can SUBSCRIBE the right device.
    pub(crate) speaker_ips: HashMap<SpeakerId, IpAddr>,
    /// Group coordinator id → group id, used to emit per-group
    /// `Playback`/`Track` events with the right `GroupId`.
    pub(crate) coord_to_group: HashMap<SpeakerId, GroupId>,
    /// Speaker → coordinator map (every speaker maps to its group's
    /// coordinator; a coordinator maps to itself). Used to drop
    /// AVTransport events from non-coordinators.
    pub(crate) speaker_to_coord: HashMap<SpeakerId, SpeakerId>,
    /// Friendly room names per speaker, used only for the SDK's
    /// `sonos_discovery::Device` and topology records.
    pub(crate) speaker_names: HashMap<SpeakerId, String>,
    /// v0.5: when `true`, also register a per-speaker
    /// `GroupMembership` watch so regroups surface as
    /// `ChangeEvent::TopologyChanged`. Set from
    /// `SonosWire::topology_requested` (i.e. whether `subscribe_topology`
    /// ran before the pump was built).
    pub(crate) watch_topology: bool,
}

/// Owns the pump thread + the shared stop flag.
///
/// Constructed inside `SonosWire::subscribe_speakers`. Dropped when the
/// wire is replaced (next `discover()`); `Drop` signals the thread to
/// exit via `stop`, then joins. Worst-case join latency is one
/// `POLL_INTERVAL` (~250 ms).
///
/// **Shutdown design:** the pump thread owns the [`SdkStack`], so the SDK's
/// change fanout stays open for as long as the thread runs. Waiting for the
/// iterator to close from that thread would therefore deadlock. The
/// poll-loop + atomic-stop pattern avoids that trap; the stack is dropped as
/// the thread returns.
pub(crate) struct EventPump {
    /// Set only while the thread is live. Cleared in `Drop` before join.
    handle: Option<JoinHandle<()>>,
    /// Tells the pump thread to exit at its next poll boundary.
    stop: Arc<AtomicBool>,
}

impl EventPump {
    /// Spawn the pump thread + start watching `Volume` + `Mute` per
    /// speaker, `PlaybackState` + `CurrentTrack` per coordinator.
    ///
    /// Returns the pump (which owns the `JoinHandle` + stop flag) and
    /// the `Receiver` to be handed out via `take_event_stream`.
    ///
    /// `NoSpeakersDiscovered` if `inputs.speaker_ips` is empty.
    /// `Backend` if the SDK rejects a device or its event worker is already
    /// gone. If the worker turns out to have failed during startup, the pump
    /// closes the returned stream instead.
    pub(crate) fn spawn(inputs: PumpInputs) -> Result<(Self, Receiver<ChangeEvent>), WireError> {
        if inputs.speaker_ips.is_empty() {
            return Err(WireError::NoSpeakersDiscovered);
        }
        let stack = SdkStack::start(&inputs)?;
        Self::run(stack, inputs)
    }

    /// Move an already-started SDK stack into a new pump thread.
    fn run(
        stack: SdkStack,
        inputs: PumpInputs,
    ) -> Result<(Self, Receiver<ChangeEvent>), WireError> {
        let (tx, rx) = mpsc::channel::<ChangeEvent>();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_for_thread = Arc::clone(&stop);
        let handle = std::thread::Builder::new()
            .name("oto-wire-event-pump".into())
            .spawn(move || {
                pump_loop(
                    stack,
                    inputs.coord_to_group,
                    inputs.speaker_to_coord,
                    tx,
                    stop_for_thread,
                );
            })
            .map_err(|e| WireError::Backend(format!("event pump thread spawn failed: {e}")))?;

        let pump = EventPump {
            handle: Some(handle),
            stop,
        };
        Ok((pump, rx))
    }
}

impl Drop for EventPump {
    fn drop(&mut self) {
        // Signal the pump thread to exit at its next poll boundary
        // (≤ POLL_INTERVAL), then join. The thread drops its `SdkStack` as it
        // returns, which queues the UNSUBSCRIBEs and lets the SDK's own
        // threads exit. Those run detached for up to about two seconds, so
        // joining here does not wait on the network.
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take()
            && let Err(panic) = handle.join()
        {
            // A panicking pump thread would otherwise degrade silently to
            // "events just stop" - nothing else observes pump-thread
            // liveness. Surface it so an SDK-side panic is diagnosable.
            let msg = panic
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "<non-string panic payload>".to_string());
            tracing::error!("oto-wire-event-pump thread panicked: {msg}");
        }
    }
}

/// The SDK side of a pump: the change iterator, every held watch, and the
/// manager they belong to.
struct SdkStack {
    iter: sonos_state::ChangeIterator,
    /// Dropping a guard ends its watch, so these must live as long as the pump.
    watches: Vec<sonos_state::WatchGuard>,
    /// Watches held back for [`Self::finish_watching`].
    held_back: Vec<Watch>,
    /// Owns the SDK's event worker and callback server. They stop once this
    /// and every guard are gone.
    manager: sonos_state::StateManager,
}

impl SdkStack {
    fn start(inputs: &PumpInputs) -> Result<Self, WireError> {
        let manager = sonos_state::StateManager::new();

        // The SDK maps an incoming event to a speaker by IP, and only
        // `add_devices` fills that map. We reconstruct the records from our
        // own discover snapshot because oto runs its own SSDP (sonos-notes
        // § "SSDP discovery").
        let devices: Vec<sonos_discovery::Device> = inputs
            .speaker_ips
            .iter()
            .map(|(sid, ip)| {
                let name = display_name(inputs, sid);
                sonos_discovery::Device {
                    id: sid.as_str().to_string(),
                    name: name.clone(),
                    room_name: name,
                    ip_address: ip.to_string(),
                    port: 1400,
                    model_name: String::new(),
                }
            })
            .collect();
        manager
            .add_devices(devices)
            .map_err(|e| WireError::Backend(format!("StateManager add_devices failed: {e}")))?;

        // Install topology BEFORE any event can arrive. The SDK drops
        // coordinator-owned events (AVTransport, group rendering) from a
        // speaker its topology does not name as a coordinator, and addresses
        // group values by group id.
        manager.initialize(build_sdk_topology(inputs));

        // Iterators subscribe without replay. Install our receiver before any
        // watch can emit its initial NOTIFY, so startup cannot lose seeds.
        let iter = manager.iter();

        manager.start_events();
        let (first, held_back) = split_last_subscription(wanted_watches(inputs));
        let watches = acquire_watches(&manager, &first)?;

        Ok(Self {
            iter,
            watches,
            held_back,
            manager,
        })
    }

    /// Acquire the held-back watches, which fails if the SDK's event worker
    /// did not survive startup.
    ///
    /// The worker builds its runtime and binds its callback port on its own
    /// thread. If that fails, it logs and exits without telling anyone: watches
    /// queued before then succeed, and the change iterator stays open. The SDK
    /// reports the loss only to the next request for a new subscription, so one
    /// is kept back for that purpose. Nothing is lost by the wait, because a
    /// speaker sends its full current state when a subscription starts.
    fn finish_watching(&mut self) -> Result<(), WireError> {
        let guards = acquire_watches(&self.manager, &self.held_back)?;
        self.held_back.clear();
        self.watches.extend(guards);
        Ok(())
    }
}

/// Room name for the SDK's records; falls back to the id.
fn display_name(inputs: &PumpInputs, sid: &SpeakerId) -> String {
    inputs
        .speaker_names
        .get(sid)
        .cloned()
        .unwrap_or_else(|| sid.as_str().to_string())
}

/// Build the `sonos_state::Topology` payload required by
/// `manager.initialize(...)`. The SDK uses this to populate its internal
/// speaker + group store, which decides whose AVTransport events count.
///
/// We reconstruct from `PumpInputs` rather than threading the raw
/// `DiscoverySnapshot` into events.rs - that would couple this module
/// to the wire's discovery internals. The maps in `PumpInputs` carry
/// everything needed: `speaker_ips` (id + ip), `speaker_names`
/// (display name; falls back to id), `coord_to_group` (groups), and
/// `speaker_to_coord` (inverted below to compute members per group).
///
/// Fields not exposed via `PumpInputs` get defaults: `port = 1400`
/// (Sonos's hardcoded UPnP port) and an empty `model_name`.
fn build_sdk_topology(inputs: &PumpInputs) -> sonos_state::Topology {
    use sonos_state::model::{Speaker as SdkSpeaker, SpeakerInfo};
    use sonos_state::property::{GroupInfo, Topology};

    let speakers: Vec<SpeakerInfo> = inputs
        .speaker_ips
        .iter()
        .map(|(sid, ip)| {
            let name = display_name(inputs, sid);
            SdkSpeaker {
                id: sonos_state::SpeakerId::new(sid.as_str()),
                name: name.clone(),
                room_name: name,
                ip_address: *ip,
                port: 1400,
                model_name: String::new(),
            }
        })
        .collect();

    // Invert speaker_to_coord to get members per group. For solo
    // speakers this trivially yields one-member groups; for grouped
    // speakers it yields the full membership list (load-bearing for
    // multi-speaker setups where the SDK needs to know every group
    // member, not just the coordinator).
    let mut members_by_group: HashMap<GroupId, Vec<sonos_state::SpeakerId>> = HashMap::new();
    for (speaker, coord) in &inputs.speaker_to_coord {
        if let Some(gid) = inputs.coord_to_group.get(coord) {
            members_by_group
                .entry(gid.clone())
                .or_default()
                .push(sonos_state::SpeakerId::new(speaker.as_str()));
        }
    }

    let groups: Vec<GroupInfo> = inputs
        .coord_to_group
        .iter()
        .map(|(coord, gid)| GroupInfo {
            id: sonos_state::GroupId::new(gid.as_str()),
            coordinator_id: sonos_state::SpeakerId::new(coord.as_str()),
            member_ids: members_by_group.get(gid).cloned().unwrap_or_default(),
        })
        .collect();

    Topology::new(speakers, groups)
}

/// One property to watch on one speaker.
struct Watch {
    speaker: SpeakerId,
    ip: IpAddr,
    key: &'static str,
    service: sonos_api::Service,
}

/// Every (speaker × property) watch the pump needs. Watches on one speaker's
/// service are adjacent and share a single UPnP subscription.
fn wanted_watches(inputs: &PumpInputs) -> Vec<Watch> {
    use sonos_state::{
        CurrentTrack, GroupMembership, GroupMute, GroupVolume, Mute, PlaybackState, SonosProperty,
        Volume,
    };

    fn watch<P: SonosProperty>(speaker: &SpeakerId, ip: IpAddr) -> Watch {
        Watch {
            speaker: speaker.clone(),
            ip,
            key: P::KEY,
            service: P::SERVICE,
        }
    }

    let mut wanted = Vec::new();
    for (sid, &ip) in &inputs.speaker_ips {
        // RenderingControl: per speaker.
        wanted.push(watch::<Volume>(sid, ip));
        wanted.push(watch::<Mute>(sid, ip));

        // AVTransport and GroupRenderingControl values belong to the group's
        // coordinator, so watch them only there. A regroup replaces the whole
        // pump, so these need not follow a moving coordinator.
        if inputs.coord_to_group.contains_key(sid) {
            wanted.push(watch::<PlaybackState>(sid, ip));
            wanted.push(watch::<CurrentTrack>(sid, ip));
            wanted.push(watch::<GroupVolume>(sid, ip));
            wanted.push(watch::<GroupMute>(sid, ip));
        }

        // ZoneGroupTopology / GroupMembership is `Scope::Speaker`
        // (sonos-notes § "Topology change events") - watch it on EVERY
        // speaker, not just coordinators. A single regroup fires
        // `group_membership` on each affected speaker; the downstream
        // Dart `TopologyController` debounces + re-pulls once.
        if inputs.watch_topology {
            wanted.push(watch::<GroupMembership>(sid, ip));
        }
    }

    // NOTE: We deliberately do NOT watch `Position`. The spike found
    // position is polling-derived ~2 s cadence; the UI
    // derives position locally from the last transport event +
    // wall-clock. See spike findings #7 / sonos-notes § Event model.
    wanted
}

/// Split off every watch on the last subscription. They must all be held back
/// together: only the first watch on a subscription sends a request.
fn split_last_subscription(wanted: Vec<Watch>) -> (Vec<Watch>, Vec<Watch>) {
    let Some((ip, service)) = wanted.last().map(|w| (w.ip, w.service)) else {
        return (wanted, Vec::new());
    };
    wanted
        .into_iter()
        .partition(|w| (w.ip, w.service) != (ip, service))
}

/// Acquire `wanted`, returning the guards that hold the watches.
///
/// **What an error means.** `acquire_watch` fails only when the SDK's event
/// worker is gone; then no event can ever arrive, so the whole pump fails. It
/// does NOT report a speaker that rejects or never answers SUBSCRIBE: the call
/// only queues the request. The SDK retries those and falls back to polling,
/// and oto's per-speaker health comes from command results instead.
fn acquire_watches(
    manager: &sonos_state::StateManager,
    wanted: &[Watch],
) -> Result<Vec<sonos_state::WatchGuard>, WireError> {
    let events = manager
        .event_manager()
        .ok_or_else(|| WireError::Backend("SDK events were not started".to_string()))?;
    wanted
        .iter()
        .map(|w| {
            events
                .acquire_watch(
                    &sonos_state::SpeakerId::new(w.speaker.as_str()),
                    w.key,
                    w.ip,
                    w.service,
                )
                .map_err(|e| WireError::Backend(format!("watching {} failed: {e}", w.key)))
        })
        .collect()
}

/// Map upstream `ChangeEvent`s to `oto_core::ChangeEvent`s and push to
/// the channel. Runs on the pump thread.
///
/// Exits when **any** of these happens:
///   - `EventPump::Drop` sets `stop` (worst-case `POLL_INTERVAL` later);
///   - the downstream consumer drops `rx`, so our `tx.send` returns Err;
///   - the SDK's event worker did not survive startup. Returning drops `tx`,
///     which closes the stream so the UI can say that live updates stopped.
///
/// We deliberately do NOT rely on `iter.recv()` returning `None` to
/// drive shutdown - this thread's stack keeps the SDK event fanout
/// alive. Blocking-recv would self-deadlock waiting for that fanout to
/// close.
fn pump_loop(
    mut stack: SdkStack,
    coord_to_group: HashMap<SpeakerId, GroupId>,
    speaker_to_coord: HashMap<SpeakerId, SpeakerId>,
    tx: Sender<ChangeEvent>,
    stop: Arc<AtomicBool>,
) {
    let mut topology = TopologyFilter::new();
    let started = Instant::now();
    while !stop.load(Ordering::Acquire) {
        if !stack.held_back.is_empty()
            && started.elapsed() >= STARTUP_CHECK_DELAY
            && let Err(e) = stack.finish_watching()
        {
            tracing::error!("live events stopped, the SDK could not start: {e}");
            return;
        }
        let Some(upstream) = stack.iter.recv_timeout(POLL_INTERVAL) else {
            // Timeout fired - no event this poll cycle. The
            // "disconnect" case (channel closed → recv_timeout returns
            // None) is structurally unreachable from inside this loop:
            // `stack` owns the manager, which keeps the fanout open.
            // Continue and re-check the exit conditions above.
            continue;
        };
        let speaker = SpeakerId::new(upstream.speaker_id.as_str());
        let Some(event) =
            map_upstream_event(&upstream, &speaker, &coord_to_group, &speaker_to_coord)
        else {
            continue;
        };
        // Apply the topology filter (seed suppression + post-regroup
        // group-event drop) before forwarding. See `TopologyFilter`.
        let Some(event) = topology.admit(&speaker, event) else {
            continue;
        };
        if tx.send(event).is_err() {
            // Receiver gone - wire was dropped before us. Bail.
            return;
        }
    }
}

/// Pump-loop-local filter for the v0.5 topology-event path. Stateful, owned
/// by `pump_loop` (one per pump). Two jobs, both cross-PR review fixes
/// (codex cumulative review of the v0.5 series):
///
/// 1. **Seed suppression.** `map_upstream_event` compares membership with
///    the discovered group and coordinator role. Unchanged seeds are ignored
///    regardless of arrival time; genuine changes are forwarded immediately.
///
/// 2. **Post-regroup group-event drop (#4).** The pump's `coord_to_group` /
///    `speaker_to_coord` maps are captured by value at spawn and frozen.
///    After a real regroup they're stale, so a `Playback`/`Track` event
///    would carry an obsolete `GroupId`. Once a real topology change is
///    seen we mark the pump `dirty` and drop group-addressed events until
///    the pump is rebuilt (re-discover). Per-speaker `Volume`/`Mute` are
///    unaffected by grouping and keep flowing.
struct TopologyFilter {
    /// Set once a real (post-seed) topology change is observed. While set,
    /// group-addressed events are dropped (stale routing).
    dirty: bool,
    /// When `dirty` was set. `None` while not dirty. Used to self-heal past
    /// [`DIRTY_TIMEOUT`] if no pump rebuild ever clears `dirty` the normal
    /// way (see [`DIRTY_TIMEOUT`]'s doc for why this is needed).
    dirty_since: Option<Instant>,
    /// How long `dirty` may stay set with no self-heal. `new()` uses
    /// [`DIRTY_TIMEOUT`]; tests inject a short window to drive the self-heal
    /// path deterministically.
    dirty_timeout: Duration,
}

impl TopologyFilter {
    fn new() -> Self {
        Self::with_dirty_timeout(DIRTY_TIMEOUT)
    }

    fn with_dirty_timeout(dirty_timeout: Duration) -> Self {
        Self {
            dirty: false,
            dirty_since: None,
            dirty_timeout,
        }
    }

    /// Decide whether to forward `event` (which originated from `speaker`).
    /// `None` = drop. Mutates dirty state.
    fn admit(&mut self, _speaker: &SpeakerId, event: ChangeEvent) -> Option<ChangeEvent> {
        // Self-heal: if dirty has outlived DIRTY_TIMEOUT with no pump rebuild
        // (both re-pull paths failed), stop dropping group-addressed events -
        // see DIRTY_TIMEOUT's doc for why. Checked lazily on the next event
        // rather than via a background timer, consistent with the rest of
        // this poll-driven pipeline.
        if let Some(since) = self.dirty_since
            && since.elapsed() >= self.dirty_timeout
        {
            self.dirty = false;
            self.dirty_since = None;
        }
        match &event {
            ChangeEvent::TopologyChanged => {
                // A real regroup: routing is now stale until pump rebuild
                // (or DIRTY_TIMEOUT self-heals it - see that constant's doc).
                self.dirty = true;
                self.dirty_since = Some(Instant::now());
                Some(event)
            }
            // Group-addressed events carry a GroupId routed via the frozen
            // maps; after a regroup that routing is stale - drop until rebuild.
            // GroupVolume/GroupMute (v0.5.1) are group-addressed too - same drop.
            ChangeEvent::Playback { .. }
            | ChangeEvent::Track { .. }
            | ChangeEvent::GroupVolume { .. }
            | ChangeEvent::GroupMute { .. }
                if self.dirty =>
            {
                None
            }
            // Volume/Mute (per-speaker) and the surface events are
            // grouping-independent - always forward.
            _ => Some(event),
        }
    }
}

/// Pure mapping: upstream `sonos_state::ChangeEvent` → optional
/// `oto_core::ChangeEvent`. Returns `None` if:
///   - the typed property is outside oto's watched surface
///   - a group-addressed event comes from a non-coordinator (coordinator-only
///     filter - see `av_transport_group_id`)
fn map_upstream_event(
    upstream: &sonos_state::ChangeEvent,
    speaker: &SpeakerId,
    coord_to_group: &HashMap<SpeakerId, GroupId>,
    speaker_to_coord: &HashMap<SpeakerId, SpeakerId>,
) -> Option<ChangeEvent> {
    use sonos_state::PropertyChange;

    // The SDK carries the value observed for this event. Reading its mutable
    // cache instead could replace queued transitions with a later value.
    match &upstream.change {
        PropertyChange::Volume(v) => Some(volume_event(speaker.clone(), v.clone())),
        PropertyChange::Mute(m) => Some(mute_event(speaker.clone(), m.clone())),
        PropertyChange::PlaybackState(state) => Some(ChangeEvent::Playback {
            group: av_transport_group_id(speaker, speaker_to_coord, coord_to_group)?,
            state: map_playback_state(state.clone()),
        }),
        PropertyChange::CurrentTrack(track) => Some(ChangeEvent::Track {
            group: av_transport_group_id(speaker, speaker_to_coord, coord_to_group)?,
            track: map_current_track(track.clone()),
        }),
        PropertyChange::GroupVolume(v) => Some(group_volume_event(
            av_transport_group_id(speaker, speaker_to_coord, coord_to_group)?,
            v.clone(),
        )),
        PropertyChange::GroupMute(m) => Some(group_mute_event(
            av_transport_group_id(speaker, speaker_to_coord, coord_to_group)?,
            m.clone(),
        )),
        PropertyChange::GroupMembership(membership) => {
            // Initial NOTIFYs can arrive tens of seconds after SUBSCRIBE.
            // Compare with discovery instead of guessing from arrival time:
            // rebuilding on a delayed seed restarts subscriptions and loses
            // group events while the old pump is marked dirty.
            let unchanged = speaker_to_coord.get(speaker).is_some_and(|coord| {
                coord_to_group.get(coord).is_some_and(|group| {
                    group.as_str() == membership.group_id.as_str()
                        && (speaker == coord) == membership.is_coordinator
                })
            });
            (!unchanged).then_some(ChangeEvent::TopologyChanged)
        }
        // Properties outside oto's watched surface are intentionally ignored.
        _ => None,
    }
}

/// AVTransport coordinator-only filter - drop the event if `speaker`
/// is not its group's coordinator. Returns the `GroupId` to use as
/// the event's address when the event passes the filter.
///
/// Pure helper: no SDK touchpoint. Followers' AVTransport mirrors
/// their coordinator's; emitting from both would duplicate every
/// transport change per group member.
fn av_transport_group_id(
    speaker: &SpeakerId,
    speaker_to_coord: &HashMap<SpeakerId, SpeakerId>,
    coord_to_group: &HashMap<SpeakerId, GroupId>,
) -> Option<GroupId> {
    let coord = speaker_to_coord.get(speaker)?;
    if coord != speaker {
        // Not a coordinator - drop the AVTransport event.
        return None;
    }
    coord_to_group.get(coord).cloned()
}

/// SDK `PlaybackState` → `oto_core::PlaybackState`. One-to-one mapping;
/// kept as a fn for clarity and to localize any future shape drift.
fn map_playback_state(s: sonos_state::PlaybackState) -> oto_core::PlaybackState {
    match s {
        sonos_state::PlaybackState::Playing => oto_core::PlaybackState::Playing,
        sonos_state::PlaybackState::Paused => oto_core::PlaybackState::Paused,
        sonos_state::PlaybackState::Stopped => oto_core::PlaybackState::Stopped,
        sonos_state::PlaybackState::Transitioning => oto_core::PlaybackState::Transitioning,
    }
}

/// SDK `CurrentTrack` → `oto_core::Track`. The SDK carries no `id` or
/// `track_number`, so those stay `None`; the UI tolerates partial Tracks.
/// `duration` also stays `None`: the UI reads it with the position from
/// `GetPositionInfo` (see `Wire::track_position`).
fn map_current_track(t: sonos_state::CurrentTrack) -> oto_core::Track {
    oto_core::Track {
        id: None,
        title: t.title,
        artist: t.artist,
        album: t.album,
        track_number: None,
        duration: None,
        art_uri: t.album_art_uri,
        uri: t.uri,
    }
}

/// SDK `Volume` → `oto_core::ChangeEvent::Volume` for `speaker`. The
/// SDK's `Volume::new` clamps at 100; `Volume::clamped` here is
/// belt-and-braces against any future shape drift.
fn volume_event(speaker: SpeakerId, v: sonos_state::Volume) -> ChangeEvent {
    ChangeEvent::Volume {
        speaker,
        volume: oto_core::Volume::clamped(i32::from(v.value())),
    }
}

/// SDK `Mute` → `oto_core::ChangeEvent::Mute` for `speaker`.
fn mute_event(speaker: SpeakerId, m: sonos_state::Mute) -> ChangeEvent {
    ChangeEvent::Mute {
        speaker,
        muted: m.is_muted(),
    }
}

/// SDK `GroupVolume`(u16) → `oto_core::ChangeEvent::GroupVolume` for `group`.
/// The SDK's `GroupVolume::new` clamps at 100; `Volume::clamped` here is
/// belt-and-braces against any future shape drift (mirrors `volume_event`).
fn group_volume_event(group: GroupId, v: sonos_state::GroupVolume) -> ChangeEvent {
    ChangeEvent::GroupVolume {
        group,
        volume: oto_core::Volume::clamped(i32::from(v.value())),
    }
}

/// SDK `GroupMute` → `oto_core::ChangeEvent::GroupMute` for `group`.
fn group_mute_event(group: GroupId, m: sonos_state::GroupMute) -> ChangeEvent {
    ChangeEvent::GroupMute {
        group,
        muted: m.is_muted(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sid(s: &str) -> SpeakerId {
        SpeakerId::new(s)
    }
    fn gid(s: &str) -> GroupId {
        GroupId::new(s)
    }

    #[test]
    fn unchanged_membership_does_not_restart_subscriptions() {
        use sonos_state::{ChangeSource, PropertyChange, WriteStamp};
        let speaker = sid("RINCON_K");
        let c2g = HashMap::from([(speaker.clone(), gid("G:1"))]);
        let s2c = HashMap::from([(speaker.clone(), speaker.clone())]);
        let upstream = sonos_state::ChangeEvent::new(
            sonos_state::SpeakerId::new(speaker.as_str()),
            PropertyChange::GroupMembership(sonos_state::GroupMembership::new(
                sonos_state::GroupId::new("G:1"),
                true,
            )),
            WriteStamp::now(ChangeSource::Event),
        );
        // Delayed NOTIFY and polling seeds must be compared to discovery,
        // not interpreted as regrouping simply because five seconds elapsed.
        assert!(map_upstream_event(&upstream, &speaker, &c2g, &s2c).is_none());
    }

    #[test]
    fn membership_mapping_detects_group_and_role_changes_for_all_rooms() {
        use sonos_state::{ChangeSource, PropertyChange, WriteStamp};
        let coord = sid("RINCON_K");
        let follower = sid("RINCON_L");
        let c2g = HashMap::from([(coord.clone(), gid("G:1"))]);
        let s2c = HashMap::from([
            (coord.clone(), coord.clone()),
            (follower.clone(), coord.clone()),
        ]);
        for (speaker, group, is_coord, changed) in [
            (coord.clone(), "G:1", true, false),
            (follower.clone(), "G:1", false, false),
            (coord.clone(), "G:2", true, true),
            (follower.clone(), "G:2", false, true),
            (coord, "G:1", false, true),
            (follower, "G:1", true, true),
            (sid("RINCON_NEW"), "G:1", false, true),
        ] {
            let upstream = sonos_state::ChangeEvent::new(
                sonos_state::SpeakerId::new(speaker.as_str()),
                PropertyChange::GroupMembership(sonos_state::GroupMembership::new(
                    sonos_state::GroupId::new(group),
                    is_coord,
                )),
                WriteStamp::now(ChangeSource::Event),
            );
            assert_eq!(
                map_upstream_event(&upstream, &speaker, &c2g, &s2c),
                changed.then_some(ChangeEvent::TopologyChanged),
                "membership for {speaker:?} in {group}, coordinator={is_coord}",
            );
        }
    }

    #[test]
    fn seed_queued_before_pump_thread_starts_is_delivered() {
        use sonos_state::Property;
        let inputs = fake_inputs_one_speaker();
        // Events not started: exercise the real SDK fanout without networking.
        let manager = sonos_state::StateManager::new();
        manager.initialize(build_sdk_topology(&inputs));
        let iter = manager.iter();
        let speaker = inputs.speaker_ips.keys().next().unwrap().clone();
        let sdk_speaker = sonos_state::SpeakerId::new(speaker.as_str());
        manager.register_watch(&sdk_speaker, <sonos_state::Volume as Property>::KEY);
        manager.set_property(&sdk_speaker, sonos_state::Volume::new(23));
        let stack = SdkStack {
            iter,
            watches: Vec::new(),
            held_back: Vec::new(),
            manager,
        };
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            pump_loop(
                stack,
                inputs.coord_to_group,
                inputs.speaker_to_coord,
                tx,
                thread_stop,
            );
        });
        let received = rx.recv_timeout(Duration::from_secs(2));
        // Always stop/join before asserting, including on a regression.
        stop.store(true, Ordering::Release);
        handle.join().expect("pump exits");
        assert_eq!(
            received.unwrap(),
            ChangeEvent::Volume {
                speaker,
                volume: oto_core::Volume::new(23).unwrap(),
            }
        );
    }

    #[test]
    fn queued_payloads_preserve_observed_values_and_group_routing() {
        use sonos_state::{ChangeSource, PropertyChange, WriteStamp};
        let coordinator = sid("RINCON_C");
        let follower = sid("RINCON_F");
        let group = gid("RINCON_C:1");
        let s2c = HashMap::from([
            (coordinator.clone(), coordinator.clone()),
            (follower.clone(), coordinator.clone()),
        ]);
        let c2g = HashMap::from([(coordinator.clone(), group.clone())]);
        let changes = [
            PropertyChange::PlaybackState(sonos_state::PlaybackState::Playing),
            PropertyChange::PlaybackState(sonos_state::PlaybackState::Transitioning),
            PropertyChange::PlaybackState(sonos_state::PlaybackState::Playing),
            PropertyChange::GroupVolume(sonos_state::GroupVolume::new(23)),
            PropertyChange::GroupMute(sonos_state::GroupMute::new(true)),
        ];
        // Queue observations before mapping: a later cache value must not
        // replace an earlier transition. Group values need no store lookup.
        let queued: Vec<_> = changes
            .into_iter()
            .map(|change| {
                sonos_state::ChangeEvent::new(
                    sonos_state::SpeakerId::new(coordinator.as_str()),
                    change,
                    WriteStamp::now(ChangeSource::Event),
                )
            })
            .collect();
        let mapped: Vec<_> = queued
            .iter()
            .filter_map(|event| map_upstream_event(event, &coordinator, &c2g, &s2c))
            .collect();
        assert_eq!(
            mapped,
            vec![
                ChangeEvent::Playback {
                    group: group.clone(),
                    state: oto_core::PlaybackState::Playing
                },
                ChangeEvent::Playback {
                    group: group.clone(),
                    state: oto_core::PlaybackState::Transitioning
                },
                ChangeEvent::Playback {
                    group: group.clone(),
                    state: oto_core::PlaybackState::Playing
                },
                ChangeEvent::GroupVolume {
                    group: group.clone(),
                    volume: oto_core::Volume::new(23).unwrap()
                },
                ChangeEvent::GroupMute { group, muted: true },
            ]
        );
        for mut event in queued {
            event.speaker_id = sonos_state::SpeakerId::new(follower.as_str());
            assert!(map_upstream_event(&event, &follower, &c2g, &s2c).is_none());
        }
    }

    // ── av_transport_group_id ─────────────────────────────────────────

    #[test]
    fn coordinator_passes_filter() {
        let kitchen = sid("RINCON_K");
        let mut s2c = HashMap::new();
        s2c.insert(kitchen.clone(), kitchen.clone());
        let mut c2g = HashMap::new();
        c2g.insert(kitchen.clone(), gid("RINCON_K:1"));
        assert_eq!(
            av_transport_group_id(&kitchen, &s2c, &c2g),
            Some(gid("RINCON_K:1")),
            "coordinator's AVTransport event must carry its group id",
        );
    }

    #[test]
    fn follower_dropped_by_filter() {
        let kitchen = sid("RINCON_K");
        let dining = sid("RINCON_D");
        let mut s2c = HashMap::new();
        s2c.insert(kitchen.clone(), kitchen.clone());
        s2c.insert(dining.clone(), kitchen.clone());
        let mut c2g = HashMap::new();
        c2g.insert(kitchen, gid("RINCON_K:1"));
        assert!(
            av_transport_group_id(&dining, &s2c, &c2g).is_none(),
            "non-coordinator AVTransport NOTIFY must be dropped (would \
             otherwise duplicate every transport change per group member)",
        );
    }

    #[test]
    fn unknown_speaker_dropped() {
        let s2c = HashMap::new();
        let c2g = HashMap::new();
        assert!(
            av_transport_group_id(&sid("RINCON_GHOST"), &s2c, &c2g).is_none(),
            "speaker absent from speaker_to_coord must drop the event",
        );
    }

    #[test]
    fn coordinator_with_no_group_mapping_dropped() {
        // Edge case: speaker_to_coord says "you are your own
        // coordinator" but coord_to_group is missing the entry. Without
        // the GroupId we can't address the event - drop it. Can happen
        // if discover() raced with a topology change.
        let solo = sid("RINCON_SOLO");
        let mut s2c = HashMap::new();
        s2c.insert(solo.clone(), solo.clone());
        let c2g: HashMap<SpeakerId, GroupId> = HashMap::new();
        assert!(
            av_transport_group_id(&solo, &s2c, &c2g).is_none(),
            "coordinator missing from coord_to_group must drop the event",
        );
    }

    // ── TopologyFilter (seed suppression #1 + dirty-drop #4) ──────────────

    fn track_ev(g: &str) -> ChangeEvent {
        ChangeEvent::Track {
            group: gid(g),
            track: oto_core::Track {
                id: None,
                title: None,
                artist: None,
                album: None,
                track_number: None,
                duration: None,
                art_uri: None,
                uri: None,
            },
        }
    }
    fn playback_ev(g: &str) -> ChangeEvent {
        ChangeEvent::Playback {
            group: gid(g),
            state: oto_core::PlaybackState::Playing,
        }
    }
    fn volume_ev(s: &str) -> ChangeEvent {
        ChangeEvent::Volume {
            speaker: sid(s),
            volume: oto_core::Volume::new(40).unwrap(),
        }
    }
    fn group_volume_ev(g: &str) -> ChangeEvent {
        ChangeEvent::GroupVolume {
            group: gid(g),
            volume: oto_core::Volume::new(40).unwrap(),
        }
    }

    #[test]
    fn genuine_topology_change_is_admitted_even_at_startup() {
        let mut f = TopologyFilter::new();
        assert!(matches!(
            f.admit(&sid("RINCON_K"), ChangeEvent::TopologyChanged),
            Some(ChangeEvent::TopologyChanged)
        ));
        assert!(f.admit(&sid("RINCON_K"), playback_ev("G:1")).is_none());
    }

    #[test]
    fn group_events_pass_before_a_regroup() {
        let mut f = TopologyFilter::new();
        // Before any real topology change, group-addressed events flow.
        assert!(f.admit(&sid("RINCON_K"), playback_ev("G:1")).is_some());
        assert!(f.admit(&sid("RINCON_K"), track_ev("G:1")).is_some());
    }

    #[test]
    fn group_events_dropped_while_dirty_but_volume_mute_pass() {
        let mut f = TopologyFilter::new();
        let _ = f.admit(&sid("RINCON_K"), ChangeEvent::TopologyChanged); // real → dirty
        // Group-addressed events now carry stale routing → dropped.
        assert!(f.admit(&sid("RINCON_K"), playback_ev("G:stale")).is_none());
        assert!(f.admit(&sid("RINCON_K"), track_ev("G:stale")).is_none());
        // Per-speaker events are grouping-independent → still flow.
        assert!(f.admit(&sid("RINCON_K"), volume_ev("RINCON_K")).is_some());
        assert!(
            f.admit(
                &sid("RINCON_K"),
                ChangeEvent::Mute {
                    speaker: sid("RINCON_K"),
                    muted: true
                }
            )
            .is_some()
        );
    }

    #[test]
    fn group_volume_and_mute_dropped_while_dirty_but_volume_passes() {
        // v0.5.1: GroupVolume/GroupMute are group-addressed via the frozen
        // maps - they must be dropped after a regroup (stale routing), like
        // Playback/Track. Per-speaker Volume/Mute keep flowing.
        let mut f = TopologyFilter::new();
        let _ = f.admit(&sid("RINCON_K"), ChangeEvent::TopologyChanged); // real → dirty
        assert!(
            f.admit(&sid("RINCON_K"), group_volume_ev("G:stale"))
                .is_none(),
            "GroupVolume must be dropped while dirty (stale group routing)"
        );
        assert!(
            f.admit(
                &sid("RINCON_K"),
                ChangeEvent::GroupMute {
                    group: gid("G:stale"),
                    muted: true
                }
            )
            .is_none(),
            "GroupMute must be dropped while dirty (stale group routing)"
        );
        // Per-speaker Volume/Mute are grouping-independent → still flow.
        assert!(f.admit(&sid("RINCON_K"), volume_ev("RINCON_K")).is_some());
        assert!(
            f.admit(
                &sid("RINCON_K"),
                ChangeEvent::Mute {
                    speaker: sid("RINCON_K"),
                    muted: false
                }
            )
            .is_some()
        );
    }

    #[test]
    fn group_volume_passes_before_a_regroup() {
        let mut f = TopologyFilter::new();
        assert!(f.admit(&sid("RINCON_K"), group_volume_ev("G:1")).is_some());
        assert!(
            f.admit(
                &sid("RINCON_K"),
                ChangeEvent::GroupMute {
                    group: gid("G:1"),
                    muted: true
                }
            )
            .is_some()
        );
    }

    /// If both re-pull paths (fast `refresh_topology` + full re-discover
    /// fallback) fail after a real regroup, no fresh pump is ever built to
    /// clear `dirty` the normal way - without a self-heal, the installed
    /// wire would drop every group-addressed event for the rest of its
    /// life. `dirty` must clear once DIRTY_TIMEOUT elapses.
    #[test]
    fn dirty_flag_self_heals_after_timeout_with_no_pump_rebuild() {
        let mut f = TopologyFilter::with_dirty_timeout(Duration::from_millis(50));
        // Mapping already established that membership differs from discovery.
        let _ = f.admit(&sid("RINCON_K"), ChangeEvent::TopologyChanged);
        assert!(
            f.admit(&sid("RINCON_K"), playback_ev("G:1")).is_none(),
            "group-addressed events must be dropped immediately after a real \
             regroup (stale routing) - precondition for this test"
        );

        std::thread::sleep(Duration::from_millis(60));

        assert!(
            f.admit(&sid("RINCON_K"), playback_ev("G:1")).is_some(),
            "dirty must self-heal once DIRTY_TIMEOUT elapses - otherwise a \
             household where both re-pull paths keep failing stays \
             permanently mute for group-addressed events"
        );
    }

    // ── map_playback_state ────────────────────────────────────────────

    #[test]
    fn map_playback_state_round_trips_all_variants() {
        use sonos_state::PlaybackState as Sdk;
        assert_eq!(
            map_playback_state(Sdk::Playing),
            oto_core::PlaybackState::Playing,
        );
        assert_eq!(
            map_playback_state(Sdk::Paused),
            oto_core::PlaybackState::Paused,
        );
        assert_eq!(
            map_playback_state(Sdk::Stopped),
            oto_core::PlaybackState::Stopped,
        );
        assert_eq!(
            map_playback_state(Sdk::Transitioning),
            oto_core::PlaybackState::Transitioning,
        );
    }

    // ── map_current_track ─────────────────────────────────────────────

    #[test]
    fn map_current_track_carries_known_fields_and_leaves_unknowns_none() {
        let mut t = sonos_state::CurrentTrack::new()
            .with_title("Halcyon")
            .with_artist("Orbital")
            .with_album("Snivilisation");
        t.album_art_uri = Some("http://example/art.jpg".into());
        t.uri = Some("x-file-cifs://nas/halcyon.flac".into());
        t.duration_ms = Some(567_000);
        let m = map_current_track(t);
        assert_eq!(m.title.as_deref(), Some("Halcyon"));
        assert_eq!(m.artist.as_deref(), Some("Orbital"));
        assert_eq!(m.album.as_deref(), Some("Snivilisation"));
        assert_eq!(m.art_uri.as_deref(), Some("http://example/art.jpg"));
        assert_eq!(m.uri.as_deref(), Some("x-file-cifs://nas/halcyon.flac"));
        // Not carried, or deliberately left to the position read.
        assert!(m.id.is_none());
        assert!(m.track_number.is_none());
        assert!(m.duration.is_none());
    }

    #[test]
    fn map_current_track_passes_through_radio_stream_partial() {
        // Radio streams typically arrive with only `uri` set; verify
        // the mapper doesn't fabricate metadata.
        let mut t = sonos_state::CurrentTrack::new();
        t.uri = Some("x-rincon-mp3radio://stream.example/live".into());
        let m = map_current_track(t);
        assert!(m.title.is_none());
        assert!(m.artist.is_none());
        assert!(m.album.is_none());
        assert!(m.art_uri.is_none());
        assert_eq!(
            m.uri.as_deref(),
            Some("x-rincon-mp3radio://stream.example/live"),
        );
    }

    // ── volume / mute event constructors ──────────────────────────────

    #[test]
    fn volume_event_clamps_and_carries_speaker_id() {
        let s = sid("RINCON_K");
        let ev = volume_event(s.clone(), sonos_state::Volume::new(73));
        match ev {
            ChangeEvent::Volume { speaker, volume } => {
                assert_eq!(speaker, s);
                assert_eq!(volume.get(), 73);
            }
            other => panic!("expected Volume, got {other:?}"),
        }
    }

    #[test]
    fn volume_event_clamps_at_100() {
        // sonos_state::Volume::new already clamps at 100, but verify
        // the boundary survives the round-trip.
        let s = sid("RINCON_K");
        let ev = volume_event(s, sonos_state::Volume::new(255));
        let ChangeEvent::Volume { volume, .. } = ev else {
            panic!("expected Volume")
        };
        assert_eq!(volume.get(), 100);
    }

    #[test]
    fn mute_event_round_trips_both_bool_states() {
        let s = sid("RINCON_K");
        match mute_event(s.clone(), sonos_state::Mute::new(true)) {
            ChangeEvent::Mute { speaker, muted } => {
                assert_eq!(speaker, s);
                assert!(muted);
            }
            other => panic!("expected Mute, got {other:?}"),
        }
        match mute_event(s.clone(), sonos_state::Mute::new(false)) {
            ChangeEvent::Mute { speaker, muted } => {
                assert_eq!(speaker, s);
                assert!(!muted);
            }
            other => panic!("expected Mute, got {other:?}"),
        }
    }

    // ── group volume / mute event constructors (v0.5.1) ───────────────

    #[test]
    fn group_volume_event_clamps_and_carries_group_id() {
        let g = gid("RINCON_K:1");
        let ev = group_volume_event(g.clone(), sonos_state::GroupVolume::new(73));
        match ev {
            ChangeEvent::GroupVolume { group, volume } => {
                assert_eq!(group, g);
                assert_eq!(volume.get(), 73);
            }
            other => panic!("expected GroupVolume, got {other:?}"),
        }
    }

    #[test]
    fn group_volume_event_clamps_out_of_range_value() {
        // Bypass GroupVolume::new (which itself clamps) via the public tuple
        // field, so the value reaching group_volume_event is genuinely > 100 -
        // this exercises oto's belt-and-braces Volume::clamped guard, not the
        // SDK's own clamp.
        let g = gid("RINCON_K:1");
        let ev = group_volume_event(g, sonos_state::GroupVolume(200));
        let ChangeEvent::GroupVolume { volume, .. } = ev else {
            panic!("expected GroupVolume")
        };
        assert_eq!(
            volume.get(),
            100,
            "Volume::clamped must cap an out-of-range group volume at 100"
        );
    }

    #[test]
    fn group_mute_event_round_trips_both_bool_states() {
        let g = gid("RINCON_K:1");
        match group_mute_event(g.clone(), sonos_state::GroupMute::new(true)) {
            ChangeEvent::GroupMute { group, muted } => {
                assert_eq!(group, g);
                assert!(muted);
            }
            other => panic!("expected GroupMute, got {other:?}"),
        }
        match group_mute_event(g.clone(), sonos_state::GroupMute::new(false)) {
            ChangeEvent::GroupMute { group, muted } => {
                assert_eq!(group, g);
                assert!(!muted);
            }
            other => panic!("expected GroupMute, got {other:?}"),
        }
    }

    #[test]
    fn spawn_returns_no_speakers_error_when_inputs_empty() {
        let inputs = PumpInputs {
            speaker_ips: HashMap::new(),
            coord_to_group: HashMap::new(),
            speaker_to_coord: HashMap::new(),
            speaker_names: HashMap::new(),
            watch_topology: false,
        };
        let err = EventPump::spawn(inputs).err().expect("must error");
        assert!(matches!(err, WireError::NoSpeakersDiscovered));
    }

    // ── EventPump construct/drop deadlock regression ──────────────────
    //
    // Deadlock regression coverage: a pump thread that owns the SDK
    // manager and blocks on `iter.recv()` waits for a channel only its own
    // exit can close. The loop uses `recv_timeout` + an atomic stop flag.
    //
    // These tests use the REAL SDK with fake IPs. SUBSCRIBE attempts
    // will fail in the SDK's async worker (no real Sonos at the IP);
    // that's fine - we only assert that construct + drop terminates
    // promptly, NOT that any events arrive. No network is required;
    // the SDK only binds its local callback-server port (default range
    // 3400-3500).

    /// Dropping the pump must stop the SDK's threads: otherwise its worker,
    /// bound callback port and renewing GENA subscriptions leak on every wire
    /// replacement.
    ///
    /// A second iterator observes that from outside. It closes only when the
    /// SDK's change fanout is gone, and the fanout is held by the manager and
    /// by the SDK's state thread, which exits after the event worker has.
    #[test]
    fn drop_stops_the_sdk_event_stack() {
        let inputs = fake_inputs_one_speaker();
        let stack = SdkStack::start(&inputs).expect("stack starts");
        let witness = stack.manager.iter();
        let (pump, _rx) = EventPump::run(stack, inputs).expect("pump runs");

        drop(pump);

        // The SDK gives pending UNSUBSCRIBEs two seconds, and a SUBSCRIBE to
        // this unreachable address may still be waiting for its connect
        // timeout.
        run_with_deadline(
            "SDK event stack teardown",
            std::time::Duration::from_secs(15),
            move || while witness.recv().is_some() {},
        );
    }

    /// Every watched property is really watched while the stack lives. A guard
    /// dropped by mistake would unsubscribe at once and lose its events.
    #[test]
    fn started_stack_holds_every_watch() {
        let mut inputs = fake_inputs_one_speaker();
        inputs.watch_topology = true;
        let mut stack = SdkStack::start(&inputs).expect("stack starts");
        stack.finish_watching().expect("event worker is running");
        let speaker = inputs.speaker_ips.keys().next().unwrap();
        let speaker = sonos_state::SpeakerId::new(speaker.as_str());
        for key in [
            "volume",
            "mute",
            "playback_state",
            "current_track",
            "group_volume",
            "group_mute",
            "group_membership",
        ] {
            assert!(
                stack.manager.is_watched(&speaker, key),
                "{key} must stay watched"
            );
        }
    }

    /// The SDK's event worker binds its callback port on its own thread, after
    /// startup has already queued watches. If no port is free it only logs and
    /// exits, so the pump must notice and close the event stream: a stream left
    /// open with no worker looks connected but never delivers anything.
    ///
    /// Takes every callback port, so nextest runs it apart from the other
    /// tests that start the real SDK (`.config/nextest.toml`).
    #[test]
    fn stream_closes_when_no_callback_port_is_free() {
        let _taken: Vec<_> = (3400..=3500)
            .filter_map(|port| std::net::TcpListener::bind(("0.0.0.0", port)).ok())
            .collect();
        let Ok((_pump, rx)) = EventPump::spawn(fake_inputs_one_speaker()) else {
            // The worker died before the first watch; startup reported it.
            return;
        };
        assert!(
            matches!(
                rx.recv_timeout(std::time::Duration::from_secs(10)),
                Err(mpsc::RecvTimeoutError::Disconnected)
            ),
            "the event stream must close when the SDK cannot start"
        );
    }

    fn fake_inputs_one_speaker() -> PumpInputs {
        let kitchen = sid("RINCON_FAKE_KITCHEN");
        let mut speaker_ips = HashMap::new();
        speaker_ips.insert(
            kitchen.clone(),
            // Documentation range (RFC 5737); will never resolve.
            "192.0.2.10".parse().expect("parse fake ip"),
        );
        let mut coord_to_group = HashMap::new();
        coord_to_group.insert(kitchen.clone(), gid("RINCON_FAKE_KITCHEN:1"));
        let mut speaker_to_coord = HashMap::new();
        speaker_to_coord.insert(kitchen.clone(), kitchen.clone());
        let mut speaker_names = HashMap::new();
        speaker_names.insert(kitchen, "Fake Kitchen".to_string());
        PumpInputs {
            speaker_ips,
            coord_to_group,
            speaker_to_coord,
            speaker_names,
            watch_topology: false,
        }
    }

    /// Run `op` on a worker thread and assert it finishes within
    /// `budget`. On timeout, panic with a clear "hung" message - that
    /// would have been the symptom of a deadlock in the
    /// previous design.
    fn run_with_deadline<F>(label: &str, budget: std::time::Duration, op: F)
    where
        F: FnOnce() + Send + 'static,
    {
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            op();
            let _ = done_tx.send(());
        });
        done_rx
            .recv_timeout(budget)
            .unwrap_or_else(|_| panic!("'{label}' did not finish within {budget:?} (hang)"));
    }

    #[test]
    fn pump_construct_and_drop_does_not_hang() {
        // 5 s is ~20× the POLL_INTERVAL, plenty of headroom for SDK
        // construction + the async worker setup + the join cycle. Was
        // never returning under the old design.
        run_with_deadline(
            "EventPump::spawn + drop",
            std::time::Duration::from_secs(5),
            || {
                let (pump, _rx) = EventPump::spawn(fake_inputs_one_speaker()).expect("spawn ok");
                drop(pump);
            },
        );
    }

    #[test]
    fn pump_with_topology_watch_constructs_and_drops() {
        // v0.5: when watch_topology is set, the pump also registers a
        // per-speaker GroupMembership watch. Verify that path constructs +
        // tears down cleanly (no hardware; the SDK only binds its local
        // callback port). Guards against a regression where the extra watch
        // registration deadlocks or panics on spawn/drop.
        let mut inputs = fake_inputs_one_speaker();
        inputs.watch_topology = true;
        run_with_deadline(
            "EventPump::spawn(topology) + drop",
            std::time::Duration::from_secs(5),
            move || {
                let (pump, _rx) = EventPump::spawn(inputs).expect("spawn ok");
                drop(pump);
            },
        );
    }

    #[test]
    fn pump_can_be_spawned_and_dropped_twice_in_sequence() {
        // Models the "rediscover" path: discover() builds a new wire,
        // which drops the previous EventPump and constructs a fresh
        // one. Under the prior deadlock design, the first drop would hang
        // and the second spawn never run. Both cycles now
        // complete promptly.
        run_with_deadline(
            "spawn/drop twice",
            std::time::Duration::from_secs(10),
            || {
                {
                    let (pump1, _rx1) =
                        EventPump::spawn(fake_inputs_one_speaker()).expect("first spawn ok");
                    drop(pump1);
                }
                {
                    let (pump2, _rx2) =
                        EventPump::spawn(fake_inputs_one_speaker()).expect("second spawn ok");
                    drop(pump2);
                }
            },
        );
    }
}
