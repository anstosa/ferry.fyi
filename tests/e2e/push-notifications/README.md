# Browser push fixture

Run `sh tests/e2e/push-notifications/run.sh` on Linux with the repository's
Playwright Chromium installed. The launcher uses `unshare`, `ip`,
`dbus-run-session`, `xvfb-run` and system Python with the D-Bus and GLib
bindings. It starts a temporary Chromium profile connected only to loopback,
with a private notification desktop and synthetic Firebase configuration.

The runner injects the installed Firebase SDK's push envelope via CDP and
observes Chromium's notification display and click events plus its calls to
the private desktop. It asserts that the app origin has no pages and the
worker is stopped before cold delivery. It verifies one worker-owned display
with no pages, a visible page with no app scripts, and a visible page with the
Firebase receiver initialized. A replay across two initialized tabs and
another worker stop produces no extra display or page delivery. The runner
also verifies same-origin click routing and one fixed setup confirmation.

The browser storage check seeds a legacy nonce directly in IndexedDB. A cold
setup push for a different attempt removes only that nonce, preserves the
remaining installation state and makes no confirmation request. The fixture
endpoint uses the Rust wire envelope by default. Add `--bare-proof-response`
to exercise the Express compatibility shape.

To reproduce the historical cold failure without changing the checkout,
run `sh tests/e2e/push-notifications/run.sh --observe-baseline --worker-ref=05f5bafe`.
Baseline mode reports cold observations and requires a working warm control.
The fixture bypasses provider registration and measures desktop Chromium
behavior in isolation. Mobile device notification display needs a separate
device run.

The joined Rust and Chromium test runs through the backend controller:

```sh
python3.14 -u -I -B rust/runtime/notification_flow_smoke.py --binary /path/to/ferry-local-server --browser-command
```

The controller owns disposable PostgreSQL, the real HTTP router and WSF
scheduler with a shared terminal actor, and pinned local WSF and Firebase
fixtures. Its allowlisted Unix socket is the browser's only backend connection.
The fixture page uses the production foreground geolocation hook, sailing
detector, and notification runtime with live terminal and vessel publications.
Chromium receives a synthetic location, notification permission and provider
target. The fixture captures loopback Firebase envelopes and injects them via
CDP. The fixture page composes the production hooks without mounting the full
banner. Trip enrollment includes the verified installation generation. Both
profiles close their origin pages before the two lifecycle phases. Only the
detector profile should display the phase notifications.
