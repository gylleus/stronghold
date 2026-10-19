# Prompt regression captures (2026-10-19, myr-apv)

`claude_choice_preview_2026_10_19.txt` is the dialog portion of a read-only
`stronghold mcp` `get_agent` response (`lines: 150`) for Hestra cart-aware recs,
`term:term_6b99a458-d57c-4ceb-85fc-59ba6f507ec8`. Its tall preview puts all three
options above the detector's former 30-row window. The dialog rows are unchanged;
unrelated transcript above the dialog was omitted.

The two originally reported agents were queried first. Orca feature audit
(`term:term_96f8b7b9-59f0-47b3-8adc-951f84ca962b`) returned not found. Recs rollout
overlord (`term:term_2e4f7ed0-67d9-409c-9840-dd1e143a695f`) was idle by capture time;
`claude_recs_idle_2026_10_19.txt` preserves its last six screen rows as a negative
fixture. No keys or answers were sent to these agents.

`claude_multiselect_synthetic.txt` is synthetic, covering checkbox syntax and
Space/Enter controls. The permission fixtures with `_synthetic` names predate this
fix and now verify that their options survive classification. These fixtures do
not claim a captured multi-select/permission prompt from either original agent.
