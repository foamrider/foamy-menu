pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Wayland
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "../core/RootSearch.js" as RootSearch
import "../core/Rows.js" as Rows
import "../core/Scopes.js" as Scopes
import "../core/QueryEdit.js" as QueryEdit
import "../kit"

// The shell's own full-screen overlay (qs.Ui.OverlayWindow, as the stock
// menu uses): a fresh layer surface on the focused monitor each time it is
// shown, its content revealed once the output's scale arrives, overlay layer
// and exclusive keyboard focus. The layer namespace stays "foamy-menu":
// AppFocuser waits for it to unmap before focusing an app's window.
OverlayWindow {
  id: window

  required property var backend
  property var appLibrary: null
  property string brandIcon: "\u{f08c7}"
  property string brandFont: Style.font.family
  property int minimumWidth: 0
  readonly property alias cardItem: card
  readonly property bool busy: window.shown && window.backend.loading
  readonly property int loadingFeedbackDelay: 500
  property bool loadingVisible: false

  onBusyChanged: {
    window.loadingVisible = false
    if (window.busy)
      loadingDelay.restart()
    else
      loadingDelay.stop()
  }

  Timer {
    id: loadingDelay
    interval: window.loadingFeedbackDelay
    onTriggered: window.loadingVisible = window.busy
  }

  SteamArtwork {
    id: steamReader
    enabled: window.shown
  }

  signal dismissRequested

  WlrLayershell.namespace: "foamy-menu"

  readonly property var general: {
    window.backend.storeRevision
    window.backend.settings
    var r = window.backend.ready ? window.backend.callSync("settings.getGeneralSettings", null) : null
    return r && r.ok ? r.data : ({
        uiZoom: 1,
        windowMode: "expanded",
        escapeKeyBehavior: "pop-back-or-close",
        popToRootTimeout: 90,
        navigationBindings: "emacs"
      })
  }
  readonly property real zoom: window.general.uiZoom > 0 ? window.general.uiZoom : 1
  function px(value) {
    return Math.round(Style.space(value) * window.zoom)
  }

  readonly property var look: ({
      background: Commons.Color.menu.background,
      foreground: Commons.Color.menu.text,
      accent: Commons.Color.menu.selectedText,
      selectedBackground: Commons.Color.menu.selectedBackground,
      fontFamily: Style.font.menuFamily
    })
  readonly property var borderSpec: Border.surfaceSpec("menu", "border", Commons.Color.menu.border, Math.max(1, Style.space(2)))

  property var stack: [
    {
      kind: "root",
      title: "Foamy Menu",
      query: ""
    }
  ]
  readonly property var view: window.stack[window.stack.length - 1]
  property string query: ""
  property int selectedIndex: -1
  property var selectedRow: null
  property int searchSerial: 0
  property bool searchPending: false
  property var toast: null
  property int historyIndex: -1
  // Alt is held: a row with an Omarchy `alt:` stand-in shows and runs it.
  // The keys set it (handleKey, handleKeyRelease), and so does a click's own
  // modifiers. It drops when keyCatcher loses keyboard focus (hiding the
  // launcher does too), where the release would never arrive.
  property bool altHeld: false

  // The one popup over the card (setOverlay owns it): kind "" (none),
  // "actions" (Ctrl+K), "filter" (Ctrl+P, RootSearch.FILTERS), "toast"
  // (Ctrl+T, the toast's actions) or "about" (Ctrl+Shift+K). Actions and
  // About describe the row they opened on: they keep its snapshot (row) and
  // what was read for it (actions, rows), so a selection that moves under
  // them never changes what they show or run.
  // The confirm alert is a modal above it, and the toast is the footer's
  // status, not a popup.
  property string rootFilter: "all"
  property var overlay: ({
      kind: ""
    })
  property var alert: null
  // A row-bound popup or the alert keeps the selection: the pointer does not
  // move it and candidate-list refreshes wait until they close.
  readonly property bool selectionHeld: !!window.overlay.row || window.alert !== null
  property int heldRevision: 0

  onSelectionHeldChanged: {
    if (window.selectionHeld)
      window.heldRevision = window.backend.candidatesRevision
    else if (window.shown && window.heldRevision !== window.backend.candidatesRevision)
      window.rebuild(false)
  }

  // Navigation bindings (ref 04 §2.8): emacs moves with Ctrl+N (Ctrl+P is the
  // dropdown); vim-motions with Ctrl+J/K, which moves the action panel to
  // Alt+K. Ctrl+B/F (emacs) and Ctrl+H/L (vim-motions) move the search
  // field's cursor, as in Raycast. [D]
  readonly property bool vim: window.general.navigationBindings === "vim-motions"
  readonly property string actionPanelKeys: window.vim ? "Alt K" : "Ctrl K"

  // Plain English text in the picked language (FoamyI18n catalogs, keyed by it).
  function t(text, values) {
    return FoamyI18n.t(String(text || ""), values)
  }

  readonly property bool atRoot: window.stack.length === 1
  // Compact mode shows only the search field until there is more to show:
  // typed text, or a toast. The toast is in the footer, and its Ctrl T
  // actions open above it, so the whole card shows while it is up.
  readonly property bool compact: window.general.windowMode === "compact" && window.atRoot && !window.query && !window.toast
  // The scope on screen: whether its items loaded, its failure, texts and layout.
  readonly property var scopeState: {
    window.backend.candidatesRevision
    return window.view.kind === "scope" ? window.backend.scopeState(window.view.scopeId) : null
  }
  // A scope state whose load failed with no items to show instead: its empty
  // view says why. emptyText calls this on the state it read, not on
  // scopeFailed: when the view changes, emptyText can run before
  // scopeFailed is updated.
  function failedLoad(s) {
    return !!s && !!s.failure && !s.loaded
  }
  readonly property bool scopeFailed: window.failedLoad(window.scopeState)
  // The Apps view lays the same rows out as an icon grid, and so does a scope
  // whose layout is "icons" or "covers" (Steam Games).
  readonly property bool gridView: window.view.kind === "apps" || (!!window.scopeState && window.scopeState.layout !== "list")
  readonly property bool coverGrid: !!window.scopeState && window.scopeState.layout === "covers"
  readonly property int gridColumns: grid.columns
  // Views whose search field is a value being typed (no list below).
  readonly property bool editing: window.view.kind === "alias" || window.view.kind === "setting-edit"
  readonly property string placeholder: window.view.kind === "alias" ? window.t("Type an alias, then press ↵") : window.view.kind === "setting-edit" ? window.t("Type a value, then press ↵") : window.view.kind === "settings" ? window.t("Search settings…") : window.view.kind === "apps" ? window.t("Search apps…") : window.view.kind === "scope" ? (window.scopeState && window.scopeState.placeholder ? window.t(window.scopeState.placeholder) : window.t("Search %1…", [window.view.title])) : window.view.kind === "menu" ? window.t("Search %1…", [window.view.title]) : window.view.kind === "calculator-history" ? window.t("Search calculations…") : window.t("Search for apps and commands…")
  // What an empty list says: [title, detail].
  readonly property var emptyText: {
    if (window.view.kind === "alias")
      return [window.view.title, window.t("Typing the alias exactly in the root search puts this command on top. Leave it empty to remove it.")]
    if (window.view.kind === "setting-edit")
      return [window.view.title, window.view.hint || ""]
    if (window.view.kind === "calculator-history" && !window.query)
      return [window.t("No Calculations Yet"), window.t("Type a calculation in the root search, then copy or paste the answer.")]
    if (!window.backend.ready)
      return [window.t("Loading…"), ""]
    var s = window.scopeState
    if (window.failedLoad(s))
      return [window.t("Could not load %1", [window.view.title]), window.t(s.failure, s.failureValues)]
    if (s && !s.loaded)
      return [window.t("Loading…"), ""]
    if (s && !window.query)
      return [s.emptyText ? window.t(s.emptyText) : window.t("Nothing here yet"), ""]
    return [window.t("No results"), ""]
  }

  readonly property int cardWidth: Math.max(0, Math.min(Math.max(px(750), Style.space(minimumWidth)), width - Style.gapsOut * 2))
  readonly property int fullHeight: Math.min(px(window.gridView ? 600 : 475), height - Style.gapsOut * 2)
  readonly property int headerHeight: px(66)
  readonly property int footerHeight: px(42)

  ListModel {
    id: rows
  }

  PointerMoveGate {
    id: pointerGate
    referenceItem: card
  }

  // Opening a popup replaces the open one. The toast's timer stops while
  // its actions are open and starts again once they close, however they do.
  function setOverlay(next) {
    if (next.kind === window.overlay.kind && next.kind === "")
      return
    var leavingToast = window.overlay.kind === "toast" && next.kind !== "toast"
    window.overlay = next
    if (next.kind === "toast")
      toastTimer.stop()
    else if (leavingToast)
      toastTimer.restart()
  }

  function closeOverlay() {
    window.setOverlay({
      kind: ""
    })
  }

  function closePopups() {
    window.closeOverlay()
    window.alert = null
  }

  function prepare(payload) {
    popTimer.stop()
    if (typeof payload.query === "string")
      window.query = payload.query
    window.closePopups()
    window.historyIndex = -1
    window.rebuild(true)
    Qt.callLater(function () {
      keyCatcher.forceActiveFocus()
    })
  }

  onShownChanged: {
    if (window.shown)
      return
    window.searchSerial++
    window.backend.cancelSearch()
    window.searchPending = false
    window.cancelPaste()
    window.closePopups()
    var seconds = Number(window.general.popToRootTimeout)
    if (!(seconds > 0))
      window.popToRoot()
    else {
      popTimer.interval = seconds * 1000
      popTimer.restart()
    }
  }

  Timer {
    id: popTimer
    onTriggered: window.popToRoot()
  }

  function popToRoot() {
    window.closePopups()
    window.stack = [
      {
        kind: "root",
        title: "Foamy Menu",
        query: ""
      }
    ]
    window.query = ""
    window.rootFilter = "all"
    window.rebuild(true)
  }

  function push(next) {
    window.closePopups()
    var saved = window.stack.slice()
    saved[saved.length - 1] = Object.assign({}, window.view, {
      query: window.query,
      selectedIndex: window.selectedIndex
    })
    window.stack = saved.concat([next])
    window.query = next.kind === "alias" || next.kind === "setting-edit" ? (next.value || "") : ""
    window.rebuild(true)
  }

  // Tab in the root search: a scope's keyword ("ssh", "ssh prod") or a
  // selected scope row turns into the scope's tag; text after the keyword
  // becomes the scope's search.
  function tryEnterScope() {
    if (!window.atRoot)
      return false
    var match = Scopes.matchKeyword(window.backend.scopes, window.query)
    if (match) {
      window.enterScope(match.scope.id, match.rest)
      return true
    }
    var id = window.selectedRow ? window.selectedRow.itemId : ""
    if (id.indexOf("scope:") === 0) {
      window.enterScope(id.slice("scope:".length), "")
      return true
    }
    // A "Search Google" row under "Use “…” with…" takes the typed text along.
    if (id.indexOf("scope-query:") === 0) {
      window.enterScope(id.slice("scope-query:".length), window.query)
      return true
    }
    return false
  }

  function enterScope(scopeId, rest) {
    window.query = ""
    window.request({
      id: "scope:" + scopeId,
      action: "open",
      query: ""
    })
    if (window.view.kind === "scope" && rest)
      window.setQuery(rest)
  }

  function pop() {
    if (window.atRoot)
      return
    window.closePopups()
    var next = window.stack.slice(0, -1)
    var top = next[next.length - 1]
    window.stack = next
    window.query = top.query || ""
    window.rebuild(false, top.selectedIndex)
  }

  // Whether the search in flight resets the selection (a new query).
  property bool resetPending: false

  function rebuild(resetSelection, restoreIndex) {
    // A refresh (new candidates, a toast) while a new query's search is still
    // in flight keeps that reset: the selection on screen belongs to the
    // previous query and must not be carried over to the new results.
    if (window.searchPending && window.resetPending)
      resetSelection = true
    window.resetPending = !!resetSelection
    var serial = ++window.searchSerial
    window.backend.cancelSearch()
    pointerGate.reset()
    var keepId = !resetSelection && window.selectedRow ? window.selectedRow.itemId : ""
    window.searchPending = false
    if (window.editing) {
      Rows.update(rows, [])
      window.select(-1)
      return
    }
    window.searchPending = true
    var revision = window.backend.candidatesRevision
    window.backend.searchAsync({
      query: window.query,
      view: window.view,
      filter: window.atRoot ? window.rootFilter : "all"
    }, function (result) {
      if (serial !== window.searchSerial || revision !== window.backend.candidatesRevision)
        return
      window.applySearch(result, keepId, restoreIndex)
      window.searchPending = false
      window.resetPending = false
    })
  }

  function applySearch(result, keepId, restoreIndex) {
    if (!result.ok) {
      Rows.update(rows, [])
      window.showToast("failure", result.error)
      window.select(-1)
      return
    }
    var keepIndex = -1, next = []
    for (var s = 0; s < result.data.length; s++) {
      var section = result.data[s]
      if (section.title || s > 0)
        next.push(window.rowData({
          id: "section:" + section.id,
          title: section.title ? window.t(section.title, section.titleValues) : ""
        }, "section"))
      for (var r = 0; r < section.rows.length; r++) {
        var c = section.rows[r]
        if (c.id === keepId)
          keepIndex = next.length
        next.push(window.rowData(c, c.kind === "calculator" ? "calculator" : "item"))
      }
    }
    Rows.update(rows, next)
    if (restoreIndex >= 0 && restoreIndex < rows.count && window.isSelectable(restoreIndex))
      window.select(restoreIndex)
    else
      window.select(keepIndex >= 0 ? keepIndex : window.nextSelectable(-1, 1))
  }

  function rowData(c, kind) {
    return {
      rowKind: kind,
      itemId: String(c.id || ""),
      shownMenuIdentity: c.menuIdentity || "",
      title: String(c.title || ""),
      subtitle: String(c.subtitle || ""),
      glyph: String(c.glyph || ""),
      glyphFont: String(c.glyphFont || ""),
      iconName: String(c.iconName || ""),
      steamIconPath: String(c.steamIconPath || ""),
      steamCoverPath: String(c.steamCoverPath || ""),
      image: String(c.image || ""),
      cover: String(c.cover || ""),
      fallbackIcon: String(c.fallbackIcon || ""),
      typeLabel: c.typeLabel ? window.t(c.typeLabel, c.typeLabelValues || undefined) : "",
      isSetting: c.kind === "setting",
      alias: String(c.alias || ""),
      checked: !!c.checked,
      disabled: !!c.disabled,
      favorite: typeof c.favoriteOrder === "number",
      altItemId: c.alt ? String(c.alt.id) : "",
      altShownMenuIdentity: c.alt ? String(c.alt.menuIdentity || "") : "",
      altChecked: !!(c.alt && c.alt.checked),
      altTitle: c.alt ? String(c.alt.title || "") : "",
      altGlyph: c.alt ? String(c.alt.glyph || "") : "",
      altGlyphFont: c.alt ? String(c.alt.glyphFont || "") : "",
      calcResult: String(c.calcResult || ""),
      calcContext: c.calcContext ? window.t(c.calcContext, c.calcContextValues) : ""
    }
  }

  function isSelectable(index) {
    var kind = rows.get(index).rowKind
    return kind === "item" || kind === "calculator"
  }

  function nextSelectable(from, direction) {
    for (var i = from + direction; i >= 0 && i < rows.count; i += direction)
      if (window.isSelectable(i))
        return i
    return -1
  }

  // fromPointer: the mouse moved onto the row, which is on screen already;
  // scrolling it fully into view would jump the list under the pointer.
  function select(index, fromPointer) {
    if (index !== window.selectedIndex) {
      var previous = list.itemAtIndex(window.selectedIndex)
      if (previous)
        previous.selected = false
    }
    window.selectedIndex = index
    var current = list.itemAtIndex(index)
    if (current)
      current.selected = true
    window.selectedRow = Rows.snapshot(rows, index)
    if (fromPointer)
      return
    if (window.gridView) {
      if (index >= 0)
        grid.positionViewAtIndex(index, GridView.Contain)
      if (index === window.nextSelectable(-1, 1))
        grid.positionViewAtBeginning()
      return
    }
    if (index >= 0)
      list.positionViewAtIndex(index, ListView.Contain)
    if (index === window.nextSelectable(-1, 1))
      list.positionViewAtBeginning()
  }

  function move(delta) {
    pointerGate.reset()
    if (window.selectedIndex < 0) {
      window.select(window.nextSelectable(-1, 1))
      return
    }
    var step = delta > 0 ? 1 : -1
    var target = window.selectedIndex
    for (var n = 0; n < Math.abs(delta); n++) {
      var next = window.nextSelectable(target, step)
      if (next < 0)
        break
      target = next
    }
    window.select(target)
  }

  function jumpSection(direction) {
    var i = window.selectedIndex
    for (i += direction; i >= 0 && i < rows.count; i += direction)
      if (rows.get(i).rowKind === "section")
        break
    if (direction < 0) {
      for (i -= 1; i >= 0; i--)
        if (rows.get(i).rowKind === "section")
          break
    }
    var first = window.nextSelectable(Math.max(-1, i), 1)
    if (first >= 0)
      window.select(first)
  }

  function nthItem(n) {
    var seen = 0
    for (var i = 0; i < rows.count; i++) {
      if (!window.isSelectable(i))
        continue
      if (++seen === n)
        return i
    }
    return -1
  }

  function actionsForSelected() {
    if (window.searchPending || !window.selectedRow)
      return []
    var r = window.backend.callSync("rootSearch.getActions", {
      id: window.selectedRow.itemId
    })
    return r.ok ? r.data : []
  }

  // index: a clicked row, selected first. Without one, an open Actions
  // panel runs on the row it lists, else the selected row does.
  function perform(actionId, index, alternate, scopeActionIdentity) {
    if (window.searchPending)
      return
    const clicked = index !== undefined && index >= 0
    if (clicked)
      window.select(index)
    // Closing Actions can refresh the rows. Dispatch the row the user saw.
    const held = !clicked && window.overlay.kind === "actions" ? window.overlay : null
    const row = held ? held.row : window.selectedRow
    if (!row)
      return
    const shownScopeActionIdentity = held ? held.actions.find(a => a.id === actionId)?.scopeActionIdentity : scopeActionIdentity
    window.closeOverlay()
    // With Alt held the row shows its stand-in, so opening it runs the
    // stand-in under its own id: that id picks the confirmation, and its
    // identity is checked as any row's is.
    const alt = actionId === "open" && alternate === true && row.altItemId !== ""
    window.request({
      id: alt ? row.altItemId : row.itemId,
      action: actionId,
      shownScopeActionIdentity: shownScopeActionIdentity,
      shownMenuIdentity: alt ? row.altShownMenuIdentity : row.shownMenuIdentity,
      altFrom: alt ? {
        id: row.itemId,
        menuIdentity: row.shownMenuIdentity
      } : null,
      query: window.query
    })
  }

  function request(payload) {
    var r = window.backend.callSync("rootSearch.performAction", payload)
    if (!r.ok) {
      window.showToast("failure", r.error)
      return
    }
    var outcome = r.data || {}
    if (outcome.confirm) {
      var spec = Object.assign({}, outcome.confirm, {
        title: window.t(outcome.confirm.title),
        message: window.t(outcome.confirm.message),
        primary: window.t(outcome.confirm.primary)
      })
      window.alert = {
        spec: spec,
        payload: payload
      }
      return
    }
    if (outcome.push) {
      window.push(outcome.push)
      return
    }
    if (outcome.pop) {
      window.pop()
      return
    }
    if (outcome.close) {
      if (outcome.hud)
        window.hud(outcome.hud)
      window.dismissRequested()
      if (window.atRoot)
        window.setQuery("")
      return
    }
    if (outcome.toast)
      window.showToast(outcome.toast.style, outcome.toast.title, outcome.toast.actions)
    window.rebuild(false)
  }

  function confirmAlert() {
    var payload = Object.assign({}, window.alert.payload, {
      confirmed: true
    })
    window.alert = null
    window.request(payload)
  }

  function performNth(n, alternate) {
    var list = window.actionsForSelected()
    if (list.length > n)
      window.perform(list[n].id, undefined, alternate, list[n].scopeActionIdentity)
  }

  function performIfOffered(actionIds) {
    var list = window.actionsForSelected()
    for (var i = 0; i < list.length; i++)
      if (actionIds.indexOf(list[i].id) >= 0) {
        window.perform(list[i].id, undefined, undefined, list[i].scopeActionIdentity)
        return true
      }
    return false
  }

  function toggleActionPanel() {
    if (window.overlay.kind === "actions") {
      window.closeOverlay()
      return
    }
    var actions = window.actionsForSelected().map(function (a) {
      return Object.assign({}, a, {
        title: window.t(a.title)
      })
    })
    if (actions.length === 0)
      return
    window.setOverlay({
      kind: "actions",
      row: window.selectedRow,
      actions: actions
    })
    actionPanel.item.filter = ""
  }

  // The header's filter button opens the list over any other popup.
  function toggleDropdown() {
    if (window.overlay.kind === "filter") {
      window.closeOverlay()
      return
    }
    if (!window.atRoot)
      return
    window.setOverlay({
      kind: "filter"
    })
    dropdown.item.filter = ""
    var at = RootSearch.FILTERS.map(function (f) {
      return f.id
    }).indexOf(window.rootFilter)
    dropdown.item.selectedIndex = Math.max(0, at)
  }

  function setRootFilter(id) {
    window.closeOverlay()
    if (window.rootFilter === id)
      return
    window.rootFilter = id
    window.rebuild(true)
  }

  function toggleAbout() {
    if (window.overlay.kind === "about" || !window.selectedRow) {
      window.closeOverlay()
      return
    }
    var r = window.backend.callSync("rootSearch.getItemInfo", {
      id: window.selectedRow.itemId,
      query: window.query
    })
    if (!r.ok) {
      window.showToast("failure", r.error)
      return
    }
    if (r.data.length === 0)
      return
    window.setOverlay({
      kind: "about",
      row: window.selectedRow,
      rows: r.data.map(function (row) {
        return {
          label: window.t(row.label),
          value: row.values ? window.t(row.value, row.values) : row.label === "Type" ? window.t(row.value) : row.value
        }
      })
    })
  }

  function toggleToastPanel() {
    if (window.overlay.kind === "toast") {
      window.closeOverlay()
      return
    }
    if (!window.toast || !window.toast.actions.length)
      return
    window.setOverlay({
      kind: "toast"
    })
    toastPanel.item.filter = ""
  }

  // A toast action is a copy or a backend call (Backend.performAction's
  // toast.actions), with `done` as the success toast.
  function runToastAction(actionId) {
    var action = (window.toast ? window.toast.actions : []).filter(function (a) {
      return a.id === actionId
    })[0]
    window.closeOverlay()
    if (!action)
      return
    if (action.copy !== undefined) {
      window.backend.copyText(action.copy)
      window.showToast("success", "Copied to Clipboard")
      return
    }
    var r = window.backend.callSync(action.call.method, action.call.data)
    if (!r.ok) {
      window.showToast("failure", r.error)
      return
    }
    window.toast = null
    window.rebuild(false)
    if (action.done)
      window.showToast("success", action.done)
  }

  function openSettings() {
    if (window.view.kind === "settings")
      return
    if (window.view.kind === "setting-edit") {
      window.pop()
      return
    }
    window.query = ""
    window.request({
      id: "builtin:settings",
      action: "open",
      query: ""
    })
  }

  function saveSettingEdit() {
    window.request({
      id: "setting:" + window.view.key,
      action: "set",
      value: window.query
    })
  }

  function saveAlias() {
    var r = window.backend.callSync("settings.updateCommandSettings", {
      commandId: window.view.commandId,
      alias: window.query
    })
    if (!r.ok) {
      window.showToast("failure", r.error)
      return
    }
    var saved = window.query.trim()
    window.pop()
    window.showToast("success", saved ? "Alias saved" : "Alias removed")
    window.rebuild(false)
  }

  // A failure toast always offers its message to copy (Ctrl+T).
  function showToast(style, title, actions) {
    var list = (actions || []).slice()
    if (style === "failure")
      list.push({
        id: "copy-error",
        title: "Copy Error Message",
        copy: String(title || "")
      })
    if (window.overlay.kind === "toast")
      window.closeOverlay()
    window.toast = {
      style: style,
      title: window.t(title),
      actions: list.map(function (a) {
        return Object.assign({}, a, {
          title: window.t(a.title)
        })
      })
    }
    toastTimer.interval = list.length ? 6000 : 2500
    toastTimer.restart()
  }

  Timer {
    id: toastTimer
    interval: 2500
    onTriggered: if (window.overlay.kind !== "toast")
      window.toast = null
  }

  function hud(text) {
    Quickshell.execDetached(["omarchy-shell", "osd", "show", JSON.stringify({
        icon: "\uf00c",
        message: window.t(text),
        // foamy-lint: allow bare-duration — how long the OSD stays up, not motion
        duration: 1500
      })])
  }

  function setQuery(next) {
    if (window.query === next)
      return
    window.query = next
    window.historyIndex = -1
    window.rebuild(true)
  }

  // The search field's cursor (core/QueryEdit.js). Any other change of the
  // query (a view, history, a scope keyword) puts it at the end.
  property int cursorPos: 0
  property bool keepCursor: false
  onQueryChanged: {
    window.editRevision++
    if (!window.keepCursor)
      window.cursorPos = window.query.length
  }

  // Applies a QueryEdit result: the text (searching again when it changed)
  // and the cursor.
  function applyEdit(next) {
    window.keepCursor = true
    window.setQuery(next.text)
    window.keepCursor = false
    window.cursorPos = next.cursor
  }

  function queryState() {
    return QueryEdit.state(window.query, window.cursorPos)
  }

  // Editing and cursor keys for the search field; false for keys it leaves
  // to the list. Plain ←/→ belong to grids (cells) and the settings (values).
  function handleQueryKey(event, ctrl, alt, shift, key) {
    if (alt || (event.modifiers & Qt.MetaModifier))
      return false
    var s = window.queryState()
    var arrowsMoveCursor = window.editing || (!window.gridView && window.view.kind !== "settings")
    var charKey = window.vim ? (key === Qt.Key_H ? -1 : key === Qt.Key_L ? 1 : 0) : (key === Qt.Key_B ? -1 : key === Qt.Key_F ? 1 : 0)
    if (key === Qt.Key_Home && !ctrl) {
      window.applyEdit(QueryEdit.home(s))
      return true
    }
    if (key === Qt.Key_End && !ctrl) {
      window.applyEdit(QueryEdit.end(s))
      return true
    }
    if (ctrl && !shift && (key === Qt.Key_Left || key === Qt.Key_Right)) {
      window.applyEdit(QueryEdit.move(s, key === Qt.Key_Left ? -1 : 1, true))
      return true
    }
    if (!ctrl && !shift && arrowsMoveCursor && (key === Qt.Key_Left || key === Qt.Key_Right)) {
      window.applyEdit(QueryEdit.move(s, key === Qt.Key_Left ? -1 : 1, false))
      return true
    }
    if (ctrl && !shift && charKey) {
      window.applyEdit(QueryEdit.move(s, charKey, false))
      return true
    }
    if (key === Qt.Key_Delete && !shift) {
      window.applyEdit(QueryEdit.deleteForward(s, ctrl))
      return true
    }
    if (!window.query)
      return false
    if (key === Qt.Key_Backspace) {
      window.applyEdit(QueryEdit.backspace(s, ctrl))
      return true
    }
    // Ctrl+U only (Ctrl+Shift+U is Unicode input).
    if (key === Qt.Key_U && event.modifiers === Qt.ControlModifier) {
      window.applyEdit(QueryEdit.killToStart(s))
      return true
    }
    return false
  }

  // Paste reads the clipboard out of process (the kit's FoamyClipboard),
  // never through Qt, so the text arrives later. editRevision counts every
  // change a paste could land in the wrong place after: the query, the
  // cursor, the view, a popup (the action panel, the filter list, the toast
  // actions, About) opening or closing, and a popup filter edit
  // (handlePopupKey).
  // A paste keeps the revision it started at (pasteRevision, -1 for none);
  // a result that finds another one, or the launcher closed, is dropped, so
  // a slow clipboard never overwrites newer typing, even typing since undone.
  property int editRevision: 0
  property int pasteRevision: -1
  onCursorPosChanged: window.editRevision++
  onViewChanged: window.editRevision++
  onOverlayChanged: window.editRevision++
  onAlertChanged: window.editRevision++

  function pasteClipboard() {
    if (clipboardReader.busy)
      return
    window.pasteRevision = window.editRevision
    clipboardReader.start(false)
  }

  function cancelPaste() {
    window.pasteRevision = -1
    clipboardReader.cancel()
  }

  // Whether the paste's result still applies; it is used up either way.
  function takePaste() {
    var current = window.pasteRevision >= 0 && window.pasteRevision === window.editRevision && window.shown
    window.pasteRevision = -1
    return current
  }

  // The text goes where typed text goes: into the filter of the open popup
  // list, in handleKey's order, else into the search field.
  function insertPaste(text) {
    if (!window.takePaste() || !text)
      return
    var list = (window.overlay.kind === "filter" ? dropdown.item : window.overlay.kind === "toast" ? toastPanel.item : window.overlay.kind === "actions" ? actionPanel.item : null) as ActionPanel
    if (list)
      list.filter += text
    else {
      if (window.view.kind === "alias")
        text = text.replace(/\s/g, "")
      window.applyEdit(QueryEdit.insert(window.queryState(), text))
    }
  }

  function pasteFailed(message) {
    if (window.takePaste())
      window.showToast("failure", message)
  }

  FoamyClipboard {
    id: clipboardReader
    onRead: function (text) {
      window.insertPaste(text)
    }
    onFailed: function (message) {
      window.pasteFailed(message)
    }
  }

  function recallHistory(direction) {
    var r = window.backend.callSync("rootSearch.getSearchHistory", null)
    var history = r.ok ? r.data : []
    if (history.length === 0)
      return false
    var next = Math.max(-1, Math.min(history.length - 1, window.historyIndex + direction))
    if (next === window.historyIndex)
      return true
    window.query = next < 0 ? "" : history[next]
    window.rebuild(true)
    window.historyIndex = next
    return true
  }

  function setZoom(value) {
    var z = Math.round(Math.max(0.8, Math.min(1.5, value)) * 10) / 10
    var r = window.backend.callSync("settings.updateGeneralSettings", {
      uiZoom: z
    })
    if (!r.ok)
      window.showToast("failure", r.error)
  }

  function handleEscape(shift) {
    if (window.alert) {
      window.alert = null
      return
    }
    if (window.overlay.kind !== "") {
      window.closeOverlay()
      return
    }
    if (shift) {
      window.popToRoot()
      return
    }
    if (window.general.escapeKeyBehavior === "close-and-pop-to-root") {
      window.dismissRequested()
      window.popToRoot()
      return
    }
    if (window.query && !window.editing)
      window.setQuery("")
    else if (!window.atRoot)
      window.pop()
    else
      window.dismissRequested()
  }

  // -1 up, 1 down or 0, per the navigation bindings. Ctrl+P only moves up
  // inside popups: in the list it opens the dropdown.
  function direction(event, ctrl, alt, inPopup) {
    var key = event.key
    if (!ctrl && !alt && key === Qt.Key_Down)
      return 1
    if (!ctrl && !alt && key === Qt.Key_Up)
      return -1
    if (!ctrl || alt || (event.modifiers & Qt.ShiftModifier))
      return 0
    if (window.vim)
      return key === Qt.Key_J ? 1 : (key === Qt.Key_K ? -1 : 0)
    return key === Qt.Key_N ? 1 : (key === Qt.Key_P && inPopup ? -1 : 0)
  }

  function isActionPanelKey(ctrl, alt, shift, key) {
    if (key !== Qt.Key_K || shift)
      return false
    return window.vim ? alt && !ctrl : ctrl && !alt
  }

  // Keys for a popup list (action panel, dropdown, toast actions).
  function handlePopupKey(event, panel, ctrl, alt) {
    var dir = window.direction(event, ctrl, alt, true)
    if (dir) {
      panel.move(dir)
      return true
    }
    if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
      panel.activateSelected()
      return true
    }
    // A filter edit is an edit a paste in flight must not land after.
    if (Util.editsFilter(event, panel.filter)) {
      panel.filter = Util.editedFilter(event, panel.filter)
      window.editRevision++
      return true
    }
    if (window.isTyping(event)) {
      panel.filter += event.text
      window.editRevision++
      return true
    }
    return true
  }

  // Remapped modifier keys can release Alt under a different key code.
  function handleKeyRelease(event) {
    if (event.key === Qt.Key_Alt || !(event.modifiers & Qt.AltModifier))
      window.altHeld = false
  }

  function handleKey(event) {
    var ctrl = (event.modifiers & Qt.ControlModifier) !== 0
    var shift = (event.modifiers & Qt.ShiftModifier) !== 0
    var alt = (event.modifiers & Qt.AltModifier) !== 0
    var key = event.key
    window.altHeld = key === Qt.Key_Alt || alt
    var enter = key === Qt.Key_Return || key === Qt.Key_Enter

    if (window.alert) {
      if (key === Qt.Key_Escape)
        window.alert = null
      else if (enter)
        window.confirmAlert()
      return true
    }
    if (key === Qt.Key_Escape) {
      window.handleEscape(shift)
      return true
    }
    if (ctrl && (key === Qt.Key_Plus || key === Qt.Key_Equal)) {
      window.setZoom(window.zoom + 0.1)
      return true
    }
    if (ctrl && key === Qt.Key_Minus) {
      window.setZoom(window.zoom - 0.1)
      return true
    }
    if (ctrl && key === Qt.Key_0) {
      window.setZoom(1)
      return true
    }
    if (ctrl && key === Qt.Key_BracketLeft) {
      window.closePopups()
      window.pop()
      return true
    }
    // Ctrl+, opens the settings, as in Raycast.
    if (ctrl && !alt && key === Qt.Key_Comma) {
      window.closePopups()
      window.openSettings()
      return true
    }
    if (window.overlay.kind === "about") {
      if (ctrl && shift && key === Qt.Key_K)
        window.closeOverlay()
      return true
    }
    // Ctrl+V, Ctrl+Shift+V (the terminal habit) and Shift+Insert paste, into
    // an open list's filter or the search field (insertPaste).
    var meta = (event.modifiers & Qt.MetaModifier) !== 0
    if ((key === Qt.Key_V && ctrl && !alt && !meta) || (key === Qt.Key_Insert && shift && !ctrl && !alt && !meta)) {
      window.pasteClipboard()
      return true
    }
    if (window.overlay.kind === "filter") {
      if (ctrl && !shift && key === Qt.Key_P) {
        window.closeOverlay()
        return true
      }
      return window.handlePopupKey(event, dropdown.item, ctrl, alt)
    }
    if (window.overlay.kind === "toast") {
      if (ctrl && key === Qt.Key_T) {
        window.closeOverlay()
        return true
      }
      return window.handlePopupKey(event, toastPanel.item, ctrl, alt)
    }
    if (window.overlay.kind === "actions") {
      if (window.isActionPanelKey(ctrl, alt, shift, key)) {
        window.closeOverlay()
        return true
      }
      return window.handlePopupKey(event, actionPanel.item, ctrl, alt)
    }

    if (window.handleQueryKey(event, ctrl, alt, shift, key))
      return true

    if (window.view.kind === "setting-edit") {
      if (enter) {
        window.saveSettingEdit()
        return true
      }
    } else if (window.view.kind === "alias") {
      if (enter) {
        window.saveAlias()
        return true
      }
      if (key === Qt.Key_Space)
        return true
    } else {
      if (ctrl && shift && key === Qt.Key_K) {
        window.toggleAbout()
        return true
      }
      if (window.isActionPanelKey(ctrl, alt, shift, key)) {
        window.toggleActionPanel()
        return true
      }
      if (ctrl && !shift && key === Qt.Key_P) {
        window.toggleDropdown()
        return true
      }
      if (ctrl && !shift && key === Qt.Key_T) {
        window.toggleToastPanel()
        return true
      }
      // Shift+Enter opens a new window for apps; Enter focuses an open one.
      if (enter && shift && !ctrl && !alt && window.performIfOffered(["open-new"]))
        return true
      if (enter && ctrl && shift) {
        window.performNth(2)
        return true
      }
      if (enter && ctrl) {
        window.performNth(1)
        return true
      }
      if (enter) {
        window.performNth(0, alt)
        return true
      }
      if (key === Qt.Key_Tab && !shift && window.tryEnterScope())
        return true
      if (ctrl && alt && key === Qt.Key_Up) {
        window.performIfOffered(["favorite-up"])
        return true
      }
      if (ctrl && alt && key === Qt.Key_Down) {
        window.performIfOffered(["favorite-down"])
        return true
      }
      if (ctrl && key === Qt.Key_Up) {
        window.jumpSection(-1)
        return true
      }
      if (ctrl && key === Qt.Key_Down) {
        window.jumpSection(1)
        return true
      }
      var dir = window.direction(event, ctrl, alt, false)
      // In the settings, ←/→ change the selected value.
      if (window.view.kind === "settings" && !ctrl && !alt && (key === Qt.Key_Left || key === Qt.Key_Right)) {
        window.performIfOffered([key === Qt.Key_Left ? "setting-previous" : "setting-next"])
        return true
      }
      if (window.gridView) {
        // Left/right step through apps; up/down and paging move by rows.
        if (!ctrl && !alt && key === Qt.Key_Left) {
          window.move(-1)
          return true
        }
        if (!ctrl && !alt && key === Qt.Key_Right) {
          window.move(1)
          return true
        }
        if (dir) {
          window.move(dir * grid.columns)
          return true
        }
        if (key === Qt.Key_PageUp) {
          window.move(-grid.columns * 3)
          return true
        }
        if (key === Qt.Key_PageDown) {
          window.move(grid.columns * 3)
          return true
        }
      }
      if (dir < 0) {
        if (window.atRoot && (window.query === "" || window.historyIndex >= 0) && window.selectedIndex === window.nextSelectable(-1, 1) && window.recallHistory(1))
          return true
        window.move(-1)
        return true
      }
      if (dir > 0) {
        if (window.historyIndex >= 0) {
          window.recallHistory(-1)
          return true
        }
        window.move(1)
        return true
      }
      if (key === Qt.Key_PageUp) {
        window.move(-8)
        return true
      }
      if (key === Qt.Key_PageDown) {
        window.move(8)
        return true
      }
      if (ctrl && shift && key === Qt.Key_F) {
        window.performIfOffered(["favorite-add", "favorite-remove"])
        return true
      }
      if (ctrl && shift && key === Qt.Key_C) {
        window.performIfOffered(["copy-command", "copy-id", "copy-plain", "copy-setting-command"])
        return true
      }
      if (ctrl && shift && key === Qt.Key_D) {
        window.performIfOffered(["delete-all-entries", "clear-history"])
        return true
      }
      if (ctrl && key === Qt.Key_D) {
        window.performIfOffered(["delete-entry", "delete-history"])
        return true
      }
      if (alt && shift && key === Qt.Key_D) {
        window.performIfOffered(["disable"])
        return true
      }
      if (ctrl && key >= Qt.Key_1 && key <= Qt.Key_9) {
        const target = window.nthItem(key - Qt.Key_0)
        if (target >= 0)
          window.perform("open", target, alt)
        return true
      }
    }

    if (key === Qt.Key_Backspace && !window.query && !window.atRoot) {
      window.pop()
      return true
    }
    if (window.isTyping(event)) {
      window.applyEdit(QueryEdit.insert(window.queryState(), event.text))
      return true
    }
    return false
  }

  function isTyping(event) {
    return event.text && event.text.length === 1 && event.text.charCodeAt(0) >= 32 && event.text.charCodeAt(0) !== 127 && !(event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier))
  }

  Connections {
    target: window.backend
    function onNotification(method, data) {
      if (method === "settings.saveFailed" && window.shown)
        window.showToast("failure", data.error)
    }
    function onCandidatesRevisionChanged() {
      if (window.shown && !window.selectionHeld)
        window.rebuild(false)
    }
    // Exchange rates or zone offsets arrived: re-evaluate a calculation on screen.
    function onCalculatorRevisionChanged() {
      if (window.shown && window.overlay.kind !== "actions" && window.query)
        window.rebuild(false)
    }
  }

  MouseArea {
    anchors.fill: parent
    onClicked: if (!window.backend.settings.keepVisibleOnFocusLoss)
      window.dismissRequested()
  }

  BorderSurface {
    id: card
    width: window.cardWidth
    height: window.compact ? window.headerHeight + card.borderTop + card.borderBottom : window.fullHeight
    radius: Math.max(Style.cornerRadius, window.px(8))
    anchors.horizontalCenter: parent.horizontalCenter
    y: Math.max(Style.gapsOut, Math.min(Math.round(window.height / 4), window.height - window.fullHeight - Style.gapsOut))
    color: window.look.background
    borderSpec: window.borderSpec
    clip: true

    MouseArea {
      anchors.fill: parent
      onClicked: {
        window.closePopups()
        keyCatcher.forceActiveFocus()
      }
    }

    Item {
      id: keyCatcher
      anchors.fill: parent
      focus: true
      Keys.priority: Keys.BeforeItem
      Keys.onPressed: function (event) {
        if (window.handleKey(event))
          event.accepted = true
      }
      Keys.onReleased: function (event) {
        window.handleKeyRelease(event)
      }
      onActiveFocusChanged: if (!activeFocus)
        window.altHeld = false
    }

    Item {
      id: header
      anchors.left: parent.left
      anchors.right: parent.right
      anchors.top: parent.top
      anchors.topMargin: card.borderTop
      anchors.leftMargin: card.borderLeft
      anchors.rightMargin: card.borderRight
      height: window.headerHeight

      Item {
        id: lead
        width: window.px(28)
        height: window.px(28)
        anchors.left: parent.left
        anchors.leftMargin: window.px(18)
        anchors.verticalCenter: parent.verticalCenter

        Text {
          anchors.centerIn: parent
          textFormat: Text.PlainText
          text: window.atRoot ? window.brandIcon : "\uf060"
          font.family: window.atRoot ? window.brandFont : window.look.fontFamily
          font.pixelSize: window.atRoot ? window.px(18) : window.px(15)
          color: window.atRoot ? window.look.accent : window.look.foreground
          opacity: window.atRoot ? 1 : 0.7
        }

        MouseArea {
          anchors.fill: parent
          enabled: !window.atRoot
          cursorShape: Qt.PointingHandCursor
          onClicked: window.pop()
        }
      }

      // Room left of the filter button.
      readonly property real queryRoom: (filterButton.visible ? filterButton.x - window.px(12) : header.width - window.px(20)) - queryBox.x

      // The scope's tag, as typed into the search: click or Backspace removes it.
      // A grid scope (Games) shows none, as Apps doesn't.
      Rectangle {
        id: scopeTag
        visible: window.view.kind === "scope" && !window.gridView
        x: lead.x + lead.width + window.px(8)
        anchors.verticalCenter: parent.verticalCenter
        height: window.px(28)
        width: visible ? tagRow.implicitWidth + window.px(18) : 0
        radius: Math.max(Style.cornerRadius, window.px(6))
        color: window.look.selectedBackground
        border.width: 1
        border.color: Util.alpha(window.look.accent, 0.45)

        Row {
          id: tagRow
          anchors.centerIn: parent
          spacing: window.px(6)

          Text {
            visible: text.length > 0
            anchors.verticalCenter: parent.verticalCenter
            textFormat: Text.PlainText
            text: window.view.glyph || ""
            color: window.look.accent
            font.family: window.look.fontFamily
            font.pixelSize: window.px(14)
          }
          Text {
            anchors.verticalCenter: parent.verticalCenter
            textFormat: Text.PlainText
            text: window.view.kind === "scope" ? window.view.title : ""
            color: window.look.accent
            font.family: window.look.fontFamily
            font.pixelSize: Math.round(Style.font.body * window.zoom)
            font.weight: Font.DemiBold
          }
        }

        MouseArea {
          anchors.fill: parent
          cursorShape: Qt.PointingHandCursor
          onClicked: {
            window.pop()
            keyCatcher.forceActiveFocus()
          }
        }
      }

      // The query in a clipped box: a query wider than the room scrolls so
      // the cursor stays in view (QueryEdit.scrollFor), as a text field does.
      Item {
        id: queryBox
        x: (scopeTag.visible ? scopeTag.x + scopeTag.width : lead.x + lead.width) + window.px(12)
        width: Math.min(queryText.implicitWidth, header.queryRoom)
        height: parent.height
        clip: true

        property real scroll: 0
        function keepCursorVisible() {
          queryBox.scroll = QueryEdit.scrollFor(queryBox.scroll, queryFont.advanceWidth(window.query.slice(0, window.cursorPos)), queryFont.advanceWidth(window.query), queryBox.width)
        }
        onWidthChanged: queryBox.keepCursorVisible()
        Connections {
          target: window
          function onQueryChanged() {
            queryBox.keepCursorVisible()
          }
          function onCursorPosChanged() {
            queryBox.keepCursorVisible()
          }
        }

        // Where a prefix of the query ends inside the box.
        function offsetOf(prefix) {
          return queryFont.advanceWidth(prefix) - queryBox.scroll
        }

        FontMetrics {
          id: queryFont
          font: queryText.font
        }

        Text {
          id: queryText
          textFormat: Text.PlainText
          x: -queryBox.scroll
          anchors.verticalCenter: parent.verticalCenter
          text: window.query || window.placeholder
          color: window.look.foreground
          opacity: window.query ? 1 : 0.45
          font.family: window.look.fontFamily
          font.pixelSize: Math.round(Style.font.heading * 1.15 * window.zoom)
        }

        // A click puts the cursor at the nearest character boundary.
        MouseArea {
          anchors.fill: parent
          enabled: window.query.length > 0
          cursorShape: Qt.IBeamCursor
          onClicked: function (mouse) {
            window.applyEdit({
              text: window.query,
              cursor: QueryEdit.indexAt(window.query, mouse.x, queryBox.offsetOf)
            })
            window.closePopups()
            keyCatcher.forceActiveFocus()
          }
        }
      }

      Rectangle {
        id: caret
        readonly property bool atEnd: window.cursorPos >= window.query.length
        width: Math.max(1, Style.space(2))
        height: queryText.font.pixelSize + Style.space(4)
        anchors.verticalCenter: parent.verticalCenter
        x: queryBox.x + (window.query ? queryBox.offsetOf(window.query.slice(0, window.cursorPos)) + (caret.atEnd ? Style.space(1) : -Math.round(caret.width / 2)) : 0)
        color: window.look.accent
        visible: window.shown && window.overlay.kind !== "actions"

        // The caret blinks unless motion is reduced; then it stays lit. It
        // shows solid again whenever it moves.
        Connections {
          target: window
          function onCursorPosChanged() {
            if (caretBlink.running)
              caretBlink.restart()
          }
        }
        SequentialAnimation on opacity {
          id: caretBlink
          running: window.shown && !FoamyMotion.reduceMotion
          loops: Animation.Infinite
          onStopped: caret.opacity = 1
          PropertyAction {
            value: 1
          }
          PauseAnimation {
            duration: FoamyMotion.duration(530)
          }
          PropertyAction {
            value: 0
          }
          PauseAnimation {
            duration: FoamyMotion.duration(530)
          }
        }
      }

      Rectangle {
        id: filterButton
        visible: window.atRoot && !window.compact
        anchors.right: parent.right
        anchors.rightMargin: window.px(16)
        anchors.verticalCenter: parent.verticalCenter
        height: window.px(28)
        width: filterRow.implicitWidth + window.px(20)
        radius: Math.max(Style.cornerRadius, window.px(6))
        color: Util.alpha(window.look.foreground, window.overlay.kind === "filter" ? 0.12 : 0.06)
        border.width: 1
        border.color: Util.alpha(window.look.foreground, 0.12)

        Row {
          id: filterRow
          anchors.centerIn: parent
          spacing: window.px(6)

          Text {
            anchors.verticalCenter: parent.verticalCenter
            textFormat: Text.PlainText
            text: window.t((RootSearch.FILTERS.filter(function (f) {
                return f.id === window.rootFilter
              })[0] || RootSearch.FILTERS[0]).title)
            color: window.look.foreground
            opacity: window.rootFilter === "all" ? 0.7 : 1
            font.family: window.look.fontFamily
            font.pixelSize: Math.round(Style.font.bodySmall * window.zoom)
          }
          Text {
            anchors.verticalCenter: parent.verticalCenter
            textFormat: Text.PlainText
            text: "▾"
            color: window.look.foreground
            opacity: 0.6
            font.pixelSize: Math.round(Style.font.bodySmall * window.zoom)
          }
        }

        MouseArea {
          anchors.fill: parent
          cursorShape: Qt.PointingHandCursor
          onClicked: {
            window.toggleDropdown()
            keyCatcher.forceActiveFocus()
          }
        }
      }

      Rectangle {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: Style.spacing.hairline
        color: Util.alpha(window.look.foreground, 0.12)
        visible: !window.compact
      }
    }

    Item {
      id: body
      visible: !window.compact
      anchors.left: parent.left
      anchors.right: parent.right
      anchors.top: header.bottom
      anchors.bottom: footer.top
      anchors.leftMargin: card.borderLeft + window.px(8)
      anchors.rightMargin: card.borderRight + window.px(8)

      ListView {
        id: list
        anchors.fill: parent
        anchors.topMargin: window.px(4)
        anchors.bottomMargin: window.px(4)
        visible: !window.editing && !window.gridView
        clip: true
        model: window.gridView ? null : rows
        reuseItems: true
        boundsBehavior: Flickable.StopAtBounds

        delegate: ResultRow {
          Component.onCompleted: selected = index === window.selectedIndex
          ListView.onReused: {
            pooled = false
            selected = index === window.selectedIndex
          }
          ListView.onPooled: {
            pooled = true
            selected = false
          }
          look: window.look
          artworkReader: steamReader
          appLibrary: window.appLibrary
          zoom: window.zoom
          onHovered: function (i, item, mouse) {
            if (!window.selectionHeld && pointerGate.moved(item, mouse))
              window.select(i, true)
          }
          altHeld: window.altHeld
          // The click's own Alt decides, as in the stock menu.
          onClicked: function (i, modifiers) {
            window.altHeld = (modifiers & Qt.AltModifier) !== 0
            window.perform("open", i, window.altHeld)
          }
        }
      }

      GridView {
        id: grid
        readonly property int columns: Math.max(1, Math.floor(width / window.px(window.coverGrid ? 120 : 104)))
        // A cover cell: the 2:3 cover, its margins and two lines of name.
        readonly property int coverCellHeight: Math.round((Math.floor(width / columns) - window.px(16)) * 1.5) + window.px(8 + 8 + 34)
        anchors.fill: parent
        anchors.topMargin: window.px(8)
        anchors.bottomMargin: window.px(4)
        visible: window.gridView
        clip: true
        model: window.gridView ? rows : null
        cellWidth: Math.floor(width / columns)
        // Whole rows fill the height, so none is cut off at the bottom.
        cellHeight: window.coverGrid ? Math.floor(height / Math.max(1, Math.floor(height / coverCellHeight))) : Math.floor(height / Math.max(1, Math.round(height / window.px(122))))
        boundsBehavior: Flickable.StopAtBounds

        delegate: AppCell {
          width: grid.cellWidth
          height: grid.cellHeight
          selected: index === window.selectedIndex
          look: window.look
          artworkReader: steamReader
          appLibrary: window.appLibrary
          zoom: window.zoom
          covers: window.coverGrid
          onHovered: function (i, item, mouse) {
            if (!window.selectionHeld && pointerGate.moved(item, mouse))
              window.select(i, true)
          }
          onClicked: function (i) {
            window.perform("open", i)
          }
        }
      }

      Column {
        anchors.centerIn: parent
        width: parent.width - window.px(32)
        spacing: window.px(8)
        visible: window.editing || rows.count === 0

        Text {
          anchors.horizontalCenter: parent.horizontalCenter
          textFormat: Text.PlainText
          text: window.editing ? "\uf02b" : "\ue900"
          color: window.look.accent
          font.family: window.editing ? window.look.fontFamily : "omarchy"
          font.pixelSize: window.px(28)
        }
        Text {
          anchors.horizontalCenter: parent.horizontalCenter
          textFormat: Text.PlainText
          text: window.emptyText[0]
          color: window.look.foreground
          font.family: window.look.fontFamily
          font.pixelSize: Math.round(Style.font.title * window.zoom)
        }
        // A failure's reason can be longer than the card is wide (a helper's
        // limit, a command's stderr): it wraps instead of running past it.
        // It is an error, so it takes the readable error colour (DESIGN.md); any
        // other detail is a muted hint.
        Text {
          width: parent.width
          horizontalAlignment: Text.AlignHCenter
          wrapMode: Text.Wrap
          textFormat: Text.PlainText
          text: window.emptyText[1]
          visible: text.length > 0
          color: window.scopeFailed ? FoamyPalette.onSurface(FoamyPalette.error, window.look.background) : window.look.foreground
          opacity: window.scopeFailed ? 1 : 0.55
          font.family: window.look.fontFamily
          font.pixelSize: Math.round(Style.font.bodySmall * window.zoom)
        }
      }
    }

    Rectangle {
      id: footer
      visible: !window.compact
      anchors.left: parent.left
      anchors.right: parent.right
      anchors.bottom: parent.bottom
      anchors.bottomMargin: card.borderBottom
      anchors.leftMargin: card.borderLeft
      anchors.rightMargin: card.borderRight
      height: window.footerHeight
      color: Util.alpha(window.look.foreground, 0.04)

      Rectangle {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        height: Style.spacing.hairline
        color: Util.alpha(window.look.foreground, 0.12)
      }

      Row {
        id: footerStatusRow
        anchors.left: parent.left
        anchors.leftMargin: window.px(16)
        anchors.verticalCenter: parent.verticalCenter
        spacing: window.px(8)

        Text {
          id: footerIcon
          anchors.verticalCenter: parent.verticalCenter
          textFormat: Text.PlainText
          text: window.toast ? (window.toast.style === "failure" ? "\uf071" : "\uf00c") : window.brandIcon
          font.family: window.toast ? window.look.fontFamily : window.brandFont
          font.pixelSize: window.toast ? window.px(12) : window.px(11)
          // On the footer's fill.
          color: window.toast && window.toast.style === "failure" ? FoamyPalette.onSurface(FoamyPalette.error, Qt.tint(window.look.background, footer.color)) : window.look.accent
        }
        Text {
          id: footerStatus
          anchors.verticalCenter: parent.verticalCenter
          textFormat: Text.PlainText
          text: window.toast ? window.toast.title : window.loadingVisible ? window.t("Loading…") : window.t(window.view.title)
          color: window.look.foreground
          opacity: window.toast ? 0.9 : 0.6
          elide: Text.ElideRight
          // Half the footer at most, and it ends (with the Ctrl T hint) a
          // margin before the actions on the right, which a narrow card
          // leaves less than half for.
          width: Math.max(0, Math.min(implicitWidth, footer.width / 2, footerActions.x - footerStatusRow.anchors.leftMargin * 2 - footerIcon.width - footerStatusRow.spacing - (footerCopyHint.visible ? footerCopyHint.width + footerStatusRow.spacing : 0)))
          font.family: window.look.fontFamily
          font.pixelSize: Math.round(Style.font.bodySmall * window.zoom)
        }
        KeyHint {
          id: footerCopyHint
          visible: !!window.toast && window.toast.actions.length > 0
          anchors.verticalCenter: parent.verticalCenter
          keys: "Ctrl T"
          color: window.look.foreground
          zoom: window.zoom
        }
      }

      Row {
        id: footerActions
        anchors.right: parent.right
        anchors.rightMargin: window.px(14)
        anchors.verticalCenter: parent.verticalCenter
        spacing: window.px(8)

        readonly property var primary: {
          window.selectedRow
          window.backend.storeRevision
          if (window.view.kind === "alias")
            return {
              title: "Save Alias",
              shortcut: "↵"
            }
          if (window.view.kind === "setting-edit")
            return {
              title: "Save",
              shortcut: "↵"
            }
          var list = window.actionsForSelected()
          return list.length ? list[0] : null
        }

        Text {
          visible: footerActions.primary !== null
          anchors.verticalCenter: parent.verticalCenter
          textFormat: Text.PlainText
          text: footerActions.primary ? window.t(footerActions.primary.title) : ""
          color: window.look.foreground
          font.family: window.look.fontFamily
          font.pixelSize: Math.round(Style.font.bodySmall * window.zoom)
        }
        KeyHint {
          visible: footerActions.primary !== null
          anchors.verticalCenter: parent.verticalCenter
          keys: "↵"
          color: window.look.foreground
          zoom: window.zoom
        }
        Rectangle {
          visible: !window.editing
          anchors.verticalCenter: parent.verticalCenter
          width: 1
          height: window.px(14)
          color: Util.alpha(window.look.foreground, 0.2)
        }
        Text {
          visible: !window.editing
          anchors.verticalCenter: parent.verticalCenter
          textFormat: Text.PlainText
          text: window.t("Actions")
          color: window.look.foreground
          opacity: 0.7
          font.family: window.look.fontFamily
          font.pixelSize: Math.round(Style.font.bodySmall * window.zoom)
        }
        KeyHint {
          visible: !window.editing
          anchors.verticalCenter: parent.verticalCenter
          keys: window.actionPanelKeys
          color: window.look.foreground
          zoom: window.zoom
        }
      }
    }

    Loader {
      id: actionPanel
      active: window.overlay.kind === "actions"
      z: 10
      anchors.right: parent.right
      anchors.rightMargin: card.borderRight + window.px(10)
      anchors.bottom: footer.top
      anchors.bottomMargin: window.px(6)
      sourceComponent: ActionPanel {
        actions: window.overlay.kind === "actions" ? window.overlay.actions : []
        look: window.look
        zoom: window.zoom
        onActivated: function (actionId) {
          window.perform(actionId)
        }
      }
    }

    Loader {
      id: dropdown
      active: window.overlay.kind === "filter"
      z: 10
      width: window.px(240)
      anchors.right: parent.right
      anchors.rightMargin: card.borderRight + window.px(10)
      anchors.top: header.bottom
      anchors.topMargin: window.px(4)
      sourceComponent: ActionPanel {
        placeholder: window.t("Filter…")
        actions: RootSearch.FILTERS.map(function (f) {
          return {
            id: f.id,
            title: window.t(f.title),
            shortcut: "",
            section: "filter",
            icon: f.id === window.rootFilter ? "✓" : " "
          }
        })
        look: window.look
        zoom: window.zoom
        onActivated: function (id) {
          window.setRootFilter(id)
        }
      }
    }

    Loader {
      id: toastPanel
      active: window.overlay.kind === "toast"
      z: 10
      width: window.px(280)
      anchors.left: parent.left
      anchors.leftMargin: card.borderLeft + window.px(10)
      anchors.bottom: footer.top
      anchors.bottomMargin: window.px(6)
      sourceComponent: ActionPanel {
        placeholder: window.t("Search toast actions…")
        actions: (window.toast ? window.toast.actions : []).map(function (a) {
          return {
            id: a.id,
            title: a.title,
            shortcut: "",
            section: "toast",
            icon: " "
          }
        })
        look: window.look
        zoom: window.zoom
        onActivated: function (id) {
          window.runToastAction(id)
        }
      }
    }

    Loader {
      active: window.overlay.kind === "about"
      z: 10
      anchors.right: parent.right
      anchors.rightMargin: card.borderRight + window.px(10)
      anchors.bottom: footer.top
      anchors.bottomMargin: window.px(6)
      sourceComponent: InfoPanel {
        title: window.overlay.kind === "about" ? window.overlay.row.title : ""
        rows: window.overlay.kind === "about" ? window.overlay.rows : []
        look: window.look
        zoom: window.zoom
      }
    }

    Loader {
      active: !!window.alert
      z: 20
      anchors.fill: parent
      sourceComponent: Alert {
        spec: window.alert ? window.alert.spec : null
        look: window.look
        zoom: window.zoom
        onConfirmed: window.confirmAlert()
        onCancelled: window.alert = null
      }
    }
  }
}
