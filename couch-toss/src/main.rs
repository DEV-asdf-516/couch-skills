use std::env;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;
use clap::error::ErrorKind;
use couch_handover::cli::usage_error;
use couch_handover::model::Error;
use couch_handover::output;
use couch_toss::chatgpt::{self, ChatGpt};
use couch_toss::cli::{
    AllowOptions, CheckOptions, ClipCommand, Command, Options, Provider, ResolveOptions,
    RunOptions, ScopeOptions, SetupOptions, StopOptions, TurnsOptions,
};
use couch_toss::outbound::{APPROVALS_FILE, Approvals};
use couch_toss::protocol::CheckStatus;
use couch_toss::run::{self, Parts, Step};
use couch_toss::snapshot::{self, Scope};
use couch_toss::store::{
    self, Entry, Run, RunOutcome, SessionRecord, StopReason, Store, Stored, WORKFLOW_FILE,
    Workflow, WorkflowRecord,
};
use couch_toss::{clip, config, continuation, evidence, hook, report};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;

fn main() -> ExitCode {
    let options = match Options::try_parse() {
        Ok(options) => options,
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            ) =>
        {
            print!("{error}");
            return ExitCode::SUCCESS;
        }
        Err(error) => return fail(&usage_error(&error)),
    };
    let result = match &options.command {
        Command::Setup(options) => setup(options),
        Command::Run(options) => run(options),
        Command::Scope(options) => scope(options),
        Command::Check(options) => check(options),
        Command::Resolve(options) => resolve(options),
        Command::Turns(options) => turns(options),
        Command::Status => status(),
        Command::Stop(options) => stop(options),
        Command::Allow(options) => allow(options),
        Command::Clip(command) => clip(command),
        Command::Hook => hook(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => fail(&error),
    }
}

fn setup(options: &SetupOptions) -> Result<(), Error> {
    Provider::parse(&options.provider)?;
    let store = Store::open(Path::new("."))?;
    let project = options
        .project_url
        .as_deref()
        .zip(options.project_name.as_deref());
    config::write(store.root(), project)?;

    let machine = store::machine_directory()?;
    if options.accept_terms_risk {
        config::accept_terms(&machine)?;
    }
    let state = match config::check_terms(&machine) {
        Ok(()) => "accepted on this machine",
        Err(error) if error.code == config::TERMS_RISK_NOT_ACCEPTED => {
            "not accepted; nothing is sent until setup runs with --accept-terms-risk"
        }
        Err(error) => return Err(error),
    };
    let text = format!(
        "config: {}\n\n{}\n\nterms risk: {state}\n",
        config::PATH,
        config::TERMS_NOTICE,
    );
    output::write_stdout(text.as_bytes())
}

struct Work {
    store: Store,
    workflow: Workflow,
    generation: u64,
}

impl Work {
    fn open() -> Result<Self, Error> {
        let session = current_session()?;
        let store = Store::open(Path::new("."))?;
        let workflow = known_workflow(&store, &session)?;
        Self::of(store, workflow, &session)
    }

    fn of(store: Store, workflow: Workflow, session: &str) -> Result<Self, Error> {
        let owner = workflow.owner()?;
        if owner.active_session != session {
            return Err(Error::selection(
                "SESSION_RETIRED",
                format!("the work belongs to session {}", owner.active_session),
            ));
        }
        Ok(Self {
            store,
            workflow,
            generation: owner.generation,
        })
    }

    fn supervise(run_id: &str) -> Result<Self, Error> {
        let session = current_session()?;
        let store = Store::open(Path::new("."))?;
        let workflow = known_workflow(&store, &session)?;
        let record = workflow.read::<WorkflowRecord>(WORKFLOW_FILE)?;
        let is_root = record.is_some_and(|stored| stored.value.root_session == session);
        let is_stopped = stored_run(&workflow, run_id)?.is_some_and(|run| run.can_continue());
        if !(is_root && is_stopped) {
            return Self::of(store, workflow, &session);
        }
        let generation = workflow.owner()?.generation;
        Ok(Self {
            store,
            workflow,
            generation,
        })
    }

    fn open_run(&self, run_id: &str) -> Result<Run, Error> {
        stored_run(&self.workflow, run_id)?
            .filter(|run| run.outcome.is_none())
            .ok_or_else(run_not_found)
    }

    fn scoped_run_directory(&self, run_id: &str) -> Result<PathBuf, Error> {
        stored_run(&self.workflow, run_id)?
            .filter(|run| run.outcome.is_none() || run.can_continue())
            .ok_or_else(run_not_found)?;
        let path = self.workflow.directory().join(store::run_file(run_id));
        Ok(path.with_file_name(""))
    }

    fn run_directory(&self, run_id: &str) -> Result<PathBuf, Error> {
        self.open_run(run_id)?;
        let path = self.workflow.directory().join(store::run_file(run_id));
        Ok(path.with_file_name(""))
    }

    fn replace<T: Serialize + DeserializeOwned>(&self, file: &str, value: T) -> Result<(), Error> {
        let current = self.workflow.read::<T>(file)?;
        let version = current.map_or(0, |current| current.version);
        self.workflow.write(file, self.generation, version, value)?;
        Ok(())
    }
}

fn current_session() -> Result<String, Error> {
    env::var("CLAUDE_CODE_SESSION_ID").map_err(|_| {
        Error::selection(
            "NO_CURRENT_SESSION",
            "CLAUDE_CODE_SESSION_ID does not name a session",
        )
    })
}

fn run_not_found() -> Error {
    Error::selection("RUN_NOT_FOUND", "the workflow has no such open run")
}

fn stored_run(workflow: &Workflow, run_id: &str) -> Result<Option<Run>, Error> {
    if run_id.contains(['/', '.']) {
        return Err(run_not_found());
    }
    let run = workflow.read::<Run>(&store::run_file(run_id))?;
    Ok(run.map(|run| run.value))
}

fn known_workflow(store: &Store, session: &str) -> Result<Workflow, Error> {
    store.find(session)?.ok_or_else(|| {
        Error::selection(
            "WORKFLOW_NOT_FOUND",
            "this session has no workflow in this worktree",
        )
    })
}

fn latest_run() -> Result<(Workflow, Run), Error> {
    let store = Store::open(Path::new("."))?;
    let workflow = known_workflow(&store, &current_session()?)?;
    let run = workflow.latest_run()?;
    let Some(Stored { value: run, .. }) = run else {
        return Err(Error::selection(
            "RUN_NOT_FOUND",
            "the workflow has no run yet",
        ));
    };
    Ok((workflow, run))
}

fn run(options: &RunOptions) -> Result<(), Error> {
    let provider = Provider::parse(&options.provider)?;
    let session = current_session()?;
    let store = Store::open(Path::new("."))?;
    let config = config::load(store.root())?;
    config::check_terms(&store::machine_directory()?)?;
    let record = store
        .session(&session)?
        .filter(|record| record.call.is_some());
    let record = record.ok_or_else(|| {
        Error::selection(
            "HOOK_NOT_ACTIVE",
            "no couch-toss hook recorded this call; start the run through the couch-toss skill",
        )
    })?;
    let workflow = store.find_or_create(&session)?;
    let owned = workflow.owner()?;
    let generation = (owned.active_session == session).then_some(owned.generation);
    store.change_session(&session, |known| {
        known.map(|known| SessionRecord {
            call: None,
            generation: generation.or(known.generation),
            ..known
        })
    })?;
    let owner = owned.active_session;
    let active = match workflow.rotation_to(&owner)? {
        Some(_) => owner,
        None => session,
    };
    let work = Work::of(store, workflow, &active)?;

    work.store.remove_old_material()?;
    let admission = work
        .store
        .admit(&work.workflow, provider.name(), work.generation)?;
    let statement = options.sent.as_deref().map(|id| (id, true));
    let statement = statement.or(options.not_sent.as_deref().map(|id| (id, false)));
    match (statement, &options.chat) {
        (Some((request_id, true)), Some(chat)) => {
            if !chatgpt::is_project_chat(&config.project_url, chat) {
                return Err(Error::usage(
                    "INVALID_CHAT",
                    "--chat is not the address of a chat in the configured ChatGPT project",
                ));
            }
            run::state_sent_chat(&work.workflow, work.generation, request_id, chat)?;
        }
        (Some((request_id, was_sent)), _) => {
            run::state_delivery(&work.workflow, work.generation, request_id, was_sent)?;
        }
        (None, _) => {}
    }
    let parts = Parts {
        workflow: &work.workflow,
        generation: work.generation,
        provider: match provider {
            Provider::ChatGpt => &ChatGpt::new(&config),
        },
        config: &config,
    };
    let mut run = admission.run.value.clone();
    let step = run::drive(&mut run, &parts, &work.store, &record)?;
    let warning_tokens = config.rotation.warning_tokens;
    if let Some(tokens) = run
        .context_tokens
        .filter(|tokens| *tokens >= warning_tokens)
    {
        eprintln!("warning[CONTEXT_NEAR_LIMIT]: the context of this session holds {tokens} tokens");
    }
    match step {
        Step::Act(action) => print(&json!(action)),
        _ => output::write_stdout(report::render(&work.workflow, &run)?.as_bytes()),
    }
}

fn hook() -> Result<(), Error> {
    let input = serde_json::from_reader(io::stdin().lock())
        .map_err(|_| Error::document("INVALID_HOOK_INPUT", "stdin holds no hook input"))?;
    match hook::decide(&input)? {
        Some(decision) => print(&decision),
        None => Ok(()),
    }
}

fn resolve(options: &ResolveOptions) -> Result<(), Error> {
    let work = Work::open()?;
    let run = work.open_run(&options.run)?;
    run::resolve(
        &work.workflow,
        work.generation,
        &run,
        &options.finding,
        options.status,
        &options.evidence,
    )?;
    print(&json!({"finding": options.finding, "status": options.status}))
}

fn turns(options: &TurnsOptions) -> Result<(), Error> {
    let store = Store::open(Path::new("."))?;
    let workflow = known_workflow(&store, &current_session()?)?;
    let text = continuation::turn(
        &workflow,
        &options.rotation,
        options.turn,
        options.include_tools,
    )?;
    output::write_stdout(text.as_bytes())
}

fn status() -> Result<(), Error> {
    let (workflow, run) = latest_run()?;
    output::write_stdout(report::render(&workflow, &run)?.as_bytes())
}

fn stop(options: &StopOptions) -> Result<(), Error> {
    let (workflow, mut run) = latest_run()?;
    let generation = workflow.owner()?.generation;
    if options.discard {
        let run = run::discard(&workflow, generation, &run.run_id)?;
        return output::write_stdout(report::render(&workflow, &run)?.as_bytes());
    }
    if run.outcome.is_some() {
        return Err(Error::selection(
            "RUN_NOT_FOUND",
            "the workflow has no open run; stop --discard ends a resumable run so that the next run command starts a new one",
        ));
    }
    let reason = StopReason {
        code: "STOPPED_BY_USER".to_owned(),
        message: "the run was stopped on request".to_owned(),
    };
    run::end(
        &workflow,
        generation,
        &mut run,
        RunOutcome::Paused,
        Some(reason),
    )?;
    output::write_stdout(report::render(&workflow, &run)?.as_bytes())
}

fn scope(options: &ScopeOptions) -> Result<(), Error> {
    let work = Work::supervise(&options.run)?;
    work.scoped_run_directory(&options.run)?;
    let root = work.store.root();
    let record = work.workflow.read::<WorkflowRecord>(WORKFLOW_FILE)?;
    let leaves_out_config =
        record.is_some_and(|Stored { value, .. }| value.entry == Some(Entry::Empty));
    if !options.confirm {
        let base = snapshot::find_base(root, options.base.as_deref())?;
        let changed = snapshot::changed_paths(root, &base, leaves_out_config)?;
        return print(&json!({"base": base, "changed": changed}));
    }
    let input = serde_json::from_reader(io::stdin().lock())
        .map_err(|error| Error::usage("INVALID_SCOPE", error.to_string()))?;
    let scope = Scope::confirm(root, input, leaves_out_config)?;
    let confirmed = json!({"base": scope.base, "paths": scope.paths});
    work.replace(&snapshot::scope_file(&options.run), scope)?;
    print(&confirmed)
}

fn check(options: &CheckOptions) -> Result<(), Error> {
    let work = Work::open()?;
    let run_directory = work.run_directory(&options.run)?;
    let scope = work
        .workflow
        .read::<Scope>(&snapshot::scope_file(&options.run))?
        .ok_or_else(|| Error::selection("SCOPE_NOT_FOUND", "the run has no confirmed scope"))?;
    let result = evidence::run_check(&scope.value, &options.name, &run_directory)?;
    let report = json!({
        "check": result.name,
        "status": match result.has_passed() {
            true => CheckStatus::Pass,
            false => CheckStatus::Fail,
        },
        "exit_code": result.exit_code,
        "code_changed": result.before != result.after,
        "log": run_directory.join(&result.log),
    });
    work.replace(&evidence::check_file(&options.run, &options.name), result)?;
    print(&report)
}

fn allow(options: &AllowOptions) -> Result<(), Error> {
    let work = Work::open()?;
    let approvals = work.workflow.read::<Approvals>(APPROVALS_FILE)?;
    let mut approvals = approvals.map_or_else(Approvals::default, |stored| stored.value);
    approvals.allow(&options.path, &options.sha256)?;
    work.replace(APPROVALS_FILE, approvals)?;
    print(&json!({"allowed": options.path, "sha256": options.sha256}))
}

fn clip(command: &ClipCommand) -> Result<(), Error> {
    let replies = env::var_os(clip::REPLIES_VARIABLE).ok_or_else(|| {
        Error::usage(
            "USAGE",
            format!("{} does not name a directory", clip::REPLIES_VARIABLE),
        )
    })?;
    let machine = store::machine_directory()?;
    let holder = replies.to_string_lossy();
    let answer = match command {
        ClipCommand::Arm => {
            clip::arm(&machine, &holder)?;
            "ARMED\n"
        }
        ClipCommand::Save { request_id } => {
            match clip::save(&machine, &holder, request_id, Path::new(&replies))? {
                true => "SAVED\n",
                false => "NO_MATCH\n",
            }
        }
    };
    output::write_stdout(answer.as_bytes())
}

fn print(value: &serde_json::Value) -> Result<(), Error> {
    output::write_stdout(format!("{value}\n").as_bytes())
}

fn fail(error: &Error) -> ExitCode {
    eprintln!("{error}");
    ExitCode::from(error.exit_code)
}
