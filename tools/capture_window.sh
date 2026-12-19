#!/usr/bin/env bash
# capture_window.sh <panel> <out.png> <binary>: start a plugin's standalone, capture only its own new
# window (by X11 id, never the active window), then quit it. <panel> sets POLISH_START_PANEL (use "x" when
# the plugin has none); other POLISH_* variables pass through (e.g. POLISH_SCREEN, POLISH_<NAME>_DEMO).
panel=$1; out=$2; bin=$3
before=$(xprop -root _NET_CLIENT_LIST)
POLISH_START_PANEL=$panel "$bin" >/dev/null 2>&1 &
pid=$!
for _ in $(seq 40); do
  sleep 0.5
  for id in $(xprop -root _NET_CLIENT_LIST | grep -o '0x[0-9a-f]*'); do
    grep -q "$id" <<<"$before" && continue
    xprop -id "$id" WM_CLASS 2>/dev/null | grep -q "=" && continue
    sleep 2; import -window "$id" "$out"; kill $pid; wait $pid 2>/dev/null; exit 0
  done
done
kill $pid; echo "no window"; exit 1
