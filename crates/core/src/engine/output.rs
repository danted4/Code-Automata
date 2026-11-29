//! What each agent step must answer with.
//!
//! Every type has a JSON Schema (handed to providers with structured output, which then validate
//! it themselves) and a validator (run on every answer, structured or extracted from text).

use std::collections::HashSet;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::agent::Outcome;

/// An answer an agent step must produce.
pub trait AgentOutput: DeserializeOwned + Sized {
    /// The top-level key that identifies this answer in free text.
    const KEY: &'static str;
    fn schema() -> Value;
    /// A short example of the expected JSON, for prompts.
    fn example() -> &'static str;
    fn validate(&self) -> Result<(), String>;
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionOut {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct QuestionsOut {
    pub questions: Vec<QuestionOut>,
}

impl AgentOutput for QuestionsOut {
    const KEY: &'static str = "questions";
    fn schema() -> Value {
        json!({
            "type": "object",
            "properties": { "questions": { "type": "array", "items": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "text": { "type": "string" },
                    "options": { "type": "array", "items": { "type": "string" } },
                    "required": { "type": "boolean" }
                },
                "required": ["id", "text", "options", "required"]
            } } },
            "required": ["questions"]
        })
    }
    fn example() -> &'static str {
        r#"{"questions":[{"id":"q1","text":"Which database?","options":["Postgres","SQLite"],"required":true}]}"#
    }
    fn validate(&self) -> Result<(), String> {
        if self.questions.is_empty() || self.questions.len() > 20 {
            return Err(format!(
                "give between 1 and 20 questions (got {})",
                self.questions.len()
            ));
        }
        unique_ids(self.questions.iter().map(|q| q.id.as_str()), "question")?;
        for q in &self.questions {
            if q.text.trim().is_empty() {
                return Err(format!("question {:?} has no text", q.id));
            }
            if q.options.len() > 8 {
                return Err(format!("question {:?} has more than 8 options", q.id));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PlanOut {
    pub plan: String,
}

impl AgentOutput for PlanOut {
    const KEY: &'static str = "plan";
    fn schema() -> Value {
        json!({
            "type": "object",
            "properties": { "plan": { "type": "string", "description": "The plan as markdown" } },
            "required": ["plan"]
        })
    }
    fn example() -> &'static str {
        r##"{"plan":"# Title\n\n## Overview\n...\n\n## Implementation Steps\n1. ...\n2. ..."}"##
    }
    fn validate(&self) -> Result<(), String> {
        let plan = self.plan.trim();
        if plan.len() < 40 {
            return Err("the plan is empty or too short to act on".into());
        }
        if !plan.lines().any(|l| l.trim_start().starts_with('#')) {
            return Err("the plan needs markdown headings".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubtaskKindOut {
    Dev,
    Qa,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtaskOut {
    pub id: String,
    pub kind: SubtaskKindOut,
    pub title: String,
    pub detail: String,
    #[serde(default)]
    pub progress_label: Option<String>,
    /// In a workspace, the repository folders the subtask changes (guidance only).
    #[serde(default)]
    pub repos: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SubtasksOut {
    pub subtasks: Vec<SubtaskOut>,
}

impl AgentOutput for SubtasksOut {
    const KEY: &'static str = "subtasks";
    fn schema() -> Value {
        json!({
            "type": "object",
            "properties": { "subtasks": { "type": "array", "items": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "pattern": "^[A-Za-z0-9_-]+$" },
                    "kind": { "type": "string", "enum": ["dev", "qa"] },
                    "title": { "type": "string" },
                    "detail": { "type": "string" },
                    "progressLabel": { "type": "string" },
                    "repos": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["id", "kind", "title", "detail"]
            } } },
            "required": ["subtasks"]
        })
    }
    fn example() -> &'static str {
        r#"{"subtasks":[{"id":"dev-1","kind":"dev","title":"Add endpoint","detail":"Create ... in src/...","progressLabel":"Adding endpoint"},{"id":"qa-1","kind":"qa","title":"Verify endpoint","detail":"Run the tests and check ..."}]}"#
    }
    fn validate(&self) -> Result<(), String> {
        // No upper limit: the planner judges how many subtasks the work needs.
        if !self.subtasks.iter().any(|s| s.kind == SubtaskKindOut::Dev) {
            return Err("include at least one dev subtask".into());
        }
        // QA always ends with the engine's own review, so the planner's QA subtasks are optional.
        unique_ids(self.subtasks.iter().map(|s| s.id.as_str()), "subtask")?;
        for s in &self.subtasks {
            if crate::util::validate_task_id(&s.id).is_err() {
                return Err(format!(
                    "subtask id {:?} must use only letters, digits, '-' and '_'",
                    s.id
                ));
            }
            if s.id == crate::task::ENGINE_REVIEW_ID {
                return Err(format!(
                    "{:?} is the engine's own review; give the subtask another id",
                    s.id
                ));
            }
            if s.title.trim().is_empty() || s.detail.trim().is_empty() {
                return Err(format!("subtask {:?} needs a title and a detail", s.id));
            }
        }
        Ok(())
    }
}

/// `learnings` in dev and QA answers: optional, empty when there is nothing lasting.
fn learnings_schema() -> Value {
    json!({
        "type": "array",
        "items": { "type": "string" },
        "description": "At most three lasting facts about this project that later tasks should know (a build or test quirk, a convention, a pitfall), one short sentence each; nothing about this machine, this task's progress, or what cannot be done. Usually empty."
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DevSaid {
    Fixed,
    Disputed,
}

/// A rework subtask's answer to one finding it was sent.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DevAnswerOut {
    pub id: String,
    pub said: DevSaid,
    #[serde(default)]
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DevOut {
    pub summary: String,
    #[serde(default)]
    pub handoff: String,
    /// What this subtask could not try itself; QA tries these first.
    #[serde(default)]
    pub unverified: Vec<String>,
    /// In a rework round: each finding sent, fixed or disputed.
    #[serde(default)]
    pub answers: Vec<DevAnswerOut>,
    /// Lasting facts about the project for later tasks (project memory).
    #[serde(default)]
    pub learnings: Vec<String>,
}

impl AgentOutput for DevOut {
    const KEY: &'static str = "summary";
    fn schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "summary": { "type": "string", "description": "What you changed, in a few lines" },
                "handoff": { "type": "string", "description": "What the next subtasks must know" },
                "unverified": { "type": "array", "items": { "type": "string" },
                                "description": "What you could not try yourself (for example a UI behaviour in a real page), one item each; QA tries these first. Empty when you tried everything." },
                "answers": { "type": "array", "items": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "The finding's id, F-<n>" },
                        "said": { "type": "string", "enum": ["fixed", "disputed"] },
                        "why": { "type": "string", "description": "For a dispute: why it is not a problem" }
                    },
                    "required": ["id", "said", "why"]
                }, "description": "In a rework round: one answer per finding you were sent. Empty otherwise." },
                "learnings": learnings_schema()
            },
            "required": ["summary", "handoff", "unverified", "answers"]
        })
    }
    fn example() -> &'static str {
        r#"{"summary":"Added the endpoint in src/api.rs and its route.","handoff":"The endpoint returns 404 until the store is wired in the next subtask.","unverified":[],"answers":[]}"#
    }
    fn validate(&self) -> Result<(), String> {
        if self.summary.trim().is_empty() {
            return Err("the summary is empty".into());
        }
        for a in &self.answers {
            if a.said == DevSaid::Disputed && a.why.trim().is_empty() {
                return Err(format!("the dispute of {} needs a reason", a.id));
            }
        }
        Ok(())
    }
}

/// A new problem in a QA answer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FindingOut {
    pub kind: crate::task::FindingKind,
    pub title: String,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub scenario: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RulingStatus {
    Open,
    Closed,
    DisputeAccepted,
    Duplicate,
}

/// A QA ruling on a finding already in the ledger.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RulingOut {
    pub id: String,
    pub status: RulingStatus,
    /// For a duplicate: the finding it repeats.
    #[serde(default)]
    pub of: Option<String>,
    #[serde(default)]
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct QaOut {
    pub summary: String,
    #[serde(default)]
    pub findings: Vec<FindingOut>,
    #[serde(default)]
    pub rulings: Vec<RulingOut>,
    /// The engine review's advice when findings to fix remain.
    #[serde(default)]
    pub recommendation: Option<String>,
    /// Lasting facts about the project for later tasks (project memory).
    #[serde(default)]
    pub learnings: Vec<String>,
}

impl AgentOutput for QaOut {
    const KEY: &'static str = "findings";
    fn schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "summary": { "type": "string" },
                "findings": { "type": "array", "items": {
                    "type": "object",
                    "properties": {
                        "kind": { "type": "string", "enum": ["fix", "person", "note"],
                                  "description": "fix: must be fixed (goes back to dev); person: only a person can settle it; note: worth recording, no action" },
                        "title": { "type": "string", "description": "One line" },
                        "file": { "type": "string", "description": "The file, relative to the worktree" },
                        "line": { "type": "integer" },
                        "scenario": { "type": "string", "description": "The concrete failure you confirmed by reading the code or running something: input or steps, what happens, what should happen" }
                    },
                    "required": ["kind", "title", "scenario"]
                }, "description": "New problems only; empty when there are none" },
                "rulings": { "type": "array", "items": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "An earlier finding's id, F-<n>" },
                        "status": { "type": "string", "enum": ["open", "closed", "dispute_accepted", "duplicate"] },
                        "of": { "type": "string", "description": "For a duplicate: the id it repeats" },
                        "why": { "type": "string" }
                    },
                    "required": ["id", "status", "why"]
                }, "description": "One per earlier finding you rule on" },
                "recommendation": { "type": "string", "description": "Only when asked for one" },
                "learnings": learnings_schema()
            },
            "required": ["summary", "findings", "rulings"]
        })
    }
    fn example() -> &'static str {
        r#"{"summary":"The endpoint works but ignores the cursor.","findings":[{"kind":"fix","title":"GET /items ignores the cursor","file":"src/api.rs","line":40,"scenario":"GET /items?cursor=abc returns the first page again; it should return the page after abc."}],"rulings":[{"id":"F-1","status":"closed","why":"The handler now checks the token (src/auth.rs:12) and the new test passes."}]}"#
    }
    fn validate(&self) -> Result<(), String> {
        if self.summary.trim().is_empty() {
            return Err("the summary is empty".into());
        }
        for f in &self.findings {
            if f.title.trim().is_empty() {
                return Err("a finding has no title".into());
            }
            if f.kind == crate::task::FindingKind::Fix && f.scenario.trim().is_empty() {
                return Err(format!(
                    "finding {:?} to fix has no scenario: describe the failure you confirmed, \
                     or make it a note",
                    f.title
                ));
            }
        }
        for r in &self.rulings {
            if r.status == RulingStatus::Duplicate
                && r.of.as_deref().is_none_or(|o| o.trim().is_empty())
            {
                return Err(format!(
                    "the duplicate ruling on {} must say which finding it repeats (`of`)",
                    r.id
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TriageVerdict {
    /// The interrupted subtask's work is complete; checkpoint it and move on.
    Done,
    /// Some of it is done; continue from the changes.
    Partial,
    /// The changes are unusable; discard them and redo the subtask.
    Broken,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TriageOut {
    pub verdict: TriageVerdict,
    pub reason: String,
}

impl AgentOutput for TriageOut {
    const KEY: &'static str = "verdict";
    fn schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "verdict": { "type": "string", "enum": ["done", "partial", "broken"] },
                "reason": { "type": "string" }
            },
            "required": ["verdict", "reason"]
        })
    }
    fn example() -> &'static str {
        r#"{"verdict":"partial","reason":"The handler exists but the route is not registered."}"#
    }
    fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

fn unique_ids<'a>(ids: impl Iterator<Item = &'a str>, what: &str) -> Result<(), String> {
    let mut seen = HashSet::new();
    for id in ids {
        if id.trim().is_empty() {
            return Err(format!("a {what} has an empty id"));
        }
        if !seen.insert(id) {
            return Err(format!("duplicate {what} id {id:?}"));
        }
    }
    Ok(())
}

/// The step's answer from a finished run: the provider's validated structured output if it gave
/// one, otherwise JSON extracted from the final text. Validated either way.
pub fn read_output<T: AgentOutput>(outcome: &Outcome) -> Result<T, String> {
    let value = match &outcome.structured {
        Some(v) => v.clone(),
        None => super::extract::find_object(&outcome.final_text, T::KEY).ok_or_else(|| {
            format!(
                "no JSON object with a \"{}\" field was found in the answer",
                T::KEY
            )
        })?,
    };
    let parsed: T =
        serde_json::from_value(value).map_err(|e| format!("the JSON does not match: {e}"))?;
    parsed.validate()?;
    Ok(parsed)
}
