//! The loop between a model and its tools (ADR 0014).
//!
//! One [`run`] answers one user message. It asks the model; if the reply
//! contains tool calls it handles them one after the other and asks again
//! with the results, until a reply has no calls or a limit is reached.
//!
//! For every call:
//!
//! 1. The call is validated against the tools this request offered.
//! 2. The tool says what it would touch ([`Tool::plan`]).
//! 3. The permission broker decides each need, asking the user if necessary.
//! 4. Every approval is verified again right before the tool starts, so an
//!    emergency stop or a revoked permission in between still counts.
//! 5. The tool runs with a time limit. What it read goes back to the model
//!    in an untrusted frame and taints the rest of the run.
//!
//! A refused or failed call is answered with an error, never silently
//! skipped. Dropping the future of [`run`] ends everything: the open request,
//! a waiting question and the result of a running tool.
//!
//! [`Tool::plan`]: crate::exec::Tool::plan

use std::time::Duration;

use async_trait::async_trait;
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{Map, Value};
use sky_permissions::untrusted::Taint;
use sky_permissions::{sanitize_display, Broker, Capability, Evaluation, Reason, Request, Scope};
use sky_providers::{
    ChatEvent, ChatMessage, ChatRequest, ChatStream, ProviderError, Role, ToolCall, ToolDefinition,
    Usage,
};

use crate::exec::{FailureKind, Plan, ToolFailure, ToolOutput, ToolSet};

/// Most bytes of outside content one call may add to the conversation. Tools
/// are expected to stay well below it; this is the backstop.
pub const MAX_RESULT_BYTES: usize = 64 * 1024;
/// [`ChatEvent::Done`]'s finish reason when the model still wanted tools
/// after a limit was reached.
pub const FINISH_TOOL_LIMIT: &str = "toolLimit";
const MAX_TARGET_CHARS: usize = 300;

/// Bounds of one run.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Replies whose tool calls are carried out.
    pub rounds: u32,
    /// Tool calls handled in total, refused ones included.
    pub calls: u32,
    /// Longest time one tool may plan, and longest time it may run.
    pub tool_time: Duration,
    /// After this many refused or unanswered questions the user is not asked
    /// again in this run.
    pub refusals: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            rounds: 8,
            calls: 16,
            tool_time: Duration::from_secs(30),
            refusals: 3,
        }
    }
}

/// What a run works with.
pub struct Session<'a> {
    pub tools: &'a ToolSet,
    pub broker: &'a Broker,
    /// Name of the provider that receives the results when it is not on this
    /// machine; shown in every question and never remembered.
    pub recipient: Option<String>,
    /// Untrusted content is already part of the conversation.
    pub tainted: bool,
    pub limits: Limits,
    /// The task folder's grant in the broker, if the chat works in one.
    pub task: Option<String>,
}

/// The app around a run.
#[async_trait]
pub trait Host: Send + Sync {
    /// Sends `request` to the model. Changes made to `request` (for example
    /// removed secrets) stay in the conversation for the following rounds.
    async fn ask(&self, request: &mut ChatRequest) -> Result<ChatStream, ProviderError>;

    /// What the user wrote since the last request, to steer the run. Taken
    /// between two requests, never while a tool runs.
    fn steering(&self) -> Vec<Steer> {
        Vec::new()
    }

    /// Passes an event on. `false` means nobody listens any more, which ends
    /// the run.
    fn emit(&self, event: RunEvent) -> bool;
}

/// A message of the user that joins a running answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Steer {
    /// Chosen by the window, to recognise the message again.
    pub id: String,
    pub text: String,
}

/// What happens during a run. Tool calls of the model appear only as steps,
/// never as [`ChatEvent::ToolCall`].
#[derive(Debug, Clone, PartialEq)]
pub enum RunEvent {
    Chat(ChatEvent),
    /// A step is new or its status changed.
    Step(ToolStep),
    /// The model gets this message of the user with the next request.
    Steered(Steer),
}

/// One tool call as the user sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolStep {
    /// Counts from 1 within the run.
    pub id: u32,
    pub tool: String,
    /// What the call is about; cleaned for display, may be empty.
    pub target: String,
    pub status: StepStatus,
    /// Why it was denied or failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<StepReason>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StepStatus {
    /// Waiting for the user's answer.
    Waiting,
    Running,
    Done,
    Denied,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StepReason {
    /// The user said no.
    Refused,
    /// A stored "never allow" applies.
    Blocked,
    /// The task only plans.
    Planning,
    /// The question was not answered or could not be shown.
    Unanswered,
    /// The same thing was already refused in this run.
    Repeated,
    /// The emergency stop is active.
    Stopped,
    /// A limit of the run was reached.
    Limit,
    /// The model's call was not usable.
    InvalidCall,
    /// The tool took too long.
    Timeout,
    NotFound,
    Protected,
    Outside,
    Unsupported,
    Failed,
}

impl From<FailureKind> for StepReason {
    fn from(kind: FailureKind) -> Self {
        match kind {
            FailureKind::NotFound => Self::NotFound,
            FailureKind::Protected => Self::Protected,
            FailureKind::Outside => Self::Outside,
            FailureKind::Unsupported => Self::Unsupported,
            FailureKind::Failed => Self::Failed,
        }
    }
}

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOutcome {
    Completed,
    /// Nobody listened any more.
    Closed,
}

/// Nobody listens any more.
struct Closed;

/// One reply of the model.
#[derive(Default)]
struct Reply {
    text: String,
    /// Goes back with the calls; some services want it in later rounds.
    reasoning: String,
    calls: Vec<ToolCall>,
    finish_reason: Option<String>,
}

/// What the run remembers between calls.
struct Progress {
    taint: Taint,
    steps: u32,
    rounds: u32,
    refusals: u32,
    refused: Vec<(Capability, Scope)>,
    /// A limit was hit: the next reply is the last one.
    last: bool,
    /// Text was already shown, so text of a later reply starts a paragraph.
    wrote_text: bool,
    usage: Option<Usage>,
}

/// Why a call was not carried out: what the user sees and what the model is
/// told.
struct Rejection {
    status: StepStatus,
    reason: StepReason,
    message: String,
}

impl Rejection {
    fn denied(reason: StepReason, message: &str) -> Self {
        Self {
            status: StepStatus::Denied,
            reason,
            message: message.to_owned(),
        }
    }

    fn failed(reason: StepReason, message: impl Into<String>) -> Self {
        Self {
            status: StepStatus::Failed,
            reason,
            message: message.into(),
        }
    }

    fn from_broker(reason: Reason) -> Self {
        match reason {
            Reason::EmergencyStop => {
                Self::denied(StepReason::Stopped, "The user stopped all actions.")
            }
            Reason::UserDenied | Reason::UserDeniedAlways => Self::denied(
                StepReason::Refused,
                "The user did not allow this. Do not try it again. Answer without it, or say what is missing.",
            ),
            Reason::PolicyDeny => Self::denied(
                StepReason::Blocked,
                "The user's settings do not allow this. Do not try it again. Answer without it, or say what is missing.",
            ),
            Reason::TaskPlan => Self::denied(
                StepReason::Planning,
                "The user wants a plan first, so nothing can be changed now. Do not try it again. Describe exactly what you would change.",
            ),
            Reason::InvalidRequest => {
                Self::failed(StepReason::Failed, "The tool cannot be used for this.")
            }
            _ => Self::denied(
                StepReason::Unanswered,
                "There was no permission for this. Do not try it again. Answer without it, or say what is missing.",
            ),
        }
    }
}

impl From<ToolFailure> for Rejection {
    fn from(failure: ToolFailure) -> Self {
        Self::failed(failure.kind.into(), failure.message)
    }
}

const LIMIT_MESSAGE: &str =
    "No more tool calls are possible for this answer. Answer with what you have.";

/// Answers one user message, using tools as needed. `request` must not carry
/// tools; the session's are offered.
pub async fn run(
    session: &Session<'_>,
    host: &dyn Host,
    mut request: ChatRequest,
) -> Result<RunOutcome, ProviderError> {
    let offered = session.tools.registry().definitions();
    request.tools.clone_from(&offered);
    let mut progress = Progress {
        taint: Taint::new(),
        steps: 0,
        rounds: 0,
        refusals: 0,
        refused: Vec::new(),
        last: false,
        wrote_text: false,
        usage: None,
    };
    if session.tainted {
        progress.taint.mark();
    }
    loop {
        let stream = host.ask(&mut request).await?;
        let Ok(reply) = read_reply(host, stream, &mut progress).await? else {
            return Ok(RunOutcome::Closed);
        };
        if reply.calls.is_empty() || progress.last {
            let finish_reason = if reply.calls.is_empty() {
                reply.finish_reason
            } else {
                Some(FINISH_TOOL_LIMIT.to_owned())
            };
            let done = ChatEvent::Done {
                finish_reason,
                usage: progress.usage,
            };
            return Ok(if host.emit(RunEvent::Chat(done)) {
                RunOutcome::Completed
            } else {
                RunOutcome::Closed
            });
        }
        progress.rounds += 1;
        let mut results = Vec::with_capacity(reply.calls.len());
        for call in &reply.calls {
            match handle(session, host, call, &offered, &mut progress).await {
                Ok(message) => results.push(message),
                Err(Closed) => return Ok(RunOutcome::Closed),
            }
        }
        let mut turn = ChatMessage::assistant_tool_calls(
            reply.text,
            reply.calls.into_iter().map(replayable).collect(),
        );
        turn.reasoning = Some(reply.reasoning).filter(|r| !r.is_empty());
        request.messages.push(turn);
        request.messages.extend(results);
        for steer in host.steering() {
            let message = ChatMessage::new(Role::User, steer.text.clone());
            if !host.emit(RunEvent::Steered(steer)) {
                return Ok(RunOutcome::Closed);
            }
            request.messages.push(message);
        }
    }
}

/// Arguments that are no JSON object can only be sent back over some
/// protocols. Such a call was refused anyway, so it is replayed without them.
fn replayable(mut call: ToolCall) -> ToolCall {
    if !call.arguments.is_object() {
        call.arguments = Value::Object(Map::new());
    }
    call
}

/// Reads one reply to its end, passing text on and collecting the calls.
async fn read_reply(
    host: &dyn Host,
    mut stream: ChatStream,
    progress: &mut Progress,
) -> Result<Result<Reply, Closed>, ProviderError> {
    let mut reply = Reply::default();
    let mut new_paragraph = progress.wrote_text;
    while let Some(event) = stream.next().await {
        let event = match event? {
            ChatEvent::ToolCall(call) => {
                reply.calls.push(call);
                continue;
            }
            ChatEvent::Done {
                finish_reason,
                usage,
            } => {
                reply.finish_reason = finish_reason;
                add_usage(&mut progress.usage, usage);
                continue;
            }
            ChatEvent::Delta { content } => {
                reply.text.push_str(&content);
                if new_paragraph {
                    let text = content.trim_start();
                    if text.is_empty() {
                        continue;
                    }
                    new_paragraph = false;
                    ChatEvent::Delta {
                        content: format!("\n\n{text}"),
                    }
                } else {
                    progress.wrote_text |= !content.trim().is_empty();
                    ChatEvent::Delta { content }
                }
            }
            ChatEvent::Reasoning { content } => {
                reply.reasoning.push_str(&content);
                ChatEvent::Reasoning { content }
            }
            other => other,
        };
        if !host.emit(RunEvent::Chat(event)) {
            return Ok(Err(Closed));
        }
    }
    Ok(Ok(reply))
}

/// Adds up what the rounds generated. The prompt size is the last round's:
/// it says how full the context is, and every round sends the whole
/// conversation again.
fn add_usage(total: &mut Option<Usage>, round: Option<Usage>) {
    let Some(round) = round else { return };
    let before = total.take().unwrap_or_default();
    let sum = |a: Option<u64>, b: Option<u64>| match (a, b) {
        (Some(a), Some(b)) => Some(a.saturating_add(b)),
        (a, b) => a.or(b),
    };
    *total = Some(Usage {
        prompt_tokens: round.prompt_tokens.or(before.prompt_tokens),
        completion_tokens: sum(before.completion_tokens, round.completion_tokens),
        total_duration_ms: sum(before.total_duration_ms, round.total_duration_ms),
        eval_duration_ms: sum(before.eval_duration_ms, round.eval_duration_ms),
        // Like the prompt size, of which it is a part.
        cached_tokens: round.cached_tokens,
        reasoning_tokens: sum(before.reasoning_tokens, round.reasoning_tokens),
        cost_micros: sum(before.cost_micros, round.cost_micros),
    });
}

/// Handles one call and returns the message that answers it.
async fn handle(
    session: &Session<'_>,
    host: &dyn Host,
    call: &ToolCall,
    offered: &[ToolDefinition],
    progress: &mut Progress,
) -> Result<ChatMessage, Closed> {
    progress.steps += 1;
    let mut step = ToolStep {
        id: progress.steps,
        tool: call.name.clone(),
        target: String::new(),
        status: StepStatus::Running,
        reason: None,
    };
    match carry_out(session, host, call, offered, progress, &mut step).await? {
        Ok(output) => {
            step.status = StepStatus::Done;
            let text = result_text(output, &progress.taint);
            report(host, &step)?;
            Ok(ChatMessage::tool_result(&call.id, text))
        }
        Err(rejection) => {
            step.status = rejection.status;
            step.reason = Some(rejection.reason);
            report(host, &step)?;
            Ok(ChatMessage::tool_error(&call.id, rejection.message))
        }
    }
}

fn report(host: &dyn Host, step: &ToolStep) -> Result<(), Closed> {
    if host.emit(RunEvent::Step(step.clone())) {
        Ok(())
    } else {
        Err(Closed)
    }
}

async fn carry_out(
    session: &Session<'_>,
    host: &dyn Host,
    call: &ToolCall,
    offered: &[ToolDefinition],
    progress: &mut Progress,
    step: &mut ToolStep,
) -> Result<Result<ToolOutput, Rejection>, Closed> {
    let limits = &session.limits;
    if progress.rounds > limits.rounds || progress.steps > limits.calls {
        progress.last = true;
        return Ok(Err(Rejection::denied(StepReason::Limit, LIMIT_MESSAGE)));
    }
    let action = match session.tools.registry().parse_offered(call, offered) {
        Ok(action) => action,
        Err(e) => {
            return Ok(Err(Rejection::failed(
                StepReason::InvalidCall,
                e.to_string(),
            )))
        }
    };
    let Some(tool) = session.tools.tool(&action.tool) else {
        return Ok(Err(Rejection::failed(
            StepReason::InvalidCall,
            "There is no such tool.",
        )));
    };
    let too_slow = || Rejection::failed(StepReason::Timeout, "The tool took too long.");
    let plan = match tokio::time::timeout(limits.tool_time, tool.plan(action.arguments)).await {
        Ok(Ok(plan)) => plan,
        Ok(Err(failure)) => return Ok(Err(failure.into())),
        Err(_) => return Ok(Err(too_slow())),
    };
    step.target = sanitize_display(&plan.target, MAX_TARGET_CHARS);
    if !session.tools.plan_matches(&action.tool, &plan) {
        return Ok(Err(Rejection::failed(
            StepReason::Failed,
            "The tool could not be used.",
        )));
    }

    let mut approvals = Vec::with_capacity(plan.needs.len());
    for need in &plan.needs {
        let key = (need.capability, need.scope.clone());
        let mut request = Request::new(need.capability, need.scope.clone())
            .source(&format!("tool:{}", action.tool))
            .summary(&plan.summary)
            .tainted(progress.taint.is_tainted())
            .task(session.task.as_deref());
        if need.capability == Capability::FileWrite {
            // Nothing is read for the model, so nobody receives anything.
            request.change = plan.change.clone();
        } else {
            request = request.recipient(session.recipient.as_deref());
        }
        if session.broker.evaluate(&request) == Evaluation::Ask {
            if progress.refused.contains(&key) {
                return Ok(Err(Rejection::denied(
                    StepReason::Repeated,
                    "The user already refused this. Do not try it again.",
                )));
            }
            if progress.refusals >= limits.refusals {
                progress.last = true;
                return Ok(Err(Rejection::denied(StepReason::Limit, LIMIT_MESSAGE)));
            }
            step.status = StepStatus::Waiting;
            report(host, step)?;
        }
        match session.broker.authorize(request).await {
            Ok(approval) => approvals.push(approval),
            Err(denial) => {
                if matches!(
                    denial.reason,
                    Reason::UserDenied | Reason::UserDeniedAlways | Reason::Timeout
                ) {
                    progress.refusals += 1;
                    progress.refused.push(key);
                }
                return Ok(Err(Rejection::from_broker(denial.reason)));
            }
        }
    }
    step.status = StepStatus::Running;
    report(host, step)?;
    for approval in &approvals {
        if let Err(denial) = approval.verify(session.broker) {
            return Ok(Err(Rejection::from_broker(denial.reason)));
        }
    }
    Ok(start(plan, limits.tool_time)
        .await
        .unwrap_or_else(|| Err(too_slow())))
}

/// Runs an approved plan. `None` when it took too long.
async fn start(plan: Plan, limit: Duration) -> Option<Result<ToolOutput, Rejection>> {
    let result = tokio::time::timeout(limit, plan.start()).await.ok()?;
    Some(result.map_err(Rejection::from))
}

/// The result as the model gets it. Marks the taint when it holds outside
/// content.
fn result_text(output: ToolOutput, taint: &Taint) -> String {
    let mut note = output.note;
    let content = output.content.map(|content| {
        let content = content.map(|mut text| {
            if text.len() > MAX_RESULT_BYTES {
                let end = (0..=MAX_RESULT_BYTES)
                    .rev()
                    .find(|i| text.is_char_boundary(*i))
                    .unwrap_or(0);
                text.truncate(end);
                let note = note.get_or_insert_default();
                note.push_str(if note.is_empty() { "" } else { " " });
                note.push_str("The result was too long; the end is missing.");
            }
            text
        });
        content.framed(taint)
    });
    match (note, content) {
        (Some(note), Some(content)) => format!("{note}\n{content}"),
        (Some(text), None) | (None, Some(text)) => text,
        (None, None) => "The tool finished without a result.".to_owned(),
    }
}

#[cfg(test)]
mod tests;
