# Chat space

The King and dwarf identity headers have moved below the conversation. Names and live,
coloured status remain visible while scrolling and in detached panes. New chat sits beside
the King's composer controls. Dwarf Open in Orca, review, Scrollback and close remain in the
footer; repo, branch and model are available from the name tooltip and overflow menu.

All images use the real pane code with synthetic conversations, rendered offscreen through
wgpu. No app, visible window, browser, live terminal or chat session is started.

```sh
cargo run --example chat_header_space -- artifacts/chat-header-space/after
```

| Pane | Narrow, dark | Narrow, light | Wide, dark | Wide, light |
| --- | --- | --- | --- | --- |
| King | [390px](after/king-390-dark.png) | [390px](after/king-390-light.png) | [900px](after/king-900-dark.png) | [900px](after/king-900-light.png) |
| Dwarf | [390px](after/dwarf-390-dark.png) | [390px](after/dwarf-390-light.png) | [900px](after/dwarf-900-dark.png) | [900px](after/dwarf-900-light.png) |

The compact menus keep session details and less frequent actions available:
[King](after/king-390-dark-menu.png), [dwarf](after/dwarf-390-dark-menu.png).

![King chat](after/king-390-dark.png)
![Dwarf chat](after/dwarf-390-light.png)
