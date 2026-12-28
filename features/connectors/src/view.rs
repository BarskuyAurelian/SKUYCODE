//! The native Connectors modal frame: `DialogSize::XLarge` fixed card with header, section tabs,
//! transient banner, scrollable body and status footer.

use opencode_ui::dialog::{self as dlg, DialogSize};
use opencode_ui::palette::{Elevate as _, Pal, kit};
use opencode_ui::scroller::{Bar, scroller};
use opencode_ui::widgets::{self, Fit};
use rune::{Color, Cx, El, TextStyle, Tx, col, row, rule, spacer, text};
use rune_kit::ButtonVariant;

use crate::{ConnectorsHost, Section, close, dispatch, views};

pub const TITLE: TextStyle = TextStyle::new(18.0, 600.0).lh(24.0).tracking(-0.3);
pub const HEADING: TextStyle = TextStyle::new(13.0, 560.0).lh(18.0).tracking(-0.08);
pub const BODY: TextStyle = TextStyle::new(12.5, 440.0).lh(18.0);
pub const SMALL: TextStyle = TextStyle::new(11.0, 440.0).lh(15.0);
pub const TINY: TextStyle = TextStyle::new(10.5, 440.0).lh(14.0);
pub const MONO: TextStyle = TextStyle::new(11.0, 440.0).mono().lh(16.0);

/// Builds the modal overlay layer; empty while the modal is closed.
pub fn layer<H: ConnectorsHost + 'static>(s: &H, p: &Pal, cx: &Cx<H>) -> Vec<El> {
    if !s.connectors().is_open() {
        return Vec::new();
    }
    let win = widgets::dialog_window(cx, s.zoom());
    let panel = card::<H>(s, p);
    widgets::sized_modal("connectors", p, DialogSize::XLarge, Fit::Fixed, win, panel)
}

fn card<H: ConnectorsHost + 'static>(s: &H, p: &Pal) -> El {
    let state = s.connectors();
    let k = &kit(p);
    let locked = state.locked();

    let mut title_row = row()
        .key("connectors-title-row")
        .w_full()
        .center_y()
        .gap(8.0)
        .child(text("Connectors").font(TITLE).color(p.text));
    if let Some(version) = state.data.as_ref().map(|d| d.version.as_str()).filter(|v| !v.is_empty()) {
        title_row = title_row.child(text(format!("SKUYCODE Connect {version}")).font(SMALL).color(p.faint));
    }
    let close_btn = dlg::dialog_close_button(p, "connectors-close")
        .on_press(|s: &mut H, tx: &mut Tx| close(s, tx));
    let header = row()
        .key("connectors-header")
        .w_full()
        .px(20.0)
        .pt(16.0)
        .pb(10.0)
        .center_y()
        .gap(8.0)
        .child(title_row.grow(1.0).shrink().min_w(0.0))
        .child(close_btn);

    let mut tabs = row()
        .key("connectors-tabs")
        .w_full()
        .px(20.0)
        .pb(10.0)
        .gap(6.0)
        .center_y();
    for section in Section::ALL {
        let active = state.section == section;
        let variant = if active { ButtonVariant::Neutral } else { ButtonVariant::GhostMuted };
        tabs = tabs.child(
            widgets::button(section.label(), variant)
                .disabled(locked)
                .on_press(move |s: &mut H, tx: &mut Tx| dispatch(s, crate::Event::Section(section), tx))
                .build(k)
                .key(format!("connectors-tab-{}", section.label())),
        );
    }

    let (banner, has_banner) = banner::<H>(s, p);
    let body = match state.section {
        Section::Providers => views::providers::<H>(s, p),
        Section::CustomMcp => views::custom_mcp::<H>(s, p),
        Section::Activity => views::activity::<H>(s, p),
    };
    let scroll = scroller("connectors-scroll").bar(Bar::MenuScroll).build::<H>(
        p,
        col().key("connectors-scroll-view").w_full().grow(1.0).shrink().min_h(0.0),
        body,
    );

    let mut inner = col()
        .key("connectors-inner")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .clip_rounded(12.0)
        .child(header)
        .child(tabs);
    if has_banner {
        inner = inner.child(banner);
    }
    inner = inner.child(scroll).child(footer::<H>(s, p));

    col()
        .key("connectors-card")
        .role("dialog")
        .label_static("Connectors")
        .radius(12.0)
        .fill(p.bg_base)
        .elevate(p.overlay)
        .w_full()
        .h_full()
        .gap(0.0)
        .modal_tx(true, |s: &mut H, tx: &mut Tx| close(s, tx))
        .child(inner)
}

fn banner<H: ConnectorsHost + 'static>(s: &H, p: &Pal) -> (El, bool) {
    let state = s.connectors();
    let mut any = false;
    let mut bar = col().key("connectors-banner").w_full().px(20.0).pb(8.0).gap(6.0);
    if let Some(label) = state.phase_label() {
        bar = bar.child(widgets::status_row(p, "connectors-phase", &label));
        any = true;
    }
    if let Some(error) = &state.error {
        bar = bar.child(
            text(error.clone())
                .key("connectors-error")
                .font(BODY)
                .color(p.danger)
                .wrap()
                .w_full(),
        );
        any = true;
    }
    if let Some(notice) = &state.notice {
        bar = bar.child(
            text(notice.clone())
                .key("connectors-notice")
                .font(BODY)
                .color(p.success)
                .wrap()
                .w_full(),
        );
        any = true;
    }
    (bar, any)
}

fn footer<H: ConnectorsHost + 'static>(s: &H, p: &Pal) -> El {
    let state = s.connectors();
    let data = state.data.as_ref();
    let broker = data.is_some_and(|d| d.approval_broker);
    let gh = data.is_some_and(|d| d.github_cli_available);
    let statuses = row()
        .key("connectors-footer-status")
        .w_full()
        .center_y()
        .gap(14.0)
        .child(status_line(
            p,
            "connectors-broker-dot",
            broker,
            if broker { "Approval broker active" } else { "Approval broker unavailable" },
            if broker { p.success } else { p.danger },
        ))
        .child(status_line(
            p,
            "connectors-gh-dot",
            gh,
            if gh { "GitHub CLI ready" } else { "GitHub CLI not found" },
            if gh { p.success } else { p.faint },
        ))
        .child(spacer())
        .child(
            widgets::button("Done", ButtonVariant::Contrast)
                .on_press(|s: &mut H, tx: &mut Tx| close(s, tx))
                .build(&kit(p))
                .key("connectors-done"),
        );
    let state_file = data.map(|d| d.state_file.clone()).unwrap_or_default();
    let path_line = if state_file.is_empty() { "State: not available".to_owned() } else { format!("State: {state_file}") };
    col()
        .key("connectors-footer")
        .w_full()
        .child(rule(0.5, p.border))
        .child(
            col()
                .w_full()
                .px(20.0)
                .pt(10.0)
                .pb(12.0)
                .gap(6.0)
                .child(statuses)
                .child(col().w_full().min_w(0.0).child(text(path_line).font(SMALL).color(p.faint).truncate())),
        )
}

fn status_line(p: &Pal, key: &str, ok: bool, label: &str, ink: Color) -> El {
    row()
        .key(format!("{key}-row"))
        .center_y()
        .gap(6.0)
        .child(status_mark(p, key, ok, ink))
        .child(text(label.to_owned()).font(SMALL).color(p.muted))
}

pub(crate) fn status_mark(p: &Pal, key: &str, filled: bool, ink: Color) -> El {
    let dot = el_dot(p, filled, ink);
    rune::el().key(key.to_owned()).size(12.0, 12.0).center().child(dot)
}

fn el_dot(_p: &Pal, filled: bool, ink: Color) -> El {
    let dot = rune::el().size(6.0, 6.0).radius(3.0);
    if filled { dot.fill(ink) } else { dot.border(1.0, ink) }
}
