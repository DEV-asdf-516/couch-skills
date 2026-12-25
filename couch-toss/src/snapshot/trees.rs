use std::io::Write;
use std::path::Path;

use couch_handover::model::Error;

use super::git::{Git, failed};
use super::{ABSENT, PLAIN_FILE, SYMLINK, fields, raw_changes};

#[derive(Debug, Clone, Copy)]
pub struct Trees<'a> {
    pub root: &'a Path,
    pub objects: &'a Path,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub mode: String,
    pub object: String,
}

impl Entry {
    pub fn is_file(&self) -> bool {
        self.mode.starts_with("100")
    }

    pub fn is_symlink(&self) -> bool {
        self.mode == SYMLINK
    }
}

impl Trees<'_> {
    pub fn patch(&self, from: &str, to: &str) -> Result<Vec<u8>, Error> {
        let git = Git::writing(self.root, self.objects)?;
        let patch = git.run(
            &[
                "diff-tree",
                "-r",
                "-p",
                "-M",
                "-U3",
                "--binary",
                "--full-index",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                from,
                to,
            ],
            None,
        )?;
        git.run(&["read-tree", from], None)?;
        if !patch.is_empty() {
            git.run(
                &[
                    "apply",
                    "--cached",
                    "--whitespace=nowarn",
                    "--no-ignore-whitespace",
                    "-",
                ],
                Some(&patch),
            )?;
        }
        if git.write_tree()? != git.tree(to)? {
            return Err(Error::source(
                "PATCH_NOT_VERIFIED",
                "the patch does not reproduce the code state",
            ));
        }
        Ok(patch)
    }

    pub fn holds(&self, tree: &str) -> Result<bool, Error> {
        if !self.objects.is_dir() {
            return Ok(false);
        }
        Ok(Git::writing(self.root, self.objects)?.tree(tree).is_ok())
    }

    pub fn changed_files(&self, from: &str, to: &str) -> Result<Vec<(String, Entry)>, Error> {
        let git = Git::writing(self.root, self.objects)?;
        let changes = git.run(
            &["diff-tree", "-r", "-z", "--raw", "--no-renames", from, to],
            None,
        )?;
        let changes = raw_changes(&changes)?.into_iter();
        let files = changes.filter(|change| change.new_mode != ABSENT);
        Ok(files
            .map(|change| {
                let entry = Entry {
                    mode: change.new_mode,
                    object: change.new_object,
                };
                (change.path, entry)
            })
            .collect())
    }

    pub fn tree_without(&self, from: &str, to: &str, paths: &[String]) -> Result<String, Error> {
        let git = Git::writing(self.root, self.objects)?;
        git.run(&["read-tree", to], None)?;
        let mut input = Vec::new();
        for path in paths {
            let (mode, object) = match (self.entry(from, path)?, self.entry(to, path)?) {
                (Some(old), Some(new))
                    if old.is_file() && new.is_file() && old.mode != new.mode =>
                {
                    (new.mode, old.object)
                }
                (Some(old), Some(new)) if new.is_file() && !old.is_file() => {
                    let empty = git.run(&["hash-object", "-w", "--stdin"], Some(&[]))?;
                    (new.mode, String::from_utf8_lossy(&empty).trim().to_owned())
                }
                (Some(old), _) => (old.mode, old.object),
                (None, Some(new)) if new.is_file() && new.mode != PLAIN_FILE => {
                    let empty = git.run(&["hash-object", "-w", "--stdin"], Some(&[]))?;
                    (new.mode, String::from_utf8_lossy(&empty).trim().to_owned())
                }
                (None, _) => ("0".to_owned(), "0".repeat(to.len())),
            };
            write!(input, "{mode} {object}\t{path}\0").map_err(|_| failed("update-index"))?;
        }
        git.run(
            &["update-index", "--add", "--replace", "-z", "--index-info"],
            Some(&input),
        )?;
        git.write_tree()
    }

    pub fn entry(&self, tree: &str, path: &str) -> Result<Option<Entry>, Error> {
        let git = Git::writing(self.root, self.objects)?;
        let listed = git.run(&["ls-tree", "-z", "--full-tree", tree, "--", path], None)?;
        for line in fields(&listed)? {
            let Some((head, name)) = line.split_once('\t') else {
                return Err(failed("ls-tree"));
            };
            let mut head = head.split(' ');
            if let (true, Some(mode), Some(object)) = (name == path, head.next(), head.nth(1)) {
                return Ok(Some(Entry {
                    mode: mode.to_owned(),
                    object: object.to_owned(),
                }));
            }
        }
        Ok(None)
    }

    pub fn blob(&self, entry: &Entry) -> Result<Vec<u8>, Error> {
        Git::writing(self.root, self.objects)?.run(&["cat-file", "blob", &entry.object], None)
    }
}
