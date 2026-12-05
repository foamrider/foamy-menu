//! `foamy-menu-search steam-games`: the built-in Steam Games scope's items.
//!
//! Prints every installed Steam game, one per line as
//! `name<TAB>appid<TAB><TAB>icon<TAB>cover` (the subtitle is left empty),
//! sorted case-insensitively by name. `icon` and `cover` are absolute paths
//! to artwork Steam keeps on disk, or empty. The launcher passes these paths
//! to `steam-art` for bounded thumbnails at display time. Prints nothing without Steam.
//!
//! Where it looks:
//!
//! - The Steam root: `$FOAMY_STEAM_ROOT` (for tests), else the first of
//!   `~/.steam/steam` (Steam's own link to its root), `~/.local/share/Steam`
//!   and the Flatpak's `~/.var/app/com.valvesoftware.Steam/.local/share/Steam`
//!   that has a `steamapps` folder.
//! - Libraries: the root and every `path` in
//!   `steamapps/libraryfolders.vdf` (text KeyValues; the pre-2021 form, where
//!   numbered keys hold the path, is read too). Each library's
//!   `steamapps/appmanifest_<appid>.acf` is one installed app: `AppState`
//!   gives `appid`, `name` and `StateFlags` (`0`/`1`, invalid or uninstalled,
//!   are skipped). An app listed in two libraries is shown once.
//! - What the app is: Steam's app info (binary KeyValues), in one of two
//!   places. Current clients write the folder `appcache/appinfo/` with the
//!   shards `appinfo_00.vdf` … `appinfo_ff.vdf` (magic `0x0756442A`: a
//!   44-byte header, an index of 80-byte entries with each app's id, offset
//!   and size, the shard's own string table, then the apps' data, each a
//!   SHA-1 and KeyValues keyed by that table). Older clients write the one
//!   file `appcache/appinfo.vdf` (versions 27–29; 29 keys entries by a
//!   string table). The shards are read first; the file is read only for
//!   installed apps no shard has. Only the installed apps' entries are
//!   parsed; the rest are skipped by their size. A shard is left out when
//!   it cannot be read or fails a check: another magic, lengths that do not
//!   add up to the file's, a string table that does not hold exactly the
//!   declared number of NUL-terminated strings. An entry is left out when it
//!   lies outside its shard's data or does not parse. The other shards and
//!   entries are still used. The helper has no channel for warnings, so this
//!   is silent: an app without an entry is treated as described below.
//!   `common/type` keeps games, applications, demos, betas and mods,
//!   dropping tools (Proton, the Steam Linux Runtime) and redistributables.
//!   An app without an entry is kept unless its name is one of those tools,
//!   and has no client icon. A manifest's exact `appid_<id>` placeholder
//!   takes its display title from `common/name`, then the manifest's
//!   `installdir` label, then the original placeholder.
//! - Art, under `appcache/librarycache/<appid>/` (files at the top or one
//!   level down, in content-hash folders), or the older flat
//!   `librarycache/<appid>_<name>`:
//!   - cover: the newest `library_600x900_2x.jpg`, `library_600x900.jpg`,
//!     `library_capsule_2x.jpg` or `library_capsule.jpg` (portrait capsules);
//!   - icon: the client icon `steam/games/<common/clienticon>.ico` (several
//!     sizes up to 256 px), else the small `<common/icon>.jpg`, else any
//!     content-hash `.jpg` at the top of the app's folder, else `<appid>_icon.jpg`.
//!
//!   Hashes are 40 hex digits before they become a file name, and a path
//!   with a control character is left out (it would break the line format).
//!
//! Bounds: [`MAX_VDF_BYTES`] per text file (read with
//! `foamy_helper::fs::read_file_limited`: no symlinks, FIFOs or devices),
//! [`MAX_MANIFEST_BYTES`] read from app manifests in all (the bytes read
//! from one over its limit included; reaching it fails the listing: exit 1
//! with the reason on stderr and nothing printed, as the list would miss
//! the games after it),
//! [`MAX_LIBRARIES`] libraries, [`MAX_DIR_ENTRIES`] directory entries per
//! folder, [`MAX_GAMES`] apps, [`MAX_APPINFO_ENTRY`] bytes per appinfo entry,
//! [`MAX_STRING_TABLE`] bytes and [`MAX_STRINGS`] strings in its string table,
//! and nesting [`MAX_DEPTH`] in either KeyValues form.
//!
//! App info shards: the folder is opened once and must itself not be a
//! symlink (a symlink earlier in the path, such as a linked `appcache`, is
//! followed, as for the other Steam files). Only the [`MAX_SHARDS`] names
//! `appinfo_00.vdf` … `appinfo_ff.vdf` are opened, relative to that
//! descriptor and not through a symlink (regular files only), so a folder
//! swapped during the scan is not followed. Of each shard only what is
//! needed is read, by position: the header, the index, and, when the index
//! names an installed app that is still missing, the string table and that
//! app's entry. A shard whose header gives more than [`MAX_SHARD_BYTES`], or
//! not the file's length, is left out. At most [`MAX_SHARDS_BYTES`] are
//! read from all shards: every byte a read delivers counts, also from a
//! shard that then fails, and a read that would pass the total is not made
//! (the apps it would have given have no entry). Parsing is bounded by what
//! was read: an index entry counts when it lies inside the data region, is
//! longer than its SHA-1 and within [`MAX_APPINFO_ENTRY`]; an entry whose
//! `appinfo/appid` names another app than its index entry is refused, and a
//! later entry for the app is then tried; an app whose entry does not parse
//! is not tried again in that shard; and the entries read may together be
//! no longer than the data region (entries that overlap or repeat end the
//! shard there). A shard's
//! KeyValues are walked in place and its string table becomes one byte per
//! string. Of an entry only `common/name`, `type`, `clienticon` and `icon` are kept,
//! as UTF-8 or UTF-16 text, and each is checked where it lies before it is
//! copied: a title only up to [`MAX_NAME_CHARS`], an icon only when it is a hash (40 hexadecimal characters), a
//! type only up to [`MAX_TYPE_CHARS`] (a longer one is a type that is not
//! kept). The older appinfo.vdf is still parsed into a tree with a copy of
//! every key and value, within [`MAX_APPINFO_ENTRY`] per entry.

use foamy_helper::fs::read_file_limited;
use rustix::fs::{self as rfs, FileType, Mode, OFlags};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::SystemTime;

#[cfg(test)]
thread_local! {
    static READS: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The size of each shard entry whose KeyValues were walked.
    static WALKED: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn read_limited(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    #[cfg(test)]
    READS.with(|reads| reads.borrow_mut().push(path.to_path_buf()));
    read_file_limited(path, limit)
}

/// Bytes per text KeyValues file (libraryfolders.vdf, app manifests).
pub(crate) const MAX_VDF_BYTES: u64 = 1024 * 1024;
/// Bytes read from app manifests across all libraries. Manifests that give
/// no installed app do not count toward [`MAX_GAMES`], so this bounds the
/// reads of a folder full of them; a real manifest is a few KiB. A listing
/// that reaches it is an error, not a shorter list.
pub(crate) const MAX_MANIFEST_BYTES: u64 = 64 * 1024 * 1024;
/// Library folders read, the root included.
pub(crate) const MAX_LIBRARIES: usize = 64;
/// Directory entries examined in one folder (steamapps, an art folder).
pub(crate) const MAX_DIR_ENTRIES: usize = 65_536;
/// Installed apps, tools among them (left out only after the cut): no
/// manifest is read after this many. The scope keeps at most this many items.
pub(crate) const MAX_GAMES: usize = 5_000;
/// Bytes of one appinfo.vdf entry; a larger size ends the scan.
pub(crate) const MAX_APPINFO_ENTRY: u32 = 16 * 1024 * 1024;
/// Bytes of the appinfo.vdf v29 string table.
pub(crate) const MAX_STRING_TABLE: u64 = 64 * 1024 * 1024;
/// Strings in a string table (appinfo.vdf v29, or one shard's).
pub(crate) const MAX_STRINGS: u32 = 4_000_000;
/// App info shards read: `appinfo_00.vdf` … `appinfo_ff.vdf`.
pub(crate) const MAX_SHARDS: usize = 256;
/// Bytes of one app info shard, by its header; a larger one is left out.
/// Steam's are a few KiB to a few hundred KiB.
pub(crate) const MAX_SHARD_BYTES: u64 = 32 * 1024 * 1024;
/// Bytes read from app info shards in all (about 3 MiB in a real folder);
/// no shard is read after them.
pub(crate) const MAX_SHARDS_BYTES: u64 = 64 * 1024 * 1024;
/// Characters (bytes, or UTF-16 units) of a `common/type` copied from a
/// shard. The kept types have at most 11.
pub(crate) const MAX_TYPE_CHARS: usize = 32;
/// Nesting of KeyValues objects.
pub(crate) const MAX_DEPTH: usize = 32;
/// Characters of a game name (the scope's limit for a title).
const MAX_NAME_CHARS: usize = 512;

/// `common/type` values listed; anything else (tool, config, dlc, …) is not.
const KEPT_TYPES: [&str; 5] = ["game", "application", "demo", "beta", "mod"];
/// Names of tools that are installed like games, for apps appinfo.vdf lacks.
const TOOL_PREFIXES: [&str; 4] = [
    "Proton ",
    "Steam Linux Runtime",
    "Steamworks Common Redistributables",
    "Steamworks Shared",
];
const COVER_NAMES: [&str; 4] = [
    "library_600x900_2x.jpg",
    "library_600x900.jpg",
    "library_capsule_2x.jpg",
    "library_capsule.jpg",
];

/// A KeyValues node, text or binary. Numbers in binary KeyValues are kept as
/// their decimal text, distinguished from strings; keys keep their case and are matched without it.
#[derive(Debug, PartialEq)]
pub(crate) enum Kv {
    Str(String),
    Number(String),
    Obj(Vec<(String, Kv)>),
}

impl Kv {
    fn get(&self, key: &str) -> Option<&Kv> {
        match self {
            Kv::Obj(children) => children
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v),
            Kv::Str(_) | Kv::Number(_) => None,
        }
    }

    fn str(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Kv::Str(s) | Kv::Number(s) => Some(s),
            Kv::Obj(_) => None,
        }
    }

    fn children(&self) -> &[(String, Kv)] {
        match self {
            Kv::Obj(children) => children,
            Kv::Str(_) | Kv::Number(_) => &[],
        }
    }
}

/// What appinfo.vdf says about one app (its `common` section).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct AppInfo {
    name: Option<String>,
    pub(crate) kind: Option<String>,
    pub(crate) clienticon: Option<String>,
    pub(crate) icon: Option<String>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Game {
    pub(crate) appid: u32,
    pub(crate) name: String,
    pub(crate) icon: Option<PathBuf>,
    pub(crate) cover: Option<PathBuf>,
}

pub(crate) fn main() -> ExitCode {
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from);
    let root = match std::env::var_os("FOAMY_STEAM_ROOT").filter(|r| !r.is_empty()) {
        Some(root) => Some(PathBuf::from(root)),
        None => home.as_deref().and_then(find_root),
    };
    let output = match root.map(|root| list(&root)).transpose() {
        Ok(games) => games.map(|games| format(&games)).unwrap_or_default(),
        Err(error) => {
            eprintln!("foamy-menu-search: steam-games: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut stdout = io::stdout().lock();
    match stdout.write_all(&output).and_then(|()| stdout.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("foamy-menu-search: steam-games: {error}");
            ExitCode::FAILURE
        }
    }
}

/// The Steam root under a home folder: the first candidate with `steamapps`.
pub(crate) fn find_root(home: &Path) -> Option<PathBuf> {
    [
        ".steam/steam",
        ".local/share/Steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
    ]
    .iter()
    .map(|rel| home.join(rel))
    .find(|root| root.join("steamapps").is_dir())
    .map(|root| fs::canonicalize(&root).unwrap_or(root))
}

/// Every installed game under a Steam root, sorted by name; an error once
/// [`MAX_MANIFEST_BYTES`] are read, since manifests after it are not read.
pub(crate) fn list(root: &Path) -> io::Result<Vec<Game>> {
    let mut seen = HashSet::new();
    let mut installed = Vec::new();
    let mut budget = MAX_MANIFEST_BYTES;
    // Manifests are read one at a time, so none is read past either limit.
    'libraries: for library in libraries(root) {
        for (appid, name) in manifests(&library, &mut budget) {
            if seen.insert(appid) {
                installed.push((appid, name));
                if installed.len() >= MAX_GAMES {
                    break 'libraries;
                }
            }
        }
        if budget == 0 {
            return Err(io::Error::other(format!(
                "app manifests hold more than {} MiB; not listing part of the games",
                MAX_MANIFEST_BYTES / (1024 * 1024)
            )));
        }
    }
    let wanted: HashSet<u32> = installed.iter().map(|(appid, _)| *appid).collect();
    let infos = app_infos(root, &wanted);
    let cache = root.join("appcache/librarycache");
    let mut games: Vec<Game> = installed
        .into_iter()
        .filter_map(|(appid, title)| {
            let info = infos.get(&appid);
            let name = match title {
                ManifestTitle::Name(name) => name,
                ManifestTitle::Placeholder(fallback) => {
                    info.and_then(|i| i.name.clone()).unwrap_or(fallback)
                }
            };
            is_game(info, &name).then(|| Game {
                appid,
                icon: find_icon(root, &cache, appid, info),
                cover: find_cover(&cache, appid),
                name,
            })
        })
        .collect();
    games.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.appid.cmp(&b.appid))
    });
    Ok(games)
}

pub(crate) fn format(games: &[Game]) -> Vec<u8> {
    let mut out = Vec::new();
    let path = |p: &Option<PathBuf>| p.as_deref().and_then(Path::to_str).unwrap_or("").to_owned();
    for game in games {
        out.extend_from_slice(
            format!(
                "{}\t{}\t\t{}\t{}\n",
                game.name,
                game.appid,
                path(&game.icon),
                path(&game.cover)
            )
            .as_bytes(),
        );
    }
    out
}

fn is_game(info: Option<&AppInfo>, name: &str) -> bool {
    match info.and_then(|i| i.kind.as_deref()) {
        Some(kind) => KEPT_TYPES.iter().any(|k| kind.eq_ignore_ascii_case(k)),
        None => !TOOL_PREFIXES.iter().any(|p| name.starts_with(p)) && name != "Proton",
    }
}

// ------------------------------------------------------------ libraries

/// The root, then each library in libraryfolders.vdf, each folder once.
pub(crate) fn libraries(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![root.to_path_buf()];
    let mut seen: HashSet<PathBuf> = HashSet::new();
    seen.insert(fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf()));
    let Ok(data) = read_limited(&root.join("steamapps/libraryfolders.vdf"), MAX_VDF_BYTES) else {
        return out;
    };
    let Some(top) = parse_text(&data) else {
        return out;
    };
    let Some(folders) = top.get("libraryfolders") else {
        return out;
    };
    for (key, value) in folders.children() {
        let path = match value {
            Kv::Obj(_) => value.str("path"),
            // Before 2021: "1" "/mnt/games/SteamLibrary".
            Kv::Str(path) if key.bytes().all(|b| b.is_ascii_digit()) => Some(path.as_str()),
            Kv::Str(_) | Kv::Number(_) => None,
        };
        let Some(path) = path.filter(|p| p.starts_with('/')) else {
            continue;
        };
        if out.len() >= MAX_LIBRARIES {
            break;
        }
        let path = PathBuf::from(path);
        if seen.insert(fs::canonicalize(&path).unwrap_or_else(|_| path.clone())) {
            out.push(path);
        }
    }
    out
}

enum ManifestTitle {
    Name(String),
    /// The best local label if app info lacks a usable title.
    Placeholder(String),
}

/// `(appid, title)` of each app manifest in a library, by file name; each
/// manifest is read when the iterator reaches it, and none once `budget`
/// (bytes, charged for every read) is used up.
fn manifests(library: &Path, budget: &mut u64) -> impl Iterator<Item = (u32, ManifestTitle)> {
    let mut files: Vec<(u32, PathBuf)> = fs::read_dir(library.join("steamapps"))
        .into_iter()
        .flatten()
        .take(MAX_DIR_ENTRIES)
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            let appid = name.strip_prefix("appmanifest_")?.strip_suffix(".acf")?;
            Some((parse_appid(appid)?, entry.path()))
        })
        .collect();
    files.sort();
    files
        .into_iter()
        .map_while(move |(appid, path)| (*budget > 0).then(|| manifest(appid, &path, budget)))
        .flatten()
}

/// `(appid, name)` of one app manifest when it gives an installed app.
fn manifest(appid: u32, path: &Path, budget: &mut u64) -> Option<(u32, ManifestTitle)> {
    let limit = MAX_VDF_BYTES.min(*budget);
    let data = match read_limited(path, limit) {
        Ok(data) => data,
        Err(error) => {
            // InvalidData is the over-limit refusal, after limit + 1 bytes
            // were read: they count toward the budget too.
            if error.kind() == io::ErrorKind::InvalidData {
                *budget = budget.saturating_sub(limit + 1);
            }
            return None;
        }
    };
    *budget -= data.len() as u64;
    let state = parse_text(&data)?;
    let state = state.get("AppState")?;
    if state.str("appid").and_then(parse_appid) != Some(appid) {
        return None;
    }
    if matches!(state.str("StateFlags"), Some("0" | "1")) {
        return None;
    }
    let name = clean_name(state.str("name")?)?;
    let title = if name
        .strip_prefix("appid_")
        .is_some_and(|id| id == appid.to_string())
    {
        // Steam sometimes substitutes the app ID for the manifest title.
        // The install directory is only a label and is never opened here.
        let fallback = state
            .str("installdir")
            .filter(|dir| !dir.contains(['/', '\\']))
            .and_then(checked_title)
            .filter(|dir| dir != "." && dir != "..")
            .unwrap_or(name);
        ManifestTitle::Placeholder(fallback)
    } else {
        ManifestTitle::Name(name)
    };
    Some((appid, title))
}

fn parse_appid(text: &str) -> Option<u32> {
    if text.is_empty() || text.len() > 10 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|&id| id != 0)
}

/// A name as one field: control characters become spaces, trimmed, capped.
fn clean_name(name: &str) -> Option<String> {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let cleaned: String = cleaned.trim().chars().take(MAX_NAME_CHARS).collect();
    let cleaned = cleaned.trim_end().to_owned();
    (!cleaned.is_empty()).then_some(cleaned)
}

/// Only a bounded, non-placeholder label may replace a manifest title.
fn checked_title(text: &str) -> Option<String> {
    // The launcher measures titles in JavaScript UTF-16 code units.
    if text.encode_utf16().take(MAX_NAME_CHARS + 1).count() > MAX_NAME_CHARS {
        return None;
    }
    clean_name(text).filter(|s| s.strip_prefix("appid_").and_then(parse_appid).is_none())
}

// ------------------------------------------------------------------ art

fn is_hash(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A path the line format can carry, to a regular file.
fn usable(path: PathBuf) -> Option<PathBuf> {
    let text = path.to_str()?;
    if text.chars().any(char::is_control) {
        return None;
    }
    fs::symlink_metadata(&path).ok()?.is_file().then_some(path)
}

fn modified(path: &Path) -> SystemTime {
    fs::symlink_metadata(path)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

fn find_icon(root: &Path, cache: &Path, appid: u32, info: Option<&AppInfo>) -> Option<PathBuf> {
    let dir = cache.join(appid.to_string());
    let hash = |field: fn(&AppInfo) -> Option<&str>| info.and_then(field).filter(|h| is_hash(h));
    let client = hash(|i| i.clienticon.as_deref())
        .and_then(|h| usable(root.join("steam/games").join(format!("{h}.ico"))));
    let small = || hash(|i| i.icon.as_deref()).and_then(|h| usable(dir.join(format!("{h}.jpg"))));
    if let Some(path) = client.or_else(small) {
        return Some(path);
    }
    let mut hashed: Vec<PathBuf> = fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .take(MAX_DIR_ENTRIES)
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            name.to_str()
                .and_then(|n| n.strip_suffix(".jpg"))
                .is_some_and(is_hash)
        })
        .map(|entry| entry.path())
        .collect();
    hashed.sort();
    hashed
        .into_iter()
        .find_map(usable)
        .or_else(|| usable(cache.join(format!("{appid}_icon.jpg"))))
}

/// The newest portrait capsule; among equally new ones, the sharper name.
fn find_cover(cache: &Path, appid: u32) -> Option<PathBuf> {
    let dir = cache.join(appid.to_string());
    let mut folders = vec![dir.clone()];
    folders.extend(
        fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .take(MAX_DIR_ENTRIES)
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_str().is_some_and(is_hash))
            .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
            .map(|entry| entry.path()),
    );
    let mut candidates: Vec<(PathBuf, usize)> = Vec::new();
    for folder in &folders {
        for (rank, name) in COVER_NAMES.iter().enumerate() {
            if let Some(path) = usable(folder.join(name)) {
                candidates.push((path, rank));
            }
        }
    }
    if candidates.is_empty() {
        for (rank, name) in COVER_NAMES.iter().take(2).enumerate() {
            if let Some(path) = usable(cache.join(format!("{appid}_{name}"))) {
                candidates.push((path, rank));
            }
        }
    }
    candidates
        .into_iter()
        .max_by(|(a, rank_a), (b, rank_b)| {
            modified(a)
                .cmp(&modified(b))
                .then(rank_b.cmp(rank_a))
                .then(b.cmp(a))
        })
        .map(|(path, _)| path)
}

// ---------------------------------------------------- text KeyValues

#[derive(Debug, PartialEq)]
enum Token {
    Open,
    Close,
    Text(String),
}

fn tokenize(data: &[u8]) -> Vec<Token> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let b = data[i];
        if b.is_ascii_whitespace() {
            i += 1;
        } else if data[i..].starts_with(b"//") {
            while i < data.len() && data[i] != b'\n' {
                i += 1;
            }
        } else if b == b'{' {
            out.push(Token::Open);
            i += 1;
        } else if b == b'}' {
            out.push(Token::Close);
            i += 1;
        } else if b == b'"' {
            let mut text = Vec::new();
            i += 1;
            while i < data.len() && data[i] != b'"' {
                if data[i] == b'\\' && i + 1 < data.len() {
                    i += 1;
                    text.push(match data[i] {
                        b'n' => b'\n',
                        b't' => b'\t',
                        other => other,
                    });
                } else {
                    text.push(data[i]);
                }
                i += 1;
            }
            i += 1;
            out.push(Token::Text(String::from_utf8_lossy(&text).into_owned()));
        } else {
            let start = i;
            while i < data.len()
                && !data[i].is_ascii_whitespace()
                && !matches!(data[i], b'{' | b'}' | b'"')
            {
                i += 1;
            }
            let text = String::from_utf8_lossy(&data[start..i]).into_owned();
            // A platform conditional after a value: [$WIN32], [!$X360].
            if !(text.starts_with('[') && text.ends_with(']')) {
                out.push(Token::Text(text));
            }
        }
    }
    out
}

/// Text KeyValues as one object of its top-level keys.
pub(crate) fn parse_text(data: &[u8]) -> Option<Kv> {
    let tokens = tokenize(data);
    let mut pos = 0;
    let children = parse_tokens(&tokens, &mut pos, 0)?;
    Some(Kv::Obj(children))
}

fn parse_tokens(tokens: &[Token], pos: &mut usize, depth: usize) -> Option<Vec<(String, Kv)>> {
    if depth > MAX_DEPTH {
        return None;
    }
    let mut out = Vec::new();
    loop {
        match tokens.get(*pos) {
            None => return (depth == 0).then_some(out),
            Some(Token::Close) => {
                *pos += 1;
                return (depth > 0).then_some(out);
            }
            Some(Token::Open) => return None,
            Some(Token::Text(key)) => {
                *pos += 1;
                match tokens.get(*pos)? {
                    Token::Open => {
                        *pos += 1;
                        out.push((key.clone(), Kv::Obj(parse_tokens(tokens, pos, depth + 1)?)));
                    }
                    Token::Text(value) => {
                        *pos += 1;
                        out.push((key.clone(), Kv::Str(value.clone())));
                    }
                    Token::Close => return None,
                }
            }
        }
    }
}

// ------------------------------------------------------------ app info

/// The `common` section of each wanted app: from the shards of current
/// clients, then, for apps no shard has, from the older appinfo.vdf.
pub(crate) fn app_infos(root: &Path, wanted: &HashSet<u32>) -> HashMap<u32, AppInfo> {
    let mut infos = read_appinfo_shards(&root.join("appcache/appinfo"), wanted);
    let missing: HashSet<u32> = wanted
        .iter()
        .copied()
        .filter(|appid| !infos.contains_key(appid))
        .collect();
    if !missing.is_empty() {
        // An unreadable file gives nothing: games are then told from tools
        // by name and show the icon from the art cache.
        infos
            .extend(read_appinfo(&root.join("appcache/appinfo.vdf"), &missing).unwrap_or_default());
    }
    infos
}

const APPINFO_SHARD: u32 = 0x0756_442a;
/// Bytes of a shard's header, of one index entry, and of the SHA-1 before
/// an app's KeyValues.
const SHARD_HEADER: usize = 44;
const SHARD_INDEX_ENTRY: usize = 80;
const SHARD_ENTRY_HEADER: usize = 20;

/// The wanted apps in the shards of `appcache/appinfo/`. A shard that is
/// missing, a symlink, over a limit or malformed gives nothing; the others
/// are still read.
pub(crate) fn read_appinfo_shards(dir: &Path, wanted: &HashSet<u32>) -> HashMap<u32, AppInfo> {
    let mut out = HashMap::new();
    // Opened once, and not when the folder itself is a symlink; the shards
    // are then opened relative to this descriptor, whatever the path names
    // later.
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let Ok(dir) = rfs::open(dir, flags, Mode::empty()) else {
        return out;
    };
    let mut budget = MAX_SHARDS_BYTES;
    // Which shard holds an app is Steam's to decide, so each is looked at,
    // by its fixed name: no other file in the folder is opened.
    for shard in 0..MAX_SHARDS {
        if out.len() >= wanted.len() || budget == 0 {
            break;
        }
        if let Ok(file) = open_shard(&dir, &format!("appinfo_{shard:02x}.vdf")) {
            read_shard(&file, wanted, &mut out, &mut budget);
        }
    }
    out
}

/// One shard: a regular file in `dir`, not a symlink, opened without
/// blocking on a FIFO or device.
fn open_shard(dir: &OwnedFd, name: &str) -> io::Result<File> {
    #[cfg(test)]
    READS.with(|reads| reads.borrow_mut().push(PathBuf::from(name)));
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOCTTY;
    let file = rfs::openat(dir, name, flags, Mode::empty())?;
    if FileType::from_raw_mode(rfs::fstat(&file)?.st_mode) != FileType::RegularFile {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok(File::from(file))
}

/// A shard as the reader uses it: its length, and reads at a position.
trait ShardFile {
    fn len(&self) -> io::Result<u64>;
    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<usize>;
}

impl ShardFile for File {
    fn len(&self) -> io::Result<u64> {
        Ok(self.metadata()?.len())
    }

    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<usize> {
        FileExt::read_at(self, buf, offset)
    }
}

/// The `len` bytes at `offset`; `None` when the file ends or fails before
/// them. Every byte delivered is taken from `budget`, also when the read
/// then fails, and a read longer than what `budget` has left is not made.
fn read_exact_at<F: ShardFile>(
    file: &F,
    offset: u64,
    len: usize,
    budget: &mut u64,
) -> Option<Vec<u8>> {
    if len as u64 > *budget {
        return None;
    }
    let mut part = vec![0; len];
    let mut filled = 0;
    while filled < len {
        let read = match file.read_at(&mut part[filled..], offset + filled as u64) {
            Ok(0) => return None,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        };
        *budget -= read as u64;
        filled += read;
    }
    Some(part)
}

/// The lengths in a shard's header.
struct ShardHeader {
    index_bytes: usize,
    string_count: usize,
    string_bytes: usize,
    data_bytes: usize,
}

impl ShardHeader {
    /// The whole shard's length.
    fn total(&self) -> u64 {
        (SHARD_HEADER + self.index_bytes + self.string_bytes + self.data_bytes) as u64
    }
}

/// A shard's header; `None` for another magic, an index that is not whole
/// entries, more than [`MAX_STRINGS`] strings or more than
/// [`MAX_SHARD_BYTES`] in all.
fn shard_header(data: &[u8]) -> Option<ShardHeader> {
    if u32_at(data, 0)? != APPINFO_SHARD {
        return None;
    }
    // universe at 4, shard index at 8, shard count at 12; a checksum at 36.
    let entries = u32_at(data, 16)?;
    let index_bytes = u32_at(data, 20)?;
    let string_count = u32_at(data, 24)?;
    let string_bytes = u32_at(data, 28)?;
    let data_bytes = u32_at(data, 32)?;
    let total = SHARD_HEADER as u64
        + u64::from(index_bytes)
        + u64::from(string_bytes)
        + u64::from(data_bytes);
    if u64::from(entries) * SHARD_INDEX_ENTRY as u64 != u64::from(index_bytes)
        || string_count > MAX_STRINGS
        || total > MAX_SHARD_BYTES
    {
        return None;
    }
    Some(ShardHeader {
        index_bytes: index_bytes as usize,
        string_count: string_count as usize,
        string_bytes: string_bytes as usize,
        data_bytes: data_bytes as usize,
    })
}

/// Adds the wanted apps of one shard to `out`, reading only what they
/// need: the header and the index, then, when the index names a wanted app
/// that `out` lacks, the string table and that app's entry. Nothing is
/// added when the header is refused, the file is not exactly as long as its
/// header says, or the string table is not exactly the strings it
/// declares. An entry that cannot be read in full (the file changed) or
/// whose KeyValues do not parse is skipped. The entries parsed are together
/// no longer than the data region: a real shard's entries do not overlap,
/// so one that goes past that ends the shard.
fn read_shard<F: ShardFile>(
    file: &F,
    wanted: &HashSet<u32>,
    out: &mut HashMap<u32, AppInfo>,
    budget: &mut u64,
) -> Option<()> {
    let header = shard_header(&read_exact_at(file, 0, SHARD_HEADER, budget)?)?;
    // Before a length from the header is used to read: it is the file's.
    if file.len().ok()? != header.total() {
        return None;
    }
    let index = read_exact_at(file, SHARD_HEADER as u64, header.index_bytes, budget)?;
    let entries = wanted_entries(&index, header.data_bytes, wanted, out);
    if entries.is_empty() {
        return Some(());
    }
    let strings_at = (SHARD_HEADER + header.index_bytes) as u64;
    let table = read_exact_at(file, strings_at, header.string_bytes, budget)?;
    let keys = shard_keys(&table, header.string_count)?;
    let data_at = strings_at + header.string_bytes as u64;
    let mut work = header.data_bytes;
    let mut tried = HashSet::new();
    for (appid, offset, size) in entries {
        if out.contains_key(&appid) || tried.contains(&appid) {
            continue;
        }
        work = work.checked_sub(size)?;
        let Some(blob) = read_exact_at(file, data_at + offset as u64, size, budget) else {
            continue;
        };
        #[cfg(test)]
        WALKED.with(|walked| walked.borrow_mut().push(blob.len()));
        match shard_app_info(&blob, &keys, appid) {
            // Not this app's entry: a later one for the app may be.
            Entry::OtherApp => {}
            Entry::Unparsed => {
                tried.insert(appid);
            }
            Entry::Info(info) => {
                out.insert(appid, info);
            }
        }
    }
    Some(())
}

/// `(appid, offset, size)` of the index entries of the wanted apps that
/// `out` lacks, those that lie inside the data region, are longer than
/// their SHA-1 and within [`MAX_APPINFO_ENTRY`].
fn wanted_entries(
    index: &[u8],
    data_bytes: usize,
    wanted: &HashSet<u32>,
    out: &HashMap<u32, AppInfo>,
) -> Vec<(u32, usize, usize)> {
    let (index, _) = index.as_chunks::<SHARD_INDEX_ENTRY>();
    index
        .iter()
        .filter_map(|entry| {
            let appid = u32_at(entry, 0)?;
            let offset = u32_at(entry, 4)? as usize;
            let size = u32_at(entry, 8)?;
            // At least the SHA-1 and an end marker.
            let inside = size as usize > SHARD_ENTRY_HEADER
                && size <= MAX_APPINFO_ENTRY
                && offset
                    .checked_add(size as usize)
                    .is_some_and(|end| end <= data_bytes);
            (wanted.contains(&appid) && !out.contains_key(&appid) && inside).then_some((
                appid,
                offset,
                size as usize,
            ))
        })
        .collect()
}

/// What a string of a shard's string table is, as a key.
#[derive(Clone, Copy, PartialEq)]
enum ShardKey {
    Other,
    AppInfo,
    AppId,
    Common,
    Type,
    Name,
    ClientIcon,
    Icon,
}

/// A shard's string table as one [`ShardKey`] per string; `None` unless it
/// is exactly `count` NUL-terminated strings.
fn shard_keys(table: &[u8], count: usize) -> Option<Vec<ShardKey>> {
    let strings = match table.split_last() {
        None => return (count == 0).then(Vec::new),
        Some((0, strings)) => strings,
        Some(_) => return None,
    };
    let mut keys = Vec::new();
    for name in strings.split(|&b| b == 0) {
        // Only saves memory: the count check at the end gives the same.
        if keys.len() == count {
            return None;
        }
        let is = |key: &str| name.eq_ignore_ascii_case(key.as_bytes());
        keys.push(if is("appinfo") {
            ShardKey::AppInfo
        } else if is("appid") {
            ShardKey::AppId
        } else if is("common") {
            ShardKey::Common
        } else if is("name") {
            ShardKey::Name
        } else if is("type") {
            ShardKey::Type
        } else if is("clienticon") {
            ShardKey::ClientIcon
        } else if is("icon") {
            ShardKey::Icon
        } else {
            ShardKey::Other
        });
    }
    (keys.len() == count).then_some(keys)
}

/// Where a walk of a shard entry's KeyValues is.
#[derive(Clone, Copy, PartialEq)]
enum Level {
    Top,
    AppInfo,
    Common,
    Other,
}

/// The `appinfo/common` fields met in a walk. As a lookup in a parsed tree
/// would, only the first `appinfo`, its first `common` and the first of each
/// field count: the outer `Some` says the field was met, the inner one that
/// it was text that is kept.
#[derive(Default)]
struct Common {
    appinfo: bool,
    common: bool,
    /// The first `appinfo/appid`, when it is a 32-bit integer.
    appid: Option<Option<u32>>,
    name: Option<Option<String>>,
    kind: Option<Option<String>>,
    clienticon: Option<Option<String>>,
    icon: Option<Option<String>>,
}

/// A text value where it lies in a shard entry: UTF-8 bytes, or UTF-16
/// units (little-endian), both without their final 0.
#[derive(Clone, Copy)]
enum Text<'a> {
    Utf8(&'a [u8]),
    Wide(&'a [u8]),
}

/// Check the encoded length before allocating for a UTF-16 title.
fn title_text(text: Text) -> Option<String> {
    match text {
        Text::Utf8(bytes) if bytes.len() <= MAX_NAME_CHARS * 4 => {
            checked_title(std::str::from_utf8(bytes).ok()?)
        }
        Text::Wide(bytes) if bytes.len() <= MAX_NAME_CHARS * 4 => {
            let units = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&unit| u16::from_le_bytes(unit));
            let title = char::decode_utf16(units)
                .collect::<Result<String, _>>()
                .ok()?;
            checked_title(&title)
        }
        _ => None,
    }
}

/// An icon's file name, when the text is a hash (40 hexadecimal
/// characters): checked where it lies, so nothing else is copied.
fn hash_text(text: Text) -> Option<String> {
    let hash: Vec<u8> = match text {
        Text::Utf8(bytes) if bytes.len() == 40 && bytes.iter().all(u8::is_ascii_hexdigit) => {
            bytes.to_vec()
        }
        Text::Wide(units) => {
            let (units, _) = units.as_chunks::<2>();
            let hex = |unit: &[u8; 2]| unit[1] == 0 && unit[0].is_ascii_hexdigit();
            if units.len() != 40 || !units.iter().all(hex) {
                return None;
            }
            units.iter().map(|unit| unit[0]).collect()
        }
        Text::Utf8(_) => return None,
    };
    String::from_utf8(hash).ok()
}

/// A `common/type`: its text up to [`MAX_TYPE_CHARS`]; a longer one is no
/// kept type, and is the empty text.
fn type_text(text: Text) -> String {
    match text {
        Text::Utf8(bytes) if bytes.len() <= MAX_TYPE_CHARS => {
            String::from_utf8_lossy(bytes).into_owned()
        }
        Text::Wide(units) if units.len() <= 2 * MAX_TYPE_CHARS => {
            let units: Vec<u16> = units
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&unit| u16::from_le_bytes(unit))
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => String::new(),
    }
}

/// What a shard entry is for the app its index entry names.
enum Entry {
    Info(AppInfo),
    /// Its `appinfo/appid` names another app: the index pointed at an
    /// entry that is not this app's.
    OtherApp,
    Unparsed,
}

/// Reads a shard entry (a SHA-1, then KeyValues) as the app `appid`. An
/// entry without `appinfo/appid` is taken as the index names it.
fn shard_app_info(blob: &[u8], keys: &[ShardKey], appid: u32) -> Entry {
    let mut found = Common::default();
    let mut pos = SHARD_ENTRY_HEADER;
    if walk_shard_object(blob, &mut pos, keys, Level::Top, 0, &mut found).is_none() {
        return Entry::Unparsed;
    }
    if found.appid.is_some_and(|inside| inside != Some(appid)) {
        return Entry::OtherApp;
    }
    Entry::Info(AppInfo {
        name: found.name.flatten(),
        kind: found.kind.flatten(),
        clienticon: found.clienticon.flatten(),
        icon: found.icon.flatten(),
    })
}

/// Walks binary KeyValues keyed by a shard's string table up to the end of
/// the current object (0x08), keeping only the `common` fields in `found`:
/// no other key or value is copied.
fn walk_shard_object(
    data: &[u8],
    pos: &mut usize,
    keys: &[ShardKey],
    level: Level,
    depth: usize,
    found: &mut Common,
) -> Option<()> {
    if depth > MAX_DEPTH {
        return None;
    }
    loop {
        let kind = *data.get(*pos)?;
        *pos += 1;
        if kind == 0x08 || kind == 0x0b {
            return Some(());
        }
        let key = *keys.get(u32_at(data, *pos)? as usize)?;
        *pos += 4;
        // The section this key opens, when it is the first of its name.
        let section = match (level, key) {
            (Level::Top, ShardKey::AppInfo) if !std::mem::replace(&mut found.appinfo, true) => {
                Level::AppInfo
            }
            (Level::AppInfo, ShardKey::Common) if !std::mem::replace(&mut found.common, true) => {
                Level::Common
            }
            _ => Level::Other,
        };
        let mut text = None;
        let mut integer = None;
        match kind {
            0x00 => walk_shard_object(data, pos, keys, section, depth + 1, found)?,
            0x01 => {
                let len = data.get(*pos..)?.iter().position(|&b| b == 0)?;
                text = Some(Text::Utf8(&data[*pos..*pos + len]));
                *pos += len + 1;
            }
            0x02 | 0x03 | 0x04 | 0x06 => {
                let value = u32_at(data, *pos)?;
                *pos += 4;
                if kind == 0x02 {
                    integer = Some(value);
                }
            }
            0x07 | 0x0a => {
                data.get(*pos..*pos + 8)?;
                *pos += 8;
            }
            0x05 => {
                // UTF-16 text up to a 0 unit.
                let start = *pos;
                while data.get(*pos..*pos + 2)? != [0, 0] {
                    *pos += 2;
                }
                text = Some(Text::Wide(&data[start..*pos]));
                *pos += 2;
            }
            _ => return None,
        }
        if level == Level::AppInfo && key == ShardKey::AppId && found.appid.is_none() {
            found.appid = Some(integer);
        }
        if level != Level::Common {
            continue;
        }
        // The first field of a name counts; one that is not text is absent.
        match key {
            ShardKey::Name if found.name.is_none() => found.name = Some(text.and_then(title_text)),
            ShardKey::Type if found.kind.is_none() => found.kind = Some(text.map(type_text)),
            ShardKey::ClientIcon if found.clienticon.is_none() => {
                found.clienticon = Some(text.and_then(hash_text));
            }
            ShardKey::Icon if found.icon.is_none() => found.icon = Some(text.and_then(hash_text)),
            _ => {}
        }
    }
}

// --------------------------------------------------------- appinfo.vdf

const APPINFO_V27: u32 = 0x0756_4427;
const APPINFO_V28: u32 = 0x0756_4428;
const APPINFO_V29: u32 = 0x0756_4429;

fn u32_at(data: &[u8], pos: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(pos..pos + 4)?.try_into().ok()?))
}

fn read_u32<R: Read>(reader: &mut R) -> io::Result<u32> {
    let mut buf = [0; 4];
    reader.read_exact(&mut buf)?;
    Ok(u32::from_le_bytes(buf))
}

/// Opens a regular file without blocking on a FIFO or device.
fn open_regular(path: &Path) -> io::Result<File> {
    const O_NONBLOCK: i32 = 0o4000; // the same on x86-64 and AArch64
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok(file)
}

/// The `common` section of each wanted app in appinfo.vdf.
pub(crate) fn read_appinfo(
    path: &Path,
    wanted: &HashSet<u32>,
) -> io::Result<HashMap<u32, AppInfo>> {
    let mut reader = BufReader::new(open_regular(path)?);
    let magic = read_u32(&mut reader)?;
    let _universe = read_u32(&mut reader)?;
    let strings = match magic {
        APPINFO_V27 | APPINFO_V28 => None,
        APPINFO_V29 => {
            let mut offset = [0; 8];
            reader.read_exact(&mut offset)?;
            let offset = u64::from_le_bytes(offset);
            let start = reader.stream_position()?;
            reader.seek(SeekFrom::Start(offset))?;
            let strings = read_string_table(&mut reader)?;
            reader.seek(SeekFrom::Start(start))?;
            Some(strings)
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unknown appinfo.vdf version",
            ));
        }
    };
    // Bytes between an entry's size and its KeyValues: info state, last
    // update, access token, SHA-1, change number, and (28+) the binary SHA-1.
    let header = if magic == APPINFO_V27 { 40 } else { 60 };
    let mut out = HashMap::new();
    while out.len() < wanted.len() {
        let appid = read_u32(&mut reader)?;
        if appid == 0 {
            break;
        }
        let size = read_u32(&mut reader)?;
        if size > MAX_APPINFO_ENTRY || (size as usize) < header {
            break;
        }
        if !wanted.contains(&appid) {
            reader.seek_relative(i64::from(size))?;
            continue;
        }
        let mut data = vec![0; size as usize];
        reader.read_exact(&mut data)?;
        let mut pos = header;
        if let Some(kv) = parse_binary(&data, &mut pos, strings.as_deref(), 0) {
            let root = Kv::Obj(kv);
            if let Some(info) = root.get("appinfo") {
                // Older records may omit the inner ID. When present it must match the index.
                if info.get("appid").is_none()
                    || info.str("appid").and_then(parse_appid) == Some(appid)
                {
                    out.insert(appid, app_info(info));
                }
            }
        }
    }
    Ok(out)
}

fn read_string_table<R: Read>(reader: &mut R) -> io::Result<Vec<String>> {
    let count = read_u32(reader)?;
    if count > MAX_STRINGS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "appinfo.vdf string table is too large",
        ));
    }
    let data = foamy_helper::io::read_limited(reader, MAX_STRING_TABLE)?;
    let strings: Vec<String> = data
        .split(|&b| b == 0)
        .take(count as usize)
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect();
    Ok(strings)
}

fn app_info(kv: &Kv) -> AppInfo {
    let common = kv.get("common");
    let field = |key: &str| common.and_then(|c| c.str(key)).map(str::to_owned);
    AppInfo {
        name: common.and_then(|c| match c.get("name")? {
            Kv::Str(name) => checked_title(name),
            _ => None,
        }),
        kind: field("type"),
        clienticon: field("clienticon"),
        icon: field("icon"),
    }
}

fn c_string(data: &[u8], pos: &mut usize) -> Option<String> {
    let len = data.get(*pos..)?.iter().position(|&b| b == 0)?;
    let text = String::from_utf8_lossy(&data[*pos..*pos + len]).into_owned();
    *pos += len + 1;
    Some(text)
}

/// Binary KeyValues up to the end of the current object (0x08).
fn parse_binary(
    data: &[u8],
    pos: &mut usize,
    strings: Option<&[String]>,
    depth: usize,
) -> Option<Vec<(String, Kv)>> {
    if depth > MAX_DEPTH {
        return None;
    }
    let mut out = Vec::new();
    loop {
        let kind = *data.get(*pos)?;
        *pos += 1;
        if kind == 0x08 || kind == 0x0b {
            return Some(out);
        }
        let key = match strings {
            Some(strings) => {
                let index = u32_at(data, *pos)? as usize;
                *pos += 4;
                strings.get(index)?.clone()
            }
            None => c_string(data, pos)?,
        };
        let value = match kind {
            0x00 => Kv::Obj(parse_binary(data, pos, strings, depth + 1)?),
            0x01 => Kv::Str(c_string(data, pos)?),
            0x02 | 0x03 | 0x04 | 0x06 => {
                let raw = u32_at(data, *pos)?;
                *pos += 4;
                Kv::Number(match kind {
                    0x02 => (raw as i32).to_string(),
                    0x03 => f32::from_bits(raw).to_string(),
                    _ => raw.to_string(),
                })
            }
            0x07 | 0x0a => {
                let raw = u64::from_le_bytes(data.get(*pos..*pos + 8)?.try_into().ok()?);
                *pos += 8;
                Kv::Number(if kind == 0x0a {
                    (raw as i64).to_string()
                } else {
                    raw.to_string()
                })
            }
            0x05 => {
                // UTF-16 text up to a 0 unit.
                let mut units = Vec::new();
                loop {
                    let unit = u16::from_le_bytes(data.get(*pos..*pos + 2)?.try_into().ok()?);
                    *pos += 2;
                    if unit == 0 {
                        break;
                    }
                    units.push(unit);
                }
                Kv::Str(String::from_utf16_lossy(&units))
            }
            _ => return None,
        };
        out.push((key, value));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    struct Root(PathBuf);

    impl Root {
        fn new() -> Root {
            static N: AtomicU64 = AtomicU64::new(0);
            let base =
                fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
            let path = base.join(format!(
                "foamy-menu-steam-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
            fs::DirBuilder::new()
                .mode(0o700)
                .create(path.join("steamapps"))
                .unwrap();
            Root(path)
        }

        fn write(&self, name: &str, data: impl AsRef<[u8]>) -> PathBuf {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, data).unwrap();
            path
        }

        fn manifest(&self, library: &str, appid: u32, name: &str) {
            let dir = if library.is_empty() {
                String::new()
            } else {
                format!("{library}/")
            };
            self.write(
                &format!("{dir}steamapps/appmanifest_{appid}.acf"),
                format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{appid}\"\n\t\"name\"\t\t\"{name}\"\n\t\"StateFlags\"\t\t\"4\"\n}}\n"),
            );
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Binary KeyValues for `appinfo/common/{key: value}`, v29 (keys as
    /// string-table indices) or v28 (keys inline).
    fn common_kv(appid: u32, fields: &[(&str, &str)], table: Option<&mut Vec<String>>) -> Vec<u8> {
        let mut table = table;
        let mut out = Vec::new();
        let mut key = |out: &mut Vec<u8>, k: &str| match table.as_deref_mut() {
            Some(t) => {
                let index = t.iter().position(|s| s == k).unwrap_or_else(|| {
                    t.push(k.into());
                    t.len() - 1
                });
                out.extend_from_slice(&(index as u32).to_le_bytes());
            }
            None => {
                out.extend_from_slice(k.as_bytes());
                out.push(0);
            }
        };
        out.push(0x00);
        key(&mut out, "appinfo");
        out.push(0x02);
        key(&mut out, "appid");
        out.extend_from_slice(&appid.to_le_bytes());
        out.push(0x00);
        key(&mut out, "common");
        for (k, v) in fields {
            out.push(0x01);
            key(&mut out, k);
            out.extend_from_slice(v.as_bytes());
            out.push(0);
        }
        out.extend_from_slice(&[0x08, 0x08, 0x08]);
        out
    }

    fn appinfo(version: u32, apps: &[(u32, &[(&str, &str)])]) -> Vec<u8> {
        let mut table = Vec::new();
        let mut body = Vec::new();
        for (appid, fields) in apps {
            let kv = common_kv(
                *appid,
                fields,
                (version == APPINFO_V29).then_some(&mut table),
            );
            let header = if version == APPINFO_V27 { 40 } else { 60 };
            body.extend_from_slice(&appid.to_le_bytes());
            body.extend_from_slice(&((header + kv.len()) as u32).to_le_bytes());
            body.extend(std::iter::repeat_n(0xaa, header));
            body.extend(kv);
        }
        body.extend_from_slice(&0u32.to_le_bytes());
        let mut out = Vec::new();
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        if version == APPINFO_V29 {
            let offset = 16 + body.len() as u64;
            out.extend_from_slice(&offset.to_le_bytes());
            out.extend(body);
            out.extend_from_slice(&(table.len() as u32).to_le_bytes());
            for s in table {
                out.extend_from_slice(s.as_bytes());
                out.push(0);
            }
        } else {
            out.extend(body);
        }
        out
    }

    /// An app info shard from its parts: index entries `(appid, offset,
    /// size)`, the string table and the data region.
    fn raw_shard(index: &[(u32, u32, u32)], table: &[String], data: &[u8]) -> Vec<u8> {
        let strings: Vec<u8> = table.iter().flat_map(|s| s.bytes().chain([0])).collect();
        let mut out = Vec::new();
        // magic, universe, shard index, shard count, then the five lengths.
        for field in [
            APPINFO_SHARD as usize,
            1,
            0,
            MAX_SHARDS,
            index.len(),
            index.len() * SHARD_INDEX_ENTRY,
            table.len(),
            strings.len(),
            data.len(),
        ] {
            out.extend_from_slice(&(field as u32).to_le_bytes());
        }
        out.extend([0xcc; 8]);
        for (appid, offset, size) in index {
            for field in [appid, offset, size] {
                out.extend_from_slice(&field.to_le_bytes());
            }
            out.extend(std::iter::repeat_n(0xaa, SHARD_INDEX_ENTRY - 12));
        }
        out.extend(strings);
        out.extend_from_slice(data);
        out
    }

    /// An app info shard as current clients write it, the apps in index
    /// order, each with its SHA-1 and data.
    fn shard(apps: &[(u32, &[(&str, &str)])]) -> Vec<u8> {
        let mut table = Vec::new();
        let mut index = Vec::new();
        let mut data = Vec::new();
        for (appid, fields) in apps {
            let kv = common_kv(*appid, fields, Some(&mut table));
            index.push((
                *appid,
                data.len() as u32,
                (SHARD_ENTRY_HEADER + kv.len()) as u32,
            ));
            data.extend(std::iter::repeat_n(0xbb, SHARD_ENTRY_HEADER));
            data.extend(kv);
        }
        raw_shard(&index, &table, &data)
    }

    /// A value in a shard entry's KeyValues, by its type byte.
    enum Val<'a> {
        Obj(Vec<(&'a str, Val<'a>)>),
        /// An object closed by 0x0b in place of 0x08.
        ObjEndedBy0b(Vec<(&'a str, Val<'a>)>),
        Text(&'a str),
        TextBytes(Vec<u8>),
        Wide(&'a str),
        /// 0x02, 0x03, 0x04 or 0x06: four bytes.
        Four(u8),
        /// 0x07 or 0x0a: eight bytes.
        Eight(u8),
    }

    /// The fields of one object and its end marker, keys as indexes in `table`.
    fn kv_fields(fields: &[(&str, Val)], table: &mut Vec<String>, end: u8) -> Vec<u8> {
        let mut out = Vec::new();
        for (key, value) in fields {
            let index = table.iter().position(|s| s == key).unwrap_or_else(|| {
                table.push((*key).into());
                table.len() - 1
            }) as u32;
            let (kind, bytes) = match value {
                Val::Obj(inner) => (0x00, kv_fields(inner, table, 0x08)),
                Val::ObjEndedBy0b(inner) => (0x00, kv_fields(inner, table, 0x0b)),
                Val::Text(text) => (0x01, [text.as_bytes(), &[0]].concat()),
                Val::TextBytes(bytes) => (0x01, [bytes.as_slice(), &[0]].concat()),
                Val::Wide(text) => (
                    0x05,
                    text.encode_utf16()
                        .chain([0])
                        .flat_map(u16::to_le_bytes)
                        .collect(),
                ),
                // Bytes that would end an object or a text if read as one.
                Val::Four(kind) => (*kind, vec![0x08, 0x00, 0x08, 0x00]),
                Val::Eight(kind) => (*kind, vec![0x08, 0x00, 0x08, 0x00, 0x08, 0x00, 0x08, 0x00]),
            };
            out.push(kind);
            out.extend_from_slice(&index.to_le_bytes());
            out.extend(bytes);
        }
        out.push(end);
        out
    }

    /// A shard entry (SHA-1, then `appinfo/common/{fields}`) and its table.
    fn entry(common: Vec<(&str, Val)>) -> (Vec<u8>, Vec<String>) {
        entry_of(vec![(
            "appinfo",
            Val::Obj(vec![("common", Val::Obj(common))]),
        )])
    }

    fn entry_of(top: Vec<(&str, Val)>) -> (Vec<u8>, Vec<String>) {
        let mut table = Vec::new();
        let mut blob = vec![0xbb; SHARD_ENTRY_HEADER];
        blob.extend(kv_fields(&top, &mut table, 0x08));
        (blob, table)
    }

    /// What the shard reader makes of one entry, as app 7's.
    fn entry_info((blob, table): (Vec<u8>, Vec<String>)) -> Option<AppInfo> {
        let strings: Vec<u8> = table.iter().flat_map(|s| s.bytes().chain([0])).collect();
        match shard_app_info(&blob, &shard_keys(&strings, table.len()).unwrap(), 7) {
            Entry::Info(info) => Some(info),
            Entry::OtherApp | Entry::Unparsed => None,
        }
    }

    /// A shard with one app.
    fn shard_of(appid: u32, (blob, table): (Vec<u8>, Vec<String>)) -> Vec<u8> {
        raw_shard(&[(appid, 0, blob.len() as u32)], &table, &blob)
    }

    /// A shard in memory that counts the bytes its reads deliver. `len` is
    /// the length it reports, reads fail from `fails_at` on, and one read
    /// gives at most `most` bytes.
    struct Bytes {
        data: Vec<u8>,
        len: u64,
        fails_at: usize,
        most: usize,
        delivered: std::cell::Cell<u64>,
    }

    impl Bytes {
        fn new(data: &[u8]) -> Bytes {
            Bytes {
                data: data.to_vec(),
                len: data.len() as u64,
                fails_at: usize::MAX,
                most: usize::MAX,
                delivered: std::cell::Cell::new(0),
            }
        }
    }

    impl ShardFile for Bytes {
        fn len(&self) -> io::Result<u64> {
            Ok(self.len)
        }

        fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<usize> {
            let start = (offset as usize).min(self.data.len());
            if start >= self.fails_at {
                return Err(io::Error::other("the read failed"));
            }
            let end = (start + buf.len().min(self.most))
                .min(self.data.len())
                .min(self.fails_at);
            buf[..end - start].copy_from_slice(&self.data[start..end]);
            self.delivered
                .set(self.delivered.get() + (end - start) as u64);
            Ok(end - start)
        }
    }

    fn patch(data: &mut [u8], at: usize, value: u32) {
        data[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    /// Where a shard's data region starts.
    fn shard_data_at(data: &[u8]) -> usize {
        SHARD_HEADER + u32_at(data, 20).unwrap() as usize + u32_at(data, 28).unwrap() as usize
    }

    /// The client icon app info gives each of the apps 7, 8 and 9.
    fn client_icons(root: &Root) -> Vec<(u32, Option<String>)> {
        let infos = app_infos(&root.0, &HashSet::from([7, 8, 9]));
        [7, 8, 9]
            .into_iter()
            .map(|appid| (appid, infos.get(&appid).and_then(|i| i.clienticon.clone())))
            .collect()
    }

    const HASH_A: &str = "2dfa1f3e740ae5300bf59e9a14066391dab4727a";
    const HASH_B: &str = "e033e23c29a192a17c16a7645a2b423ac64ff447";

    #[test]
    fn text_keyvalues_read_like_steam() {
        let kv = parse_text(
            br#"// comment
"libraryfolders" { "0" { "path" "/a \"b\"\\c" "apps" { "10" "1" } } "1" "/old" "x" "y" [$WIN32] }"#,
        )
        .unwrap();
        let folders = kv.get("LIBRARYFOLDERS").unwrap();
        assert_eq!(folders.get("0").unwrap().str("path"), Some("/a \"b\"\\c"));
        assert_eq!(folders.str("1"), Some("/old"));
        assert_eq!(folders.str("x"), Some("y"));
        assert_eq!(
            parse_text(br#""a" { "b" "c""#),
            None,
            "an unclosed object is rejected"
        );
        assert_eq!(parse_text(br#""a" "b" }"#), None);
        // Closed objects, so only the depth bound can reject the deeper one.
        let nested = |depth: usize| format!("{}{}", "\"k\" {".repeat(depth), "}".repeat(depth));
        assert!(parse_text(nested(MAX_DEPTH).as_bytes()).is_some());
        assert_eq!(
            parse_text(nested(MAX_DEPTH + 1).as_bytes()),
            None,
            "nesting is bounded"
        );
    }

    #[test]
    fn appinfo_versions_27_to_29_give_type_and_icons() {
        let fields: &[(&str, &str)] = &[("type", "Game"), ("clienticon", HASH_A), ("icon", HASH_B)];
        let other: &[(&str, &str)] = &[("type", "Tool")];
        for version in [APPINFO_V27, APPINFO_V28, APPINFO_V29] {
            let root = Root::new();
            let path = root.write(
                "appinfo.vdf",
                appinfo(version, &[(5, other), (7, fields), (9, other)]),
            );
            let infos = read_appinfo(&path, &HashSet::from([7, 9])).unwrap();
            assert_eq!(
                infos.get(&7),
                Some(&AppInfo {
                    name: None,
                    kind: Some("Game".into()),
                    clienticon: Some(HASH_A.into()),
                    icon: Some(HASH_B.into())
                }),
                "version {version:#x}"
            );
            assert_eq!(infos.get(&9).unwrap().kind.as_deref(), Some("Tool"));
            assert!(!infos.contains_key(&5), "unwanted entries are skipped");
        }
        let root = Root::new();
        let bad = root.write("bad.vdf", [0u8; 16]);
        assert!(read_appinfo(&bad, &HashSet::from([7])).is_err());
        let mut truncated = appinfo(APPINFO_V28, &[(7, fields)]);
        truncated.truncate(40);
        let truncated = root.write("truncated.vdf", truncated);
        assert!(read_appinfo(&truncated, &HashSet::from([7])).is_err());
    }

    #[test]
    fn placeholder_titles_from_each_appinfo_format_are_bounded_and_cleaned() {
        let root = Root::new();
        root.write(
            "steamapps/appmanifest_7.acf",
            br#""AppState" { "appid" "7" "name" "appid_7" "installdir" "Local Game" }"#,
        );
        let longest = "🚀".repeat(MAX_NAME_CHARS / 2);
        let over = "x".repeat(MAX_NAME_CHARS + 1);
        for (name, expected) in [
            ("  A\tGame  ", "A Game"),
            (longest.as_str(), longest.as_str()),
            (over.as_str(), "Local Game"),
            ("  ", "Local Game"),
            ("appid_7", "Local Game"),
        ] {
            for version in [APPINFO_V27, APPINFO_V28, APPINFO_V29] {
                root.write(
                    "appcache/appinfo.vdf",
                    appinfo(version, &[(7, &[("name", name)])]),
                );
                assert_eq!(
                    list(&root.0).unwrap()[0].name,
                    expected,
                    "version {version:#x}"
                );
            }
            fs::remove_file(root.0.join("appcache/appinfo.vdf")).unwrap();
            for value in [Val::Text(name), Val::Wide(name)] {
                let file = root.write(
                    "appcache/appinfo/appinfo_00.vdf",
                    shard_of(7, entry(vec![("name", value)])),
                );
                assert_eq!(list(&root.0).unwrap()[0].name, expected, "shard");
                fs::remove_file(file).unwrap();
            }
        }
    }

    #[test]
    fn binary_values_of_every_type_parse() {
        // One value of each type, then "last": finding it proves that every
        // value before it took the right number of bytes.
        let mut data = Vec::new();
        for kind in [0x02u8, 0x03, 0x04, 0x06] {
            data.push(kind);
            data.extend_from_slice(format!("four{kind}\0").as_bytes());
            data.extend_from_slice(&(-3i32).to_le_bytes());
        }
        for kind in [0x07u8, 0x0a] {
            data.push(kind);
            data.extend_from_slice(format!("eight{kind}\0").as_bytes());
            data.extend_from_slice(&u64::MAX.to_le_bytes());
        }
        data.push(0x05);
        data.extend_from_slice(b"wide\0");
        data.extend_from_slice(&[b'h', 0, b'i', 0, 0, 0]);
        data.push(0x00);
        data.extend_from_slice(b"object\0");
        data.push(0x08);
        data.push(0x01);
        data.extend_from_slice(b"last\0v\0");
        data.push(0x0b);
        let kv = Kv::Obj(
            parse_binary(&data, &mut 0, None, 0)
                .expect("each value takes its own width, and 0x0b ends the object"),
        );
        assert_eq!(kv.str("last"), Some("v"));
        assert_eq!(kv.str("four2"), Some("-3"));
        assert_eq!(kv.str("eight7"), Some("18446744073709551615"));
        assert_eq!(kv.str("eight10"), Some("-1"));
        assert_eq!(kv.str("wide"), Some("hi"));
        assert_eq!(kv.get("object"), Some(&Kv::Obj(Vec::new())));
        assert_eq!(
            parse_binary(&[0x09, b'k', 0], &mut 0, None, 0),
            None,
            "unknown types stop the parse"
        );
        assert_eq!(
            parse_binary(&[0x01, b'k', 0, b'v'], &mut 0, None, 0),
            None,
            "truncated data too"
        );
        // Closed objects, so only the depth bound can reject the deeper one.
        let nested = |depth: usize| {
            let mut bytes = [0x00u8, 0x00].repeat(depth);
            bytes.extend(std::iter::repeat_n(0x08, depth + 1));
            bytes
        };
        assert!(parse_binary(&nested(MAX_DEPTH), &mut 0, None, 0).is_some());
        assert_eq!(
            parse_binary(&nested(MAX_DEPTH + 1), &mut 0, None, 0),
            None,
            "nesting is bounded"
        );
    }

    #[test]
    fn games_from_every_library_with_art_and_without_tools() {
        let root = Root::new();
        let lib = root.0.join("lib2");
        root.write(
            "steamapps/libraryfolders.vdf",
            format!(
                "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n\t\"2\"\n\t{{\n\t\t\"path\"\t\t\"relative\"\n\t}}\n}}\n",
                root.0.display(),
                lib.display()
            ),
        );
        root.manifest("", 7, "zeta\tgame");
        root.manifest("", 1493710, "Proton Experimental");
        root.manifest("lib2", 9, "Alpha");
        root.manifest("lib2", 7, "Duplicate of zeta");
        root.manifest("lib2", 11, "Steam Linux Runtime 3.0 (sniper)");
        root.manifest("lib2", 12, "Beta Tool");
        root.write(
            "steamapps/appmanifest_13.acf",
            "\"AppState\" { \"appid\" \"13\" \"name\" \"Gone\" \"StateFlags\" \"1\" }",
        );
        root.write(
            "steamapps/appmanifest_14.acf",
            "\"AppState\" { \"appid\" \"99\" \"name\" \"Mismatch\" }",
        );
        root.write(
            "steamapps/appmanifest_x.acf",
            "\"AppState\" { \"appid\" \"15\" \"name\" \"Not a manifest name\" }",
        );
        let game: &[(&str, &str)] = &[("type", "game"), ("clienticon", HASH_A)];
        let tool: &[(&str, &str)] = &[("type", "Tool")];
        root.write(
            "appcache/appinfo.vdf",
            appinfo(APPINFO_V29, &[(7, game), (12, tool)]),
        );
        let ico = root.write(&format!("steam/games/{HASH_A}.ico"), b"ico");
        let small = root.write(&format!("appcache/librarycache/9/{HASH_B}.jpg"), b"jpg");
        let old = root.write("appcache/librarycache/7/library_600x900.jpg", b"old");
        let new = root.write(
            &format!("appcache/librarycache/7/{HASH_B}/library_capsule.jpg"),
            b"new",
        );
        File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(3600))
            .unwrap();
        let flat = root.write("appcache/librarycache/9_library_600x900.jpg", b"flat");

        let games = list(&root.0).unwrap();
        assert_eq!(
            games,
            vec![
                Game {
                    appid: 9,
                    name: "Alpha".into(),
                    icon: Some(small),
                    cover: Some(flat)
                },
                Game {
                    appid: 7,
                    name: "zeta game".into(),
                    icon: Some(ico),
                    cover: Some(new)
                },
            ]
        );
        let text = String::from_utf8(format(&games)).unwrap();
        assert!(text.starts_with("Alpha\t9\t\t/"), "{text}");
        assert_eq!(text.lines().count(), 2);
    }

    fn reads_during<T>(f: impl FnOnce() -> T) -> (T, HashSet<PathBuf>) {
        READS.with(|reads| reads.borrow_mut().clear());
        let out = f();
        let seen = READS.with(|reads| reads.borrow_mut().drain(..).collect());
        (out, seen)
    }

    #[test]
    fn no_manifest_is_read_once_max_games_apps_are_found() {
        let root = Root::new();
        assert_eq!(
            fs::metadata(&root.0).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let lib = root.0.join("lib2");
        root.write(
            "steamapps/libraryfolders.vdf",
            format!(
                "\"libraryfolders\" {{ \"1\" {{ \"path\" \"{}\" }} }}",
                lib.display()
            ),
        );
        let last = MAX_GAMES as u32;
        for appid in 1..=last + 1 {
            root.manifest("", appid, "Game");
        }
        root.manifest("lib2", last + 2, "Later");
        let manifest = |dir: &str, appid: u32| {
            root.0
                .join(format!("{dir}steamapps/appmanifest_{appid}.acf"))
        };
        let (games, reads) = reads_during(|| list(&root.0).unwrap());
        assert_eq!(games.len(), MAX_GAMES);
        assert!(
            reads.contains(&manifest("", last)),
            "the last manifest kept"
        );
        assert!(
            !reads.contains(&manifest("", last + 1)),
            "the manifest after the limit"
        );
        assert!(
            !reads.contains(&manifest("lib2/", last + 2)),
            "a manifest of the next library"
        );
    }

    #[test]
    fn no_manifest_is_read_once_the_manifest_bytes_are_read() {
        let root = Root::new();
        let lib = root.0.join("lib2");
        root.write(
            "steamapps/libraryfolders.vdf",
            format!(
                "\"libraryfolders\" {{ \"1\" {{ \"path\" \"{}\" }} }}",
                lib.display()
            ),
        );
        root.manifest("", 1, "First");
        // Manifests that give no app: in turn one over its limit (its read
        // counts limit + 1 bytes) and one of zeros read whole, together a
        // little over the budget. Sparse, so they take no space.
        let rejected = (MAX_MANIFEST_BYTES / MAX_VDF_BYTES) as u32;
        for i in 0..rejected {
            File::create(root.0.join(format!("steamapps/appmanifest_{}.acf", 2 + i)))
                .unwrap()
                .set_len(MAX_VDF_BYTES + u64::from(i % 2 == 0))
                .unwrap();
        }
        let later = 2 + rejected;
        root.manifest("", later, "Later");
        root.manifest("lib2", later + 1, "Next library");
        let (result, reads) = reads_during(|| list(&root.0));
        assert!(
            reads.contains(&root.0.join("steamapps/appmanifest_1.acf")),
            "the first manifest"
        );
        assert_eq!(
            result.unwrap_err().to_string(),
            "app manifests hold more than 64 MiB; not listing part of the games",
            "a listing that reaches the budget fails"
        );
        assert!(
            !reads.contains(&root.0.join(format!("steamapps/appmanifest_{later}.acf"))),
            "the manifest after the budget"
        );
        assert!(
            !reads.contains(&lib.join(format!("steamapps/appmanifest_{}.acf", later + 1))),
            "a manifest of the next library"
        );
    }

    #[test]
    fn the_steam_root_is_the_first_candidate_with_steamapps() {
        let home = Root::new();
        fs::remove_dir_all(home.0.join("steamapps")).unwrap();
        assert!(list(&home.0).unwrap().is_empty());
        assert_eq!(find_root(&home.0), None);
        let real = |rel: &str| {
            fs::create_dir_all(home.0.join(rel).join("steamapps")).unwrap();
            fs::canonicalize(home.0.join(rel)).unwrap()
        };
        // Created from the last candidate to the first: each takes over.
        let flatpak = real(".var/app/com.valvesoftware.Steam/.local/share/Steam");
        assert_eq!(find_root(&home.0), Some(flatpak));
        let native = real(".local/share/Steam");
        assert_eq!(find_root(&home.0), Some(native));
        // Steam's own link comes first, and the root is the folder it names.
        let linked = real("elsewhere/Steam");
        fs::create_dir_all(home.0.join(".steam")).unwrap();
        std::os::unix::fs::symlink(&linked, home.0.join(".steam/steam")).unwrap();
        assert_eq!(find_root(&home.0), Some(linked));
    }

    #[test]
    fn names_are_one_field() {
        assert_eq!(clean_name(" a\tb\nc "), Some("a b c".into()));
        assert_eq!(clean_name("\t"), None);
        assert_eq!(
            clean_name(&"x".repeat(600)).unwrap().chars().count(),
            MAX_NAME_CHARS
        );
        assert_eq!(parse_appid("007"), Some(7));
        assert_eq!(parse_appid("0"), None);
        assert_eq!(parse_appid("99999999999"), None);
    }

    #[test]
    fn a_hostile_appinfo_is_bounded_and_never_panics() {
        let root = Root::new();
        let game: &[(&str, &str)] = &[("type", "Game")];
        // An entry size over the cap ends the scan before anything is
        // allocated for it; the entries read before it are kept.
        let mut oversized = appinfo(APPINFO_V28, &[(9, game)]);
        oversized.truncate(oversized.len() - 4);
        oversized.extend_from_slice(&7u32.to_le_bytes());
        oversized.extend_from_slice(&(MAX_APPINFO_ENTRY + 1).to_le_bytes());
        let path = root.write("oversized.vdf", oversized);
        let infos = read_appinfo(&path, &HashSet::from([7, 9]))
            .expect("an oversized entry ends the scan before it is read");
        assert!(infos.contains_key(&9) && !infos.contains_key(&7));
        // A string table that claims too many strings is refused.
        let mut table = Vec::new();
        table.extend_from_slice(&APPINFO_V29.to_le_bytes());
        table.extend_from_slice(&1u32.to_le_bytes());
        table.extend_from_slice(&20u64.to_le_bytes());
        table.extend_from_slice(&0u32.to_le_bytes());
        table.extend_from_slice(&(MAX_STRINGS + 1).to_le_bytes());
        let path = root.write("strings.vdf", table);
        let error = read_appinfo(&path, &HashSet::from([7])).unwrap_err();
        assert!(
            error.to_string().contains("string table is too large"),
            "{error}"
        );
        // A key index outside the string table drops that entry only.
        let mut indexed = appinfo(APPINFO_V29, &[(7, game), (9, game)]);
        // File header 16, appid and size 8, entry header 60, type byte 1.
        let first_key = 16 + 8 + 60 + 1;
        indexed[first_key..first_key + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        let path = root.write("indexed.vdf", indexed);
        let infos = read_appinfo(&path, &HashSet::from([7, 9])).unwrap();
        assert!(!infos.contains_key(&7));
        assert_eq!(infos.get(&9).unwrap().kind.as_deref(), Some("Game"));
    }

    #[test]
    fn games_get_their_client_icon_from_the_app_info_shards() {
        // A current client: no appinfo.vdf, the apps spread over shards.
        let root = Root::new();
        root.manifest("", 7, "Seven");
        root.manifest("", 9, "Nine");
        root.manifest("", 1493710, "Tool In A Shard");
        let seven: &[(&str, &str)] = &[("type", "Game"), ("clienticon", HASH_A), ("icon", HASH_B)];
        let nine: &[(&str, &str)] = &[("type", "game"), ("clienticon", HASH_B)];
        let other: &[(&str, &str)] = &[("type", "DLC")];
        let tool: &[(&str, &str)] = &[("type", "Tool")];
        root.write(
            "appcache/appinfo/appinfo_83.vdf",
            shard(&[(5, other), (7, seven), (1493710, tool)]),
        );
        root.write("appcache/appinfo/appinfo_00.vdf", shard(&[(9, nine)]));
        let ico_seven = root.write(&format!("steam/games/{HASH_A}.ico"), b"ico");
        let ico_nine = root.write(&format!("steam/games/{HASH_B}.ico"), b"ico");
        // The small JPEG that showed before the shards were read.
        root.write(&format!("appcache/librarycache/7/{HASH_B}.jpg"), b"jpg");
        let games = list(&root.0).unwrap();
        assert_eq!(
            games,
            vec![
                Game {
                    appid: 9,
                    name: "Nine".into(),
                    icon: Some(ico_nine),
                    cover: None
                },
                Game {
                    appid: 7,
                    name: "Seven".into(),
                    icon: Some(ico_seven),
                    cover: None
                },
            ],
            "the .ico of each game, and the tool left out by its type"
        );
    }

    #[test]
    fn shards_win_over_appinfo_vdf_which_fills_what_they_lack() {
        let root = Root::new();
        let new: &[(&str, &str)] = &[("type", "game"), ("clienticon", HASH_A)];
        let old: &[(&str, &str)] = &[("type", "game"), ("clienticon", HASH_B)];
        root.write("appcache/appinfo/appinfo_10.vdf", shard(&[(7, new)]));
        root.write(
            "appcache/appinfo.vdf",
            appinfo(APPINFO_V29, &[(7, old), (9, old)]),
        );
        assert_eq!(
            client_icons(&root),
            [
                (7, Some(HASH_A.into())),
                (8, None),
                (9, Some(HASH_B.into()))
            ]
        );
        // An older client: the one file alone, as before.
        fs::remove_dir_all(root.0.join("appcache/appinfo")).unwrap();
        assert_eq!(
            client_icons(&root),
            [
                (7, Some(HASH_B.into())),
                (8, None),
                (9, Some(HASH_B.into()))
            ]
        );
    }

    #[test]
    fn a_bad_shard_or_entry_is_left_out_and_the_rest_still_read() {
        let game: &[(&str, &str)] = &[("type", "game"), ("clienticon", HASH_A)];
        let apps: &[(u32, &[(&str, &str)])] = &[(7, game), (8, game)];
        let good = shard(apps);
        let data_at = shard_data_at(&good);
        let found = Some(HASH_A.to_owned());
        // (what is wrong, the shard, whether app 8 in the same shard is read)
        let mut cases: Vec<(&str, Vec<u8>, bool)> = Vec::new();
        let mut bad = good.clone();
        patch(&mut bad, 0, APPINFO_V29);
        cases.push(("another magic", bad, false));
        cases.push(("cut short", good[..good.len() - 10].to_vec(), false));
        cases.push(("cut inside the header", good[..20].to_vec(), false));
        let mut bad = good.clone();
        bad.push(0);
        cases.push(("longer than its header says", bad, false));
        let mut bad = good.clone();
        patch(&mut bad, 16, 3);
        cases.push(("more entries than index bytes", bad, false));
        // One string over the limit, all of them present (empty ones added).
        let mut bad = good.clone();
        let strings = u32_at(&good, 24).unwrap();
        let added = (MAX_STRINGS + 1 - strings) as usize;
        bad.splice(data_at..data_at, std::iter::repeat_n(0, added));
        patch(&mut bad, 24, MAX_STRINGS + 1);
        let string_bytes = u32_at(&good, 28).unwrap();
        patch(&mut bad, 28, string_bytes + added as u32);
        cases.push(("too many strings", bad, false));
        // The string table must be exactly the strings the header declares.
        // These have one more string, which no entry uses, so that only the
        // table's own form tells them from a good shard.
        let mut padded = good.clone();
        padded.splice(data_at..data_at, *b"zz\0");
        let table_bytes = u32_at(&good, 28).unwrap();
        patch(&mut padded, 28, table_bytes + 3);
        let mut bad = padded.clone();
        patch(&mut bad, 24, strings + 2);
        cases.push(("one string fewer than declared", bad, false));
        cases.push(("one string more than declared", padded.clone(), false));
        let mut bad = padded.clone();
        patch(&mut bad, 24, strings + 1);
        bad[data_at + 2] = b'x';
        cases.push(("a last string with no NUL", bad, false));
        patch(&mut padded, 24, strings + 1);
        let mut read = HashMap::new();
        read_shard(
            &Bytes::new(&padded),
            &HashSet::from([7]),
            &mut read,
            &mut u64::MAX.clone(),
        );
        assert!(
            read.contains_key(&7),
            "with the count and the NUL right, that shard is read"
        );
        let mut bad = good.clone();
        patch(&mut bad, SHARD_HEADER + 4, u32::MAX - 8);
        cases.push(("an entry that starts outside the data", bad, true));
        let mut bad = good.clone();
        let size = u32_at(&bad, SHARD_HEADER + 8).unwrap();
        patch(&mut bad, SHARD_HEADER + 8, size + 4096);
        cases.push(("an entry that ends outside the data", bad, true));
        let mut bad = good.clone();
        patch(&mut bad, data_at + SHARD_ENTRY_HEADER + 1, u32::MAX);
        cases.push(("a key outside the string table", bad, true));
        // Over the entry limit, but inside the data and with valid
        // KeyValues at its start: only the limit leaves it out.
        let mut bad = good.clone();
        let padding = MAX_APPINFO_ENTRY as usize + 1;
        bad.extend(std::iter::repeat_n(0, padding));
        let data_bytes = u32_at(&bad, 32).unwrap();
        patch(&mut bad, 32, data_bytes + padding as u32);
        patch(&mut bad, SHARD_HEADER + 8, MAX_APPINFO_ENTRY + 1);
        cases.push(("an entry over the entry limit", bad, true));
        for (what, bad, same_shard) in cases {
            let root = Root::new();
            root.write("appcache/appinfo/appinfo_00.vdf", bad);
            root.write("appcache/appinfo/appinfo_01.vdf", shard(&[(9, game)]));
            assert_eq!(
                client_icons(&root),
                [
                    (7, None),
                    (8, same_shard.then(|| HASH_A.to_owned())),
                    (9, found.clone())
                ],
                "{what}"
            );
        }
    }

    #[test]
    fn a_shard_is_parsed_no_further_than_its_data_and_each_app_once() {
        let game: &[(&str, &str)] = &[("type", "game"), ("clienticon", HASH_A)];
        let walked = |root: &Root, wanted: &HashSet<u32>| {
            WALKED.with(|walked| walked.borrow_mut().clear());
            let infos = app_infos(&root.0, wanted);
            let walked: Vec<usize> = WALKED.with(|walked| walked.borrow_mut().drain(..).collect());
            (infos, walked)
        };
        // An entry that does not parse: its first field has an unknown type.
        let mut broken = vec![0xbb; 100];
        broken[SHARD_ENTRY_HEADER] = 0x63;
        let good = shard(&[(9, game)]);
        let good_size = u32_at(&good, SHARD_HEADER + 8).unwrap() as usize;

        // 200,000 index entries for one installed app, all at one entry.
        let root = Root::new();
        let mut data = broken.clone();
        data.resize(1024 * 1024, 0);
        let index = vec![(7, 0, 100); 200_000];
        root.write(
            "appcache/appinfo/appinfo_00.vdf",
            raw_shard(&index, &["appinfo".into()], &data),
        );
        root.write("appcache/appinfo/appinfo_01.vdf", &good);
        let (infos, sizes) = walked(&root, &HashSet::from([7, 9]));
        assert_eq!(sizes, [100, good_size], "an app is tried once in a shard");
        assert!(!infos.contains_key(&7));
        assert_eq!(infos[&9].clienticon.as_deref(), Some(HASH_A));

        // 5,000 installed apps whose entries are all the whole data region.
        let root = Root::new();
        let mut data = broken;
        data.resize(64 * 1024, 0);
        let size = data.len() as u32;
        let index: Vec<(u32, u32, u32)> = (1000..6000).map(|appid| (appid, 0, size)).collect();
        root.write(
            "appcache/appinfo/appinfo_00.vdf",
            raw_shard(&index, &["appinfo".into()], &data),
        );
        root.write("appcache/appinfo/appinfo_01.vdf", &good);
        let wanted: HashSet<u32> = (1000..6000).chain([9]).collect();
        let (infos, sizes) = walked(&root, &wanted);
        assert_eq!(
            sizes,
            [data.len(), good_size],
            "the entries tried in a shard are no longer than its data"
        );
        assert_eq!(infos.len(), 1);
        assert_eq!(infos[&9].clienticon.as_deref(), Some(HASH_A));
    }

    #[test]
    fn shard_fields_are_the_first_of_their_name_in_any_case() {
        let root = Root::new();
        let seven: &[(&str, &str)] = &[
            ("Type", "Game"),
            ("type", "Tool"),
            ("ClientIcon", HASH_A),
            ("clienticon", HASH_B),
            ("icon", HASH_B),
        ];
        root.write("appcache/appinfo/appinfo_00.vdf", shard(&[(7, seven)]));
        assert_eq!(
            app_infos(&root.0, &HashSet::from([7])).get(&7),
            Some(&AppInfo {
                name: None,
                kind: Some("Game".into()),
                clienticon: Some(HASH_A.into()),
                icon: Some(HASH_B.into())
            })
        );
    }

    #[test]
    fn only_regular_shard_files_with_shard_names_are_read() {
        let game: &[(&str, &str)] = &[("type", "game"), ("clienticon", HASH_A)];
        let root = Root::new();
        // A symlink in place of a shard, and names that are not a shard's.
        let outside = root.write("outside.vdf", shard(&[(7, game)]));
        fs::create_dir_all(root.0.join("appcache/appinfo")).unwrap();
        std::os::unix::fs::symlink(&outside, root.0.join("appcache/appinfo/appinfo_00.vdf"))
            .unwrap();
        for name in [
            "appinfo_AB.vdf",
            "appinfo_100.vdf",
            "appinfo_0.vdf",
            "appinfo_zz.vdf",
            "appinfo_01.vdf.bak",
            "appinfo.vdf",
        ] {
            root.write(&format!("appcache/appinfo/{name}"), shard(&[(8, game)]));
        }
        root.write("appcache/appinfo/appinfo_ff.vdf", shard(&[(9, game)]));
        assert_eq!(
            client_icons(&root),
            [(7, None), (8, None), (9, Some(HASH_A.into()))]
        );
        // A symlink in place of the folder.
        let linked = Root::new();
        fs::create_dir_all(linked.0.join("appcache")).unwrap();
        std::os::unix::fs::symlink(
            root.0.join("appcache/appinfo"),
            linked.0.join("appcache/appinfo"),
        )
        .unwrap();
        assert_eq!(client_icons(&linked), [(7, None), (8, None), (9, None)]);
    }

    /// Writes a shard whose data region is padded with zeros (a sparse
    /// file) so that the whole shard is `total` bytes.
    fn write_padded(root: &Root, name: &str, mut shard: Vec<u8>, total: u64) {
        let padding = (total - shard.len() as u64) as u32;
        let data_bytes = u32_at(&shard, 32).unwrap();
        patch(&mut shard, 32, data_bytes + padding);
        let path = root.write(&format!("appcache/appinfo/{name}"), shard);
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_len(total)
            .unwrap();
    }

    #[test]
    fn a_shard_over_its_size_limit_is_left_out() {
        let game: &[(&str, &str)] = &[("type", "game"), ("clienticon", HASH_A)];
        let root = Root::new();
        write_padded(
            &root,
            "appinfo_00.vdf",
            shard(&[(7, game)]),
            MAX_SHARD_BYTES + 1,
        );
        write_padded(
            &root,
            "appinfo_01.vdf",
            shard(&[(8, game)]),
            MAX_SHARD_BYTES,
        );
        root.write("appcache/appinfo/appinfo_02.vdf", shard(&[(9, game)]));
        assert_eq!(
            client_icons(&root),
            [
                (7, None),
                (8, Some(HASH_A.into())),
                (9, Some(HASH_A.into()))
            ]
        );
    }

    #[test]
    fn no_more_than_the_total_is_read_from_the_shards() {
        // Five shards, each with one installed app whose entry is 15 MiB
        // (valid at its start, then zeros in a sparse file): the fifth
        // entry would pass the total and is not read. A small entry after
        // it still fits.
        let game: &[(&str, &str)] = &[("type", "game"), ("clienticon", HASH_A)];
        let root = Root::new();
        let entry = 15 * 1024 * 1024;
        assert!(4 * entry < MAX_SHARDS_BYTES && 5 * entry > MAX_SHARDS_BYTES);
        for appid in 1..=5 {
            let mut shard = shard(&[(appid, game)]);
            let size = u32_at(&shard, SHARD_HEADER + 8).unwrap();
            patch(&mut shard, SHARD_HEADER + 8, entry as u32);
            let total = shard.len() as u64 - u64::from(size) + entry;
            write_padded(&root, &format!("appinfo_0{appid}.vdf"), shard, total);
        }
        root.write("appcache/appinfo/appinfo_06.vdf", shard(&[(9, game)]));
        let infos = app_infos(&root.0, &HashSet::from([1, 2, 3, 4, 5, 9]));
        let mut found: Vec<u32> = infos.keys().copied().collect();
        found.sort();
        assert_eq!(found, [1, 2, 3, 4, 9]);
    }

    #[test]
    fn only_the_parts_of_a_shard_an_app_needs_are_read_and_every_byte_counts() {
        let game: &[(&str, &str)] = &[("type", "game"), ("clienticon", HASH_A)];
        let shard = shard(&[(7, game), (8, game)]);
        let index_end = (SHARD_HEADER + 2 * SHARD_INDEX_ENTRY) as u64;
        let strings = u64::from(u32_at(&shard, 28).unwrap());
        let entry = u64::from(u32_at(&shard, SHARD_HEADER + 8).unwrap());
        let data_at = shard_data_at(&shard);
        // (apps added, bytes delivered); the budget must lose what was
        // delivered, and no more may be delivered than it had.
        let read = |file: Bytes, wanted: &[u32], have: &[u32], budget: u64| {
            let mut left = budget;
            let mut out: HashMap<u32, AppInfo> = have
                .iter()
                .map(|&appid| (appid, AppInfo::default()))
                .collect();
            read_shard(
                &file,
                &wanted.iter().copied().collect(),
                &mut out,
                &mut left,
            );
            let delivered = file.delivered.get();
            assert!(delivered <= budget, "{delivered} of {budget} delivered");
            assert_eq!(budget - left, delivered, "the budget loses what is read");
            (out.len() - have.len(), delivered)
        };
        let whole = Bytes::new(&shard);
        assert_eq!(
            read(whole, &[7, 9], &[], 1 << 20),
            (1, index_end + strings + entry),
            "an app of this shard: the index, the strings and its entry"
        );
        assert_eq!(
            read(Bytes::new(&shard), &[5, 9], &[], 1 << 20),
            (0, index_end),
            "no app of this shard: the header and the index"
        );
        assert_eq!(
            read(Bytes::new(&shard), &[7, 8], &[7, 8], 1 << 20),
            (0, index_end),
            "only apps that are already found: the header and the index"
        );
        // Reads that deliver a few bytes at a time give the same.
        let mut slow = Bytes::new(&shard);
        slow.most = 7;
        assert_eq!(
            read(slow, &[7, 8], &[], 1 << 20),
            (2, index_end + strings + 2 * entry)
        );
        // A read that fails after part of the shard: that part still counts.
        for (fails_at, added, delivered) in [
            (20, 0, 20),
            (SHARD_HEADER + 30, 0, SHARD_HEADER as u64 + 30),
            (data_at + 5, 0, index_end + strings + 5),
            (
                data_at + entry as usize + 5,
                1,
                index_end + strings + entry + 5,
            ),
        ] {
            let mut failing = Bytes::new(&shard);
            failing.fails_at = fails_at;
            assert_eq!(
                read(failing, &[7, 8], &[], 1 << 20),
                (added, delivered),
                "a failure at byte {fails_at}"
            );
        }
        // A file that is not as long as its header says: nothing after the
        // header is read, whichever way it differs.
        for len in [shard.len() as u64 - 1, shard.len() as u64 + 1] {
            let mut other = Bytes::new(&shard);
            other.len = len;
            assert_eq!(read(other, &[7, 8], &[], 1 << 20), (0, SHARD_HEADER as u64));
        }
        // A file cut after its length was read: the entry that is not all
        // there is left out.
        let mut cut = Bytes::new(&shard[..shard.len() - 10]);
        cut.len = shard.len() as u64;
        assert_eq!(
            read(cut, &[7, 8], &[], 1 << 20),
            (1, index_end + strings + 2 * entry - 10)
        );
        // A read that would pass what the total has left is not made.
        let needed = index_end + strings + 2 * entry;
        for (budget, added, delivered) in [
            (needed, 2, needed),
            (needed - 1, 1, needed - entry),
            (index_end + strings - 1, 0, index_end),
            (index_end - 1, 0, SHARD_HEADER as u64),
            (10, 0, 0),
        ] {
            assert_eq!(
                read(Bytes::new(&shard), &[7, 8], &[], budget),
                (added, delivered),
                "a total with {budget} bytes left"
            );
        }
    }

    #[test]
    fn an_index_entry_out_of_range_does_not_hide_a_later_one_for_its_app() {
        let game: &[(&str, &str)] = &[("type", "game"), ("clienticon", HASH_A)];
        let good = shard(&[(7, game)]);
        let size = u32_at(&good, SHARD_HEADER + 8).unwrap();
        let data_at = shard_data_at(&good);
        let mut table = Vec::new();
        common_kv(7, game, Some(&mut table));
        // The data: the entry, then zeros up to one byte over the entry limit.
        let mut data = good[data_at..].to_vec();
        data.resize(MAX_APPINFO_ENTRY as usize + 1, 0);
        let index = [
            (7, u32::MAX - 8, size),
            (7, data.len() as u32 - 4, size),
            (7, 0, MAX_APPINFO_ENTRY + 1),
            // Too short for the SHA-1 and an end marker.
            (7, 0, 0),
            (7, 0, SHARD_ENTRY_HEADER as u32),
            (7, 0, size),
            (7, 0, size),
        ];
        let mut infos = HashMap::new();
        WALKED.with(|walked| walked.borrow_mut().clear());
        read_shard(
            &Bytes::new(&raw_shard(&index, &table, &data)),
            &HashSet::from([7]),
            &mut infos,
            &mut u64::MAX.clone(),
        );
        assert_eq!(infos[&7].clienticon.as_deref(), Some(HASH_A));
        let walked: Vec<usize> = WALKED.with(|walked| walked.borrow_mut().drain(..).collect());
        assert_eq!(walked, [size as usize], "and it is parsed once");
    }

    #[test]
    fn an_entry_that_names_another_app_is_refused() {
        let seven: &[(&str, &str)] = &[("type", "game"), ("clienticon", HASH_A)];
        let eight: &[(&str, &str)] = &[("type", "DLC"), ("clienticon", HASH_B)];
        let good = shard(&[(8, eight), (7, seven)]);
        let data_at = shard_data_at(&good);
        let entry = |k: usize| {
            let at = SHARD_HEADER + k * SHARD_INDEX_ENTRY;
            (
                u32_at(&good, at + 4).unwrap(),
                u32_at(&good, at + 8).unwrap(),
            )
        };
        let ((at_8, size_8), (at_7, size_7)) = (entry(0), entry(1));
        let mut table = Vec::new();
        common_kv(8, eight, Some(&mut table));
        common_kv(7, seven, Some(&mut table));
        let read = |index: &[(u32, u32, u32)], wanted: &[u32]| {
            let mut infos = HashMap::new();
            read_shard(
                &Bytes::new(&raw_shard(index, &table, &good[data_at..])),
                &wanted.iter().copied().collect(),
                &mut infos,
                &mut u64::MAX.clone(),
            );
            let field = |appid: u32| infos.get(&appid).map(|i: &AppInfo| i.clienticon.clone());
            (field(7), field(8))
        };
        // App 7's index entry points at app 8's entry.
        assert_eq!(
            read(&[(7, at_8, size_8)], &[7]),
            (None, None),
            "app 7 gets nothing from app 8's entry"
        );
        assert_eq!(
            read(&[(8, at_8, size_8)], &[8]),
            (None, Some(Some(HASH_B.into()))),
            "which is app 8's"
        );
        assert_eq!(
            read(&[(7, at_8, size_8), (7, at_7, size_7)], &[7]),
            (Some(Some(HASH_A.into())), None),
            "and its own entry later in the shard is still used"
        );
        assert_eq!(
            entry_info(entry_of(vec![(
                "appinfo",
                Val::Obj(vec![
                    ("appid", Val::Text("eight")),
                    ("common", Val::Obj(vec![("name", Val::Text("Wrong game"))])),
                ]),
            )])),
            None,
            "a present invalid identity cannot supply another game's metadata"
        );
        // An entry without the field is the app its index entry names.
        assert_eq!(
            entry_info(entry_of(vec![(
                "appinfo",
                Val::Obj(vec![(
                    "common",
                    Val::Obj(vec![("type", Val::Text("game"))])
                )])
            )]))
            .and_then(|info| info.kind)
            .as_deref(),
            Some("game")
        );
    }

    #[test]
    fn an_entry_that_cannot_be_read_does_not_end_its_shard() {
        let game: &[(&str, &str)] = &[("type", "game"), ("clienticon", HASH_A)];
        let found = |infos: HashMap<u32, AppInfo>| {
            let mut found: Vec<u32> = infos.keys().copied().collect();
            found.sort();
            found
        };
        // The index names app 8 first; its entry is last in the data, and
        // the file is cut inside it after its length was read.
        let whole = shard(&[(7, game), (8, game)]);
        let mut reordered = whole.clone();
        let (first, second) = (SHARD_HEADER, SHARD_HEADER + SHARD_INDEX_ENTRY);
        reordered.copy_within(second..second + SHARD_INDEX_ENTRY, first);
        reordered[second..second + SHARD_INDEX_ENTRY]
            .copy_from_slice(&whole[first..first + SHARD_INDEX_ENTRY]);
        let mut cut = Bytes::new(&reordered[..reordered.len() - 10]);
        cut.len = reordered.len() as u64;
        let mut infos = HashMap::new();
        read_shard(
            &cut,
            &HashSet::from([7, 8]),
            &mut infos,
            &mut u64::MAX.clone(),
        );
        assert_eq!(found(infos), [7]);

        // App 8's entry is 4096 bytes and first in the index; the total has
        // room for app 7's small entry only.
        let small = shard(&[(7, game)]);
        let size = u32_at(&small, SHARD_HEADER + 8).unwrap();
        let mut table = Vec::new();
        common_kv(7, game, Some(&mut table));
        let mut data = vec![0; 4096];
        data.extend_from_slice(&small[shard_data_at(&small)..]);
        let shard = raw_shard(&[(8, 0, 4096), (7, 4096, size)], &table, &data);
        let mut budget = (shard.len() - data.len()) as u64 + u64::from(size) + 100;
        let mut infos = HashMap::new();
        read_shard(
            &Bytes::new(&shard),
            &HashSet::from([7, 8]),
            &mut infos,
            &mut budget,
        );
        assert_eq!(found(infos), [7]);
    }

    #[test]
    fn a_directory_or_a_fifo_with_a_shard_name_is_not_read() {
        let game: &[(&str, &str)] = &[("type", "game"), ("clienticon", HASH_A)];
        let root = Root::new();
        let dir = root.0.join("appcache/appinfo");
        fs::create_dir_all(dir.join("appinfo_00.vdf")).unwrap();
        // A FIFO with no writer: opening it for reading would block.
        rfs::mknodat(
            rfs::CWD,
            dir.join("appinfo_01.vdf"),
            FileType::Fifo,
            Mode::from_raw_mode(0o600),
            0,
        )
        .unwrap();
        root.write("appcache/appinfo/appinfo_02.vdf", shard(&[(9, game)]));
        assert_eq!(
            client_icons(&root),
            [(7, None), (8, None), (9, Some(HASH_A.into()))]
        );
        // Both are refused when opened, before any read.
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let dir = rfs::open(&dir, flags, Mode::empty()).unwrap();
        for name in ["appinfo_00.vdf", "appinfo_01.vdf"] {
            assert!(open_shard(&dir, name).is_err(), "{name}");
        }
        assert!(open_shard(&dir, "appinfo_02.vdf").is_ok());
    }

    #[test]
    fn utf16_text_in_a_shard_is_read_like_utf8() {
        let root = Root::new();
        root.manifest("", 7, "Dedicated Server");
        root.manifest("", 9, "Nine");
        root.write(
            "appcache/appinfo/appinfo_00.vdf",
            shard_of(7, entry(vec![("type", Val::Wide("Tool"))])),
        );
        root.write(
            "appcache/appinfo/appinfo_01.vdf",
            shard_of(
                9,
                entry(vec![
                    ("type", Val::Wide("game")),
                    ("clienticon", Val::Wide(HASH_A)),
                    ("icon", Val::Wide(HASH_B)),
                ]),
            ),
        );
        let ico = root.write(&format!("steam/games/{HASH_A}.ico"), b"ico");
        root.write(&format!("appcache/librarycache/9/{HASH_B}.jpg"), b"jpg");
        assert_eq!(
            list(&root.0).unwrap(),
            vec![Game {
                appid: 9,
                name: "Nine".into(),
                icon: Some(ico),
                cover: None
            }],
            "the tool is left out by its type, and the game has its .ico"
        );
        assert_eq!(
            entry_info(entry(vec![("icon", Val::Wide(HASH_B))]))
                .unwrap()
                .icon
                .as_deref(),
            Some(HASH_B)
        );
    }

    #[test]
    fn shard_values_have_the_width_of_their_type() {
        // A field after each kind of value is found only when that value's
        // bytes are passed over exactly.
        let found = Some(HASH_A.to_owned());
        for (what, value) in [
            ("an integer", Val::Four(0x02)),
            ("a float", Val::Four(0x03)),
            ("a pointer", Val::Four(0x04)),
            ("a colour", Val::Four(0x06)),
            ("a 64-bit unsigned integer", Val::Eight(0x07)),
            ("a 64-bit integer", Val::Eight(0x0a)),
            ("UTF-16 text", Val::Wide("a\u{800}b")),
            ("UTF-16 text of no characters", Val::Wide("")),
            ("an object", Val::Obj(vec![("x", Val::Text("y"))])),
            (
                "an object ended by 0x0b",
                Val::ObjEndedBy0b(vec![("x", Val::Text("y"))]),
            ),
        ] {
            let info = entry_info(entry(vec![
                ("other", value),
                ("clienticon", Val::Text(HASH_A)),
            ]));
            assert_eq!(info.and_then(|info| info.clienticon), found, "{what}");
        }
        assert_eq!(
            entry_info(entry(vec![("other", Val::Four(0x09))])),
            None,
            "an unknown type"
        );
    }

    #[test]
    fn shard_nesting_is_bounded() {
        // Closed objects, so only the depth bound can refuse the deeper one.
        let nested = |depth: usize| {
            let mut bytes = [0x00u8, 0, 0, 0, 0].repeat(depth);
            bytes.extend(std::iter::repeat_n(0x08, depth + 1));
            bytes
        };
        let walk = |bytes: &[u8]| {
            let mut found = Common::default();
            walk_shard_object(bytes, &mut 0, &[ShardKey::Other], Level::Top, 0, &mut found)
        };
        assert_eq!(walk(&nested(MAX_DEPTH)), Some(()));
        assert_eq!(walk(&nested(MAX_DEPTH + 1)), None);
    }

    #[test]
    fn only_the_first_section_and_field_of_a_name_count_in_a_shard() {
        let info = |common: Vec<(&str, Val)>| entry_info(entry(common)).unwrap();
        // A type that is not text is an absent type, also before a text one.
        assert_eq!(
            info(vec![("type", Val::Four(0x02)), ("type", Val::Text("game"))]).kind,
            None
        );
        assert_eq!(
            info(vec![
                ("type", Val::Obj(vec![("type", Val::Text("game"))])),
                ("type", Val::Text("game"))
            ])
            .kind,
            None
        );
        assert_eq!(
            info(vec![
                ("clienticon", Val::Eight(0x07)),
                ("clienticon", Val::Text(HASH_A))
            ])
            .clienticon,
            None
        );
        // Only the first `common`, in the first `appinfo`.
        let first: Vec<(&str, Val)> = vec![("type", Val::Text("game"))];
        let second: Vec<(&str, Val)> = vec![
            ("type", Val::Text("Tool")),
            ("clienticon", Val::Text(HASH_A)),
        ];
        let game = AppInfo {
            kind: Some("game".into()),
            ..AppInfo::default()
        };
        assert_eq!(
            entry_info(entry_of(vec![(
                "appinfo",
                Val::Obj(vec![
                    ("common", Val::Obj(first)),
                    ("Common", Val::Obj(second))
                ])
            )])),
            Some(game)
        );
        let first: Vec<(&str, Val)> = vec![("other", Val::Text("x"))];
        let second: Vec<(&str, Val)> =
            vec![("common", Val::Obj(vec![("type", Val::Text("game"))]))];
        assert_eq!(
            entry_info(entry_of(vec![
                ("appinfo", Val::Obj(first)),
                ("AppInfo", Val::Obj(second)),
                ("common", Val::Obj(vec![("type", Val::Text("game"))]))
            ])),
            Some(AppInfo::default()),
            "a `common` outside the first `appinfo` is not the app's"
        );
    }

    #[test]
    fn only_short_checked_text_is_kept_from_a_shard() {
        let info = |common: Vec<(&str, Val)>| entry_info(entry(common)).unwrap();
        // An icon is kept only as a hash.
        let long = format!("{HASH_A}0");
        let not_hex = "g".repeat(40);
        let wide = "\u{130}".repeat(40);
        for value in [&long, &HASH_A[1..], not_hex.as_str(), "", wide.as_str()] {
            for field in ["clienticon", "icon"] {
                let got = info(vec![(field, Val::Text(value))]);
                assert_eq!((got.clienticon, got.icon), (None, None), "{value:?}");
                let got = info(vec![(field, Val::Wide(value))]);
                assert_eq!((got.clienticon, got.icon), (None, None), "wide {value:?}");
            }
        }
        // A type is kept up to the limit; a longer one is a type that is not
        // kept, which is not the same as no type.
        let most = "t".repeat(MAX_TYPE_CHARS);
        let over = "t".repeat(MAX_TYPE_CHARS + 1);
        for wide in [false, true] {
            let text = |value| {
                if wide {
                    Val::Wide(value)
                } else {
                    Val::Text(value)
                }
            };
            assert_eq!(
                info(vec![("type", text(&most))]).kind.as_deref(),
                Some(most.as_str())
            );
            let unknown = info(vec![("type", text(&over))]);
            assert_eq!(unknown.kind.as_deref(), Some(""));
            assert!(!is_game(Some(&unknown), "Some Game"));
        }
        assert_eq!(info(vec![]).kind, None);
        assert!(is_game(Some(&info(vec![])), "Some Game"));

        // A shard whose fields fill a megabyte each with bytes that are not
        // UTF-8, beside a real one: nothing of them is kept.
        let root = Root::new();
        let huge = vec![0xff; 1024 * 1024];
        root.write(
            "appcache/appinfo/appinfo_00.vdf",
            shard_of(
                7,
                entry(vec![
                    ("type", Val::TextBytes(huge.clone())),
                    ("clienticon", Val::TextBytes(huge.clone())),
                    ("icon", Val::TextBytes(huge)),
                ]),
            ),
        );
        let game: &[(&str, &str)] = &[("type", "game"), ("clienticon", HASH_A)];
        root.write("appcache/appinfo/appinfo_01.vdf", shard(&[(9, game)]));
        let infos = app_infos(&root.0, &HashSet::from([7, 9]));
        assert_eq!(
            infos.get(&7),
            Some(&AppInfo {
                name: None,
                kind: Some(String::new()),
                clienticon: None,
                icon: None
            })
        );
        assert_eq!(infos[&9].clienticon.as_deref(), Some(HASH_A));
    }

    #[test]
    fn art_file_names_from_appinfo_must_be_hashes() {
        // appinfo.vdf names an icon by its hash. Anything else, such as a
        // path, must never become a file name.
        let root = Root::new();
        root.manifest("", 7, "Game");
        // Both art fields: clienticon (an .ico) and icon (a .jpg).
        let outside = root.write("outside.ico", b"ico");
        root.write("outside.jpg", b"jpg");
        let named = outside.with_extension("");
        let named = named.to_str().unwrap();
        let fields: &[(&str, &str)] = &[("type", "game"), ("clienticon", named), ("icon", named)];
        root.write("appcache/appinfo.vdf", appinfo(APPINFO_V28, &[(7, fields)]));
        let games = list(&root.0).unwrap();
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].icon, None);
    }
}
