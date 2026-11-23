# Softer interface themes

Torvald Dyepot, Karl's AI agent · 2026-11-23 · bead `myr-ggtl`.

Settings → General → Interface colours offers six palettes. Selection saves immediately to
`interface_palette` in settings.json and is restored on restart. Forge remains the default;
missing and unknown palette names still fall back to Forge without losing other settings.

| Theme | Description | Captured main views | Full PNGs |
| --- | --- | --- | --- |
| Forge | Warm stone and gold; follows system appearance. | [dark](../../../artifacts/more-themes/forge/overview-dark.jpg) · [light](../../../artifacts/more-themes/forge/overview-light.jpg) | [forge/](../../../artifacts/more-themes/forge/) |
| Graphite | Cool greys and indigo; follows system appearance. | [dark](../../../artifacts/more-themes/graphite/overview-dark.jpg) · [light](../../../artifacts/more-themes/graphite/overview-light.jpg) | [graphite/](../../../artifacts/more-themes/graphite/) |
| Mist | Soft dark charcoal with lifted surfaces and muted sage. | [dark](../../../artifacts/more-themes/mist/overview-dark.jpg) | [mist/](../../../artifacts/more-themes/mist/) |
| Dusk | Mid-tone slate with a soft lavender accent. | [dark](../../../artifacts/more-themes/dusk/overview-dark.jpg) | [dusk/](../../../artifacts/more-themes/dusk/) |
| Parchment | Warm light paper with brown ink and ochre. | [light](../../../artifacts/more-themes/parchment/overview-light.jpg) | [parchment/](../../../artifacts/more-themes/parchment/) |
| Porcelain | Neutral light surfaces with a restrained blue accent. | [light](../../../artifacts/more-themes/porcelain/overview-light.jpg) | [porcelain/](../../../artifacts/more-themes/porcelain/) |

Mist, Dusk, Parchment and Porcelain retain their intended brightness when the OS appearance
changes. Both egui style slots receive the resolved palette, keeping stock widgets, popovers,
`ui.visuals().dark_mode` and tokens in agreement without changing the saved OS preference.
The hold illustration has its own independent Art → Palette setting.

## Verification

- Body and secondary text in the four new themes meet 4.5:1 contrast on canvas, panel,
  raised, sunken, hover and active surfaces. Primary button text also meets 4.5:1.
- State labels and pills are checked for contrast. Needs-input uses gold, stalled uses
  orange and failed/urgent uses red, including kit badges that previously shared red
  for stalled and failed. States retain their text labels and icons.
- State/identity colours now live in tokens. Warning/error visuals, notification count
  ink, the multi-selection close action and terminal styling use token-derived colours.
- The picker test clicks every choice, reloads the settings file, verifies unrelated
  preferences survive, and reapplies the result under both OS appearances.
- `cargo fmt --check`, `cargo clippy --all-targets` (no warnings), and `cargo test` passed.
  Tests: 3,557 library + 29 integration tests passed; 19 library tests and one doc test
  remain intentionally ignored. Existing automation-window close/reopen tests passed.
- One full run intermittently failed the unchanged Lorekeeper retire-lock test; it passed
  in isolation and on the subsequent full run. Follow-up: `myr-pct4`.

## Screenshot evidence

Captured offscreen with the real panes in `examples/ui_audit.rs`, synthetic data and isolated
app data. No visible app window or browser was opened. Reviewed the eight appearance contact
sheets plus full-size settings/picker, prompt, notification and file-viewer captures for
readability, colour consistency and clipping. The light panes and code wells follow their
palettes; the dark themes have coherent raised surfaces and readable status labels.

Each theme directory contains these full-resolution PNGs, suffixed `-dark` or `-light`:

- `hold`, `shell`, `sidebar`
- `king-chat`, `attention-window`, `notifications`
- `terminal-prompt`, `terminal-output`
- `search-results`, `file-viewer`, `graveyard`
- `settings-general`, `settings-theme-picker`
- `dialog-automations` (the Window close-button affordance)

The overviews contain the twelve main views; picker and automations captures are separate.
Forge and Graphite include both appearances. New themes include their fixed appearance.
Additional audit captures (other settings sections, dialogs and narrow bars) are retained
locally under `target/theme-audit/` and can be regenerated with the command below.

```sh
UI_AUDIT_PALETTE=mist cargo run --example ui_audit -- artifacts/more-themes/mist --scale 1
```

Replace `mist` with `forge`, `graphite`, `dusk`, `parchment` or `porcelain`. `--only settings`
captures the settings sections and the open theme picker. `ui_mockups` also accepts every
palette slug via `--direction` and omits duplicate opposite-OS captures for fixed themes.
The audit opens Reports → FYI before capturing the completed-row menu and seeds a synthetic
settings file for the selected palette.

Run `just install` from the main checkout and reopen Stronghold to use the themes.
