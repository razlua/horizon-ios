//! Importing a resource pack into the packs folder from a link the player pasted, or from a file
//! they picked on the phone (the pack screen's Import tab).
//!
//! Links: catbox, MediaFire, Dropbox, Google Drive, Discord, GitHub, pixeldrain, a Modrinth
//! page, or any link straight to a `.zip`. Sites that only hand their files to a web browser
//! (gofile, MEGA, CurseForge, Planet Minecraft) are named as such: the player downloads the pack
//! in Safari and picks the file instead. Nothing here gets around a site's own checks.
//!
//! What lands is checked first: a web page, a `.rar`, a Bedrock pack or a zip without a
//! `pack.mcmeta` is refused with the reason, and a pack zipped one folder too deep (a common
//! slip when zipping a folder again) is moved up so it loads. The work runs on a worker; the
//! screen polls, as the browser's does.
use crate::pack_browser::{self, AGENT, MAX_PACK_BYTES, urlencode};
use std::{
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, channel},
};

/// Where a link leads, once read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    /// Fetched as it is.
    Direct(String),
    /// A MediaFire file page: its download button's link is read off it.
    MediaFire(String),
    /// A Modrinth project (slug or id): its newest version for this game, else its newest.
    Modrinth(String),
}

/// Why an import didn't happen: a translation key (`horizon.pack.import.error.*`) and the
/// detail its `%s` takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub key: &'static str,
    pub detail: String,
}

fn fail(key: &'static str, detail: impl Into<String>) -> Failure {
    Failure {
        key,
        detail: detail.into(),
    }
}

const NO_LINK: &str = "horizon.pack.import.error.noLink";
const BROWSER_ONLY: &str = "horizon.pack.import.error.browserOnly";
const FOLDER: &str = "horizon.pack.import.error.folder";
const NO_FILE: &str = "horizon.pack.import.error.noFile";
const NOT_RESOURCE_PACK: &str = "horizon.pack.import.error.notResourcePack";
const MEDIAFIRE: &str = "horizon.pack.import.error.mediafire";
const FLAGGED: &str = "horizon.pack.import.error.flagged";
const NETWORK: &str = "horizon.pack.import.error.network";
const GONE: &str = "horizon.pack.import.error.gone";
const TOO_BIG: &str = "horizon.pack.import.error.tooBig";
const PAGE: &str = "horizon.pack.import.error.page";
const ARCHIVE: &str = "horizon.pack.import.error.archive";
const NOT_ZIP: &str = "horizon.pack.import.error.notZip";
const DAMAGED: &str = "horizon.pack.import.error.damaged";
const BEDROCK: &str = "horizon.pack.import.error.bedrock";
const NO_META: &str = "horizon.pack.import.error.noMeta";
const SEVERAL: &str = "horizon.pack.import.error.several";
const WRITE: &str = "horizon.pack.import.error.write";
const READ: &str = "horizon.pack.import.error.read";
const CHECKSUM: &str = "horizon.pack.import.error.checksum";

/// The first web address in `text` (a whole pasted message will do), without the punctuation a
/// sentence puts after it. A bare `files.catbox.moe/…` gets its `https://`.
pub fn find_url(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let start = [lower.find("https://"), lower.find("http://")]
        .into_iter()
        .flatten()
        .min();
    let rest = match start {
        Some(at) => text[at..].to_owned(),
        None => {
            let word = text.split_whitespace().find(|w| {
                let host = w.split('/').next().unwrap_or_default();
                host.contains('.') && !host.starts_with('.') && !host.ends_with('.')
            })?;
            format!("https://{word}")
        }
    };
    let end = rest
        .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`'))
        .unwrap_or(rest.len());
    let url = rest[..end].trim_end_matches(['.', ',', ')', ']', '}', '!', '?', ';', ':']);
    url.contains("://").then(|| url.to_owned())
}

/// A web address's host (lower case, without `www.`, a port or a login) and the rest: its
/// path with the query.
fn parts(url: &str) -> Option<(String, String)> {
    let rest = url.split_once("://")?.1;
    let cut = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = rest[..cut].rsplit('@').next()?.split(':').next()?;
    let host = host.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_owned();
    (!host.is_empty()).then(|| (host, rest[cut..].to_owned()))
}

/// The value of `key` in the query of `path` (as [`parts`] gives it).
fn param(path: &str, key: &str) -> Option<String> {
    let query = path.split_once('?')?.1.split('#').next()?;
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| percent_decode(v))
}

/// `url` with `key=value` in its query, in place of any value it had (and without a fragment).
fn with_param(url: &str, key: &str, value: &str) -> String {
    let base = url.split('#').next().unwrap_or(url);
    let (path, query) = base.split_once('?').unwrap_or((base, ""));
    let mut pairs: Vec<&str> = query
        .split('&')
        .filter(|p| !p.is_empty() && p.split('=').next() != Some(key))
        .collect();
    let added = format!("{key}={value}");
    pairs.push(&added);
    format!("{path}?{}", pairs.join("&"))
}

/// `%XX` escapes (and nothing else) decoded; bytes that aren't UTF-8 are replaced.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = text.get(i + 1..i + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What a pasted link leads to, or why it can't be used.
pub fn link_of(text: &str) -> Result<Link, Failure> {
    let url = find_url(text).ok_or_else(|| fail(NO_LINK, ""))?;
    // Downloads are HTTPS only; every host here serves it.
    let url = match url.strip_prefix("http://") {
        Some(rest) => format!("https://{rest}"),
        None => url,
    };
    let (host, path) = parts(&url).ok_or_else(|| fail(NO_LINK, ""))?;
    let route = path.split(['?', '#']).next().unwrap_or_default();
    let segments: Vec<&str> = route.split('/').filter(|s| !s.is_empty()).collect();
    let on = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
    if on("gofile.io") {
        return Err(fail(BROWSER_ONLY, "gofile"));
    }
    if on("mega.nz") || on("mega.io") || on("mega.co.nz") {
        return Err(fail(BROWSER_ONLY, "MEGA"));
    }
    if on("curseforge.com") || (on("forgecdn.net") && !segments.iter().any(|s| s.contains('.'))) {
        return Err(fail(BROWSER_ONLY, "CurseForge"));
    }
    if on("planetminecraft.com") {
        return Err(fail(BROWSER_ONLY, "Planet Minecraft"));
    }
    if on("mediafire.com") && !host.starts_with("download") {
        if segments.first() == Some(&"folder") {
            return Err(fail(FOLDER, "MediaFire"));
        }
        return Ok(Link::MediaFire(url));
    }
    if host == "drive.google.com" || host == "docs.google.com" {
        if segments.contains(&"folders") {
            return Err(fail(FOLDER, "Google Drive"));
        }
        let id = match segments.as_slice() {
            ["file", "d", id, ..] => Some((*id).to_owned()),
            _ => param(&path, "id"),
        }
        .ok_or_else(|| fail(NO_FILE, "Google Drive"))?;
        return Ok(Link::Direct(format!(
            "https://drive.usercontent.google.com/download?id={}&export=download&confirm=t",
            urlencode(&id)
        )));
    }
    if host == "dropbox.com" {
        return Ok(Link::Direct(with_param(&url, "dl", "1")));
    }
    if host == "catbox.moe" && segments.first() == Some(&"c") {
        return Err(fail(FOLDER, "catbox"));
    }
    if host == "pixeldrain.com" {
        return match segments.as_slice() {
            ["u", id, ..] => Ok(Link::Direct(format!(
                "https://pixeldrain.com/api/file/{}?download",
                urlencode(id)
            ))),
            ["l", ..] => Err(fail(FOLDER, "pixeldrain")),
            _ => Ok(Link::Direct(url)),
        };
    }
    if host == "github.com" {
        return Ok(Link::Direct(match segments.as_slice() {
            [owner, repo, "blob", rest @ ..] if !rest.is_empty() => {
                format!("https://github.com/{owner}/{repo}/raw/{}", rest.join("/"))
            }
            // A repository's page: the whole repository, its pack moved up out of the folder
            // GitHub zips it in.
            [owner, repo] => format!("https://github.com/{owner}/{repo}/archive/HEAD.zip"),
            _ => url,
        }));
    }
    if host == "modrinth.com" {
        return match segments.as_slice() {
            [kind, slug, ..] if matches!(*kind, "resourcepack" | "project") => {
                Ok(Link::Modrinth((*slug).to_owned()))
            }
            [kind, ..]
                if matches!(
                    *kind,
                    "mod" | "plugin" | "datapack" | "shader" | "modpack" | "server"
                ) =>
            {
                Err(fail(NOT_RESOURCE_PACK, *kind))
            }
            _ => Ok(Link::Direct(url)),
        };
    }
    Ok(Link::Direct(url))
}

/// The download button's address on a MediaFire file page: a link to one of its download
/// servers (`download….mediafire.com`), as the page's own HTML gives it.
pub fn mediafire_link_in(html: &str) -> Option<String> {
    let mut rest = html;
    while let Some(at) = rest.find("https://download") {
        let tail = &rest[at..];
        let end = tail
            .find(['"', '\'', '<', '>', ' ', '\n'])
            .unwrap_or(tail.len());
        let link = &tail[..end];
        if parts(link).is_some_and(|(host, _)| host.ends_with(".mediafire.com")) {
            return Some(link.replace("&amp;", "&"));
        }
        rest = &tail[end.max(1)..];
    }
    None
}

/// Whether a MediaFire file page is its malware warning (a file security vendors or Google Safe
/// Browsing flagged), which has no download link until the warning is accepted. It isn't.
pub fn mediafire_flagged(html: &str) -> bool {
    html.contains("class=\"MalwareAdvisory\"")
}

/// The file name in a `Content-Disposition` header: `filename*` (percent-encoded UTF-8) before
/// a plain `filename`.
pub fn disposition_name(header: &str) -> Option<String> {
    let mut plain = None;
    for part in header.split(';') {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        match key.trim().to_ascii_lowercase().as_str() {
            "filename*" => {
                let encoded = value.split_once("''").map_or(value, |(_, e)| e);
                let name = percent_decode(encoded);
                if !name.is_empty() {
                    return Some(name);
                }
            }
            "filename" if !value.is_empty() => plain = Some(value.to_owned()),
            _ => {}
        }
    }
    plain
}

/// The last part of an address's path, when it looks like a file name (it has a dot).
fn url_file_name(url: &str) -> Option<String> {
    let (_, path) = parts(url)?;
    let route = path.split(['?', '#']).next()?;
    let last = percent_decode(route.rsplit('/').find(|s| !s.is_empty())?);
    last.contains('.').then_some(last)
}

/// What a download's first bytes say it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Zip,
    Html,
    Rar,
    SevenZip,
    Other,
}

fn sniff(body: &[u8]) -> Kind {
    if body.starts_with(b"PK\x03\x04") || body.starts_with(b"PK\x05\x06") {
        return Kind::Zip;
    }
    if body.starts_with(b"Rar!") {
        return Kind::Rar;
    }
    if body.starts_with(b"7z\xBC\xAF\x27\x1C") {
        return Kind::SevenZip;
    }
    let text = body.trim_ascii_start();
    let head = text[..text.len().min(15)].to_ascii_lowercase();
    if [&b"<!doctype"[..], b"<html", b"<head"]
        .iter()
        .any(|tag| head.starts_with(tag))
    {
        return Kind::Html;
    }
    Kind::Other
}

/// A pack's zip as it should land: as it came when `pack.mcmeta` is at its top, or rewritten
/// with the one folder holding it moved up (the folder's name comes back for the file name).
/// The entries are copied as they are, not packed again.
fn pack_root(body: Vec<u8>) -> Result<(Vec<u8>, Option<String>), Failure> {
    let mut archive =
        ::zip::ZipArchive::new(Cursor::new(&body[..])).map_err(|e| fail(DAMAGED, e.to_string()))?;
    let names: Vec<String> = archive
        .file_names()
        .filter_map(Result::ok)
        .map(|n| n.replace('\\', "/"))
        .collect();
    if names.iter().any(|n| n == "pack.mcmeta") {
        return Ok((body, None));
    }
    // macOS adds `__MACOSX/` copies of every file when it zips: never the pack.
    let metas: Vec<&str> = names
        .iter()
        .filter(|n| !n.starts_with("__MACOSX/"))
        .filter_map(|n| n.strip_suffix("/pack.mcmeta"))
        .collect();
    let folder = match metas.as_slice() {
        [folder] => (*folder).to_owned(),
        [] => {
            let bedrock = names.iter().any(|n| {
                n.rsplit('/').next() == Some("manifest.json") && n.matches('/').count() <= 1
            });
            return Err(fail(if bedrock { BEDROCK } else { NO_META }, ""));
        }
        several => return Err(fail(SEVERAL, several.len().to_string())),
    };
    let prefix = format!("{folder}/");
    let mut out = ::zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        let file = archive
            .by_index_raw(i)
            .map_err(|e| fail(DAMAGED, e.to_string()))?;
        let name = file
            .name()
            .map_err(|e| fail(DAMAGED, e.to_string()))?
            .replace('\\', "/");
        let Some(rest) = name.strip_prefix(&prefix) else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        let rest = rest.to_owned();
        out.raw_copy_file_rename(file, rest)
            .map_err(|e| fail(DAMAGED, e.to_string()))?;
    }
    let fixed = out
        .finish()
        .map_err(|e| fail(DAMAGED, e.to_string()))?
        .into_inner();
    let name = folder.rsplit('/').next().unwrap_or(&folder).to_owned();
    Ok((fixed, Some(name)))
}

/// Checks what came and writes it into `dir`: the file name it got there.
fn finish(body: Vec<u8>, name: Option<String>, dir: &Path) -> Result<String, Failure> {
    match sniff(&body) {
        Kind::Zip => {}
        Kind::Html => return Err(fail(PAGE, "")),
        Kind::Rar => return Err(fail(ARCHIVE, ".rar")),
        Kind::SevenZip => return Err(fail(ARCHIVE, ".7z")),
        Kind::Other => return Err(fail(NOT_ZIP, "")),
    }
    let (body, folder) = pack_root(body)?;
    // The server's name for it, else the folder the pack was in; a name like `download` says
    // nothing (the browser's `safe_file_name` adds the `.zip`).
    let name = name
        .filter(|n| {
            let stem = n.rsplit_once('.').map_or(n.as_str(), |(s, _)| s);
            !stem.is_empty() && !matches!(stem, "download" | "file" | "uc")
        })
        // The pack list only takes a `.zip` in small letters (as vanilla's does).
        .map(|n| match n.rsplit_once('.') {
            Some((stem, _)) => format!("{stem}.zip"),
            None => n,
        })
        .or(folder)
        .unwrap_or_else(|| "pack".to_owned());
    pack_browser::write_pack(dir, &pack_browser::safe_file_name(&name), &body)
        .map_err(|e| fail(WRITE, e))
}

/// Fetches `url`: its body, and the file name the server gave or the address shows. `progress`
/// hears the bytes so far and the total, when the server says it.
fn fetch(
    url: &str,
    progress: &dyn Fn(u64, Option<u64>),
) -> Result<(Vec<u8>, Option<String>), Failure> {
    pack_browser::https_only(url).map_err(|e| fail(NETWORK, e))?;
    let response = ureq::get(url)
        .set("User-Agent", AGENT)
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(404 | 410, _) => fail(GONE, ""),
            ureq::Error::Status(code, _) => fail(NETWORK, format!("HTTP {code}")),
            other => fail(NETWORK, other.to_string()),
        })?;
    let total = response
        .header("Content-Length")
        .and_then(|v| v.trim().parse::<u64>().ok());
    if total.is_some_and(|t| t > MAX_PACK_BYTES as u64) {
        return Err(fail(TOO_BIG, ""));
    }
    let name = response
        .header("Content-Disposition")
        .and_then(disposition_name)
        .or_else(|| url_file_name(response.get_url()));
    let mut reader = response.into_reader().take(MAX_PACK_BYTES as u64 + 1);
    let mut body = Vec::with_capacity(total.unwrap_or(0).min(64 << 20) as usize);
    let mut chunk = vec![0; 64 * 1024];
    let mut told = 0;
    loop {
        let n = reader
            .read(&mut chunk)
            .map_err(|e| fail(NETWORK, e.to_string()))?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
        if body.len() - told >= 256 * 1024 {
            told = body.len();
            progress(told as u64, total);
        }
    }
    if body.len() > MAX_PACK_BYTES {
        return Err(fail(TOO_BIG, ""));
    }
    progress(body.len() as u64, total);
    Ok((body, name))
}

/// The whole import of a link, on the worker: the file name the pack got in `dir`.
fn import_link(
    link: Link,
    dir: &Path,
    game_version: &str,
    progress: &dyn Fn(u64, Option<u64>),
) -> Result<String, Failure> {
    match link {
        Link::Direct(url) => {
            let (body, name) = fetch(&url, progress)?;
            finish(body, name, dir)
        }
        Link::MediaFire(page) => {
            let html = pack_browser::get_text(&page).map_err(|e| fail(NETWORK, e))?;
            let url = mediafire_link_in(&html).ok_or_else(|| {
                fail(if mediafire_flagged(&html) { FLAGGED } else { MEDIAFIRE }, "")
            })?;
            let (body, name) = fetch(&url, progress)?;
            finish(body, name, dir)
        }
        Link::Modrinth(project) => {
            let lists = [
                pack_browser::versions_url(&project, game_version),
                pack_browser::all_versions_url(&project),
            ];
            let (url, name, sha1) =
                pack_browser::newest_file(&lists).map_err(|e| fail(NETWORK, e))?;
            let (body, _) = fetch(&url, progress)?;
            if let Some(expected) = sha1
                && !pack_browser::sha1_hex(&body).eq_ignore_ascii_case(&expected)
            {
                return Err(fail(CHECKSUM, ""));
            }
            finish(body, Some(name), dir)
        }
    }
}

/// A picked file, on the worker: read, checked and written into `dir` as a link's download is.
fn import_file(path: &Path, dir: &Path) -> Result<String, Failure> {
    let size = std::fs::metadata(path)
        .map_err(|e| fail(READ, e.to_string()))?
        .len();
    if size > MAX_PACK_BYTES as u64 {
        return Err(fail(TOO_BIG, ""));
    }
    let body = std::fs::read(path).map_err(|e| fail(READ, e.to_string()))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned());
    finish(body, name, dir)
}

/// Where the Import tab's work is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Idle,
    /// Bytes so far, and the total when the server said it.
    Working { got: u64, total: Option<u64> },
    /// The pack landed in the packs folder under this file name.
    Added(String),
    Failed(Failure),
}

/// What the worker sends back.
#[derive(Debug)]
pub enum Message {
    Progress(u64, Option<u64>),
    Added(String),
    Failed(Failure),
}

/// The Import tab's worker and what it last did, owned by the pack screen.
pub struct Importer {
    pub state: State,
    sender: Sender<Message>,
    receiver: Receiver<Message>,
}

impl std::fmt::Debug for Importer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Importer")
            .field("state", &self.state)
            .finish()
    }
}

impl Clone for Importer {
    /// As the browser's: a clone (the screen drawn) carries the state, with its own channel.
    fn clone(&self) -> Self {
        let (sender, receiver) = channel();
        Self {
            state: self.state.clone(),
            sender,
            receiver,
        }
    }
}

impl Default for Importer {
    fn default() -> Self {
        Self::new()
    }
}

impl Importer {
    pub fn new() -> Self {
        let (sender, receiver) = channel();
        Self {
            state: State::Idle,
            sender,
            receiver,
        }
    }

    pub fn busy(&self) -> bool {
        matches!(self.state, State::Working { .. })
    }

    /// Imports the pack `text` links to (a whole pasted message will do) into `dir`.
    pub fn start_link(&mut self, text: &str, dir: &Path, game_version: &str) {
        if self.busy() {
            return;
        }
        let link = match link_of(text) {
            Ok(link) => link,
            Err(failure) => {
                self.state = State::Failed(failure);
                return;
            }
        };
        self.state = State::Working {
            got: 0,
            total: None,
        };
        let (dir, version, sender) = (dir.to_path_buf(), game_version.to_owned(), self.sender.clone());
        pack_browser::spawn("pack-import-link", move || {
            let told = sender.clone();
            let progress = move |got, total| {
                let _ = told.send(Message::Progress(got, total));
            };
            let message = match import_link(link, &dir, &version, &progress) {
                Ok(file) => Message::Added(file),
                Err(failure) => Message::Failed(failure),
            };
            let _ = sender.send(message);
        });
    }

    /// Imports files picked on the phone into `dir`, one after another. Each one picked as a
    /// copy (in the app's temporary folder) is removed once read.
    pub fn start_files(&mut self, files: Vec<PathBuf>, dir: &Path) {
        if self.busy() || files.is_empty() {
            return;
        }
        self.state = State::Working {
            got: 0,
            total: None,
        };
        let (dir, sender) = (dir.to_path_buf(), self.sender.clone());
        pack_browser::spawn("pack-import-file", move || {
            let temporary = std::env::temp_dir();
            // Each one is reported as it lands, so each pack that made it is switched on.
            for file in &files {
                let result = import_file(file, &dir);
                if file.starts_with(&temporary) {
                    let _ = std::fs::remove_file(file);
                }
                let _ = sender.send(match result {
                    Ok(name) => Message::Added(name),
                    Err(failure) => Message::Failed(failure),
                });
            }
        });
    }

    /// The next thing the worker sent, applied to the state; `None` when nothing came. The
    /// caller refreshes its pack list on a [`Message::Added`].
    pub fn poll(&mut self) -> Option<Message> {
        let message = self.receiver.try_recv().ok()?;
        match &message {
            Message::Progress(got, total) => {
                if self.busy() {
                    self.state = State::Working {
                        got: *got,
                        total: *total,
                    };
                }
            }
            Message::Added(file) => self.state = State::Added(file.clone()),
            Message::Failed(failure) => self.state = State::Failed(failure.clone()),
        }
        Some(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = ::zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, body) in files {
            if name.ends_with('/') {
                zip.add_directory(*name, ::zip::write::SimpleFileOptions::default())
                    .unwrap();
                continue;
            }
            zip.start_file(*name, ::zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn names_in(body: &[u8]) -> Vec<String> {
        let archive = ::zip::ZipArchive::new(Cursor::new(body)).unwrap();
        let mut names: Vec<String> = archive.file_names().map(|n| n.unwrap().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_link_is_found_in_a_whole_message() {
        assert_eq!(
            find_url("try this pack https://files.catbox.moe/ab12cd.zip, it's good").as_deref(),
            Some("https://files.catbox.moe/ab12cd.zip")
        );
        assert_eq!(
            find_url("(https://example.com/p.zip)").as_deref(),
            Some("https://example.com/p.zip")
        );
        assert_eq!(
            find_url("files.catbox.moe/ab12cd.zip").as_deref(),
            Some("https://files.catbox.moe/ab12cd.zip")
        );
        assert_eq!(find_url("no link here"), None);
        assert_eq!(find_url(""), None);
    }

    #[test]
    fn hosts_lead_where_their_files_are() {
        let direct = |text: &str| match link_of(text) {
            Ok(Link::Direct(url)) => url,
            other => panic!("{text}: {other:?}"),
        };
        // catbox and Discord links are the file already; http is asked as https.
        assert_eq!(
            direct("http://files.catbox.moe/ab12cd.zip"),
            "https://files.catbox.moe/ab12cd.zip"
        );
        assert_eq!(
            direct("https://cdn.discordapp.com/attachments/1/2/Pack.zip?ex=1&is=2&hm=3"),
            "https://cdn.discordapp.com/attachments/1/2/Pack.zip?ex=1&is=2&hm=3"
        );
        // Google Drive's share page becomes its download.
        assert_eq!(
            direct("https://drive.google.com/file/d/1AbC-dEf_9/view?usp=sharing"),
            "https://drive.usercontent.google.com/download?id=1AbC-dEf_9&export=download&confirm=t"
        );
        assert_eq!(
            direct("https://drive.google.com/open?id=XYZ"),
            "https://drive.usercontent.google.com/download?id=XYZ&export=download&confirm=t"
        );
        // Dropbox: dl=1 in place of dl=0, the rest of the query kept.
        assert_eq!(
            direct("https://www.dropbox.com/scl/fi/abc/Pack.zip?rlkey=k1&dl=0"),
            "https://www.dropbox.com/scl/fi/abc/Pack.zip?rlkey=k1&dl=1"
        );
        assert_eq!(
            direct("https://www.dropbox.com/s/abc/Pack.zip"),
            "https://www.dropbox.com/s/abc/Pack.zip?dl=1"
        );
        assert_eq!(
            direct("https://pixeldrain.com/u/aBcD12"),
            "https://pixeldrain.com/api/file/aBcD12?download"
        );
        assert_eq!(
            direct("https://github.com/someone/pack/blob/main/Pack.zip"),
            "https://github.com/someone/pack/raw/main/Pack.zip"
        );
        assert_eq!(
            direct("https://github.com/someone/pack"),
            "https://github.com/someone/pack/archive/HEAD.zip"
        );
        assert_eq!(
            link_of("https://www.mediafire.com/file/abc123/Pack.zip/file"),
            Ok(Link::MediaFire(
                "https://www.mediafire.com/file/abc123/Pack.zip/file".into()
            ))
        );
        assert_eq!(
            link_of("https://modrinth.com/resourcepack/faithful-32x"),
            Ok(Link::Modrinth("faithful-32x".into()))
        );
    }

    #[test]
    fn links_that_cannot_work_say_why() {
        let key = |text: &str| link_of(text).unwrap_err();
        assert_eq!(key("https://gofile.io/d/AbCdEf"), fail(BROWSER_ONLY, "gofile"));
        assert_eq!(key("https://mega.nz/file/x#y"), fail(BROWSER_ONLY, "MEGA"));
        assert_eq!(
            key("https://www.curseforge.com/minecraft/texture-packs/x"),
            fail(BROWSER_ONLY, "CurseForge")
        );
        assert_eq!(key("https://catbox.moe/c/abc123"), fail(FOLDER, "catbox"));
        assert_eq!(
            key("https://drive.google.com/drive/folders/abc"),
            fail(FOLDER, "Google Drive")
        );
        assert_eq!(
            key("https://www.mediafire.com/folder/abc/stuff"),
            fail(FOLDER, "MediaFire")
        );
        assert_eq!(key("https://modrinth.com/mod/sodium"), fail(NOT_RESOURCE_PACK, "mod"));
        assert_eq!(key("hello"), fail(NO_LINK, ""));
    }

    #[test]
    fn mediafire_pages_give_their_download_link() {
        let page = r#"<a class="input popsok" aria-label="Download file"
            href="https://download2390.mediafire.com/abc/def/Pack+v2.zip?a=1&amp;b=2" id="downloadButton">
            Download (12.3MB)</a><a href="https://download.example.com/x.zip">"#;
        assert_eq!(
            mediafire_link_in(page).as_deref(),
            Some("https://download2390.mediafire.com/abc/def/Pack+v2.zip?a=1&b=2")
        );
        assert_eq!(mediafire_link_in("<html>captcha</html>"), None);
        assert!(!mediafire_flagged(page));
        // A flagged file's page: a warning and a button that needs it accepted, no link.
        let flagged = r#"<div class="MalwareAdvisory"><div class="MalwareAdvisory-body">
            Malware Detected</div><button type="button" id="deferredDownloadButton"
            class="MalwareAdvisory-button" disabled>Download Anyway</button></div>"#;
        assert_eq!(mediafire_link_in(flagged), None);
        assert!(mediafire_flagged(flagged));
    }

    #[test]
    fn a_servers_file_name_is_read() {
        assert_eq!(
            disposition_name(r#"attachment; filename="My Pack.zip""#).as_deref(),
            Some("My Pack.zip")
        );
        assert_eq!(
            disposition_name("attachment; filename=\"x.zip\"; filename*=UTF-8''P%C3%A4ck.zip")
                .as_deref(),
            Some("Päck.zip")
        );
        assert_eq!(disposition_name("inline"), None);
        assert_eq!(
            url_file_name("https://files.catbox.moe/ab12cd.zip?x=1").as_deref(),
            Some("ab12cd.zip")
        );
        assert_eq!(
            url_file_name("https://e.com/My%20Pack.zip").as_deref(),
            Some("My Pack.zip")
        );
        assert_eq!(url_file_name("https://e.com/download"), None);
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("horizon-import-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_good_pack_lands_as_it_came() {
        let dir = temp_dir("good");
        let body = zip_of(&[("pack.mcmeta", "{}"), ("assets/minecraft/x.txt", "x")]);
        let file = finish(body.clone(), Some("Cool Pack.zip".into()), &dir).unwrap();
        assert_eq!(file, "Cool Pack.zip");
        assert_eq!(std::fs::read(dir.join(&file)).unwrap(), body);
        // The same name again is numbered, never replaced.
        assert_eq!(
            finish(body, Some("Cool Pack.zip".into()), &dir).unwrap(),
            "Cool Pack (2).zip"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pack_one_folder_too_deep_is_moved_up() {
        let dir = temp_dir("nested");
        let body = zip_of(&[
            ("Cool Pack/", ""),
            ("Cool Pack/pack.mcmeta", "{}"),
            ("Cool Pack/pack.png", "png"),
            ("Cool Pack/assets/minecraft/x.txt", "x"),
            ("__MACOSX/Cool Pack/._pack.mcmeta", "junk"),
        ]);
        // No name from the server ("download" says nothing): the folder's.
        let file = finish(body, Some("download".into()), &dir).unwrap();
        assert_eq!(file, "Cool Pack.zip");
        let fixed = std::fs::read(dir.join(&file)).unwrap();
        assert_eq!(
            names_in(&fixed),
            ["assets/minecraft/x.txt", "pack.mcmeta", "pack.png"]
        );
        let mut archive = ::zip::ZipArchive::new(Cursor::new(&fixed[..])).unwrap();
        let mut text = String::new();
        archive
            .by_name("assets/minecraft/x.txt")
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "x");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_is_not_a_java_pack_is_refused_with_the_reason() {
        let dir = temp_dir("refused");
        let key = |body: Vec<u8>| finish(body, Some("x.zip".into()), &dir).unwrap_err().key;
        assert_eq!(key(b"<!DOCTYPE html><html>".to_vec()), PAGE);
        assert_eq!(key(b"  <html><body>".to_vec()), PAGE);
        assert_eq!(key(b"Rar!\x1a\x07\x00".to_vec()), ARCHIVE);
        assert_eq!(key(b"hello".to_vec()), NOT_ZIP);
        assert_eq!(key(b"PK\x03\x04broken".to_vec()), DAMAGED);
        assert_eq!(key(zip_of(&[("manifest.json", "{}")])), BEDROCK);
        assert_eq!(key(zip_of(&[("readme.txt", "hi")])), NO_META);
        assert_eq!(
            key(zip_of(&[("A/pack.mcmeta", "{}"), ("B/pack.mcmeta", "{}")])),
            SEVERAL
        );
        // Nothing was written for any of them.
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_picked_file_keeps_its_name_and_a_strange_ending_becomes_zip() {
        let dir = temp_dir("picked");
        let source = temp_dir("picked-source").join("Their Pack.ZIP");
        std::fs::write(&source, zip_of(&[("pack.mcmeta", "{}")])).unwrap();
        assert_eq!(import_file(&source, &dir).unwrap(), "Their Pack.zip");
        let other = source.with_file_name("pack.bin");
        std::fs::write(&other, zip_of(&[("pack.mcmeta", "{}")])).unwrap();
        assert_eq!(import_file(&other, &dir).unwrap(), "pack.zip");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(source.parent().unwrap());
    }

    #[test]
    fn the_importer_reports_a_bad_link_at_once() {
        let mut importer = Importer::new();
        importer.start_link("https://gofile.io/d/x", Path::new("."), "26.3");
        assert_eq!(importer.state, State::Failed(fail(BROWSER_ONLY, "gofile")));
        assert!(!importer.busy());
    }
}
