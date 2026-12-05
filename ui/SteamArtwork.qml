import QtQuick
import Quickshell.Io
import "../kit/FoamyNative.js" as FoamyNative

// One decoder per launcher window. Only instantiated delegates request art.
// Replaced and destroyed requests release their place and any pending result.
Item {
  id: reader

  property var pending: []
  property var activeRequest: null
  readonly property string pluginDir: FoamyNative.localPath(Qt.resolvedUrl(".."))

  function request(owner, path) {
    reader.pending = reader.pending.filter(job => job.owner !== owner)
    if (reader.activeRequest && reader.activeRequest.owner === owner) {
      reader.activeRequest.owner = null
      // timeout forwards TERM to the helper; its bounded children die with it.
      if (proc.startedOk)
        proc.signal(15)
    }
    if (path) {
      reader.pending.push({
        owner: owner,
        path: path
      })
      Qt.callLater(reader.start)
    }
  }

  function start() {
    if (reader.activeRequest || proc.running || !reader.pending.length)
      return
    reader.activeRequest = reader.pending.shift()
    proc.startedOk = false
    proc.exec(["/usr/bin/timeout", "--kill-after=1s", "8s"].concat(FoamyNative.command(reader.pluginDir, "foamy-menu-search", ["steam-art", reader.activeRequest.path])))
  }

  property bool unavailableReported: false

  function finish(ok, unavailable) {
    const job = reader.activeRequest
    if (!job)
      return
    reader.activeRequest = null
    if (job.owner && job.owner.path === job.path) {
      if (unavailable && !reader.unavailableReported)
        console.warn("Foamy Menu: Steam artwork helper unavailable")
      reader.unavailableReported = unavailable
      job.owner.url = ok && out.text ? "data:image/bmp;base64," + out.text : ""
      job.owner.finished = true
    }
    Qt.callLater(reader.start)
  }

  Process {
    id: proc
    property bool startedOk: false
    stdout: StdioCollector {
      id: out
    }
    onStarted: {
      startedOk = true
      if (reader.activeRequest && !reader.activeRequest.owner)
        proc.signal(15)
    }
    onExited: function (code, status) {
      reader.finish(code === 0 && status === 0, code === 3 || FoamyNative.unavailable(code))
    }
    onRunningChanged: if (!running && !startedOk)
      reader.finish(false, true)
  }
}
