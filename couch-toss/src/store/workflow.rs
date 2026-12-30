use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Component, Path};

use crate::outbound::{self, APPROVALS_FILE, Approvals};
use couch_handover::model::Error;
use couch_handover::output::write_output;
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::files::{create_directory, lock_failed, names, open_lock, read_json, write_json};
use super::records::{Journal, Owner, Run, Stored};
use super::rotations::{Rotation, RotationRequest, Rotations};
use super::{
    JOURNAL_FILE, OWNER_FILE, ROTATION_FILE, ROTATIONS_FILE, RUNS, WRITE_LOCK, Workflow, run_file,
    stale_version, unreadable,
};

impl Workflow {
    pub fn approve(&self, session: &str, path: &str, hash: &str) -> Result<(), Error> {
        // Do not let a concurrent resume, rotation or second approval race the
        // owner check and the read-modify-write of the approval list.
        let _lock = self.lock_writes()?;
        let owner = self.owner()?;
        if session != owner.active_session {
            let root = self.read::<super::WorkflowRecord>(super::WORKFLOW_FILE)?;
            let blocked = self
                .latest_run()?
                .map(|stored| stored.value)
                .filter(|run| run.outcome == Some(super::RunOutcome::Blocked))
                .and_then(|run| run.stop)
                .filter(|stop| stop.code == "BLOCKED_SECRET");
            if !root.is_some_and(|r| r.value.root_session == session)
                || !blocked.is_some_and(|stop| outbound::reported(&stop.message, path, hash))
            {
                return Err(Error::selection(
                    "SESSION_RETIRED",
                    format!(
                        "the work belongs to session {}. The original session can approve only the path and SHA-256 reported by the current BLOCKED_SECRET",
                        owner.active_session
                    ),
                ));
            }
        }
        let Stored { version, mut value } =
            self.read::<Approvals>(APPROVALS_FILE)?
                .unwrap_or_else(|| Stored {
                    version: 0,
                    value: Approvals::default(),
                });
        value.allow(path, hash)?;
        self.replace(APPROVALS_FILE, version + 1, value)?;
        Ok(())
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn read<T: DeserializeOwned>(&self, file: &str) -> Result<Option<Stored<T>>, Error> {
        read_json(&self.directory.join(file))
    }

    pub fn owner(&self) -> Result<Owner, Error> {
        let owner = self.read(OWNER_FILE)?;
        owner
            .map(|Stored { value, .. }| value)
            .ok_or_else(|| unreadable(&self.directory.join(OWNER_FILE)))
    }

    pub fn transfer(&self, generation: u64, successor: &str) -> Result<Owner, Error> {
        let _lock = self.lock_writes()?;
        self.check_generation(generation)?;
        let version = self.read::<Owner>(OWNER_FILE)?.map_or(0, |one| one.version);
        let owner = Owner {
            active_session: successor.to_owned(),
            generation: generation + 1,
        };
        Ok(self.replace(OWNER_FILE, version + 1, owner)?.value)
    }

    pub fn rotations(&self) -> Result<Vec<Rotation>, Error> {
        let rotations = self.read::<Rotations>(ROTATIONS_FILE)?;
        Ok(rotations.map_or_else(Vec::new, |rotations| rotations.value.entries))
    }

    pub fn rotation_to(&self, session: &str) -> Result<Option<Rotation>, Error> {
        let mut rotations = self.rotations()?.into_iter();
        Ok(rotations.rfind(|rotation| rotation.successor.as_deref() == Some(session)))
    }

    pub fn journal(&self) -> Result<Stored<Journal>, Error> {
        let journal = self.read(JOURNAL_FILE)?;
        Ok(journal.unwrap_or(Stored {
            version: 0,
            value: Journal::default(),
        }))
    }

    pub fn write<T: Serialize>(
        &self,
        file: &str,
        generation: u64,
        version: u64,
        value: T,
    ) -> Result<Stored<T>, Error> {
        let _lock = self.lock_writes()?;
        self.check_generation(generation)?;
        let current = self.read::<serde_json::Value>(file)?;
        if current.map_or(0, |current| current.version) != version {
            return Err(stale_version());
        }
        self.replace(file, version + 1, value)
    }

    pub fn read_text(&self, file: &str) -> Result<Option<String>, Error> {
        let path = self.directory.join(file);
        match fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(_) => Err(unreadable(&path)),
        }
    }

    pub fn write_text(
        &self,
        file: &str,
        generation: u64,
        previous: Option<&str>,
        text: &str,
    ) -> Result<(), Error> {
        let _lock = self.lock_writes()?;
        self.check_generation(generation)?;
        if self.read_text(file)?.as_deref() != previous {
            return Err(stale_version());
        }
        let path = self.directory.join(file);
        if let Some(parent) = path.parent() {
            create_directory(parent)?;
        }
        write_output(text.as_bytes(), &path, true, &[])?;
        Ok(())
    }

    pub fn pending_rotation(&self) -> Result<Option<RotationRequest>, Error> {
        let request = self.read::<Option<RotationRequest>>(ROTATION_FILE)?;
        Ok(request.and_then(|request| request.value))
    }

    pub fn latest_run(&self) -> Result<Option<Stored<Run>>, Error> {
        let mut latest: Option<Stored<Run>> = None;
        for run_id in names(&self.directory.join(RUNS))? {
            if let Some(run) = self.read::<Run>(&run_file(&run_id))?
                && latest
                    .as_ref()
                    .is_none_or(|latest| run.value.number > latest.value.number)
            {
                latest = Some(run);
            }
        }
        Ok(latest)
    }

    pub(super) fn open_run(&self) -> Result<Option<Stored<Run>>, Error> {
        let latest = self.latest_run()?;
        Ok(latest.filter(|run| run.value.outcome.is_none()))
    }

    pub(super) fn remove_material(&self, run_id: &str, path: &str) -> Result<(), Error> {
        let run = Path::new(RUNS).join(run_id);
        let inside = Path::new(path).strip_prefix(&run).ok();
        let is_inside = inside.is_some_and(|inside| {
            let mut names = inside.components().peekable();
            names.peek().is_some() && names.all(|name| matches!(name, Component::Normal(_)))
        });
        if !is_inside {
            return Err(unreadable(&self.directory.join(run_file(run_id))));
        }
        let path = self.directory.join(path);
        let removed = match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(&path),
            Ok(_) => fs::remove_file(&path),
            Err(error) => Err(error),
        };
        match removed {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(Error::output(
                "OUTPUT_FAILED",
                format!("{} could not be removed", path.display()),
            )),
            _ => Ok(()),
        }
    }

    pub(super) fn check_generation(&self, generation: u64) -> Result<(), Error> {
        if self.owner()?.generation == generation {
            return Ok(());
        }
        Err(Error::output(
            "STALE_GENERATION",
            "the work belongs to another session generation; nothing was written",
        ))
    }

    pub(super) fn lock_writes(&self) -> Result<File, Error> {
        let path = self.directory.join(WRITE_LOCK);
        let file = open_lock(&path)?;
        file.lock().map_err(|_| lock_failed(&path))?;
        Ok(file)
    }

    pub(super) fn replace<T: Serialize>(
        &self,
        file: &str,
        version: u64,
        value: T,
    ) -> Result<Stored<T>, Error> {
        let path = self.directory.join(file);
        if let Some(parent) = path.parent() {
            create_directory(parent)?;
        }
        let stored = Stored { version, value };
        write_json(&path, &stored)?;
        Ok(stored)
    }
}
