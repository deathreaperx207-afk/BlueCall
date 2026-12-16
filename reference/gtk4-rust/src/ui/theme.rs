//! The BlueCall design system: one AMOLED-black stylesheet shared by the
//! floating controller and the dialer.
//!
//! Palette and metrics are fixed here so both interfaces stay consistent.

/// Main background.
pub const BG: &str = "#000000";
/// Secondary surface (cards, rows).
pub const SURFACE: &str = "#101010";
/// Elevated surface (pressed keys, chips, menus).
pub const ELEVATED: &str = "#191919";
/// Primary text.
pub const TEXT: &str = "#FFFFFF";
/// Secondary text.
pub const TEXT_SECONDARY: &str = "#929292";
/// Call / answer accent.
pub const GREEN: &str = "#16C784";
/// Decline / end accent.
pub const RED: &str = "#E84C5B";

/// Collapsed pill size (logical pixels), without the shadow padding.
pub const PILL_WIDTH: i32 = 312;
pub const PILL_HEIGHT: i32 = 76;
/// Expanded phone-card size.
pub const CARD_WIDTH: i32 = 348;
pub const CARD_HEIGHT: i32 = 432;
/// Transparent space kept around the card for its shadow.
pub const SHADOW_PAD: i32 = 24;

/// Corner radius of the expanded card.
pub const CARD_RADIUS: i32 = 32;
/// Corner radius of the collapsed pill (fully rounded).
pub const PILL_RADIUS: i32 = 38;

/// The complete stylesheet.
pub fn css() -> String {
    format!(
        r#"
/* ---------- base ---------- */
window.blu-overlay {{
  background-color: transparent;
}}
window.blu-dialer {{
  background-color: {BG};
  border-radius: 18px;
}}
.blu-root {{
  font-family: "Inter", "Noto Sans", "Cantarell", "DejaVu Sans", sans-serif;
  color: {TEXT};
  font-size: 14px;
}}
.dim {{
  color: {TEXT_SECONDARY};
}}

/* ---------- floating card ---------- */
.call-card {{
  background-color: {BG};
  /* The hairline is drawn inside, so the card keeps its exact size. */
  box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.09),
    0 8px 28px rgba(0, 0, 0, 0.6), 0 2px 6px rgba(0, 0, 0, 0.45);
}}
.pane {{
  padding: 0;
}}

/* collapsed pill */
.pill {{
  padding: 0 16px;
}}
.pill-title {{
  font-size: 15px;
  font-weight: 600;
}}
.pill-status {{
  font-size: 12.5px;
  color: {TEXT_SECONDARY};
}}

/* expanded card */
.card-title {{
  font-size: 21px;
  font-weight: 600;
}}
.card-number {{
  font-size: 14px;
  color: {TEXT_SECONDARY};
}}
.card-status {{
  font-size: 14px;
  color: {TEXT_SECONDARY};
}}
.card-timer {{
  font-size: 30px;
  font-weight: 500;
}}
.timer-cell {{
  min-width: 19px;
}}
.timer-cell.separator {{
  min-width: 9px;
}}
.link-status {{
  font-size: 12px;
  color: {TEXT_SECONDARY};
}}
.pill-status.error,
.link-status.error {{
  color: #ff8f9a;
}}
.pill-status.warning,
.link-status.warning {{
  color: #ffd98a;
}}

/* ---------- buttons ---------- */
button.blu {{
  background-color: transparent;
  border: none;
  box-shadow: none;
  padding: 0;
  min-width: 0;
  min-height: 0;
  color: {TEXT};
  transition: background-color 120ms ease, opacity 120ms ease;
}}
button.blu:hover {{
  background-color: rgba(255, 255, 255, 0.06);
}}
button.blu:active {{
  background-color: rgba(255, 255, 255, 0.14);
}}
button.blu:disabled {{
  opacity: 0.35;
}}
button.blu.round {{
  border-radius: 999px;
  min-width: 44px;
  min-height: 44px;
}}
button.blu.round.small {{
  min-width: 38px;
  min-height: 38px;
}}
button.blu.round.control {{
  min-width: 56px;
  min-height: 56px;
}}
button.blu.round.large {{
  min-width: 64px;
  min-height: 64px;
}}
button.green {{
  background-color: {GREEN};
}}
button.green:hover {{
  background-color: #1bd693;
}}
button.green:active {{
  background-color: #12a871;
}}
button.red {{
  background-color: {RED};
}}
button.red:hover {{
  background-color: #f05a69;
}}
button.red:active {{
  background-color: #cf3f4d;
}}
button.surface {{
  background-color: {ELEVATED};
}}
button.surface:hover {{
  background-color: #232323;
}}
button.surface:active {{
  background-color: #2d2d2d;
}}
button.surface.on {{
  background-color: {TEXT};
  color: {BG};
}}
button.chip {{
  background-color: {SURFACE};
  border-radius: 999px;
  padding: 6px 14px;
  font-size: 13px;
  color: {TEXT_SECONDARY};
}}
button.chip.on {{
  background-color: {TEXT};
  color: {BG};
}}
.control-label {{
  font-size: 11.5px;
  color: {TEXT_SECONDARY};
}}

/* ---------- waiting call banner ---------- */
.waiting-banner {{
  background-color: {SURFACE};
  border-radius: 16px;
  padding: 8px 10px;
}}

/* ---------- avatar ---------- */
.avatar {{
  border-radius: 999px;
  background-color: {ELEVATED};
  color: {TEXT};
  font-weight: 600;
}}
.avatar image, .avatar picture {{
  border-radius: 999px;
}}
.avatar.tone0 {{ background-color: #27303f; }}
.avatar.tone1 {{ background-color: #3b2a33; }}
.avatar.tone2 {{ background-color: #2b3a30; }}
.avatar.tone3 {{ background-color: #3a3426; }}
.avatar.tone4 {{ background-color: #283a3c; }}
.avatar.tone5 {{ background-color: #352b42; }}
.avatar.s15 label {{ font-size: 15px; }}
.avatar.s19 label {{ font-size: 19px; }}
.avatar.s26 label {{ font-size: 26px; }}

/* ---------- dialer window ---------- */
.dialer-header {{
  padding: 10px 8px 6px 16px;
}}
.dialer-title {{
  font-size: 15px;
  font-weight: 600;
}}
.dialer-subtitle {{
  font-size: 12px;
  color: {TEXT_SECONDARY};
}}
.nav-bar {{
  background-color: {BG};
  border-top: 1px solid rgba(255, 255, 255, 0.07);
  padding: 6px 10px 8px 10px;
}}
.nav-tab {{
  border-radius: 14px;
  padding: 6px 18px;
  color: {TEXT_SECONDARY};
}}
.nav-tab.on {{
  color: {TEXT};
  background-color: {SURFACE};
}}
.section-title {{
  font-size: 12px;
  font-weight: 600;
  color: {TEXT_SECONDARY};
  padding: 14px 20px 6px 20px;
}}

/* keypad */
.dial-display {{
  font-size: 30px;
  font-weight: 500;
  padding: 6px 20px;
}}
.dial-hint {{
  font-size: 13px;
  color: {TEXT_SECONDARY};
}}
.keypad {{
  padding: 0 22px;
}}
button.blu.key {{
  border-radius: 999px;
  min-width: 68px;
  min-height: 56px;
  background-color: #141414;
  transition: background-color 110ms ease;
}}
button.blu.key:hover {{
  background-color: {ELEVATED};
}}
button.blu.key:active, button.blu.key.pressed {{
  background-color: #2a2a2a;
}}
.key-digit {{
  font-size: 23px;
  font-weight: 500;
}}
.key-letters {{
  font-size: 10px;
  color: {TEXT_SECONDARY};
}}
.call-button {{
  border-radius: 999px;
  min-width: 66px;
  min-height: 66px;
}}

/* lists */
list, listview, .list {{
  background-color: transparent;
  color: {TEXT};
}}
row.list-row,
listview.list > row {{
  background-color: transparent;
  color: {TEXT};
  padding: 0;
}}
row.list-row:hover,
listview.list > row:hover {{
  background-color: rgba(255, 255, 255, 0.04);
}}
listview.list > row:selected,
listview.list > row:active {{
  background-color: rgba(255, 255, 255, 0.08);
  color: {TEXT};
}}
.suggestion {{
  border-radius: 12px;
}}
.suggestion:hover {{
  background-color: rgba(255, 255, 255, 0.05);
}}
.row-title {{
  font-size: 15px;
  color: {TEXT};
}}
.row-sub {{
  font-size: 12.5px;
  color: {TEXT_SECONDARY};
}}
.section-header {{
  font-size: 12px;
  font-weight: 600;
  color: {TEXT_SECONDARY};
  padding: 12px 20px 4px 20px;
}}
.empty-state {{
  color: {TEXT_SECONDARY};
  padding: 28px 24px;
}}
.error-state {{
  color: #ff8a96;
  padding: 20px 24px;
}}

/* index bar */
.index-bar {{
  padding: 4px 6px;
}}
.index-letter {{
  font-size: 10px;
  color: {TEXT_SECONDARY};
  min-width: 14px;
}}

/* inputs */
entry.blu, searchentry.blu {{
  background-color: {SURFACE};
  border: none;
  border-radius: 14px;
  padding: 8px 14px;
  color: {TEXT};
  caret-color: {GREEN};
}}
entry.blu:focus, searchentry.blu:focus {{
  box-shadow: none;
  background-color: {ELEVATED};
}}
dropdown.blu > button {{
  background-color: {ELEVATED};
  background-image: none;
  border: none;
  box-shadow: none;
  border-radius: 12px;
  padding: 6px 12px;
  color: {TEXT};
}}
dropdown.blu > button:hover {{
  background-color: #232323;
}}
dropdown.blu popover > contents {{
  background-color: {ELEVATED};
  color: {TEXT};
  border-radius: 14px;
  border: 1px solid rgba(255, 255, 255, 0.08);
  padding: 4px;
}}
dropdown.blu popover listview {{
  background-color: transparent;
  color: {TEXT};
}}
dropdown.blu popover listview > row {{
  border-radius: 10px;
  padding: 6px 10px;
  color: {TEXT};
}}
dropdown.blu popover listview > row:hover,
dropdown.blu popover listview > row:selected {{
  background-color: rgba(255, 255, 255, 0.08);
}}
switch.blu {{
  background-color: #2a2a2a;
  background-image: none;
  border: none;
  box-shadow: none;
  border-radius: 999px;
}}
switch.blu:checked {{
  background-color: {GREEN};
}}
switch.blu > slider {{
  background-color: {TEXT};
  background-image: none;
  border: none;
  box-shadow: none;
  border-radius: 999px;
  min-width: 20px;
  min-height: 20px;
}}
spinbutton.blu {{
  background-color: {ELEVATED};
  background-image: none;
  border-radius: 12px;
  border: none;
  box-shadow: none;
  color: {TEXT};
  min-height: 34px;
}}
spinbutton.blu > text {{
  background-color: transparent;
  color: {TEXT};
  min-width: 34px;
  padding: 0 4px 0 12px;
}}
spinbutton.blu > button {{
  background-color: transparent;
  background-image: none;
  border: none;
  box-shadow: none;
  color: {TEXT_SECONDARY};
  min-width: 28px;
}}
spinbutton.blu > button:hover {{
  color: {TEXT};
  background-color: rgba(255, 255, 255, 0.07);
}}

/* settings */
.settings-row {{
  padding: 10px 20px;
}}
.settings-label {{
  font-size: 14.5px;
}}
.settings-value {{
  font-size: 13px;
  color: {TEXT_SECONDARY};
}}
.diagnostic-text {{
  font-family: "Noto Sans Mono", "DejaVu Sans Mono", monospace;
  font-size: 11.5px;
  padding: 12px;
  background-color: {SURFACE};
  border-radius: 12px;
}}

/* toast */
.toast {{
  background-color: {ELEVATED};
  border-radius: 14px;
  padding: 10px 16px;
  margin: 8px 14px;
}}
.toast.error {{
  background-color: #3a1519;
  color: #ffb3bb;
}}
.toast.warning {{
  background-color: #33290f;
  color: #ffe2a0;
}}

/* scrollbars */
scrollbar slider {{
  background-color: rgba(255, 255, 255, 0.18);
  border-radius: 999px;
  min-width: 4px;
  min-height: 28px;
}}
"#
    )
}
