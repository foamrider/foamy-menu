
var SEPARATORS = "\t\n -./()[]"
var MAX = Number.MAX_SAFE_INTEGER
var SEARCH_TERM_WINDOW_MS = 1468800000

var TYPE_PRIORITY = {
  application: 5,
  command: 4,
  quicklink: 3,
  "menu-bar": 3,
  preference: 1,
  file: 1,
  "calendar-event": 1,
  contact: 0
}

function isSeparator(ch) {
  return ch !== "" && SEPARATORS.indexOf(ch) !== -1
}

// Lowercase as the helper's matcher does, one letter at a time. Only the
// final sigma lowercases by context ("ΟΣ" gives "ος", the matcher "οσ"), so
// fold it after every lowercasing. search/src/strictness.rs does the same.
function lower(s) {
  return String(s).toLowerCase().replace(/ς/g, "σ")
}


function normalize(s) {
  var text = String(s === undefined || s === null ? "" : s)
  var boundaries = []
  for (var i = 0; i < text.length; i++) {
    boundaries.push(i > 0 && /[a-z0-9]/.test(text.charAt(i - 1)) && /[A-Z]/.test(text.charAt(i)))
  }
  return { normalizedText: lower(text), wordBoundaries: boundaries }
}

var TRANSLIT = {
  "ß": "ss", "æ": "ae", "Æ": "AE", "ø": "o", "Ø": "O", "đ": "d", "Đ": "D",
  "ł": "l", "Ł": "L", "œ": "oe", "Œ": "OE", "þ": "th", "Þ": "Th", "ð": "d", "Ð": "D",
  "ı": "i", "ħ": "h", "Ħ": "H"
}

function transliterate(s) {
  var text = String(s === undefined || s === null ? "" : s)
  if (typeof text.normalize === "function") text = text.normalize("NFD").replace(/[̀-ͯ]/g, "")
  var out = ""
  for (var i = 0; i < text.length; i++) {
    var ch = text.charAt(i)
    out += TRANSLIT[ch] !== undefined ? TRANSLIT[ch] : ch
  }
  return out.replace(/ς/g, "σ")
}


// Reject queries whose letters cannot appear in order before scoring the rows.
function containsSubsequence(t, q, querySep) {
  var ti = 0
  for (var qi = 0; qi < q.length; qi++) {
    var ch = q.charAt(qi)
    if (querySep(ch)) {
      for (var s = ti; s < t.length; s++) {
        if (isSeparator(t.charAt(s))) { ti = s + 1; break }
      }
    } else {
      var found = t.indexOf(ch, ti)
      if (found < 0) return false
      ti = found + 1
    }
  }
  return true
}

function fuzzyCellScore(t, bounds, col, firstRow, sepMatch) {
  if (sepMatch) return 1
  if (firstRow && col === 0) return 4
  var wordStart = bounds[col] || (col > 0 && isSeparator(t.charAt(col - 1)))
  return wordStart && !isSeparator(t.charAt(col)) ? 3 : 2
}

// Adjacent matches keep the previous score. Every longer gap costs one,
// so only the best earlier column matters as the row advances.
function scoreRow(t, bounds, ch, chSep, prev, first, end) {
  var scores = []
  for (var i = 0; i < t.length; i++) scores.push(-Infinity)
  var firstCol = -1
  var earlier = -Infinity
  for (var col = first + 1; col < end; col++) {
    if (prev && col >= first + 2) earlier = Math.max(earlier, prev[col - 2])
    var tc = t.charAt(col)
    var sepMatch = chSep && isSeparator(tc)
    if (tc !== ch && !sepMatch) continue
    var preceding = prev ? Math.max(prev[col - 1], earlier - 1) : 0
    if (preceding === -Infinity) continue
    scores[col] = preceding + fuzzyCellScore(t, bounds, col, !prev, sepMatch)
    if (firstCol < 0) firstCol = col
  }
  return { firstCol: firstCol, scores: scores }
}

function fuzzyMatch(target, query, options) {
  var literalDots = !!(options && options.literalQueryDots)
  var tn = normalize(target)
  var t = tn.normalizedText
  var bounds = tn.wordBoundaries
  var q = lower(query === undefined || query === null ? "" : query)

  function querySep(ch) {
    if (literalDots && ch === ".") return false
    return isSeparator(ch)
  }

  if (q.length === 0) return "unmatched"
  if (t === q) return "exact"

  var sepCount = 0
  for (var i = 0; i < q.length; i++) if (querySep(q.charAt(i))) sepCount++
  var u = q.length - sepCount
  if (u > t.length) return "unmatched"

  if (u > 2 && !containsSubsequence(t, q, querySep)) return "unmatched"
  return scoreQuery(t, bounds, q, querySep, u)
}

function scoreQuery(t, bounds, q, querySep, u) {
  var n = t.length
  var prev = null
  var d = -1
  var p = 0
  var skipped = 0

  for (var row = 0; row < q.length; row++) {
    var ch = q.charAt(row)
    var chSep = querySep(ch)
    var end = Math.min(n, n - (u - 1 - p))
    var result = scoreRow(t, bounds, ch, chSep, prev, d, end)
    if (result.firstCol >= 0) {
      d = result.firstCol
      p++
      prev = result.scores
    } else if (chSep) {
      skipped++
    } else {
      return "unmatched"
    }
  }

  if (!prev) return "unmatched"
  var best = -Infinity
  for (var k = 0; k < prev.length; k++) if (prev[k] > best) best = prev[k]
  if (best === -Infinity) return "unmatched"
  return { score: best, skipped: skipped }
}

function matchScore(match) {
  if (match === "exact") return MAX
  if (!match || match === "unmatched") return -MAX
  return match.score
}

// The search strictness levels. The helper applies the same score and
// thresholds (search/src/strictness.rs); change both together, and
// tests/search-parity.test.js checks that they agree.
function passesThreshold(match, queryLength, sensitivity) {
  if (match === "exact") return true
  if (!match || match === "unmatched") return false
  var mode = sensitivity || "medium"
  var len = queryLength - match.skipped
  if (mode === "low") return true
  if (mode === "high") return match.score > 2 * len
  return match.score >= 1.5 * (len - 2) + 4
}

function aliasMatch(alias, query) {
  var a = String(alias || "").toLowerCase()
  var q = String(query || "").toLowerCase()
  if (!a || !q) return "unmatched"
  if (a === q) return "exact"
  if (a.length > q.length && a.indexOf(q) === 0) return "prefix"
  return "unmatched"
}

function searchTermMatch(terms, query, frecency, openedAtMs, nowMs) {
  var none = { kind: "none", count: 0 }
  if (!Array.isArray(terms) || terms.length === 0) return none
  if (!(Number(frecency) > 1)) return none
  if (!Number.isFinite(openedAtMs)) return none
  if (nowMs - openedAtMs > SEARCH_TERM_WINDOW_MS) return none
  var q = String(query || "").toLowerCase()
  if (!q) return none

  var best = none
  for (var i = 0; i < terms.length; i++) {
    var raw = terms[i]
    var s = String(raw && typeof raw === "object" ? raw.term : raw || "").toLowerCase()
    if (!s) continue
    var m = none
    if (s === q) m = { kind: "exact", count: 0 }
    else if (s.length > q.length && s.indexOf(q) === 0) m = { kind: "prefix", count: 0 }
    else if (q.indexOf(s) === 0) {
      var leftover = q.length - s.length
      if (leftover >= 1 && leftover <= 3) m = { kind: "overbounds", count: leftover }
    }
    if (searchTermRank(m) > searchTermRank(best)) best = m
  }
  return best
}

function searchTermClass(m) {
  if (!m) return 0
  if (m.kind === "exact") return 3
  if (m.kind === "prefix") return 2
  if (m.kind === "overbounds") return 1
  return 0
}

function searchTermRank(m) {
  return searchTermClass(m) * 10 + (m && m.kind === "overbounds" ? m.count : 0)
}

function wholeWordIn(title, q) {
  var tn = normalize(title)
  var t = tn.normalizedText
  var b = tn.wordBoundaries
  var from = 0
  while (true) {
    var at = t.indexOf(q, from)
    if (at < 0) return false
    var endAt = at + q.length
    var startOk = at === 0 || isSeparator(t.charAt(at - 1)) || b[at]
    var endOk = endAt === t.length || isSeparator(t.charAt(endAt)) || b[endAt]
    if (startOk && endOk) return true
    from = at + 1
  }
}


function buildRecord(candidate, query, options) {
  var opts = options || {}
  var sensitivity = opts.sensitivity || "medium"
  var nowMs = typeof opts.nowMs === "number" ? opts.nowMs : Date.now()
  var literalDots = !!opts.literalQueryDots
  var c = candidate || {}
  var q = String(query || "").trim().toLowerCase()
  var tq = transliterate(q)
  var frecency = typeof c.frecency === "number" && isFinite(c.frecency) ? c.frecency : 1

  var record = {
    candidate: c,
    query: q,
    type: c.type,
    typePriority: TYPE_PRIORITY[c.type] !== undefined ? TYPE_PRIORITY[c.type] : 0,
    frecency: frecency,
    hasAlias: !!c.alias,
    alias: aliasMatch(c.alias, q),
    isBoostedSearchTerm: false,
    title: "unmatched",
    titleMatch: "none",
    titleScore: -MAX,
    alternates: [],
    subtitle: null,
    subtitleExact: false,
    subtitleScore: -MAX,
    keywords: [],
    searchTerm: { kind: "none", count: 0 },
    textMatched: false,
    isMatching: !!c.alwaysMatching
  }
  if (!q) return record

  record.isBoostedSearchTerm = Array.isArray(c.boostedTerms) && c.boostedTerms.some(function(term) {
    return String(term || "").toLowerCase() === q
  })

  if (opts.fleaHits) return fleaRecord(record, opts.fleaHits[c.id], frecency, nowMs)

  matchTextFields(record, tq, literalDots)
  record.searchTerm = searchTermMatch(c.searchTerms, q, frecency, c.openedAt, nowMs)

  // The length of the query as matched, as the helper counts it.
  var len = tq.length
  record.textMatched = record.alias !== "unmatched"
    || passesThreshold(record.title, len, sensitivity)
    || record.alternates.some(function(m) { return passesThreshold(m, len, sensitivity) })
    || passesThreshold(record.subtitle, len, sensitivity)
    || record.keywords.some(function(m) { return passesThreshold(m, len, sensitivity) })
  record.isMatching = !!c.alwaysMatching || record.textMatched
  return record
}

// Every field is folded as the query is (transliterate), the way the
// helper receives them (FleaSearch.entries), so both match the same rows.
function fold(value) { return transliterate(String(value || "")) }

function matchTextFields(record, tq, literalDots) {
  var c = record.candidate
  var options = { literalQueryDots: literalDots }
  function match(text) { return fuzzyMatch(text, tq, options) }
  var folded = fold(c.title)
  var title = folded
  // For a query that starts with "/", the title's first "/" becomes a space,
  // as in Raycast's root search: Omacast ported it from its notes on Raycast's
  // ranker (reference/02-backend.md §4.2, "JYi"), which give no reason. The
  // helper does not do it. A query separator matches any title separator, so
  // the matched rows stay the same; only the prefix and whole-word checks,
  // and so the ranking, see the space. A title that is the whole query keeps
  // its "/", so it stays an exact match at every strictness, as in the helper.
  if (tq.charAt(0) === "/" && lower(folded) !== tq) title = title.replace("/", " ")
  var titleLower = lower(title)
  var alternates = Array.isArray(c.alternateTitles) ? c.alternateTitles.map(fold) : []
  record.title = match(title)
  if (record.title === "exact") record.titleMatch = "exact"
  else if (titleLower.indexOf(tq) === 0 || alternates.some(function(a) { return lower(a).indexOf(tq) === 0 }))
    record.titleMatch = "prefix"
  record.titleScore = matchScore(record.title)

  record.alternates = alternates.map(match)

  var subtitle = fold(c.subtitle)
  if (subtitle && subtitle.toLowerCase() !== folded.toLowerCase()) {
    record.subtitle = match(subtitle)
    record.subtitleExact = record.subtitle === "exact"
    record.subtitleScore = matchScore(record.subtitle)
  }

  var keywords = Array.isArray(c.keywords) ? c.keywords.map(fold) : []
  if (subtitle) {
    keywords.push(folded + " " + subtitle)
    keywords.push(subtitle + " " + folded)
  }
  if (c.bundleId && tq.indexOf(".") !== -1) keywords.push(fold(c.bundleId))
  record.keywords = keywords.map(match)

  adjustTitleScore(record, title, tq)
}

function adjustTitleScore(record, title, tq) {
  if (tq.length >= 3 && !/\s/.test(tq)) {
    if (record.title !== "exact" && wholeWordIn(title, tq)) {
      var floor = 4 + (tq.length - 1) * 2 + 0.5
      if (record.titleScore < floor) record.titleScore = floor
    }
    var exactAlternate = record.alternates.some(function(m) { return m === "exact" })
    if (exactAlternate) {
      record.titleMatch = "exact"
    } else {
      for (var i = 0; i < record.alternates.length; i++) {
        var s = matchScore(record.alternates[i])
        if (s > record.titleScore) record.titleScore = s
      }
    }
  }
}


var FLEA_EXACT = 5000000
var FLEA_PREFIX = 4000000
var FLEA_WORD = 3500000

function fleaMatch(score) {
  return score === null ? "unmatched" : score === FLEA_EXACT ? "exact" : { score: score, skipped: 0 }
}

function fleaRecord(record, hit, frecency, nowMs) {
  var c = record.candidate, q = record.query
  record.flea = true
  record.keywordScore = -MAX
  record.searchTerm = searchTermMatch(c.searchTerms, q, frecency, c.openedAt, nowMs)
  if (hit) {
    record.keywordScore = matchScore(fleaMatch(hit.keyword))
    record.title = fleaMatch(hit.title)
    record.titleScore = matchScore(record.title)
    record.subtitle = fleaMatch(hit.subtitle)
    record.subtitleExact = record.subtitle === "exact"
    record.subtitleScore = matchScore(record.subtitle)
    if (hit.title === FLEA_EXACT || hit.alternate === FLEA_EXACT) record.titleMatch = "exact"
    else if (hit.title === FLEA_PREFIX || hit.alternate === FLEA_PREFIX) record.titleMatch = "prefix"
    if (hit.alternate !== null) record.titleScore = Math.max(record.titleScore, matchScore(fleaMatch(hit.alternate)))
  }
  record.textMatched = record.alias !== "unmatched" || !!hit
  record.isMatching = !!c.alwaysMatching || record.textMatched
  return record
}

function collate(a, b) {
  return String(a || "").localeCompare(String(b || ""), undefined, { numeric: true, sensitivity: "base" })
}

function heuristic(record) {
  var h = record.candidate.sortHeuristic
  return typeof h === "number" && isFinite(h) ? h : 0
}

function comparePlain(a, b) {
  if (a.frecency !== b.frecency) return b.frecency - a.frecency
  if (a.hasAlias !== b.hasAlias) return a.hasAlias ? -1 : 1
  if (a.typePriority !== b.typePriority) return b.typePriority - a.typePriority
  var h = heuristic(a) - heuristic(b)
  if (h !== 0) return h
  var ext = collate(a.candidate.extensionTitle, b.candidate.extensionTitle)
  if (ext !== 0) return ext
  return collate(a.candidate.title, b.candidate.title)
}

function hasStrongMatch(r) {
  return r.alias === "exact" || r.alias === "prefix"
    || r.titleMatch === "exact" || r.titleMatch === "prefix"
    || r.subtitleExact
    || r.searchTerm.kind === "exact" || r.searchTerm.kind === "prefix"
}

function overboundsCount(r) {
  return r.searchTerm.kind === "overbounds" ? r.searchTerm.count : 0
}

function compareBoosted(a, b) {
  if (a.isBoostedSearchTerm !== b.isBoostedSearchTerm) {
    var boosted = a.isBoostedSearchTerm ? a : b
    var other = a.isBoostedSearchTerm ? b : a
    if (!(other.frecency > 1 && other.frecency > boosted.frecency)) return a.isBoostedSearchTerm ? -1 : 1
  }
  return 0
}

function compareContacts(a, b) {
  var aContact = a.typePriority === 0 && a.type === "contact"
  var bContact = b.typePriority === 0 && b.type === "contact"
  if (aContact !== bContact) {
    var contact = aContact ? a : b
    var rival = aContact ? b : a
    var contactWins = (contact.frecency > 1 && contact.frecency > rival.frecency)
      || (hasStrongMatch(contact) && !hasStrongMatch(rival))
    if (!contactWins) return aContact ? 1 : -1
  }
  return 0
}

function comparePrefixes(a, b) {
  var aAliasPrefix = a.alias === "prefix", bAliasPrefix = b.alias === "prefix"
  if (aAliasPrefix !== bAliasPrefix) return aAliasPrefix ? -1 : 1
  var aTermPrefix = a.searchTerm.kind === "prefix", bTermPrefix = b.searchTerm.kind === "prefix"
  if (aTermPrefix !== bTermPrefix) return aTermPrefix ? -1 : 1
  if ((aAliasPrefix && bAliasPrefix) || (aTermPrefix && bTermPrefix)) {
    if (a.frecency !== b.frecency) return b.frecency - a.frecency
  }

  var ao = overboundsCount(a), bo = overboundsCount(b)
  if ((ao >= 3 || bo >= 3) && ao !== bo) return bo - ao
  return 0
}

function compareScores(a, b) {
  var aBest = Math.max(a.titleScore, a.subtitleScore)
  var bBest = Math.max(b.titleScore, b.subtitleScore)
  if (aBest !== bBest) return bBest - aBest
  if (a.flea && b.flea && aBest === -MAX && a.keywordScore !== b.keywordScore)
    return b.keywordScore - a.keywordScore

  if (a.frecency !== b.frecency) return b.frecency - a.frecency
  if (a.flea && (aBest === FLEA_PREFIX || aBest === FLEA_WORD)) {
    var shorter = String(a.candidate.title || "").length - String(b.candidate.title || "").length
    if (shorter !== 0) return shorter
  }
  if (a.titleScore !== b.titleScore) return b.titleScore - a.titleScore
  if (a.typePriority !== b.typePriority) return b.typePriority - a.typePriority
  var h = heuristic(a) - heuristic(b)
  if (h !== 0) return h
  return collate(a.candidate.title, b.candidate.title)
}

function comparePromotions(a, b, context, term) {
  var alias = Number(b.alias === "exact") - Number(a.alias === "exact")
  if (alias) return alias

  if (context.hasExactTitle && context.hasExactSearchTerm) {
    if (term) return term
    if (a.searchTerm.kind === "exact" && a.frecency !== b.frecency) return b.frecency - a.frecency
  }
  return compareBoosted(a, b) || compareContacts(a, b)
}

function compareMatched(a, b, ctx) {
  var context = ctx || {}
  var term = Number(b.searchTerm.kind === "exact") - Number(a.searchTerm.kind === "exact")
  var promotion = comparePromotions(a, b, context, term)
  if (promotion) return promotion
  if (context.hasExactTitle) {
    var title = Number(b.titleMatch === "exact") - Number(a.titleMatch === "exact")
    if (title) return title
    if (a.titleMatch === "exact")
      return searchTermRank(b.searchTerm) - searchTermRank(a.searchTerm) || comparePlain(a, b)
  }
  if (term) return term
  if (a.searchTerm.kind === "exact") return comparePlain(a, b)

  if (a.subtitleExact !== b.subtitleExact) return a.subtitleExact ? -1 : 1
  if (a.subtitleExact)
    return b.frecency - a.frecency || b.titleScore - a.titleScore || comparePlain(a, b)
  return comparePrefixes(a, b) || compareScores(a, b)
}

function sign(x) {
  return x < 0 ? -1 : (x > 0 ? 1 : 0)
}

function stableSort(records, compare) {
  var indexed = records.map(function(r, i) { return { r: r, i: i } })
  indexed.sort(function(x, y) {
    var c = sign(compare(x.r, y.r))
    return c !== 0 ? c : x.i - y.i
  })
  return indexed.map(function(x) { return x.r })
}

function pinOf(record) {
  var p = record.candidate.pinPriority
  return typeof p === "number" && isFinite(p) ? p : null
}

function bucketContext(records) {
  return {
    hasExactTitle: records.some(function(r) { return r.titleMatch === "exact" }),
    hasExactSearchTerm: records.some(function(r) { return r.searchTerm.kind === "exact" })
  }
}

function byPinThen(then) {
  return function(a, b) {
    var d = pinOf(a) - pinOf(b)
    return d !== 0 ? d : then(a, b)
  }
}

function rank(candidates, query, options) {
  var list = Array.isArray(candidates) ? candidates : []
  var q = String(query || "").trim()
  var records = list.map(function(c) { return buildRecord(c, q, options) })
  var ordered

  if (!q) {
    var pinned = records.filter(function(r) { return pinOf(r) !== null })
    var rest = records.filter(function(r) { return pinOf(r) === null })
    ordered = stableSort(pinned, byPinThen(comparePlain)).concat(stableSort(rest, comparePlain))
  } else {
    var b1 = [], b2 = [], b3 = [], b4 = []
    for (var i = 0; i < records.length; i++) {
      var r = records[i]
      if (!r.isMatching) continue
      var isPinned = pinOf(r) !== null
      if (isPinned && r.textMatched) b1.push(r)
      else if (isPinned) b2.push(r)
      else if (r.textMatched) b3.push(r)
      else b4.push(r)
    }
    var c1 = bucketContext(b1), c3 = bucketContext(b3)
    ordered = stableSort(b1, byPinThen(function(a, b) { return compareMatched(a, b, c1) }))
      .concat(stableSort(b2, byPinThen(comparePlain)))
      .concat(stableSort(b3, function(a, b) { return compareMatched(a, b, c3) }))
      .concat(stableSort(b4, comparePlain))
  }

  return ordered.map(function(r) { return { candidate: r.candidate, record: r } })
}

if (typeof module !== "undefined") {
  module.exports = {
    SEPARATORS: SEPARATORS,
    TYPE_PRIORITY: TYPE_PRIORITY,
    normalize: normalize,
    transliterate: transliterate,
    fuzzyMatch: fuzzyMatch,
    matchScore: matchScore,
    passesThreshold: passesThreshold,
    aliasMatch: aliasMatch,
    searchTermMatch: searchTermMatch,
    wholeWordIn: wholeWordIn,
    buildRecord: buildRecord,
    comparePlain: comparePlain,
    compareMatched: compareMatched,
    rank: rank
  }
}
