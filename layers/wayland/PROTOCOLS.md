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
| `ext_data_control_manager_v1` | 1 | Supported | Clipboard and primary selection for tools without a window, such as `waycopy`. Any app may use it. |
| `zwp_primary_selection_device_manager_v1` | 1 | Partial | Middle-button primary selection using the same transfer path as clipboard. |
| `zwp_linux_dmabuf_v1` | 4 | Partial | Imports supported one-plane, linear GPU buffers and advertises feedback. See [`src/gpu.rs`](src/gpu.rs). |
| `wp_cursor_shape_manager_v1` | 1 | Partial | Pointer cursor shapes; tablet cursor devices have no tablet capability. See [`src/cursor.rs`](src/cursor.rs). |
| `xdg_toplevel_icon_manager_v1` | 1 | Partial | Pictures for single windows; names are ignored. See [`src/icon.rs`](src/icon.rs). |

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
- Through `wl_data_device`, selection changes are accepted only from the app with keyboard focus. Through
  `ext-data-control` any app may read, replace and clear both selections at any time, though nothing is pasted while the
  screen is locked. A drag must start from a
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

### Upstream protocol inventory

The upstream inventory below covers the stable, staging, and legacy unstable protocol directories
in [wayland-protocols](https://github.com/wayland-mirror/wayland-protocols). Experimental protocols
are omitted because their interfaces are still actively changing. `wl_shm`, `wl_output`, and core
Wayland interfaces come from the core Wayland protocol rather than this repository. Existing
support is listed for reference; partial support remains tracked in the sections below.

#### Stable

- [ ] `wp_presentation` (`presentation-time`) — presentation feedback and timing.
- [ ] `wp_viewporter` (`viewporter`) — source and destination rectangles for surface buffers.
- [x] `zwp_linux_dmabuf_v1` (`linux-dmabuf`) — implemented with the limitations described above.
- [x] `xdg_wm_base` (`xdg-shell`) — implemented with the limitations described above.
- [ ] `zwp_tablet_manager_v2` (`tablet`) — tablet tools, pads, and tablet-seat input.

#### Staging

- [ ] `wp_alpha_modifier_v1` (`alpha-modifier`) — per-surface alpha behavior.
- [ ] `wp_color_manager_v1` (`color-management`) — color spaces, image descriptions, and output color capabilities.
- [ ] `wp_commit_timing_v1` (`commit-timing`) — timing hints for surface commits.
- [ ] `wp_content_type_manager_v1` (`content-type`) — semantic content type hints for surfaces.
- [x] `wp_cursor_shape_manager_v1` (`cursor-shape`) — implemented with the limitations described above.
- [ ] `wp_drm_lease_device_v1` (`drm-lease`) — leasing display connectors to clients.
- [x] `ext_data_control_manager_v1` (`ext-data-control`) — clipboard and primary-selection access without a window.
  Open to every app.
- [ ] `ext_foreign_toplevel_list_v1` (`ext-foreign-toplevel-list`) — listing and controlling other toplevels.
- [ ] `ext_idle_notifier_v1` (`ext-idle-notify`) — reporting user idle state.
- [ ] `ext_image_capture_source_v1` and `ext_image_copy_capture_manager_v1` (`ext-image-capture-*`) — screen and window capture.
- [ ] `ext_session_lock_manager_v1` (`ext-session-lock`) — secure session locking.
- [ ] `ext_transient_seat_manager_v1` (`ext-transient-seat`) — temporary input seats.
- [ ] `ext_workspace_manager_v1` (`ext-workspace`) — workspace enumeration and control.
- [ ] `wp_fifo_manager_v1` (`fifo`) — paced surface commits.
- [ ] `wp_fractional_scale_manager_v1` (`fractional-scale`) — fractional output scale and preferred buffer scale.
- [ ] `wp_linux_drm_syncobj_manager_v1` (`linux-drm-syncobj`) — explicit synchronization with DRM sync objects.
- [ ] `wp_security_context_manager_v1` (`security-context`) — restricted client connection setup.
- [ ] `wp_single_pixel_buffer_manager_v1` (`single-pixel-buffer`) — single-color buffers.
- [ ] `wp_tearing_control_manager_v1` (`tearing-control`) — per-surface tearing presentation hint.
- [ ] `xdg_activation_v1` (`xdg-activation`) — user-interaction tokens for activating surfaces.
- [ ] `xdg_dialog_v1` (`xdg-dialog`) — dialog metadata and modal relationships.
- [ ] `xdg_system_bell_v1` (`xdg-system-bell`) — system bell requests.
- [ ] `xdg_toplevel_drag_manager_v1` (`xdg-toplevel-drag`) — dragging toplevels between surfaces.
- [x] `xdg_toplevel_icon_manager_v1` (`xdg-toplevel-icon`) — toplevel icons. Pictures only: an icon with just a name
  shows the one of the app.

#### Legacy unstable

- [ ] `zwp_fullscreen_shell_v1` (`fullscreen-shell`) — legacy fullscreen-shell role.
- [ ] `zwp_idle_inhibit_manager_v1` (`idle-inhibit`) — inhibit idle behavior for selected surfaces.
- [ ] `zwp_input_method_manager_v2` (`input-method`) — input-method side of text input.
- [ ] `zwp_input_timestamps_manager_v1` (`input-timestamps`) — timestamps for input events.
- [ ] `zwp_keyboard_shortcuts_inhibit_manager_v1` (`keyboard-shortcuts-inhibit`) — inhibit compositor shortcuts for a surface.
- [x] `zwp_linux_dmabuf_v1` (`linux-dmabuf`) — tracked under Stable above; XML is also retained in the legacy directory.
- [ ] `zwp_linux_explicit_synchronization_v1` (`linux-explicit-synchronization`) — explicit acquire and release synchronization.
- [ ] `zwp_pointer_constraints_v1` (`pointer-constraints`) — lock or confine the pointer to a surface.
- [ ] `zwp_pointer_gestures_v1` (`pointer-gestures`) — swipe and pinch gesture events.
- [x] `zwp_primary_selection_device_manager_v1` (`primary-selection`) — implemented with the limitations described above.
- [ ] `zwp_relative_pointer_manager_v1` (`relative-pointer`) — unaccelerated relative pointer motion.
- [ ] `zwp_tablet_manager_v2` (`tablet`) — tracked under Stable above; XML is also retained in the legacy directory.
- [ ] `zwp_text_input_manager_v3` (`text-input`) — client text-input and IME interaction.
- [ ] `zxdg_decoration_manager_v1` (`xdg-decoration`) — client/server-side decoration negotiation.
- [ ] `zxdg_exporter_v1` and `zxdg_importer_v1` (`xdg-foreign`) — exporting and importing surface handles.
- [ ] `zxdg_output_manager_v1` (`xdg-output`) — logical output geometry and scale.
- [x] `xdg_wm_base` (`xdg-shell`) — tracked under Stable above; XML is also retained in the legacy directory.
- [ ] `zwp_xwayland_keyboard_grab_manager_v1` (`xwayland-keyboard-grab`) — keyboard grabs for Xwayland surfaces.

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
