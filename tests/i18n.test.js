const test = require("node:test")
const assert = require("node:assert/strict")
const fs = require("node:fs")
const path = require("node:path")

const root = path.join(__dirname, "..")
const en = require("../i18n/en.json")
const no = require("../i18n/no.json")
const read = (name) => fs.readFileSync(path.join(root, name), "utf8")
const tokens = (s) => [...String(s).matchAll(/%[1-9][0-9]*|\{\w+\}/g)].map((m) => m[0]).sort()

// The kit's own lookup and substitution, run on catalog text.
const I18n = require("../kit/node-loader.cjs").load("FoamyI18nText")
const t = (catalog, key, values) => I18n.translator(catalog, en).t(key, values)

test("English is keyed by itself; Norwegian has every key with the same holes", () => {
  for (const [key, value] of Object.entries(en)) assert.equal(value, key)
  assert.deepEqual(Object.keys(no).sort(), Object.keys(en).sort())
  for (const key of Object.keys(en)) assert.deepEqual(tokens(no[key]), tokens(key), key)
  assert.equal(t(no, "Use “%1” with…", ["ssh"]), "Bruk «ssh» med…")
})

function addLauncherKeys(keys) {
  const qml = ["Backend.qml", "ui/LauncherWindow.qml", "ui/ActionPanel.qml", "ui/Alert.qml"].map(read).join("\n")
  for (const [, key] of qml.matchAll(/(?:FoamyI18n\.t|window\.t|backend\.tr)\("((?:[^"\\]|\\.)*)"/g)) keys.add(key)
  for (const [, key] of qml.matchAll(/showToast\("\w+", (?:saved \? )?"([^"]+)"(?: : "([^"]+)")?/g)) keys.add(key)
  for (const [, a, b] of qml.matchAll(/saved \? "([^"]+)" : "([^"]+)"/g)) { keys.add(a); keys.add(b) }
  for (const [, key] of qml.matchAll(/title: "(Copy Error Message|Save Alias)"/g)) keys.add(key)
  const titles = qml.match(/var titles = (\{[^}]*\})/)
  for (const [, key] of titles[1].matchAll(/: "([^"]+)"/g)) keys.add(key)
  const js = read("core/RootSearch.js")
  for (const pattern of [/title: "([^"]+)"/g, /subtitle: "([^"]+)"/g, /typeLabel: "([^"]+)"/g, /message: "([^"]+)"/g, /primary: "([^"]+)"/g, /add\("([^"]+)"/g, /return \["([^"]+)"/g, /\? \["([^"]+)"/g, /: \["([^"]+)"/g, /"(Change Alias|Set Alias|Command|Menu)"/g])
    for (const [, key] of js.matchAll(pattern)) keys.add(key)
  const scopes = read("core/Scopes.js")
  const builtins = scopes.slice(scopes.indexOf("var BUILTINS"), scopes.indexOf("function isPlainObject"))
  for (const [, key] of builtins.matchAll(/(?:title|subtitle|itemsTitle|placeholder|emptyText|openTitle): "([^"]+)"/g)) keys.add(key)
  for (const [, key] of scopes.matchAll(/\|\| "([A-Z][a-z]+)"/g)) keys.add(key)
}

function addCalculatorKeys(keys, units) {
  const calc = read("core/Calculator.js")
  // Calculator: context templates ([ "…", [values] ]), base names, and the
  // long unit names it passes through ENV.translate.
  for (const [, key] of calc.matchAll(/\["([^"]+)", \[/g)) keys.add(key)
  for (const [, key] of calc.match(/16: "Hexadecimal"[^}]*\}/)[0].matchAll(/: "([^"]+)"/g)) keys.add(key)
  const longUnits = [...calc.matchAll(/def\(\[[^\]]*\], \[("[^\]]+)\], [^\n]*long: true/g)]
  // Every unit marked long must be found here, or a new one would go unchecked.
  assert.equal(longUnits.length, (calc.match(/long: true/g) || []).length, "every long unit definition is read")
  for (const [, names] of longUnits)
    for (const [, name] of names.matchAll(/"([^"]+)"/g)) { keys.add(name); units.add(name) }
}

function addSettingKeys(keys) {
  // The settings view: titles, sections, choices and how values read.
  const Settings = require("../core/Settings.js")
  for (const s of Settings.SECTIONS) keys.add(s)
  for (const f of Settings.fields.filter((x) => !x.hidden)) {
    keys.add(f.title)
    if (f.emptyTitle) keys.add(f.emptyTitle)
    for (const title of Object.values(f.optionTitles || {})) keys.add(title)
    for (const value of [f.defaultValue, f.min, f.max, f.type === "boolean" ? !f.defaultValue : undefined, 0]) {
      if (value === undefined || (value === 0 && f.type === "string")) continue
      keys.add(Settings.display(f, value)[0])
    }
    keys.add(Settings.hint(f)[0])
  }
}

// Strings the code translates: t()/tr() calls, and English data the UI
// translates when it shows it (section, action, type and About labels).
function usedKeys() {
  const keys = new Set()
  const units = new Set()
  // Lowercase keys that are UI text all the same, for the check below.
  const fragments = new Set()
  addLauncherKeys(keys)
  addCalculatorKeys(keys, units)
  addSettingKeys(keys)
  for (const key of ["Today", "Tomorrow", "Yesterday", "Query", "Scope", "Recent", "Items", "Open"]) keys.add(key)
  // The paste failures kit/FoamyClipboard.qml reports for the launcher's toast.
  for (const [, key] of read("kit/FoamyClipboard.qml").matchAll(/reader\.failed\("([^"]+)"\)/g)) keys.add(key)
  // The kit's text for a missing bundled helper, the SSH and Games scopes' failure.
  keys.add(require("../kit/node-loader.cjs").load("FoamyNative").UNAVAILABLE_TEXT)
  keys.add("That value isn't allowed.")
  keys.add("Couldn't save the setting.")
  // Why a store refuses a change, as [text, values] the read-only toast
  // translates after "%1 is read-only: ", and why a scope did not load,
  // which its empty view translates.
  for (const file of ["services/JsonStore.qml", "core/Migrate.js", "services/ScopeSource.qml", "core/Scopes.js"])
    for (const [, key] of read(file).replace(/^\s*\/\/.*$/gm, "").matchAll(/\["([^"]+)", \[/g)) { keys.add(key); fragments.add(key) }
  return { keys, units, fragments }
}

test("every string the launcher translates has a catalog entry", () => {
  // Identifiers (lowercase) are not UI text; the long unit names and the
  // fragments are.
  const { keys, units, fragments } = usedKeys()
  const missing = [...keys].filter((key) => (/^[A-Z%“]/.test(key) || units.has(key) || fragments.has(key)) && !Object.hasOwn(en, key) && key !== "Foamy Menu")
  assert.deepEqual(missing, [])
})
