# TODO

The larger plan is in [docs/implementation-plan.md](docs/implementation-plan.md).

## Screenshot tool

The design is in [design/screenshot-tool.png](design/screenshot-tool.png).

- [x] Shape tool. Another click on its button changes the shape
- [x] Text tool
- [x] Pixelate tool
- [x] Tool properties, on the right of the selection
- [x] "Magic" operations above the selection: choose a window from a list; show, hide and isolate windows
- [ ] Get what windows are drawn from instead of their pixels, once there is lazy drawing. Then a picture can have any
      size
- [x] Window selector
- [x] Icons for the tools and for Save and Copy
- [x] Undo, redo and a list of the steps. The move tool also selects, moves, resizes and deletes what is on the picture
- [x] Use the same interface for the portal's question to Linux apps

## Flexible widgets

The design is in [design/widgets.png](design/widgets.png).

- [x] One widget for the taskbar, the quick settings, the desktop and the lock screen, with variants
      (volume: speaker, microphone, or both in a popup). It chooses one by the room it gets, and the user can choose another
- [x] Quick settings like Windows 11's, but all of it made of widgets: small ones three across, wide ones below
- [x] Spacers and other widgets in the taskbar, in an order of the user's choosing
- [x] An editor for the lock screen, in Settings. Nothing can be rearranged on the lock screen itself
- [x] The password box is a widget that can be moved, but not removed. It stays on a monitor when monitors change,
      nothing covers it or takes its keys, and it is focused from the start
- [x] Only widgets that say they are safe there go on the lock screen (no clipboard history, for one)
- [x] The password box on every screen, unified and focused from the start (knight's unified widgets)
