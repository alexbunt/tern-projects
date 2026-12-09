use crate::library::{self, Library};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, Metadata, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS git_workspaces(
        id TEXT PRIMARY KEY, project_id INTEGER REFERENCES projects(id) ON DELETE RESTRICT,
        record TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS git_workspace_sessions(
        workspace_id TEXT PRIMARY KEY REFERENCES git_workspaces(id),
        session_id TEXT NOT NULL UNIQUE, name TEXT NOT NULL UNIQUE
    );
    CREATE TABLE IF NOT EXISTS git_workspace_session_claims(
        workspace_id TEXT PRIMARY KEY REFERENCES git_workspaces(id), owner TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS git_workspace_chats(
        uid TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES git_workspaces(id)
    );";

#[derive(Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Session {
    id: String,
    name: String,
}

pub enum Operation {
    List,
    Get(String),
    Create { id: String, name: String, project_id: String },
    Retry(String),
    Rename { id: String, name: String },
    ClaimSession { id: String, owner: String, expected: Option<Session> },
    BindSession { id: String, owner: String, session: Option<Session>, expected: Option<Session> },
    ReleaseSession { id: String, owner: String },
    BindChat { id: String, uid: String },
    LaunchPlan { id: String, harness: String },
    ResumePlan { id: String, uid: String },
    Inspect(String),
    RemovePreview { id: String, live_cwds: Option<Vec<String>> },
    Remove { id: String, confirmation: String, live_cwds: Vec<String> },
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum Phase { Incomplete, Ready, Removing, Removed }

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum RepoPhase { Pending, Creating, Ready, Removing, Removed }

#[derive(Deserialize, Serialize, PartialEq, Eq)]
struct Fingerprint {
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    created: Option<std::time::SystemTime>,
}

impl Fingerprint {
    fn of(m: &Metadata) -> Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        let created = m.created().ok();
        #[cfg(not(unix))]
        ensure!(created.is_some(), "filesystem cannot identify worktrees reliably");
        Ok(Self {
            #[cfg(unix)]
            device: m.dev(),
            #[cfg(unix)]
            inode: m.ino(),
            created,
        })
    }
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
struct Identity {
    admin_dir: PathBuf,
    admin: Fingerprint,
    checkout: Fingerprint,
}

#[derive(Deserialize, Serialize)]
struct Repository {
    source: PathBuf,
    git_dir: PathBuf,
    source_identity: Fingerprint,
    path: PathBuf,
    branch: String,
    base_commit: String,
    state: RepoPhase,
    identity: Option<Identity>,
    removing_head: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Workspace {
    id: String,
    name: String,
    project_id: String,
    primary_dir: PathBuf,
    mapped_dirs: Vec<PathBuf>,
    state: Phase,
    error: Option<String>,
    repositories: Vec<Repository>,
    creation_nonce: String,
}

impl Workspace {
    fn active(&self) -> Result<()> {
        ensure!(self.state != Phase::Removed, "workspace has been removed");
        Ok(())
    }

    fn save(&self, lib: &Library) -> Result<()> {
        let project_id = (self.state != Phase::Removed).then(|| library::id(&self.project_id)).transpose()?;
        lib.conn.execute(
            "UPDATE git_workspaces SET record=?,project_id=? WHERE id=?",
            params![serde_json::to_string(self)?, project_id, self.id],
        )?;
        Ok(())
    }

    fn value(&self, lib: &Library) -> Result<Value> {
        let mut value = serde_json::to_value(self)?;
        value.as_object_mut().unwrap().remove("creation_nonce");
        for repo in value["repositories"].as_array_mut().unwrap() {
            let repo = repo.as_object_mut().unwrap();
            repo.remove("identity");
            repo.remove("removing_head");
            repo.remove("source_identity");
        }
        value["session"] = json!(session(lib, &self.id)?);
        value["session_claim"] = json!(claim(lib, &self.id)?);
        let mut stmt = lib.conn.prepare("SELECT uid FROM git_workspace_chats WHERE workspace_id=? ORDER BY uid")?;
        let chats = stmt.query_map([&self.id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        value["chats"] = json!(chats);
        Ok(value)
    }

    fn response(&self, lib: &Library) -> Result<Value> {
        Ok(json!({"workspace": self.value(lib)?}))
    }
}

fn registry_exists(lib: &Library) -> Result<bool> {
    Ok(lib.conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='git_workspaces')",
        [], |r| r.get(0),
    )?)
}

fn find(lib: &Library, id: &str) -> Result<Option<Workspace>> {
    if !registry_exists(lib)? { return Ok(None); }
    lib.conn.query_row("SELECT record FROM git_workspaces WHERE id=?", [id], |r| r.get::<_, String>(0))
        .optional()?.map(|record| serde_json::from_str(&record).context("invalid workspace record")).transpose()
}

fn get(lib: &Library, id: &str) -> Result<Workspace> {
    find(lib, id)?.context("workspace no longer exists")
}

fn session(lib: &Library, id: &str) -> Result<Option<Session>> {
    Ok(lib.conn.query_row(
        "SELECT session_id,name FROM git_workspace_sessions WHERE workspace_id=?", [id],
        |r| Ok(Session { id: r.get(0)?, name: r.get(1)? }),
    ).optional()?)
}

fn claim(lib: &Library, id: &str) -> Result<Option<String>> {
    Ok(lib.conn.query_row(
        "SELECT owner FROM git_workspace_session_claims WHERE workspace_id=?", [id], |r| r.get(0),
    ).optional()?)
}

fn name(value: &str) -> Result<&str> {
    let value = value.trim();
    ensure!(!value.is_empty() && value.chars().count() <= 120 && !value.chars().any(char::is_control),
        "workspace name must contain 1–120 characters without control characters");
    Ok(value)
}

fn validate_id(id: &str) -> Result<()> {
    ensure!((8..=64).contains(&id.len()) && id.as_bytes()[0].is_ascii_alphanumeric()
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'), "invalid workspace ID");
    Ok(())
}

fn git_output(path: &Path, args: &[&str]) -> Result<Output> {
    let mut cmd = Command::new("git");
    cmd.args(["--no-replace-objects", "--no-optional-locks", "-c", "core.fsmonitor=false", "-C"]).arg(path).args(args)
        .stdin(Stdio::null());
    // Do not inherit an alternate Git repository, index, ref namespace or injected config.
    for (key, _) in std::env::vars_os() {
        let key = key.to_string_lossy();
        if key.starts_with("GIT_CONFIG") || key.starts_with("GIT_TRACE") || matches!(key.as_ref(),
            "GIT_DIR" | "GIT_WORK_TREE" | "GIT_INDEX_FILE" | "GIT_COMMON_DIR" | "GIT_NAMESPACE"
            | "GIT_OBJECT_DIRECTORY" | "GIT_ALTERNATE_OBJECT_DIRECTORIES" | "GIT_SHALLOW_FILE"
            | "GIT_REPLACE_REF_BASE" | "GIT_GRAFT_FILE" | "GIT_IMPLICIT_WORK_TREE"
            | "GIT_CEILING_DIRECTORIES" | "GIT_DISCOVERY_ACROSS_FILESYSTEM" | "GIT_PREFIX"
            | "GIT_INTERNAL_SUPER_PREFIX" | "GIT_QUARANTINE_PATH") {
            cmd.env_remove(key.as_ref());
        }
    }
    cmd.env("GIT_NO_LAZY_FETCH", "1").env("GIT_TERMINAL_PROMPT", "0")
        .output().context("cannot run git")
}

fn checked(output: Output, args: &[&str]) -> Result<Vec<u8>> {
    ensure!(output.status.success(), "git {}: {}", args[0], String::from_utf8_lossy(&output.stderr).trim());
    Ok(output.stdout)
}

fn git(path: &Path, args: &[&str]) -> Result<Vec<u8>> {
    checked(git_output(path, args)?, args)
}

fn inspect_git(path: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = git_output(path, args)?;
    ensure!(out.stderr.is_empty(), "git {}: {}", args[0], String::from_utf8_lossy(&out.stderr).trim());
    checked(out, args)
}

fn worktree_status(path: &Path) -> Result<Vec<u8>> {
    inspect_git(path, &["status", "--porcelain=v1", "-z", "--untracked-files=all", "--ignore-submodules=none", "--no-renames"])
}

fn line(path: &Path, args: &[&str]) -> Result<String> {
    let mut bytes = git(path, args)?;
    if bytes.last() == Some(&b'\n') { bytes.pop(); }
    Ok(String::from_utf8(bytes)?)
}

fn git_path(path: &Path, flag: &str) -> Result<PathBuf> {
    Ok(fs::canonicalize(line(path, &["rev-parse", "--path-format=absolute", flag])?)?)
}

fn head(path: &Path) -> Result<String> {
    line(path, &["rev-parse", "--verify", "HEAD^{commit}"])
}

fn as_text(path: &Path) -> Result<&str> {
    path.to_str().context("workspace paths must be valid UTF-8")
}

fn metadata(path: &Path) -> Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("checking {}", path.display())),
    }
}

fn managed_parent(db: &Path, id: &str) -> Result<PathBuf> {
    let storage = fs::canonicalize(library::path(db).parent().context("missing library parent")?)?;
    // Never place worktrees in a worktree that happens to contain the data directory.
    for ancestor in storage.ancestors() {
        ensure!(metadata(&ancestor.join(".git"))?.is_none(),
            "workspace storage is inside a Git worktree: {}", ancestor.display());
    }
    let root = storage.join("git-workspaces");
    let parent = root.join(id);
    for dir in [&root, &parent] {
        if let Some(meta) = metadata(dir)? {
            ensure!(meta.is_dir() && fs::canonicalize(dir)? == *dir,
                "workspace storage has changed: {}", dir.display());
        }
        as_text(dir)?;
    }
    Ok(parent)
}

fn check_outside(parent: &Path, source: &Path, common: &Path) -> Result<()> {
    ensure!(![source, common].into_iter().any(|p| parent.starts_with(p) || p.starts_with(parent)),
        "workspace storage overlaps source repository {}", source.display());
    Ok(())
}

fn refname(repo: &Repository) -> String { format!("refs/heads/{}", repo.branch) }

fn branch_commit(repo: &Repository) -> Result<Option<String>> {
    let reference = refname(repo);
    let args = ["show-ref", "--verify", "--quiet", &reference];
    let out = git_output(&repo.source, &args)?;
    if out.status.code() == Some(1) { return Ok(None); }
    checked(out, &args)?;
    Ok(Some(line(&repo.source, &["rev-parse", "--verify", &format!("{reference}^{{commit}}")])?))
}

fn verify_pending_branch(repo: &Repository, nonce: &str, commit: &str) -> Result<()> {
    let reflog = git(&repo.source, &["reflog", "show", "--format=%H%x00%gs", &refname(repo)])?;
    let entry = format!("{}\0create tern workspace {nonce}", repo.base_commit);
    ensure!(commit == repo.base_commit && reflog.split(|b| *b == b'\n').any(|line| line == entry.as_bytes()),
        "branch already exists and does not match the saved creation plan: {}", repo.branch);
    Ok(())
}

fn verify_source(repo: &Repository) -> Result<()> {
    ensure!(git_path(&repo.source, "--show-toplevel")? == repo.source
        && git_path(&repo.source, "--git-common-dir")? == repo.git_dir,
        "source repository identity changed: {}", repo.source.display());
    ensure!(Fingerprint::of(&fs::metadata(&repo.git_dir)?)? == repo.source_identity,
        "source repository was replaced: {}", repo.source.display());
    Ok(())
}

fn registration(repo: &Repository) -> Result<Option<(String, bool)>> {
    verify_source(repo)?;
    let listing = inspect_git(&repo.source, &["worktree", "list", "--porcelain", "-z"])?;
    let path = as_text(&repo.path)?.as_bytes();
    let mut registration = None;
    let mut fields = listing.split(|b| *b == 0);
    while let Some(field) = fields.next() {
        if field.strip_prefix(b"worktree ") != Some(path) { continue; }
        ensure!(registration.is_none(), "duplicate worktree registration");
        let mut branch = "";
        let mut unavailable = false;
        for field in fields.by_ref().take_while(|field| !field.is_empty()) {
            if let Some(value) = field.strip_prefix(b"branch ") { branch = std::str::from_utf8(value)?; }
            if field.starts_with(b"locked") || field.starts_with(b"prunable") { unavailable = true; }
        }
        registration = Some((branch.to_owned(), unavailable));
    }
    Ok(registration)
}

fn vacant(repo: &Repository) -> Result<bool> {
    Ok(metadata(&repo.path)?.is_none() && registration(repo)?.is_none())
}

fn preflight(db: &Path, id: &str, name: &str, project: &library::Project, creation_nonce: String) -> Result<Workspace> {
    let parent = managed_parent(db, id)?;
    ensure!(metadata(&parent)?.is_none(), "workspace directory already exists: {}", parent.display());
    let mut repositories: Vec<Repository> = Vec::new();
    let mut mapped_dirs = Vec::with_capacity(project.folders.len());
    for folder in &project.folders {
        let mapped = (|| -> Result<PathBuf> {
            let canonical = fs::canonicalize(folder)?;
            ensure!(canonical.is_dir(), "not a directory");
            let source = git_path(&canonical, "--show-toplevel")?;
            let common = git_path(&canonical, "--git-common-dir")?;
            as_text(&source)?;
            as_text(&common)?;
            check_outside(&parent, &source, &common)?;
            let base = head(&canonical).context("HEAD is not a committed revision")?;
            let relative = canonical.strip_prefix(&source).context("folder is outside its Git root")?;
            let index = repositories.iter().position(|r| r.git_dir == common);
            if let Some(index) = index {
                let previous = &repositories[index];
                ensure!(previous.base_commit == base, "ambiguous HEAD for linked checkouts of {}: {} vs {}",
                    previous.source.display(), previous.base_commit, base);
            }
            if !relative.as_os_str().is_empty() {
                let object = format!("{base}:{}", as_text(relative)?);
                ensure!(line(&canonical, &["cat-file", "-t", &object]).as_deref().ok() == Some("tree"),
                    "mapped directory is absent at commit {base}");
            }
            let map = |path: &Path| {
                if relative.as_os_str().is_empty() { path.to_path_buf() } else { path.join(relative) }
            };
            if let Some(index) = index {
                return Ok(map(&repositories[index].path));
            }
            let path = parent.join(format!("repo-{}", repositories.len() + 1));
            let mapped = map(&path);
            repositories.push(Repository {
                source_identity: Fingerprint::of(&fs::metadata(&common)?)?,
                source, git_dir: common, path,
                branch: format!("tern-workspace/{id}"), base_commit: base,
                state: RepoPhase::Pending, identity: None, removing_head: None,
            });
            Ok(mapped)
        })().with_context(|| format!("project folder {folder}"))?;
        if !mapped_dirs.contains(&mapped) { mapped_dirs.push(mapped); }
    }
    for repo in &repositories {
        (|| -> Result<()> {
            ensure!(vacant(repo)?, "worktree path is occupied: {}", repo.path.display());
            ensure!(branch_commit(repo)?.is_none(), "branch already exists: {}", repo.branch);
            Ok(())
        })().with_context(|| format!("project folder {}", repo.source.display()))?;
    }
    let primary_dir = mapped_dirs.first().context("project has no folders")?.clone();
    Ok(Workspace { id: id.to_owned(), name: name.to_owned(), project_id: project.id.clone(), primary_dir,
        mapped_dirs, state: Phase::Incomplete, error: None, repositories, creation_nonce })
}

fn checkout_identity(repo: &Repository) -> Result<(Identity, String, bool)> {
    let checkout = metadata(&repo.path)?.context("worktree is missing")?;
    ensure!(checkout.is_dir() && fs::canonicalize(&repo.path)? == repo.path,
        "worktree path changed or is a symlink");
    let gitfile = repo.path.join(".git");
    ensure!(metadata(&gitfile)?.is_some_and(|m| m.is_file()), "not a linked worktree");
    ensure!(git_path(&repo.path, "--show-toplevel")? == repo.path
        && git_path(&repo.path, "--git-common-dir")? == repo.git_dir, "worktree repository identity changed");
    let admin_dir = git_path(&repo.path, "--absolute-git-dir")?;
    ensure!(admin_dir.parent() == Some(repo.git_dir.join("worktrees").as_path()), "unexpected worktree administrative directory");
    let backlink = fs::read_to_string(admin_dir.join("gitdir"))?;
    let backlink = admin_dir.join(backlink.strip_suffix('\n').unwrap_or(&backlink));
    ensure!(fs::canonicalize(backlink)? == gitfile, "worktree administrative backlink changed");
    let (branch, unavailable) = registration(repo)?.context("worktree is not registered")?;
    ensure!(branch == refname(repo) && line(&repo.path, &["symbolic-ref", "HEAD"])? == branch,
        "worktree no longer owns its recorded branch");
    let identity = Identity { admin: Fingerprint::of(&fs::metadata(&admin_dir)?)?, checkout: Fingerprint::of(&checkout)?, admin_dir };
    if let Some(expected) = &repo.identity {
        ensure!(identity == *expected, "worktree identity changed");
    }
    Ok((identity, head(&repo.path)?, unavailable))
}

fn create_missing(db: &Path, lib: &Library, mut workspace: Workspace) -> Result<Value> {
    ensure!(matches!(workspace.state, Phase::Incomplete | Phase::Ready), "workspace is being removed or has been removed");
    if workspace.state == Phase::Ready {
        mapped_folders(&workspace)?;
        return workspace.response(lib);
    }
    let result = (|| -> Result<()> {
        let parent = managed_parent(db, &workspace.id)?;
        for index in 0..workspace.repositories.len() {
            let repo = &workspace.repositories[index];
            let identify = (|| -> Result<Option<Identity>> {
                verify_source(repo)?;
                check_outside(&parent, &repo.source, &repo.git_dir)?;
                ensure!(repo.path.parent() == Some(&parent), "worktree storage moved");
                match repo.state {
                    RepoPhase::Ready => { checkout_identity(repo)?; Ok(None) }
                    RepoPhase::Creating if !vacant(repo)? => {
                        let commit = branch_commit(repo)?.context("unfinished checkout branch is missing")?;
                        verify_pending_branch(repo, &workspace.creation_nonce, &commit)?;
                        let (identity, head, _) = checkout_identity(repo)?;
                        ensure!(head == repo.base_commit, "unfinished checkout is not at the recorded base commit");
                        ensure!(worktree_status(&repo.path)?.is_empty(), "unfinished checkout is not clean; cannot verify it completed");
                        Ok(Some(identity))
                    }
                    RepoPhase::Pending | RepoPhase::Creating => {
                        ensure!(vacant(repo)?, "worktree path is occupied");
                        if let Some(commit) = branch_commit(repo)? {
                            ensure!(repo.state == RepoPhase::Creating, "branch already exists: {}", repo.branch);
                            verify_pending_branch(repo, &workspace.creation_nonce, &commit)?;
                        }
                        ensure!(line(&repo.source, &["rev-parse", "--verify", &format!("{}^{{commit}}", repo.base_commit)])? == repo.base_commit,
                            "recorded base commit is unavailable");
                        Ok(None)
                    }
                    _ => bail!("invalid worktree creation state"),
                }
            })().with_context(|| format!("worktree {}", repo.path.display()))?;
            if repo.state == RepoPhase::Ready { continue; }
            let identity = match identify {
                Some(identity) => identity,
                None => {
                    workspace.repositories[index].state = RepoPhase::Creating;
                    workspace.save(lib)?;
                    let repo = &workspace.repositories[index];
                    (|| -> Result<Identity> {
                        fs::create_dir_all(&parent)?;
                        if let Some(commit) = branch_commit(repo)? {
                            verify_pending_branch(repo, &workspace.creation_nonce, &commit)?;
                        } else {
                            // An absent-ref compare-and-swap cannot overwrite a collision. The
                            // reflog marks our branch if Git stops between creating it and checkout.
                            let message = format!("create tern workspace {}", workspace.creation_nonce);
                            git(&repo.source, &["update-ref", "--create-reflog", "-m", &message, &refname(repo), &repo.base_commit, ""])?;
                        }
                        git(&repo.source, &["worktree", "add", "--", as_text(&repo.path)?, &repo.branch])?;
                        let (identity, head, _) = checkout_identity(repo)?;
                        ensure!(head == repo.base_commit, "created checkout is not at the recorded base commit");
                        Ok(identity)
                    })().with_context(|| format!("worktree {}", repo.path.display()))?
                }
            };
            workspace.repositories[index].state = RepoPhase::Ready;
            workspace.repositories[index].identity = Some(identity);
            workspace.save(lib)?;
        }
        for dir in &workspace.mapped_dirs {
            ensure!(dir.is_dir() && fs::canonicalize(dir)? == *dir, "mapped directory is unavailable: {}", dir.display());
        }
        Ok(())
    })();
    match result {
        Ok(()) => { workspace.state = Phase::Ready; workspace.error = None; }
        Err(e) => workspace.error = Some(format!("{e:#}")),
    }
    workspace.save(lib)?;
    workspace.response(lib)
}

#[derive(Serialize)]
struct Inspection<'a> {
    path: &'a Path,
    branch: &'a str,
    state: RepoPhase,
    head: Option<String>,
    dirty: Option<bool>,
    commits_since_base: Option<u64>,
    outgoing: Option<u64>,
    publication: &'static str,
    ignored: Option<usize>,
    error: Option<String>,
    can_remove: bool,
}

struct Observed<'a> {
    public: Inspection<'a>,
    identity_verified: bool,
    // Ignored paths are part of the confirmation, even if their count did not change.
    ignored_digest: Option<String>,
}

fn digest(bytes: &[u8]) -> String { format!("{:x}", Sha256::digest(bytes)) }

fn observe(repo: &Repository) -> Observed<'_> {
    let mut info = Inspection { path: &repo.path, branch: &repo.branch, state: repo.state, head: None,
        dirty: None, commits_since_base: None, outgoing: None, publication: "unknown", ignored: None, error: None, can_remove: false };
    let mut ignored_digest = None;
    let mut identity_verified = false;
    let result = (|| -> Result<()> {
        match repo.state {
            RepoPhase::Removed => return Ok(()),
            RepoPhase::Pending | RepoPhase::Creating if vacant(repo)? => {
                info.can_remove = true;
                return Ok(());
            }
            RepoPhase::Pending | RepoPhase::Creating => bail!("unfinished or conflicting worktree; retry creation to verify it"),
            RepoPhase::Removing if vacant(repo)? => {
                ensure!(branch_commit(repo)? == repo.removing_head && repo.removing_head.is_some(),
                    "missing worktree and its preserved branch could not be verified");
                info.can_remove = true;
                return Ok(());
            }
            _ => {}
        }
        let (_, head, unavailable) = checkout_identity(repo)?;
        identity_verified = true;
        let status = worktree_status(&repo.path)?;
        // Git can hide edits on assume-unchanged / skip-worktree index entries.
        let flags = inspect_git(&repo.path, &["ls-files", "-v", "-z"])?;
        let hidden = flags.split(|b| *b == 0).any(|entry| entry.first().is_some_and(|b| *b == b'S' || b.is_ascii_lowercase()));
        let ignored = inspect_git(&repo.path, &["ls-files", "--others", "--ignored", "--exclude-standard", "-z"])?;
        info.dirty = Some(!status.is_empty() || hidden);
        info.commits_since_base = Some(line(&repo.path, &["rev-list", "--count", &format!("{}..{head}", repo.base_commit)])?.parse()?);
        info.outgoing = line(&repo.path, &["rev-parse", "--verify", "@{upstream}^{commit}"]).ok()
            .and_then(|upstream| line(&repo.path, &["rev-list", "--count", &format!("{upstream}..{head}")]).ok())
            .and_then(|count| count.parse().ok());
        info.head = Some(head);
        info.ignored = Some(ignored.iter().filter(|b| **b == 0).count());
        ignored_digest = Some(digest(&ignored));
        ensure!(!unavailable, "worktree is locked or marked prunable");
        ensure!(!hidden, "worktree has assume-unchanged or skip-worktree files; cleanliness cannot be verified");
        info.can_remove = status.is_empty();
        Ok(())
    })();
    if let Err(e) = result { info.error = Some(format!("{e:#}")); }
    Observed { public: info, ignored_digest, identity_verified }
}

fn mapped_available(dir: &Path, repo: &Repository) -> bool {
    dir.starts_with(&repo.path) && dir.is_dir() && fs::canonicalize(dir).is_ok_and(|path| path == dir)
}

fn mapped_folders(workspace: &Workspace) -> Result<Vec<String>> {
    ensure!(workspace.state == Phase::Ready, "workspace is not ready");
    for repo in &workspace.repositories {
        checkout_identity(repo).with_context(|| format!("validating worktree {}", repo.path.display()))?;
    }
    workspace.mapped_dirs.iter().map(|dir| {
        ensure!(workspace.repositories.iter().any(|repo| mapped_available(dir, repo)),
            "mapped worktree directory is unavailable: {}", dir.display());
        Ok(as_text(dir)?.to_owned())
    }).collect()
}

fn preview<'a>(lib: &Library, workspace: &'a Workspace) -> Result<(Value, Vec<Observed<'a>>)> {
    let rows: Vec<_> = workspace.repositories.iter().map(observe).collect();
    let repositories: Vec<_> = rows.iter().map(|row| &row.public).collect();
    let state = workspace.value(lib)?;
    let can_remove = workspace.state != Phase::Removed && state["session"].is_null() && state["session_claim"].is_null()
        && rows.iter().all(|row| row.public.can_remove || row.public.state == RepoPhase::Removed);
    let confirmation = can_remove.then(|| digest(json!([
        workspace.id, repositories, rows.iter().map(|row| &row.ignored_digest).collect::<Vec<_>>()
    ]).to_string().as_bytes()));
    let primary_available = workspace.state == Phase::Ready
        && workspace.repositories.iter().zip(&rows).any(|(repo, row)| {
            row.identity_verified && mapped_available(&workspace.primary_dir, repo)
        });
    let value = json!({"workspace": state, "repositories": repositories, "primary_available": primary_available,
        "can_remove": can_remove, "confirmation": confirmation});
    Ok((value, rows))
}

fn validate_live_cwds(workspace: &Workspace, live_cwds: &[String]) -> Result<()> {
    for cwd in live_cwds {
        ensure!(Path::new(cwd).is_absolute(), "live pane cwd is not absolute: {cwd}");
        let canonical = fs::canonicalize(cwd).with_context(|| format!("cannot verify live pane cwd {cwd}"))?;
        ensure!(canonical.is_dir() || canonical.is_file(), "live pane path is not a regular file or directory: {cwd}");
        ensure!(!workspace.repositories.iter().any(|repo| canonical.starts_with(&repo.path)
            || Path::new(cwd).starts_with(&repo.path)), "live pane uses workspace worktree: {cwd}");
    }
    Ok(())
}

fn remove(lib: &Library, mut workspace: Workspace, confirmation: &str, live_cwds: &[String]) -> Result<Value> {
    if workspace.state == Phase::Removed { return workspace.response(lib); }
    validate_live_cwds(&workspace, live_cwds)?;
    let (current, observations) = preview(lib, &workspace)?;
    let observations: Vec<_> = observations.into_iter().map(|row| (row.public.head, row.ignored_digest)).collect();
    ensure!(current["can_remove"] == true, "workspace removal is blocked; check the session and worktree preview");
    ensure!(current["confirmation"].as_str() == Some(confirmation), "worktrees changed; refresh the removal preview");
    workspace.state = Phase::Removing;
    workspace.error = None;
    workspace.save(lib)?;
    for (index, (head, ignored_digest)) in observations.into_iter().enumerate() {
        if workspace.repositories[index].state == RepoPhase::Removed { continue; }
        let result = (|| -> Result<()> {
            if let Some(head) = &head {
                workspace.repositories[index].state = RepoPhase::Removing;
                workspace.repositories[index].removing_head = Some(head.clone());
                workspace.save(lib)?;
            }
            validate_live_cwds(&workspace, live_cwds)?;
            let repo = &workspace.repositories[index];
            let rechecked = observe(repo);
            ensure!(rechecked.public.can_remove && rechecked.public.head == head
                && rechecked.ignored_digest == ignored_digest, "worktree changed; refresh the removal preview");
            if head.is_some() {
                git(&repo.source, &["worktree", "remove", "--", as_text(&repo.path)?])?;
                ensure!(vacant(repo)? && branch_commit(repo)? == repo.removing_head,
                    "Git did not leave the expected worktree and branch state");
            }
            workspace.repositories[index].state = RepoPhase::Removed;
            workspace.save(lib)?;
            Ok(())
        })();
        if let Err(e) = result {
            workspace.error = Some(format!("worktree {}: {e:#}", workspace.repositories[index].path.display()));
            workspace.save(lib)?;
            return workspace.response(lib);
        }
    }
    workspace.state = Phase::Removed;
    workspace.save(lib)?;
    workspace.response(lib)
}

fn operation_lock(db: &Path) -> Result<fs::File> {
    // Keep each Git side effect and its durable transition under the same lock.
    let lock = OpenOptions::new().write(true).create(true).truncate(false)
        .open(library::path(db).with_extension("git-workspaces.lock"))?;
    fs2::FileExt::lock_exclusive(&lock).context("locking Git workspace operations")?;
    Ok(lock)
}

pub fn associate_indexed_chats(db: &Path, index: &rusqlite::Connection) -> Result<()> {
    if !library::path(db).is_file() { return Ok(()); }
    let lib = Library::open(db)?;
    if !registry_exists(&lib)? { return Ok(()); }
    let _lock = operation_lock(db)?;
    let mut workspace_records = lib.conn.prepare("SELECT record FROM git_workspaces WHERE project_id IS NOT NULL")?;
    let mut records = workspace_records.query([])?;
    let mut sessions = index.prepare("SELECT uid,cwd FROM sessions WHERE worktree_root=?")?;
    let mut associated = lib.conn.prepare("SELECT 1 FROM git_workspace_chats WHERE uid=?")?;
    let mut bind = lib.conn.prepare("INSERT INTO git_workspace_chats VALUES(?,?)")?;
    while let Some(row) = records.next()? {
        let workspace: Workspace = serde_json::from_str(&row.get::<_, String>(0)?)?;
        if workspace.state != Phase::Ready { continue; }
        for repo in &workspace.repositories {
            let mut candidates = sessions.query([as_text(&repo.path)?])?;
            let mut verified = false;
            while let Some(row) = candidates.next()? {
                let uid: String = row.get(0)?;
                if associated.exists([&uid])? { continue; }
                let cwd: String = row.get(1)?;
                if !fs::canonicalize(cwd).is_ok_and(|path| path.is_dir() && path.starts_with(&repo.path)) { continue; }
                if !verified {
                    if checkout_identity(repo).is_err() { break; }
                    verified = true;
                }
                bind.execute(params![uid, workspace.id])?;
            }
        }
    }
    Ok(())
}

pub fn dispatch(db: &Path, home: &Path, op: Operation) -> Result<Value> {
    let lib = Library::open(db)?;
    let _lock = operation_lock(db)?;
    match op {
        Operation::List => {
            let mut workspaces = Vec::new();
            let mut removed_chat_uids = Vec::new();
            if registry_exists(&lib)? {
                let mut stmt = lib.conn.prepare("SELECT record FROM git_workspaces WHERE project_id IS NOT NULL ORDER BY rowid")?;
                let mut records = stmt.query([])?;
                while let Some(row) = records.next()? {
                    let workspace: Workspace = serde_json::from_str(&row.get::<_, String>(0)?)?;
                    workspaces.push(workspace.value(&lib)?);
                }
                let mut stmt = lib.conn.prepare(
                    "SELECT c.uid FROM git_workspace_chats c JOIN git_workspaces w ON w.id=c.workspace_id
                     WHERE w.project_id IS NULL ORDER BY c.uid",
                )?;
                removed_chat_uids = stmt.query_map([], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
            }
            Ok(json!({"workspaces": workspaces, "removed_chat_uids": removed_chat_uids}))
        }
        Operation::Get(id) => get(&lib, &id)?.response(&lib),
        Operation::Create { id, name: label, project_id } => {
            validate_id(&id)?;
            let label = name(&label)?;
            if let Some(existing) = find(&lib, &id)? {
                ensure!(existing.project_id == project_id, "workspace ID belongs to another project");
                return existing.response(&lib);
            }
            let project = lib.project(&project_id)?;
            let nonce = lib.conn.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
            let workspace = preflight(db, &id, label, &project, nonce)?;
            let tx = lib.conn.unchecked_transaction()?;
            tx.execute_batch(SCHEMA)?;
            let folders = {
                let mut stmt = tx.prepare("SELECT path FROM project_folders WHERE project_id=? ORDER BY position")?;
                let rows = stmt.query_map([library::id(&project_id)?], |r| r.get::<_, String>(0))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            ensure!(project.folders == folders, "project folders changed during workspace preflight");
            tx.execute("INSERT INTO git_workspaces(id,project_id,record) VALUES(?,?,?)",
                params![id, library::id(&project_id)?, serde_json::to_string(&workspace)?])?;
            tx.commit()?;
            create_missing(db, &lib, workspace)
        }
        Operation::Retry(id) => create_missing(db, &lib, get(&lib, &id)?),
        Operation::Rename { id, name: label } => {
            let mut workspace = get(&lib, &id)?;
            workspace.active()?;
            workspace.name = name(&label)?.to_owned();
            workspace.save(&lib)?;
            workspace.response(&lib)
        }
        Operation::ClaimSession { id, owner, expected } => {
            let workspace = get(&lib, &id)?;
            ensure!(!owner.trim().is_empty(), "session claim requires an owner token");
            ensure!(workspace.state == Phase::Ready, "workspace is not ready");
            ensure!(session(&lib, &id)? == expected, "workspace session association changed");
            let current = claim(&lib, &id)?;
            ensure!(current.as_ref().is_none_or(|claim| *claim == owner), "workspace session is claimed by another operation");
            lib.conn.execute("INSERT OR IGNORE INTO git_workspace_session_claims VALUES(?,?)", params![id, owner])?;
            workspace.response(&lib)
        }
        Operation::BindSession { id, owner, session: value, expected } => {
            let workspace = get(&lib, &id)?;
            ensure!(workspace.state == Phase::Ready && claim(&lib, &id)?.as_deref() == Some(&owner), "workspace session claim changed");
            ensure!(session(&lib, &id)? == expected, "workspace session association changed");
            let tx = lib.conn.unchecked_transaction()?;
            if let Some(value) = value {
                ensure!(!value.id.trim().is_empty() && !value.name.trim().is_empty(), "session ID and name are required");
                tx.execute("INSERT INTO git_workspace_sessions VALUES(?,?,?) ON CONFLICT(workspace_id) DO UPDATE SET session_id=excluded.session_id,name=excluded.name",
                    params![id, value.id, value.name])?;
            } else {
                tx.execute("DELETE FROM git_workspace_sessions WHERE workspace_id=?", [&id])?;
            }
            tx.execute("DELETE FROM git_workspace_session_claims WHERE workspace_id=?", [&id])?;
            tx.commit()?;
            workspace.response(&lib)
        }
        Operation::ReleaseSession { id, owner } => {
            let workspace = get(&lib, &id)?;
            ensure!(claim(&lib, &id)?.as_ref() == Some(&owner), "workspace session claim changed");
            lib.conn.execute("DELETE FROM git_workspace_session_claims WHERE workspace_id=?", [&id])?;
            workspace.response(&lib)
        }
        Operation::BindChat { id, uid } => {
            let workspace = get(&lib, &id)?;
            workspace.active()?;
            ensure!(!uid.trim().is_empty(), "chat UID is required");
            lib.conn.execute("INSERT OR IGNORE INTO git_workspace_chats VALUES(?,?)", params![uid, id])?;
            let associated = lib.conn.query_row("SELECT workspace_id FROM git_workspace_chats WHERE uid=?", [&uid], |r| r.get::<_, String>(0))?;
            ensure!(associated == id, "chat is already associated with another workspace");
            workspace.response(&lib)
        }
        Operation::LaunchPlan { id, harness } => {
            let folders = mapped_folders(&get(&lib, &id)?)?;
            crate::harnesses::launch(db, home, &harness, &folders)
        }
        Operation::ResumePlan { id, uid } => {
            let folders = mapped_folders(&get(&lib, &id)?)?;
            let associated: bool = lib.conn.query_row("SELECT EXISTS(SELECT 1 FROM git_workspace_chats WHERE uid=? AND workspace_id=?)",
                params![uid, id], |r| r.get(0))?;
            ensure!(associated, "chat is not associated with this workspace");
            let index = crate::db::open_readonly(db)?;
            let (harness, cwd, resume) = index.query_row("SELECT agent,cwd,resume FROM sessions WHERE uid=?", [&uid],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
                .optional()?.context("chat is not indexed")?;
            #[derive(Deserialize)]
            struct IndexedResume { argv: Vec<String> }
            let resume: IndexedResume = serde_json::from_str(&resume).context("invalid indexed resume")?;
            crate::harnesses::resume(home, &harness, &resume.argv, &cwd, &folders)
        }
        Operation::Inspect(id) => Ok(preview(&lib, &get(&lib, &id)?)?.0),
        Operation::RemovePreview { id, live_cwds } => {
            let workspace = get(&lib, &id)?;
            let (mut preview, _) = preview(&lib, &workspace)?;
            preview["live_error"] = Value::Null;
            if let Some(cwds) = live_cwds {
                if let Err(error) = validate_live_cwds(&workspace, &cwds) {
                    preview["live_error"] = json!(format!("{error:#}"));
                    preview["can_remove"] = json!(false);
                    preview["confirmation"] = Value::Null;
                }
            }
            Ok(preview)
        }
        Operation::Remove { id, confirmation, live_cwds } => remove(&lib, get(&lib, &id)?, &confirmation, &live_cwds),
    }
}
