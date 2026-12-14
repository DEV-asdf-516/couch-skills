use couch_handover::model::Error;
use serde::{Deserialize, Serialize};

use crate::protocol::{self, Finding, ResolvedStatus, ReviewResponse, Severity, WorkStatus};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ledger {
    findings: Vec<LedgerFinding>,
    links: Vec<Link>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LedgerFinding {
    pub id: String,
    pub severity: Severity,
    pub path: String,
    pub line: u32,
    pub issue: String,
    pub fix: String,
    pub status: ReviewerStatus,
    pub reported_round: u32,
    pub work_status: Option<WorkStatus>,
    pub evidence: Option<String>,
    pub work_round: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DueFinding {
    pub id: String,
    pub severity: Severity,
    pub path: String,
    pub line: u32,
    pub issue: String,
    pub fix: String,
    pub reported_round: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_status: Option<WorkStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_round: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReviewerStatus {
    Open,
    Resolved,
    Withdrawn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    id: String,
    finding_id: String,
}

impl Ledger {
    pub fn encode(&self) -> Result<String, Error> {
        protocol::encode(self)
    }

    pub fn decode(text: &str) -> Result<Self, Error> {
        protocol::decode(text)
    }

    pub fn findings(&self) -> &[LedgerFinding] {
        &self.findings
    }

    pub fn open(&self) -> impl Iterator<Item = &LedgerFinding> {
        self.findings
            .iter()
            .filter(|finding| finding.status == ReviewerStatus::Open)
    }

    pub fn find(&self, id: &str) -> Option<&LedgerFinding> {
        self.position(id).map(|position| &self.findings[position])
    }

    pub fn apply(&mut self, response: &ReviewResponse) {
        for resolved in &response.resolved {
            let position = self.position(&resolved.id);
            let finding = position.map(|position| &mut self.findings[position]);
            if let Some(finding) = finding.filter(|finding| finding.status == ReviewerStatus::Open)
            {
                finding.status = match resolved.status {
                    ResolvedStatus::Resolved => ReviewerStatus::Resolved,
                    ResolvedStatus::Withdrawn => ReviewerStatus::Withdrawn,
                };
            }
        }

        let named = response.findings.iter().map(|finding| &finding.id);
        let named: Vec<_> = named.filter_map(|id| self.position(id)).collect();
        let mut unnamed: Vec<_> = (0..self.findings.len())
            .filter(|position| !named.contains(position))
            .filter(|position| self.findings[*position].status == ReviewerStatus::Open)
            .collect();
        for finding in &response.findings {
            if let Some(position) = self.position(&finding.id) {
                self.findings[position].report(finding, response.round);
                continue;
            }
            let repeated = unnamed
                .iter()
                .position(|position| self.findings[*position].is_same(finding));
            if let Some(index) = repeated {
                let known = &mut self.findings[unnamed.remove(index)];
                known.report(finding, response.round);
                self.links.push(Link {
                    id: finding.id.clone(),
                    finding_id: known.id.clone(),
                });
                continue;
            }
            self.findings
                .push(LedgerFinding::new(finding, response.round));
        }
    }

    pub fn resolve(
        &mut self,
        id: &str,
        status: WorkStatus,
        evidence: &str,
        round: u32,
    ) -> Result<(), Error> {
        let position = self.position(id).ok_or_else(|| {
            Error::selection("FINDING_NOT_FOUND", "the run has no finding with this id")
        })?;
        let finding = &mut self.findings[position];
        if finding.status != ReviewerStatus::Open {
            return Err(Error::selection(
                "FINDING_CLOSED",
                "the reviewer already closed this finding",
            ));
        }
        if evidence.trim().is_empty() {
            return Err(Error::usage(
                "EVIDENCE_REQUIRED",
                "a work status needs evidence",
            ));
        }
        finding.work_status = Some(status);
        finding.evidence = Some(evidence.to_owned());
        finding.work_round = Some(round);
        Ok(())
    }

    fn position(&self, id: &str) -> Option<usize> {
        let link = self.links.iter().find(|link| link.id == id);
        let first_id = link.map_or(id, |link| &link.finding_id);
        self.findings
            .iter()
            .position(|finding| finding.id == first_id)
    }
}

impl LedgerFinding {
    pub fn needs_work(&self) -> bool {
        self.status == ReviewerStatus::Open
            && self
                .work_round
                .is_none_or(|round| round < self.reported_round)
    }

    pub fn due(&self) -> DueFinding {
        DueFinding {
            id: self.id.clone(),
            severity: self.severity,
            path: self.path.clone(),
            line: self.line,
            issue: self.issue.clone(),
            fix: self.fix.clone(),
            reported_round: self.reported_round,
            work_status: self.work_status,
            work_round: self.work_round,
        }
    }

    fn new(finding: &Finding, round: u32) -> Self {
        Self {
            id: finding.id.clone(),
            severity: finding.severity,
            path: finding.path.clone(),
            line: finding.line,
            issue: finding.issue.clone(),
            fix: finding.fix.clone(),
            status: ReviewerStatus::Open,
            reported_round: round,
            work_status: None,
            evidence: None,
            work_round: None,
        }
    }

    fn report(&mut self, finding: &Finding, round: u32) {
        *self = Self {
            id: self.id.clone(),
            status: self.status,
            work_status: self.work_status,
            evidence: self.evidence.take(),
            work_round: self.work_round,
            ..Self::new(finding, round)
        };
    }

    fn is_same(&self, finding: &Finding) -> bool {
        self.path.trim() == finding.path.trim() && self.issue.trim() == finding.issue.trim()
    }
}
