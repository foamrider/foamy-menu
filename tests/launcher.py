#!/usr/bin/env python3
"""Exercise the adopted launcher offscreen, with private state and stubbed commands.

Uses the same kit host selection as tests/runtime.py."""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import importlib.util
import json
import os
from pathlib import Path
import shutil
import signal
import ssl
import stat
import struct
import subprocess
import sys
import threading
import time
from urllib.parse import parse_qs, urlparse
import zlib

PLUGIN = Path(__file__).resolve().parents[1]
KIT = Path(os.environ.get("FOAMY_KIT", Path.home() / "GitHub/Personal/foamy-kit"))
sys.path.insert(0, str(KIT / "preview"))
import compare
import harness
import hostenv

spec = importlib.util.spec_from_file_location("stock_runtime", PLUGIN / "tests/runtime.py")
stock_runtime = importlib.util.module_from_spec(spec)
spec.loader.exec_module(stock_runtime)


class FetchFixture(BaseHTTPRequestHandler):
    """The rates and suggestion servers for the bounded-fetch probes:
    /v1/latest (rates), /endless (a reply that never ends, no length) and
    /ac?q= (suggestions; a query starting with "huge" never ends, one
    starting with "slow" takes 2 s)."""

    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def reply(self, body):
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        try:
            self.wfile.write(body)
        except OSError:  # a replaced request: its curl was stopped
            self.close_connection = True

    def endless(self):
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Transfer-Encoding", "chunked")
        self.end_headers()
        chunk = b"[" * 65536
        try:
            while True:
                self.wfile.write(b"%x\r\n%s\r\n" % (len(chunk), chunk))
        except OSError:
            pass
        self.close_connection = True

    def do_GET(self):
        url = urlparse(self.path)
        query = parse_qs(url.query).get("q", [""])[0]
        if url.path == "/v1/latest":
            self.reply(
                json.dumps(
                    {"amount": 1, "base": "EUR", "date": "2026-11-06", "rates": {"USD": 1.08, "NOK": 11.7}}
                ).encode()
            )
        elif url.path == "/endless" or (url.path == "/ac" and query.startswith("huge")):
            self.endless()
        elif url.path == "/ac":
            if query.startswith("slow"):
                time.sleep(2)
            self.reply(json.dumps([query, [query + " one", query + " two"]]).encode())
        else:
            self.send_error(404)


def start_fetch_fixture(base):
    """An HTTPS server on 127.0.0.1 with a throwaway certificate; curl trusts
    it through CURL_CA_BUNDLE."""
    key, cert = base / "fixture-key.pem", base / "fixture-cert.pem"
    subprocess.run(
        [
            "openssl",
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:P-256",
            "-nodes",
            "-keyout",
            str(key),
            "-out",
            str(cert),
            "-days",
            "1",
            "-subj",
            "/CN=127.0.0.1",
            "-addext",
            "subjectAltName=IP:127.0.0.1",
        ],
        check=True,
        capture_output=True,
    )
    server = ThreadingHTTPServer(("127.0.0.1", 0), FetchFixture)
    server.daemon_threads = True
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(cert, key)
    server.socket = context.wrap_socket(server.socket, server_side=True)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server, f"https://127.0.0.1:{server.server_address[1]}", cert


def png(width, height, rgb):
    """A plain-colour PNG (the tests' cover and icon art)."""
    row = b"\0" + bytes(rgb) * width

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(row * height))
        + chunk(b"IEND", b"")
    )


def png_bands(width, band_height, bands):
    """A vertical-band PNG (top, middle and bottom colours for crop checks)."""
    rows = b"".join((b"\0" + bytes(rgb) * width) * band_height for rgb in bands)

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    height = band_height * len(bands)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(rows))
        + chunk(b"IEND", b"")
    )


def left_running(pids):
    """The listed pids still running (a zombie waiting for its new parent to
    reap it is gone), after up to a second for the kills to land."""

    def running(pid):
        try:
            return Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[0] != "Z"
        except (OSError, IndexError):
            return False

    def left():
        return [pid for pid in pids if running(pid)]

    harness.wait_for(lambda: not left(), 1)
    return left()


def written_logs(logs):
    """A note for each stand-in log that a passing run leaves empty."""
    return "".join(f"; {what}: {log.read_text()!r}" for what, log in logs.items() if log.read_text())


def probe_problems(run, curl_args, cover_grab):
    """Why the probe-only checks failed: cancelled paste pids, curl command
    lines or the narrow-tall cover's cropped middle band."""
    notes = []
    # The cancelled paste's wl-paste ignores TERM; closing the launcher
    # mid-read must still end it.
    paste_pids = [
        line.split("FOAMY PASTE PID ", 1)[1].strip() for line in run.log.splitlines() if "FOAMY PASTE PID " in line
    ]
    paste_left = left_running(paste_pids) if paste_pids else ["no paste was cancelled"]
    if paste_left:
        notes.append(f"; a cancelled paste left wl-paste running: {paste_left!r}")
        stop(paste_left, run.base)
    # The rates and suggestion probes ran curl: 2 rate and 3 suggestion fetches.
    calls = curl_args.read_text().splitlines()
    leaked = [line for line in calls if any(part in line for part in ("://", "127.0.0.1", "pasta", "?q="))]
    if len(calls) < 4 or leaked:
        notes.append(f"; curl command lines: {len(calls)} calls, with the URL or query: {leaked!r}")
    try:
        width, height, rows = compare.read_png(cover_grab)
        mid_x = width // 2
        samples = [rows[y][mid_x][:3] for y in (4, height // 2, height - 5)]
        if not all(r < 80 and g > 140 and b < 110 for r, g, b in samples):
            notes.append(f"; tall cover did not crop to its green middle band: {samples!r}")
    except (OSError, ValueError, IndexError) as error:
        notes.append(f"; tall cover grab: {error}")
    return "".join(notes)


def stop(pids, base):
    """Kill what a failed run left running, so it does not outlive the test
    (a run that fails early ends before the hung guard's deadline). Only a
    process whose environment names this run's folder `base` is killed: a
    pid the system has given to another program since then is left alone."""
    marker = str(base).encode()
    for pid in pids:
        try:
            if marker in Path(f"/proc/{int(pid)}/environ").read_bytes():
                os.kill(int(pid), signal.SIGKILL)
        except (OSError, ValueError):
            pass


def private_store_problems(home, config):
    """Why the launcher's stores are not private after a real run: each store
    file holds a JSON object (an atomic save replaced the empty file the
    first start made), nothing under the config folder `config` and the data
    folder (links left out) has a group or other bit, and the cache folder is
    0700."""
    problems = []
    data = home / ".local/share/foamy-menu"
    for name in ("settings", "frecency", "calculator"):
        path = data / "db" / f"{name}.json"
        try:
            if not isinstance(json.loads(path.read_text()), dict):
                problems.append(f"{path} does not hold a JSON object")
        except (OSError, ValueError) as error:
            problems.append(f"{path}: {error}")
    for root in (config, data):
        if not root.is_dir():
            problems.append(f"{root} is missing")
            continue
        for path in [root, *root.rglob("*")]:
            mode = path.lstat().st_mode
            if not stat.S_ISLNK(mode) and mode & 0o077:
                problems.append(f"{path} is {stat.filemode(mode)}")
    cache = home / ".cache/foamy-menu"
    if stat.S_IMODE(cache.stat().st_mode) != 0o700:
        problems.append(f"{cache} is {stat.filemode(cache.stat().st_mode)}")
    return problems


def run_case(host, theme, width, language, shots, native=True, probes=False, icon="\U000f08c7", moved_config=False):
    """One run of the launcher runtime. probes: also run the fetch, command
    scope, guard and paste probes, which depend on no theme, width, language
    or helper, so one run is enough. icon: the bar icon in shell.json.
    moved_config: XDG_CONFIG_HOME is not $HOME/.config; the launcher's own
    folder follows it, while shell.json stays at $HOME/.config/omarchy, where
    the host always reads it."""
    run = harness.Run(
        host,
        (PLUGIN / "tests/qml/LauncherRuntime.qml").read_text(),
        plugin=PLUGIN,
        theme=theme,
        language=language,
        prefix="foamy-menu-launcher-",
    )
    stock_runtime.build(run)
    # Only window plumbing is replaced. Production logic, services and UI run unchanged.
    (run.root / "plugin").unlink()
    local = run.root / "plugin"
    shutil.copytree(PLUGIN, local, ignore=shutil.ignore_patterns(".git", "__pycache__"))
    if not native:
        # A CPU without a bundled helper: the built-in matcher must carry every check.
        for arch in ("x86_64", "aarch64"):
            shutil.rmtree(local / "bin" / arch)
    # The launcher draws in the host's Ui/OverlayWindow, which build() made a
    # FakeMenuWindow; its own WlrLayershell.namespace line goes too.
    window = local / "ui/LauncherWindow.qml"
    text, count = stock_runtime.transform_windows(window.read_text())
    assert count == 0 and "\nOverlayWindow {\n" in text, "launcher window structure changed"
    window.write_text(text)
    # OverlayWindow maps only once Hyprland reports the target screen's
    # monitor and its scale, and reveals its content once the window is the
    # screen's size. Offscreen there is no Hyprland, so the screen stands in
    # for its monitor at the window's own scale, and the size the test gives
    # the window (FOAMY_TEST_WIDTH, a narrow screen) stands in for the
    # screen's. The reveal logic itself runs as written.
    overlay = run.root / "Ui/OverlayWindow.qml"
    text = overlay.read_text()
    start = text.index("  readonly property var targetMonitor: {")
    end = text.index("\n  }\n", start) + len("\n  }\n")
    text = (
        text[:start] + "  readonly property var targetMonitor: targetScreen ? "
        "({ name: targetScreen.name, scale: targetScreen.devicePixelRatio }) : null\n" + text[end:]
    )
    size = "&& width === targetScreen.width && height === targetScreen.height"
    assert text.count(size) == 1, "OverlayWindow reveal changed shape"
    overlay.write_text(text.replace(size, "&& width === implicitWidth && height === implicitHeight"))
    # No compositor is present offscreen. IPC/lifecycle is tested through the actual entry point.
    launcher = local / "Launcher.qml"
    text = launcher.read_text()
    start = text.index("  GlobalShortcut {")
    end = text.index("\n  }", start) + len("\n  }")
    launcher.write_text(text[:start] + text[end:])
    home = Path(run.env["HOME"])
    if moved_config:
        run.env["XDG_CONFIG_HOME"] = str(home / "xdg-config")
    config = Path(run.env["XDG_CONFIG_HOME"]) / "foamy-menu"
    config.mkdir(parents=True)
    cache = home / ".cache/foamy-menu"
    cache.mkdir(parents=True)
    (cache / "currencies.json").write_text(
        json.dumps(
            {"base": "EUR", "rates": {"USD": 1.1, "NOK": 11.5}, "date": "2026-11-05", "fetchedAt": time.time() * 1000}
        )
    )
    shell_config = home / ".config/omarchy/shell.json"
    shell_config.parent.mkdir(parents=True, exist_ok=True)
    extensions = shell_config.parent / "extensions"
    extensions.mkdir(exist_ok=True)
    (extensions / "omarchy-menu.jsonc").write_text(
        json.dumps({"setup.shortcut": {"label": "Old shortcut", "target": "install"}})
    )
    shell_config.write_text(
        json.dumps(
            {
                "bar": {
                    "layout": {
                        # todoist*: keys of removed settings, as older entries have them.
                        "left": [
                            {
                                "id": "foamy.menu",
                                "icon": icon,
                                "width": 360,
                                "currencyRates": False,
                                "todoistQuickAdd": True,
                                "todoistCloseOnAdd": True,
                            }
                        ]
                    }
                }
            }
        )
    )
    stubs = run.base / "stubs"
    # Every curl the launcher starts logs its arguments, then is the real
    # curl (exec keeps the pid and signals): no fetch may put its URL on the
    # command line, where other users can read it. The request comes on stdin
    # as a curl config; a URL that is not the local fixture server is refused
    # and logged, so a broken guard fails the run without a real download.
    real_curl = shutil.which("curl")
    assert real_curl, "the launcher's fetches need curl"
    curl_args = run.base / "curl-args"
    curl_args.write_text("")
    curl_refused = run.base / "curl-refused"
    curl_refused.write_text("")
    (stubs / "curl").write_text(
        r"""#!/bin/sh
printf '%s\n' "$*" >> "$FOAMY_CURL_ARGS"
config=$(cat)
case "$config" in
'url = "https://127.0.0.1:'*) ;;
*)
  printf '%s\n' "$config" | head -n 1 >> "$FOAMY_CURL_REFUSED"
  exit 7
  ;;
esac
exec "$FOAMY_REAL_CURL" "$@" <<EOF
$config
EOF
"""
    )
    (stubs / "curl").chmod(0o755)
    run.env.update(
        {"FOAMY_CURL_ARGS": str(curl_args), "FOAMY_CURL_REFUSED": str(curl_refused), "FOAMY_REAL_CURL": real_curl}
    )
    # A power command must only ask: anything reaching omarchy-system is a failure.
    system_log = run.base / "omarchy-system.log"
    system_log.write_text("")
    (stubs / "omarchy-system").write_text('#!/bin/sh\nprintf \'%s\\n\' "$*" >> "$FOAMY_SYSTEM_LOG"\nexit 1\n')
    (stubs / "omarchy-system").chmod(0o755)
    run.env["FOAMY_SYSTEM_LOG"] = str(system_log)
    (stubs / "wl-copy").write_text('#!/bin/sh\ncat > "$FOAMY_COPY_FILE"\n')
    (stubs / "wl-copy").chmod(0o755)
    (stubs / "wtype").write_text("#!/bin/sh\nexit 0\n")
    (stubs / "wtype").chmod(0o755)
    # Scopes: the built-in SSH scope reads this config (through the bundled
    # helper's ssh-hosts); Enter runs the stub.
    ssh = home / ".ssh"
    ssh.mkdir(mode=0o700)
    (ssh / "config").write_text(
        "Host web\n  HostName 10.0.0.4\n  User deploy\nHost db\n  HostName db.internal\nHost *\n  ServerAliveInterval 30\n"
    )
    scopes = config / "scopes"
    scopes.mkdir()
    (scopes / "bookmarks.json").write_text(
        json.dumps(
            {
                "title": "Bookmarks",
                "keyword": "bm",
                "source": {"type": "list", "items": ["Omarchy"]},
                "open": ["omarchy-launch-browser", "https://omarchy.org/{value}"],
            }
        )
    )
    # A list source loads at once: its items must survive the scope rebuild
    # (requireItems shows the scope, rootSearch finds the item).
    (scopes / "shelf.json").write_text(
        json.dumps(
            {
                "title": "Shelf",
                "requireItems": True,
                "rootSearch": True,
                "source": {"type": "list", "items": ["Kettle"]},
                "open": ["true"],
            }
        )
    )
    (scopes / "off.json").write_text(
        json.dumps(
            {"id": "off", "enabled": False, "title": "Off", "source": {"type": "list", "items": []}, "open": ["true"]}
        )
    )
    # A command that fails without a word on stderr: the scope says how it
    # exited, in the launcher's language.
    (scopes / "failing.json").write_text(
        json.dumps(
            {
                "title": "Failing",
                "keyword": "fail",
                "source": {"type": "command", "command": ["sh", "-c", "exit 3"]},
                "open": ["true"],
            }
        )
    )
    # A command that fails with a reason wider than the card: it must wrap.
    # Wider than the widest card of these runs (1200 px), and within the 200
    # characters a failure keeps (Scopes.exitFailure).
    long_reason = (
        "long-failure: the list could not be read, and this reason is long enough"
        " that it never fits on one line of the launcher card, whatever width the"
        " launcher has, so the empty view has to wrap it there"
    )
    (scopes / "long-failure.json").write_text(
        json.dumps(
            {
                "title": "Long Failure",
                "keyword": "longfail",
                "source": {"type": "command", "command": ["sh", "-c", 'echo "$1" >&2; exit 1', "sh", long_reason]},
                "open": ["true"],
            }
        )
    )
    (stubs / "omarchy-launch-tui").write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$FOAMY_LAUNCH_FILE"\n')
    (stubs / "omarchy-launch-tui").chmod(0o755)
    (stubs / "omarchy-launch-browser").write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$FOAMY_BROWSER_FILE"\n')
    (stubs / "omarchy-launch-browser").chmod(0o755)
    # Neither the plugin nor a stand-in may look up `python3` on PATH (a mise
    # shim exits 1 under an isolated HOME).
    (stubs / "python3").write_text("#!/bin/sh\nexit 1\n")
    (stubs / "python3").chmod(0o755)
    # No shell facade offscreen, so settings save through `omarchy bar set`:
    # this stand-in writes the value into the test shell.json entry.
    (stubs / "omarchy").write_text(f"""#!{sys.executable}
import json, os, sys
args = sys.argv[1:]
if args[:2] != ["bar", "set"] or len(args) < 5:
    sys.exit(1)
widget, key, raw = args[2], args[3], args[4]
value = json.loads(raw) if "--json" in args else raw
path = os.path.join(os.environ["HOME"], ".config/omarchy/shell.json")
with open(path) as f:
    config = json.load(f)
for entries in config["bar"]["layout"].values():
    for entry in entries:
        if entry.get("id") == widget:
            entry[key] = value
with open(path, "w") as f:
    json.dump(config, f)
""")
    (stubs / "omarchy").chmod(0o755)
    # Steam Games (off until the test turns it on): two installed games, one
    # with a cover and a small icon, one with an unsupported cover and its own icon; a tool is left out.
    # Enter goes through the uwsm-app stub.
    steam = home / ".local/share/Steam"
    (steam / "steamapps").mkdir(parents=True)
    (steam / "steamapps/libraryfolders.vdf").write_text(
        f'"libraryfolders"\n{{\n\t"0"\n\t{{\n\t\t"path"\t\t"{steam}"\n\t}}\n}}\n'
    )
    for appid, name in (
        (548430, "Deep Rock Galactic"),
        (8930, "Sid Meier's Civilization V"),
        (1493710, "Proton Experimental"),
    ):
        (steam / f"steamapps/appmanifest_{appid}.acf").write_text(
            f'"AppState"\n{{\n\t"appid"\t\t"{appid}"\n\t"name"\t\t"{name}"\n\t"StateFlags"\t\t"4"\n}}\n'
        )
    art = steam / "appcache/librarycache/548430"
    art.mkdir(parents=True)
    subprocess.run(
        ["/usr/bin/magick", "PNG:-", f"JPEG:{art / 'library_600x900.jpg'}"],
        input=png(60, 90, (200, 80, 40)),
        check=True,
        timeout=5,
    )
    (art / "e033e23c29a192a17c16a7645a2b423ac64ff447.jpg").write_bytes(png(32, 32, (40, 120, 200)))
    scope_art = run.base / "ordinary-scope.png"
    scope_art.write_bytes(png(24, 24, (30, 20, 90)))
    run.env["FOAMY_SCOPE_ART"] = str(scope_art)
    # An ordinary PPM is outside the Steam raster allowlist. The grid must
    # show the fallback even though Qt itself can display this format.
    other_art = steam / "appcache/librarycache/8930"
    other_art.mkdir()
    (other_art / "library_600x900.jpg").write_bytes(b"P6\n2 2\n255\n" + bytes((20, 80, 140)) * 4)
    (other_art / "e033e23c29a192a17c16a7645a2b423ac64ff447.jpg").write_bytes(png(24, 24, (140, 90, 10)))
    (stubs / "uwsm-app").write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$FOAMY_LAUNCH_FILE"\n')
    (stubs / "uwsm-app").chmod(0o755)
    # The runtime's hung command scope and hung guard batch write their pids
    # here; every one must be gone once they time out.
    pids = run.base / "hung-pids"
    pids.write_text("")
    guard_menu = run.base / "guard-omarchy/default/omarchy"
    guard_menu.mkdir(parents=True)
    (guard_menu / "omarchy-menu.jsonc").write_text(
        json.dumps(
            {
                "hung": {
                    "label": "Hung",
                    "action": "true",
                    "when": 'sleep 300 & echo $! >> "$FOAMY_SCOPE_PIDS"; echo $BASHPID >> "$FOAMY_SCOPE_PIDS"; wait',
                }
            }
        )
    )
    run.env.update({"FOAMY_SCOPE_PIDS": str(pids), "FOAMY_GUARD_OMARCHY": str(run.base / "guard-omarchy")})
    # Paste runs kit/clipboard.sh against the kit's wl-paste stand-in.
    clipboard = hostenv.clipboard_fakes(run.base / "clipboard", run.env)
    run.env.update(clipboard)
    # Saved searches are opt-in; this turns them on for DuckDuckGo only.
    (scopes / "duckduckgo.json").write_text(json.dumps({"id": "duckduckgo", "history": True}))
    # Rates and suggestions through BoundedFetch, from a local server.
    fixture, fixture_url, fixture_cert = start_fetch_fixture(run.base)
    fetch_cache = run.base / "fetch-cache"
    fetch_cache.mkdir()
    run.env.update(
        {"FOAMY_FETCH_URL": fixture_url, "FOAMY_FETCH_CACHE": str(fetch_cache), "CURL_CA_BUNDLE": str(fixture_cert)}
    )
    tall_cover = run.base / "tall-cover.png"
    tall_cover.write_bytes(png_bands(300, 4000, ((220, 40, 40), (40, 180, 80), (40, 80, 220))))
    cover_grab = run.base / "tall-cover-grab.png"
    run.env.update(
        {
            "FOAMY_TEST_WIDTH": str(width),
            "FOAMY_COPY_FILE": str(run.base / "copied"),
            "FOAMY_LAUNCH_FILE": str(run.base / "launched"),
            "FOAMY_BROWSER_FILE": str(run.base / "browsed"),
            "FOAMY_TEST_LANGUAGE": language,
            "FOAMY_TEST_NATIVE": "1" if native else "0",
            "FOAMY_TEST_PROBES": "1" if probes else "0",
            "FOAMY_TEST_ICON": icon,
            "FOAMY_TALL_COVER": str(tall_cover),
            "FOAMY_TALL_COVER_GRAB": str(cover_grab),
        }
    )
    if shots:
        out = Path(shots) / f"{run.host_name}-{Path(theme).stem}-{width}-{language}"
        out.mkdir(parents=True, exist_ok=True)
        run.env["FOAMY_MENU_SHOTS"] = str(out)
    try:
        run.run(timeout=120)
    finally:
        fixture.shutdown()
        fixture.server_close()
    result = next(
        (line.split("FOAMY RESULT ", 1)[1] for line in run.log.splitlines() if "FOAMY RESULT " in line), "no result"
    )
    # The bundled helper answers every root search; without one, NativeSearch
    # says so once and the built-in matcher takes over.
    helper_lines = [line for line in run.log.splitlines() if "Search helper" in line]
    unavailable = "Search helper isn't available for this CPU; using the built-in matcher"
    if helper_lines if native else len(helper_lines) != 1 or unavailable not in helper_lines[0]:
        run.ok = False
        result += f"; unexpected search helper log: {helper_lines!r}"
    refused = run.host_commands()
    if refused:
        run.ok = False
        result += f"; host commands without a stand-in: {refused!r}"
    # The hung guard batch runs at start in every run; the hung command scope
    # only with the probes, so only that run must have listed all four.
    listed = pids.read_text().split()
    left = left_running(listed)
    if (probes and len(listed) < 4) or left:
        run.ok = False
        result += f"; hung scope/guard processes: listed {listed!r}, still running {left!r}"
        stop(left, run.base)
    if probes:
        probe_notes = probe_problems(run, curl_args, cover_grab)
        if probe_notes:
            run.ok = False
            result += probe_notes
    written = written_logs(
        {"a power command ran": system_log, "a fetch went to a URL outside the fixture server": curl_refused}
    )
    if written:
        run.ok = False
        result += written
    private = private_store_problems(home, config)
    if private:
        run.ok = False
        result += f"; stores are not private: {private!r}"
    label = "" if native else "/no-native-helper"
    print(
        f"{'PASS' if run.ok else 'FAIL'} launcher {run.host_name}/{Path(theme).stem}/{width}/{language}{label}: {result}"
    )
    if not run.ok:
        print(run.log[-12000:])
        print(f"log kept at {run.base}")
    else:
        run.cleanup()
    return run.ok


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--shots")
    args = parser.parse_args()
    # The stores must stay private under a normal umask, not only a strict one.
    os.umask(0o022)
    host = harness.test_host()
    # English on the wide dark layout with the default icon (its root.png is
    # README's preview.png); Norwegian on the narrow light one, with the
    # probes (their failure toasts are then checked in Norwegian) and another
    # icon, so the header must show the one shell.json sets. That run also
    # moves XDG_CONFIG_HOME: the settings must still come from
    # $HOME/.config/omarchy/shell.json.
    other_icon = "\uf303"
    results = [
        run_case(host, "dark", 1280, "en", args.shots),
        run_case(host, "light", 600, "no", args.shots, probes=True, icon=other_icon, moved_config=True),
    ]
    # The same checks with no bundled helper (JS matcher fallback), in
    # Norwegian, so the "helper isn't available" text must be translated.
    results.append(run_case(host, "dark", 1280, "no", None, native=False, icon=other_icon))
    # A dark theme with a dim red (2.70:1 on its background): error and
    # destructive text must lighten until it reads.
    results.append(run_case(host, KIT / "tests/fixtures/themes/dim-red.toml", 1280, "en", args.shots))
    return 0 if all(results) else 1


if __name__ == "__main__":
    raise SystemExit(main())
