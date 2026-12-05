
// JSONC as Omarchy's menu files use it: whole-line // comments (a JSON
// string cannot span lines, so one never starts inside a string) and
// trailing commas, removed only outside strings so a value such as
// "printf '%s' ',}'" reaches the shell unchanged.
function stripJsonc(raw) {
  var text = String(raw || "").replace(/^\s*\/\/[^\n]*(\n|$)/gm, "")
  var out = ""
  var inString = false
  var escaped = false
  for (var i = 0; i < text.length; i++) {
    var ch = text.charAt(i)
    if (inString) {
      out += ch
      if (escaped) escaped = false
      else if (ch === "\\") escaped = true
      else if (ch === "\"") inString = false
      continue
    }
    if (ch === "\"") inString = true
    else if (ch === ",") {
      var j = i + 1
      while (j < text.length && /\s/.test(text.charAt(j))) j++
      if (text.charAt(j) === "}" || text.charAt(j) === "]") continue
    }
    out += ch
  }
  return out
}

function parentOf(id) {
  var dot = id.lastIndexOf(".")
  return dot < 0 ? "root" : id.slice(0, dot)
}

function normalizeItem(id, raw) {
  var aliases = Array.isArray(raw.aliases) ? raw.aliases.filter(function(a) { return typeof a === "string" && a })
    : (typeof raw.aliases === "string" && raw.aliases ? [raw.aliases] : [])
  return {
    id: id,
    parent: typeof raw.parent === "string" ? raw.parent : parentOf(id),
    kind: raw.action ? "action" : (raw.target ? "link" : "menu"),
    icon: String(raw.icon || ""),
    iconFont: String(raw.iconFont || ""),
    label: String(raw.label || id),
    title: String(raw.title || ""),
    description: String(raw.description || ""),
    action: String(raw.action || ""),
    target: String(raw.target || ""),
    provider: String(raw.provider || ""),
    aliases: aliases,
    when: String(raw.when || ""),
    checked: String(raw.checked || ""),
    disabled: String(raw.disabled || ""),
    // Omarchy 4.6: the id of an action that stands in for this row while Alt is held.
    alt: String(raw.alt || "")
  }
}

function parse(raw) {
  var stripped = stripJsonc(raw)
  if (!stripped.trim()) return { items: [], error: "" }
  var parsed
  try {
    parsed = JSON.parse(stripped)
  } catch (e) {
    return { items: [], error: String(e && e.message || e) }
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return { items: [], error: "menu is not an object" }
  var source = parsed.items && typeof parsed.items === "object" && !Array.isArray(parsed.items) ? parsed.items : parsed
  var items = []
  for (var id in source) {
    var entry = source[id]
    if (!entry || typeof entry !== "object" || Array.isArray(entry) || id === "root") continue
    items.push(normalizeItem(id, entry))
  }
  return { items: items, error: "" }
}

// Omarchy 4.5's default/i18n/<code>/menu.json over the stock items, as the
// stock menu applies it: label, title and description by id. The English
// label stays searchable, so "apps" still finds "Apper".
function applyCatalog(items, catalog) {
  var strings = catalog && typeof catalog === "object" && !Array.isArray(catalog) ? catalog : {}
  return (items || []).map(function(item) {
    var translated = Object.prototype.hasOwnProperty.call(strings, item.id) ? strings[item.id] : null
    if (!translated || typeof translated !== "object") return item
    var next = {}
    for (var k in item) next[k] = item[k]
    if (typeof translated.label === "string" && translated.label) {
      if (translated.label !== item.label) next.aliases = item.aliases.concat([item.label])
      next.label = translated.label
    }
    if (typeof translated.title === "string" && translated.title) next.title = translated.title
    if (typeof translated.description === "string" && translated.description) next.description = translated.description
    return next
  })
}

// The catalog in menu.json: an object keyed by item id. Any other read
// (empty or cut short while Omarchy writes the file, or another JSON value)
// gives an error and an empty catalog.
function parseCatalog(raw) {
  var parsed
  try {
    parsed = JSON.parse(raw)
  } catch (e) {
    return { catalog: {}, error: String(e && e.message || e) }
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return { catalog: {}, error: "catalog is not an object" }
  return { catalog: parsed, error: "" }
}

// Maps keyed by item ids have no prototype, so an item named "constructor"
// or "toString" is not found before it is added.
function buildTree(defaultItems, userItems) {
  var byId = Object.create(null)
  var order = []
  var sources = [defaultItems || [], userItems || []]
  for (var s = 0; s < sources.length; s++) {
    for (var i = 0; i < sources[s].length; i++) {
      var entry = sources[s][i]
      var prior = byId[entry.id]
      if (!prior) {
        order.push(entry.id)
        byId[entry.id] = entry
        continue
      }
      var merged = {}
      for (var k in prior) merged[k] = prior[k]
      var blank = normalizeItem(entry.id, {})
      for (var f in entry) {
        if (f === "id") continue
        var value = entry[f]
        var isDefault = Array.isArray(value) ? value.length === 0 : value === blank[f]
        if (!isDefault) merged[f] = value
      }
      merged.kind = merged.action ? "action" : (merged.target ? "link" : "menu")
      byId[entry.id] = merged
    }
  }

  var children = Object.create(null)
  children.root = []
  for (var j = 0; j < order.length; j++) {
    var item = byId[order[j]]
    item.order = j
    var parent = byId[item.parent] || item.parent === "root" ? item.parent : "root"
    if (!children[parent]) children[parent] = []
    children[parent].push(item.id)
  }
  return { items: byId, order: order, children: children }
}

// Ids of an item's parents, nearest first, by the tree's parent links (an
// extension may set "parent" instead of a dotted id).
function ancestors(tree, id) {
  var out = []
  var seen = Object.create(null)
  var item = tree.items[id]
  var parent = item ? item.parent : "root"
  while (parent && parent !== "root" && tree.items[parent] && !seen[parent]) {
    seen[parent] = true
    out.push(parent)
    parent = tree.items[parent].parent
  }
  return out
}

function breadcrumb(tree, id) {
  var labels = []
  var seen = Object.create(null)
  var item = tree.items[id]
  var parent = item ? item.parent : "root"
  while (parent && parent !== "root" && tree.items[parent] && !seen[parent]) {
    seen[parent] = true
    labels.unshift(tree.items[parent].label)
    parent = tree.items[parent].parent
  }
  return labels
}

function depth(tree, id) {
  return breadcrumb(tree, id).length
}

function isVisible(tree, guards, id) {
  var seen = Object.create(null)
  var current = id
  while (current && current !== "root" && tree.items[current] && !seen[current]) {
    seen[current] = true
    if (guards && guards.pending && guards.pending[current]) return false
    var visible = guards && guards.when && guards.when[current]
    if (visible === false || (tree.items[current].when && visible !== true)) return false
    // Until the batch answers, a disabled guard cannot authorize a row or its children.
    if (tree.items[current].disabled && typeof (guards && guards.disabled && guards.disabled[current]) !== "boolean") return false
    current = tree.items[current].parent
  }
  return true
}

// Omarchy 4.6 `alt:` stand-ins (Reboot's is Reboot to BIOS), as the stock
// MenuModel.altVariantIds finds them: an action some entry's `alt:` names.
// A stand-in stays searchable but is left out of an unfiltered list, where
// it would repeat the row it replaces. A reference to a submenu or a missing
// id hides nothing.
function altStandIns(tree) {
  var ids = Object.create(null)
  for (var i = 0; i < tree.order.length; i++) {
    var entry = tree.items[tree.order[i]]
    var variant = entry && entry.alt ? tree.items[entry.alt] : null
    if (variant && variant.kind === "action") ids[variant.id] = true
  }
  return ids
}

var GUARD_GROUPS = 8

function guardLine(id, tag, expression) {
  return "if { " + expression + "\n} >/dev/null 2>&1; then echo '" + id + ":" + tag + ":1'; else echo '" + id + ":" + tag + ":0'; fi\n"
}

function guardScript(tree) {
  var lines = []
  for (var i = 0; i < tree.order.length; i++) {
    var item = tree.items[tree.order[i]]
    if (!/^[A-Za-z0-9._-]+$/.test(item.id)) continue
    if (item.when) lines.push(guardLine(item.id, "w", item.when))
    if (item.checked) lines.push(guardLine(item.id, "c", item.checked))
    if (item.disabled) lines.push(guardLine(item.id, "d", item.disabled))
  }
  if (lines.length === 0) return ""
  var groups = []
  for (var j = 0; j < lines.length; j++) groups[j % GUARD_GROUPS] = (groups[j % GUARD_GROUPS] || "") + lines[j]
  var script = ""
  for (var k = 0; k < groups.length; k++) script += "{\n" + groups[k] + "} &\n"
  return script + "wait\n"
}

function parseGuardOutput(text) {
  var out = { when: Object.create(null), checked: Object.create(null), disabled: Object.create(null) }
  var lines = String(text || "").split("\n")
  for (var i = 0; i < lines.length; i++) {
    var m = /^([A-Za-z0-9._-]+):([wcd]):([01])$/.exec(lines[i].trim())
    if (!m) continue
    var bucket = m[2] === "w" ? out.when : (m[2] === "c" ? out.checked : out.disabled)
    bucket[m[1]] = m[3] === "1"
  }
  return out
}

function menuIdentity(tree, item) {
  var target = item.kind === "link" ? tree.items[item.target] : null
  return JSON.stringify([item.kind, item.action, item.target, item.provider, item.parent, target && target.kind, target && target.provider])
}

// A label or catalog reload can reuse each unchanged condition's last answer.
// A replacement under a guarded parent must wait for its own refresh even if
// its siblings can still use that parent's answer.
function retainGuards(previous, tree, guards) {
  var kept = parseGuardOutput("")
  kept.pending = Object.create(null)
  var changed = Object.create(null)
  for (var id of tree.order) {
    var item = tree.items[id]
    var old = previous.items[id]
    changed[id] = !old || menuIdentity(previous, old) !== menuIdentity(tree, item)
      || !!previous.items[item.parent] !== !!tree.items[item.parent]
  }
  for (var row of tree.order) {
    var parents = ancestors(tree, row)
    var replaced = changed[row] || parents.some(function(parent) { return changed[parent] })
    if ((replaced || guards.pending && guards.pending[row]) && parents.some(function(parent) {
      return tree.items[parent].when || tree.items[parent].disabled
    })) kept.pending[row] = true
    if (replaced) continue
    for (var field of ["when", "checked", "disabled"]) {
      var condition = tree.items[row][field]
      if (condition && condition === previous.items[row][field] && typeof guards[field][row] === "boolean")
        kept[field][row] = guards[field][row]
    }
  }
  return kept
}

function shellQuote(value) {
  return "'" + String(value === undefined || value === null ? "" : value).replace(/'/g, "'\\''") + "'"
}

// Each filter copies at most 128 KiB and uses one more byte to distinguish
// exact-limit success from overflow, even without a newline or with NULs.
var limitOutput = '/usr/bin/head -c 131072 && /usr/bin/cmp -s -n 1 - /dev/null'

function providerScript(current, list) {
  // Limit raw rows before bash reads a whole line and propagate producer
  // failures even when a later pipeline stage exits successfully.
  return 'set -o pipefail; limit_output() { ' + limitOutput + '; }; '
    + 'current=$(' + current + ' 2>/dev/null | limit_output) || exit 1; '
    + list + ' 2>/dev/null | limit_output | while IFS= read -r row || [[ -n $row ]]; do '
    + "[[ -z $row ]] && continue; printf '%s\\t%s\\t%s\\n' \"$row\" \"$row\" \"$current\"; done"
}

// The provider lists the launcher runs itself, by the name a menu file
// gives. No prototype, so a name such as "constructor" or "toString" is no
// provider here, as any other name without a list (the stock menu gets it).
var PROVIDERS = Object.assign(Object.create(null), {
  "kernels": {
    script: providerScript("omarchy-kernel get", "omarchy-kernel list"),
    icon: "\uf17c",
    actionFor: function(value) { return "omarchy-kernel set " + shellQuote(value) }
  },
  "fonts": {
    script: providerScript("omarchy-font-current", "omarchy-font-list"),
    icon: "\uf031",
    actionFor: function(value) { return "omarchy-font-set " + shellQuote(value) }
  },
  "power-profiles": {
    script: providerScript("powerprofilesctl get", "omarchy-powerprofiles-list"),
    icon: "\u{f040b}",
    actionFor: function(value) { return "omarchy-powerprofiles-set autodetect " + shellQuote(value) }
  }
})

function slugify(value) {
  return String(value || "").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "") || "item"
}

function providerItems(menuId, providerName, output) {
  var spec = PROVIDERS[providerName]
  if (!spec) return []
  var rows = []
  var taken = {}
  var lines = String(output || "").split("\n")
  for (var i = 0; i < lines.length; i++) {
    var line = lines[i].replace(/\r$/, "")
    if (!line.trim()) continue
    var parts = line.split("\t")
    var label = parts[0] || ""
    var value = parts[1] || label
    var current = parts[2] || ""
    if (!label) continue
    var id = menuId + "." + slugify(value)
    while (taken[id]) id += "-"
    taken[id] = true
    var item = normalizeItem(id, { icon: spec.icon, label: label, action: spec.actionFor(value) })
    item.parent = menuId
    item.isCurrent = value === current
    rows.push(item)
  }
  return rows
}

function summonAction(action) {
  var m = /^omarchy-shell shell summon ([A-Za-z0-9._-]+)(?: '([^']*)')?$/.exec(String(action || "").trim())
  return m ? { id: m[1], payload: m[2] || "{}" } : null
}

if (typeof module !== "undefined") {
  module.exports = {
    limitOutput: limitOutput,
    stripJsonc: stripJsonc,
    parse: parse,
    buildTree: buildTree,
    breadcrumb: breadcrumb,
    depth: depth,
    isVisible: isVisible,
    altStandIns: altStandIns,
    guardScript: guardScript,
    parseGuardOutput: parseGuardOutput,
    menuIdentity: menuIdentity,
    retainGuards: retainGuards,
    shellQuote: shellQuote,
    PROVIDERS: PROVIDERS,
    ancestors: ancestors,
    applyCatalog: applyCatalog,
    parseCatalog: parseCatalog,
    providerItems: providerItems,
    summonAction: summonAction,
    slugify: slugify
  }
}
