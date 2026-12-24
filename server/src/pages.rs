use crate::config::PagesConfig;
use anyhow::{Context, Result};
use comrak::{markdown_to_html, Options};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use tokio::process::Command;
use tokio::time::{sleep, timeout, Duration};
use tracing::{error, info, warn};

/// Represents a single markdown page in the wiki/site
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Page {
    /// The title extracted from the filename or frontmatter
    pub title: String,
    /// Rendered HTML content
    pub html_content: String,
    /// Raw markdown content
    pub raw_content: String,
    /// File path relative to the repo root
    pub relative_path: String,
    /// URL-friendly slug for the page
    pub slug: String,
    /// Last modified timestamp
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified: Option<std::time::SystemTime>,
}

/// Type of pages repository
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageType {
    Wiki,
    Site,
}

/// Storage for all built pages
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PageStore {
    /// Wiki pages indexed by slug
    pub wiki_pages: HashMap<String, Page>,
    /// Site pages indexed by slug
    pub site_pages: HashMap<String, Page>,
    /// Navigation structure for wiki
    pub wiki_nav: Vec<NavItem>,
    /// Navigation structure for site
    pub site_nav: Vec<NavItem>,
    /// Site index page content (from site_embed_index config)
    pub site_index: Option<Page>,
    /// The wiki repository's default branch, as resolved at the last publish.
    ///
    /// Lives on the snapshot rather than on the service so that publishing
    /// cannot leave half of it behind. It used to sit on `PagesService`, which
    /// meant only the path holding `&mut self` could set it -- so the manual
    /// refresh updated the branch and the periodic updater silently did not
    /// (#103). Two code paths doing almost the same thing is the shape that
    /// produced #81; there is now one snapshot and one way to publish it.
    pub wiki_default_branch: Option<String>,
    /// The site repository's default branch. See `wiki_default_branch`.
    pub site_default_branch: Option<String>,
}

/// Navigation item for building menus.
///
/// The tree itself is built by [`css_lib::nav`], which the server crate cannot
/// be compiled on every developer machine to test -- and which is why #81, a
/// navigation that silently discarded three quarters of the wiki, went
/// unnoticed until an administrator complained that the refresh button did
/// nothing. This is an alias rather than a parallel struct so the wire shape
/// and the builder cannot drift apart.
pub type NavItem = css_lib::nav::NavNode;

/// A rebuilt page set, produced with no lock held and swapped in afterwards.
///
/// The split exists so that the fetch and the render happen outside the store's
/// lock rather than inside it -- see [`PagesService::prepare`].
#[derive(Debug)]
pub struct PreparedPages {
    page_type: PageType,
    pages: HashMap<String, Page>,
    nav: Vec<NavItem>,
    /// Only ever `Some` for [`PageType::Site`].
    site_index: Option<Page>,
    default_branch: Option<String>,
}

impl PreparedPages {
    /// How many pages were built.
    pub fn len(&self) -> usize {
        self.pages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }
}

pub struct PagesService {
    config: PagesConfig,
    store: Arc<RwLock<PageStore>>,
    wiki_repo_path: Option<PathBuf>,
    site_repo_path: Option<PathBuf>,
    /// Serialises refreshes of one checkout against each other. Not the store's
    /// lock: this one may be held across a network fetch precisely because no
    /// request handler ever waits on it.
    wiki_sync: Arc<tokio::sync::Mutex<()>>,
    site_sync: Arc<tokio::sync::Mutex<()>>,
}

impl PagesService {
    /// Create a new pages service and start it with initial build and auto-updating
    pub async fn new(config: PagesConfig, shutdown: crate::shutdown::Shutdown) -> Result<Self> {
        // Under the configured checkout directory rather than a hardcoded
        // `/tmp`, so two deployments -- or two test stacks -- on one host do not
        // share a working tree. See `PagesConfig::checkout_dir`.
        let checkout = PathBuf::from(config.checkout_dir());
        let wiki_repo_path = config
            .wiki_repo()
            .as_ref()
            .map(|_| checkout.join("css-wiki-repo"));
        let site_repo_path = config
            .site_repo()
            .as_ref()
            .map(|_| checkout.join("css-site-repo"));

        let mut service = Self {
            config,
            store: Arc::new(RwLock::new(PageStore::default())),
            wiki_repo_path,
            site_repo_path,
            wiki_sync: Arc::new(tokio::sync::Mutex::new(())),
            site_sync: Arc::new(tokio::sync::Mutex::new(())),
        };

        // Perform initial build
        info!("Starting PagesService with initial build");
        if let Err(e) = service.build_all().await {
            error!("Failed initial build of pages: {}", e);
            // Don't fail on initial build - service can still work
        }

        // Spawn background tasks for auto-updating
        if service.config.wiki_auto_enabled() && service.config.wiki_repo().is_some() {
            let store = Arc::clone(&service.store);
            let config = service.config.clone();
            let wiki_repo_path = service.wiki_repo_path.clone();
            let period = service.config.wiki_period();
            let gate = Arc::clone(&service.wiki_sync);

            let daemon_shutdown = shutdown.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = daemon_shutdown.cancelled() => break,
                        _ = sleep(Duration::from_secs(period as u64)) => {}
                    }
                    info!("Auto-updating wiki pages");
                    if let Err(e) =
                        Self::update_wiki_static(&config, &wiki_repo_path, &store, &gate).await
                    {
                        error!("Failed to update wiki: {}", e);
                    }
                }
            });
        }

        if service.config.site_auto_enabled() && service.config.site_repo().is_some() {
            let store = Arc::clone(&service.store);
            let config = service.config.clone();
            let site_repo_path = service.site_repo_path.clone();
            let period = service.config.site_period();
            let gate = Arc::clone(&service.site_sync);

            let daemon_shutdown = shutdown.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = daemon_shutdown.cancelled() => break,
                        _ = sleep(Duration::from_secs(period as u64)) => {}
                    }
                    info!("Auto-updating site pages");
                    if let Err(e) =
                        Self::update_site_static(&config, &site_repo_path, &store, &gate).await
                    {
                        error!("Failed to update site: {}", e);
                    }
                }
            });
        }

        info!("PagesService started successfully");
        Ok(service)
    }

    /// Get a clone of the current page store
    pub fn get_store(&self) -> PageStore {
        self.store.read().unwrap().clone()
    }

    /// Get a specific wiki page by slug
    pub fn get_wiki_page(&self, slug: &str) -> Option<Page> {
        self.store.read().unwrap().wiki_pages.get(slug).cloned()
    }

    /// Get a specific site page by slug
    pub fn get_site_page(&self, slug: &str) -> Option<Page> {
        self.store.read().unwrap().site_pages.get(slug).cloned()
    }

    /// Get the site index page
    pub fn get_site_index(&self) -> Option<Page> {
        self.store.read().unwrap().site_index.clone()
    }

    /// Get the configured wiki repository URL (for edit links)
    pub fn get_wiki_repo_url(&self) -> Option<String> {
        self.config.wiki_repo.clone()
    }

    /// Get the configured site repository URL (for edit links)
    /// An image from the site repository's checkout, for the page-asset route (#304).
    ///
    /// Returns the bytes and their content type, or `None` for anything that is
    /// not plainly an image file inside the checkout:
    ///
    /// - only `png`, `jpg`/`jpeg`, `gif` and `webp`. Not `svg`: it can carry
    ///   script, and this route serves from the app's own origin.
    /// - no empty, `.`, `..` or hidden (`.git`...) path segments, and no
    ///   backslashes;
    /// - never through a symlink, at any depth -- the same rule the page
    ///   scanner applies (#120), checked here by resolving the path and
    ///   requiring it to stay under the resolved checkout;
    /// - at most 5 MiB.
    pub fn get_site_asset(&self, rel: &str) -> Option<(Vec<u8>, &'static str)> {
        let root = self.site_repo_path.as_ref()?;
        site_asset_from(root, rel)
    }

    pub fn get_site_repo_url(&self) -> Option<String> {
        self.config.site_repo.clone()
    }

    /// Get the wiki repository default branch
    pub fn get_wiki_default_branch(&self) -> Option<String> {
        self.store.read().unwrap().wiki_default_branch.clone()
    }

    /// Get the site repository default branch
    pub fn get_site_default_branch(&self) -> Option<String> {
        self.store.read().unwrap().site_default_branch.clone()
    }

    /// Build all enabled page types
    async fn build_all(&mut self) -> Result<()> {
        if self.config.wiki_repo().is_some() {
            self.trigger_wiki_update().await?;
        }
        if self.config.site_repo().is_some() {
            self.trigger_site_update().await?;
        }
        Ok(())
    }

    /// Fetch a repository and rebuild its pages, touching neither the store nor
    /// any lock that a request handler needs.
    ///
    /// This is the expensive half -- a network fetch, a directory walk, and a
    /// markdown render per file -- and none of it needs the store, so none of it
    /// is done while holding the store. `refresh_wiki_pages` used to hold the
    /// service's tokio write lock across all of it, which queued every reader of
    /// `/api/pages/*` behind an administrator's git pull (#94).
    ///
    /// `gate` serialises refreshes against each other and against the background
    /// updater, which the write lock used to do as a side effect. It is taken
    /// here rather than at the call sites so that preparing without it is not
    /// something a caller can forget: two `git pull`s in one working tree fight
    /// over `index.lock`, and the loser reports a refresh failure that has
    /// nothing to do with the repository.
    pub async fn prepare(
        config: &PagesConfig,
        repo_path: &Path,
        page_type: PageType,
        gate: &tokio::sync::Mutex<()>,
    ) -> Result<PreparedPages> {
        let _serialised = gate.lock().await;

        let (repo_url, include_readme) = match page_type {
            PageType::Wiki => (config.wiki_repo().clone(), config.wiki_readme()),
            PageType::Site => (config.site_repo().clone(), config.site_readme()),
        };
        let repo_url =
            repo_url.ok_or_else(|| anyhow::anyhow!("{page_type:?} repo not configured"))?;
        let deadline = Duration::from_secs(config.git_timeout_secs());

        Self::sync_repository_static(&repo_url, repo_path, deadline).await?;
        let default_branch = Self::get_default_branch_static(repo_path, deadline)
            .await
            .ok();

        // Walking the repository and rendering every file is disk and CPU work
        // with no await points in it. Left on the runtime it parks a worker for
        // the same reason the git calls did, just for less time.
        let owned_path = repo_path.to_path_buf();
        let pages = tokio::task::spawn_blocking(move || {
            Self::build_pages_static(&owned_path, page_type, include_readme)
        })
        .await
        .context("Page build task failed")??;

        let nav = Self::build_navigation_static(&pages);
        let site_index = match page_type {
            PageType::Site => pages
                .get(&Self::slug_from_filename_static(config.site_embed_index()))
                .cloned(),
            PageType::Wiki => None,
        };

        Ok(PreparedPages {
            page_type,
            pages,
            nav,
            site_index,
            default_branch,
        })
    }

    /// Swap a prepared set into the store.
    ///
    /// Synchronous and brief: the only part of a refresh that needs exclusive
    /// access to the service, and the only part worth making readers wait for.
    pub fn publish(&mut self, prepared: PreparedPages) -> usize {
        Self::publish_into(&self.store, prepared)
    }

    /// The store half of [`Self::publish`], shared with the background updaters
    /// so that the manual and automatic paths cannot drift apart.
    fn publish_into(store: &Arc<RwLock<PageStore>>, prepared: PreparedPages) -> usize {
        let mut guard = store.write().unwrap();
        let count = prepared.pages.len();
        match prepared.page_type {
            PageType::Wiki => {
                guard.wiki_pages = prepared.pages;
                guard.wiki_nav = prepared.nav;
                guard.wiki_default_branch = prepared.default_branch;
            }
            PageType::Site => {
                guard.site_pages = prepared.pages;
                guard.site_nav = prepared.nav;
                guard.site_index = prepared.site_index;
                guard.site_default_branch = prepared.default_branch;
            }
        }
        count
    }

    /// What a request handler needs to run a refresh after letting go of the
    /// service: the configuration, where the checkout lives, and the gate that
    /// keeps concurrent refreshes out of each other's working tree.
    ///
    /// Returns `None` when no repository of this kind is configured.
    pub fn refresh_inputs(
        &self,
        page_type: PageType,
    ) -> Option<(PagesConfig, PathBuf, Arc<tokio::sync::Mutex<()>>)> {
        let (path, gate) = match page_type {
            PageType::Wiki => (self.wiki_repo_path.clone()?, Arc::clone(&self.wiki_sync)),
            PageType::Site => (self.site_repo_path.clone()?, Arc::clone(&self.site_sync)),
        };
        Some((self.config.clone(), path, gate))
    }

    /// Trigger wiki pages update from repository (public for API use)
    pub async fn trigger_wiki_update(&mut self) -> Result<()> {
        let (config, path, gate) = self
            .refresh_inputs(PageType::Wiki)
            .ok_or_else(|| anyhow::anyhow!("Wiki repo path not set"))?;
        let prepared = Self::prepare(&config, &path, PageType::Wiki, &gate).await?;
        info!("Updated {} wiki pages", self.publish(prepared));
        Ok(())
    }

    /// Static version of update_wiki for use in background tasks
    async fn update_wiki_static(
        config: &PagesConfig,
        wiki_repo_path: &Option<PathBuf>,
        store: &Arc<RwLock<PageStore>>,
        gate: &tokio::sync::Mutex<()>,
    ) -> Result<()> {
        let repo_path = wiki_repo_path
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Wiki repo path not set"))?;
        let prepared = Self::prepare(config, repo_path, PageType::Wiki, gate).await?;
        info!("Updated {} wiki pages", Self::publish_into(store, prepared));
        Ok(())
    }

    /// Trigger site pages update from repository (public for API use)
    pub async fn trigger_site_update(&mut self) -> Result<()> {
        let (config, path, gate) = self
            .refresh_inputs(PageType::Site)
            .ok_or_else(|| anyhow::anyhow!("Site repo path not set"))?;
        let prepared = Self::prepare(&config, &path, PageType::Site, &gate).await?;
        info!("Updated {} site pages", self.publish(prepared));
        Ok(())
    }

    /// Static version of update_site for use in background tasks
    async fn update_site_static(
        config: &PagesConfig,
        site_repo_path: &Option<PathBuf>,
        store: &Arc<RwLock<PageStore>>,
        gate: &tokio::sync::Mutex<()>,
    ) -> Result<()> {
        let repo_path = site_repo_path
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Site repo path not set"))?;
        let prepared = Self::prepare(config, repo_path, PageType::Site, gate).await?;
        info!("Updated {} site pages", Self::publish_into(store, prepared));
        Ok(())
    }

    /// Run one git command with a deadline, on the runtime rather than on a
    /// worker thread.
    ///
    /// `std::process::Command::output()` blocks the calling OS thread until the
    /// child exits. Inside an `async fn` that parks a tokio worker: it cannot be
    /// preempted and its task cannot be stolen, so a `git pull` against an
    /// unreachable remote takes a worker out of the pool for as long as the
    /// transport allows. Tokio sizes that pool at one worker per core, which on
    /// a two-core host is half the runtime -- the same arithmetic that made the
    /// MQTT version of this bug a total outage rather than a stall
    /// (`checks/tests/mqtt_never_blocks_the_runtime.rs`).
    ///
    /// `kill_on_drop` is not optional here. Dropping the future a timeout
    /// abandons would otherwise leave `git` running, and an abandoned `git pull`
    /// keeps `index.lock` -- so the timeout meant to recover the service would
    /// be what stopped every later refresh from starting.
    async fn run_git(
        mut cmd: Command,
        what: &str,
        deadline: Duration,
    ) -> Result<std::process::Output> {
        cmd.kill_on_drop(true);
        match timeout(deadline, cmd.output()).await {
            Ok(result) => result.with_context(|| format!("Failed to execute git {what}")),
            Err(_) => Err(anyhow::anyhow!(
                "git {what} did not finish within {}s",
                deadline.as_secs()
            )),
        }
    }

    /// Fetch the repository into `repo_path`, cloning it if it is not there yet.
    ///
    /// Every call is bounded by `deadline`: an unreachable remote must fail the
    /// refresh, not hold the service open until the transport gives up.
    ///
    /// **A pages checkout is a mirror.** Nothing writes into it, it has no local
    /// commits worth keeping, and there is no situation in which merging is the
    /// right answer -- so this fetches and resets to the remote rather than
    /// pulling. That makes a replaced upstream history a non-event, which is what
    /// this function's previous recovery path was trying and failing to be (#157).
    ///
    /// It pulled, and on failure ran `reset --hard HEAD` and pulled again. That
    /// discards local modifications, which is the case it was written for, and
    /// does nothing whatever about the case that actually breaks a pull: the
    /// remote's history having been *replaced*. `HEAD` is the local commit, so
    /// the reset left the branches exactly as divergent as it found them, the
    /// retry ran the identical `git pull`, and it failed identically -- after
    /// which the service served zero pages and logged an error on every refresh.
    /// Any history rewrite upstream reaches that: a force-push, a squash, a
    /// `filter-repo`, a branch re-created, or the repository replaced wholesale.
    ///
    /// No `git clean` afterwards, deliberately: the index still describes the old
    /// HEAD when the reset runs, so `reset --hard` removes the files that history
    /// tracked and the new one does not. Nothing writes untracked files into a
    /// pages checkout, so there is nothing else to remove, and a `clean -fd` here
    /// would be a recursive delete aimed at a path that comes from configuration.
    async fn sync_repository_static(
        repo_url: &str,
        repo_path: &Path,
        deadline: Duration,
    ) -> Result<()> {
        if repo_path.exists() {
            info!("Fetching updates from repository: {}", repo_url);
            // `--prune` so a branch deleted upstream stops being a candidate for
            // the reset target below. The refspec a clone writes is
            // `+refs/heads/*:refs/remotes/origin/*` -- forced -- so this updates
            // the remote-tracking refs even when the new history is unrelated to
            // what is on disk, which is the whole point.
            let mut fetch = Command::new("git");
            fetch
                .arg("-C")
                .arg(repo_path)
                .arg("fetch")
                .arg("--prune")
                .arg("origin");
            let output = Self::run_git(fetch, "fetch", deadline).await?;

            if !output.status.success() {
                return Err(anyhow::anyhow!(
                    "Git fetch failed: {}",
                    String::from_utf8_lossy(&output.stderr)
                ));
            }

            // Resolved after the fetch, not before: on a repository whose
            // history has just been replaced, this is the step that says which
            // ref the new history arrived on.
            let branch = Self::get_default_branch_static(repo_path, deadline).await?;
            let target = format!("origin/{branch}");

            let mut reset = Command::new("git");
            reset
                .arg("-C")
                .arg(repo_path)
                .arg("reset")
                .arg("--hard")
                .arg(&target);
            let reset_output = Self::run_git(reset, "reset", deadline).await?;

            if !reset_output.status.success() {
                // Named with its target. "Git reset failed" over a stale
                // `origin/HEAD` pointing at a branch the remote no longer has
                // reads as a broken checkout rather than as a renamed branch.
                return Err(anyhow::anyhow!(
                    "Git reset to {target} failed: {}",
                    String::from_utf8_lossy(&reset_output.stderr)
                ));
            }
        } else {
            // Repository doesn't exist, clone it
            info!("Cloning repository: {} to {:?}", repo_url, repo_path);
            let mut clone = Command::new("git");
            clone.arg("clone").arg(repo_url).arg(repo_path);
            let output = Self::run_git(clone, "clone", deadline).await?;

            if !output.status.success() {
                return Err(anyhow::anyhow!(
                    "Git clone failed: {}",
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
        }

        Ok(())
    }

    /// Static version of build_pages
    fn build_pages_static(
        repo_path: &Path,
        page_type: PageType,
        include_readme: bool,
    ) -> Result<HashMap<String, Page>> {
        let mut pages = HashMap::new();
        Self::scan_directory_static(repo_path, repo_path, &mut pages, page_type, include_readme)?;
        Ok(pages)
    }

    /// Static version of scan_directory
    fn scan_directory_static(
        base_path: &Path,
        current_path: &Path,
        pages: &mut HashMap<String, Page>,
        page_type: PageType,
        include_readme: bool,
    ) -> Result<()> {
        if !current_path.is_dir() {
            return Ok(());
        }

        for entry in fs::read_dir(current_path)? {
            let entry = entry?;
            let path = entry.path();

            // #120 (#5): never follow symlinks. is_dir()/is_file() stat the link
            // *target*, so a symlink committed into the wiki repo
            // (secrets.md -> /app/config/config.toml) would be read and rendered
            // into a public, unauthenticated page -- leaking jwt_secret and every
            // other secret in that file -- and a symlinked directory loop would
            // recurse until the stack overflows. DirEntry::file_type() reports
            // the link itself (it does not traverse), so a symlink is dropped
            // before its target is ever touched. Wiki pages are regular files.
            let file_type = entry.file_type()?;
            if file_type.is_symlink() {
                warn!(
                    path = %path.display(),
                    "pages: skipping symlink; wiki/site pages must be regular files"
                );
                continue;
            }

            // Skip hidden files and directories
            if let Some(filename) = path.file_name() {
                let filename_str = filename.to_string_lossy();
                if filename_str.starts_with('.') {
                    continue;
                }

                // Skip README.md if not included
                if !include_readme && filename_str.eq_ignore_ascii_case("readme.md") {
                    continue;
                }
            }

            if file_type.is_dir() {
                Self::scan_directory_static(base_path, &path, pages, page_type, include_readme)?;
            } else if file_type.is_file() {
                if let Some(ext) = path.extension() {
                    if ext == "md" || ext == "markdown" {
                        if let Ok(page) = Self::build_page_static(&path, base_path, page_type) {
                            pages.insert(page.slug.clone(), page);
                        }
                    }
                }
            }
        }

        Ok(())
    }

    /// Static version of build_page
    fn build_page_static(file_path: &Path, base_path: &Path, page_type: PageType) -> Result<Page> {
        let raw_content = fs::read_to_string(file_path).context("Failed to read markdown file")?;

        // Convert markdown to HTML
        let mut html_content = markdown_to_html(&raw_content, &Options::default());

        // Post-process HTML to fix internal markdown links
        html_content = Self::fix_markdown_links(&html_content, page_type);

        // Extract title from the first H1 or use filename
        let title = Self::extract_title_static(&raw_content, file_path);

        // Create relative path and slug
        let relative_path = file_path
            .strip_prefix(base_path)
            .unwrap_or(file_path)
            .to_string_lossy()
            .to_string();

        // #304: images the site repository carries are served from it.
        if page_type == PageType::Site {
            html_content = Self::fix_image_sources(&html_content, &relative_path);
        }

        let slug = Self::slug_from_path_static(&relative_path);

        let modified = fs::metadata(file_path).ok().and_then(|m| m.modified().ok());

        Ok(Page {
            title,
            html_content,
            raw_content,
            relative_path,
            slug,
            modified,
        })
    }

    /// Fix internal markdown links in HTML to point to proper routes
    /// Converts: <a href="STUFF.md">...</a> -> <a href="/wiki/stuff">...</a> or <a href="/site/stuff">...</a>
    /// Also handles: <a href="./path/to/FILE.md">...</a> keeping folder structure
    fn fix_markdown_links(html: &str, page_type: PageType) -> String {
        use regex::Regex;

        // Determine the route prefix based on page type
        let route_prefix = match page_type {
            PageType::Wiki => "/wiki",
            PageType::Site => "/page",
        };

        // Match markdown file links: href="something.md" or href="./path/file.md"
        let re = Regex::new(r#"href="([^"]*\.md(?:arkdown)?)""#).unwrap();

        re.replace_all(html, |caps: &regex::Captures| {
            let original_link = &caps[1];

            // Skip external links (http://, https://, etc.)
            if original_link.starts_with("http://")
                || original_link.starts_with("https://")
                || original_link.starts_with("//")
            {
                return caps[0].to_string();
            }

            // Convert the markdown filename to a slug, preserving folder structure
            let slug = original_link
                .trim_start_matches("./")
                .trim_start_matches("../")
                .trim_end_matches(".md")
                .trim_end_matches(".markdown")
                .replace('\\', "/") // Normalize Windows paths
                .to_lowercase();

            // Return the fixed link pointing to the appropriate route with folder structure
            format!(r#"href="{}/{}""#, route_prefix, slug)
        })
        .to_string()
    }

    /// Point relative `<img src>` in a site page at the site-asset route (#304).
    ///
    /// `images/map.png` in `ABOUT.md` becomes `/api/pages/page-asset/images/map.png`;
    /// in `guides/BUILD.md` it resolves against `guides/`. A source that is
    /// absolute (`https:`, `//`, `/`, `data:`...) is left alone, and so is one
    /// that climbs out of the repository: the asset route would refuse it
    /// anyway, and rewriting it would only make the refusal harder to read.
    pub(crate) fn fix_image_sources(html: &str, page_relative_path: &str) -> String {
        use regex::Regex;

        let re = Regex::new(r#"<img src="([^"]*)""#).unwrap();
        let page_dir: Vec<&str> = {
            let mut parts: Vec<&str> = page_relative_path
                .split(['/', '\\'])
                .filter(|p| !p.is_empty())
                .collect();
            parts.pop();
            parts
        };
        re.replace_all(html, |caps: &regex::Captures| {
            let src = &caps[1];
            if src.is_empty() || src.starts_with('/') || src.contains(':') || src.starts_with('#') {
                return caps[0].to_string();
            }
            let mut parts = page_dir.clone();
            for seg in src.split('/') {
                match seg {
                    "" | "." => {}
                    ".." => {
                        if parts.pop().is_none() {
                            return caps[0].to_string();
                        }
                    }
                    s => parts.push(s),
                }
            }
            format!(r#"<img src="/api/pages/page-asset/{}""#, parts.join("/"))
        })
        .to_string()
    }

    /// Static version of extract_title
    fn extract_title_static(content: &str, file_path: &Path) -> String {
        // Try to find first H1 header
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("# ") {
                return trimmed[2..].trim().to_string();
            }
        }

        // Fall back to filename without extension
        file_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Untitled")
            .to_string()
    }

    /// Static version of slug_from_path
    fn slug_from_path_static(path: &str) -> String {
        path.trim_start_matches('/')
            .trim_end_matches(".md")
            .trim_end_matches(".markdown")
            .replace('\\', "/") // Normalize Windows paths
            .to_lowercase()
        // Keep folder separators - don't replace / with -
    }

    /// Static version of slug_from_filename
    fn slug_from_filename_static(filename: &str) -> String {
        filename
            .trim_end_matches(".md")
            .trim_end_matches(".markdown")
            .to_lowercase()
    }

    /// Static version of build_navigation
    /// Build the navigation tree for a set of pages.
    ///
    /// The tree-shaping lives in [`css_lib::nav::build_navigation`]; this is the
    /// adapter that hands it the three fields it needs. See that module for what
    /// the previous implementation got wrong.
    fn build_navigation_static(pages: &HashMap<String, Page>) -> Vec<NavItem> {
        let sources: Vec<css_lib::nav::NavSource> = pages
            .values()
            .map(|page| css_lib::nav::NavSource {
                title: page.title.clone(),
                slug: page.slug.clone(),
                path: page.relative_path.clone(),
            })
            .collect();
        css_lib::nav::build_navigation(&sources)
    }

    /// Get the default branch of a git repository.
    ///
    /// Bounded like every other git call here: this runs immediately after a
    /// fetch, on the same runtime, and `symbolic-ref` on a repository whose
    /// filesystem has gone away can hang as readily as a network operation.
    async fn get_default_branch_static(repo_path: &Path, deadline: Duration) -> Result<String> {
        let mut symbolic = Command::new("git");
        symbolic
            .arg("-C")
            .arg(repo_path)
            .arg("symbolic-ref")
            .arg("refs/remotes/origin/HEAD");
        let output = Self::run_git(symbolic, "symbolic-ref", deadline).await?;

        if output.status.success() {
            let branch_ref = String::from_utf8_lossy(&output.stdout);
            // Output is like "refs/remotes/origin/main\n"
            // Extract just "main"
            if let Some(branch) = branch_ref.trim().strip_prefix("refs/remotes/origin/") {
                return Ok(branch.to_string());
            }
        }

        // Fallback: try to get the current branch
        let mut rev_parse = Command::new("git");
        rev_parse
            .arg("-C")
            .arg(repo_path)
            .arg("rev-parse")
            .arg("--abbrev-ref")
            .arg("HEAD");
        let output = Self::run_git(rev_parse, "rev-parse", deadline).await?;

        if output.status.success() {
            let branch = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !branch.is_empty() {
                return Ok(branch);
            }
        }

        // Last resort fallback
        Ok("main".to_string())
    }
}

/// The body of `PagesService::get_site_asset`, free of the service so it can be
/// tested against a temporary directory.
pub(crate) fn site_asset_from(root: &Path, rel: &str) -> Option<(Vec<u8>, &'static str)> {
    const MAX: u64 = 5 * 1024 * 1024;
    if rel.is_empty() || rel.contains('\\') || rel.starts_with('/') {
        return None;
    }
    let segs: Vec<&str> = rel.split('/').collect();
    if segs
        .iter()
        .any(|s| s.is_empty() || *s == "." || *s == ".." || s.starts_with('.'))
    {
        return None;
    }
    let ext = Path::new(rel).extension()?.to_str()?.to_ascii_lowercase();
    let content_type = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => return None,
    };
    let path = root.join(rel);
    // Every component, not just the last: a symlinked directory is as much a
    // way out of the checkout as a symlinked file.
    let mut walk = root.to_path_buf();
    for seg in &segs {
        walk.push(seg);
        if fs::symlink_metadata(&walk).ok()?.file_type().is_symlink() {
            return None;
        }
    }
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX {
        return None;
    }
    let real = fs::canonicalize(&path).ok()?;
    if !real.starts_with(fs::canonicalize(root).ok()?) {
        return None;
    }
    Some((fs::read(&real).ok()?, content_type))
}

#[cfg(test)]
mod publish_tests {
    use super::*;

    fn prepared(page_type: PageType, branch: &str) -> PreparedPages {
        PreparedPages {
            page_type,
            pages: HashMap::new(),
            nav: Vec::new(),
            site_index: None,
            default_branch: Some(branch.to_string()),
        }
    }

    /// #103: the branch a `prepare` resolved has to survive publication.
    ///
    /// It used to be assigned by `publish`, which needs `&mut self` -- so the
    /// periodic updater, which has only the store, resolved the branch and
    /// dropped it on the floor. The fix is not "remember to set it in both
    /// places": it is that there is one place, and this asserts the snapshot
    /// carries the branch after the only write path runs.
    #[test]
    fn publishing_carries_the_default_branch_into_the_snapshot() {
        let store = Arc::new(RwLock::new(PageStore::default()));

        PagesService::publish_into(&store, prepared(PageType::Wiki, "main"));
        assert_eq!(
            Some("main".to_string()),
            store.read().unwrap().wiki_default_branch
        );

        PagesService::publish_into(&store, prepared(PageType::Site, "trunk"));
        assert_eq!(
            Some("trunk".to_string()),
            store.read().unwrap().site_default_branch
        );
    }

    /// Publishing one repository must not disturb the other's branch. They
    /// share a snapshot now, which is what makes this worth asserting.
    #[test]
    fn publishing_one_repository_leaves_the_other_alone() {
        let store = Arc::new(RwLock::new(PageStore::default()));
        PagesService::publish_into(&store, prepared(PageType::Site, "trunk"));
        PagesService::publish_into(&store, prepared(PageType::Wiki, "main"));

        let guard = store.read().unwrap();
        assert_eq!(Some("trunk".to_string()), guard.site_default_branch);
        assert_eq!(Some("main".to_string()), guard.wiki_default_branch);
    }

    /// A repository whose branch could not be resolved publishes `None` rather
    /// than keeping a stale value from an earlier build. A branch that no longer
    /// resolves is not evidence that the old answer is still right.
    #[test]
    fn an_unresolved_branch_clears_the_previous_one() {
        let store = Arc::new(RwLock::new(PageStore::default()));
        PagesService::publish_into(&store, prepared(PageType::Wiki, "main"));

        let mut later = prepared(PageType::Wiki, "ignored");
        later.default_branch = None;
        PagesService::publish_into(&store, later);

        assert_eq!(None, store.read().unwrap().wiki_default_branch);
    }
}

#[cfg(test)]
mod scan_symlink_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// `PageViewer.vue` renders `html_content` with `v-html`, on the strength
    /// of comrak not passing raw HTML through. That was asserted only against
    /// the source -- `frontend/tests/structure/markdown-rendering.spec.ts`
    /// greps for the option being switched on -- and the option was *renamed*
    /// upstream (`render.unsafe_` became `render.r#unsafe` in comrak 0.39), so
    /// the grep had been searching for a string that can no longer appear.
    /// A source check cannot notice that about itself; this one asks the
    /// renderer instead, and would fail whatever the field is called.
    #[test]
    fn raw_html_in_a_wiki_page_never_reaches_the_rendered_page() {
        let root = tempfile::tempdir().expect("a temp dir");
        fs::write(
            root.path().join("attack.md"),
            "# Title\n\n<script>alert(document.cookie)</script>\n\n\
             <img src=x onerror=\"alert(1)\">\n\n\
             [click](javascript:alert(1))\n\n\
             <a href=\"https://example.org/\" onmouseover=\"alert(1)\">link</a>\n",
        )
        .unwrap();

        let pages = PagesService::build_pages_static(root.path(), PageType::Wiki, false)
            .expect("scan succeeds");
        let page = pages.get("attack").expect("the page publishes");
        let html = &page.html_content;

        // Anti-vacuity: the page rendered at all.
        assert!(html.contains("<h1>"), "nothing rendered: {html}");

        for forbidden in ["<script", "onerror", "onmouseover", "javascript:", "<img"] {
            assert!(
                !html.to_lowercase().contains(forbidden),
                "`{forbidden}` reached the rendered page, which PageViewer.vue \
                 hands to v-html:\n{html}"
            );
        }
    }

    /// #120 (#5): a symlink committed into the wiki repo must not be followed.
    /// Before the fix, `path.is_file()` stat-ed the target, so `secrets.md ->
    /// /app/config/config.toml` was read and rendered into a public,
    /// unauthenticated page -- handing out `jwt_secret`. This builds exactly that
    /// attack and asserts the secret never reaches a page.
    #[test]
    fn a_symlinked_file_is_not_read_or_published() {
        let root = tempfile::tempdir().expect("a temp dir");
        let outside = tempfile::tempdir().expect("a second temp dir");

        // The secret lives OUTSIDE the repo, exactly as config.toml does.
        let secret = outside.path().join("config.toml");
        fs::write(&secret, "jwt_secret = \"TOP-SECRET-DO-NOT-LEAK\"\n").unwrap();

        // A legitimate page, so a passing scan is distinguishable from an empty one.
        fs::write(root.path().join("welcome.md"), "# Welcome\n\nhello\n").unwrap();

        // The attack: a .md symlink pointing at the out-of-tree secret.
        symlink(&secret, root.path().join("secrets.md")).unwrap();

        let pages = PagesService::build_pages_static(root.path(), PageType::Wiki, false)
            .expect("scan succeeds");

        assert!(
            pages.contains_key("welcome"),
            "the legitimate page must still publish"
        );
        assert!(
            !pages.contains_key("secrets"),
            "a symlinked page must not be published under any slug"
        );
        for page in pages.values() {
            assert!(
                !page.raw_content.contains("TOP-SECRET"),
                "secret leaked into raw content of slug {}",
                page.slug
            );
            assert!(
                !page.html_content.contains("TOP-SECRET"),
                "secret leaked into rendered HTML of slug {}",
                page.slug
            );
        }
    }

    /// #120 (#5): a symlinked directory loop must terminate, not recurse until
    /// the stack overflows. The test returning at all is the assertion; the real
    /// nested page proves the walk still descended into genuine subdirectories.
    #[test]
    fn a_symlinked_directory_loop_terminates() {
        let root = tempfile::tempdir().expect("a temp dir");
        let sub = root.path().join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("page.md"), "# Page\n").unwrap();

        // sub/back -> root : following it would recurse forever.
        symlink(root.path(), sub.join("back")).unwrap();

        let pages = PagesService::build_pages_static(root.path(), PageType::Wiki, false)
            .expect("scan terminates and succeeds");

        assert!(
            pages.contains_key("sub/page"),
            "the real nested page is still found once"
        );
    }
}

impl PagesConfig {
    /// Getters for the private fields
    pub fn wiki_repo(&self) -> &Option<String> {
        &self.wiki_repo
    }

    pub fn site_repo(&self) -> &Option<String> {
        &self.site_repo
    }

    pub fn site_embed_index(&self) -> &str {
        &self.site_embed_index
    }

    pub fn wiki_auto_enabled(&self) -> bool {
        self.wiki_auto_enabled
    }

    pub fn wiki_period(&self) -> usize {
        self.wiki_period
    }

    pub fn wiki_readme(&self) -> bool {
        self.wiki_readme
    }

    pub fn site_auto_enabled(&self) -> bool {
        self.site_auto_enabled
    }

    pub fn site_period(&self) -> usize {
        self.site_period
    }

    pub fn site_readme(&self) -> bool {
        self.site_readme
    }

    /// Where the repositories are checked out. See the config field's own
    /// documentation for why this is not a constant.
    pub fn checkout_dir(&self) -> &str {
        &self.checkout_dir
    }

    /// How long any one git invocation may run before a refresh gives up.
    pub fn git_timeout_secs(&self) -> u64 {
        self.git_timeout_secs
    }

    pub fn user_readme(&self) -> bool {
        self.user_readme
    }

    pub fn wiki_link(&self) -> &crate::config::LinkLocation {
        &self.wiki_link
    }

    pub fn site_link(&self) -> &crate::config::LinkLocation {
        &self.site_link
    }

    pub fn wiki_repo_exists(&self) -> bool {
        self.wiki_repo.is_some()
    }

    pub fn site_repo_exists(&self) -> bool {
        self.site_repo.is_some()
    }
}

#[cfg(test)]
mod sync_tests {
    use super::*;

    /// How long a git call in these tests may take. Local repositories, so the
    /// number only matters on a machine under extreme load.
    const DEADLINE: Duration = Duration::from_secs(60);

    /// Run one git command in `cwd`, failing the test with git's own words.
    ///
    /// Through [`PagesService::run_git`] rather than spawning directly, for the
    /// reason `checks/tests/pages_git_never_blocks_the_runtime.rs` enforces:
    /// this file is allowed exactly one `.output()` site, so that "every git
    /// call here has a deadline" is a property of the code and not of whoever
    /// last added a call. A test helper with its own spawn would be the second,
    /// and the check cannot tell a helper from a handler -- nor should it have
    /// to.
    ///
    /// `git` is a runtime dependency of this service: it shells out to it, and
    /// both the shipping image and the stack's runtime image install it for that
    /// reason. So a test that needs it asks for nothing the deployment does not
    /// already require, and if it is missing the right outcome is a failure
    /// naming it rather than a skip.
    async fn git(cwd: &Path, args: &[&str]) {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(cwd).args(args);
        let out = PagesService::run_git(cmd, "test fixture", DEADLINE)
            .await
            .expect("git on PATH; the pages service shells out to it at runtime");
        assert!(
            out.status.success(),
            "git {args:?} in {cwd:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// Stage and commit whatever is in `path`. `init` also creates the
    /// repository; `init.defaultBranch` is set on the command rather than
    /// assumed, so the branch name does not depend on the machine's git
    /// configuration.
    async fn commit_everything(path: &Path, message: &str, init: bool) {
        if init {
            git(path, &["-c", "init.defaultBranch=main", "init", "-q"]).await;
            git(path, &["config", "user.email", "pages@test.invalid"]).await;
            git(path, &["config", "user.name", "Pages Test"]).await;
        }
        git(path, &["add", "-A"]).await;
        git(
            path,
            &["-c", "commit.gpgsign=false", "commit", "-q", "-m", message],
        )
        .await;
    }

    /// Build a repository at `path` holding exactly `files`, with a **brand new
    /// history** every time.
    ///
    /// The `remove_dir_all` is not a convenience, it is the subject: wiping the
    /// directory and running `git init` again produces exactly what a
    /// force-push, a squash, a `filter-repo` or a re-created repository leaves
    /// upstream -- commits with no ancestor in common with the ones a checkout
    /// holds. That is the state #157's `reset --hard HEAD` recovery could not
    /// leave, because it reset to the *local* commit and then ran the identical
    /// failing pull.
    async fn rebuild_repo(path: &Path, files: &[(&str, &str)]) {
        if path.exists() {
            fs::remove_dir_all(path).expect("clear the previous history");
        }
        fs::create_dir_all(path).expect("create the repository directory");
        for (name, body) in files {
            let file = path.join(name);
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent).expect("create the subdirectory");
            }
            fs::write(file, body).expect("write the fixture file");
        }
        commit_everything(path, "fixture", true).await;
    }

    /// #157: a checkout whose upstream history has been **replaced** must sync.
    ///
    /// The service pulled, and on failure ran `reset --hard HEAD` and pulled
    /// again. `HEAD` is the *local* commit, so after a history replacement the
    /// branches were left exactly as divergent as they were found, the retry ran
    /// the identical `git pull`, and it failed identically -- leaving the service
    /// serving zero pages and logging `Git pull failed even after reset: hint:
    /// You have divergent branches` on every refresh. Nothing in the repository
    /// noticed, because nothing had ever replaced a history under a checkout.
    #[tokio::test]
    async fn a_replaced_upstream_history_still_syncs() {
        let tmp = tempfile::tempdir().expect("a temp dir");
        let origin = tmp.path().join("origin");
        let checkout = tmp.path().join("checkout");
        let url = origin.to_str().expect("a utf-8 path").to_string();

        rebuild_repo(&origin, &[("A.md", "# A\n")]).await;
        PagesService::sync_repository_static(&url, &checkout, DEADLINE)
            .await
            .expect("the first sync clones");

        // Anti-vacuity. Without it every assertion below would also pass over a
        // checkout that never received the first history at all.
        assert!(
            checkout.join("A.md").exists(),
            "the clone did not land, so this test proves nothing about a replacement"
        );

        rebuild_repo(&origin, &[("B.md", "# B\n")]).await;
        PagesService::sync_repository_static(&url, &checkout, DEADLINE)
            .await
            .expect("a replaced history is a non-event for a mirror");

        // Asserted from both sides, because neither alone is enough: a sync that
        // succeeded and moved nothing passes the first, and one that emptied the
        // checkout passes the second.
        assert!(
            checkout.join("B.md").exists(),
            "the replacement history's page never arrived"
        );
        assert!(
            !checkout.join("A.md").exists(),
            "the replaced history is still checked out, so the working tree did not move"
        );
    }

    /// The ordinary case, which is every refresh that has ever worked. A fix for
    /// the rare one is worth nothing if it costs this.
    #[tokio::test]
    async fn an_ordinary_commit_still_arrives() {
        let tmp = tempfile::tempdir().expect("a temp dir");
        let origin = tmp.path().join("origin");
        let checkout = tmp.path().join("checkout");
        let url = origin.to_str().expect("a utf-8 path").to_string();

        rebuild_repo(&origin, &[("A.md", "# A\n")]).await;
        PagesService::sync_repository_static(&url, &checkout, DEADLINE)
            .await
            .expect("the first sync clones");
        assert!(checkout.join("A.md").exists(), "the clone did not land");

        // A fast-forward: the same history, one commit on top of it.
        fs::write(origin.join("C.md"), "# C\n").expect("write the new page");
        commit_everything(&origin, "a new page", false).await;

        PagesService::sync_repository_static(&url, &checkout, DEADLINE)
            .await
            .expect("an ordinary update syncs");

        assert!(
            checkout.join("C.md").exists(),
            "the new page did not arrive on a plain fast-forward"
        );
        assert!(
            checkout.join("A.md").exists(),
            "an unrelated page vanished on a fast-forward"
        );
    }

    /// The case the old recovery path *was* written for, which must not be
    /// traded away: a checkout somebody has edited by hand still syncs, and the
    /// edit does not survive. `reset --hard` to the remote covers it for the
    /// same reason it covers a replaced history -- the checkout is a mirror and
    /// holds nothing worth keeping.
    #[tokio::test]
    async fn a_locally_modified_checkout_is_overwritten() {
        let tmp = tempfile::tempdir().expect("a temp dir");
        let origin = tmp.path().join("origin");
        let checkout = tmp.path().join("checkout");
        let url = origin.to_str().expect("a utf-8 path").to_string();

        rebuild_repo(&origin, &[("A.md", "# A\n")]).await;
        PagesService::sync_repository_static(&url, &checkout, DEADLINE)
            .await
            .expect("the first sync clones");

        fs::write(checkout.join("A.md"), "# edited in the checkout\n")
            .expect("scribble on the mirror");

        fs::write(origin.join("A.md"), "# A, revised upstream\n").expect("revise upstream");
        commit_everything(&origin, "revise A", false).await;

        PagesService::sync_repository_static(&url, &checkout, DEADLINE)
            .await
            .expect("a dirty mirror syncs");

        let served = fs::read_to_string(checkout.join("A.md")).expect("the page is readable");
        assert_eq!(
            served, "# A, revised upstream\n",
            "the checkout kept a local edit instead of the upstream content"
        );
    }
}

#[cfg(test)]
mod site_asset_tests {
    use super::*;

    #[test]
    fn relative_images_point_at_the_asset_route_from_the_page_folder() {
        let html = r#"<p><img src="images/map.png" alt="m"> <img src="./a/b.jpg" alt=""> <img src="../top.png" alt=""></p>"#;
        assert_eq!(
            PagesService::fix_image_sources(html, "ABOUT.md"),
            r#"<p><img src="/api/pages/page-asset/images/map.png" alt="m"> <img src="/api/pages/page-asset/a/b.jpg" alt=""> <img src="../top.png" alt=""></p>"#,
            "at the root, `..` climbs out of the repository and is left alone",
        );
        assert_eq!(
            PagesService::fix_image_sources(r#"<img src="../top.png" alt="">"#, "guides/BUILD.md"),
            r#"<img src="/api/pages/page-asset/top.png" alt="">"#,
        );
        assert_eq!(
            PagesService::fix_image_sources(r#"<img src="pics/x.png" alt="">"#, "guides/BUILD.md"),
            r#"<img src="/api/pages/page-asset/guides/pics/x.png" alt="">"#,
        );
    }

    #[test]
    fn absolute_and_data_sources_are_left_alone() {
        for src in [
            "https://example.org/x.png",
            "//cdn.example/x.png",
            "/images/x.png",
            "data:image/png;base64,AAAA",
            "",
        ] {
            let html = format!(r#"<img src="{src}" alt="">"#);
            assert_eq!(
                PagesService::fix_image_sources(&html, "ABOUT.md"),
                html,
                "{src}"
            );
        }
    }

    #[test]
    fn a_site_page_built_from_disk_has_its_images_rewritten_and_a_wiki_page_does_not() {
        let root = tempfile::tempdir().expect("a temp dir");
        let md = root.path().join("ABOUT.md");
        fs::write(&md, "# About\n\n![Map](images/map.png)\n").unwrap();
        let site = PagesService::build_page_static(&md, root.path(), PageType::Site).unwrap();
        assert!(
            site.html_content
                .contains(r#"src="/api/pages/page-asset/images/map.png""#),
            "{}",
            site.html_content
        );
        let wiki = PagesService::build_page_static(&md, root.path(), PageType::Wiki).unwrap();
        assert!(
            wiki.html_content.contains(r#"src="images/map.png""#),
            "{}",
            wiki.html_content
        );
    }

    #[test]
    fn an_image_in_the_checkout_is_served_with_its_type() {
        let root = tempfile::tempdir().expect("a temp dir");
        fs::create_dir(root.path().join("images")).unwrap();
        fs::write(root.path().join("images/map.png"), b"PNGDATA").unwrap();
        fs::write(root.path().join("images/door.JPG"), b"JPEGDATA").unwrap();
        assert_eq!(
            site_asset_from(root.path(), "images/map.png"),
            Some((b"PNGDATA".to_vec(), "image/png"))
        );
        assert_eq!(
            site_asset_from(root.path(), "images/door.JPG"),
            Some((b"JPEGDATA".to_vec(), "image/jpeg"))
        );
    }

    #[test]
    fn anything_but_a_plain_image_inside_the_checkout_is_refused() {
        let root = tempfile::tempdir().expect("a temp dir");
        let outside = tempfile::tempdir().expect("a second temp dir");
        fs::create_dir(root.path().join("images")).unwrap();
        fs::create_dir(root.path().join(".git")).unwrap();
        fs::write(root.path().join(".git/x.png"), b"x").unwrap();
        fs::write(root.path().join("images/evil.svg"), b"<svg/>").unwrap();
        fs::write(root.path().join("ABOUT.md"), b"# a").unwrap();
        fs::write(root.path().join("images/noext"), b"x").unwrap();
        fs::write(outside.path().join("secret.png"), b"SECRET").unwrap();
        fs::write(
            root.path().join("images/big.png"),
            vec![0u8; 5 * 1024 * 1024 + 1],
        )
        .unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                outside.path().join("secret.png"),
                root.path().join("images/link.png"),
            )
            .unwrap();
            std::os::unix::fs::symlink(outside.path(), root.path().join("linkdir")).unwrap();
        }
        for rel in [
            "",
            "/etc/passwd.png",
            "../secret.png",
            "images/../../secret.png",
            "images/./map.png",
            "images//map.png",
            ".git/x.png",
            "images\\map.png",
            "images/evil.svg",
            "ABOUT.md",
            "images/noext",
            "images/missing.png",
            "images",
            "images/big.png",
            "images/link.png",
            "linkdir/secret.png",
        ] {
            assert_eq!(
                site_asset_from(root.path(), rel),
                None,
                "{rel:?} must be refused"
            );
        }
    }
}
