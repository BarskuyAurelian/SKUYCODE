use super::*;

fn remote_buttons<H: ConnectorsHost + 'static>(
    p: &Pal,
    name: &str,
    installed: bool,
    busy: bool,
    key_prefix: &str,
) -> El {
    let k = &kit(p);
    let mut actions = row().center_y().gap(6.0);
    if installed {
        let auth_name = name.to_owned();
        let logout_name = name.to_owned();
        actions = actions
            .child(
                widgets::button("Sign in", ButtonVariant::GhostMuted)
                    .disabled(busy)
                    .on_press(move |s: &mut H, tx: &mut Tx| {
                        dispatch(s, Event::RemoteAuth { name: auth_name.clone() }, tx);
                    })
                    .build(k)
                    .key(format!("{key_prefix}-auth-{name}")),
            )
            .child(
                widgets::button("Sign out", ButtonVariant::GhostMuted)
                    .disabled(busy)
                    .on_press(move |s: &mut H, tx: &mut Tx| {
                        dispatch(s, Event::RemoteLogout { name: logout_name.clone() }, tx);
                    })
                    .build(k)
                    .key(format!("{key_prefix}-logout-{name}")),
            );
    }
    actions
}

pub(crate) fn custom_mcp<H: ConnectorsHost + 'static>(s: &H, p: &Pal) -> El {
    let state = s.connectors();
    let k = &kit(p);
    let busy = state.locked() || state.is_loading();
    let Some(data) = state.data.as_ref() else {
        return col().key("connectors-mcp-empty").w_full().px(20.0).pb(16.0).child(
            if state.is_loading() {
                widgets::status_row(p, "connectors-mcp-loading", "Loading MCP settings…")
            } else {
                text("No connector data loaded yet.").font(BODY).color(p.muted).wrap().w_full()
            },
        );
    };

    let mut body = col()
        .key("connectors-custom-mcp")
        .w_full()
        .px(20.0)
        .pb(16.0)
        .pt(2.0)
        .gap(10.0)
        .child(group_title(
            p,
            "Curated MCP servers",
            "Hosted MCP servers OpenCode can connect to. Adding one writes global MCP settings; Sign in starts the provider's auth flow.",
        ));

    for curated in &data.curated {
        let installed = data.remote.iter().any(|r| r.name == curated.id);
        let add_id = curated.id.clone();
        let add_url = curated.url.clone();
        let key_prefix = format!("connectors-curated-{}", curated.id);
        let mut trailing = remote_buttons::<H>(p, &curated.id, installed, busy, &key_prefix);
        if !installed {
            trailing = trailing.child(
                widgets::button("Add", ButtonVariant::Ghost)
                    .disabled(busy)
                    .on_press(move |s: &mut H, tx: &mut Tx| {
                        dispatch(s, Event::AddCurated { id: add_id.clone(), url: add_url.clone() }, tx);
                    })
                    .build(k)
                    .key(format!("{key_prefix}-add")),
            );
        }
        body = body.child(
            row()
                .key(format!("connectors-curated-row-{}", curated.id))
                .w_full()
                .center_y()
                .gap(10.0)
                .px(12.0)
                .py(8.0)
                .radius(8.0)
                .fill(p.layer2)
                .child(status_mark(
                    p,
                    &format!("connectors-curated-dot-{}", curated.id),
                    installed,
                    if installed { p.success } else { p.faint },
                ))
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(curated.name.clone()).font(HEADING).color(p.text))
                        .child(text(curated.url.clone()).font(MONO).color(p.faint).truncate()),
                )
                .child(trailing),
        );
    }

    body = body.child(group_title(
        p,
        "Your remote MCP servers",
        "Custom HTTPS MCP servers you have added. Sign in opens the provider's OAuth flow through OpenCode.",
    ));
    let mut custom_count = 0usize;
    for remote in &data.remote {
        if data.curated.iter().any(|c| c.id == remote.name) {
            continue;
        }
        custom_count += 1;
        let key_prefix = format!("connectors-remote-{}", remote.name);
        let trailing = remote_buttons::<H>(p, &remote.name, true, busy, &key_prefix);
        body = body.child(
            row()
                .key(format!("connectors-remote-row-{}", remote.name))
                .w_full()
                .center_y()
                .gap(10.0)
                .px(12.0)
                .py(8.0)
                .radius(8.0)
                .fill(p.layer2)
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(remote.name.clone()).font(HEADING).color(p.text))
                        .child(text(remote.url.clone()).font(MONO).color(p.faint).truncate()),
                )
                .child(trailing),
        );
    }
    if custom_count == 0 {
        body = body.child(text("No custom servers added yet.").font(SMALL).color(p.faint).px(2.0));
    }

    let name_input = TextInput::new(&state.remote_name_input)
        .placeholder("custom_myserver")
        .label("Server name")
        .description("Saved as custom_<name> when you omit the prefix. Letters, numbers, underscores and hyphens only.")
        .spellcheck(false)
        .width(None)
        .height(26.0)
        .plain()
        .text_style(MONO)
        .disabled(busy)
        .on_edit_opt(|s: &mut H| Some(s.connectors_mut().remote_name_input_mut()))
        .on_change(|s: &mut H, tx: &mut Tx| dispatch(s, Event::DraftEdited, tx))
        .on_key(input_key_close::<H>)
        .build(k)
        .key("connectors-remote-name")
        .w_full();
    let url_input = TextInput::new(&state.remote_url_input)
        .placeholder("https://mcp.example.com/mcp")
        .label("HTTPS endpoint")
        .description("Public HTTPS URL without credentials, query string or fragment.")
        .spellcheck(false)
        .width(None)
        .height(26.0)
        .plain()
        .text_style(MONO)
        .disabled(busy)
        .on_edit_opt(|s: &mut H| Some(s.connectors_mut().remote_url_input_mut()))
        .on_change(|s: &mut H, tx: &mut Tx| dispatch(s, Event::DraftEdited, tx))
        .on_key(input_key_close::<H>)
        .on_submit(|s: &mut H, tx: &mut Tx| dispatch(s, Event::AddRemote, tx))
        .build(k)
        .key("connectors-remote-url")
        .w_full();
    body = body.child(
        col()
            .key("connectors-remote-add")
            .w_full()
            .gap(8.0)
            .px(12.0)
            .py(10.0)
            .radius(8.0)
            .fill(p.layer2)
            .child(text("Add a custom HTTPS MCP server").font(HEADING).color(p.text))
            .child(name_input)
            .child(url_input)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .child(spacer())
                    .child(
                        widgets::button("Add server", ButtonVariant::Neutral)
                            .disabled(busy)
                            .on_press(|s: &mut H, tx: &mut Tx| dispatch(s, Event::AddRemote, tx))
                            .build(k)
                            .key("connectors-remote-add-button"),
                    ),
            ),
    );

    let status_text = if data.mcp_status.trim().is_empty() {
        "No MCP servers reported by OpenCode yet.".to_owned()
    } else {
        data.mcp_status.clone()
    };
    body = body
        .child(group_title(
            p,
            "OpenCode MCP status",
            "Output of the bundled OpenCode CLI mcp list command.",
        ))
        .child(
            col()
                .key("connectors-mcp-status")
                .w_full()
                .px(12.0)
                .py(10.0)
                .radius(8.0)
                .fill(p.layer2)
                .child(text(status_text).font(MONO).color(p.muted).wrap_anywhere().w_full()),
        );
    body
}

