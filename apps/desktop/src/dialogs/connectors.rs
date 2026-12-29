//! Desktop host adapter for `opencode-feature-connectors` (`features/connectors`).
//!
//! The feature crate owns the explicit modal state machine and view. This adapter owns the
//! background worker thread (OS keyring, OAuth loopback callback, HTTP checks and the bundled
//! OpenCode CLI calls) and converts `skuycode-connect` snapshots into plain feature data.

#![forbid(unsafe_code)]

pub use opencode_feature_connectors::*;

use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Once, OnceLock};
use std::time::{Duration, Instant};

use opencode_kernel::{
    AppOverlays, CommandEntry, Feature, KernelBuilder, OverlayRegistration, Slot,
};
use opencode_ui::{
    dialog::DialogSize,
    palette::kit,
    widgets::{self, DialogKind, Fit},
};
use rune::{El, Key, KeyEvent, TextStyle, Tx, Waker, col, row, spacer, text};
use rune_kit::ButtonVariant;
use skuycode_connect::actions as connect_actions;
use skuycode_connect::approval::{ApprovalDecision, ApprovalRequest};

use crate::App;
use crate::pickers::PickerHost as _;

pub(crate) static CONNECTORS: Slot<Connectors> = Slot::new();
static WORKER: Slot<Worker> = Slot::new();
static APPROVAL_UI: Slot<ApprovalUi> = Slot::new();

const APPROVAL_OVERLAY_ID: &str = "dialog.connectors.approval";
const APPROVAL_DECISION_TIMEOUT: Duration = Duration::from_secs(115);
static APPROVAL_BROKER: OnceLock<ApprovalBroker> = OnceLock::new();

const APPROVAL_TITLE: TextStyle = TextStyle::new(17.0, 600.0).lh(23.0).tracking(-0.2);
const APPROVAL_BODY: TextStyle = TextStyle::new(12.5, 440.0).lh(18.0);
const APPROVAL_SMALL: TextStyle = TextStyle::new(11.0, 440.0).lh(15.0);
const APPROVAL_MONO: TextStyle = TextStyle::new(11.0, 440.0).mono().lh(16.0);

#[derive(Default)]
struct Worker {
    current: Option<ActiveWorker>,
}

struct ActiveWorker {
    seq: u64,
    rx: Receiver<Msg>,
}

enum Msg {
    Reply { seq: u64, reply: Box<Reply> },
    Failed { seq: u64, message: String },
}

fn wake(waker: &Option<Waker>) {
    if let Some(waker) = waker {
        waker();
    }
}

fn send(tx: &mpsc::Sender<Msg>, waker: &Option<Waker>, msg: Msg) {
    drop(tx.send(msg));
    wake(waker);
}

fn convert_tool(tool: skuycode_connect::providers::ToolSummary) -> ToolSummary {
    ToolSummary {
        name: tool.name,
        description: tool.description,
        enabled: tool.enabled,
        auto_allowed: tool.auto_allowed,
        kind: tool.kind,
    }
}

fn convert_snapshot(snapshot: skuycode_connect::ConnectorsSnapshot) -> Snapshot {
    Snapshot {
        version: snapshot.version,
        state_file: snapshot.state_file,
        providers: snapshot
            .providers
            .into_iter()
            .map(|provider| ProviderSummary {
                id: provider.id,
                name: provider.name,
                description: provider.description,
                auth: provider.auth,
                help_url: provider.help_url,
                connected: provider.connected,
                label: provider.label,
                read_tools: provider.read_tools.into_iter().map(convert_tool).collect(),
                write_tools: provider.write_tools.into_iter().map(convert_tool).collect(),
            })
            .collect(),
        remote: snapshot
            .remote
            .into_iter()
            .map(|remote| RemoteSummary { name: remote.name, url: remote.url })
            .collect(),
        curated: snapshot
            .curated
            .into_iter()
            .map(|curated| CuratedMcp { id: curated.id, name: curated.name, url: curated.url })
            .collect(),
        activity: snapshot
            .activity
            .into_iter()
            .map(|entry| ActivityEntry {
                at_ms: entry.at_ms,
                provider: entry.provider,
                tool: entry.tool,
                kind: entry.kind,
                ok: entry.ok,
                detail: entry.detail,
            })
            .collect(),
        google_client_configured: snapshot.google_client_configured,
        google_client_id: snapshot.google_client_id,
        migrated_from_legacy: snapshot.migrated_from_legacy,
        mcp_status: snapshot.mcp_status,
        github_cli_available: snapshot.github_cli_available,
        approval_broker: snapshot.approval_broker,
    }
}

fn fresh_snapshot() -> Option<Snapshot> {
    skuycode_connect::state::snapshot().ok().map(convert_snapshot)
}

fn run_action(seq: u64, action: Action, tx: mpsc::Sender<Msg>, waker: Option<Waker>) {
    if let Action::LoadSnapshot = action {
        let reply = match fresh_snapshot() {
            Some(data) => Reply::Done { data: Some(data), notice: String::new() },
            None => Reply::Failed { data: None, message: "Could not read connector state.".to_owned() },
        };
        send(&tx, &waker, Msg::Reply { seq, reply: Box::new(reply) });
        return;
    }

    if let Action::GoogleSignIn { provider, client_json } = action {
        match connect_actions::google_begin(&provider, client_json.as_deref()) {
            Ok(pending) => {
                let url = pending.url.clone();
                send(&tx, &waker, Msg::Reply { seq, reply: Box::new(Reply::GoogleStarted { url }) });
                let result = connect_actions::google_finish(pending);
                let data = fresh_snapshot();
                let reply = match result {
                    Ok(()) => Reply::Done { data, notice: format!("Connected {provider} with Google.") },
                    Err(message) => Reply::Failed { data, message },
                };
                send(&tx, &waker, Msg::Reply { seq, reply: Box::new(reply) });
            }
            Err(message) => {
                let data = fresh_snapshot();
                send(&tx, &waker, Msg::Reply { seq, reply: Box::new(Reply::Failed { data, message }) });
            }
        }
        return;
    }

    let result: Result<String, String> = match action {
        Action::LoadSnapshot => unreachable!(),
        Action::GoogleSignIn { .. } => unreachable!(),
        Action::ConnectGithub { token } => connect_actions::connect_github(token.as_deref())
            .map(|login| if login.is_empty() { "Connected GitHub.".to_owned() } else { format!("Connected GitHub as {login}.") }),
        Action::ConnectToken { provider, token } => connect_actions::connect_token(&provider, &token)
            .map(|_| format!("Connected {provider}.")),
        Action::Disconnect { provider } => connect_actions::disconnect(&provider)
            .map(|_| format!("Disconnected {provider}.")),
        Action::SetReadTool { provider, tool, enabled } => connect_actions::set_read_tool(&provider, &tool, enabled)
            .map(|_| format!("{} {tool}.", if enabled { "Enabled" } else { "Disabled" })),
        Action::SetWriteAutoAllow { provider, tool, enabled } => {
            connect_actions::set_write_auto_allow(&provider, &tool, enabled).map(|_| {
                if enabled {
                    format!("Always allow enabled for {tool}.")
                } else {
                    format!("{tool} now asks for approval.")
                }
            })
        }
        Action::SetAllWriteAutoAllow { provider, enabled } => {
            connect_actions::set_all_writes_auto_allow(&provider, enabled).map(|_| {
                if enabled {
                    "All write actions now run automatically.".to_owned()
                } else {
                    "All write actions now ask for approval.".to_owned()
                }
            })
        }
        Action::Check { provider } => connect_actions::check(&provider)
            .map(|_| format!("Access verified for {provider}.")),
        Action::ClearActivity => connect_actions::clear_activity()
            .map(|_| "Activity cleared.".to_owned()),
        Action::RemoteAdd { name, url } => connect_actions::remote_add(&name, &url)
            .map(|_| format!("Added {name}.")),
        Action::RemoteAuth { name } => connect_actions::remote_auth(&name),
        Action::RemoteLogout { name } => connect_actions::remote_logout(&name),
    };
    let data = fresh_snapshot();
    let reply = match result {
        Ok(notice) => Reply::Done { data, notice },
        Err(message) => Reply::Failed { data, message },
    };
    send(&tx, &waker, Msg::Reply { seq, reply: Box::new(reply) });
}

impl ConnectorsHost for App {
    crate::kernel::impl_app_slot_methods! {
        CONNECTORS => get: connectors, mut: connectors_mut -> Connectors;
    }

    fn spawn_action(&mut self, seq: u64, action: Action) {
        let (ev_tx, rx) = mpsc::channel::<Msg>();
        let waker = (*self.waker).clone();
        let work_waker = waker.clone();
        let spawned = std::thread::Builder::new()
            .name("skuycode-connectors".into())
            .spawn(move || run_action(seq, action, ev_tx, work_waker));
        let worker = self.kernel.slots.get_mut(&WORKER);
        match spawned {
            Ok(_) => worker.current = Some(ActiveWorker { seq, rx }),
            Err(_) => {
                let (failed_tx, failed_rx) = mpsc::channel();
                drop(failed_tx.send(Msg::Failed {
                    seq,
                    message: "Could not start the connector worker.".to_owned(),
                }));
                worker.current = Some(ActiveWorker { seq, rx: failed_rx });
                wake(&waker);
            }
        }
    }

    fn before_open(&mut self) {
        self.close_picker(false);
        self.composer_ext.pickers.close_manage();
        self.composer.focused = false;
    }

    fn after_close(&mut self, tx: &mut Tx) {
        if crate::auto_focus_composer(tx) && self.has_composer() && !self.settings_open() {
            self.composer.focused = true;
        }
    }

    fn open_external_url(&mut self, url: &str, tx: &mut Tx) {
        crate::open_in::open_external(tx, url);
    }
}

enum Taken {
    Idle,
    Empty,
    Gone(u64),
    Message(u64, Msg),
}

fn poll(s: &mut App, _now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    loop {
        let taken = {
            let worker = s.kernel.slots.get(&WORKER);
            match worker.current.as_ref() {
                None => Taken::Idle,
                Some(active) => match active.rx.try_recv() {
                    Ok(msg) => Taken::Message(active.seq, msg),
                    Err(TryRecvError::Empty) => Taken::Empty,
                    Err(TryRecvError::Disconnected) => Taken::Gone(active.seq),
                },
            }
        };
        match taken {
            Taken::Idle | Taken::Empty => break,
            Taken::Gone(seq) => {
                s.kernel.slots.get_mut(&WORKER).current = None;
                worker_gone(s, seq, tx);
                changed = true;
            }
            Taken::Message(seq, Msg::Failed { seq: msg_seq, message }) => {
                if seq == msg_seq {
                    s.kernel.slots.get_mut(&WORKER).current = None;
                }
                worker_failed(s, msg_seq, message, tx);
                changed = true;
            }
            Taken::Message(seq, Msg::Reply { seq: msg_seq, reply: worker_reply }) => {
                let final_reply = !matches!(worker_reply.as_ref(), Reply::GoogleStarted { .. });
                if seq == msg_seq && final_reply {
                    s.kernel.slots.get_mut(&WORKER).current = None;
                }
                reply(s, msg_seq, *worker_reply, tx);
                changed = true;
            }
        }
    }
    changed
}

#[derive(Default)]
struct ApprovalUi {
    registered: bool,
    request: Option<ApprovalRequest>,
}

struct ApprovalBroker {
    pending: Mutex<VecDeque<Arc<PendingApproval>>>,
    waker: Mutex<Option<Waker>>,
}

struct PendingApproval {
    request: ApprovalRequest,
    decision: Arc<(Mutex<Option<ApprovalDecision>>, Condvar)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ApprovalChoice {
    Deny,
    AllowOnce,
    AlwaysAllow,
}

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn approval_broker() -> &'static ApprovalBroker {
    APPROVAL_BROKER.get_or_init(|| ApprovalBroker {
        pending: Mutex::new(VecDeque::new()),
        waker: Mutex::new(None),
    })
}

fn wake_approval_ui(broker: &ApprovalBroker) {
    let waker = lock_unpoisoned(&broker.waker).clone();
    if let Some(waker) = waker {
        waker();
    }
}

fn request_auto_allowed(request: &ApprovalRequest) -> bool {
    if request.provider_id.is_empty() {
        return false;
    }
    skuycode_connect::state::StateV2::load()
        .map(|state| state.write_tool_auto_allowed(&request.provider_id, &request.tool))
        .unwrap_or(false)
}

fn handle_approval_request(request: ApprovalRequest) -> Result<ApprovalDecision, String> {
    if request_auto_allowed(&request) {
        return Ok(ApprovalDecision::allow(request.id));
    }
    let broker = approval_broker();
    let id = request.id.clone();
    let provider_id = request.provider_id.clone();
    let tool = request.tool.clone();
    let decision = Arc::new((Mutex::new(None), Condvar::new()));
    let entry = Arc::new(PendingApproval {
        request,
        decision: decision.clone(),
    });
    lock_unpoisoned(&broker.pending).push_back(entry);
    if !provider_id.is_empty()
        && skuycode_connect::state::StateV2::load()
            .map(|state| state.write_tool_auto_allowed(&provider_id, &tool))
            .unwrap_or(false)
    {
        let removed = {
            let mut queue = lock_unpoisoned(&broker.pending);
            queue
                .iter()
                .position(|entry| entry.request.id == id)
                .and_then(|pos| queue.remove(pos))
                .is_some()
        };
        if removed {
            wake_approval_ui(broker);
            return Ok(ApprovalDecision::allow(id));
        }
    }
    wake_approval_ui(broker);

    let (lock, ready) = &*decision;
    let mut slot = lock_unpoisoned(lock);
    let deadline = Instant::now() + APPROVAL_DECISION_TIMEOUT;
    loop {
        if let Some(decision) = slot.take() {
            return Ok(decision);
        }
        let now = Instant::now();
        if now >= deadline {
            let mut queue = lock_unpoisoned(&broker.pending);
            if let Some(pos) = queue.iter().position(|entry| entry.request.id == id) {
                queue.remove(pos);
            }
            drop(queue);
            drop(slot);
            wake_approval_ui(broker);
            return Ok(ApprovalDecision::deny(id, "Approval timed out."));
        }
        let wait = (deadline - now).min(Duration::from_millis(500));
        let (guard, _) = ready
            .wait_timeout(slot, wait)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        slot = guard;
    }
}

pub(crate) fn start_approval_broker() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        drop(skuycode_connect::broker::start(handle_approval_request));
    });
}

fn complete_approval(entry: &PendingApproval, decision: ApprovalDecision) {
    let (lock, ready) = &*entry.decision;
    let mut slot = lock_unpoisoned(lock);
    if slot.is_none() {
        *slot = Some(decision);
    }
    ready.notify_all();
}

fn resolve_approval(s: &mut App, choice: ApprovalChoice, tx: &mut Tx) {
    let broker = approval_broker();
    let shown_id = {
        let ui = s.kernel.slots.get(&APPROVAL_UI);
        ui.request.as_ref().map(|request| request.id.clone())
    };
    if let Some(id) = shown_id {
        let entry = {
            let mut queue = lock_unpoisoned(&broker.pending);
            let pos = queue.iter().position(|entry| entry.request.id == id);
            pos.and_then(|pos| queue.remove(pos))
        };
        if let Some(entry) = entry {
            match choice {
                ApprovalChoice::Deny => complete_approval(
                    &entry,
                    ApprovalDecision::deny(entry.request.id.clone(), "Denied in SKUYCODE."),
                ),
                ApprovalChoice::AllowOnce => {
                    complete_approval(&entry, ApprovalDecision::allow(entry.request.id.clone()));
                }
                ApprovalChoice::AlwaysAllow => {
                    let provider_id = entry.request.provider_id.clone();
                    let tool = entry.request.tool.clone();
                    let saved = if provider_id.is_empty() {
                        Err("Unknown provider.".to_owned())
                    } else {
                        connect_actions::set_write_auto_allow(&provider_id, &tool, true)
                    };
                    match saved {
                        Ok(_) => {
                            complete_approval(&entry, ApprovalDecision::allow(entry.request.id.clone()));
                            let matching = {
                                let mut queue = lock_unpoisoned(&broker.pending);
                                let mut matched = Vec::new();
                                let mut keep = VecDeque::new();
                                while let Some(pending) = queue.pop_front() {
                                    if pending.request.provider_id == provider_id && pending.request.tool == tool {
                                        matched.push(pending);
                                    } else {
                                        keep.push_back(pending);
                                    }
                                }
                                *queue = keep;
                                matched
                            };
                            for pending in matching {
                                complete_approval(&pending, ApprovalDecision::allow(pending.request.id.clone()));
                            }
                        }
                        Err(reason) => complete_approval(&entry, ApprovalDecision::deny(entry.request.id.clone(), reason)),
                    }
                }
            }
        }
    }
    let was_registered = {
        let ui = s.kernel.slots.get_mut(&APPROVAL_UI);
        let was = ui.registered;
        ui.registered = false;
        ui.request = None;
        was
    };
    if was_registered {
        AppOverlays::on_overlay_closed(s, APPROVAL_OVERLAY_ID);
    }
    tx.animated();
}

fn poll_approval(s: &mut App, _now: f64, tx: &mut Tx) -> bool {
    let broker = approval_broker();
    {
        let mut waker = lock_unpoisoned(&broker.waker);
        *waker = (*s.waker).clone();
    }
    let front = lock_unpoisoned(&broker.pending).front().cloned();
    let next_id = front.as_ref().map(|entry| entry.request.id.clone());
    let (registered, shown_id) = {
        let ui = s.kernel.slots.get(&APPROVAL_UI);
        (ui.registered, ui.request.as_ref().map(|request| request.id.clone()))
    };
    if registered && shown_id == next_id {
        return false;
    }
    if let Some(entry) = front {
        {
            let ui = s.kernel.slots.get_mut(&APPROVAL_UI);
            ui.registered = true;
            ui.request = Some(entry.request.clone());
        }
        if !registered {
            AppOverlays::on_overlay_opened(s, APPROVAL_OVERLAY_ID, None);
        }
        tx.animated();
        return true;
    }
    if registered {
        let ui = s.kernel.slots.get_mut(&APPROVAL_UI);
        ui.registered = false;
        ui.request = None;
        AppOverlays::on_overlay_closed(s, APPROVAL_OVERLAY_ID);
        tx.animated();
        return true;
    }
    false
}

fn approval_layer(s: &App, cx: &rune::Cx<App>) -> Vec<El> {
    let ui = s.kernel.slots.get(&APPROVAL_UI);
    if !ui.registered {
        return Vec::new();
    }
    let Some(request) = ui.request.as_ref() else {
        return Vec::new();
    };
    let p = &crate::palette::pal(s.dark(cx));
    let k = kit(p);
    let mut card = widgets::dialog_card(p, DialogKind::Form)
        .key("connectors-approval-card")
        .label_static("Approve connector action")
        .px(22.0)
        .pt(20.0)
        .pb(18.0)
        .gap(10.0)
        .child(text("Approve connector action").font(APPROVAL_TITLE).color(p.text))
        .child(
            text(format!("{} wants to run {}.", request.provider, request.tool))
                .font(APPROVAL_BODY)
                .color(p.muted)
                .wrap()
                .w_full(),
        )
        .child(text(request.summary.clone()).font(APPROVAL_BODY).color(p.text).wrap().w_full());
    if !request.fields.is_empty() {
        let mut fields = col()
            .key("connectors-approval-fields")
            .w_full()
            .gap(6.0)
            .px(12.0)
            .py(10.0)
            .radius(8.0)
            .fill(p.layer2);
        for field in &request.fields {
            let value = field.value.replace(['\r', '\n'], " ");
            fields = fields.child(
                col()
                    .w_full()
                    .gap(1.0)
                    .child(text(field.name.clone()).font(APPROVAL_SMALL).color(p.faint))
                    .child(text(value).font(APPROVAL_MONO).color(p.text).wrap().w_full()),
            );
        }
        card = card.child(fields);
    }
    card = card
        .child(
            text(format!(
                "Always allow runs future {} actions automatically. You can turn it off in Connectors.",
                request.tool
            ))
            .font(APPROVAL_SMALL)
            .color(p.faint)
            .wrap()
            .w_full(),
        )
        .child(
            row()
                .mt(4.0)
                .w_full()
                .center_y()
                .gap(8.0)
                .child(
                    widgets::button("Deny", ButtonVariant::Ghost)
                        .on_press(|s: &mut App, tx: &mut Tx| resolve_approval(s, ApprovalChoice::Deny, tx))
                        .build(&k)
                        .key("connectors-approval-deny"),
                )
                .child(spacer())
                .child(
                    widgets::button("Always allow", ButtonVariant::GhostMuted)
                        .on_press(|s: &mut App, tx: &mut Tx| resolve_approval(s, ApprovalChoice::AlwaysAllow, tx))
                        .build(&k)
                        .key("connectors-approval-always"),
                )
                .child(
                    widgets::button("Allow once", ButtonVariant::Contrast)
                        .on_press(|s: &mut App, tx: &mut Tx| resolve_approval(s, ApprovalChoice::AllowOnce, tx))
                        .build(&k)
                        .key("connectors-approval-allow")
                        .autofocus(),
                ),
        )
        .modal_tx(true, |s: &mut App, tx: &mut Tx| resolve_approval(s, ApprovalChoice::Deny, tx));
    let win = widgets::dialog_window(cx, s.effective_zoom());
    widgets::sized_modal(
        "connectors-approval",
        p,
        DialogSize::Normal,
        Fit::Content,
        win,
        card,
    )
}

fn approval_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.kernel.slots.get(&APPROVAL_UI).registered && ev.key == Key::Escape {
        resolve_approval(s, ApprovalChoice::Deny, tx);
        return true;
    }
    false
}

pub(crate) struct ConnectorsFeature;

impl Feature<App> for ConnectorsFeature {
    fn id(&self) -> &'static str {
        "feature.connectors"
    }

    fn register(&self, b: &mut KernelBuilder<App>) {
        b.register_slot(&CONNECTORS);
        b.register_slot(&WORKER);
        b.register_slot(&APPROVAL_UI);
        b.schedule(crate::tick::stage::INGEST_HYDRATE, "connectors.poll", poll);
        b.schedule(crate::tick::stage::INGEST_HYDRATE, "connectors.approval_poll", poll_approval);
        b.add_command(
            CommandEntry::<App>::new(
                "connectors.open",
                "Connectors",
                crate::commands::order::CONNECTORS,
                open,
            )
            .describe("Manage GitHub, Google, Notion, Linear, Slack, Figma, custom HTTPS MCP servers and connector activity")
            .section("skuycode"),
        );
        b.register_overlay(
            OverlayRegistration::<App>::new(OVERLAY_ID)
                .with_render(crate::overlays::layer::ELEVATED_DIALOG, |s, cx| {
                    let p = &crate::palette::pal(s.dark(cx));
                    layer(s, p, cx)
                })
                .with_key(key)
                .after_key(APPROVAL_OVERLAY_ID)
                .with_dismiss(close),
        );
        b.register_overlay(
            OverlayRegistration::<App>::new(APPROVAL_OVERLAY_ID)
                .with_render(crate::overlays::layer::ELEVATED_DIALOG, |s, cx| {
                    approval_layer(s, cx)
                })
                .above(OVERLAY_ID)
                .with_key(approval_key)
                .with_dismiss(|s, tx| resolve_approval(s, ApprovalChoice::Deny, tx)),
        );
    }
}
