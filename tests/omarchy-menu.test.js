const test = require("node:test")
const assert = require("node:assert/strict")
const fs = require("node:fs")
const path = require("node:path")
const os = require("node:os")
const { execFileSync } = require("node:child_process")
const M = require("../core/OmarchyMenu.js")
const RootSearch = require("../core/RootSearch.js")

const sample = `{
  // comment line
  "system": {"icon":"x","label":"System","aliases":["power-menu"]},
  "system.lock": {"icon":"l","label":"Lock","action":"omarchy-system-lock"},
  "system.suspend": {"label":"Suspend","when":"false","action":"systemctl suspend"},
  "style": {"label":"Style"},
  "style.font": {"label":"Font","provider":"fonts"},
  "link.to-style": {"label":"Go Style","target":"style"},
  "trigger.clip": {"label":"Clipboard","action":"omarchy-shell shell summon omarchy.clipboard"},
}`

test("parses JSONC with comments and trailing commas, inferring kinds and parents", () => {
  const { items, error } = M.parse(sample)
  assert.equal(error, "")
  const byId = Object.fromEntries(items.map((i) => [i.id, i]))
  assert.equal(byId["system"].kind, "menu")
  assert.equal(byId["system.lock"].kind, "action")
  assert.equal(byId["system.lock"].parent, "system")
  assert.equal(byId["link.to-style"].kind, "link")
  assert.deepEqual(byId["system"].aliases, ["power-menu"])
})

test("an unreadable file yields no items and an error", () => {
  const r = M.parse("{nope")
  assert.deepEqual(r.items, [])
  assert.ok(r.error)
})

test("user items override fields of built-in ones and append new ids", () => {
  const def = M.parse(sample).items
  const user = M.parse(`{"system.lock":{"label":"Lock Screen"},"personal":{"label":"Personal"},"personal.notes":{"label":"Notes","action":"obsidian"}}`).items
  const tree = M.buildTree(def, user)
  assert.equal(tree.items["system.lock"].label, "Lock Screen")
  assert.equal(tree.items["system.lock"].action, "omarchy-system-lock")
  assert.equal(tree.items["system.lock"].kind, "action")
  assert.deepEqual(tree.children.root, ["system", "style", "link.to-style", "trigger.clip", "personal"])
  assert.deepEqual(tree.children["personal"], ["personal.notes"])
})

test("breadcrumbs and visibility follow the parent chain", () => {
  const tree = M.buildTree(M.parse(sample).items, [])
  assert.deepEqual(M.breadcrumb(tree, "system.lock"), ["System"])
  assert.deepEqual(M.breadcrumb(tree, "system"), [])
  const guards = { when: { "system": false }, checked: {}, disabled: {} }
  assert.equal(M.isVisible(tree, guards, "system.lock"), false)
  assert.equal(M.isVisible(tree, { when: {} }, "system.lock"), true)
})

test("the guard script runs in bash and reports each guard", () => {
  const tree = M.buildTree(M.parse(sample).items, [])
  const script = M.guardScript(tree)
  const out = execFileSync("bash", ["-c", script], { encoding: "utf8" })
  assert.deepEqual({ ...M.parseGuardOutput(out).when }, { "system.suspend": false })
})

test("the guard script leaves out an item whose id is not safe in a shell", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "foamy-menu-guard-"))
  try {
    const marker = path.join(dir, "injected")
    const items = M.parse(JSON.stringify({
      ok: { label: "OK", action: "true", when: "true" },
      [`x'; touch ${marker}; echo '`]: { label: "X", action: "true", when: "true" }
    })).items
    const script = M.guardScript(M.buildTree(items, []))
    const out = execFileSync("bash", ["-c", script], { encoding: "utf8" })
    assert.equal(out, "ok:w:1\n")
    assert.equal(fs.existsSync(marker), false, "the id ran as a command")
  } finally {
    fs.rmSync(dir, { recursive: true, force: true })
  }
})

test("provider output becomes action rows with quoted commands", () => {
  const rows = M.providerItems("style.font", "fonts", "JetBrains Mono\tJetBrains Mono\tJetBrains Mono\nIt's Font\tIt's Font\tother\n")
  assert.equal(rows.length, 2)
  assert.equal(rows[0].id, "style.font.jetbrains-mono")
  assert.equal(rows[0].isCurrent, true)
  assert.equal(rows[1].action, "omarchy-font-set 'It'\\''s Font'")
  assert.equal(rows[1].parent, "style.font")
})

test("only a bare summon is run in-process", () => {
  assert.deepEqual(M.summonAction("omarchy-shell shell summon omarchy.clipboard"), { id: "omarchy.clipboard", payload: "{}" })
  assert.deepEqual(M.summonAction(`omarchy-shell shell summon omarchy.image-picker '{"source":"themes"}'`), { id: "omarchy.image-picker", payload: '{"source":"themes"}' })
  assert.equal(M.summonAction("omarchy-shell shell summon x; rm -rf ~"), null)
})

const shipped = path.join(process.env.OMARCHY_PATH || "/usr/share/omarchy", "default/omarchy/omarchy-menu.jsonc")
test("the installed Omarchy menu parses completely", { skip: !fs.existsSync(shipped) }, () => {
  const r = M.parse(fs.readFileSync(shipped, "utf8"))
  assert.equal(r.error, "")
  assert.ok(r.items.length > 300, "expected the full menu, got " + r.items.length)
  const tree = M.buildTree(r.items, [])
  for (const id of ["apps", "system", "setup", "install", "remove", "update"]) assert.ok(tree.children.root.includes(id), id)
  assert.ok(tree.children.root.includes("style") || tree.children.root.includes("appearance"))
  // The launcher asks before these; a renamed id would run them at once.
  for (const id of ["system.shutdown", "system.reboot", "system.logout"]) {
    assert.equal(tree.items[id] && tree.items[id].kind, "action", id)
    assert.ok(RootSearch.confirmationFor("omarchy:" + id, "open"), id)
  }
})

test("trailing commas go, but never from inside a string", () => {
  // x's action holds ",}" and ",]"; z's label ends in an escaped backslash
  // right before its closing quote; y and the file end in trailing commas.
  const raw = [
    "// a comment line",
    '{"x": {"label": "X, y", "action": "printf %s \\",}\\" \\",]\\""},',
    ' "z": {"label": "a\\\\", "action": "true"},',
    ' "y": {"label": "Y", "action": "true",},',
    "}"
  ].join("\n")
  const parsed = M.parse(raw)
  assert.equal(parsed.error, "")
  assert.deepEqual(parsed.items.map((i) => [i.id, i.label, i.action]),
    [["x", "X, y", 'printf %s ",}" ",]"'], ["z", "a\\", "true"], ["y", "Y", "true"]])
})

test("items named after Object.prototype keys build a normal tree", () => {
  const user = M.parse(`{"constructor":{"label":"C","action":"c"},"tools":{"label":"Tools"},"tools.x":{"label":"X","action":"a","parent":"toString"}}`).items
  const tree = M.buildTree([], user)
  assert.equal(tree.items.constructor.label, "C")
  assert.deepEqual(tree.children.root, ["constructor", "tools", "tools.x"], "an unknown parent puts the item at the root")
  assert.deepEqual(M.ancestors(tree, "tools.x"), [])
  assert.equal(M.isVisible(tree, M.parseGuardOutput(""), "constructor"), true)
  const guards = M.parseGuardOutput("tools:c:1\n")
  assert.equal(guards.checked.constructor, undefined)
  assert.equal(guards.checked.tools, true)
})

// Omarchy 4.6 gave Reboot its stand-in; an older install skips this.
const shippedAlt = fs.existsSync(shipped) && /"system\.reboot":\s*\{[^\n]*"alt":/.test(fs.readFileSync(shipped, "utf8"))
test("the installed 4.6 menu's Alt stand-in for Reboot asks before it restarts", { skip: !shippedAlt }, () => {
  const tree = M.buildTree(M.parse(fs.readFileSync(shipped, "utf8")).items, [])
  const alt = tree.items["system.reboot"].alt
  assert.equal(tree.items[alt].kind, "action")
  assert.ok(M.altStandIns(tree)[alt])
  assert.ok(RootSearch.confirmationFor("omarchy:" + alt, "open"), alt)
})
