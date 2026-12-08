// ScopeSource's command runs: one completion per run whatever Quickshell
// reports (exited, running -> false without exited for a command that can't
// start, both), the watchdog, the output cap, and the command ScopeSource
// builds (Scopes.bounded() around Scopes.capped()) against real processes: a
// hung `sh -c` and its children end at the deadline, and a flood of output
// stops at MAX_OUTPUT bytes, newlines or not.
// Suggestions: nothing is fetched for a scope with suggest off. The QML
// functions and handlers run as written, in a vm context.
const test = require("node:test")
const assert = require("node:assert/strict")
const fs = require("node:fs")
const os = require("node:os")
const path = require("node:path")
const vm = require("node:vm")
const { spawnSync } = require("node:child_process")
const Scopes = require("../core/Scopes.js")
const FoamyNative = require("../kit/node-loader.cjs").load("FoamyNative")
const FoamyI18nText = require("../kit/node-loader.cjs").load("FoamyI18nText")

const text = fs.readFileSync(path.join(__dirname, "../services/ScopeSource.qml"), "utf8")

// The block that starts at `signature` (after `anchor`, when given) and ends
// at the closing brace on its own line at `indentation`.
function block(signature, indentation, anchor) {
  const from = anchor ? text.indexOf(anchor) : 0
  assert.ok(from >= 0, anchor)
  const start = text.indexOf(signature, from)
  assert.ok(start >= 0, signature)
  const end = text.indexOf("\n" + " ".repeat(indentation) + "}", start) + indentation + 2
  assert.ok(end > start, signature)
  return text.slice(start, end)
}

function body(handler) {
  return handler.slice(handler.indexOf("{"))
}

// options.realSetItems runs ScopeSource's own setItems instead of recording
// the calls in loads.
function harness(scopes, options = {}) {
  const later = []
  const messages = []
  const loads = []
  const signals = []
  const watchdog = { interval: 0, active: false, restart() { this.active = true }, stop() { this.active = false } }
  const proc = {
    running: false, scopeId: "", scopeCommand: [], timeoutMs: 0, startedAt: 0, lines: [],
    stderrHead: "", command: [], starts: 0,
    signal(n) { signals.push(n) }
  }
  const suggestFetch = { calls: [], get(url, job) { this.calls.push({ url, job }) } }
  const suggestDelay = { restarts: 0, restart() { this.restarts++ } }
  const source = {
    pluginDir: "/plugin", queue: [], pendingSuggestion: null, suggestions: {}, items: {}, failures: {}, revision: 0,
    scope: id => scopes.find(s => s.id === id) || null,
    message: (level, message) => messages.push(message),
    setItems: (id, list, failure) => loads.push({ id, list, failure })
  }
  const context = vm.createContext({
    source, proc, watchdog, suggestFetch, suggestDelay, Scopes, FoamyNative, FoamyI18nText, Date,
    Qt: { callLater: fn => { if (!later.includes(fn)) later.push(fn) } }
  })
  const names = ["refresh", "next", "finish", "keepLine", "keepStderr", "suggest", "storeSuggestions", "fetchSuggestions"]
  for (const name of options.realSetItems ? names.concat(["setItems"]) : names) {
    vm.runInContext(block("function " + name + "(", 2), context)
    source[name] = context[name]
  }
  const exited = block("onExited: function (exitCode, exitStatus)", 4, "id: proc")
  const runningChanged = block("onRunningChanged: {", 4, "id: proc")
  const triggered = block("onTriggered: {", 4, "id: watchdog")
  const finished = block("onFinished: function (job, text, failure)", 4, "id: suggestFetch")
  // Quickshell: a start sets running; the process ends with exited() and
  // then running -> false; a command that can't start gets only the latter.
  Object.defineProperty(proc, "running", {
    get() { return this._running || false },
    set(value) { if (value && !this._running) this.starts++; this._running = value }
  })
  return {
    source, proc, watchdog, messages, loads, signals, suggestFetch, suggestDelay,
    enqueue(...ids) { source.queue = source.queue.concat(ids); source.next() },
    flush() { while (later.length) later.shift()() },
    exit(code, status = 0) {
      proc._running = false
      vm.runInContext("(" + exited.slice(exited.indexOf("function")) + ")(" + code + ", " + status + ")", context)
    },
    stopped() {
      proc._running = false
      vm.runInContext("with (proc) (function() " + body(runningChanged) + ")()", context)
    },
    fire() { vm.runInContext("(function() " + body(triggered) + ")()", context) },
    // BoundedFetch's reply for a suggestion request.
    finished(job, reply, failure) {
      vm.runInContext("(" + finished.slice(finished.indexOf("function")) + ")", context)(job, reply, failure)
    }
  }
}

const scope = (id, command, timeout = 10000) => ({ id, source: { type: "command", command, timeout } })
// A failure ([text, values]) made in the vm, as plain data to compare.
const plain = (value) => JSON.parse(JSON.stringify(value))

test("a command scope that can't start fails once and the queue goes on", () => {
  const h = harness([scope("broken", ["no-such-command"]), scope("hosts", ["printf", "a\\nb\\n"])])
  h.enqueue("broken", "hosts")
  assert.equal(h.proc.scopeId, "broken")
  assert.deepEqual(Array.from(h.proc.command), ["timeout", "--kill-after=1s", "10s", "bash", "-c", Scopes.CAPPED_SCRIPT, "foamy-scope", "no-such-command"])
  assert.equal(h.watchdog.interval, 10000 + Scopes.WATCHDOG_GRACE_MS)
  // Quickshell: no started, no exited; only running -> false.
  h.stopped()
  assert.deepEqual(plain(h.loads), [{ id: "broken", list: null, failure: ["couldn't start", []] }])
  assert.deepEqual(h.messages, ["scope broken: couldn't start"])
  assert.equal(h.proc.scopeId, "")
  assert.equal(h.watchdog.active, false)
  h.flush()
  assert.equal(h.proc.scopeId, "hosts")
  assert.equal(h.proc.starts, 2)
  h.proc.lines = ["a", "b"]
  h.exit(0)
  h.stopped()
  h.flush()
  assert.equal(h.loads.length, 2, "exited and running -> false finish the run once")
  assert.deepEqual(h.loads[1].list.map(i => i.title), ["a", "b"])
  assert.equal(h.loads[1].failure, null)
})

test("exit failures: deadline, helper missing, stderr, timeout's own report", () => {
  const native = Scopes.BUILTINS.find(s => s.id === "ssh")
  const h = harness([scope("slow", ["sleep", "60"], 500), { id: "ssh", source: native.source }, scope("bad", ["false"])])
  h.enqueue("slow")
  h.proc.startedAt = Date.now() - 600
  h.exit(9, 1)
  h.flush()
  h.enqueue("ssh")
  assert.ok(Scopes.isNativeCommand(h.proc.scopeCommand))
  h.exit(127)
  h.flush()
  h.enqueue("bad")
  h.source.keepStderr("\ntimeout: failed to run command 'nope': No such file or directory\n")
  h.exit(127)
  assert.deepEqual(plain(h.loads.map(l => l.failure)), [["timed out", []], [FoamyNative.UNAVAILABLE_TEXT, []], ["failed to run command 'nope': No such file or directory", []]])
  // A command's own exit 124 is no timeout, also after the deadline.
  h.flush()
  h.enqueue("bad")
  h.proc.startedAt = Date.now() - 20000
  h.exit(124)
  assert.deepEqual(plain(h.loads[3].failure), ["exited with code %1", [124]])
  assert.equal(h.messages[3], "scope bad: exited with code 124", "the log has the English text")
})

test("the watchdog ends a run whose exit never comes, or whose start was lost", () => {
  const h = harness([scope("hung", ["sleep", "60"], 500), scope("next", ["true"])])
  h.enqueue("hung", "next")
  h.proc.running = true
  h.fire()
  assert.deepEqual(h.signals, [9])
  assert.deepEqual(plain(h.loads[0].failure), ["timed out", []])
  h.flush()
  assert.equal(h.proc.scopeId, "", "the next run waits for the killed one to exit")
  h.exit(9, 1)
  h.stopped()
  assert.equal(h.loads.length, 1, "the late exit of a given-up run is ignored")
  h.flush()
  assert.equal(h.proc.scopeId, "next")
  // Not running at all when the watchdog fires: the start was lost.
  h.proc._running = false
  h.fire()
  assert.deepEqual(plain(h.loads[1].failure), ["couldn't start", []])
  assert.deepEqual(h.signals, [9])
})

test("a run cut at MAX_OUTPUT keeps the whole lines before the cut", () => {
  const h = harness([scope("flood", ["yes"])])
  h.enqueue("flood")
  h.proc.running = true
  for (const line of ["one", "two", "thr"]) h.source.keepLine(line)
  // head -c closed the pipe; the command died of SIGPIPE (pipefail: 141).
  h.exit(Scopes.CAPPED_EXIT)
  assert.deepEqual(h.loads.map(l => [l.failure, l.list.map(i => i.title)]), [[null, ["one", "two"]]], "the cut line is dropped")
  assert.ok(h.messages[0].includes("output is over " + Scopes.MAX_OUTPUT + " bytes"))
  // At most MAX_STDERR of stderr is kept.
  h.flush()
  h.enqueue("flood")
  for (let i = 0; i < 10; i++) h.source.keepStderr("e".repeat(1000))
  assert.equal(h.proc.stderrHead.length, Scopes.MAX_STDERR)
})

test("a run whose scope changed while it ran is dropped, and the new definition runs", () => {
  const scopes = [scope("hosts", ["old-lister"]), scope("other", ["true"])]
  const h = harness(scopes)
  h.source.refresh("hosts")
  assert.deepEqual(Array.from(h.proc.scopeCommand), ["old-lister"])
  h.proc.running = true
  // The scope file is saved with another command while the old one runs;
  // entering the scope again asks for its items.
  scopes[0] = scope("hosts", ["new-lister"])
  h.source.refresh("hosts")
  assert.deepEqual(Array.from(h.source.queue), ["hosts"], "the new definition is queued")
  h.proc.lines = ["stale"]
  h.exit(0)
  h.stopped()
  assert.deepEqual(h.loads, [], "the old command's list is not the new scope's")
  h.flush()
  assert.deepEqual(Array.from(h.proc.scopeCommand), ["new-lister"])
  h.proc.lines = ["fresh"]
  h.exit(0)
  assert.deepEqual(h.loads.map(l => l.list.map(i => i.title)), [["fresh"]])
  // An unchanged scope is not queued twice while it runs; a removed one's
  // result goes nowhere.
  h.flush()
  h.source.refresh("other")
  h.proc.running = true
  h.source.refresh("other")
  assert.deepEqual(Array.from(h.source.queue), [])
  scopes.splice(1, 1)
  h.exit(1)
  assert.equal(h.loads.length, 1)
  assert.deepEqual(h.messages, [])
})

test("a failed refresh keeps the last list; the same list again keeps its array", () => {
  const h = harness([scope("hosts", ["lister"])], { realSetItems: true })
  const run = (lines, code) => {
    h.source.refresh("hosts")
    assert.equal(h.proc.scopeId, "hosts")
    h.proc.lines = lines
    h.exit(code)
    h.stopped()
    h.flush()
  }
  run(["a", "b"], 0)
  const first = h.source.items.hosts
  assert.deepEqual(first.map(i => i.title), ["a", "b"])
  run([], 1)
  assert.equal(h.source.items.hosts, first, "the failed run keeps the list on screen")
  assert.deepEqual(plain(h.source.failures.hosts), ["exited with code %1", [1]])
  run(["a", "b"], 0)
  assert.equal(h.source.items.hosts, first, "an unchanged list keeps its array, so nothing rebuilds")
  assert.deepEqual(Object.keys(h.source.failures), [], "a good run clears the failure")
  run(["c"], 0)
  assert.deepEqual(h.source.items.hosts.map(i => i.title), ["c"])
})

// The SSH scope keeps every host its helper lists (up to 10,000). Any other
// command keeps 5,000 items, a list the search helper can take, also one
// that a scope file puts in place of the SSH scope's own.
test("a run's items: the SSH helper's host list keeps 10,000, any other command 5,000", () => {
  const ssh = Scopes.merge(Scopes.BUILTINS, []).scopes.find(s => s.id === "ssh")
  const file = Scopes.parseFile("ssh.json", JSON.stringify({ id: "ssh", source: { type: "command", command: ["my-inventory"] } }))
  const own = Scopes.merge(Scopes.BUILTINS, [{ name: "ssh.json", definition: file.definition }]).scopes.find(s => s.id === "ssh")
  const lines = Array.from({ length: 10010 }, (_, i) => "host" + i)
  // The items a run of the scope's command keeps of those lines.
  const kept = definition => {
    const h = harness([definition])
    h.source.refresh(definition.id)
    h.proc.lines = lines.slice()
    h.exit(0)
    return h.loads[0].failure || h.loads[0].list.length
  }
  assert.equal(kept(ssh), 10000, "the SSH scope keeps every host its helper lists")
  assert.equal(kept(scope("hosts", ["lister"])), 5000, "another command scope keeps 5,000 items")
  assert.deepEqual(Array.from(own.source.command), ["my-inventory"])
  assert.equal(kept(own), 5000, "a scope file that gives the SSH scope its own command keeps 5,000 items")
})

test("suggestions: no request for a scope with suggest off; the typed text is URL-encoded; a failed reply lists nothing", () => {
  const scopes = Scopes.merge(Scopes.BUILTINS, [{ name: "duckduckgo.json", definition: { id: "duckduckgo", suggest: true } }]).scopes
  const h = harness(scopes)
  h.source.suggest("google", "private text")
  assert.equal(h.suggestDelay.restarts, 1, "typing waits for a pause")
  h.source.fetchSuggestions()
  h.source.suggest("no-such-scope", "private text")
  h.source.fetchSuggestions()
  assert.deepEqual(h.suggestFetch.calls, [], "nothing is sent while suggestions are off")
  h.source.suggest("duckduckgo", "rust & async")
  h.source.fetchSuggestions()
  h.source.fetchSuggestions()
  assert.deepEqual(h.suggestFetch.calls.map(c => c.url), ["https://duckduckgo.com/ac/?q=rust%20%26%20async&type=list"], "one request per pause")
  const job = h.suggestFetch.calls[0].job
  h.finished(job, '[{"phrase":"rust async book"}]', "")
  assert.equal(h.source.suggestions.duckduckgo.query, "rust & async")
  assert.deepEqual(Array.from(h.source.suggestions.duckduckgo.items), ["rust async book"])
  h.finished(job, '[{"phrase":"cut off"}]', "reply is over 262144 bytes")
  assert.deepEqual(Array.from(h.source.suggestions.duckduckgo.items), [], "a failed reply clears the old suggestions")
})

test("a suggestion job belongs to the definition that scheduled it", () => {
  const first = Scopes.merge(Scopes.BUILTINS, [{ name: "duckduckgo.json", definition: { id: "duckduckgo", suggest: true } }]).scopes.find(s => s.id === "duckduckgo")
  const scopes = [first]
  const h = harness(scopes)
  h.source.suggest("duckduckgo", "same")
  h.source.fetchSuggestions()
  const old = h.suggestFetch.calls[0].job
  h.source.suggest("duckduckgo", "retired before launch")

  scopes[0] = { ...first, suggestUrl: "https://example.invalid/other?q={query}" }
  h.source.fetchSuggestions()
  h.finished(old, '["same",["old provider"]]', "")
  assert.equal(h.source.suggestions.duckduckgo, undefined, "a reply from an edited provider is discarded")
  assert.equal(h.suggestFetch.calls.length, 1, "the earlier debounce does not send the query to the edited provider")

  h.source.suggest("duckduckgo", "same")
  h.source.fetchSuggestions()
  const current = h.suggestFetch.calls[1]
  assert.equal(current.url, "https://example.invalid/other?q=same")
  h.finished(current.job, '["same",["new provider"]]', "")
  assert.deepEqual(plain(h.source.suggestions.duckduckgo.items), ["new provider"])

  scopes[0] = { ...first }
  h.finished(old, '["same",["old provider"]]', "")
  assert.deepEqual(plain(h.source.suggestions.duckduckgo.items), ["new provider"], "restoring a definition does not revive its old job")
})

// The command ScopeSource runs for a scope.
function scopeCommand(command, ms) {
  const h = harness([scope("probe", command, ms)])
  h.enqueue("probe")
  return Array.from(h.proc.command)
}

// Real processes run as ScopeSource runs them: the pid file lists every
// process the command started; none may be left after it ends. The sleeps
// outlive both deadlines by far but stay short: spawnSync waits for them
// even after its own timeout, so a lost deadline fails in about 20 s.
function runBounded(t, script, ms) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "foamy-menu-bounded-"))
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }))
  const pids = path.join(dir, "pids")
  const [cmd, ...args] = scopeCommand(["sh", "-c", script, "probe", pids], ms)
  const started = Date.now()
  const result = spawnSync(cmd, args, { encoding: "utf8", timeout: 15000 })
  const elapsed = Date.now() - started
  const listed = fs.readFileSync(pids, "utf8").trim().split(/\s+/).filter(Boolean)
  // A killed orphan is a zombie until its new parent reaps it: that's gone.
  const running = pid => {
    try { return !/^\d+ \(.*\) Z /.test(fs.readFileSync("/proc/" + pid + "/stat", "utf8")) } catch (e) { return false }
  }
  let alive = listed.filter(running)
  for (let i = 0; i < 20 && alive.length; i++) {
    Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 50)
    alive = alive.filter(running)
  }
  assert.equal(listed.length, 2, "both pids recorded")
  return { result, elapsed, alive }
}

test("a hung sh -c and its children end at the deadline", (t) => {
  const r = runBounded(t, 'sleep 20 & echo $! >> "$1"; echo $$ >> "$1"; sleep 20', 300)
  assert.ok(r.elapsed >= 300, "not before the deadline: " + r.elapsed)
  // The group gets its SIGKILL a second later, timeout included.
  assert.equal(r.result.signal, "SIGKILL")
  assert.ok(Scopes.timedOut(9, 1, r.elapsed, 300))
  assert.deepEqual(r.alive, [])
})

test("a child that ignores SIGTERM is SIGKILLed a second later when the command died of it", (t) => {
  // The child holds no output, so the pipeline ends with the command.
  const r = runBounded(t, '(trap "" TERM; exec sleep 20) >/dev/null 2>&1 & echo $! >> "$1"; echo $$ >> "$1"; sleep 20', 300)
  for (const pid of r.alive) process.kill(Number(pid), "SIGKILL")
  assert.ok(r.elapsed >= 1300, "not before the kill-after second: " + r.elapsed)
  assert.equal(r.result.signal, "SIGKILL")
  assert.ok(Scopes.timedOut(9, 1, r.elapsed, 300))
  assert.deepEqual(r.alive, [])
})

test("a command that ignores SIGTERM is SIGKILLed a second later, children too", (t) => {
  const r = runBounded(t, 'trap "" TERM; sh -c \'trap "" TERM; sleep 20\' & echo $! >> "$1"; echo $$ >> "$1"; sleep 20', 300)
  assert.ok(r.elapsed >= 1300, "not before the kill-after second: " + r.elapsed)
  // timeout SIGKILLs its own group, itself included (Quickshell: crash, code 9).
  assert.equal(r.result.signal, "SIGKILL")
  assert.ok(Scopes.timedOut(9, 1, r.elapsed, 300))
  assert.deepEqual(r.alive, [])
})

// Quickshell's line reader holds a line until its newline arrives, so output
// without newlines used to grow in the shell until the deadline (a 300 MB
// probe: one read, the shell past 345 MB). The wrapper stops it at the cap.
for (const [name, flood] of [["without newlines", "yes | tr -d '\\n'"], ["in lines", "yes"]]) {
  test("output " + name + " stops at MAX_OUTPUT bytes, and the run reads as capped", () => {
    const [cmd, ...args] = scopeCommand(["sh", "-c", flood], 20000)
    const started = Date.now()
    const result = spawnSync(cmd, args, { maxBuffer: 2 * Scopes.MAX_OUTPUT, timeout: 30000 })
    assert.equal(result.error, undefined, "the output stayed under twice the cap")
    assert.equal(result.stdout.length, Scopes.MAX_OUTPUT)
    assert.ok(Scopes.wasCapped(result.status, 0), "exit " + result.status + " " + result.signal)
    assert.ok(Date.now() - started < 15000, "stopped at the cap, not at the deadline")
  })
}

test("output under the cap and the command's own exit pass through the wrapper", () => {
  const run = (command) => {
    const [cmd, ...args] = scopeCommand(command, 10000)
    return spawnSync(cmd, args, { encoding: "utf8", timeout: 15000 })
  }
  // Values stay arguments: nothing in them is shell code.
  const odd = "$(touch nope) `id` ; | \"quoted\" 'single'"
  const echo = run(["printf", "%s\\t%s\\n", odd, "é"])
  assert.equal(echo.status, 0)
  assert.equal(echo.stdout, odd + "\té\n")
  assert.equal(run(["sh", "-c", "exit 3"]).status, 3)
  const missing = run(["foamy-no-such-command"])
  assert.equal(missing.status, 127)
  assert.ok(FoamyNative.unavailable(missing.status))
  // bash's report without the wrapper's "foamy-scope: line 1: " (localized).
  assert.match(Scopes.exitFailure(missing.status, missing.stderr)[0], /^foamy-no-such-command: \S/)
})
