#![cfg(unix)]

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    git: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let path = std::env::var_os("PATH").unwrap();
        let git = std::env::split_paths(&path).map(|p| p.join("git")).find(|p| p.is_file()).unwrap();
        fs::create_dir(root.join("home")).unwrap();
        let script = root.join("git");
        fs::write(&script, r#"#!/bin/sh
case "$*" in
    *'status --porcelain=v1'*)
        if test -e "$FIXTURE/warn-status"; then
            echo 'warning: untracked paths could not be inspected' >&2
        fi;;
    *'worktree add '*'/repo-2 '*)
        if test -e "$FIXTURE/fail-add"; then
            mkdir "$FIXTURE/git-workspaces/workspace-1/repo-2"
            echo 'injected path collision' >&2
            exit 1
        fi
        if test -e "$FIXTURE/interrupt-add"; then
            "$REAL_GIT" "$@" || exit
            echo 'checkout created before interruption' >&2
            exit 1
        fi;;
    *'worktree remove '*'/repo-2')
        if test -e "$FIXTURE/fail-remove"; then
            echo 'injected second removal failure' >&2
            exit 1
        fi;;
esac
exec "$REAL_GIT" "$@"
"#).unwrap();
        fs::set_permissions(script, fs::Permissions::from_mode(0o755)).unwrap();
        Self { _temp: temp, root, git }
    }

    fn db(&self) -> PathBuf { self.root.join("index.sqlite") }

    fn command(&self, op: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tern-projects"));
        let mut path = vec![self.root.clone()];
        path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
        command.arg("--db").arg(self.db()).arg(op)
            .env("HOME", self.root.join("home"))
            .env("TERN_PROJECTS_HOME", self.root.join("home"))
            .env("XDG_CONFIG_HOME", self.root.join("home/.config"))
            .env("PATH", std::env::join_paths(path).unwrap())
            .env("REAL_GIT", &self.git).env("FIXTURE", &self.root);
        command
    }

    fn start(&self, request: Value) -> Child {
        let mut child = self.command("library").stdin(Stdio::piped()).stdout(Stdio::piped())
            .stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(request.to_string().as_bytes()).unwrap();
        child
    }

    fn call(&self, request: Value) -> Value { value(self.start(request).wait_with_output().unwrap()) }

    fn fails(&self, request: Value, reason: &str) {
        let out = self.start(request).wait_with_output().unwrap();
        assert!(!out.status.success(), "request succeeded: {}", String::from_utf8_lossy(&out.stdout));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(reason), "expected {reason:?} in {stderr}");
    }

    fn git(&self, repo: &Path, args: &[&str]) -> String {
        let out = Command::new(&self.git).arg("-C").arg(repo).args(args)
            .env("HOME", self.root.join("home")).env("XDG_CONFIG_HOME", self.root.join("home/.config"))
            .output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim_end().to_string()
    }

    fn repo(&self, name: &str) -> PathBuf {
        let repo = self.root.join(name);
        fs::create_dir_all(repo.join("sub")).unwrap();
        fs::write(repo.join("sub/tracked"), "tracked\n").unwrap();
        fs::write(repo.join(".gitignore"), "ignored-*\n").unwrap();
        self.git(&repo, &["init", "-b", "main"]);
        self.git(&repo, &["config", "user.name", "Fixture"]);
        self.git(&repo, &["config", "user.email", "fixture@example.test"]);
        self.git(&repo, &["add", "."]);
        self.git(&repo, &["commit", "-m", "initial"]);
        repo
    }

    fn project(&self, folders: &[&Path]) -> String {
        self.call(json!({"op":"project-save", "name":"Project", "icon":"folder", "folders":folders}))["project"]["id"]
            .as_str().unwrap().to_owned()
    }

    fn create(&self, project: &str) -> Value {
        self.call(create(project))["workspace"].clone()
    }

    fn inspect(&self) -> Value { self.call(json!({"op":"git-workspace-inspect", "id":"workspace-1"})) }
}

fn value(out: Output) -> Value {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

fn create(project: &str) -> Value {
    json!({"op":"git-workspace-create", "id":"workspace-1", "name":"Workspace", "project_id":project})
}

fn remove(preview: &Value, live_cwds: &[&Path]) -> Value {
    json!({"op":"git-workspace-remove", "id":"workspace-1", "confirmation":preview["confirmation"], "live_cwds":live_cwds})
}

#[test]
fn preflight_rejects_linked_checkout_ambiguity_and_uncommitted_directories() {
    let f = Fixture::new();
    let repo = f.repo("source");
    let linked = f.root.join("linked");
    f.git(&repo, &["worktree", "add", "-b", "other", linked.to_str().unwrap()]);
    f.git(&linked, &["commit", "--allow-empty", "-m", "different HEAD"]);
    let project = f.project(&[&repo, &linked.join("sub")]);
    f.fails(create(&project), "ambiguous HEAD");
    let uncommitted = repo.join("not-in-commit");
    fs::create_dir(&uncommitted).unwrap();
    let project = f.project(&[&repo, &uncommitted]);
    f.fails(create(&project), "mapped directory is absent at commit");
    let non_git = f.root.join("plain");
    fs::create_dir(&non_git).unwrap();
    let project = f.project(&[&repo, &non_git]);
    f.fails(create(&project), "project folder");
    let unborn = f.root.join("unborn");
    fs::create_dir(&unborn).unwrap();
    f.git(&unborn, &["init", "-b", "main"]);
    let project = f.project(&[&repo, &unborn]);
    f.fails(create(&project), "HEAD is not a committed revision");
    let missing = f.root.join("now-missing");
    fs::create_dir(&missing).unwrap();
    let project = f.project(&[&repo, &missing]);
    fs::remove_dir(&missing).unwrap();
    f.fails(create(&project), "now-missing");
    assert_eq!(f.call(json!({"op":"git-workspace-list"}))["workspaces"], json!([]));
    assert!(!f.root.join("git-workspaces").exists());
    assert_eq!(f.git(&repo, &["branch", "--list", "tern-workspace/*"]), "");
}

#[test]
fn linked_folders_map_once_and_concurrent_duplicate_create_does_not_touch_dirty_source() {
    let f = Fixture::new();
    let repo = f.repo("source");
    let linked = f.root.join("linked");
    f.git(&repo, &["worktree", "add", "--detach", linked.to_str().unwrap()]);
    fs::write(repo.join("sub/tracked"), "dirty\n").unwrap();
    fs::write(repo.join("ignored-private"), "local credential\n").unwrap();
    fs::write(repo.join("untracked"), "untracked\n").unwrap();
    let before = f.git(&repo, &["status", "--porcelain=v1", "--ignored"]);
    let project = f.project(&[&repo.join("sub"), &linked, &linked.join("sub")]);
    let a = f.start(create(&project));
    let b = f.start(create(&project));
    let a = value(a.wait_with_output().unwrap());
    let b = value(b.wait_with_output().unwrap());
    assert_eq!(a, b);
    let workspace = &a["workspace"];
    assert_eq!(workspace["state"], "ready");
    assert_eq!(workspace["repositories"].as_array().unwrap().len(), 1);
    let path = Path::new(workspace["repositories"][0]["path"].as_str().unwrap());
    assert_eq!(workspace["mapped_dirs"], json!([path.join("sub"), path]));
    assert_eq!(workspace["primary_dir"], json!(path.join("sub")));
    assert_eq!(fs::read_to_string(path.join("sub/tracked")).unwrap(), "tracked\n");
    assert!(!path.join("ignored-private").exists());
    assert!(!path.join("untracked").exists());
    assert_eq!(f.git(&repo, &["status", "--porcelain=v1", "--ignored"]), before);
    assert_eq!(f.git(&repo, &["branch", "--show-current"]), "main");
    let renamed = f.call(json!({"op":"git-workspace-rename", "id":"workspace-1", "name":"New label"}));
    let mut expected = a;
    expected["workspace"]["name"] = json!("New label");
    assert_eq!(renamed, expected);
    f.fails(json!({"op":"project-remove", "id":project}), "remove");
}

#[test]
fn retries_original_base_after_partial_add_and_partial_remove_preserves_commits() {
    let f = Fixture::new();
    let a = f.repo("a");
    let b = f.repo("b");
    let project = f.project(&[&a, &b]);
    let base = f.git(&b, &["rev-parse", "HEAD"]);
    f.git(&b, &["branch", "tern-workspace/workspace-1"]);
    f.fails(create(&project), "branch already exists");
    assert!(!f.root.join("git-workspaces").exists());
    assert_eq!(f.git(&a, &["branch", "--list", "tern-workspace/*"]), "");
    f.git(&b, &["branch", "-D", "tern-workspace/workspace-1"]);
    fs::write(f.root.join("fail-add"), "").unwrap();
    let first = f.create(&project);
    assert_eq!(first["state"], "incomplete");
    let p1 = Path::new(first["repositories"][0]["path"].as_str().unwrap());
    let p2 = Path::new(first["repositories"][1]["path"].as_str().unwrap());
    assert_eq!(f.git(p1, &["branch", "--show-current"]), "tern-workspace/workspace-1");
    assert!(first["error"].as_str().unwrap().contains("injected path collision"));
    f.git(&b, &["commit", "--allow-empty", "-m", "new source head"]);
    fs::remove_file(f.root.join("fail-add")).unwrap();
    let retry = json!({"op":"git-workspace-retry", "id":"workspace-1"});
    let parked = f.root.join("temporarily-parked");
    fs::rename(p1, &parked).unwrap();
    let missing = f.call(retry.clone());
    assert!(missing["workspace"]["error"].as_str().unwrap().contains("worktree is missing"));
    assert!(!p1.exists(), "retry silently recreated a known worktree");
    fs::rename(&parked, p1).unwrap();
    assert_eq!(f.call(retry.clone())["workspace"]["state"], "incomplete");
    fs::remove_dir(p2).unwrap();
    f.git(p1, &["commit", "--allow-empty", "-m", "work since partial add"]);
    let advanced = f.git(p1, &["rev-parse", "HEAD"]);
    assert_eq!(f.call(retry)["workspace"]["state"], "ready");
    assert_eq!(f.git(p1, &["rev-parse", "HEAD"]), advanced);
    assert_eq!(f.git(p2, &["rev-parse", "HEAD"]), base);
    let without_upstream = f.inspect();
    assert_eq!(without_upstream["repositories"][0]["commits_since_base"], 1);
    assert!(without_upstream["repositories"][0]["outgoing"].is_null());
    f.git(p1, &["branch", "--set-upstream-to=main"]);
    let preview = f.inspect();
    assert_eq!(preview["repositories"][0]["outgoing"], 1);
    assert_eq!(preview["repositories"][0]["publication"], "unknown");
    fs::write(f.root.join("fail-remove"), "").unwrap();
    let partial = f.call(remove(&preview, &[]));
    assert_eq!(partial["workspace"]["state"], "removing");
    assert!(!p1.exists());
    assert!(p2.is_dir());
    assert_eq!(f.git(&a, &["rev-parse", "tern-workspace/workspace-1"]), advanced);
    fs::remove_file(f.root.join("fail-remove")).unwrap();
    assert_eq!(f.call(remove(&f.inspect(), &[]))["workspace"]["state"], "removed");
    assert!(!p2.exists());
    assert_eq!(f.git(&b, &["rev-parse", "tern-workspace/workspace-1"]), base);
    assert_eq!(f.call(json!({"op":"git-workspace-list"}))["workspaces"], json!([]));
}

#[test]
fn removal_revalidates_dirty_files_ignored_paths_live_aliases_and_identity() {
    let f = Fixture::new();
    let repo = f.repo("source");
    let workspace = f.create(&f.project(&[&repo]));
    let path = Path::new(workspace["primary_dir"].as_str().unwrap());
    let clean = f.inspect();
    assert_eq!(clean["can_remove"], true);
    fs::write(f.root.join("warn-status"), "").unwrap();
    assert_eq!(f.inspect()["can_remove"], false);
    f.fails(remove(&clean, &[]), "blocked");
    fs::remove_file(f.root.join("warn-status")).unwrap();
    for file in ["untracked", "sub/tracked"] {
        let file = path.join(file);
        let previous = fs::read(&file).ok();
        fs::write(&file, "dirty\n").unwrap();
        let dirty = f.inspect();
        assert_eq!(dirty["primary_available"], true);
        assert_eq!(dirty["repositories"][0]["dirty"], true);
        f.fails(remove(&clean, &[]), "blocked");
        if let Some(previous) = previous { fs::write(file, previous).unwrap(); }
        else { fs::remove_file(file).unwrap(); }
    }
    f.git(path, &["update-index", "--assume-unchanged", "sub/tracked"]);
    f.fails(remove(&clean, &[]), "blocked");
    f.git(path, &["update-index", "--no-assume-unchanged", "sub/tracked"]);
    fs::write(path.join("ignored-first"), "local\n").unwrap();
    let ignored = f.inspect();
    assert_eq!(ignored["repositories"][0]["ignored"], 1);
    fs::rename(path.join("ignored-first"), path.join("ignored-second")).unwrap();
    f.fails(remove(&ignored, &[]), "worktrees changed");
    let live = f.root.join("pane-alias");
    symlink(path.join("sub"), &live).unwrap();
    let preview = f.inspect();
    let blocked = f.call(json!({"op":"git-workspace-remove-preview", "id":"workspace-1", "live_cwds":[live]}));
    assert_eq!(blocked["can_remove"], false);
    assert!(blocked["confirmation"].is_null());
    assert!(blocked["live_error"].as_str().unwrap().contains("live pane uses workspace worktree"));
    f.fails(remove(&preview, &[&live]), "live pane uses workspace worktree");
    let workspace_file = path.join("sub/tracked");
    let file_alias = f.root.join("file-alias");
    symlink(&workspace_file, &file_alias).unwrap();
    for file in [&workspace_file, &file_alias] {
        let blocked = f.call(json!({"op":"git-workspace-remove-preview", "id":"workspace-1", "live_cwds":[file]}));
        assert_eq!(blocked["can_remove"], false);
        assert!(blocked["live_error"].as_str().unwrap().contains("live pane uses workspace worktree"));
        f.fails(remove(&preview, &[file]), "live pane uses workspace worktree");
    }
    let unrelated_file = repo.join("sub/tracked");
    assert_eq!(f.call(json!({"op":"git-workspace-remove-preview", "id":"workspace-1", "live_cwds":[unrelated_file]}))["can_remove"], true);
    f.fails(remove(&preview, &[&f.root.join("unknown-cwd")]), "cannot verify live pane cwd");
    let moved = f.root.join("moved");
    f.git(&repo, &["worktree", "move", path.to_str().unwrap(), moved.to_str().unwrap()]);
    symlink(&moved, path).unwrap();
    let invalid = f.inspect();
    assert_eq!(invalid["primary_available"], false);
    assert_eq!(invalid["can_remove"], false);
    f.fails(remove(&preview, &[]), "blocked");
    assert!(moved.join("ignored-second").is_file());
}

#[test]
fn chat_and_session_associations_outlive_cache_and_session_claims_are_exclusive() {
    let f = Fixture::new();
    let repo = f.repo("source");
    let workspace = f.create(&f.project(&[&repo]));
    let path = Path::new(workspace["primary_dir"].as_str().unwrap());
    let clean = f.inspect();
    let claim = |owner| json!({"op":"git-workspace-claim-session", "id":"workspace-1", "owner":owner, "expected":null});
    f.call(claim("window-a"));
    f.fails(claim("window-b"), "claimed by another operation");
    f.fails(remove(&clean, &[]), "blocked");
    let binding = json!({"id":"tern-session-id", "name":"tern-stable-name"});
    f.call(json!({"op":"git-workspace-bind-session", "id":"workspace-1", "owner":"window-a", "session":binding, "expected":null}));
    f.fails(claim("window-b"), "association changed");
    let sessions = f.root.join("home/.omp/agent/sessions/fixture");
    fs::create_dir_all(&sessions).unwrap();
    let chat = sessions.join("chat.jsonl");
    fs::write(&chat, format!("{}\n{}\n",
        json!({"type":"session","id":"chat-fixture","cwd":path,"timestamp":1000}),
        json!({"type":"message","timestamp":1001,"message":{"role":"user","content":[{"type":"text","text":"workspace chat"}]}}),
    )).unwrap();
    let indexed = value(f.command("index").output().unwrap());
    assert_eq!(indexed["errors"], json!([]));
    assert_eq!(f.inspect()["workspace"]["chats"], json!(["omp:chat-fixture"]));
    fs::remove_file(chat).unwrap();
    fs::remove_file(f.db()).unwrap();
    value(f.command("index").output().unwrap());
    let restored = f.inspect();
    assert_eq!(restored["workspace"]["session"], binding);
    assert_eq!(restored["workspace"]["chats"], json!(["omp:chat-fixture"]));
    f.fails(json!({"op":"git-workspace-resume-plan", "id":"workspace-1", "uid":"omp:unbound"}), "not associated");
    f.fails(json!({"op":"git-workspace-resume-plan", "id":"workspace-1", "uid":"omp:chat-fixture"}), "not indexed");
    f.call(json!({"op":"git-workspace-claim-session", "id":"workspace-1", "owner":"window-b", "expected":binding}));
    f.call(json!({"op":"git-workspace-bind-session", "id":"workspace-1", "owner":"window-b", "expected":binding, "session":null}));
    f.call(remove(&f.inspect(), &[]));
    assert_eq!(f.call(json!({"op":"git-workspace-list"}))["removed_chat_uids"], json!(["omp:chat-fixture"]));
}

#[test]
fn interrupted_checkout_is_verified_without_resetting_it() {
    let f = Fixture::new();
    let a = f.repo("a");
    let b = f.repo("b");
    fs::write(f.root.join("interrupt-add"), "").unwrap();
    let workspace = f.create(&f.project(&[&a, &b]));
    assert_eq!(workspace["state"], "incomplete");
    assert!(workspace["error"].as_str().unwrap().contains("checkout created before interruption"));
    let path = Path::new(workspace["repositories"][1]["path"].as_str().unwrap());
    let tracked = path.join("sub/tracked");
    fs::write(&tracked, "changed\n").unwrap();
    fs::remove_file(f.root.join("interrupt-add")).unwrap();
    let retry = json!({"op":"git-workspace-retry", "id":"workspace-1"});
    let refused = f.call(retry.clone());
    assert!(refused["workspace"]["error"].as_str().unwrap().contains("unfinished checkout is not clean"));
    assert_eq!(fs::read_to_string(&tracked).unwrap(), "changed\n");
    fs::write(tracked, "tracked\n").unwrap();
    assert_eq!(f.call(retry)["workspace"]["state"], "ready");
}
