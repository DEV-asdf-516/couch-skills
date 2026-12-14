use std::path::Path;
use std::process::ExitCode;

use clap::Parser;
use clap::error::ErrorKind;
use couch_handover::Content;
use couch_handover::cli::{self, Command, ListFormat, ListOptions, Options};
use couch_handover::model::{Error, Warning};
use couch_handover::output;
use couch_handover::redact::Redactor;
use couch_handover::resolver::{self, ListedSession};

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
        Err(error) => return fail(&cli::usage_error(&error), &Redactor::built_in()),
    };
    if let Some(Command::List(options)) = &options.command {
        let redactor = Redactor::built_in();
        return match list(options, &redactor) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => fail(&error, &redactor),
        };
    }
    let redactor = match Redactor::load(options.redact_rules.as_deref(), options.no_redact) {
        Ok(redactor) => redactor,
        Err(error) => return fail(&error, &Redactor::built_in()),
    };
    match run(&options, &redactor) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => fail(&error, &redactor),
    }
}

fn run(options: &Options, redactor: &Redactor) -> Result<(), Error> {
    let export = couch_handover::export(options, redactor).inspect_err(|_| {
        if redactor.is_disabled {
            print_warnings(&[couch_handover::redaction_disabled_warning()], redactor);
        }
    })?;
    print_warnings(&export.warnings, redactor);
    let encoded = match export.content {
        Content::Document(encoded) => encoded,
        Content::Parts(partition) => {
            let default_target = Path::new(output::DEFAULT_STEM);
            let target = options.output.as_deref().unwrap_or(default_target);
            output::write_directory(&partition.files, target, options.force, &export.sources)?;
            let mut paths = vec![target.to_owned()];
            paths.extend(partition.files.iter().map(|file| target.join(&file.name)));
            print_warnings(output::access_warning(&paths).as_slice(), redactor);
            eprintln!("parts: {}", partition.summary);
            eprintln!("output: {}", redactor.text(&target.to_string_lossy()));
            eprintln!("sha256: {}", partition.manifest_sha256);
            return Ok(());
        }
    };
    if let Some(choice) = &encoded.choice {
        eprintln!("format: {choice}");
    }
    if options.stdout {
        return output::write_stdout(&encoded.bytes);
    }
    if options.copy {
        return output::copy_to_clipboard(&encoded.bytes);
    }

    let default_target = Path::new(output::DEFAULT_STEM).with_extension(encoded.extension);
    let target = options.output.as_deref().unwrap_or(&default_target);
    let hash = output::write_output(&encoded.bytes, target, options.force, &export.sources)?;
    let warning = output::access_warning(&[target.to_owned()]);
    print_warnings(warning.as_slice(), redactor);
    eprintln!("output: {}", redactor.text(&target.to_string_lossy()));
    eprintln!("sha256: {hash}");
    Ok(())
}

const DEFAULT_LIST_LIMIT: u64 = 20;

fn list(options: &ListOptions, redactor: &Redactor) -> Result<(), Error> {
    options.check()?;
    let (mut sessions, warnings) = resolver::list_sessions(options)?;
    print_warnings(&warnings, redactor);
    for session in &mut sessions {
        session.session_id = redactor.text(&session.session_id);
        session.cwd = session.cwd.as_deref().map(|cwd| redactor.text(cwd));
    }
    let limit = match options.format {
        ListFormat::Text if !options.all => Some(options.limit.unwrap_or(DEFAULT_LIST_LIMIT)),
        _ => options.limit,
    };
    let hidden = limit.map_or(0, |limit| {
        sessions
            .len()
            .saturating_sub(usize::try_from(limit).unwrap_or(usize::MAX))
    });
    sessions.truncate(sessions.len() - hidden);
    let mut text: String = match options.format {
        ListFormat::Text => sessions.iter().map(line).collect(),
        ListFormat::Json => format!("{:#}\n", serde_json::json!(sessions)),
    };
    if options.format == ListFormat::Text && options.limit.is_none() && hidden > 0 {
        text.push_str(&format!("... {hidden} more (--limit <N> or --all)\n"));
    }
    output::write_stdout(text.as_bytes())
}

fn line(session: &ListedSession) -> String {
    let cwd = session.cwd.as_deref().unwrap_or("-");
    let printable = cwd.chars().map(|c| match c.is_control() {
        true => c.escape_default().to_string(),
        false => c.to_string(),
    });
    let cells = [
        session.provider,
        session.host.unwrap_or("-"),
        &session.session_id,
        session.last_record_time.as_deref().unwrap_or("-"),
        &printable.collect::<String>(),
    ];
    let mark = if session.from_cache { "\tcache" } else { "" };
    format!("{}{mark}\n", cells.join("\t"))
}

fn print_warnings(warnings: &[Warning], redactor: &Redactor) {
    for warning in warnings {
        let text = redactor.text(&warning.to_string());
        eprintln!("warning[{}]: {text}", warning.code);
    }
}

fn fail(error: &Error, redactor: &Redactor) -> ExitCode {
    eprintln!("error[{}]: {}", error.code, redactor.text(&error.message));
    ExitCode::from(error.exit_code)
}
