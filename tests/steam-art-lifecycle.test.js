const test = require("node:test")
const assert = require("node:assert/strict")
const fs = require("node:fs")
const os = require("node:os")
const path = require("node:path")
const { spawnSync } = require("node:child_process")
const { isolatedQs } = require("./qs-sandbox.js")

const options = { skip: !process.env.OMACAST_QML_RUNNER }
test("retiring a thumbnail stops its process tree and starts the visible replacement", options, t => exercise(t, false))
test("hiding the launcher releases retained artwork and reopening starts visible artwork", options, t => exercise(t, true))

function exercise(t, retain) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "menu-art-"))
  t.after(() => fs.rmSync(root, { recursive: true, force: true }))
  const { env } = isolatedQs(root)
  for (const file of ["ui/SteamArtwork.qml", "ui/SteamThumbnail.qml", "kit/FoamyNative.js"]) {
    fs.mkdirSync(path.join(root, path.dirname(file)), { recursive: true })
    fs.copyFileSync(path.join(__dirname, "..", file), path.join(root, file))
  }
  const bin = path.join(root, "bin", os.machine())
  fs.mkdirSync(bin, { recursive: true })
  env.ART_PIDS = path.join(root, "pids")
  fs.writeFileSync(env.ART_PIDS, "")
  fs.writeFileSync(path.join(bin, "foamy-menu-search"), `#!/bin/sh
case "$2" in
  retired)
    sleep 60 &
    echo "$$ $!" > "$ART_PIDS"
    wait
    ;;
  visible) printf 'T0s=' ;;
  rejected) exit 1 ;;
  unavailable) exit 3 ;;
esac
`, { mode: 0o755 })
  const shell = path.join(root, "shell.qml")
  fs.writeFileSync(shell, `import QtQuick
import Quickshell
import Quickshell.Io
import "ui"
ShellRoot {
  id: scene
  property bool shown: true
  SteamArtwork { id: worker; enabled: scene.shown }
  Loader { id: old; sourceComponent: SteamThumbnail { worker: scene.workerItem; path: "retired" } }
  readonly property var workerItem: worker
  SteamThumbnail {
    id: next
    worker: scene.workerItem
    onFinishedChanged: {
      if (!finished) return
      if (path === "visible") {
        console.log("REPLACED", Date.now() - scene.retiredAt, url === "data:image/bmp;base64,T0s=")
        path = "rejected"
      } else if (path === "rejected") {
        console.log("REJECTED", url === "")
        path = "unavailable"
      } else {
        console.log("UNAVAILABLE", url === "")
        Qt.quit()
      }
    }
  }
  FileView { id: pids; path: Quickshell.env("ART_PIDS"); blockLoading: true }
  property double retiredAt: 0
  Timer {
    running: !scene.retiredAt
    repeat: true
    interval: 20
    onTriggered: {
      pids.reload()
      if (pids.text().trim()) {
        scene.retiredAt = Date.now()
        ${retain ? `scene.shown = false
        next.path = "visible"
        reopen.start()` : `old.active = false
        next.path = "visible"` }
      }
    }
  }
  Timer {
    id: reopen
    interval: 20
    repeat: true
    onTriggered: {
      if (worker.activeRequest) return
      if (next.finished || !old.active) Qt.quit()
      old.item.path = ""
      stop()
      scene.shown = true
    }
  }
}`)
  const result = spawnSync(process.env.OMACAST_QML_RUNNER, ["-p", shell], { cwd: root, env, encoding: "utf8", timeout: 12000 })
  assert.ifError(result.error)
  const output = result.stdout + result.stderr
  assert.equal(result.status, 0, output)
  const latency = output.match(/REPLACED (\d+) true/)
  assert.ok(latency && Number(latency[1]) < 2500, output)
  assert.match(output, /REJECTED true/)
  assert.match(output, /UNAVAILABLE true/)
  assert.equal((output.match(/Steam artwork helper unavailable/g) || []).length, 1, output)
  const pids = fs.readFileSync(env.ART_PIDS, "utf8").trim().split(" ")
  assert.equal(pids.length, 2)
  for (const pid of pids) {
    const stat = "/proc/" + pid + "/stat"
    if (fs.existsSync(stat)) assert.match(fs.readFileSync(stat, "utf8"), /\) Z /, "retired artwork process still running")
  }
  t.diagnostic("visible replacement completed in " + latency[1] + " ms")
}
