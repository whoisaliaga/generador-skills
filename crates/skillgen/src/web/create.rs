//! Guided creation endpoints: the AI interviews the user from a rough idea, proposes the whole
//! skill, and the create job renders it for preview. Nothing here writes a file.
use crate::web::http::ApiError;
use crate::web::{bridge, jobs::JobCtx, AppState};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use skillgen_core::validate_name;
use skillgen_update::guide::{self, Answer, Interview, Proposal, Question};
use std::sync::Arc;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdeaBody {
    pub idea: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct QuestionBody {
    pub id: String,
    pub question: String,
    #[serde(default)]
    pub why: String,
    #[serde(default)]
    pub suggestions: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AnswerBody {
    pub id: String,
    pub text: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProposalBody {
    pub idea: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub questions: Vec<QuestionBody>,
    #[serde(default)]
    pub answers: Vec<AnswerBody>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateBody {
    pub name: String,
    pub purpose: String,
    #[serde(default)]
    pub stack: String,
    #[serde(default)]
    pub level: String,
    #[serde(default)]
    pub language: String,
}

fn questions(items: Vec<QuestionBody>) -> Interview {
    Interview {
        summary: String::new(),
        questions: items
            .into_iter()
            .map(|q| Question {
                id: q.id,
                question: q.question,
                why: q.why,
                suggestions: q.suggestions,
            })
            .collect(),
    }
}

/// `POST /api/guide/interview` job.
pub fn interview(app: &Arc<AppState>, body: IdeaBody, ctx: &JobCtx) -> Result<Value, ApiError> {
    if ctx.cancelled() {
        return Err(ApiError::internal("cancelled"));
    }
    ctx.progress(app.now(), "Asking the AI what it needs to know");
    let got = bridge::run_engine(
        |ask| guide::run_interview(&body.idea, ask),
        app.engines.ask.as_ref(),
    )?;
    let questions: Vec<Value> = got
        .questions
        .iter()
        .map(|q| {
            json!({
                "id": q.id,
                "question": q.question,
                "why": q.why,
                "suggestions": q.suggestions,
            })
        })
        .collect();
    Ok(json!({ "summary": got.summary, "questions": questions }))
}

/// `POST /api/guide/proposal` job.
pub fn proposal(app: &Arc<AppState>, body: ProposalBody, ctx: &JobCtx) -> Result<Value, ApiError> {
    if ctx.cancelled() {
        return Err(ApiError::internal("cancelled"));
    }
    let mut asked = questions(body.questions);
    asked.summary = body.summary;
    let answers: Vec<Answer> = body
        .answers
        .into_iter()
        .map(|a| Answer {
            id: a.id,
            text: a.text,
        })
        .collect();
    ctx.progress(app.now(), "Asking the AI for a full proposal");
    let proposal: Proposal = bridge::run_engine(
        |ask| guide::run_proposal(&body.idea, &asked, &answers, ask),
        app.engines.ask.as_ref(),
    )?;
    Ok(json!({
        "name": proposal.name,
        "purpose": proposal.purpose,
        "stack": proposal.stack,
        "level": proposal.level,
        "language": proposal.language,
        "triggers": proposal.triggers,
        "notes": proposal.notes,
    }))
}

/// `POST /api/create` job: the same prompt/parse/lint path as the TUI. Nothing is written; the app
/// previews the result and then calls `POST /api/skills`.
pub fn create(app: &Arc<AppState>, body: CreateBody, ctx: &JobCtx) -> Result<Value, ApiError> {
    validate_name(&body.name).map_err(|e| ApiError::bad_request(e.to_string()))?;
    if body.purpose.trim().is_empty() {
        return Err(ApiError::bad_request("purpose must not be empty"));
    }
    let prefs = crate::Prefs {
        name: body.name.clone(),
        purpose: body.purpose.clone(),
        stack: body.stack,
        level: if body.level.trim().is_empty() {
            "intermediate".into()
        } else {
            body.level
        },
        language: if body.language.trim().is_empty() {
            "English".into()
        } else {
            body.language
        },
        out_dir: app.out_dir.display().to_string(),
    };
    if ctx.cancelled() {
        return Err(ApiError::internal("cancelled"));
    }
    ctx.progress(app.now(), "Asking the AI to write the skill");
    let file = app.file();
    let (skill, shortened) = bridge::run_engine(
        |ask| crate::generate_skill(&prefs, ask),
        app.engines.ask.as_ref(),
    )?;
    let preview = crate::CreatePreview::new(skill, &file.meta());
    if ctx.cancelled() {
        return Err(ApiError::internal("cancelled"));
    }
    let lint = crate::json::lint_summary(&preview.findings, &preview.text);
    Ok(json!({
        "raw": preview.text,
        "lint": lint,
        "shortened": shortened.is_some(),
        "usage": Value::Null,
    }))
}
