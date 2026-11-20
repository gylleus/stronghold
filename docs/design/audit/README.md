# UI audit: the "before" screenshots

Faithful captures of Stronghold's main views as they look today, in dark and light, at Retina
scale, with a short list of the visible styling problems per view. The counts of one-off
styling in the code are in [styling-inventory.md](styling-inventory.md).

## Regenerating

```bash
cargo run --example ui_audit -- docs/design/audit            # every view, 2× (Retina)
cargo run --example ui_audit -- OUT_DIR --scale 1 --only hold
```

[`examples/ui_audit.rs`](../../../examples/ui_audit.rs) draws each view with the real pane code
on synthetic data through the offscreen wgpu renderer in `examples/support/headless.rs`. It
opens no window and doesn't start the app, pollers, Orca, the whip, Slack, or read the clan's
data. The data dir and settings file point into a temp dir, the user's name is fixed, and the
hold's hour is pinned to noon (`STRONGHOLD_HOUR`) so its daylight doesn't follow the clock. Every
path a pane displays is a fixed string (files it opens live in `/tmp/stronghold-ui-audit/`). Sizes
below are in points; at `--scale 2` the PNG is twice that in pixels.

Two runs give byte-identical PNGs except for `king-chat-*`, whose user bubble carries the
current time (HH:MM). The graveyard shows dates relative to today, so its dates move day by day.

**Not captured: `shell` (top bar and dock tabs).** The top bar is drawn by private methods of
`StrongholdApp` (`top_bar`/`top_bar_controls` in `src/app.rs`), and the dock's tab titles and
contents come from the app's private `TabViewer` (`src/app/panes.rs`). Neither can be drawn
without constructing the live app, which this phase rules out.

## Images

| View | Theme | Size (pt) | Image |
|---|---|---|---|
| hold | dark | 1280×800 | [hold-dark.png](hold-dark.png) |
| hold | light | 1280×800 | [hold-light.png](hold-light.png) |
| king-chat | dark | 560×820 | [king-chat-dark.png](king-chat-dark.png) |
| king-chat | light | 560×820 | [king-chat-light.png](king-chat-light.png) |
| attention (report cards) | dark | 480×740 | [attention-dark.png](attention-dark.png) |
| attention (report cards) | light | 480×740 | [attention-light.png](attention-light.png) |
| attention (Reports window) | dark | 640×720 | [attention-window-dark.png](attention-window-dark.png) |
| attention (Reports window) | light | 640×720 | [attention-window-light.png](attention-window-light.png) |
| terminal (prompt card) | dark | 560×820 | [terminal-prompt-dark.png](terminal-prompt-dark.png) |
| terminal (prompt card) | light | 560×820 | [terminal-prompt-light.png](terminal-prompt-light.png) |
| terminal (agent output) | dark | 560×820 | [terminal-output-dark.png](terminal-output-dark.png) |
| terminal (agent output) | light | 560×820 | [terminal-output-light.png](terminal-output-light.png) |
| notifications | dark | 420×720 | [notifications-dark.png](notifications-dark.png) |
| notifications | light | 420×720 | [notifications-light.png](notifications-light.png) |
| search (empty query) | dark | 760×620 | [search-dark.png](search-dark.png) |
| search (empty query) | light | 760×620 | [search-light.png](search-light.png) |
| search (results) | dark | 760×620 | [search-results-dark.png](search-results-dark.png) |
| search (results) | light | 760×620 | [search-results-light.png](search-results-light.png) |
| settings (General) | dark | 760×620 | [settings-general-dark.png](settings-general-dark.png) |
| settings (General) | light | 760×620 | [settings-general-light.png](settings-general-light.png) |
| settings (Notifications) | dark | 760×620 | [settings-notifications-dark.png](settings-notifications-dark.png) |
| settings (Notifications) | light | 760×620 | [settings-notifications-light.png](settings-notifications-light.png) |
| settings (Whip) | dark | 760×620 | [settings-whip-dark.png](settings-whip-dark.png) |
| settings (Whip) | light | 760×620 | [settings-whip-light.png](settings-whip-light.png) |
| graveyard | dark | 1100×720 | [graveyard-dark.png](graveyard-dark.png) |
| graveyard | light | 1100×720 | [graveyard-light.png](graveyard-light.png) |
| file-viewer | dark | 900×820 | [file-viewer-dark.png](file-viewer-dark.png) |
| file-viewer | light | 900×820 | [file-viewer-light.png](file-viewer-light.png) |
| sidebar | dark | 360×900 | [sidebar-dark.png](sidebar-dark.png) |
| sidebar | light | 360×900 | [sidebar-light.png](sidebar-light.png) |

## Problems seen, per view

### hold
- Four label styles in one scene: monospace pixel chips (`demo-app`, `3/8 · Revamp the checkout
  API`, `Treasury`), a proportional chip (`Throne room`), proportional white-on-dark name tags,
  and a smooth rounded "Resting area · 0" pill.
- The "Resting area" pill is the only element that follows the theme: in light it is a bright
  white pill over the dark pixel art.
- Name tags wrap to two rows for some dwarves ("Dvalin / Copperkey") and stay on one for others,
  so tag widths and heights vary across the row.
- The treasury counters are bare numbers ("0") with tiny icons at the right edge and no label.

### king-chat
- Header mixes a bare-text toggle ("Auto") with a filled button ("New chat"); status dot, state
  and model name sit on one line in three colors.
- Three text sizes in the transcript: small grey tool rows, larger body text, header.
- Expanded tool row: a 1px left rule plus full-bleed code blocks that run under the scrollbar
  (no right inset); the permission card's border also touches it.
- Inline code chips are square-cornered next to rounded bubbles, buttons and cards; the
  node-link chip (`term:w-tax`) is blue text on the same grey fill.
- List items have a full blank line between them; the bullets are tiny dots.
- The bubble timestamp ("16:11") is clipped at the right edge.
- Dark: user-bubble text is muted lavender on indigo, low contrast.
- Permission card: 2px orange border and orange title; its buttons are pills of a different
  radius than the card.
- "Send" sits under the input field, left-aligned, not beside it.

### attention (report cards and the Reports window)
- Each card is as wide as its content: four cards, four widths, none full-width.
- The dwarf's name is a button-like label with its own padding, so it is indented relative
  to "age 4m" and the body below it.
- One action row holds buttons of two heights ("Done" is taller than "Snooze 1 h", "Copy
  command", "Run in terminal").
- The report kind is a bare glyph before the name ("?", "!", "✓") in the text color; nothing
  else distinguishes a question from a blocker or a done report.
- "Start dwarf" sits beside the name in the todo card but wraps to its own row in report cards.
- Section titles ("For Karl to do", "Reports") are body-size text separated by a 1px rule.
- The disabled "Acknowledge older than 24 h" is barely visible in light.
- Window: the default 420 pt height shows one card and half of the next; it opens over the
  top-bar buttons, hiding their labels; its grey title band with a centered title and a
  collapse triangle matches no other surface.

### terminal
- Header: a filled teal "Open in Orca" (a color used nowhere else) beside grey "Review in Orca"
  and smaller square "…"/"×" buttons; the state pill "needs input" is amber on beige in light,
  low contrast.
- Tabs: the selected tab is a filled indigo pill, the other is bare text.
- Prompt card: option buttons with their descriptions as body text underneath, then a text
  field, "Send answer", "Chat about this", "Cancel"/"Open Screen", each on its own row with
  uneven gaps; the card is taller than the conversation above it.
- A large empty band separates the conversation from the card pinned at the bottom.
- 1px full-width rules under the tabs and above the card/input.
- Light: the "working…" spinner is a heavy black arc, darker than any text on the page.

### notifications
- Severity is encoded four times: tinted background, 4px left bar, icon, and a colored dot by
  the time.
- Unread items are tinted cards; read items are flat rows with no card, so the list switches
  layout halfway down.
- The expanded item adds an accent border, a 1px rule and a "Show agent" button on yet another
  fill.
- Report notices repeat the agent label as title and subtitle ("! Search v2 editor PR" /
  "Search v2 editor PR") and prefix the title with a glyph next to the icon.

### search
- The query field has a white 1px focus ring in dark and none in light.
- Dark: the secondary line of the highlighted row is grey on indigo, near-unreadable.
- Three row layouts: actions get an "action" tag chip, dwarves a status dot and two lines,
  Linear issues an identifier line over a larger grey title with no state.
- Section headers are small and sit tight against the row above.
- The key-hint footer wraps to two lines at the palette's width.

### settings
- egui's default window chrome: grey title band, centered title, resize grip.
- The selected section is an indigo pill only as wide as its label ("Whip" vs "Notifications").
- Checkboxes are drawn as circles, so they read as radio buttons; in light the circle is a faint
  grey with a thin check.
- Controls are as wide as their values: drag values "900 s", "4800 s" and "3" are three widths.
- Notifications: controls start at four different x positions ("Pop up from", "Play sounds
  from", the Info/Warn/Urgent combos, the volume slider); nothing lines up in columns.
- The section title ("Notifications", "Whip") is lighter than its subheadings ("Pop-ups",
  "Sounds"), inverting the hierarchy.
- Whip: the window's default height cuts the status line at the bottom mid-text, with no
  scroll cue; a label shows the raw enum name "NeedsInput".
- Disabled Save/Revert buttons share a row with the settings path in grey.

### graveyard
- List subtitles are cut with "…" at ~300 pt while half the detail pane is empty.
- The selected row is a solid indigo block with white text.
- The eulogy's first line gap is larger than the rest.
- Detail values are plain text, the PR URL included (no link style).

### file-viewer
- The toolbar takes three rows: title and Back/Pop out/Recent; path field and Open; Reload,
  Reveal, Open in default app and the Rendered/Source toggle.
- "Rendered" is a filled indigo pill, "Source" bare text (same toggle style as the terminal
  tabs).
- The table has a 1px border with rounded corners and zebra rows; the code block next to it
  has no border and a different radius.
- List items have the same full blank line between them as in the chat.

### sidebar
- The report list is capped at 260 pt: "Wrap up all done (1)" is cut in half where it ends,
  with no fade or visible scrollbar.
- Three indent levels of collapsing headers, each with a triangle and a 1px vertical guide.
- Repo rows carry a "+" pill and state counts as colored dots with tiny numbers.
- The run is a bordered card with a different radius from the report cards above.
- "Graveyard (10)" is a lone link-colored line between sections.
- The whip filter's selected "All 0" is a filled indigo pill next to bare "Live only 0".
- "Reports & attention" and "For Karl to do" are two stacked body-size headings.

## Across views
- One indigo fill marks selected tabs, selected list rows, section pills, toggles, highlights
  and user bubbles alike.
- Toggles come in three looks: filled pill vs bare text (tabs, Rendered/Source, sort, whip
  filter), circle checkboxes, and a circle switch ("Quiet mode").
- 1px rules separate nearly every section (79 `.separator()` calls; see the inventory).
- Cards, controls and pills size to their content, so edges rarely align.
- Secondary text is low-contrast in several places: dark user bubbles, dark search highlight,
  light checkboxes and disabled buttons, the light "needs input" pill.
