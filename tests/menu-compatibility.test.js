const test = require("node:test")
const assert = require("node:assert/strict")
const fs = require("node:fs")
const os = require("node:os")
const path = require("node:path")
const vm = require("node:vm")
const { execFileSync } = require("node:child_process")
const OmarchyMenu = require("../core/OmarchyMenu.js")
const RootSearch = require("../core/RootSearch.js")
const Ranker = require("../core/Ranker.js")
const Frecency = require("../core/Frecency.js")

const deps = { OmarchyMenu, Ranker, Frecency }
const backendSource = fs.readFileSync(path.join(__dirname, "../Backend.qml"), "utf8")

function backendFunction(name, params, context, source = backendSource) {
  const signature = "function " + name + "(" + params + ")"
  const start = source.indexOf(signature)
  assert.ok(start >= 0, signature)
  const end = source.indexOf("\n  }", start) + 4
  return vm.runInContext("(" + source.slice(start, end) + ")", context)
}

const launcher = fs.readFileSync(path.join(__dirname, "../ui/LauncherWindow.qml"), "utf8")

function harness(tree) {
  const menuSource = { tree }
  const rebuildTimer = { running: false, stop() { this.running = false } }
  const commands = []
  const summons = []
  const visits = []
  let candidates = RootSearch.menuCandidates(tree, {}, {}, deps)
  const backend = {
    decorated: id => candidates.find(c => c.id === id),
    rebuildCandidates: () => { candidates = RootSearch.menuCandidates(menuSource.tree, {}, {}, deps) },
    runShell: command => commands.push(command),
    recordVisit: (id, query) => visits.push({ id, query }),
    summonPlugin: (id, payload) => summons.push({ id, payload: JSON.parse(payload) })
  }
  const context = vm.createContext({ backend, menuSource, rebuildTimer, OmarchyMenu, RootSearch })
  backend.openMenu = backendFunction("openMenu", "item", context)
  const perform = backendFunction("performAction", "data", context)
  function select(id) {
    let result
    const window = { actionPanelOpen: true, t: text => text, request: data => { result = perform(data) } }
    context.window = window
    window.selectedRow = backendFunction("rowData", "c, kind", context, launcher)(backend.decorated(id), "item")
    const activate = backendFunction("perform", "actionId, index", context, launcher)
    return () => {
      activate("open")
      return result
    }
  }
  function changeTree(next, pending) {
    menuSource.tree = next
    if (pending) rebuildTimer.running = true
    else backend.rebuildCandidates()
  }
  return { summons, visits, commands, select, changeTree, open: id => JSON.parse(JSON.stringify(perform({ id }))) }
}

// The selected rows of the supported Omarchy release.
{
  const version = "4.5.0"
  const appearance = "appearance"
  const parsed = OmarchyMenu.parse(fs.readFileSync(path.join(__dirname, "fixtures/omarchy-menu-v" + version + ".jsonc"), "utf8"))
  const tree = OmarchyMenu.buildTree(parsed.items, [])

  test("Omarchy v" + version + " menu keeps navigation and populates its supported providers", () => {
    assert.equal(parsed.error, "")
    for (const id of ["apps", "system", appearance, "setup", "install", "remove", "update"]) {
      assert.ok(tree.children.root.includes(id), id)
    }
    const providers = {}
    for (const item of parsed.items.filter(i => OmarchyMenu.PROVIDERS[i.provider])) {
      providers[item.id] = OmarchyMenu.providerItems(item.id, item.provider, "First\tfirst\tfirst\nSecond\tsecond\tfirst\n")
    }
    assert.ok(providers[appearance + ".font"])
    assert.ok(providers["update.kernel"])
    const candidates = RootSearch.menuCandidates(tree, {}, providers, deps)
    for (const [id, rows] of Object.entries(providers)) {
      const sections = RootSearch.submenuSections(candidates, id, "", { commands: {}, frecency: {}, nowMs: Date.now() }, deps)
      assert.deepEqual(sections.flatMap(s => s.rows.map(r => r.candidate.id)), rows.map(r => "omarchy:" + r.id))
      assert.equal(candidates.find(c => c.id === "omarchy:" + rows[0].id).checked, true)
      assert.equal(candidates.find(c => c.id === "omarchy:" + rows[1].id).checked, false)
    }
    assert.ok(candidates.some(c => c.title.startsWith("Nightlight")))
  })

  test("Omarchy v" + version + " unsupported submenus open in the stock menu, including links", () => {
    const unsupported = parsed.items.filter(i => i.kind === "menu" && i.provider && !OmarchyMenu.PROVIDERS[i.provider])
    assert.deepEqual(unsupported.map(i => i.id), ["setup.language"], "the fixture's provider the launcher does not list")
    for (const item of unsupported) {
      const linked = OmarchyMenu.buildTree(parsed.items, OmarchyMenu.parse(JSON.stringify({ shortcut: { label: "Shortcut", target: item.id } })).items)
      for (const id of ["omarchy:" + item.id, "omarchy:shortcut"]) {
        const h = harness(linked)
        assert.deepEqual(h.open(id), { close: true })
        assert.deepEqual(h.summons, [{ id: "omarchy.menu", payload: { menu: item.id } }])
        assert.equal(h.visits[0].id, id)
      }
    }
    const h = harness(tree)
    assert.deepEqual(h.open("omarchy:" + appearance), { push: { kind: "menu", menuId: appearance, title: tree.items[appearance].label } })
    assert.deepEqual(h.open("omarchy:" + appearance + ".font"), { push: { kind: "menu", menuId: appearance + ".font", title: tree.items[appearance + ".font"].label } })
    assert.deepEqual(h.summons, [])
  })
}

test("kernel rows obey the menu visibility guard and remain searchable when visible", () => {
  const parsed = OmarchyMenu.parse(fs.readFileSync(path.join(__dirname, "fixtures/omarchy-menu-v4.5.0.jsonc"), "utf8"))
  const tree = OmarchyMenu.buildTree(parsed.items, [])
  assert.ok(tree.items["update.kernel"].when)
  const providers = { "update.kernel": OmarchyMenu.providerItems("update.kernel", "kernels", "linux-lts\tlinux-lts\tlinux-lts\n") }
  const visible = RootSearch.menuCandidates(tree, { when: { "update.kernel": true } }, providers, deps)
  assert.ok(visible.some(c => c.id === "omarchy:update.kernel.linux-lts" && c.checked))
  const hidden = RootSearch.menuCandidates(tree, { when: { "update.kernel": false } }, providers, deps)
  assert.ok(!hidden.some(c => c.menuId.startsWith("update.kernel")))
})

test("an action from a replaced provider cannot run before the delayed index refresh", () => {
  const menuId = "update.kernel"
  const treeFor = provider => OmarchyMenu.buildTree(OmarchyMenu.parse(JSON.stringify({ [menuId]: { provider } })).items, [])
  const withRow = (tree, provider, output) => RootSearch.menuCandidates(tree, {}, {
    [menuId]: OmarchyMenu.providerItems(menuId, provider, output)
  }, deps)
  const row = "linux\tlinux\tlinux\n"
  const original = withRow(treeFor("kernels"), "kernels", row)
  const picked = original.find(c => c.kind === "omarchy-action")
  for (const nextRows of ["", row]) {
    let index = original
    const commands = []
    const backend = {
      decorated: id => index.find(c => c.id === id),
      rebuildCandidates: () => { index = withRow(treeFor("fonts"), "fonts", nextRows) },
      recordVisit() {},
      runShell: command => commands.push(command)
    }
    const rebuildTimer = { running: true, stop() { this.running = false } }
    const perform = backendFunction("performAction", "data", vm.createContext({ backend, rebuildTimer, RootSearch }))
    assert.throws(() => perform({ id: picked.id }), /Unknown command/)
    assert.deepEqual(commands, [])
  }
})

function menuTree(item, target = {}) {
  const entries = { first: target, second: {} }
  if (item) entries.pick = item
  return OmarchyMenu.buildTree(OmarchyMenu.parse(JSON.stringify(entries)).items, [])
}

for (const pending of [true, false]) {
  for (const [name, before, after, target] of [
    ["removed menu", {}, null],
    ["removed link", { target: "first" }, null],
    ["removed action", { action: "first" }, null],
    ["menu replaced by link", {}, { target: "first" }],
    ["link replaced by action", { target: "first" }, { action: "first" }],
    ["new link target", { target: "first" }, { target: "second" }],
    ["new menu provider", {}, { provider: "languages" }],
    ["new target menu provider", { target: "first" }, { target: "first" }, { provider: "languages" }],
    ["new action command", { action: "first" }, { action: "second" }],
    ["Apps action replaced by a shell command", { action: "first", provider: "apps" }, { action: "first" }]
  ]) {
    test((pending ? "pending rebuild" : "open Actions panel") + " refuses " + name, () => {
      const id = "omarchy:pick"
      const h = harness(menuTree(before))
      const activate = pending ? () => h.open(id) : h.select(id)
      h.changeTree(menuTree(after, target), pending)
      assert.throws(activate, /Unknown command/)
      assert.deepEqual(h.visits, [])
      assert.deepEqual(h.summons, [])
      assert.deepEqual(h.commands, [])
    })
  }
}

test("current Actions panel rows run their command or open their menu across a rebuild", () => {
  for (const [item, menuId] of [[{}, "pick"], [{ target: "first" }, "first"], [{ action: "current" }, ""]]) {
    const h = harness(menuTree(item))
    const activate = h.select("omarchy:pick")
    h.changeTree(menuTree({ ...item, label: "Updated label" }), true)
    const result = activate()
    if (menuId) assert.equal(result.push.menuId, menuId)
    else assert.deepEqual(h.commands, ["current"])
    assert.deepEqual(h.visits, [{ id: "omarchy:pick", query: "" }])
  }
})

// Each provider's script runs in bash against fake host commands: list
// prints two values (one with a space), current names one of them, and set
// prints all its arguments NUL-separated so the test sees each one exactly.
// A command's second word must be its first argument.
const providerCommands = {
  kernels: { current: ["omarchy-kernel", "get"], list: ["omarchy-kernel", "list"], set: ["omarchy-kernel", "set"] },
  fonts: { current: ["omarchy-font-current"], list: ["omarchy-font-list"], set: ["omarchy-font-set"] },
  "power-profiles": { current: ["powerprofilesctl", "get"], list: ["omarchy-powerprofiles-list"], set: ["omarchy-powerprofiles-set", "autodetect"] }
}

function fakeCommands(dir, commands) {
  const scripts = {}
  const add = (argv, body) => {
    const [name, sub] = argv
    scripts[name] = scripts[name] || []
    scripts[name].push(sub ? '[[ $1 == "' + sub + '" ]] && { ' + body + '; exit; }' : body + "; exit")
  }
  add(commands.current, "echo 'beta two'")
  add(commands.list, "printf 'alpha\\nbeta two\\n'")
  add(commands.set, "printf '%s\\0' \"$@\"")
  for (const [name, lines] of Object.entries(scripts))
    fs.writeFileSync(path.join(dir, name), "#!/bin/bash\n" + lines.join("\n") + "\nexit 1\n", { mode: 0o755 })
}

test("every provider lists its values with the current one, and set receives the selected value literally", t => {
  assert.deepEqual(Object.keys(OmarchyMenu.PROVIDERS).sort(), Object.keys(providerCommands).sort(), "a fake for each provider")
  for (const [provider, commands] of Object.entries(providerCommands)) {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "foamy-menu-provider-"))
    t.after(() => fs.rmSync(dir, { recursive: true, force: true }))
    fakeCommands(dir, commands)
    // PATH holds only the fakes (the scripts need nothing but bash builtins):
    // a renamed host command is not found, rather than reaching the real one,
    // which Omarchy also installs in /usr/bin.
    const env = { ...process.env, PATH: dir }
    const output = execFileSync("/bin/bash", ["-c", OmarchyMenu.PROVIDERS[provider].script], { env, encoding: "utf8" })
    const rows = OmarchyMenu.providerItems("menu", provider, output)
    const set = commands.set.join(" ")
    assert.deepEqual(rows.map(r => [r.label, r.isCurrent, r.action]),
      [["alpha", false, set + " 'alpha'"], ["beta two", true, set + " 'beta two'"]], provider)
    const value = "it's $(touch " + path.join(dir, "injected") + ") `id`"
    const action = OmarchyMenu.PROVIDERS[provider].actionFor(value)
    const received = [...commands.set.slice(1), value].join("\0") + "\0"
    assert.equal(execFileSync("/bin/bash", ["-c", action], { env, encoding: "utf8" }), received, provider + ": one literal argument")
    assert.equal(fs.existsSync(path.join(dir, "injected")), false, provider + ": the value ran as a command")
    assert.deepEqual(OmarchyMenu.providerItems("menu", provider, ""), [], provider + ": no output, no rows")
  }
})
