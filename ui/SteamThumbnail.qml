import QtQuick

QtObject {
  id: thumbnail

  property SteamArtwork worker
  property string path
  readonly property string requestedPath: worker && worker.enabled ? path : ""
  property string url
  property bool finished: false

  function refresh() {
    thumbnail.url = ""
    thumbnail.finished = false
    if (thumbnail.worker)
      thumbnail.worker.request(thumbnail, thumbnail.requestedPath)
  }

  onRequestedPathChanged: refresh()
  Component.onCompleted: refresh()
  Component.onDestruction: if (worker)
    worker.request(thumbnail, "")
}
