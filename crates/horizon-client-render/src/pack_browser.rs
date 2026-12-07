//! Browsing Modrinth for resource packs from the Select Resource Packs
//! screen, so a pack can be added without leaving the game.
//!
//! The launcher has its own browser (`launcher/src/browser/`), but the
//! launcher is a separate workspace: nothing there is reachable from the
//! game, so this is the small client the screen needs. Search and download
//! both run on a worker thread and report back over a channel; the screen
//! only ever polls.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, channel},
};

/// Modrinth asks every client to name itself.
pub(crate) const AGENT: &str = concat!(
    "horizon-rust/horizon/",
    env!("CARGO_PKG_VERSION"),
    " (in-game resource pack browser)"
);
const API: &str = "https://api.modrinth.com/v2";
/// Hits one page asks for. More pages follow as the list is scrolled; Modrinth's own cap is
/// 100.
pub const LIMIT: usize = 20;

/// One search hit, as much of it as the list draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub id: String,
    pub title: String,
    pub author: String,
    pub description: String,
    pub downloads: u64,
    /// Modrinth's icon for the project, empty when it has none.
    pub icon_url: String,
}

/// One page of a search: its hits, and how many the search found in all.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    pub hits: Vec<Hit>,
    pub total: u64,
}

/// What the worker sends back.
#[derive(Debug)]
pub enum Message {
    /// Search number `search` found these hits from `offset` on: the first page replaces the
    /// list, a later one adds to it.
    Page {
        search: u64,
        offset: usize,
        page: Page,
    },
    /// Search number `search` failed: a technical reason in English, shown inside
    /// `horizon.pack.addFailed`.
    SearchFailed { search: u64, reason: String },
    /// A project's icon, as the PNG bytes Modrinth served.
    Icon(String, Vec<u8>),
    /// Project `project` landed in the packs folder under the file name `file`.
    Downloaded { project: String, file: String },
    /// Installing project `project` failed, for this reason (in English).
    DownloadFailed { project: String, reason: String },
}

/// The filters the sidebar offers: the label's translation key, and the
/// Modrinth facet it adds. Facets of one group are OR-ed, groups AND-ed, so
/// each group is its own inner list.
pub const FILTERS: [(&str, &str, &str); 6] = [
    ("horizon.pack.filter.realistic", "categories", "realistic"),
    ("horizon.pack.filter.simplistic", "categories", "simplistic"),
    (
        "horizon.pack.filter.vanillaLike",
        "categories",
        "vanilla-like",
    ),
    ("horizon.pack.filter.x16", "resolutions", "16x"),
    ("horizon.pack.filter.x32", "resolutions", "32x"),
    ("horizon.pack.filter.x64", "resolutions", "64x"),
];

/// The search URL for `query` with the chosen filters (indices into
/// [`FILTERS`]), restricted to resource packs, from hit `offset` on. An empty
/// query is Modrinth's own browse (its default ordering).
pub fn search_url(query: &str, chosen: &BTreeSet<usize>, offset: usize) -> String {
    // One inner list per group: within a group Modrinth ORs, between groups
    // it ANDs, so picking 16x and 32x widens rather than excluding both.
    let mut groups: Vec<(&str, Vec<String>)> = Vec::new();
    for i in chosen.iter().filter(|i| **i < FILTERS.len()) {
        let (_, group, value) = FILTERS[*i];
        let term = format!("\"{group}:{value}\"");
        match groups.iter_mut().find(|(g, _)| *g == group) {
            Some((_, terms)) => terms.push(term),
            None => groups.push((group, vec![term])),
        }
    }
    let mut facets = String::from("[[\"project_type:resourcepack\"]]");
    if !groups.is_empty() {
        let extra: Vec<String> = groups
            .iter()
            .map(|(_, terms)| format!("[{}]", terms.join(",")))
            .collect();
        facets = format!("[[\"project_type:resourcepack\"],{}]", extra.join(","));
    }
    format!(
        "{API}/search?limit={LIMIT}&offset={offset}&index=relevance&facets={}&query={}",
        urlencode(&facets),
        urlencode(query.trim())
    )
}

/// The versions of `project` that name this game version, newest first as
/// Modrinth returns them.
pub fn versions_url(project: &str, game_version: &str) -> String {
    format!(
        "{API}/project/{}/version?game_versions={}",
        urlencode(project),
        urlencode(&format!("[\"{game_version}\"]"))
    )
}

/// Every version of `project`, newest first: the fallback when none names this game version
/// yet. Packs mostly work across versions; the pack screen marks one made for another as such.
pub fn all_versions_url(project: &str) -> String {
    format!("{API}/project/{}/version", urlencode(project))
}

/// Percent-encoding for a query value: everything but the unreserved set.
pub(crate) fn urlencode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// A `/search` reply: its hits and the total. A hit missing the fields the list draws is left
/// out rather than drawn blank.
pub fn parse_page(body: &str) -> Result<Page, String> {
    let value: serde_json::Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let hits = value
        .get("hits")
        .and_then(|h| h.as_array())
        .ok_or("the reply has no hits")?;
    let hits: Vec<Hit> = hits
        .iter()
        .filter_map(|hit| {
            Some(Hit {
                id: hit.get("project_id")?.as_str()?.to_owned(),
                title: hit.get("title")?.as_str()?.to_owned(),
                author: hit
                    .get("author")
                    .and_then(|a| a.as_str())
                    .unwrap_or_default()
                    .to_owned(),
                description: hit
                    .get("description")
                    .and_then(|d| d.as_str())
                    .unwrap_or_default()
                    .to_owned(),
                downloads: hit.get("downloads").and_then(|d| d.as_u64()).unwrap_or(0),
                icon_url: hit
                    .get("icon_url")
                    .and_then(|u| u.as_str())
                    .unwrap_or_default()
                    .to_owned(),
            })
        })
        .collect();
    // An older reply without the total: as many as came.
    let total = value
        .get("total_hits")
        .and_then(|t| t.as_u64())
        .unwrap_or(hits.len() as u64);
    Ok(Page { hits, total })
}

/// The hits of a `/search` reply ([`parse_page`] without the total).
pub fn parse_search(body: &str) -> Result<Vec<Hit>, String> {
    parse_page(body).map(|page| page.hits)
}

/// The reason [`parse_version_file`] gives for a list with no usable file.
const NO_VERSION: &str = "no version of this pack names this game version";

/// The primary file of the newest version: its URL, its file name and the
/// SHA-1 the index states for it.
pub fn parse_version_file(body: &str) -> Result<(String, String, Option<String>), String> {
    let value: serde_json::Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let versions = value.as_array().ok_or("the reply is not a version list")?;
    for version in versions {
        let Some(files) = version.get("files").and_then(|f| f.as_array()) else {
            continue;
        };
        // `primary` marks the pack itself; some versions ship extras beside it.
        let file = files
            .iter()
            .find(|f| f.get("primary").and_then(|p| p.as_bool()) == Some(true))
            .or_else(|| files.first());
        let Some(file) = file else { continue };
        let (Some(url), Some(name)) = (
            file.get("url").and_then(|u| u.as_str()),
            file.get("filename").and_then(|n| n.as_str()),
        ) else {
            continue;
        };
        let sha1 = file
            .get("hashes")
            .and_then(|h| h.get("sha1"))
            .and_then(|h| h.as_str())
            .map(str::to_owned);
        return Ok((url.to_owned(), name.to_owned(), sha1));
    }
    Err(NO_VERSION.into())
}

/// The newest file of a project: from the first of `lists` (version list URLs) that has one.
/// A list with no usable version moves on to the next; a failed request stops there.
pub(crate) fn newest_file(lists: &[String]) -> Result<(String, String, Option<String>), String> {
    for list in lists {
        match get_text(list).and_then(|body| parse_version_file(&body)) {
            Err(reason) if reason == NO_VERSION => continue,
            found => return found,
        }
    }
    Err(NO_VERSION.into())
}

/// A file name safe to write into the packs folder: Modrinth's own name with
/// every separator and parent reference taken out, and a `.zip` ending.
/// Without this a reply could name a path outside the folder.
pub fn safe_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let mut cleaned: String = base
        .chars()
        .map(|c| match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '-' | '_' | '.' | ' ' | '(' | ')' | '[' | ']' => c,
            _ => '_',
        })
        .collect();
    cleaned = cleaned.trim_matches(['.', ' ']).to_owned();
    if cleaned.is_empty() {
        cleaned = "pack".into();
    }
    // Windows' device names cannot be files, whatever their extension.
    let stem = cleaned.split('.').next().unwrap_or_default().trim_end();
    let device = matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
    ) || (stem.len() == 4
        && ["COM", "LPT"]
            .iter()
            .any(|p| stem[..3].eq_ignore_ascii_case(p))
        && stem.as_bytes()[3].is_ascii_digit());
    if device {
        cleaned.insert(0, '_');
    }
    if !cleaned.to_ascii_lowercase().ends_with(".zip") {
        cleaned.push_str(".zip");
    }
    cleaned
}

/// `name` in `dir`, numbered when something of that name is already there, so
/// a download never replaces a pack the player already has. `None` once every
/// number up to 999 is taken.
pub fn free_path(dir: &Path, name: &str) -> Option<PathBuf> {
    let path = dir.join(name);
    if !path.exists() {
        return Some(path);
    }
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, "zip"));
    (2..1000)
        .map(|n| dir.join(format!("{stem} ({n}).{extension}")))
        .find(|candidate| !candidate.exists())
}

/// The browser's state, owned by the pack screen.
pub struct Browser {
    pub query: String,
    pub hits: Vec<Hit>,
    /// How many hits the search found in all (Modrinth's `total_hits`).
    pub total: u64,
    /// Where the next page starts: every hit Modrinth sent so far, a repeated one included,
    /// so a page that only repeats hits already listed still moves on.
    next: usize,
    /// A search is on its way: its first page has not come back yet.
    pub searching: bool,
    /// A further page of the search is on its way.
    pub loading_more: bool,
    /// Why the search failed, shown in place of the list.
    pub status: Option<String>,
    /// The project an install is running for.
    pub installing: Option<String>,
    /// Projects installed this visit, and the file each became.
    pub installed: BTreeMap<String, String>,
    /// The last install that failed: its project and why.
    pub install_failed: Option<(String, String)>,
    /// The sidebar filters that are on, as indices into [`FILTERS`].
    pub filters: BTreeSet<usize>,
    /// The number of the latest search: pages of older ones are dropped, so a search started
    /// while another was still on its way wins.
    search: u64,
    sender: Sender<Message>,
    receiver: Receiver<Message>,
}

impl std::fmt::Debug for Browser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Browser")
            .field("query", &self.query)
            .field("hits", &self.hits.len())
            .field("total", &self.total)
            .field("searching", &self.searching)
            .finish()
    }
}

impl Clone for Browser {
    /// The screen is cloned for drawing; a clone carries the state, not the
    /// worker's channel, and starts its own.
    fn clone(&self) -> Self {
        let (sender, receiver) = channel();
        Self {
            query: self.query.clone(),
            hits: self.hits.clone(),
            total: self.total,
            next: self.next,
            searching: self.searching,
            loading_more: self.loading_more,
            status: self.status.clone(),
            installing: self.installing.clone(),
            installed: self.installed.clone(),
            install_failed: self.install_failed.clone(),
            filters: self.filters.clone(),
            search: self.search,
            sender,
            receiver,
        }
    }
}

impl Default for Browser {
    fn default() -> Self {
        Self::new()
    }
}

impl Browser {
    pub fn new() -> Self {
        let (sender, receiver) = channel();
        Self {
            query: String::new(),
            hits: Vec::new(),
            total: 0,
            next: 0,
            searching: false,
            loading_more: false,
            status: None,
            installing: None,
            installed: BTreeMap::new(),
            install_failed: None,
            filters: BTreeSet::new(),
            search: 0,
            sender,
            receiver,
        }
    }

    /// The next thing the worker finished, applied to the state; `None` when nothing has.
    /// Pages and failures of an older search are dropped on the way. The caller fetches the
    /// icons of a page ([`Self::fetch_icons`]) and refreshes its pack list when a
    /// [`Message::Downloaded`] comes back.
    pub fn poll(&mut self) -> Option<Message> {
        loop {
            let message = self.receiver.try_recv().ok()?;
            match &message {
                Message::Page { search, .. } | Message::SearchFailed { search, .. }
                    if *search != self.search =>
                {
                    continue;
                }
                Message::Page { offset, page, .. } => {
                    if *offset == 0 {
                        self.hits.clear();
                    }
                    // A pack can move between pages while they load: never twice in the list.
                    for hit in &page.hits {
                        if !self.hits.iter().any(|h| h.id == hit.id) {
                            self.hits.push(hit.clone());
                        }
                    }
                    self.next = *offset + page.hits.len();
                    // A short page is the last one, whatever the total said.
                    self.total = if page.hits.len() < LIMIT {
                        self.next as u64
                    } else {
                        page.total
                    };
                    self.searching = false;
                    self.loading_more = false;
                    self.status = None;
                }
                Message::SearchFailed { reason, .. } => {
                    // A further page that failed leaves the list as it is: scrolling to the
                    // end again tries it again.
                    if self.searching {
                        self.status = Some(reason.clone());
                    }
                    self.searching = false;
                    self.loading_more = false;
                }
                Message::Icon(..) => {}
                Message::Downloaded { project, file } => {
                    self.installed.insert(project.clone(), file.clone());
                    if self.installing.as_ref() == Some(project) {
                        self.installing = None;
                    }
                }
                Message::DownloadFailed { project, reason } => {
                    if self.installing.as_ref() == Some(project) {
                        self.installing = None;
                    }
                    self.install_failed = Some((project.clone(), reason.clone()));
                }
            }
            return Some(message);
        }
    }

    /// Searches for the current query and filters on a worker thread. A search still on its
    /// way is overtaken: its results are dropped when they come.
    pub fn search(&mut self) {
        self.search += 1;
        self.searching = true;
        self.loading_more = false;
        self.status = None;
        self.hits.clear();
        self.total = 0;
        self.next = 0;
        self.fetch(0);
    }

    /// Whether the search has hits past the ones in the list.
    pub fn has_more(&self) -> bool {
        !self.searching && self.status.is_none() && (self.next as u64) < self.total
    }

    /// The next page of the search, when it has one and none is on its way.
    pub fn load_more(&mut self) {
        if !self.has_more() || self.loading_more {
            return;
        }
        self.loading_more = true;
        self.fetch(self.next);
    }

    fn fetch(&self, offset: usize) {
        let url = search_url(&self.query, &self.filters, offset);
        let (search, sender) = (self.search, self.sender.clone());
        spawn("pack-browser-search", move || {
            let message = match get_text(&url).and_then(|body| parse_page(&body)) {
                Ok(page) => Message::Page {
                    search,
                    offset,
                    page,
                },
                Err(reason) => Message::SearchFailed { search, reason },
            };
            let _ = sender.send(message);
        });
    }

    /// A first page as if it came back (other modules' tests).
    #[cfg(test)]
    pub(crate) fn set_page_for_tests(&mut self, hits: Vec<Hit>, total: u64) {
        self.next = hits.len();
        self.hits = hits;
        self.total = total;
        self.searching = false;
    }

    /// Fetches the icons of the hits from `from` on, on one worker, so the list fills in as
    /// they arrive. Icons are small; a hit without one is skipped.
    pub fn fetch_icons(&self, from: usize) {
        let wanted: Vec<(String, String)> = self
            .hits
            .iter()
            .skip(from)
            .filter(|h| !h.icon_url.is_empty())
            .map(|h| (h.id.clone(), h.icon_url.clone()))
            .collect();
        if wanted.is_empty() {
            return;
        }
        let sender = self.sender.clone();
        spawn("pack-browser-icons", move || {
            for (id, url) in wanted {
                match get_bytes(&url, MAX_ICON_BYTES) {
                    Ok(bytes) => {
                        if sender.send(Message::Icon(id, bytes)).is_err() {
                            return;
                        }
                    }
                    // A missing icon only leaves that row without one.
                    Err(e) => log::debug!("Horizon: pack icon {id} did not load: {e}"),
                }
            }
        });
    }

    /// Downloads hit `index` into `dir` on a worker thread: its newest version for
    /// `game_version`, or its newest at all when no version names it. One install at a time;
    /// a search may run beside it.
    pub fn download(&mut self, index: usize, dir: &Path, game_version: &str) {
        if self.installing.is_some() {
            return;
        }
        let Some(hit) = self.hits.get(index) else {
            return;
        };
        if self.installed.contains_key(&hit.id) {
            return;
        }
        let project = hit.id.clone();
        self.installing = Some(project.clone());
        self.install_failed = None;
        let lists = [
            versions_url(&project, game_version),
            all_versions_url(&project),
        ];
        let dir = dir.to_path_buf();
        let sender = self.sender.clone();
        spawn("pack-browser-download", move || {
            let message = match download_pack(&lists, &dir) {
                Ok(file) => Message::Downloaded { project, file },
                Err(reason) => Message::DownloadFailed { project, reason },
            };
            let _ = sender.send(message);
        });
    }
}

pub(crate) fn spawn(name: &str, work: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(work) {
        log::warn!("Horizon: {name} did not start: {e}");
    }
}

/// Fetches the version list, then the pack, and writes it into `dir`: the file name it got.
fn download_pack(lists: &[String], dir: &Path) -> Result<String, String> {
    let (url, name, sha1) = newest_file(lists)?;
    let body = get_bytes(&url, MAX_PACK_BYTES)?;
    if let Some(expected) = &sha1 {
        let found = sha1_hex(&body);
        if !found.eq_ignore_ascii_case(expected) {
            return Err(format!(
                "the download did not match its checksum ({found} for {expected})"
            ));
        }
    }
    write_pack(dir, &safe_file_name(&name), &body)
}

/// Writes a pack's bytes into `dir` as `name`, numbered when the name is taken: the file name
/// it got. Written beside the pack and renamed, so a pack list never sees a half-written zip.
pub(crate) fn write_pack(dir: &Path, name: &str, body: &[u8]) -> Result<String, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = free_path(dir, name).ok_or_else(|| format!("{name}: every numbered name is taken"))?;
    let partial = path.with_extension("partial");
    match std::fs::write(&partial, body).and_then(|()| std::fs::rename(&partial, &path)) {
        Ok(()) => Ok(path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| name.to_owned())),
        Err(e) => {
            let _ = std::fs::remove_file(&partial);
            Err(e.to_string())
        }
    }
}

/// A pack Modrinth serves is capped: a reply past this is refused rather than
/// read into memory.
pub(crate) const MAX_PACK_BYTES: usize = 512 * 1024 * 1024;
/// A project icon is a small image; one past this is not read.
const MAX_ICON_BYTES: usize = 2 * 1024 * 1024;

/// Only HTTPS: a reply names the URLs fetched next (icons, files), and a plain
/// `http://` one could point anywhere unencrypted, the player's own network
/// included.
pub(crate) fn https_only(url: &str) -> Result<(), String> {
    if url.starts_with("https://") {
        Ok(())
    } else {
        Err(format!("{url} is not an https address"))
    }
}

pub(crate) fn get_text(url: &str) -> Result<String, String> {
    ureq::get(url)
        .set("User-Agent", AGENT)
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())
}

fn get_bytes(url: &str, max: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    https_only(url)?;
    let response = ureq::get(url)
        .set("User-Agent", AGENT)
        .call()
        .map_err(|e| e.to_string())?;
    let mut body = Vec::new();
    response
        .into_reader()
        .take(max as u64 + 1)
        .read_to_end(&mut body)
        .map_err(|e| e.to_string())?;
    if body.len() > max {
        return Err(format!("{url} is larger than {max} bytes"));
    }
    Ok(body)
}

/// SHA-1 of `bytes` as lowercase hex, for the checksum Modrinth states beside
/// each file (the `sha1` crate the skins already use).
pub(crate) fn sha1_hex(bytes: &[u8]) -> String {
    crate::skins::sha1(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_matches_the_published_vectors() {
        // FIPS 180-4's own examples, independent of this implementation.
        assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(
            sha1_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        // Past one block, so the padding and the length word are exercised.
        assert_eq!(
            sha1_hex(&b"a".repeat(1000)),
            "291e9a6c66994949b57ba5e650361e98fc36b1ba"
        );
    }

    #[test]
    fn search_asks_only_for_resource_packs() {
        let none = BTreeSet::new();
        let url = search_url("blue", &none, 0);
        assert!(url.starts_with("https://api.modrinth.com/v2/search?"));
        assert!(url.contains("project_type%3Aresourcepack"));
        assert!(url.contains("offset=0&"));
        assert!(url.ends_with("query=blue"));
        // A query with its own separators cannot add parameters.
        assert!(search_url("a&b=c", &none, 0).ends_with("query=a%26b%3Dc"));
        // A further page starts where the list ends.
        assert!(search_url("blue", &none, 40).contains(&format!("limit={LIMIT}&offset=40&")));
    }

    #[test]
    fn filters_of_one_group_widen_and_groups_narrow() {
        let chosen = |v: &[usize]| v.iter().copied().collect();
        // Two resolutions are one group: Modrinth ORs inside a list.
        let both: BTreeSet<usize> = chosen(&[3, 4]);
        let url = search_url("", &both, 0);
        assert!(url.contains(&urlencode(
            r#"[["project_type:resourcepack"],["resolutions:16x","resolutions:32x"]]"#
        )));
        // A category and a resolution are separate lists, so they AND.
        let mixed: BTreeSet<usize> = chosen(&[0, 3]);
        let url = search_url("", &mixed, 0);
        assert!(url.contains(&urlencode(
            r#"[["project_type:resourcepack"],["categories:realistic"],["resolutions:16x"]]"#
        )));
        // Out-of-range indices are ignored rather than panicking.
        let silly: BTreeSet<usize> = chosen(&[99]);
        assert!(
            search_url("", &silly, 0).contains(&urlencode(r#"[["project_type:resourcepack"]]"#))
        );
    }

    #[test]
    fn versions_are_asked_for_this_game_version_then_any() {
        let url = versions_url("abc", "26.3");
        assert_eq!(
            url,
            "https://api.modrinth.com/v2/project/abc/version?game_versions=%5B%2226.3%22%5D"
        );
        assert_eq!(
            all_versions_url("abc"),
            "https://api.modrinth.com/v2/project/abc/version"
        );
    }

    #[test]
    fn search_hits_are_read_and_incomplete_ones_left_out() {
        let body = r#"{"hits":[
            {"project_id":"aa","title":"Blue","author":"someone","description":"d","downloads":12},
            {"title":"no id"},
            {"project_id":"bb","title":"Bare"}
        ],"total_hits":57}"#;
        let page = parse_page(body).unwrap();
        let hits = &page.hits;
        assert_eq!(hits.len(), 2);
        assert_eq!(page.total, 57);
        assert_eq!(hits[0].id, "aa");
        assert_eq!(hits[0].downloads, 12);
        // The fields the list can do without default rather than drop the hit.
        assert_eq!(hits[1].id, "bb");
        assert_eq!(hits[1].author, "");
        assert_eq!(hits[1].downloads, 0);
        assert!(parse_search("not json").is_err());
        assert!(parse_search(r#"{"total":0}"#).is_err());
        // Without a total, as many as came.
        assert_eq!(parse_page(r#"{"hits":[]}"#).unwrap().total, 0);
    }

    #[test]
    fn the_primary_file_of_the_newest_version_wins() {
        let body = r#"[
            {"files":[
                {"url":"https://e/x.txt","filename":"x.txt","primary":false},
                {"url":"https://e/p.zip","filename":"p.zip","primary":true,
                 "hashes":{"sha1":"abc"}}
            ]},
            {"files":[{"url":"https://e/old.zip","filename":"old.zip","primary":true}]}
        ]"#;
        let (url, name, sha1) = parse_version_file(body).unwrap();
        assert_eq!((url.as_str(), name.as_str()), ("https://e/p.zip", "p.zip"));
        assert_eq!(sha1.as_deref(), Some("abc"));
        // No file marked primary: the first one stands in.
        let single = r#"[{"files":[{"url":"https://e/a.zip","filename":"a.zip"}]}]"#;
        assert_eq!(parse_version_file(single).unwrap().1, "a.zip");
        assert_eq!(parse_version_file("[]").unwrap_err(), NO_VERSION);
    }

    fn hit(id: &str) -> Hit {
        Hit {
            id: id.into(),
            title: id.into(),
            author: String::new(),
            description: String::new(),
            downloads: 0,
            icon_url: String::new(),
        }
    }

    fn page(ids: &[&str], total: u64) -> Page {
        Page {
            hits: ids.iter().map(|id| hit(id)).collect(),
            total,
        }
    }

    /// The pages the worker would send, sent by hand: the browser's own state as they land.
    #[test]
    fn pages_add_up_and_an_older_search_is_dropped() {
        let mut b = Browser::new();
        // Two searches in a row: the first one's reply comes last and is dropped.
        b.search = 1;
        b.searching = true;
        b.search = 2;
        let full: Vec<String> = (0..LIMIT).map(|i| format!("p{i}")).collect();
        let full: Vec<&str> = full.iter().map(String::as_str).collect();
        b.sender
            .send(Message::Page {
                search: 2,
                offset: 0,
                page: page(&full, 45),
            })
            .unwrap();
        b.sender
            .send(Message::Page {
                search: 1,
                offset: 0,
                page: page(&["stale"], 1),
            })
            .unwrap();
        assert!(matches!(b.poll(), Some(Message::Page { search: 2, .. })));
        assert!(b.poll().is_none(), "the older search's page is dropped");
        assert_eq!((b.hits.len(), b.total, b.searching), (LIMIT, 45, false));
        assert!(b.has_more());
        // The next page adds to the list; a hit already shown isn't shown twice.
        b.loading_more = true;
        b.sender
            .send(Message::Page {
                search: 2,
                offset: LIMIT,
                page: page(&["p0", "q1", "q2"], 45),
            })
            .unwrap();
        b.poll();
        assert_eq!(b.hits.len(), LIMIT + 2);
        // A short page was the last one.
        assert_eq!(b.total, (LIMIT + 3) as u64);
        assert!(!b.has_more() && !b.loading_more);
    }

    #[test]
    fn installs_are_kept_by_project_across_searches() {
        let mut b = Browser::new();
        b.hits = vec![hit("aa"), hit("bb")];
        b.installing = Some("aa".into());
        b.sender
            .send(Message::Downloaded {
                project: "aa".into(),
                file: "A.zip".into(),
            })
            .unwrap();
        b.poll();
        assert_eq!(b.installing, None);
        assert_eq!(b.installed.get("aa").map(String::as_str), Some("A.zip"));
        // Installed stays installed after a new search lists it again.
        b.search();
        b.hits = vec![hit("bb"), hit("aa")];
        assert!(b.installed.contains_key("aa"));
        // A failure is kept for its row.
        b.installing = Some("bb".into());
        b.sender
            .send(Message::DownloadFailed {
                project: "bb".into(),
                reason: "nope".into(),
            })
            .unwrap();
        b.poll();
        assert_eq!(b.installing, None);
        assert_eq!(
            b.install_failed,
            Some(("bb".to_owned(), "nope".to_owned()))
        );
    }

    #[test]
    fn a_served_name_cannot_leave_the_packs_folder() {
        assert_eq!(safe_file_name("../../evil.zip"), "evil.zip");
        assert_eq!(safe_file_name("a/b/c.zip"), "c.zip");
        assert_eq!(safe_file_name(r"a\b\c.zip"), "c.zip");
        assert_eq!(safe_file_name("pack"), "pack.zip");
        assert_eq!(safe_file_name(""), "pack.zip");
        assert_eq!(safe_file_name("..."), "pack.zip");
        assert_eq!(safe_file_name("Nice Pack (v2).zip"), "Nice Pack (v2).zip");
        // Keeps its ending whatever its case, rather than gaining a second one.
        assert_eq!(safe_file_name("Pack.ZIP"), "Pack.ZIP");
        // Windows' device names get a prefix; a longer stem keeps its name.
        assert_eq!(safe_file_name("CON"), "_CON.zip");
        assert_eq!(safe_file_name("aux.zip"), "_aux.zip");
        assert_eq!(safe_file_name("com1.tar.zip"), "_com1.tar.zip");
        assert_eq!(safe_file_name("console.zip"), "console.zip");
        assert_eq!(safe_file_name("COM10.zip"), "COM10.zip");
    }

    #[test]
    fn a_download_never_replaces_a_pack_already_there() {
        let dir = std::env::temp_dir().join(format!("horizon-browser-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(dir.join("p.zip"));
        let _ = std::fs::remove_file(dir.join("p (2).zip"));
        assert_eq!(free_path(&dir, "p.zip"), Some(dir.join("p.zip")));
        std::fs::write(dir.join("p.zip"), b"x").unwrap();
        assert_eq!(free_path(&dir, "p.zip"), Some(dir.join("p (2).zip")));
        std::fs::write(dir.join("p (2).zip"), b"x").unwrap();
        assert_eq!(free_path(&dir, "p.zip"), Some(dir.join("p (3).zip")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
