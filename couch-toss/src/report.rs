use std::collections::BTreeMap;

use couch_handover::model::Error;

use crate::config::{EFFORT, MODEL};
use crate::ledger::{Ledger, ReviewerStatus};
use crate::outbound;
use crate::protocol::{
    CheckStatus, RotationReason, VerificationMethod, VerificationStatus, WorkStatus,
};
use crate::run::{Coverage, Round, load_ledger, read_round};
use crate::store::{
    self, Effect, EffectOutcome, Mapping, Run, RunOutcome, RunRotation, SendRecord, Workflow,
};

const UNMEASURED: &str = "미측정";
const UNVERIFIABLE: &str = "UNVERIFIABLE";
const NONE: &str = "없음";

pub fn render(workflow: &Workflow, run: &Run) -> Result<String, Error> {
    let ledger = load_ledger(workflow, &run.run_id).ok();
    let rounds: Option<Vec<_>> = (1..=run.round)
        .map(|number| read_round(workflow, &run.run_id, number).ok())
        .collect();
    let sends = sends(workflow, run)?;
    let mapping = workflow.read::<Mapping>(&store::mapping_file(&run.provider))?;
    let session = workflow.owner()?.active_session;
    let snapshot = rounds.as_ref().map(|rounds| {
        let last = rounds.last();
        last.map_or(NONE, |round| &round.manifests[0].snapshot_id)
    });

    let lines = [
        ("결과", result(run)),
        ("리뷰어", reviewer(run, &sends)),
        ("리뷰 횟수", reviews(rounds.as_deref())),
        ("지적", findings(ledger.as_ref())),
        ("변경 사항", changes(ledger.as_ref())),
        ("검증", verification(workflow, run, rounds.as_deref())),
        ("최종 스냅샷", snapshot.unwrap_or(UNMEASURED).to_owned()),
        (
            "채팅",
            mapping.map_or(NONE.to_owned(), |mapping| mapping.value.chat_url),
        ),
        (
            "비용/전송량",
            transfer(&sends, has_unknown_send(workflow, run)?, rounds.as_deref()),
        ),
        ("Claude 세션 교체", rotations(&run.rotations)),
        ("Claude 컨텍스트", context(run)),
        (
            "활성 Claude 세션",
            format!("{session} (열기: claude --resume {session})"),
        ),
        (
            "잔여 작업 / 중단 사유",
            remaining(run, ledger.as_ref(), &running_processes(workflow, run)?),
        ),
    ];
    Ok(lines
        .iter()
        .map(|(name, value)| format!("{name}: {value}\n"))
        .collect())
}

fn result(run: &Run) -> String {
    match run.outcome {
        None => format!("진행 중 ({})", name(&run.phase)),
        Some(outcome) => name(&outcome),
    }
}

fn reviewer(run: &Run, sends: &[SendRecord]) -> String {
    let labels = sends.last().map(|send| &send.labels);
    let label = |text: Option<&String>| text.map_or(UNMEASURED.to_owned(), String::clone);
    let model = label(labels.and_then(|labels| labels.model.text.as_ref()));
    let effort = label(labels.and_then(|labels| labels.after_reply.text.as_ref()));
    format!(
        "{} / {MODEL} / {EFFORT} (화면 선택값: {model}, {effort} / 실제 응답 모델: {UNVERIFIABLE})",
        run.provider
    )
}

fn reviews(rounds: Option<&[Round]>) -> String {
    let is_reviewed = |round: &&Round| round.messages.iter().any(|one| one.response.is_some());
    rounds.map_or(UNMEASURED.to_owned(), |rounds| {
        rounds.iter().filter(is_reviewed).count().to_string()
    })
}

fn findings(ledger: Option<&Ledger>) -> String {
    let Some(ledger) = ledger else {
        return UNMEASURED.to_owned();
    };
    let count = |status| {
        let findings = ledger.findings().iter();
        findings.filter(|finding| finding.status == status).count()
    };
    format!(
        "발견 {}건 / 해결 {}건 / 철회 {}건 / 잔여 {}건",
        ledger.findings().len(),
        count(ReviewerStatus::Resolved),
        count(ReviewerStatus::Withdrawn),
        count(ReviewerStatus::Open),
    )
}

fn changes(ledger: Option<&Ledger>) -> String {
    let Some(ledger) = ledger else {
        return UNMEASURED.to_owned();
    };
    let fixed = ledger
        .findings()
        .iter()
        .filter(|finding| finding.work_status == Some(WorkStatus::Fixed));
    let fixed: Vec<_> = fixed
        .map(|finding| {
            let evidence = finding.evidence.as_deref().unwrap_or_default();
            let evidence = outbound::screen(evidence);
            let evidence = evidence.split_whitespace().collect::<Vec<_>>().join(" ");
            format!("\n- {} {}: {evidence}", finding.id, finding.path)
        })
        .collect();
    match fixed.is_empty() {
        true => NONE.to_owned(),
        false => fixed.concat(),
    }
}

fn verification(workflow: &Workflow, run: &Run, rounds: Option<&[Round]>) -> String {
    let Some((rounds, last)) = rounds.and_then(|rounds| Some((rounds, rounds.last()?))) else {
        return format!(
            "필수 테스트 {UNMEASURED} / 독립 검증 {UNMEASURED} / 미검증 항목 {UNMEASURED}"
        );
    };
    let manifest = &last.manifests[0];
    let checks = manifest.checks.iter();
    let checks = checks.map(|check| format!("{} {}", check.name, name(&check.status)));

    let responses = rounds
        .iter()
        .flat_map(|round| &round.messages)
        .filter_map(|message| message.response.as_ref());
    let mut methods = BTreeMap::new();
    for row in responses.flat_map(|response| &response.verification) {
        let is_inspected = row.status == VerificationStatus::Inspected;
        if is_inspected && row.method != VerificationMethod::None {
            *methods.entry(name(&row.method)).or_insert(0) += 1;
        }
    }
    let methods = methods
        .into_iter()
        .map(|(method, count)| format!("{method} {count}건"));

    let unpassed = manifest
        .checks
        .iter()
        .filter(|check| check.status != CheckStatus::Pass);
    let mut open: Vec<_> = unpassed
        .map(|check| format!("테스트 {}", check.name))
        .collect();
    match Coverage::read(workflow, run) {
        Ok(coverage) => open.extend(coverage.uninspected().map(|id| format!("자료 {id}"))),
        Err(_) => open.push(format!("자료 {UNMEASURED}")),
    }
    let not_scanned = rounds
        .iter()
        .flat_map(|round| &round.manifests)
        .flat_map(|manifest| &manifest.not_scanned);
    open.extend(not_scanned.map(|path| format!("비밀 검사 {path}")));
    let left_out = manifest.out_of_scope.iter();
    open.extend(left_out.map(|path| format!("범위 밖 변경 {path}")));
    open.sort();
    open.dedup();
    format!(
        "필수 테스트 {} / 독립 검증 {} / 미검증 항목 {}",
        listed(checks),
        listed(methods),
        listed(open.into_iter())
    )
}

fn transfer(sends: &[SendRecord], has_unknown: bool, rounds: Option<&[Round]>) -> String {
    if has_unknown {
        return format!(
            "메시지 {UNMEASURED}, 리뷰 자료 {UNMEASURED} / ChatGPT 토큰 {UNMEASURED} / Claude 토큰·비용 {UNMEASURED}"
        );
    }
    let bytes = rounds.map_or(UNMEASURED.to_owned(), |rounds| {
        let mut bytes = 0;
        for round in rounds {
            let was_sent = |id: &str| sends.iter().any(|send| send.request_id == id);
            let messages = round.messages.iter();
            for message in messages.filter(|message| was_sent(&message.request_id)) {
                let artifacts = round.manifests[message.manifest].artifacts.iter();
                let sent = artifacts.filter(|one| message.artifacts.contains(&one.id));
                bytes += message.text.len() as u64 + sent.map(|one| one.bytes).sum::<u64>();
            }
        }
        format!("{bytes}바이트")
    });
    format!(
        "메시지 {}건 전송, 리뷰 자료 {bytes} / ChatGPT 토큰 {UNMEASURED} / Claude 토큰·비용 {UNMEASURED}",
        sends.len()
    )
}

fn rotations(rotations: &[RunRotation]) -> String {
    let count = |reason| {
        let rotations = rotations.iter();
        rotations
            .filter(|rotation| rotation.reason == reason)
            .count()
    };
    format!(
        "최초 진입 {}회 / 400k 기준 {}회",
        count(RotationReason::EntryContext),
        count(RotationReason::ContextLimit)
    )
}

fn context(run: &Run) -> String {
    let tokens = |tokens: Option<u64>| {
        tokens.map_or(UNMEASURED.to_owned(), |tokens| format!("{tokens}토큰"))
    };
    let rotations = run.rotations.iter().map(|rotation| {
        format!(
            "{} → {}",
            tokens(rotation.tokens_before),
            tokens(rotation.tokens_after)
        )
    });
    format!(
        "교체 전후 {} / 최종 세션 {}",
        listed(rotations),
        tokens(run.context_tokens)
    )
}

fn remaining(run: &Run, ledger: Option<&Ledger>, processes: &[u32]) -> String {
    let mut remaining = Vec::new();
    if let Some(stop) = &run.stop {
        remaining.push(format!(
            "{}: {}",
            stop.code,
            outbound::screen(&stop.message)
        ));
        match stop.code.as_str() {
            "BLOCKED_PERMISSION" => remaining.push(
                "권한 문제를 해결한 뒤 처음 대화에서 /couch-toss chatgpt로 재개. 새 작업 요청이 오기 전에는 check·resolve를 실행할 수 없음".to_owned()
            ),
            "BLOCKED_SECRET" => remaining.push(
                "전송할 경로와 지문을 사용자가 승인한 경우에만 처음 대화에서 couch-toss allow 실행".to_owned()
            ),
            _ => {}
        }
    }
    let processes = processes.iter();
    remaining.extend(processes.map(|process| format!("종료를 확인하지 못한 프로세스 {process}")));
    let open: Vec<_> = ledger
        .into_iter()
        .flat_map(Ledger::open)
        .map(|finding| finding.id.as_str())
        .collect();
    if !open.is_empty() {
        remaining.push(format!("미해결 지적 {}", open.join(", ")));
    }
    if let Some(RunOutcome::Blocked | RunOutcome::Paused | RunOutcome::LimitReached) = run.outcome {
        remaining.push("원인을 해결하고 다시 실행하면 이 리뷰를 이어서 진행".to_owned());
    }
    listed(remaining.into_iter())
}

fn sends(workflow: &Workflow, run: &Run) -> Result<Vec<SendRecord>, Error> {
    let mut sends = Vec::new();
    for entry in workflow.journal()?.value.entries {
        let is_sent = entry.effect == Effect::Send && entry.outcome == Some(EffectOutcome::Done);
        if is_sent && entry.run_id == run.run_id {
            let send = workflow.read::<SendRecord>(&store::send_file(&entry.id))?;
            sends.extend(send.map(|send| send.value));
        }
    }
    Ok(sends)
}

fn has_unknown_send(workflow: &Workflow, run: &Run) -> Result<bool, Error> {
    let entries = workflow.journal()?.value.entries;
    Ok(entries.iter().any(|entry| {
        entry.effect == Effect::Send
            && entry.run_id == run.run_id
            && matches!(entry.outcome, None | Some(EffectOutcome::Unknown))
    }))
}

fn running_processes(workflow: &Workflow, run: &Run) -> Result<Vec<u32>, Error> {
    let mut processes = Vec::new();
    for entry in workflow.journal()?.value.entries {
        if entry.effect == Effect::Send && entry.run_id == run.run_id {
            let send = workflow.read::<SendRecord>(&store::send_file(&entry.id))?;
            processes.extend(send.and_then(|send| send.value.running_process));
        }
    }
    Ok(processes)
}

fn listed(items: impl Iterator<Item = String>) -> String {
    let items: Vec<_> = items.collect();
    match items.is_empty() {
        true => NONE.to_owned(),
        false => items.join(", "),
    }
}

fn name(value: &impl serde::Serialize) -> String {
    let name = serde_json::to_value(value).ok();
    let name = name.as_ref().and_then(serde_json::Value::as_str);
    name.unwrap_or(UNMEASURED).to_owned()
}
