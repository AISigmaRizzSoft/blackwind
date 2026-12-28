# Wayland protocol support

This is the protocol inventory for `bw-wayland`. It describes globals that the layer currently
advertises, the important behavior implemented behind them, and protocol work that remains. It is
not a claim of full Wayland conformance: some requests are intentionally ignored or only partly
implemented. Source links point to the implementation in this directory.

## Advertised globals

| Protocol | Advertised version | Status | Implementation |
|---|---:|---|---|
| `wl_compositor` | 5 | Partial | Creates surfaces and regions. See [`src/surface.rs`](src/surface.rs). |
| `wl_subcompositor` | 1 | Partial | Subsurfaces, position, stacking, and synchronized/desynchronized commits. |
| `wl_shm` | 1 | Partial | Shared-memory buffers in ARGB8888 and XRGB8888. |
| `xdg_wm_base` (xdg-shell) | 5 | Partial | Toplevels, popups, configure/ack flow, window state, and placement. See [`src/shell.rs`](src/shell.rs) and [`src/positioner.rs`](src/positioner.rs). |
| `wl_output` | 4 | Partial | Announces BlackWind monitors and their geometry/modes. See [`src/output.rs`](src/output.rs). |
| `wl_seat` | 7 | Partial | Pointer and keyboard capabilities. Touch is not available. See [`src/seat.rs`](src/seat.rs). |
| `wl_data_device_manager` | 3 | Partial | Clipboard, primary drag-and-drop paths, MIME offers, and data transfer. See [`src/clipboard.rs`](src/clipboard.rs). |
| `zwp_primary_selection_device_manager_v1` | 1 | Partial | Middle-button primary selection using the same transfer path as clipboard. |
| `zwp_linux_dmabuf_v1` | 4 | Partial | Imports supported one-plane, linear GPU buffers and advertises feedback. See [`src/gpu.rs`](src/gpu.rs). |
| `wp_cursor_shape_manager_v1` | 1 | Partial | Pointer cursor shapes; tablet cursor devices have no tablet capability. See [`src/cursor.rs`](src/cursor.rs). |

## Implemented behavior

### Core surfaces and buffers

- Surface attach/commit, frame callbacks, input and opaque regions, positive integer buffer scales,
  all eight buffer transforms, and `wl_surface.offset`. Buffer damage and buffer-coordinate damage
  are accepted.
- Subsurface trees support positions, sibling stacking, and synchronized or desynchronized
  commits, with limits on size and nesting.
- `wl_shm` accepts ARGB8888 and XRGB8888. Other formats are rejected. Buffer dimensions and memory
  use are bounded.
- Rotated and flipped buffers are transformed into surface-local pixels. Non-normal transforms
  and non-unit scales retain the full buffer pixels so state-only commits can reinterpret current
  content. Transform or scale changes committed without attaching a new buffer re-render it.
  Incremental damage updates are used only when surface and buffer coordinates match; other cases
  take a full-buffer read.
- Surface offsets apply to committed content. For `wl_surface` versions 1–4, attach offsets are
  supported; version 5 rejects nonzero attach offsets and uses the `offset` request.
- Input-region bounds account for ordered additions and subtractions, clipped to current surface
  content. Excessively fragmented regions use a conservative bound to keep client-controlled work
  bounded.
- Input and opaque regions remain in surface-local coordinates when buffers are replaced and are
  evaluated against the current content size and offset.
- Surface roles supported by this layer are xdg-shell toplevels, popups, subsurfaces, and cursor or
  drag-icon surfaces. A surface cannot take more than one role.

### xdg-shell

- Toplevel and popup creation, initial configure/acknowledgement, title and app id, parent, min/max
  size, maximize, minimize, and fullscreen requests.
- Popup placement uses the xdg-positioner size, anchor, gravity, constraint adjustments, and
  offset. Popups are tied to a parent window.
- Window move/resize requests are routed through BlackWind's compositor policy.

### Input and outputs

- One seat named `seat0`, with pointer and keyboard capabilities. Keyboard keymaps use XKB; repeat
  information is sent to clients that support it.
- Pointer motion, buttons, scrolling, focus, keyboard keys/modifiers, and cursor images or named
  cursor shapes. Cursor surfaces honor their content offset when placing the image and hotspot.
- Outputs reflect the monitors supplied by BlackWind. Output mode and geometry information is
  reported; the client cannot configure the host display through this layer.

### Clipboard, selection, and drag-and-drop

- Clipboard and primary-selection offers carry MIME types and file-descriptor based transfers.
- Selection changes are accepted only from the app with keyboard focus. A drag must start from a
  pressed pointer button and a surface belonging to that client.
- Drag actions are negotiated and completed through the supported data-device path.

### GPU buffers

- `linux-dmabuf` advertises the formats and feedback available from the selected render device.
- Buffer import is currently limited to the supported formats, one plane, and linear layout. If a
  client's buffer cannot be imported, the layer reports the failure and the client may use shared
  memory instead.

## TODO

These are not currently advertised as globals unless noted. Prioritize them against real app
requirements and add coverage before advertising new protocol versions or extensions.

### Compatibility and usability

- Broaden Wayland protocol support; most protocol families remain unimplemented.
- Add text-input/input-method protocols for real IME integration (IBus/Fcitx). The built-in Knight
  kana input method does not provide the Wayland text-input protocol.
- Add fractional scaling and `wp_viewporter` behavior. Current surfaces use integer buffer scale.
- Add xdg-decoration negotiation and other window-management extensions as applications require
  them.
- Add presentation feedback and frame timing beyond basic `wl_surface.frame` callbacks.
- Add relative pointer, pointer constraints, gestures, tablet, and touch protocols when input
  devices and applications need them.
- Add explicit synchronization and broader dma-buf support, including non-linear modifiers and
  multi-plane buffers.
- Review unsupported or no-op requests within advertised protocol versions and implement or
  explicitly reject them where the protocol requires a response.

### Tests and inventory upkeep

- For every advertised global, record the supported requests/events and add a focused protocol or
  application test for each new behavior.
- Keep the advertised version aligned with behavior. A version number alone must not be read as a
  promise that every optional feature or request is complete.
- Update this document whenever `create_global` calls, supported versions, or protocol behavior
  change. The globals are registered from `src/main.rs` and the module-specific `globals` functions.

## Quick source map

| File | Main protocol area |
|---|---|
| [`src/main.rs`](src/main.rs) | Layer setup, event routing, and global registration calls |
| [`src/surface.rs`](src/surface.rs) | `wl_compositor`, `wl_surface`, `wl_region`, `wl_subcompositor`, `wl_shm` |
| [`src/shell.rs`](src/shell.rs) | xdg-shell roles, configure flow, and window requests |
| [`src/positioner.rs`](src/positioner.rs) | xdg-positioner popup geometry |
| [`src/seat.rs`](src/seat.rs) | `wl_seat`, keyboard, and pointer |
| [`src/output.rs`](src/output.rs) | `wl_output` |
| [`src/clipboard.rs`](src/clipboard.rs) | Data device, clipboard, primary selection, and drag-and-drop |
| [`src/gpu.rs`](src/gpu.rs) | linux-dmabuf buffers and feedback |
| [`src/cursor.rs`](src/cursor.rs) | Cursor surfaces and cursor-shape protocol |
