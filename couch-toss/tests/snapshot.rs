mod support;

use std::collections::BTreeMap;
use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use couch_toss::snapshot::{
    CodeState, Scope, ScopeInput, Trees, capture, changed_paths, find_base,
};
use support::{Workspace, mode};

fn write(workspace: &Workspace, path: &str, content: impl AsRef<[u8]>) {
    let path = workspace.repository().join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn text(name: &str) -> String {
    (0..40).map(|line| format!("{name} {line}\n")).collect()
}

fn commit(workspace: &Workspace) {
    workspace.git(&["add", "--all"]);
    workspace.git(&["commit", "--quiet", "--message", "base"]);
}

fn files(directory: &Path) -> BTreeMap<PathBuf, (u32, Vec<u8>)> {
    let mut files = BTreeMap::new();
    let mut directories = vec![directory.to_owned()];
    while let Some(next) = directories.pop() {
        for entry in fs::read_dir(next).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(directory).unwrap().to_owned();
            if path.is_symlink() {
                let target = fs::read_link(&path).unwrap();
                files.insert(name, (0, target.into_os_string().into_encoded_bytes()));
            } else if path.is_dir() {
                directories.push(path);
            } else {
                files.insert(name, (mode(&path) & 0o111, fs::read(&path).unwrap()));
            }
        }
    }
    files
}

fn confirm(workspace: &Workspace, paths: &[&str]) -> Scope {
    let input = ScopeInput {
        goal: "검토".to_owned(),
        criteria: vec!["정확성".to_owned()],
        paths: paths.iter().map(|path| path.to_string()).collect(),
        checks: Vec::new(),
        base: None,
    };
    Scope::confirm(&workspace.repository(), input, false).unwrap()
}

#[test]
fn the_skill_confirms_every_listed_path_without_a_question() {
    let skill = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/SKILL.md")).unwrap();
    let mut rows = skill.lines();
    let row = rows
        .find(|row| row.starts_with("| `DEFINE_SCOPE`"))
        .unwrap();
    assert!(row.contains("나온 경로를 묻지 않고 모두"), "{row}");
}

fn mixed_changes() -> Workspace {
    let workspace = Workspace::new();
    for name in [
        "staged",
        "unstaged",
        "both",
        "deleted",
        "renamed",
        "unindexed",
        "mode",
    ] {
        write(&workspace, &format!("src/{name}.txt"), text(name));
    }
    write(&workspace, "src/binary.dat", [0, 1, 2, 255]);
    write(&workspace, "src/directory/file.txt", text("file"));
    write(&workspace, ".gitignore", "ignored.txt\n");
    write(&workspace, "other.txt", text("other"));
    commit(&workspace);

    let root = workspace.repository();
    write(
        &workspace,
        "src/staged.txt",
        text("staged").replace("7", "seven"),
    );
    write(&workspace, "src/both.txt", "first");
    fs::rename(root.join("src/renamed.txt"), root.join("src/새 이름.txt")).unwrap();
    workspace.git(&["add", "--all"]);
    workspace.git(&["rm", "--quiet", "--cached", "src/unindexed.txt"]);
    write(
        &workspace,
        "src/both.txt",
        text("both").replace("9", "nine"),
    );
    write(
        &workspace,
        "src/unstaged.txt",
        text("unstaged") + "end without newline",
    );
    write(&workspace, "src/untracked.txt", "new\r\n");
    write(&workspace, "src/ignored.txt", "ignored");
    write(&workspace, "src/binary.dat", [0, 9, 2, 255, 10]);
    write(&workspace, "other.txt", "left out");
    fs::remove_file(root.join("src/deleted.txt")).unwrap();
    fs::remove_dir_all(root.join("src/directory")).unwrap();
    symlink("staged.txt", root.join("src/directory")).unwrap();
    fs::set_permissions(root.join("src/mode.txt"), Permissions::from_mode(0o755)).unwrap();
    workspace
}

fn apply(directory: &Path, workspace: &Workspace, patch: &[u8]) {
    let file = workspace.path("patch");
    fs::write(&file, patch).unwrap();
    let status = workspace
        .command(workspace.path("bin/git"))
        .current_dir(directory)
        .args(["apply", "--whitespace=nowarn"])
        .arg(&file)
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn patches_reproduce_the_worktree_and_leave_the_repository_unchanged() {
    let workspace = mixed_changes();
    let root = workspace.repository();
    let objects = workspace.path("run/objects");
    let clone = workspace.path("clone");
    workspace.git(&["clone", "--quiet", ".", clone.to_str().unwrap()]);
    let before = files(&root);

    let scope = confirm(&workspace, &["src"]);
    let first = capture(&scope, &objects).unwrap();
    assert_eq!(first.out_of_scope, ["other.txt"]);
    let trees = Trees {
        root: &root,
        objects: &objects,
    };
    let full = trees.patch(&scope.base, &first.tree).unwrap();
    assert_eq!(files(&root), before);

    write(
        &workspace,
        "src/staged.txt",
        text("staged").replace("8", "eight"),
    );
    write(&workspace, "src/later.txt", "later\n");
    let second = capture(&scope, &objects).unwrap();
    let delta = trees.patch(&first.tree, &second.tree).unwrap();
    assert!(delta.len() < full.len());
    let delta_text = String::from_utf8(delta.clone()).unwrap();
    assert!(!delta_text.contains("both.txt"), "{delta_text}");

    apply(&clone, &workspace, &full);
    apply(&clone, &workspace, &delta);
    let sources = |directory: &Path| {
        let mut files = files(&directory.join("src"));
        files.remove(Path::new("ignored.txt"));
        files
    };
    assert_eq!(sources(&clone), sources(&root));
    assert_eq!(
        fs::read_to_string(clone.join("other.txt")).unwrap(),
        text("other")
    );
    assert!(String::from_utf8_lossy(&full).contains("rename to src/새 이름.txt"));
}

#[test]
fn separated_data_keeps_its_mode_change_in_the_code_patch() {
    let workspace = Workspace::new();
    write(&workspace, "old.json", "{}\n");
    commit(&workspace);
    write(&workspace, "old.json", "{\"a\": 1}\n");
    fs::set_permissions(
        workspace.repository().join("old.json"),
        Permissions::from_mode(0o755),
    )
    .unwrap();
    write(&workspace, "new.json", "{}\n");
    fs::set_permissions(
        workspace.repository().join("new.json"),
        Permissions::from_mode(0o755),
    )
    .unwrap();
    let root = workspace.repository();
    let objects = workspace.path("run/objects");
    let scope = confirm(&workspace, &["old.json", "new.json"]);
    let state = capture(&scope, &objects).unwrap();
    let trees = Trees {
        root: &root,
        objects: &objects,
    };
    let paths = ["old.json".to_owned(), "new.json".to_owned()];
    let code = trees
        .tree_without(&scope.base, &state.tree, &paths)
        .unwrap();
    let patch = String::from_utf8(trees.patch(&scope.base, &code).unwrap()).unwrap();
    assert!(patch.contains("old mode 100644"), "{patch}");
    assert!(patch.contains("new mode 100755"), "{patch}");
    assert!(patch.contains("new file mode 100755"), "{patch}");
    assert!(!patch.contains("\"a\""), "{patch}");
}

#[test]
fn the_configuration_file_is_left_out_of_list_patch_and_report() {
    let workspace = Workspace::new();
    for name in ["tracked.txt", "deleted.txt", ".couch/other.yml"] {
        write(&workspace, name, "old\n");
    }
    for is_tracked in [false, true] {
        if is_tracked {
            write(&workspace, ".couch/config.yml", "old\n");
        }
        commit(&workspace);
        write(&workspace, "tracked.txt", format!("new {is_tracked}\n"));
        write(&workspace, "untracked.txt", format!("new {is_tracked}\n"));
        write(&workspace, ".couch/config.yml", "changed\n");
        let deleted = workspace.repository().join("deleted.txt");
        if !is_tracked {
            fs::remove_file(deleted).unwrap();
        }

        let root = workspace.repository();
        let base = find_base(&root, Some("HEAD")).unwrap();
        let all = changed_paths(&root, &base, false).unwrap();
        let listed = changed_paths(&root, &base, true).unwrap();
        assert!(all.contains(&".couch/config.yml".to_owned()));
        let mut expected = all.clone();
        expected.retain(|path| path != ".couch/config.yml");
        assert_eq!(listed, expected);

        let objects = workspace.path("run/objects");
        let trees = Trees {
            root: &root,
            objects: &objects,
        };
        let confirm = |leaves_out_config| {
            let input = ScopeInput {
                goal: "검토".to_owned(),
                criteria: vec!["정확성".to_owned()],
                paths: listed.clone(),
                checks: Vec::new(),
                base: Some(base.clone()),
            };
            let scope = Scope::confirm(&root, input, leaves_out_config).unwrap();
            let state = capture(&scope, &objects).unwrap();
            let patch = trees.patch(&base, &state.tree).unwrap();
            let patch = String::from_utf8(patch).unwrap();
            assert!(patch.contains("tracked.txt") && !patch.contains("config.yml"));
            state.out_of_scope
        };
        assert!(confirm(true).is_empty());
        assert_eq!(confirm(false), [".couch/config.yml"]);
    }
}

#[test]
fn a_session_without_earlier_work_cannot_confirm_a_subset_of_the_listed_changes() {
    let workspace = Workspace::new();
    for name in ["a.txt", "b.txt", "src/c.txt"] {
        write(&workspace, name, "old\n");
    }
    commit(&workspace);
    for name in ["a.txt", "b.txt", "src/c.txt"] {
        write(&workspace, name, "new\n");
    }
    let root = workspace.repository();
    let base = find_base(&root, Some("HEAD")).unwrap();
    let listed = changed_paths(&root, &base, true).unwrap();
    let confirm = |paths: &[&str], leaves_out_config| {
        let input = ScopeInput {
            goal: "검토".to_owned(),
            criteria: vec!["정확성".to_owned()],
            paths: paths.iter().map(|path| path.to_string()).collect(),
            checks: Vec::new(),
            base: Some(base.clone()),
        };
        Scope::confirm(&root, input, leaves_out_config)
    };
    let all: Vec<&str> = listed.iter().map(String::as_str).collect();
    for paths in [&all[..], &["."], &["a.txt", "b.txt", "src"]] {
        assert_eq!(confirm(paths, true).unwrap().paths, paths);
    }
    for paths in [&["a.txt"][..], &["a.txt", "src"], &["src/c.txt"]] {
        let error = confirm(paths, true).unwrap_err();
        assert_eq!(error.code, "INVALID_SCOPE", "{paths:?}");
        assert_eq!(confirm(paths, false).unwrap().paths, paths);
    }

    commit(&workspace);
    write(&workspace, "a.txt", "newer\n");
    let default = find_base(&root, None).unwrap();
    let older = find_base(&root, Some("HEAD~1")).unwrap();
    assert_ne!(default, older);
    let confirm = |base: Option<&str>, leaves_out_config| {
        let input = ScopeInput {
            goal: "검토".to_owned(),
            criteria: vec!["정확성".to_owned()],
            paths: vec![".".to_owned()],
            checks: Vec::new(),
            base: base.map(str::to_owned),
        };
        Scope::confirm(&root, input, leaves_out_config)
    };
    for base in [None, Some("HEAD"), Some(default.as_str())] {
        assert_eq!(confirm(base, true).unwrap().base, default, "{base:?}");
    }
    let error = confirm(Some(&older), true).unwrap_err();
    assert_eq!(error.code, "INVALID_SCOPE");
    assert_eq!(confirm(Some(&older), false).unwrap().base, older);
}

#[test]
fn a_submodule_change_in_scope_stops_the_capture() {
    for is_staged in [false, true] {
        let workspace = Workspace::new();
        write(&workspace, "a.txt", "a");
        commit(&workspace);
        write(&workspace, "a.txt", "b");
        workspace.git(&["init", "--quiet", "nested"]);
        workspace.git(&[
            "-C",
            "nested",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "x",
        ]);
        if is_staged {
            workspace.git(&["add", "nested"]);
        }
        let objects = workspace.path("run/objects");
        let error = capture(&confirm(&workspace, &["."]), &objects).unwrap_err();
        assert_eq!(error.code, "UNSUPPORTED_CHANGE");
        let state = capture(&confirm(&workspace, &["a.txt"]), &objects).unwrap();
        assert_eq!(state.out_of_scope, ["nested"]);
    }
}

#[test]
fn a_file_that_changes_during_the_capture_repeats_or_stops_it() {
    for (most, is_stable) in [(2, true), (1000, false)] {
        let workspace = Workspace::new();
        let counter = workspace.path("counter");
        fs::write(&counter, "0").unwrap();
        workspace.add_program(
            "count",
            &format!(
                "n=$(($(/bin/cat '{0}') + 1)); [ $n -gt {most} ] && n={most}; echo $n > '{0}'; echo $n",
                counter.display()
            ),
        );
        let filter = workspace.path("bin/count");
        workspace.git(&["config", "filter.count.clean", filter.to_str().unwrap()]);
        write(&workspace, ".gitattributes", "*.count filter=count\n");
        commit(&workspace);
        write(&workspace, "a.count", "a");

        let objects = workspace.path("run/objects");
        let scope = confirm(&workspace, &["a.count"]);
        match capture(&scope, &objects) {
            Ok(CodeState { tree, .. }) => {
                assert!(is_stable);
                let trees = Trees {
                    root: &workspace.repository(),
                    objects: &objects,
                };
                let entry = trees.entry(&tree, "a.count").unwrap().unwrap();
                assert_eq!(trees.blob(&entry).unwrap(), b"2\n");
            }
            Err(error) => {
                assert!(!is_stable);
                assert_eq!(error.code, "CODE_STATE_UNSTABLE");
            }
        }
    }
}

#[test]
fn the_base_is_the_merge_base_with_the_default_branch_or_the_named_commit() {
    let workspace = Workspace::new();
    let root = workspace.repository();
    let revision = |name: &str| find_base(&root, Some(name)).unwrap();
    let error = find_base(&root, None).unwrap_err();
    assert_eq!(error.code, "BASE_NOT_FOUND");

    workspace.git(&["checkout", "--quiet", "-b", "main"]);
    write(&workspace, "a.txt", "a");
    commit(&workspace);
    workspace.git(&["checkout", "--quiet", "-b", "feature"]);
    write(&workspace, "b.txt", "b");
    commit(&workspace);
    assert_eq!(find_base(&root, None).unwrap(), revision("main"));
    let base = revision("main");
    assert_eq!(changed_paths(&root, &base, false).unwrap(), ["b.txt"]);

    let remote = workspace.path("remote");
    workspace.git(&["clone", "--quiet", "--bare", ".", remote.to_str().unwrap()]);
    workspace.git(&["remote", "add", "origin", remote.to_str().unwrap()]);
    let error = find_base(&root, None).unwrap_err();
    assert_eq!(error.code, "BASE_NOT_FOUND");
    workspace.git(&["push", "--quiet", "origin", "feature:main", "--force"]);
    workspace.git(&["fetch", "--quiet", "origin"]);
    assert_eq!(find_base(&root, None).unwrap(), revision("feature"));
    assert_eq!(revision("main"), base);
    let error = find_base(&root, Some("--all")).unwrap_err();
    assert_eq!(error.code, "BASE_NOT_FOUND");
}

#[test]
fn a_scope_without_a_change_or_with_an_unsafe_path_is_refused() {
    let workspace = Workspace::new();
    write(&workspace, "src/a.txt", "a");
    commit(&workspace);
    write(&workspace, "src/a.txt", "b");
    for (path, code) in [
        ("src/b.txt", "NOTHING_TO_REVIEW"),
        ("src/a", "NOTHING_TO_REVIEW"),
        ("../outside", "INVALID_SCOPE"),
        ("/etc", "INVALID_SCOPE"),
    ] {
        let input = ScopeInput {
            goal: "검토".to_owned(),
            criteria: vec!["정확성".to_owned()],
            paths: vec![path.to_owned()],
            checks: Vec::new(),
            base: None,
        };
        let error = Scope::confirm(&workspace.repository(), input, false).unwrap_err();
        assert_eq!(error.code, code, "{path}");
    }
}
