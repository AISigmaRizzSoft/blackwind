# TODO

The larger plan is in [docs/implementation-plan.md](docs/implementation-plan.md).

## Screenshot tool

The design is in [design/screenshot-tool.png](design/screenshot-tool.png).

- [ ] Shape tool
- [ ] Text tool
- [ ] Pixelate tool
- [ ] Tool properties, on the right of the selection (to be designed)
- [ ] "Magic" operations such as window isolation, above the selection (to be designed)
- [ ] Window selector. The opening text says it is still to do; take that line out with it
- [ ] Icons for the tools and for Save and Copy, which are text for now
- [ ] Use the same interface for the portal's question to Linux apps

## Flexible widgets

The design is in [design/widgets.png](design/widgets.png).

- [ ] One widget for the taskbar, the quick settings, the desktop (these are done) and the lock screen, with variants
      (volume: speaker, microphone, or both in a popup). It chooses one by the room it gets, and the user can choose another
- [x] Quick settings like Windows 11's, but all of it made of widgets: small ones three across, wide ones below
- [x] Spacers and other widgets in the taskbar, in an order of the user's choosing
- [ ] An editor for the lock screen, in Settings. Nothing can be rearranged on the lock screen itself
- [ ] The password box is a widget that can be moved, but not removed. It stays on a monitor when monitors change,
      nothing covers it or takes its keys, and it is focused from the start
- [ ] Only widgets that say they are safe there go on the lock screen (no clipboard history, for one)
- [x] The password box on every screen, unified and focused from the start (knight's unified widgets)
