//! Prompt templates.
//!
//! Planning prompts are ported from 2.2.4 (`src/lib/prompts/defaults.ts`, question generation in
//! `start-planning`). Dev, QA, resume, triage and repair prompts are new: 2.2.4 gave a subtask
//! agent only its own label and detail, so it started blind. Here every dev agent sees the task,
//! the plan, the whole subtask list, earlier handoff notes and, on resume, its partial work.
//!
//! Every prompt ends with output instructions generated from the step's [`AgentOutput`], so the
//! wording cannot drift from what the validator expects. Custom templates (settings) replace only
//! the editable part of the plan and subtask prompts.

use std::fmt::Write as _;

use super::output::{AgentOutput, DevOut, PlanOut, QaOut, SubtasksOut, TriageOut, TurnOut};
use super::settings::Settings;
use super::skills::Skill;
use crate::git::WorkingDiff;
use crate::task::{ENGINE_REVIEW_ID, Subtask, SubtaskKind, SubtaskStatus, Task};
use crate::util::ROOT_REPO;

/// Replace `{{name}}` placeholders in one pass over the template. Inserted values are never
/// scanned again, so a `{{plan}}` inside a task description stays literal. Unknown placeholders are
/// left as they are.
pub fn render(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        match after.find("}}") {
            Some(close) => {
                let name = &after[..close];
                match vars.iter().find(|(n, _)| *n == name) {
                    Some((_, value)) => out.push_str(value),
                    None => {
                        out.push_str("{{");
                        out.push_str(name);
                        out.push_str("}}");
                    }
                }
                rest = &after[close + 2..];
            }
            None => {
                out.push_str(&rest[open..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// How to answer, appended to every prompt.
pub fn output_instructions<T: AgentOutput>() -> String {
    format!(
        "\n\n# Answer format\n\n\
         End with your answer as one JSON object, as the last thing in your final message, \
         shaped like this:\n\n{}\n\n\
         Put it in your message, not in a file: nothing you write to disk is read as the answer.",
        T::example()
    )
}

/// A workspace task's folder as its agents see it: one worktree per repository, and the agent
/// instruction files and skills each has. Built by the driver (it looks at the files); `None` for a
/// one-repository project, whose worktree is the agent's folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layout {
    pub repos: Vec<RepoLayout>,
    /// Instruction files in the workspace folder itself, outside the task folder (absolute).
    pub root_instructions: Vec<String>,
    /// Skills in the workspace folder itself (`skills::find`, absolute paths).
    pub root_skills: Vec<Skill>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoLayout {
    pub name: String,
    /// Instruction files at the repository's root, relative to the task folder (`api/CLAUDE.md`).
    pub instructions: Vec<String>,
    /// Skills at the repository's root, relative to the task folder.
    pub skills: Vec<Skill>,
}

/// The files (or folder, for Cursor's rules) an agent should read before working in a folder.
pub const INSTRUCTION_FILES: [&str; 4] = ["CLAUDE.md", "AGENTS.md", "GEMINI.md", ".cursor/rules"];

/// What every prompt is built with besides the task: the workspace layout (`None` for a
/// one-repository project) and what earlier tasks learned about the project (`None` when memory is
/// off or empty). Read by the driver, so the builders stay pure.
#[derive(Debug, Clone, Copy, Default)]
pub struct PromptContext<'a> {
    pub layout: Option<&'a Layout>,
    pub memory: Option<&'a str>,
    /// The CLI the prompt is for, to name its own tools.
    pub provider: Option<crate::task::Provider>,
}

/// The tool a CLI changes files with, as the dev prompt names it.
fn edit_tool(provider: Option<crate::task::Provider>) -> &'static str {
    use crate::task::Provider;
    match provider {
        Some(Provider::Claude) => "the Edit and Write tools",
        Some(Provider::Codex) => "apply_patch",
        Some(Provider::Gemini) => "the replace and write_file tools",
        Some(Provider::Amp) => "the edit_file and create_file tools",
        Some(Provider::Cursor | Provider::Mock) | None => "your file-editing tool",
    }
}

/// Where an agent's own throwaway files go, the same for development and review runs, so the two
/// cannot drift apart. Every agent run gets the folder (`proc::Scratch`).
const SCRATCH_RULE: &str = "Keep your own scratch files (copies, notes, throwaway scripts) in the \
folder named by `CODE_AUTOMATA_SCRATCH` (`$CODE_AUTOMATA_SCRATCH`, or `%CODE_AUTOMATA_SCRATCH%` \
on Windows), never in /tmp or anywhere else outside the worktree; a throwaway script there loads \
the worktree's packages by their absolute path. The folder is removed when this run ends, so \
nothing there survives a pause or a follow-up turn.";

/// Tools that download much, and the browser: for development and review runs alike.
const TOOLS_RULE: &str = "A large tool download, such as the browsers of a test driver, goes in \
that tool's own cache (Playwright's default one), where the next run finds it again. Do not \
attach to the user's own running browser (their open session and profile); a test driver or a \
browser server that starts its own instance is fine.";

/// A review run's throwaway tests: in the worktree, where the project's test runner finds them
/// and everything is discarded after the review (a dev run's would be committed).
const REVIEW_TESTS_RULE: &str = "A throwaway test the project's test runner must find goes in the \
worktree, where everything you change is discarded after your review.";

/// How every dev subtask works, whatever the plan says.
fn dev_rules(ctx: &PromptContext<'_>) -> String {
    format!(
        "\n# How to work\n\n\
         - Change files with {}, never with shell heredocs, `sed` or scripts that rewrite files: \
         a text replacement that does not match changes nothing and says nothing.\n\
         - {SCRATCH_RULE} {TOOLS_RULE}\n\
         - Before you answer, stop every server, watcher or other background process you started \
         in this run (by the pid you got when you started it); if one must keep running, say \
         which and why in the handoff. Whatever a run leaves running in the worktree is stopped \
         when it ends, also when it is paused or resumed, so start what you need again rather \
         than trusting a server from an earlier run.\n\
         - Read the whole function you change, not only the lines you touch, and question the \
         code beside your change too.\n\
         - For each new call that can fail, decide what the user sees when it does, and test that \
         failure path.\n\
         - When the subtask fixes a bug, prove its test fails on the old code (put the old code \
         back, run the test, restore it) and say so in the summary.\n\
         - If you add or change dependencies, update the lockfile with the project's own package \
         manager in the same subtask: the system's checks install with the lockfile as it is.\n\
         - In `unverified`, list what you could not try yourself (a UI behaviour in a real page, \
         a platform you are not on), one item each; QA tries these first. Trying the change in \
         a browser is QA's job, so do not start the app just for that.\n",
        edit_tool(ctx.provider)
    )
}

/// What dev and QA agents are told about `learnings`; nothing when project memory is off.
fn learnings_note(ctx: &PromptContext<'_>) -> &'static str {
    if ctx.memory.is_some() {
        " In `learnings`, add at most three lasting facts about this project that a later task \
         would want (a build or test quirk, a convention, a pitfall), one short sentence each; \
         usually there are none. Only what stays true of the project: nothing about this \
         machine (versions, paths), nothing about this task's own progress, and never that \
         something cannot be done or tried, which steers later tasks away from trying. The user \
         reviews them before they are kept."
    } else {
        ""
    }
}

/// `schema` without `learnings`, for when project memory is off.
pub fn without_learnings(mut schema: serde_json::Value) -> serde_json::Value {
    if let Some(props) = schema
        .get_mut("properties")
        .and_then(serde_json::Value::as_object_mut)
    {
        props.remove("learnings");
    }
    schema
}

fn memory_block(memory: Option<&str>) -> String {
    match memory.map(str::trim).filter(|m| !m.is_empty()) {
        Some(memory) => format!(
            "\n# What earlier tasks learned about this project\n\nNotes kept from earlier tasks \
             (newest last). Use what applies; they may be out of date, and the code wins.\n\n\
             {memory}\n"
        ),
        None => String::new(),
    }
}

fn layout_block(layout: Option<&Layout>) -> String {
    let Some(layout) = layout else {
        return String::new();
    };
    let mut s = String::from(
        "\n# Workspace layout\n\nYour working folder holds one folder per repository of this \
         workspace; each is its own git repository (a worktree on the task's branch):\n\n",
    );
    for repo in &layout.repos {
        if repo.instructions.is_empty() {
            let _ = writeln!(s, "- `{}/`", repo.name);
        } else {
            let _ = writeln!(
                s,
                "- `{}/`: its instructions are {}",
                repo.name,
                repo.instructions
                    .iter()
                    .map(|i| format!("`{i}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }
    if layout.root_instructions.is_empty() {
        s.push_str("\nBefore changing a repository, read its instructions and follow them.");
    } else {
        let _ = write!(
            s,
            "\nInstructions for the whole workspace (outside your folder): {}\n\nRead the \
             workspace instructions first, then, before changing a repository, its own \
             instructions, and follow both; where they disagree, a repository's own win for its \
             files.",
            layout
                .root_instructions
                .iter()
                .map(|i| format!("`{i}`"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    s.push_str(
        " Only files inside a repository's folder are kept: anything written directly in your \
         working folder is removed after the run. Run git commands inside a repository's folder. \
         Never commit: the system commits each repository's changes.\n",
    );
    let skills: Vec<&Skill> = layout
        .root_skills
        .iter()
        .chain(layout.repos.iter().flat_map(|r| &r.skills))
        .collect();
    if !skills.is_empty() {
        s.push_str(
            "\nSkills kept in this workspace (instructions for particular jobs, whichever agent \
             they were written for; your own tools may not list them). When a job matches one, \
             read its file first and follow it; a repository's skill is for work in that \
             repository:\n\n",
        );
        for skill in skills {
            let _ = match &skill.description {
                Some(d) => writeln!(s, "- {} (`{}`): {d}", skill.name, skill.path),
                None => writeln!(s, "- {} (`{}`)", skill.name, skill.path),
            };
        }
    }
    s
}

fn task_header(task: &Task, ctx: &PromptContext<'_>) -> String {
    let mut s = format!("**Task:** {}\n", task.title);
    if !task.description.trim().is_empty() {
        let _ = writeln!(s, "**Description:** {}", task.description.trim());
    }
    s.push_str(&layout_block(ctx.layout));
    s.push_str(&memory_block(ctx.memory));
    s
}

const READ_ONLY_NOTE: &str = "This is a planning step: read the code, but do not create, edit or \
delete any file and do not run commands that change anything. Anything you change is discarded.";

/// How the planning discussion questions the user, as shipped: an adaptation of the grill-me skill
/// (`methods/grill-LICENSE.md`). Settings can replace it (`prompts.discussion`).
pub const GRILL_METHOD: &str = include_str!("methods/grill.md");

/// How the engine's own code review works, as shipped. Settings can replace it
/// (`prompts.review`).
pub const REVIEW_METHOD: &str = include_str!("methods/review.md");

/// `custom` unless it is blank, else `default`.
fn chosen<'a>(custom: Option<&'a str>, default: &'a str) -> &'a str {
    custom.filter(|t| !t.trim().is_empty()).unwrap_or(default)
}

/// How a discussion turn is answered, whatever the method says: the parts the engine reads.
const ANSWER_RULES: &str = "# How to answer here

Each turn is one answer in the format below.

- `message`: what you say to the user this turn, in markdown: what you found in the code, where \
the branches stand, and the question in its context.
- `question`: the one question of this turn: its `text`, `options` when there are clear choices, \
your `recommendation` and `why`, and `node`, the decision it settles.
- `nodes`: the whole decision tree, every turn. Ids stay stable (`D-1`, `D-2`, …); a settled \
decision is `resolved` with its `decision`; one that no longer matters is `pruned` with \
`prunedWhy`, never removed; one an answer conflicts with is `reopened`.
- `kind`: `question` for a normal turn; `checkpoint` after a detour (when the context shifted, \
rebuild the tree smaller and keep the settled decisions); `reopen` when an answer conflicts with \
an earlier decision (mark it `reopened`, mark what depends on it `open` again, and ask it again); \
`done` when every branch is resolved, with the decisions as a numbered list in `message`.

Do not write the plan: that is the next step.";

/// The marker a discussion turn's prompt carries (for the mock agent and the run log).
pub fn turn_marker(turn: u32) -> String {
    format!("# Planning: discussion turn {turn}")
}

/// The tree as a prompt shows it.
fn tree_block(task: &Task) -> String {
    let nodes = &task.planning.discussion.nodes;
    if nodes.is_empty() {
        return "(no decisions yet)\n".into();
    }
    let mut s = String::new();
    for n in nodes {
        let status = match n.status {
            crate::task::NodeStatus::Open => "open",
            crate::task::NodeStatus::Resolved => "resolved",
            crate::task::NodeStatus::Reopened => "reopened",
            crate::task::NodeStatus::Pruned => "pruned",
        };
        let _ = write!(s, "- {} [{status}] {}", n.id, n.question);
        if !n.depends_on.is_empty() {
            let _ = write!(s, " (depends on {})", n.depends_on.join(", "));
        }
        if let Some(d) = &n.decision {
            let _ = write!(s, " → {d}");
        }
        if let Some(w) = &n.pruned_why {
            let _ = write!(s, " (pruned: {w})");
        }
        if !n.recommendation.is_empty() && n.decision.is_none() {
            let _ = write!(s, " (recommended: {})", n.recommendation);
        }
        s.push('\n');
    }
    s
}

/// A discussion turn. `resumed`: the CLI resumes the session that holds the conversation, so the
/// prompt adds what is new; otherwise (the first turn, or the session is lost) it carries the task,
/// the tree and the last turns of the transcript. Both get the method (the bundled grill, or the
/// settings' own) and the answer rules, so a long discussion does not drift from them.
pub fn turn(
    task: &Task,
    settings: &Settings,
    resumed: bool,
    recent: &str,
    ctx: &PromptContext<'_>,
) -> String {
    let d = &task.planning.discussion;
    let marker = turn_marker(d.turns + 1);
    let method = chosen(settings.prompts.discussion.as_deref(), GRILL_METHOD).trim();
    let heading = if d.pending_from_engine {
        "# The plan step found"
    } else {
        "# The user says"
    };
    let pending = d
        .pending
        .as_deref()
        .map(|p| format!("\n{heading}\n\n{}\n", p.trim()))
        .unwrap_or_default();
    if resumed {
        // The task as it stands now: its title, description or the project memory may have
        // changed since the session began.
        return format!(
            "{marker}\n\n# The task as it stands now\n\n{}\n{pending}\n\
             # The decision tree as it stands\n\n{}\n\
             # How you run this discussion (unchanged)\n\n{method}\n\n{ANSWER_RULES}\n\n\
             {READ_ONLY_NOTE}{}",
            task_header(task, ctx),
            tree_block(task),
            output_instructions::<TurnOut>()
        );
    }
    let history = if recent.trim().is_empty() {
        String::new()
    } else {
        format!("\n# The discussion so far\n\n{recent}")
    };
    format!(
        "You are an AI planning assistant, planning the task below with the user through a \
         discussion.\n\n{}\n{marker}\n\n{method}\n\n{ANSWER_RULES}\n\n\
         # The decision tree as it stands\n\n{}{history}{pending}\n{READ_ONLY_NOTE}{}",
        task_header(task, ctx),
        tree_block(task),
        output_instructions::<TurnOut>()
    )
}

/// The editable part of the plan prompt; a custom template from settings replaces it.
pub const DEFAULT_PLAN_TEMPLATE: &str =
    "You are an AI planning assistant. Write an implementation \
plan for the task below.

{{task}}
{{decisions}}
# Planning: implementation plan

Read the relevant code first. Then write a plan in markdown that a developer could follow without \
asking questions, with these sections:

- `# <title>`
- `## Overview`: what will change and why
- `## Technical Approach`: the design, and the alternatives you rejected
- `## Implementation Steps`: a numbered list of concrete steps
- `## Files to Modify`: paths, with what changes in each
- `## Testing Strategy`: how the change will be verified
- `## Potential Issues`: risks and edge cases
- `## Success Criteria`: how to tell the task is done

Where a picture helps, add one or two small Mermaid diagrams in ```mermaid blocks (about 15 nodes \
at most): a flowchart of the change's path through the code, a sequence diagram of a new \
interaction, or the parts and files it touches. Put labels with brackets, parentheses or quotes \
in double quotes. The text must say the same, so the plan reads without the pictures.";

/// The discussion's decisions, for the plan (`{{decisions}}`, also `{{answers}}` in templates from
/// before 3.3).
fn decisions_block(task: &Task) -> String {
    let d = &task.planning.discussion;
    if d.nodes.is_empty() {
        return String::new();
    }
    let mut s = String::from("\n# What the discussion decided\n\n");
    for n in &d.nodes {
        match (n.status, &n.decision, &n.pruned_why) {
            (crate::task::NodeStatus::Resolved, Some(dec), _) => {
                let _ = writeln!(s, "- {} {}: **{dec}**", n.id, n.question);
            }
            (crate::task::NodeStatus::Pruned, _, why) => {
                let _ = writeln!(
                    s,
                    "- {} {}: no longer matters ({})",
                    n.id,
                    n.question,
                    why.as_deref().unwrap_or("")
                );
            }
            _ => {
                let rec = if n.recommendation.is_empty() {
                    String::new()
                } else {
                    format!(" (the recommendation was: {})", n.recommendation)
                };
                let _ = writeln!(
                    s,
                    "- {} {}: not decided{rec}; choose and say so",
                    n.id, n.question
                );
            }
        }
    }
    if d.skipped {
        s.push_str("\nThe user skipped the rest of the discussion.\n");
    }
    // A reply no turn answered (plan approval was switched off meanwhile) is the user's last
    // word: it wins over a recommendation.
    if let Some(p) = d.pending.as_deref().filter(|_| !d.pending_from_engine) {
        let _ = write!(
            s,
            "\nThe user's last reply, not discussed yet (it wins over the recommendations \
             above):\n\n> {}\n",
            p.trim().replace('\n', "\n> ")
        );
    }
    s
}

/// May the plan step send missed decisions back to the discussion? Once, and only after a
/// discussion the user did not skip.
pub fn may_send_back(task: &Task) -> bool {
    let d = &task.planning.discussion;
    task.require_plan_approval && !d.missed_used && !d.skipped && d.turns > 0
}

/// The conversation, for a plan step that does not resume the planning session.
fn discussion_block(discussion: &str) -> String {
    if discussion.trim().is_empty() {
        String::new()
    } else {
        format!(
            "\n# The discussion\n\nYour conversation with the user, for the reasons behind the decisions.\n\n{discussion}"
        )
    }
}

pub fn plan(task: &Task, settings: &Settings, discussion: &str, ctx: &PromptContext<'_>) -> String {
    let template = settings
        .prompts
        .plan
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or(DEFAULT_PLAN_TEMPLATE);
    let header = task_header(task, ctx);
    let decisions = decisions_block(task);
    // The grill's completeness check: the decisions are the record, not the whole story.
    let missed = if may_send_back(task) {
        "\n\nBefore you write it, explore the code again, fresh, for branches the discussion \
         never reached: wiring details, edge cases, files it did not touch. If the plan cannot \
         be written well without deciding some of them with the user, leave `plan` empty and list \
         them in `missed` (each with your recommendation): they go back to the discussion, once. \
         Otherwise write the plan and list lesser open points under `## Open questions`."
    } else {
        "\n\nList anything you could not decide under `## Open questions` in the plan; `missed` \
         stays empty."
    };
    format!(
        "{}{}{missed}\n\n{READ_ONLY_NOTE}{}",
        render(
            template,
            &[
                ("task", &header),
                ("decisions", &decisions),
                ("answers", &decisions)
            ]
        ),
        discussion_block(discussion),
        output_instructions::<PlanOut>()
    )
}

/// A plan revision. `discussion`: the conversation, when the planning session is not resumed.
pub fn plan_revision(
    task: &Task,
    feedback: &str,
    discussion: &str,
    ctx: &PromptContext<'_>,
) -> String {
    format!(
        "You are an AI planning assistant. Revise the implementation plan below according to the \
         user's feedback. Keep what the feedback does not touch.\n\n{}\n{}{}\n\
         # Current plan\n\n{}\n{}\n# The user's feedback\n\n{}\n\n{READ_ONLY_NOTE}{}",
        task_header(task, ctx),
        decisions_block(task),
        discussion_block(discussion),
        task.planning.plan.as_deref().unwrap_or("(no plan yet)"),
        previous_review_block(task),
        feedback.trim(),
        output_instructions::<PlanOut>()
    )
}

/// Fix the plan's Mermaid diagrams that would not draw, and nothing else.
pub fn fix_diagrams(task: &Task, ctx: &PromptContext<'_>) -> String {
    let plan = task.planning.plan.as_deref().unwrap_or("");
    let found = super::diagrams::blocks(plan);
    let mut broken = String::new();
    for e in &task.planning.diagram_fix {
        let Some(b) = usize::try_from(e.index).ok().and_then(|i| found.get(i)) else {
            continue;
        };
        let _ = write!(
            broken,
            "\n## Diagram {}\n\n```mermaid\n{}```\n\nThe error: {}\n",
            e.index,
            b.code,
            e.error.trim()
        );
    }
    format!(
        "You are an AI planning assistant. The plan for the task below has Mermaid diagrams that \
         do not parse, so the page shows them as code.\n\n{}\n# Planning: fix diagrams\n\n\
         Fix each diagram below so Mermaid parses it, keeping what it shows. Common causes: labels \
         with brackets, parentheses or quotes not put in double quotes, a reserved word such as \
         `end` used as a node id, an arrow or diagram type spelled wrong. Return only the fixed \
         code of each, by its number; the rest of the plan does not change.\n{broken}\n{READ_ONLY_NOTE}{}",
        task_header(task, ctx),
        output_instructions::<super::output::DiagramsOut>()
    )
}

/// What review found in the work a replan set aside, so the new plan avoids it.
fn previous_review_block(task: &Task) -> String {
    let findings = &task.planning.previous_findings;
    if findings.is_empty() {
        return String::new();
    }
    let mut s = String::from(
        "\n# What review found in the earlier attempt\n\nThe task was sent back to planning \
         after these findings; the work is still on the branch. Plan so they cannot happen \
         again.\n\n",
    );
    for f in findings {
        let status = match f.status {
            crate::task::FindingStatus::Open => "still open",
            crate::task::FindingStatus::Closed => "fixed",
            crate::task::FindingStatus::Accepted => "accepted by the user",
            crate::task::FindingStatus::Duplicate => "duplicate",
        };
        s.push_str(&super::step::finding_text(f));
        let _ = writeln!(s, "({status})\n");
    }
    s
}

/// The editable part of the subtask prompt; a custom template from settings replaces it.
pub const DEFAULT_SUBTASKS_TEMPLATE: &str = "You are an AI development assistant. Break the \
approved plan below into subtasks that can be done one after another.

{{task}}
# Approved plan

{{plan}}

# Subtasks

- 3 to 15 `dev` subtasks, in the order they must be done, each small enough to finish in one \
sitting and specific about files, functions and changes.
- 1 to 4 `qa` subtasks that only verify the result: try the behaviour, compare the code with the \
plan. QA subtasks never change code; if something must be fixed, it belongs in a dev subtask. A \
code review of the whole diff is always added after them, so do not write one.
- These counts are a guide, not a limit: use as many subtasks as the work needs, and never split \
or merge subtasks just to fit the range.
- A fix and its tests go in the same dev subtask, never tests in a subtask of their own: each \
subtask ends in a commit that must stand on its own.
- No subtask only to run the build, the linters or the tests: the system runs the project's \
checks after development.
- When the task changes how a page or window behaves, include a `qa` subtask that tries it in a \
real browser or app, key presses and dialogs included.
- QA tries everything it can itself, and reports only what a person must settle (real hardware, \
an account, a product choice); never write a subtask that hands work to a person.
- Give each a short title (3 to 6 words), a detailed `detail`, and optionally a present-tense \
`progressLabel` (\"Adding validation\").";

pub fn subtasks(task: &Task, settings: &Settings, ctx: &PromptContext<'_>) -> String {
    let template = settings
        .prompts
        .subtasks
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or(DEFAULT_SUBTASKS_TEMPLATE);
    let header = task_header(task, ctx);
    let plan = task.planning.plan.clone().unwrap_or_default();
    let previous = previous_review_block(task);
    let repos_note = if ctx.layout.is_some() {
        "\n\nThis is a workspace of several repositories: give each subtask `repos`, the \
         repository folders it changes (or, for a QA subtask, checks)."
    } else {
        ""
    };
    format!(
        "{}{repos_note}\n{previous}\n{READ_ONLY_NOTE}{}",
        render(template, &[("task", &header), ("plan", &plan)]),
        output_instructions::<SubtasksOut>()
    )
}

/// The subtask list as the agent sees it, with the current one marked.
fn subtask_list(task: &Task, current: &str) -> String {
    let mut s = String::new();
    for sub in task.subtasks.iter().filter(|s| s.kind == SubtaskKind::Dev) {
        let mark = if sub.id == current {
            "→ (this one)"
        } else {
            match sub.status {
                SubtaskStatus::Done => "✓ done",
                SubtaskStatus::Skipped => "– skipped",
                SubtaskStatus::Pending => "  to do",
            }
        };
        let _ = writeln!(s, "- [{mark}] {}: {}", sub.id, sub.title);
    }
    s
}

fn handoffs(task: &Task) -> String {
    let notes: Vec<_> = task
        .subtasks
        .iter()
        .filter(|s| s.status == SubtaskStatus::Done)
        .filter_map(|s| s.handoff.as_ref().map(|h| (s, h)))
        .filter(|(_, h)| !h.trim().is_empty())
        .collect();
    if notes.is_empty() {
        return String::new();
    }
    let mut s = String::from("\n# Notes from earlier subtasks\n\n");
    for (sub, note) in notes {
        let _ = writeln!(s, "- {} ({}): {}", sub.id, sub.title, note.trim());
    }
    s
}

/// The uncommitted work in each of a task's worktrees since its last checkpoint, by repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoDiffs(pub Vec<(String, WorkingDiff)>);

impl RepoDiffs {
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|(_, d)| d.is_empty())
    }
}

/// The partial work an interrupted attempt left in the worktree (or, in a workspace, in each
/// repository's worktree).
pub fn diff_block(diffs: &RepoDiffs) -> String {
    match diffs.0.as_slice() {
        [(repo, diff)] if repo == ROOT_REPO => one_diff_block(diff, "the worktree"),
        all => {
            if diffs.is_empty() {
                return "No repository has changes since its last checkpoint.".into();
            }
            let mut s = String::new();
            for (repo, diff) in all.iter().filter(|(_, d)| !d.is_empty()) {
                let _ = write!(
                    s,
                    "\n## In {repo}/\n\n{}\n",
                    one_diff_block(diff, &format!("{repo}/"))
                );
            }
            s
        }
    }
}

fn one_diff_block(diff: &WorkingDiff, place: &str) -> String {
    if diff.is_empty() {
        return format!(
            "{} has no changes since the last checkpoint.",
            capitalize(place)
        );
    }
    let mut s = format!(
        "These changes are in {place} since the last checkpoint (the previous attempt's \
         work). Build on them; do not start over unless they are wrong.\n",
    );
    if !diff.diff.is_empty() {
        let _ = write!(s, "\n```diff\n{}\n```\n", diff.diff.trim_end());
    }
    if !diff.untracked.is_empty() {
        s.push_str("\nNew files not yet committed:\n");
        for f in &diff.untracked {
            let _ = writeln!(s, "- {f}");
        }
    }
    if diff.truncated {
        let _ = writeln!(
            s,
            "\n(The list above is cut short; run `git status` and `git diff` in {place} to see all \
             of it.)"
        );
    }
    s
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A dev subtask, with everything the agent needs. `resume` carries the partial work when a
/// previous attempt was interrupted and this is a fresh session.
pub fn dev(
    task: &Task,
    subtask: &Subtask,
    resume: Option<&RepoDiffs>,
    ctx: &PromptContext<'_>,
) -> String {
    let mut s = format!(
        "You are a developer working through an approved plan one subtask at a time.\n\n{}\n\
         # Approved plan\n\n{}\n\n# Subtasks\n\n{}{}\n\
         # Your subtask: {} ({})\n\n{}\n",
        task_header(task, ctx),
        task.planning.plan.as_deref().unwrap_or("(no plan)"),
        subtask_list(task, &subtask.id),
        handoffs(task),
        subtask.title,
        subtask.id,
        subtask.detail.trim(),
    );
    if !subtask.repos.is_empty() {
        let _ = writeln!(
            s,
            "\nThe plan says this subtask changes: {}. Change other repositories too if the work \
             needs it.",
            subtask
                .repos
                .iter()
                .map(|r| format!("`{r}/`"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if let Some(round) = subtask.rework_round {
        let _ = write!(
            s,
            "\nThis is rework round {round}: the work was checked and the problems above must be \
             fixed. Fix them without undoing the rest.{}\n",
            if subtask.fixes.is_empty() {
                String::new()
            } else {
                format!(
                    " In `answers`, answer each of {} as `fixed`, or `disputed` with the reason \
                     when it is not a problem; review judges disputes in the next round.",
                    subtask.fixes.join(", ")
                )
            }
        );
    }
    if let Some(diff) = resume {
        let _ = write!(
            s,
            "\n# Resuming an interrupted attempt\n\n{}\n",
            diff_block(diff)
        );
    }
    s.push_str(&dev_rules(ctx));
    s.push_str(
        "\nDo only this subtask; later subtasks will be done after it. Do not commit: the \
         system commits your work when the subtask is done. In `handoff`, write what the next \
         subtasks must know (decisions, unfinished edges, where things live); leave it empty if \
         there is nothing.",
    );
    s.push_str(learnings_note(ctx));
    s.push_str(&output_instructions::<DevOut>());
    s
}

/// Continue the same provider session after an interruption.
pub fn resume_same_session(diff: &RepoDiffs) -> String {
    format!(
        "You were interrupted before finishing this subtask (the app was closed or paused). \
         Continue the same subtask from where you stopped.\n\n{}\n\n\
         Do not redo work that is already there.{}",
        diff_block(diff),
        output_instructions::<DevOut>()
    )
}

/// Where the task's changes start in each repository.
fn base_block(task: &Task) -> String {
    let mut s = String::from("# The task's changes\n\n");
    for (repo, base) in &task.base_commits {
        if repo == ROOT_REPO {
            let _ = writeln!(s, "The task's changes are `git diff {base}..HEAD`.");
        } else {
            let _ = writeln!(s, "- In `{repo}/`: `git diff {base}..HEAD`.");
        }
    }
    s
}

/// The checks that passed on the commit QA reviews: no need to run them again.
fn checks_block(task: &Task) -> String {
    let passed: Vec<String> = task
        .repos_to_check()
        .into_iter()
        .filter_map(|r| task.review.checks.get(r).map(|c| (r, c)))
        .filter(|(_, c)| c.passed)
        .map(|(r, c)| {
            let short: String = c.commit.chars().take(12).collect();
            if r == ROOT_REPO {
                format!("- {} (at {short})", c.summary)
            } else {
                format!("- In `{r}/`: {} (at {short})", c.summary)
            }
        })
        .collect();
    if passed.is_empty() {
        return String::new();
    }
    format!(
        "\n# Checks that already passed\n\nThese ran on the commit you are reviewing; do not run \
         them again, spend the time trying the change instead:\n\n{}\n",
        passed.join("\n")
    )
}

/// What the dev subtasks said they could not try.
fn unverified_block(task: &Task) -> String {
    let items: Vec<String> = task
        .subtasks_of(SubtaskKind::Dev)
        .filter(|s| s.status == SubtaskStatus::Done)
        .flat_map(|s| {
            s.unverified
                .iter()
                .map(move |u| format!("- {} ({})", u, s.id))
        })
        .collect();
    if items.is_empty() {
        return String::new();
    }
    format!(
        "\n# What dev could not try\n\nTry these first where they touch your check, and report \
         a `person` finding only for what you could not try either:\n\n{}\n",
        items.join("\n")
    )
}

/// The most settled findings the judge is shown, newest first kept.
const SETTLED_SHOWN: usize = 30;

/// How a ruling or an answer reads in a prompt.
fn said_text(said: crate::task::Said) -> &'static str {
    match said {
        crate::task::Said::Fixed => "fixed",
        crate::task::Said::Disputed => "disputed",
        crate::task::Said::Open => "still open",
        crate::task::Said::Closed => "closed",
        crate::task::Said::DisputeAccepted => "dispute accepted",
        crate::task::Said::Duplicate => "duplicate",
        crate::task::Said::Accepted => "accepted by the user",
    }
}

/// The findings earlier rounds left open, with dev's answers, for QA to rule on: on those this
/// subtask raised, or with `None` (the engine's review) on every one. The judge also gets the
/// settled findings (so it raises none again) and the other reviewers' findings of this round (so
/// it can close a repeat); any other reviewer's first look at this round stays its own.
fn ledger_block(task: &Task, raised_by: Option<&str>) -> String {
    use crate::task::{FindingKind, FindingStatus};
    let round = task.review_round();
    let judge_id = super::step::judge(task);
    // The judge (the engine's review, or without one the last QA subtask) rules on all.
    let raised_by = raised_by.filter(|me| judge_id != Some(me));
    let open: Vec<&crate::task::Finding> = task
        .review
        .findings
        .iter()
        .filter(|f| f.status == FindingStatus::Open && f.round < round)
        .collect();
    let mut s = String::new();
    if !open.is_empty() {
        s.push_str("\n# Open findings from earlier rounds\n\n");
        for f in &open {
            s.push_str(&super::step::finding_text(f));
            let _ = writeln!(s, "Raised by {} in round {}.", f.raised_by, f.round);
            for n in &f.history {
                let _ = writeln!(
                    s,
                    "- Round {}, {}: {}. {}",
                    n.round,
                    n.by,
                    said_text(n.said),
                    n.text.trim()
                );
            }
            s.push('\n');
        }
        match raised_by {
            Some(me) => {
                let mine: Vec<&str> = open
                    .iter()
                    .filter(|f| f.raised_by == me && f.kind == FindingKind::Fix)
                    .map(|f| f.id.as_str())
                    .collect();
                if !mine.is_empty() {
                    let _ = writeln!(
                        s,
                        "Rule on each finding to fix that you raised ({}): `closed` when it is fixed (check it, \
                         do not take dev's word), `open` when it is not, `dispute_accepted` when dev's \
                         reason holds. You may rule on the others too.",
                        mine.join(", ")
                    );
                }
            }
            None => {
                s.push_str(
                    "Rule on every finding to fix above (notes and findings for the person need no \
                     ruling): `closed` when it is fixed (check it, do not take \
                     dev's word), `open` when it is not, `dispute_accepted` when dev's reason holds, \
                     `duplicate` (with `of` set to another open finding) when it repeats one; one \
                     that repeats a settled finding is ruled `closed` when the problem is gone, \
                     `open` when it is not.\n",
                );
            }
        }
    }
    if raised_by.is_some() {
        return s;
    }
    // The judge also sees what is settled, so it does not raise it again, and this round's new
    // findings from the other reviewers, so it can close a repeat.
    let settled: Vec<&crate::task::Finding> = task
        .review
        .findings
        .iter()
        .filter(|f| f.status != FindingStatus::Open)
        .collect();
    if !settled.is_empty() {
        s.push_str("\n# Settled findings\n\n");
        // The newest, so a long review stays readable.
        let skip = settled.len().saturating_sub(SETTLED_SHOWN);
        if skip > 0 {
            let _ = writeln!(s, "({skip} older ones not shown.)");
        }
        for f in settled.iter().skip(skip) {
            let how = match f.status {
                FindingStatus::Duplicate => format!(
                    "duplicate of {}",
                    f.duplicate_of.as_deref().unwrap_or("another")
                ),
                FindingStatus::Accepted => "accepted by the user".to_string(),
                _ => "closed".to_string(),
            };
            let place = f
                .file
                .as_deref()
                .map(|file| match f.line {
                    Some(line) => format!(" ({file}:{line})"),
                    None => format!(" ({file})"),
                })
                .unwrap_or_default();
            let last = f
                .history
                .last()
                .map(|n| {
                    let why = n.text.split_whitespace().collect::<Vec<_>>().join(" ");
                    let why: String = why.chars().take(200).collect();
                    if why.is_empty() {
                        format!(" Round {}, {}: {}.", n.round, n.by, said_text(n.said))
                    } else {
                        format!(
                            " Round {}, {}: {}, {why}.",
                            n.round,
                            n.by,
                            said_text(n.said)
                        )
                    }
                })
                .unwrap_or_default();
            let _ = writeln!(
                s,
                "- {}: {}{place}, raised by {} in round {}; {how}.{last}",
                f.id, f.title, f.raised_by, f.round
            );
        }
        s.push_str(
            "\nThese are done: do not raise one of them again unless the problem is back in the \
             code (then rule the settled finding `open`, saying what brought it back).\n",
        );
    }
    let fresh: Vec<&crate::task::Finding> = task
        .review
        .findings
        .iter()
        .filter(|f| {
            f.status == FindingStatus::Open
                && f.round == round
                && Some(f.raised_by.as_str()) != judge_id
        })
        .collect();
    if !fresh.is_empty() {
        s.push_str("\n# New this round from the other reviewers\n\n");
        for f in &fresh {
            s.push_str(&super::step::finding_text(f));
            let _ = writeln!(s, "Raised by {} in this round.\n", f.raised_by);
        }
        s.push_str(
            "Do not raise your own copy of any of these. When one repeats an earlier finding, rule \
             `duplicate` on it with `of` set to the earlier one's id; rule nothing else on them. \
             Before you call one a duplicate of a settled finding, check in the code that the \
             problem is really gone: if it is still there, rule the settled finding `open` and \
             the new one its `duplicate`; if the code changed since and this is a different \
             problem, leave the new one as it is.\n",
        );
    }
    s
}

/// The QA rules every reviewer gets.
const QA_RULES: &str = "Check the work against the task description, not only the plan: for each \
thing the task asks for, name one way it could still fail, and try it. Run the app and its tests \
where you can (command-line tools such as a browser driver may be on the PATH). Before you say \
something cannot be tried, look for another way in: a module import on a dev server, a \
throwaway test, a script. You may edit files to prove a point (revert a fix and watch its test \
fail, add a throwaway test): everything you change is discarded after your review, and fixes \
are made in a separate dev step. A development run's servers are normally stopped when it ends: \
start your own if you need one, and stop it, with anything else you started, before you answer. \
If its port is still taken, find out what holds it (it may be an old build of this task) before \
you trust it; never kill a process you did not start.\n\nReport each new problem once, as a finding: `fix` when it must be fixed, with the \
`file`, `line` and the concrete `scenario` you confirmed (by reading the code or running \
something; drop what you could not confirm, or make it a `note`); `person` for what only a \
person can settle (a product choice, something needing real hardware or an account), after you \
tried what you could; `note` for anything worth recording that needs no action. Do not report \
again a problem already listed among the findings shown to you: rule on it instead, and do not \
raise a new finding for one you are ruling on in this same answer.";

pub fn qa(task: &Task, subtask: &Subtask, ctx: &PromptContext<'_>) -> String {
    let done: String = task
        .subtasks
        .iter()
        .filter(|s| s.kind == SubtaskKind::Dev && s.status == SubtaskStatus::Done)
        .map(|s| {
            let summary = s.handoff.as_deref().unwrap_or("");
            format!("- {}: {} {}\n", s.id, s.title, summary)
        })
        .collect();
    format!(
        "You are a QA reviewer. Verify the work below; you do not fix it.\n\n{}\n\
         # Approved plan\n\n{}\n\n# Dev work done\n\n{}\n{}{}{}{}\n\
         # Your check: {} ({})\n\n{}\n\n{QA_RULES}\n\n{SCRATCH_RULE} {REVIEW_TESTS_RULE} \
         {TOOLS_RULE}{}{}",
        task_header(task, ctx),
        task.planning.plan.as_deref().unwrap_or("(no plan)"),
        if done.is_empty() {
            "(none)\n".to_string()
        } else {
            done
        },
        base_block(task),
        checks_block(task),
        unverified_block(task),
        ledger_block(task, Some(&subtask.id)),
        subtask.title,
        subtask.id,
        subtask.detail.trim(),
        learnings_note(ctx),
        output_instructions::<QaOut>()
    )
}

/// The engine's own review: the whole diff against the task description, cold (no plan, no
/// checklist, no other reviewer's verdict), and from the second round a ruling on every open
/// finding.
pub fn qa_review(task: &Task, settings: &Settings, ctx: &PromptContext<'_>) -> String {
    // What is left before the user decides: the count restarts with a user's rework, and a round
    // the user allowed runs past the limit.
    let budget = if task.review.granted {
        "This is the one extra round the user allowed; after it the user decides what happens \
         to findings still open."
            .to_string()
    } else {
        let left = settings
            .rework_limit()
            .saturating_sub(task.review.rework_count);
        match left {
            0 => "No automatic rework round is left: findings to fix still open after your review \
                  go to the user."
                .to_string(),
            1 => "One automatic rework round is left before the user decides.".to_string(),
            n => format!("{n} automatic rework rounds are left before the user decides."),
        }
    };
    let method = chosen(settings.prompts.review.as_deref(), REVIEW_METHOD).trim();
    format!(
        "You are a code reviewer. You get the task, not the plan.\n\n{}\n{}{}{}\n\
         # Your check: Engine code review ({ENGINE_REVIEW_ID})\n\n\
         {}\n\n{method}\n\n{QA_RULES}\n\n{SCRATCH_RULE} {REVIEW_TESTS_RULE} {TOOLS_RULE}\n\n\
         If findings to fix remain open after your review, also give a `recommendation`: \
         another round (few left, and rounds are closing them) or a replan (many left, or the \
         same ones keep coming back), and why.{}{}",
        task_header(task, ctx),
        base_block(task),
        checks_block(task),
        ledger_block(task, None),
        budget,
        learnings_note(ctx),
        output_instructions::<QaOut>()
    )
}

pub fn triage(task: &Task, subtask: &Subtask, diff: &RepoDiffs, ctx: &PromptContext<'_>) -> String {
    format!(
        "A developer was interrupted while working on a subtask. Judge the state they left; do \
         not change anything.\n\n{}\n# The subtask: {} ({})\n\n{}\n\n# What is in the \
         worktree\n\n{}\n\n\
         Answer `done` if the subtask is complete as it stands, `partial` if it is part-way and \
         the changes are a good base, or `broken` if the changes should be thrown away and the \
         subtask redone.{}",
        task_header(task, ctx),
        subtask.title,
        subtask.id,
        subtask.detail.trim(),
        diff_block(diff),
        output_instructions::<TriageOut>()
    )
}

/// Follow-up in the same session when the answer could not be read.
pub fn repair<T: AgentOutput>(error: &str) -> String {
    format!(
        "Your answer could not be used: {error}\n\nReply again with only the corrected JSON \
         object, nothing else.{}",
        output_instructions::<T>()
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::task::{AgentConfig, Provider};

    fn task() -> Task {
        let mut t = Task::new(
            "Add pagination",
            "Page the list",
            AgentConfig::new(Provider::Mock),
        );
        t.planning.plan = Some("# Plan\n\n## Steps\n1. a\n2. b".into());
        let mut d1 = Subtask::new("dev-1", SubtaskKind::Dev, "Cursor query", "Add a cursor");
        d1.status = SubtaskStatus::Done;
        d1.finished_at = Some(1);
        d1.handoff = Some("Cursor is base64 of the id.".into());
        let d2 = Subtask::new("dev-2", SubtaskKind::Dev, "Return next", "Return next");
        let q1 = Subtask::new("qa-1", SubtaskKind::Qa, "Test paging", "Check pages");
        t.subtasks = vec![d1, d2, q1];
        t
    }

    #[test]
    fn render_replaces_known_placeholders_only() {
        assert_eq!(render("a {{x}} {{y}}", &[("x", "1")]), "a 1 {{y}}");
        assert_eq!(render("unclosed {{x", &[("x", "1")]), "unclosed {{x");
    }

    #[test]
    fn inserted_values_are_not_rendered_again() {
        let out = render(
            "{{task}} / {{plan}}",
            &[("task", "mentions {{plan}}"), ("plan", "THE PLAN")],
        );
        assert_eq!(out, "mentions {{plan}} / THE PLAN");
    }

    #[test]
    fn learnings_are_asked_for_only_with_project_memory_on() {
        let t = task();
        let off = dev(&t, &t.subtasks[1], None, &PromptContext::default());
        assert!(!off.contains("learnings"));
        let on = PromptContext {
            memory: Some(""),
            ..PromptContext::default()
        };
        assert!(dev(&t, &t.subtasks[1], None, &on).contains("In `learnings`"));
        assert!(qa(&t, &t.subtasks[2], &on).contains("In `learnings`"));
        assert!(!qa(&t, &t.subtasks[2], &PromptContext::default()).contains("learnings"));
        let schema = without_learnings(<DevOut as AgentOutput>::schema());
        assert!(schema["properties"].get("learnings").is_none());
    }

    #[test]
    fn a_dev_prompt_carries_plan_list_handoffs_and_answer_format() {
        let t = task();
        let p = dev(&t, &t.subtasks[1], None, &PromptContext::default());
        assert!(p.contains("## Steps"), "plan missing");
        assert!(p.contains("[✓ done] dev-1"));
        assert!(p.contains("[→ (this one)] dev-2"));
        assert!(p.contains("Cursor is base64 of the id."), "handoff missing");
        assert!(p.contains("\"handoff\""), "answer format missing");
        assert!(!p.contains("Resuming"));
    }

    #[test]
    fn a_resumed_dev_prompt_shows_the_partial_work() {
        let t = task();
        let diff = WorkingDiff {
            base: "abc".into(),
            diff: "+fn next() {}".into(),
            untracked: vec!["src/new.rs".into()],
            truncated: false,
        };
        let diff = RepoDiffs(vec![(ROOT_REPO.to_string(), diff)]);
        let p = dev(&t, &t.subtasks[1], Some(&diff), &PromptContext::default());
        assert!(p.contains("Resuming an interrupted attempt"));
        assert!(p.contains("+fn next() {}"));
        assert!(p.contains("src/new.rs"));
        assert!(resume_same_session(&diff).contains("+fn next() {}"));
    }

    #[test]
    fn custom_templates_replace_only_the_editable_part() {
        let mut settings = Settings::default();
        settings.prompts.plan = Some("CUSTOM for {{task}}".into());
        let p = plan(&task(), &settings, "", &PromptContext::default());
        assert!(p.starts_with("CUSTOM for **Task:** Add pagination"));
        assert!(
            p.contains("# Answer format"),
            "the engine's instructions must still follow"
        );
    }

    #[test]
    fn discussion_turns_carry_the_grill_and_the_answer_rules_fresh_or_resumed() {
        let t = task();
        let settings = Settings::default();
        let ctx = PromptContext::default();
        let fresh = turn(&t, &settings, false, "**The user:** offset\n", &ctx);
        let resumed = turn(&t, &settings, true, "", &ctx);
        for p in [&fresh, &resumed] {
            assert!(p.contains("Interview the user relentlessly"), "{p}");
            assert!(p.contains("Handle detours with a checkpoint"));
            assert!(p.contains("# How to answer here"));
            assert!(p.contains("`done` when every branch is resolved"));
            assert!(
                !p.contains("plan mode"),
                "nothing from the skill's own flow"
            );
        }
        assert!(fresh.contains("# The discussion so far\n\n**The user:** offset"));
        assert!(resumed.contains("# How you run this discussion (unchanged)"));
        // A team's own method replaces the grill; the answer rules stay.
        let mut custom = Settings::default();
        custom.prompts.discussion = Some("Ask about money first.".into());
        let p = turn(&t, &custom, false, "", &ctx);
        assert!(p.contains("Ask about money first."));
        assert!(!p.contains("relentlessly"));
        assert!(p.contains("# How to answer here"));
        // A blank one is the default.
        custom.prompts.discussion = Some("  ".into());
        assert!(turn(&t, &custom, true, "", &ctx).contains("relentlessly"));
    }

    #[test]
    fn a_fresh_plan_gets_the_conversation_and_re_explores_for_missed_branches() {
        let mut t = task();
        t.require_plan_approval = true;
        t.planning.discussion.turns = 2;
        let settings = Settings::default();
        let ctx = PromptContext::default();
        let p = plan(&t, &settings, "**The user:** cursor, please\n", &ctx);
        assert!(p.contains("# The discussion\n\nYour conversation with the user"));
        assert!(p.contains("**The user:** cursor, please"));
        assert!(p.contains("explore the code again, fresh"));
        // Resumed, the session holds it already.
        assert!(!plan(&t, &settings, "", &ctx).contains("# The discussion"));
        let r = plan_revision(&t, "shorter", "**The user:** cursor, please\n", &ctx);
        assert!(r.contains("**The user:** cursor, please"));
        assert!(r.contains("# The user's feedback\n\nshorter"));
    }

    #[test]
    fn the_engine_review_follows_the_review_method_or_the_settings_own() {
        let t = task();
        let ctx = PromptContext::default();
        let p = qa_review(&t, &Settings::default(), &ctx);
        assert!(
            p.contains("Verify every candidate before you raise it"),
            "{p}"
        );
        assert!(p.contains("# Your check: Engine code review (qa-review)"));
        let mut custom = Settings::default();
        custom.prompts.review = Some("Look only at security.".into());
        let p = qa_review(&t, &custom, &ctx);
        assert!(p.contains("Look only at security."));
        assert!(!p.contains("Verify every candidate"));
        assert!(p.contains("Report each new problem once"), "the rules stay");
    }

    #[test]
    fn dev_prompts_name_the_clis_edit_tool_and_the_working_rules() {
        use crate::task::Provider;
        let t = task();
        let ctx = |p| PromptContext {
            provider: Some(p),
            ..PromptContext::default()
        };
        let claude = dev(&t, &t.subtasks[1], None, &ctx(Provider::Claude));
        assert!(claude.contains("Change files with the Edit and Write tools"));
        assert!(claude.contains("$CODE_AUTOMATA_SCRATCH"));
        assert!(
            claude.contains("stop every server, watcher or other background process you started")
        );
        assert!(claude.contains("fails on the old code"));
        assert!(claude.contains("`unverified`"));
        assert!(dev(&t, &t.subtasks[1], None, &ctx(Provider::Codex)).contains("apply_patch"));
        let mut rework = t.subtasks[1].clone();
        rework.rework_round = Some(1);
        rework.fixes = vec!["F-1".into(), "F-2".into()];
        let p = dev(&t, &rework, None, &PromptContext::default());
        assert!(p.contains("answer each of F-1, F-2"));
        let plan = subtasks(&t, &Settings::default(), &PromptContext::default());
        assert!(plan.contains("A fix and its tests go in the same dev subtask"));
        assert!(!plan.contains("Manual check"));
    }

    #[test]
    fn qa_prompts_give_the_diff_the_ledger_and_the_finding_kinds() {
        use crate::task::{Finding, FindingKind, FindingStatus};
        let mut t = task();
        t.base_commits.insert(ROOT_REPO.into(), "abc123".into());
        t.review.findings.push(Finding {
            id: "F-1".into(),
            kind: FindingKind::Fix,
            title: "the cursor is ignored".into(),
            file: Some("src/api.rs".into()),
            line: Some(4),
            scenario: "page two repeats page one".into(),
            raised_by: t.subtasks[2].id.clone(),
            round: 0,
            status: FindingStatus::Open,
            duplicate_of: None,
            history: vec![],
        });
        let done = t
            .subtasks
            .iter_mut()
            .find(|s| s.status == SubtaskStatus::Done)
            .unwrap();
        done.unverified = vec!["Escape with a dialog open".into()];
        // The only QA subtask judges: it rules on everything.
        let judge = qa(&t, &t.subtasks[2], &PromptContext::default());
        assert!(judge.contains("Rule on every finding to fix above"));
        t.subtasks.push(crate::engine::step::engine_review());
        let p = qa(&t, &t.subtasks[2], &PromptContext::default());
        assert!(p.contains("git diff abc123..HEAD"));
        assert!(p.contains("everything you change is discarded"));
        assert!(p.contains("against the task description"));
        assert!(p.contains("F-1: the cursor is ignored (src/api.rs:4)"));
        assert!(p.contains("Rule on each finding to fix that you raised (F-1)"));
        assert!(p.contains("Escape with a dialog open"));
        assert!(p.contains("\"rulings\""));
        assert!(p.contains("dev-1: Cursor query"));

        let review = qa_review(&t, &Settings::default(), &PromptContext::default());
        assert!(review.contains("(qa-review)"));
        assert!(review.contains("Rule on every finding to fix above"));
        assert!(
            !review.contains("# Approved plan"),
            "the engine's review is cold"
        );
        assert!(review.contains("5 automatic rework rounds are left"));
        t.review.granted = true;
        let granted = qa_review(&t, &Settings::default(), &PromptContext::default());
        assert!(granted.contains("the one extra round the user allowed"));

        // The judge also sees what is settled and the other reviewers' new findings this round.
        let qa_id = t.subtasks[2].id.clone();
        let settled = Finding {
            id: "F-2".into(),
            title: "the limit is not checked".into(),
            status: FindingStatus::Closed,
            ..t.review.findings[0].clone()
        };
        let fresh = Finding {
            id: "F-3".into(),
            title: "the limit still is not checked".into(),
            round: t.review_round(),
            raised_by: qa_id,
            ..t.review.findings[0].clone()
        };
        t.review.findings.extend([settled, fresh]);
        let review = qa_review(&t, &Settings::default(), &PromptContext::default());
        assert!(review.contains("# Settled findings"), "{review}");
        assert!(review.contains("- F-2: the limit is not checked (src/api.rs:4)"));
        assert!(review.contains("do not raise one of them again"));
        assert!(review.contains("# New this round from the other reviewers"));
        assert!(review.contains("F-3: the limit still is not checked"));
        assert!(review.contains("rule `duplicate` on it"));
        assert!(review.contains("among the findings shown to you"));
        assert!(review.contains("check in the code that the problem is really gone"));
        assert!(review.contains("Do not raise your own copy"));
        assert!(review.contains("unless the problem is back in the code"));
        // Review runs keep their throwaway files in their scratch folder too.
        assert!(review.contains("$CODE_AUTOMATA_SCRATCH"));
        assert!(review.contains("Do not attach to the user's own running browser"));
        assert!(review.contains("stop it, with anything else you started, before you answer"));
        assert!(
            review.contains(
                "throwaway test the project's test runner must find goes in the worktree"
            )
        );
        let other = qa(&t, &t.subtasks[2], &PromptContext::default());
        assert!(other.contains("$CODE_AUTOMATA_SCRATCH"));
        assert!(!other.contains("# Settled findings"), "only the judge");
        assert!(!other.contains("# New this round"));
    }

    #[test]
    fn a_workspace_prompt_names_each_repository_and_its_instructions() {
        let mut t = task();
        t.subtasks[1].repos = vec!["api".into()];
        let layout = Layout {
            repos: vec![
                RepoLayout {
                    name: "api".into(),
                    instructions: vec!["api/CLAUDE.md".into(), "api/AGENTS.md".into()],
                    skills: vec![Skill {
                        name: "migrate".into(),
                        description: None,
                        path: "api/.agents/skills/migrate/SKILL.md".into(),
                    }],
                },
                RepoLayout {
                    name: "web".into(),
                    instructions: vec![],
                    skills: vec![],
                },
            ],
            root_instructions: vec!["/ws/CLAUDE.md".into()],
            root_skills: vec![Skill {
                name: "release".into(),
                description: Some("Cut a release of every repository".into()),
                path: "/ws/.claude/skills/release/SKILL.md".into(),
            }],
        };
        let p = dev(
            &t,
            &t.subtasks[1],
            None,
            &PromptContext {
                layout: Some(&layout),
                ..PromptContext::default()
            },
        );
        assert!(p.contains("# Workspace layout"));
        assert!(p.contains("- `api/`: its instructions are `api/CLAUDE.md`, `api/AGENTS.md`"));
        assert!(p.contains("- `web/`\n"));
        assert!(p.contains("`/ws/CLAUDE.md`"));
        assert!(
            p.contains("Read the workspace instructions first, then"),
            "{p}"
        );
        assert!(p.contains(
            "- release (`/ws/.claude/skills/release/SKILL.md`): Cut a release of every repository\n"
        ));
        assert!(p.contains("- migrate (`api/.agents/skills/migrate/SKILL.md`)\n"));
        assert!(p.contains("removed after the run"));
        assert!(p.contains("this subtask changes: `api/`"));
        let s = subtasks(
            &t,
            &Settings::default(),
            &PromptContext {
                layout: Some(&layout),
                ..PromptContext::default()
            },
        );
        assert!(s.contains("give each subtask `repos`"));
        // A one-repository project says nothing of it.
        assert!(
            !dev(&t, &t.subtasks[0], None, &PromptContext::default()).contains("Workspace layout")
        );
        assert!(!subtasks(&t, &Settings::default(), &PromptContext::default()).contains("`repos`"));
    }
}
