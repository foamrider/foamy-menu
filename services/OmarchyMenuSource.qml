import QtQuick
import Quickshell
import Quickshell.Io
import "../core/OmarchyMenu.js" as OmarchyMenu
import "../kit"

Item {
  id: source

  property string omarchyPath: Quickshell.env("OMARCHY_PATH") || "/usr/share/omarchy"
  readonly property string defaultPath: source.omarchyPath + "/default/omarchy/omarchy-menu.jsonc"
  readonly property string userPath: Quickshell.env("HOME") + "/.config/omarchy/extensions/omarchy-menu.jsonc"

  property var defaultItems: []
  property var userItems: []
  // Omarchy's own menu translations for the picked language (4.5), and the
  // catalogPath they were read from.
  property var catalog: ({})
  property string catalogFrom: ""
  readonly property string catalogPath: FoamyI18n.language !== "en" ? source.omarchyPath + "/default/i18n/" + FoamyI18n.language + "/menu.json" : ""
  property var tree: OmarchyMenu.buildTree([], [])
  property var guards: OmarchyMenu.parseGuardOutput("")
  property var providerItems: ({})
  property bool loading: guardProc.running || providerProc.running
  property int revision: 0
  property var guardCompiler: null
  // Each guard batch and provider list runs under coreutils timeout: at this
  // deadline its whole process group (the batch's background groups too)
  // gets SIGKILL, which ends timeout as well. SIGTERM first would not do:
  // timeout exits as soon as bash dies of it, and never sends its later
  // SIGKILL to a group that ignores SIGTERM. A batch that ends that way
  // fails and keeps the previous results; so does a provider list.
  property string commandTimeout: "10s"

  signal message(string level, string text, var metadata)

  function createGuardCompiler() {
    try {
      var path = source.omarchyPath + "/shell/plugins/menu/MenuModel.js";
      var url = "file://" + path.split("/").map(encodeURIComponent).join("/")
      source.guardCompiler = Qt.createQmlObject("import QtQml\nimport " + JSON.stringify(url) + " as Stock\n" + "QtObject { function compile(items) { return Stock.guardScript(items) } }", source, "OmarchyGuardCompiler")
    } catch (error) {
      source.guardCompiler = null
    }
  }

  Component.onCompleted: {
    source.createGuardCompiler()
    source.refresh()
  }
  Component.onDestruction: if (source.guardCompiler)
    source.guardCompiler.destroy()

  function guardItems(tree) {
    var items = Object.create(null)
    for (var i = 0; i < tree.order.length; i++) {
      var id = tree.order[i]
      if (!Object.prototype.hasOwnProperty.call(tree.items, id))
        continue
      var item = tree.items[id]
      if (item && /^[A-Za-z0-9._-]+$/.test(item.id))
        items[item.id] = item
    }
    return items
  }

  // The stock menu's own MenuModel.js builds the guard batch, so Foamy runs
  // the same conditions the stock menu does. When that file is missing,
  // doesn't compile, throws or returns no script (a changed or broken host
  // install), OmarchyMenu.guardScript builds an equivalent batch instead, so
  // entries keep their when/checked/disabled conditions.
  function compileGuards(tree, items) {
    if (source.guardCompiler) {
      try {
        var script = source.guardCompiler.compile(items)
        if (typeof script === "string")
          return script
      } catch (error) {}
      source.guardCompiler.destroy()
      source.guardCompiler = null
    }
    return OmarchyMenu.guardScript(tree)
  }

  function guardKeys(items) {
    var keys = []
    for (var id in items) {
      if (items[id].when)
        keys.push(id + ":w")
      if (items[id].checked)
        keys.push(id + ":c")
      if (items[id].disabled)
        keys.push(id + ":d")
    }
    return keys
  }

  function finishGuards(exitCode, exitStatus) {
    var tree = guardProc.requestTree
    var expected = guardProc.expectedGuards
    guardProc.requestTree = null
    guardProc.expectedGuards = []
    if (!tree)
      return
    if (tree !== source.tree) {
      source.refresh()
      return
    }
    if (exitCode !== 0 || exitStatus !== 0) {
      source.message("warning", "Menu guard refresh failed; keeping previous results.", null)
      return
    }
    var received = Object.create(null)
    var lines = guardProc.collected.split("\n")
    for (var i = 0; i < lines.length; i++) {
      // Guard rows look like system.lock:w:1, with one row per requested condition.
      var match = /^([A-Za-z0-9._-]+:[wcd]):[01]$/.exec(lines[i].trim())
      if (match)
        received[match[1]] = true
    }
    for (var j = 0; j < expected.length; j++) {
      if (!received[expected[j]]) {
        source.message("warning", "Menu guard refresh was incomplete; keeping previous results.", null)
        return
      }
    }
    source.guards = OmarchyMenu.parseGuardOutput(guardProc.collected)
    source.revision++
  }

  function rebuild() {
    var tree = OmarchyMenu.buildTree(OmarchyMenu.applyCatalog(source.defaultItems, source.catalog), source.userItems)
    // Only the provider that produced a row can keep its action during a refresh.
    var kept = Object.create(null)
    for (let id in source.providerItems) {
      const before = source.tree.items[id]
      const after = tree.items[id]
      if (before && after && before.provider === after.provider)
        kept[id] = source.providerItems[id]
    }
    source.providerItems = kept
    // A reused id can have a new condition or parent. Only this tree can grant it.
    source.guards = OmarchyMenu.parseGuardOutput("")
    source.tree = tree
    source.revision++
    source.refresh()
  }

  function refresh() {
    if (!guardProc.running) {
      var items = source.guardItems(source.tree)
      var script = source.compileGuards(source.tree, items)
      if (script) {
        guardProc.collected = ""
        guardProc.requestTree = source.tree
        guardProc.expectedGuards = source.guardKeys(items)
        guardProc.command = source.bounded(["bash", "-lc", script])
        guardProc.running = true
      }
    }
    if (!providerProc.running) {
      source.providerTree = source.tree
      source.providerQueue = source.providerMenus()
      source.startNextProvider()
    }
  }

  function bounded(argv) {
    return ["timeout", "--signal=KILL", source.commandTimeout, "bash", "-o", "pipefail", "-c", '"$@" | { ' + OmarchyMenu.limitOutput + '; }', "foamy-menu"].concat(argv)
  }

  function providerMenus() {
    var out = []
    for (var i = 0; i < source.tree.order.length; i++) {
      var item = source.tree.items[source.tree.order[i]]
      if (item.provider && OmarchyMenu.PROVIDERS[item.provider])
        out.push(item.id)
    }
    return out
  }

  property var providerQueue: []
  property var pendingProviderItems: ({})
  // The tree the queue and the pending lists were made for.
  property var providerTree: null

  // A menu file or catalog read again while lists run gives a new tree,
  // which can drop, add or change provider menus. Queue the current tree's
  // provider menus again, but keep a list this run already has for a menu
  // whose provider is unchanged: a list depends only on its provider.
  function requeueProviders() {
    var menus = source.providerMenus()
    var kept = ({})
    var queue = []
    for (let i = 0; i < menus.length; i++) {
      let id = menus[i]
      let before = source.providerTree.items[id]
      if (before && before.provider === source.tree.items[id].provider && Object.prototype.hasOwnProperty.call(source.pendingProviderItems, id))
        kept[id] = source.pendingProviderItems[id]
      else
        queue.push(id)
    }
    source.providerTree = source.tree
    source.providerQueue = queue
    source.pendingProviderItems = kept
  }

  function startNextProvider() {
    if (source.providerTree !== source.tree)
      source.requeueProviders()
    if (source.providerQueue.length === 0) {
      source.providerItems = source.pendingProviderItems
      source.pendingProviderItems = ({})
      source.revision++
      return
    }
    var menuId = source.providerQueue[0]
    source.providerQueue = source.providerQueue.slice(1)
    var spec = OmarchyMenu.PROVIDERS[source.tree.items[menuId].provider]
    providerProc.menuId = menuId
    providerProc.collected = ""
    providerProc.command = source.bounded(["bash", "-lc", spec.script])
    providerProc.running = true
  }

  // The one way a provider list ends: exited or couldn't start. A second call
  // for the same run (running -> false after exited()) finds no menuId. A
  // list that failed, timed out, was killed or never started keeps the
  // previous one.
  function finishProvider(ok) {
    var menuId = providerProc.menuId
    if (menuId === "")
      return
    providerProc.menuId = ""
    var item = source.providerTree.items[menuId]
    if (item) {
      var next = ({})
      for (var k in source.pendingProviderItems)
        next[k] = source.pendingProviderItems[k]
      next[menuId] = ok ? OmarchyMenu.providerItems(menuId, item.provider, providerProc.collected) : (source.providerItems[menuId] || [])
      source.pendingProviderItems = next
    }
    source.startNextProvider()
  }

  // A read in the middle of a write (an update, a checkout, an editor's
  // save) can be empty or unparseable: such a read keeps the file's previous
  // rows, as the stock menu does. The shipped menu is never empty, so an
  // empty read of it counts as one; an empty extension file is the user's.
  function load(which, text) {
    var path = which === "user" ? source.userPath : source.defaultPath
    var parsed = OmarchyMenu.parse(text)
    if (parsed.error) {
      source.message("warning", "ignoring unreadable " + path + ": " + parsed.error, null)
      return
    }
    if (which !== "user" && parsed.items.length === 0) {
      source.message("warning", "ignoring empty " + path, null)
      return
    }
    if (which === "user")
      source.userItems = parsed.items
    else
      source.defaultItems = parsed.items
    source.rebuild()
  }

  function setCatalog(catalog) {
    source.catalog = catalog
    source.catalogFrom = source.catalogPath
    source.rebuild()
  }

  // Omarchy writes its translations again on an update, and a read in the
  // middle of that can be empty or cut short. Such a read keeps the catalog
  // read from the same file before, so the Omarchy rows stay translated; a
  // first read of another language's file leaves no catalog, as a missing
  // file does.
  function loadCatalog(text) {
    var parsed = OmarchyMenu.parseCatalog(text)
    if (parsed.error) {
      source.message("warning", "ignoring unreadable " + source.catalogPath + ": " + parsed.error, null)
      if (source.catalogFrom === source.catalogPath)
        return
    }
    source.setCatalog(parsed.catalog)
  }

  Process {
    id: guardProc
    property string collected: ""
    property var requestTree: null
    property var expectedGuards: []
    stdout: SplitParser {
      onRead: function (line) {
        guardProc.collected += line + "\n"
      }
    }
    onExited: function (exitCode, exitStatus) {
      source.finishGuards(exitCode, exitStatus)
    }
    // After exited() (or a restart from it) this finds no request. Without
    // exited() before it the batch never started: keep the previous results.
    onRunningChanged: if (!running)
      source.finishGuards(-1, 1)
  }

  Process {
    id: providerProc
    property string menuId: ""
    property string collected: ""
    stdout: SplitParser {
      onRead: function (line) {
        providerProc.collected += line + "\n"
      }
    }
    // Only exit 0 is a whole list: at the deadline timeout is SIGKILLed with
    // its group (a crash exit), and it exits 125-127 or 128 + a signal when
    // bash failed or was killed.
    onExited: function (exitCode, exitStatus) {
      source.finishProvider(exitStatus === 0 && exitCode === 0)
    }
    onRunningChanged: if (!running)
      source.finishProvider(false)
  }

  FileView {
    path: source.defaultPath
    watchChanges: true
    printErrors: false
    onFileChanged: reload()
    onLoaded: source.load("default", text())
    // The previous rows stay, as for an empty read.
    onLoadFailed: source.message("error", "Omarchy menu not found at " + source.defaultPath, null)
  }

  FileView {
    path: source.catalogPath
    watchChanges: true
    printErrors: false
    onFileChanged: reload()
    onLoaded: source.loadCatalog(text())
    onLoadFailed: source.setCatalog(({}))
  }
  onCatalogPathChanged: if (!source.catalogPath)
    source.setCatalog(({}))

  FileView {
    path: source.userPath
    watchChanges: true
    printErrors: false
    onFileChanged: reload()
    onLoaded: source.load("user", text())
    onLoadFailed: source.load("user", "")
  }
}
