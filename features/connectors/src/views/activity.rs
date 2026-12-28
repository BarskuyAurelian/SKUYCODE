use super::*;

pub(crate) fn activity<H: ConnectorsHost + 'static>(s: &H, p: &Pal) -> El {
    let state = s.connectors();
    let k = &kit(p);
    let busy = state.locked() || state.is_loading();
    let Some(data) = state.data.as_ref() else {
        return col().key("connectors-activity-empty").w_full().px(20.0).pb(16.0).child(
            if state.is_loading() {
                widgets::status_row(p, "connectors-activity-loading", "Loading connector activity…")
            } else {
                text("No connector data loaded yet.").font(BODY).color(p.muted).wrap().w_full()
            },
        );
    };
    let mut body = col().key("connectors-activity").w_full().px(20.0).pb(16.0).pt(2.0).gap(8.0);
    body = body.child(
        row()
            .w_full()
            .center_y()
            .gap(8.0)
            .child(
                col().grow(1.0).shrink().min_w(0.0).gap(3.0)
                    .child(text("Connector activity").font(HEADING).color(p.text))
                    .child(text("Newest first. Connects, checks, MCP actions and gated writes are recorded here.").font(SMALL).color(p.muted).wrap().w_full()),
            )
            .child(
                widgets::button("Clear activity", ButtonVariant::GhostMuted)
                    .disabled(busy || data.activity.is_empty())
                    .on_press(|s: &mut H, tx: &mut Tx| dispatch(s, Event::ClearActivity, tx))
                    .build(k)
                    .key("connectors-activity-clear"),
            ),
    );
    if data.activity.is_empty() {
        body = body.child(
            text("No connector activity yet.")
                .font(SMALL)
                .color(p.faint)
                .px(2.0)
                .py(8.0),
        );
        return body;
    }
    for (idx, entry) in data.activity.iter().enumerate() {
        body = body.child(activity_row(p, idx, entry));
    }
    body
}

fn activity_row(p: &Pal, idx: usize, entry: &ActivityEntry) -> El {
    let line = row()
        .key(format!("connectors-activity-line-{idx}"))
        .w_full()
        .center_y()
        .gap(8.0)
        .child(
            text(format!("{} · {}", entry.provider, entry.tool))
                .font(HEADING)
                .color(p.text)
                .shrink(),
        )
        .child(
            text(format!("{} · {}", entry.kind, if entry.ok { "ok" } else { "failed" }))
                .font(TINY)
                .color(if entry.ok { p.success } else { p.danger })
                .shrink(),
        )
        .child(spacer())
        .child(
            text(crate::model::format_timestamp(entry.at_ms))
                .font(TINY)
                .color(p.faint)
                .shrink(),
        );
    let mut card = col()
        .key(format!("connectors-activity-row-{idx}"))
        .w_full()
        .gap(2.0)
        .px(12.0)
        .py(8.0)
        .radius(8.0)
        .fill(p.layer2)
        .child(line);
    if !entry.detail.is_empty() {
        card = card.child(
            text(entry.detail.clone())
                .font(SMALL)
                .color(p.muted)
                .wrap()
                .w_full(),
        );
    }
    card
}

