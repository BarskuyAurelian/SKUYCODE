//! Body views for the three Connectors sections: Providers, Custom MCP and Activity.

use opencode_ui::palette::{Pal, kit};
use opencode_ui::widgets;
use rune::{El, Key, TextStyle, Tx, col, row, spacer, text};
use rune_kit::{ButtonVariant, Switch, TextInput};
use rune_theme_opencode::icons as ic;

use crate::model::{ActivityEntry, ProviderSummary, Snapshot, ToolSummary};
use crate::view::{BODY, HEADING, MONO, SMALL, TINY, status_mark};
use crate::{ConnectorsHost, Event, close, dispatch};

const DETAIL_TITLE: TextStyle = TextStyle::new(15.0, 600.0).lh(20.0).tracking(-0.15);

fn group_title(p: &Pal, title: &str, desc: &str) -> El {
    col()
        .w_full()
        .gap(3.0)
        .child(text(title.to_owned()).font(HEADING).color(p.text))
        .child(text(desc.to_owned()).font(SMALL).color(p.muted).wrap().w_full())
}

fn status_text(provider: &ProviderSummary) -> &'static str {
    if provider.connected { "connected" } else { "not connected" }
}

fn input_key_close<H: ConnectorsHost + 'static>(s: &mut H, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if ev.key == Key::Escape {
        close(s, tx);
        true
    } else {
        false
    }
}

pub(crate) fn providers<H: ConnectorsHost + 'static>(s: &H, p: &Pal) -> El {
    let state = s.connectors();
    let locked = state.locked();
    let busy = locked || state.is_loading();
    let Some(data) = state.data.as_ref() else {
        let body = if state.is_loading() {
            widgets::status_row(p, "connectors-providers-loading", "Loading connector accounts…")
        } else {
            text("No connector data loaded yet.")
                .font(BODY)
                .color(p.muted)
                .wrap()
                .w_full()
        };
        return col().key("connectors-providers-empty").w_full().px(20.0).pb(16.0).child(body);
    };

    let mut list = col().key("connectors-provider-list").w(240.0).shrink().gap(4.0);
    for provider in &data.providers {
        let active = state.selected == provider.id;
        let id = provider.id.clone();
        let account = if provider.connected && !provider.label.is_empty() {
            provider.label.clone()
        } else if provider.connected {
            "Connected".to_owned()
        } else {
            "Not connected".to_owned()
        };
        let mut item = row()
            .key(format!("connectors-provider-row-{}", provider.id))
            .role("button")
            .label(format!("{}, {}", provider.name, status_text(provider)))
            .w_full()
            .center_y()
            .gap(8.0)
            .px(10.0)
            .py(8.0)
            .radius(8.0)
            .hover(p.hover)
            .press(p.pressed)
            .disabled(locked)
            .child(status_mark(
                p,
                &format!("connectors-provider-dot-{}", provider.id),
                provider.connected,
                if provider.connected { p.success } else { p.faint },
            ))
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(1.0)
                    .child(text(provider.name.clone()).font(HEADING).color(p.text))
                    .child(text(account).font(TINY).color(p.muted).truncate()),
            )
            .on_press(move |s: &mut H, tx: &mut Tx| dispatch(s, Event::SelectProvider(id.clone()), tx));
        if active {
            item = item.fill(p.row_active);
        }
        list = list.child(item);
    }

    let detail = provider_detail::<H>(s, p, data, busy);
    row()
        .key("connectors-providers")
        .w_full()
        .px(20.0)
        .pb(16.0)
        .pt(2.0)
        .gap(16.0)
        .items_start()
        .child(list)
        .child(detail)
}

fn provider_detail<H: ConnectorsHost + 'static>(s: &H, p: &Pal, data: &Snapshot, busy: bool) -> El {
    let state = s.connectors();
    let k = &kit(p);
    let Some(provider) = state.selected_provider() else {
        return col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .child(text("Select a provider to configure it.").font(BODY).color(p.muted));
    };

    let mut panel = col()
        .key("connectors-provider-detail")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(12.0)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(text(provider.name.clone()).font(DETAIL_TITLE).color(p.text))
                .child(spacer())
                .child(
                    widgets::button("Setup guide", ButtonVariant::GhostMuted)
                        .icon(&ic::GLOBE)
                        .on_press({
                            let url = provider.help_url.clone();
                            move |s: &mut H, tx: &mut Tx| s.open_external_url(&url, tx)
                        })
                        .build(k)
                        .key(format!("connectors-help-{}", provider.id)),
                ),
        )
        .child(text(provider.description.clone()).font(BODY).color(p.muted).wrap().w_full())
        .child(connection_row::<H>(s, p, provider, busy));

    let auth = if provider.is_google() {
        google_auth::<H>(s, p, provider, data, busy)
    } else if provider.is_github() {
        github_auth::<H>(s, p, provider, data, busy)
    } else {
        token_auth::<H>(s, p, provider, busy)
    };
    panel = panel.child(auth);

    panel = panel.child(group_title(
        p,
        "Read tools",
        "Read tools run without asking while this account is connected. Turn off anything you do not want available.",
    ));
    if provider.read_tools.is_empty() {
        panel = panel.child(text("No read tools for this provider.").font(SMALL).color(p.faint));
    }
    for tool in &provider.read_tools {
        panel = panel.child(read_tool_row::<H>(s, p, provider, tool, busy));
    }

    panel = panel.child(group_title(
        p,
        "Write actions",
        "Write actions ask for approval by default. Turn on Always allow to let a tool run automatically; turn it off anytime.",
    ));
    if provider.write_tools.is_empty() {
        panel = panel.child(text("No write actions for this provider.").font(SMALL).color(p.faint));
    } else {
        let all_allowed = provider.write_tools.iter().all(|tool| tool.auto_allowed);
        let provider_id = provider.id.clone();
        let mut bulk = row()
            .key("connectors-write-bulk")
            .w_full()
            .center_y()
            .gap(8.0)
            .child(spacer())
            .child(
                widgets::button(
                    if all_allowed { "Require approval for all" } else { "Always allow all writes" },
                    ButtonVariant::GhostMuted,
                )
                .disabled(busy || !provider.connected)
                .on_press(move |s: &mut H, tx: &mut Tx| {
                    dispatch(
                        s,
                        Event::ToggleAllWriteAutoAllow {
                            provider: provider_id.clone(),
                            enabled: !all_allowed,
                        },
                        tx,
                    );
                })
                .build(&kit(p)),
            );
        if all_allowed {
            bulk = bulk.child(text("All writes run automatically.").font(TINY).color(p.warning));
        }
        panel = panel.child(bulk);
    }
    for tool in &provider.write_tools {
        panel = panel.child(write_tool_row::<H>(p, provider, tool, busy));
    }
    panel.key("connectors-provider-detail-card")
}

fn connection_row<H: ConnectorsHost + 'static>(_s: &H, p: &Pal, provider: &ProviderSummary, busy: bool) -> El {
    let k = &kit(p);
    let label = if provider.connected && !provider.label.is_empty() {
        format!("Connected as {}", provider.label)
    } else if provider.connected {
        "Connected".to_owned()
    } else {
        "Not connected".to_owned()
    };
    let mut actions = row().key("connectors-connection-actions").center_y().gap(6.0);
    if provider.connected {
        let id_check = provider.id.clone();
        let id_disc = provider.id.clone();
        actions = actions
            .child(
                widgets::button("Check access", ButtonVariant::GhostMuted)
                    .disabled(busy)
                    .on_press(move |s: &mut H, tx: &mut Tx| {
                        if s.connectors().selected == id_check {
                            dispatch(s, Event::Check, tx);
                        }
                    })
                    .build(k),
            )
            .child(
                widgets::button("Disconnect", ButtonVariant::Danger)
                    .disabled(busy)
                    .on_press(move |s: &mut H, tx: &mut Tx| {
                        if s.connectors().selected == id_disc {
                            dispatch(s, Event::Disconnect, tx);
                        }
                    })
                    .build(k),
            );
    }
    row()
        .key("connectors-connection")
        .w_full()
        .center_y()
        .gap(8.0)
        .px(12.0)
        .py(8.0)
        .radius(8.0)
        .fill(p.layer2)
        .child(status_mark(
            p,
            &format!("connectors-connection-dot-{}", provider.id),
            provider.connected,
            if provider.connected { p.success } else { p.faint },
        ))
        .child(text(label).font(SMALL).color(if provider.connected { p.text } else { p.muted }))
        .child(spacer())
        .child(actions)
}

fn google_auth<H: ConnectorsHost + 'static>(
    s: &H,
    p: &Pal,
    provider: &ProviderSummary,
    data: &Snapshot,
    busy: bool,
) -> El {
    let state = s.connectors();
    let k = &kit(p);
    let field = TextInput::new(&state.google_client_input)
        .placeholder("Paste Desktop OAuth client JSON")
        .label("Desktop OAuth client JSON")
        .description("Used for Gmail, Drive, Calendar, Sheets, Docs, Slides and YouTube. Saved in the OS keyring, never in state.json.")
        .spellcheck(false)
        .width(None)
        .height(26.0)
        .plain()
        .text_style(MONO)
        .disabled(busy)
        .on_edit_opt(|s: &mut H| Some(s.connectors_mut().google_client_input_mut()))
        .on_change(|s: &mut H, tx: &mut Tx| dispatch(s, Event::DraftEdited, tx))
        .on_key(input_key_close::<H>)
        .on_submit(|s: &mut H, tx: &mut Tx| dispatch(s, Event::GoogleSignIn, tx))
        .build(k)
        .key("connectors-google-client")
        .w_full();
    let configured_note = if data.google_client_configured {
        if data.google_client_id.is_empty() {
            "Google Desktop OAuth client is saved in the OS keyring.".to_owned()
        } else {
            format!("Google Desktop OAuth client saved (ID {}).", data.google_client_id)
        }
    } else {
        "No Google Desktop OAuth client saved yet. Create one in Google Cloud Console with Gmail, Drive, Calendar, Sheets, Docs, Slides and YouTube Data API v3 enabled.".to_owned()
    };
    let has_input = !state.google_client_input.text.trim().is_empty();
    let can_sign_in = !busy && (has_input || data.google_client_configured);
    col()
        .key(format!("connectors-auth-{}", provider.id))
        .w_full()
        .gap(8.0)
        .px(12.0)
        .py(10.0)
        .radius(8.0)
        .fill(p.layer2)
        .child(field)
        .child(text(configured_note).font(SMALL).color(p.muted).wrap().w_full())
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(text("Sign-in opens your browser and returns to a localhost callback.").font(TINY).color(p.faint).wrap())
                .child(spacer())
                .child(
                    widgets::button("Sign in with Google", ButtonVariant::Neutral)
                        .disabled(!can_sign_in)
                        .on_press(|s: &mut H, tx: &mut Tx| dispatch(s, Event::GoogleSignIn, tx))
                        .build(k)
                        .key("connectors-google-signin"),
                ),
        )
}

fn github_auth<H: ConnectorsHost + 'static>(
    s: &H,
    p: &Pal,
    provider: &ProviderSummary,
    data: &Snapshot,
    busy: bool,
) -> El {
    let state = s.connectors();
    let k = &kit(p);
    let field = TextInput::new(&state.token_input)
        .placeholder("ghp_… or github_pat_…")
        .label("Personal access token (optional when GitHub CLI is signed in)")
        .spellcheck(false)
        .width(None)
        .height(26.0)
        .plain()
        .text_style(MONO)
        .disabled(busy)
        .secure()
        .on_edit_opt(|s: &mut H| Some(s.connectors_mut().token_input_mut()))
        .on_change(|s: &mut H, tx: &mut Tx| dispatch(s, Event::DraftEdited, tx))
        .on_key(input_key_close::<H>)
        .on_submit(|s: &mut H, tx: &mut Tx| {
            if !s.connectors().token_input.text.trim().is_empty() {
                dispatch(s, Event::ConnectGithub, tx);
            }
        })
        .build(k)
        .key("connectors-github-token")
        .w_full();
    let has_token = !state.token_input.text.trim().is_empty();
    let cli_note = if data.github_cli_available {
        "GitHub CLI found. Use GitHub CLI to connect without pasting a token."
    } else {
        "GitHub CLI was not found beside SKUYCODE. Paste a personal access token instead."
    };
    col()
        .key(format!("connectors-auth-{}", provider.id))
        .w_full()
        .gap(8.0)
        .px(12.0)
        .py(10.0)
        .radius(8.0)
        .fill(p.layer2)
        .child(field)
        .child(text(cli_note).font(SMALL).color(p.muted).wrap().w_full())
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(
                    widgets::button("Use GitHub CLI", ButtonVariant::Neutral)
                        .disabled(busy || !data.github_cli_available)
                        .on_press(|s: &mut H, tx: &mut Tx| {
                            s.connectors_mut().token_input_mut().replace_text("");
                            dispatch(s, Event::ConnectGithub, tx);
                        })
                        .build(k)
                        .key("connectors-github-cli"),
                )
                .child(
                    widgets::button("Connect with token", ButtonVariant::Ghost)
                        .disabled(busy || !has_token)
                        .on_press(|s: &mut H, tx: &mut Tx| dispatch(s, Event::ConnectGithub, tx))
                        .build(k)
                        .key("connectors-github-token-connect"),
                ),
        )
}

fn token_auth<H: ConnectorsHost + 'static>(s: &H, p: &Pal, provider: &ProviderSummary, busy: bool) -> El {
    let state = s.connectors();
    let k = &kit(p);
    let hint = match provider.id.as_str() {
        "notion" => "ntn_… or secret_…",
        "linear" => "lin_api_…",
        "slack" => "xoxb-… or xoxp-…",
        "figma" => "figd_…",
        _ => "Paste API token",
    };
    let field = TextInput::new(&state.token_input)
        .placeholder(hint)
        .label("API token")
        .description("Saved in the OS keyring, never in state.json.")
        .spellcheck(false)
        .width(None)
        .height(26.0)
        .plain()
        .text_style(MONO)
        .disabled(busy)
        .secure()
        .on_edit_opt(|s: &mut H| Some(s.connectors_mut().token_input_mut()))
        .on_change(|s: &mut H, tx: &mut Tx| dispatch(s, Event::DraftEdited, tx))
        .on_key(input_key_close::<H>)
        .on_submit(|s: &mut H, tx: &mut Tx| dispatch(s, Event::ConnectToken, tx))
        .build(k)
        .key(format!("connectors-token-{}", provider.id))
        .w_full();
    let has_token = !state.token_input.text.trim().is_empty();
    col()
        .key(format!("connectors-auth-{}", provider.id))
        .w_full()
        .gap(8.0)
        .px(12.0)
        .py(10.0)
        .radius(8.0)
        .fill(p.layer2)
        .child(field)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(
                    widgets::button("Connect", ButtonVariant::Neutral)
                        .disabled(busy || !has_token)
                        .on_press(|s: &mut H, tx: &mut Tx| dispatch(s, Event::ConnectToken, tx))
                        .build(k)
                        .key(format!("connectors-token-connect-{}", provider.id)),
                ),
        )
}

fn read_tool_row<H: ConnectorsHost + 'static>(
    s: &H,
    p: &Pal,
    provider: &ProviderSummary,
    tool: &ToolSummary,
    busy: bool,
) -> El {
    let _ = s;
    let k = &kit(p);
    let disabled = busy || !provider.connected;
    let on = tool.enabled;
    let provider_id = provider.id.clone();
    let name = tool.name.clone();
    let switch = Switch::new(on)
        .web()
        .label(format!("Enable {}", tool.name))
        .hide_label()
        .disabled(disabled)
        .on_toggle_tx({
            let provider_id = provider_id.clone();
            let name = name.clone();
            move |s: &mut H, tx: &mut Tx| {
                dispatch(
                    s,
                    Event::ToggleReadTool {
                        provider: provider_id.clone(),
                        tool: name.clone(),
                        enabled: !on,
                    },
                    tx,
                );
            }
        })
        .build(k)
        .key(format!("connectors-read-switch-{}", tool.name));
    row()
        .key(format!("connectors-read-{}-{}", provider.id, tool.name))
        .w_full()
        .center_y()
        .gap(12.0)
        .px(2.0)
        .py(4.0)
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(text(tool.name.clone()).font(MONO).color(if provider.connected { p.text } else { p.muted }))
                .child(text(tool.description.clone()).font(SMALL).color(p.muted).wrap().w_full()),
        )
        .child(switch)
}

fn write_tool_row<H: ConnectorsHost + 'static>(
    p: &Pal,
    provider: &ProviderSummary,
    tool: &ToolSummary,
    busy: bool,
) -> El {
    let k = &kit(p);
    let disabled = busy || !provider.connected;
    let on = tool.auto_allowed;
    let provider_id = provider.id.clone();
    let name = tool.name.clone();
    let switch = Switch::new(on)
        .web()
        .label(format!("Always allow {}", tool.name))
        .hide_label()
        .disabled(disabled)
        .on_toggle_tx({
            let provider_id = provider_id.clone();
            let name = name.clone();
            move |s: &mut H, tx: &mut Tx| {
                dispatch(
                    s,
                    Event::ToggleWriteAutoAllow {
                        provider: provider_id.clone(),
                        tool: name.clone(),
                        enabled: !on,
                    },
                    tx,
                );
            }
        })
        .build(k)
        .key(format!("connectors-write-switch-{}", tool.name));
    row()
        .key(format!("connectors-write-{}", tool.name))
        .w_full()
        .center_y()
        .gap(12.0)
        .px(2.0)
        .py(4.0)
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(text(tool.name.clone()).font(MONO).color(if provider.connected { p.text } else { p.muted }))
                .child(text(tool.description.clone()).font(SMALL).color(p.faint).wrap().w_full()),
        )
        .child(
            text(if on { "Always allowed" } else { "Asks approval" })
                .font(TINY)
                .color(if on { p.warning } else { p.muted })
                .shrink(),
        )
        .child(switch)
}

mod activity;
mod mcp;

pub(crate) use activity::activity;
pub(crate) use mcp::custom_mcp;
