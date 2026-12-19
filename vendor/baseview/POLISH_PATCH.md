# Local patch to baseview 0.4.2

Upstream: https://github.com/RustAudio/baseview (MIT OR Apache-2.0).

## Change
`src/wrappers/egl/display.rs` and `src/wrappers/egl/sys.rs`: create the EGL display with
`eglGetPlatformDisplay(EGL_PLATFORM_X11_KHR, ...)` instead of `eglGetDisplay(...)`.

## Why
On NVIDIA under a Wayland session (plugin windows run via XWayland), libglvnd/NVIDIA guesses the
EGL platform from the environment, picks Wayland because `WAYLAND_DISPLAY` is set, and segfaults
in `wl_proxy_create_wrapper` when handed the X11 `Display*`. Reproduced on CachyOS + NVIDIA,
2026-11-03. `EGL_PLATFORM=x11` also avoids it, but hosts won't set that.

Drop this patch once upstream baseview makes the same change.

## Change 2: tell the host the scaled size of an embedded window
`src/platform/x11/window_thread.rs` (`WindowThread::create`): when the window has a parent, send the
host a resize request with the window's real physical size right after creation.

### Why
With `Xft.dpi: 120` (125% scaling), nice-plug reports the editor size to the host before the window
exists, at scale 1.0 (1180×780). baseview then creates the window at logical size × 1.25 (1475×975),
so REAPER clipped the right and bottom of Polish (meter column, output gain). Reproduced 2026-11-03.

## Change 3: keys the plugin ignores go on to the host
`src/platform/x11/event_loop.rs` (`forward_key_to_parent`): when the window handler returns
`EventStatus::Ignored` for a key press or release (egui-baseview does when no text field has focus), the X11 key
event is sent on to the parent window with `XSendEvent`.

## Why (change 3)
On X11 the focused plugin window kept every key, so host shortcuts died while a plugin window had focus (Pierre,
2026-11-27: space should play in every plugin). REAPER 7.86 on CachyOS accepts the forwarded events: space starts
and stops the transport from inside a Polish plugin window.

## Change 4: undo keys stay in the plugin
`src/platform/x11/event_loop.rs` (`is_plugin_shortcut`): Ctrl+Z, Ctrl+Shift+Z and Ctrl+Y are never forwarded
to the host, because every Polish plugin handles them (Pierre, 2026-11-27: Ctrl+Z undoes in every plugin).
Forwarded, REAPER would also undo its own last step.
Ctrl+C, Ctrl+X, Ctrl+V, Ctrl+A, Ctrl+D and Ctrl+Q stay in the plugin too (Polish Pitch copies and pastes notes); forwarded, REAPER would
copy or paste its own items.
