use std::collections::HashMap;
use std::env;
use std::sync::Arc;

use axum::{
    extract::{FromRequest, Multipart, Path, Query, Request, State},
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use base64::Engine;
use bytes::Bytes;
use hmac::{Hmac, Mac};
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header as JwtHeader, Validation};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use tokio::sync::{Mutex, Semaphore};
use tracing::{error, info, warn};

type HmacSha256 = Hmac<Sha256>;

// ============================================================
// Types
// ============================================================

#[derive(Clone)]
struct AuthUser {
    username: String,
    avatar_url: String,
    name: String,
}

#[derive(Serialize, Deserialize)]
struct Claims {
    sub: String,
    avatar_url: String,
    name: String,
    exp: usize,
    iat: usize,
}

#[derive(Clone, Serialize)]
struct JobInfo {
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    attempts: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pr_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

struct DispatchData {
    repo_url: String,
    branch: Option<String>,
    base_branch: Option<String>,
    prompt_md: String,
    fix_plan_md: String,
    attachments: Vec<AttachmentData>,
}

struct AttachmentData {
    file_name: String,
    file_data: Vec<u8>,
    path_in_repo: String,
}

#[derive(Serialize)]
struct DispatchResponse {
    job_id: String,
    status: String,
}

struct CachedToken {
    token: String,
    expires_at: std::time::Instant,
}

// ============================================================
// App State
// ============================================================

struct AppState {
    github_client_id: String,
    github_client_secret: String,
    github_org: String,
    github_webhook_secret: String,
    session_secret: String,
    anthropic_api_key: Option<String>,
    max_concurrent: usize,
    max_retries: u32,
    retry_delay_secs: u64,
    semaphore: Arc<Semaphore>,
    jobs: Mutex<HashMap<String, JobInfo>>,
    http: reqwest::Client,
    // GitHub auth — either a PAT or a GitHub App
    github_pat: Option<String>,
    github_app_id: Option<String>,
    github_app_private_key: Option<Vec<u8>>,
    github_app_installation_id: Option<String>,
    github_token_cache: Mutex<Option<CachedToken>>,
}

// ============================================================
// Error
// ============================================================

#[derive(Debug)]
enum AppError {
    BadRequest(String),
    Forbidden(String),
    NotFound,
    TooManyRequests(String),
    Internal(String),
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, msg) = match self {
            Self::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            Self::Forbidden(m) => (StatusCode::FORBIDDEN, m),
            Self::NotFound => (StatusCode::NOT_FOUND, "not found".into()),
            Self::TooManyRequests(m) => (StatusCode::TOO_MANY_REQUESTS, m),
            Self::Internal(m) => (StatusCode::INTERNAL_SERVER_ERROR, m),
        };
        (status, Json(serde_json::json!({"error": msg}))).into_response()
    }
}

// ============================================================
// GitHub token management (App or PAT)
// ============================================================

/// Get a valid GitHub token. Uses cached App installation token if available,
/// otherwise generates a new one. Falls back to PAT.
async fn get_github_token(state: &Arc<AppState>) -> Result<String, AppError> {
    // Try GitHub App auth
    if let (Some(app_id), Some(pk), Some(inst_id)) = (
        &state.github_app_id,
        &state.github_app_private_key,
        &state.github_app_installation_id,
    ) {
        let mut cache = state.github_token_cache.lock().await;

        // Return cached token if still valid (with 60s buffer)
        if let Some(cached) = cache.as_ref() {
            if cached.expires_at > std::time::Instant::now() + std::time::Duration::from_secs(60) {
                return Ok(cached.token.clone());
            }
        }

        // Generate new installation token
        let jwt = create_app_jwt(app_id, pk)
            .map_err(|e| AppError::Internal(format!("GitHub App JWT failed: {e}")))?;
        let token = exchange_installation_token(&state.http, &jwt, inst_id)
            .await
            .map_err(|e| AppError::Internal(format!("Installation token failed: {e}")))?;

        *cache = Some(CachedToken {
            token: token.clone(),
            // Installation tokens last 1 hour; refresh at ~58 min
            expires_at: std::time::Instant::now() + std::time::Duration::from_secs(3500),
        });

        return Ok(token);
    }

    // Fallback to PAT
    state
        .github_pat
        .clone()
        .ok_or_else(|| AppError::Internal("No GitHub token configured".into()))
}

fn create_app_jwt(app_id: &str, private_key: &[u8]) -> Result<String, String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as usize;

    #[derive(Serialize)]
    struct AppClaims {
        iss: String,
        iat: usize,
        exp: usize,
    }

    encode(
        &JwtHeader::new(jsonwebtoken::Algorithm::RS256),
        &AppClaims {
            iss: app_id.to_string(),
            iat: now.saturating_sub(60), // 60s clock skew allowance
            exp: now + 600,              // 10 minute max
        },
        &EncodingKey::from_rsa_pem(private_key).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}

async fn exchange_installation_token(
    http: &reqwest::Client,
    jwt: &str,
    installation_id: &str,
) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Resp {
        token: String,
    }

    let resp: Resp = http
        .post(format!(
            "https://api.github.com/app/installations/{installation_id}/access_tokens"
        ))
        .header("Authorization", format!("Bearer {jwt}"))
        .header("Accept", "application/vnd.github.v3+json")
        .header("User-Agent", "ralph-server")
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    Ok(resp.token)
}

// ============================================================
// Session JWT helpers
// ============================================================

fn create_session_token(user: &AuthUser, secret: &str) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as usize;
    let claims = Claims {
        sub: user.username.clone(),
        avatar_url: user.avatar_url.clone(),
        name: user.name.clone(),
        exp: now + 30 * 24 * 3600,
        iat: now,
    };
    encode(
        &JwtHeader::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .unwrap_or_default()
}

fn verify_session_token(token: &str, secret: &str) -> Option<Claims> {
    decode::<Claims>(
        token,
        &DecodingKey::from_secret(secret.as_bytes()),
        &Validation::default(),
    )
    .ok()
    .map(|d| d.claims)
}

// ============================================================
// Auth middleware
// ============================================================

async fn auth_middleware(
    State(state): State<Arc<AppState>>,
    mut request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let token = request
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or("");

    let claims =
        verify_session_token(token, &state.session_secret).ok_or(StatusCode::UNAUTHORIZED)?;

    request.extensions_mut().insert(AuthUser {
        username: claims.sub,
        avatar_url: claims.avatar_url,
        name: claims.name,
    });

    Ok(next.run(request).await)
}

// ============================================================
// Auth routes
// ============================================================

async fn auth_login(State(state): State<Arc<AppState>>) -> Redirect {
    let url = format!(
        "https://github.com/login/oauth/authorize?client_id={}&scope=read:org",
        state.github_client_id
    );
    Redirect::temporary(&url)
}

// ---- Device flow ----

#[derive(Deserialize)]
struct DeviceCodeResp {
    device_code: String,
    user_code: String,
    verification_uri: String,
    interval: Option<u64>,
}

#[derive(Serialize)]
struct DeviceStartResp {
    device_code: String,
    user_code: String,
    verification_uri: String,
    interval: u64,
}

async fn auth_device(
    State(state): State<Arc<AppState>>,
) -> Result<Json<DeviceStartResp>, AppError> {
    let resp = state
        .http
        .post("https://github.com/login/device/code")
        .header("Accept", "application/json")
        .form(&[
            ("client_id", state.github_client_id.as_str()),
            ("scope", "read:org"),
        ])
        .send()
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;

    if !resp.status().is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(AppError::Internal(format!("GitHub device code request failed: {body}")));
    }

    let data: DeviceCodeResp = resp
        .json()
        .await
        .map_err(|e| AppError::Internal(format!("Failed to parse device code response: {e}")))?;

    Ok(Json(DeviceStartResp {
        device_code: data.device_code,
        user_code: data.user_code,
        verification_uri: data.verification_uri,
        interval: data.interval.unwrap_or(5),
    }))
}

#[derive(Deserialize)]
struct DevicePollReq {
    device_code: String,
}

async fn auth_device_poll(
    State(state): State<Arc<AppState>>,
    Json(body): Json<DevicePollReq>,
) -> Result<Json<serde_json::Value>, AppError> {
    #[derive(Deserialize)]
    struct TokenResp {
        access_token: Option<String>,
        error: Option<String>,
    }

    let resp = state
        .http
        .post("https://github.com/login/oauth/access_token")
        .header("Accept", "application/json")
        .form(&[
            ("client_id", state.github_client_id.as_str()),
            ("device_code", body.device_code.as_str()),
            (
                "grant_type",
                "urn:ietf:params:oauth:grant-type:device_code",
            ),
        ])
        .send()
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;

    let resp_status = resp.status();
    let resp_text = resp
        .text()
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;

    // Do not log the response body: on success it contains the user's access token.
    info!("[device_poll] GitHub responded: status={}", resp_status);

    let token_resp: TokenResp = serde_json::from_str(&resp_text)
        .map_err(|e| AppError::Internal(format!("Failed to parse GitHub response: {e}")))?;

    if let Some(error) = &token_resp.error {
        info!("[device_poll] GitHub error field: {}", error);
        // "authorization_pending" and "slow_down" mean keep polling
        if error == "authorization_pending" || error == "slow_down" {
            return Ok(Json(serde_json::json!({"status": "pending"})));
        }
        return Err(AppError::BadRequest(format!("Device auth failed: {error}")));
    }

    let access_token = token_resp
        .access_token
        .ok_or_else(|| AppError::Internal("No access token in response".into()))?;

    // Get user info
    #[derive(Deserialize)]
    struct GhUser {
        login: String,
        avatar_url: String,
        name: Option<String>,
    }

    let gh_user: GhUser = state
        .http
        .get("https://api.github.com/user")
        .header("Authorization", format!("token {access_token}"))
        .header("User-Agent", "ralph-server")
        .send()
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?
        .json()
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;

    // Verify org membership
    #[derive(Deserialize)]
    struct GhOrg {
        login: String,
    }

    let orgs: Vec<GhOrg> = state
        .http
        .get("https://api.github.com/user/orgs")
        .header("Authorization", format!("token {access_token}"))
        .header("User-Agent", "ralph-server")
        .send()
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?
        .json()
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;

    if !orgs.iter().any(|o| o.login == state.github_org) {
        return Err(AppError::Forbidden(format!(
            "not a member of {}",
            state.github_org
        )));
    }

    let auth_user = AuthUser {
        username: gh_user.login.clone(),
        avatar_url: gh_user.avatar_url.clone(),
        name: gh_user.name.clone().unwrap_or_default(),
    };
    let session_token = create_session_token(&auth_user, &state.session_secret);

    Ok(Json(serde_json::json!({
        "status": "complete",
        "token": session_token,
        "user": {
            "username": gh_user.login,
            "avatar_url": gh_user.avatar_url,
            "name": gh_user.name.unwrap_or_default(),
        }
    })))
}

async fn auth_callback(
    State(state): State<Arc<AppState>>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Html<String>, AppError> {
    let code = params
        .get("code")
        .ok_or_else(|| AppError::BadRequest("missing code".into()))?;

    #[derive(Deserialize)]
    struct TokenResp {
        access_token: Option<String>,
        error_description: Option<String>,
    }

    let token_resp: TokenResp = state
        .http
        .post("https://github.com/login/oauth/access_token")
        .header("Accept", "application/json")
        .json(&serde_json::json!({
            "client_id": state.github_client_id,
            "client_secret": state.github_client_secret,
            "code": code,
        }))
        .send()
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?
        .json()
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;

    let access_token = token_resp.access_token.ok_or_else(|| {
        AppError::BadRequest(
            token_resp
                .error_description
                .unwrap_or_else(|| "token exchange failed".into()),
        )
    })?;

    #[derive(Deserialize)]
    struct GhUser {
        login: String,
        avatar_url: String,
        name: Option<String>,
    }

    let gh_user: GhUser = state
        .http
        .get("https://api.github.com/user")
        .header("Authorization", format!("token {access_token}"))
        .header("User-Agent", "ralph-server")
        .send()
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?
        .json()
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;

    #[derive(Deserialize)]
    struct GhOrg {
        login: String,
    }

    let orgs: Vec<GhOrg> = state
        .http
        .get("https://api.github.com/user/orgs")
        .header("Authorization", format!("token {access_token}"))
        .header("User-Agent", "ralph-server")
        .send()
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?
        .json()
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;

    if !orgs.iter().any(|o| o.login == state.github_org) {
        return Err(AppError::Forbidden(format!(
            "not a member of {}",
            state.github_org
        )));
    }

    let auth_user = AuthUser {
        username: gh_user.login,
        avatar_url: gh_user.avatar_url,
        name: gh_user.name.unwrap_or_default(),
    };
    let session_token = create_session_token(&auth_user, &state.session_secret);

    Ok(Html(format!(
        r#"<!DOCTYPE html>
<html><head><title>Authenticated</title></head>
<body style="background:#0d1117;color:#e6edf3;font-family:sans-serif;display:flex;align-items:center;justify-content:center;height:100vh;margin:0;">
  <div style="text-align:center;">
    <h2>Authenticated!</h2>
    <p>Redirecting to Ralph Dispatcher...</p>
    <p style="color:#8b949e;font-size:13px;">If the app doesn't open, copy this token manually:</p>
    <code style="background:#161b22;padding:8px 12px;border-radius:6px;font-size:12px;word-break:break-all;display:block;margin:12px 0;">{session_token}</code>
  </div>
  <script>window.location.href = "ralph-dispatcher://auth?token={session_token}";</script>
</body></html>"#
    )))
}

async fn auth_me(Extension(user): Extension<AuthUser>) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "username": user.username,
        "avatar_url": user.avatar_url,
        "name": user.name,
    }))
}

// ============================================================
// Repos
// ============================================================

async fn list_repos(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, AppError> {
    let gh_token = get_github_token(&state).await?;
    let mut repos = Vec::new();
    let mut page = 1u32;

    loop {
        let data: Vec<serde_json::Value> = state
            .http
            .get(format!(
                "https://api.github.com/orgs/{}/repos",
                state.github_org
            ))
            .header("Authorization", format!("token {gh_token}"))
            .header("User-Agent", "ralph-server")
            .query(&[
                ("per_page", "100"),
                ("page", &page.to_string()),
                ("type", "all"),
            ])
            .send()
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?
            .json()
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?;

        if data.is_empty() {
            break;
        }

        for r in &data {
            repos.push(serde_json::json!({
                "full_name": r["full_name"],
                "clone_url": r["clone_url"],
                "default_branch": r["default_branch"],
                "description": r.get("description").and_then(|d| d.as_str()).unwrap_or(""),
            }));
        }
        page += 1;
    }

    Ok(Json(serde_json::json!(repos)))
}

// ============================================================
// Branches
// ============================================================

async fn list_branches(
    State(state): State<Arc<AppState>>,
    Path((owner, repo)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, AppError> {
    let gh_token = get_github_token(&state).await?;
    let mut branches = Vec::new();
    let mut page = 1u32;

    loop {
        let data: Vec<serde_json::Value> = state
            .http
            .get(format!(
                "https://api.github.com/repos/{owner}/{repo}/branches"
            ))
            .header("Authorization", format!("token {gh_token}"))
            .header("User-Agent", "ralph-server")
            .query(&[("per_page", "100"), ("page", &page.to_string())])
            .send()
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?
            .json()
            .await
            .map_err(|e| AppError::Internal(e.to_string()))?;

        if data.is_empty() {
            break;
        }

        for b in &data {
            if let Some(name) = b["name"].as_str() {
                branches.push(serde_json::json!({ "name": name }));
            }
        }
        page += 1;
    }

    Ok(Json(serde_json::json!(branches)))
}

// ============================================================
// Dispatch
// ============================================================

async fn dispatch(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    request: Request,
) -> Result<Json<DispatchResponse>, AppError> {
    let content_type = request
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();

    let data = if content_type.contains("multipart") {
        parse_multipart(request).await?
    } else {
        parse_json(request).await?
    };

    let job_id = uuid::Uuid::new_v4().to_string()[..8].to_string();
    let branch = data
        .branch
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| format!("ralph/{job_id}"));
    let base_branch = data
        .base_branch
        .filter(|b| !b.is_empty());

    let permit = state.semaphore.clone().try_acquire_owned().map_err(|_| {
        AppError::TooManyRequests(format!(
            "max {} concurrent jobs reached",
            state.max_concurrent
        ))
    })?;

    {
        let mut jobs = state.jobs.lock().await;
        jobs.insert(
            job_id.clone(),
            JobInfo {
                status: "dispatched".into(),
                attempts: Some(0),
                started_at: Some(chrono::Utc::now().to_rfc3339()),
                repo: Some(data.repo_url.clone()),
                branch: Some(branch.clone()),
                pr_url: None,
                error: None,
            },
        );
    }

    let state2 = state.clone();
    let jid = job_id.clone();
    let uname = user.username.clone();
    tokio::spawn(async move {
        run_ralph_job(
            &state2,
            &jid,
            &data.repo_url,
            &branch,
            base_branch.as_deref(),
            &data.prompt_md,
            &data.fix_plan_md,
            &data.attachments,
            &uname,
        )
        .await;
        drop(permit);
    });

    Ok(Json(DispatchResponse {
        job_id,
        status: "dispatched".into(),
    }))
}

async fn parse_multipart(request: Request) -> Result<DispatchData, AppError> {
    let mut multipart = Multipart::from_request(request, &())
        .await
        .map_err(|e| AppError::BadRequest(format!("multipart error: {e}")))?;

    let mut repo_url = String::new();
    let mut branch = None;
    let mut base_branch = None;
    let mut prompt_md = String::new();
    let mut fix_plan_md = String::new();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut file_paths: Vec<String> = Vec::new();

    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        match name.as_str() {
            "repo_url" => repo_url = field.text().await.unwrap_or_default(),
            "branch" => branch = Some(field.text().await.unwrap_or_default()),
            "base_branch" => base_branch = Some(field.text().await.unwrap_or_default()),
            "prompt_md" => prompt_md = field.text().await.unwrap_or_default(),
            "fix_plan_md" => fix_plan_md = field.text().await.unwrap_or_default(),
            "file_paths" => file_paths.push(field.text().await.unwrap_or_default()),
            "files" => {
                let fname = field.file_name().unwrap_or("unknown").to_string();
                let data = field.bytes().await.unwrap_or_default().to_vec();
                files.push((fname, data));
            }
            _ => {}
        }
    }

    let attachments = files
        .into_iter()
        .enumerate()
        .map(|(i, (name, data))| {
            let path = file_paths.get(i).cloned().unwrap_or_else(|| name.clone());
            AttachmentData {
                file_name: name,
                file_data: data,
                path_in_repo: path,
            }
        })
        .collect();

    Ok(DispatchData {
        repo_url,
        branch,
        base_branch,
        prompt_md,
        fix_plan_md,
        attachments,
    })
}

async fn parse_json(request: Request) -> Result<DispatchData, AppError> {
    #[derive(Deserialize)]
    struct JsonDispatch {
        repo_url: String,
        branch: Option<String>,
        base_branch: Option<String>,
        prompt_md: String,
        fix_plan_md: Option<String>,
        attachments: Option<Vec<JsonAttachment>>,
    }
    #[derive(Deserialize)]
    struct JsonAttachment {
        file_name: String,
        file_data: String,
        path_in_repo: String,
    }

    let body = Bytes::from_request(request, &())
        .await
        .map_err(|e| AppError::BadRequest(e.to_string()))?;

    let data: JsonDispatch = serde_json::from_slice(&body)
        .map_err(|e| AppError::BadRequest(format!("invalid json: {e}")))?;

    let attachments = data
        .attachments
        .unwrap_or_default()
        .into_iter()
        .map(|a| {
            let file_data = base64::engine::general_purpose::STANDARD
                .decode(&a.file_data)
                .unwrap_or_default();
            AttachmentData {
                file_name: a.file_name,
                file_data,
                path_in_repo: a.path_in_repo,
            }
        })
        .collect();

    Ok(DispatchData {
        repo_url: data.repo_url,
        branch: data.branch,
        base_branch: data.base_branch,
        prompt_md: data.prompt_md,
        fix_plan_md: data.fix_plan_md.unwrap_or_default(),
        attachments,
    })
}

// ============================================================
// Jobs
// ============================================================

async fn get_job(
    State(state): State<Arc<AppState>>,
    Path(job_id): Path<String>,
) -> Result<Json<JobInfo>, AppError> {
    let jobs = state.jobs.lock().await;
    jobs.get(&job_id)
        .cloned()
        .map(Json)
        .ok_or(AppError::NotFound)
}

async fn list_jobs(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let jobs = state.jobs.lock().await;
    Json(serde_json::json!(*jobs))
}

// ============================================================
// Health
// ============================================================

async fn health(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let jobs = state.jobs.lock().await;
    let active = jobs.values().filter(|j| j.status == "running").count();
    Json(serde_json::json!({
        "ok": true,
        "active_jobs": active,
        "max_concurrent": state.max_concurrent,
    }))
}

// ============================================================
// Webhook
// ============================================================

async fn webhook(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<serde_json::Value>, AppError> {
    // Webhooks are only accepted when a secret is configured and the signature matches.
    if state.github_webhook_secret.is_empty() {
        return Err(AppError::Forbidden("webhooks disabled (GITHUB_WEBHOOK_SECRET not set)".into()));
    }
    let sig = headers
        .get("x-hub-signature-256")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !verify_webhook_sig(&state.github_webhook_secret, &body, sig) {
        return Err(AppError::Forbidden("invalid signature".into()));
    }

    let event = headers
        .get("x-github-event")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("unknown");
    info!("Received webhook event: {event}");

    Ok(Json(serde_json::json!({"ok": true})))
}

fn verify_webhook_sig(secret: &str, payload: &[u8], signature: &str) -> bool {
    let Some(sig_hex) = signature.strip_prefix("sha256=") else {
        return false;
    };
    let Ok(sig_bytes) = hex::decode(sig_hex) else {
        return false;
    };
    let Ok(mut mac) = HmacSha256::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    mac.update(payload);
    mac.verify_slice(&sig_bytes).is_ok()
}

// ============================================================
// Job runner
// ============================================================

/// Accept only relative paths that stay inside the job's working directory.
fn is_safe_repo_path(path: &str) -> bool {
    use std::path::Component;
    let p = std::path::Path::new(path);
    !path.is_empty()
        && !path.contains('\\')
        && p.components().all(|c| matches!(c, Component::Normal(_)))
}

fn inject_token(url: &str, token: &str) -> String {
    url.replace(
        "https://github.com/",
        &format!("https://x-access-token:{token}@github.com/"),
    )
}

async fn update_job<F: FnOnce(&mut JobInfo)>(state: &Arc<AppState>, job_id: &str, f: F) {
    let mut jobs = state.jobs.lock().await;
    if let Some(job) = jobs.get_mut(job_id) {
        f(job);
    }
}

async fn run_ralph_job(
    state: &Arc<AppState>,
    job_id: &str,
    repo_url: &str,
    branch: &str,
    base_branch: Option<&str>,
    prompt_md: &str,
    fix_plan_md: &str,
    attachments: &[AttachmentData],
    dispatched_by: &str,
) {
    let work_dir = format!("/workspace/{job_id}");
    let state_file = format!("{work_dir}/.ralph-state.json");
    let log_file = format!("/logs/{job_id}.log");

    update_job(state, job_id, |j| j.status = "running".into()).await;

    // Get a fresh GitHub token for clone
    let gh_token = match get_github_token(state).await {
        Ok(t) => t,
        Err(_) => {
            error!("[{job_id}] Failed to get GitHub token");
            update_job(state, job_id, |j| {
                j.status = "failed".into();
                j.error = Some("GitHub token unavailable".into());
            })
            .await;
            return;
        }
    };
    let auth_url = inject_token(repo_url, &gh_token);

    // Clone
    if !std::path::Path::new(&work_dir).exists() {
        let base = base_branch.unwrap_or("HEAD");
        info!("[{job_id}] Cloning {repo_url} (base: {base})");
        let mut clone_args = vec!["clone"];
        if let Some(bb) = base_branch {
            clone_args.push("--branch");
            clone_args.push(bb);
        }
        clone_args.push(&auth_url);
        clone_args.push(&work_dir);
        match tokio::process::Command::new("git")
            .args(&clone_args)
            .output()
            .await
        {
            Ok(out) if !out.status.success() => {
                let msg = String::from_utf8_lossy(&out.stderr).to_string();
                error!("[{job_id}] Clone failed: {msg}");
                update_job(state, job_id, |j| {
                    j.status = "failed".into();
                    j.error = Some(format!("clone failed: {msg}"));
                })
                .await;
                return;
            }
            Err(e) => {
                error!("[{job_id}] Clone failed: {e}");
                update_job(state, job_id, |j| {
                    j.status = "failed".into();
                    j.error = Some(e.to_string());
                })
                .await;
                return;
            }
            _ => {}
        }
    }

    // Checkout branch
    let _ = tokio::process::Command::new("git")
        .args(["checkout", "-B", branch])
        .current_dir(&work_dir)
        .output()
        .await;

    // Write PROMPT.md and fix_plan.md into .ralph/ (the directory layout used by ralph-claude-code)
    let ralph_dir = format!("{work_dir}/.ralph");
    let _ = tokio::fs::create_dir_all(&ralph_dir).await;
    let mut final_prompt = prompt_md.to_string();
    if let Err(e) = tokio::fs::write(format!("{ralph_dir}/fix_plan.md"), fix_plan_md).await {
        warn!("[{job_id}] Failed to write .ralph/fix_plan.md: {e}");
    }

    // Write attachments
    if !attachments.is_empty() {
        let mut att_lines = Vec::new();
        for att in attachments {
            let target = if att.path_in_repo.is_empty() {
                &att.file_name
            } else {
                &att.path_in_repo
            };
            if !is_safe_repo_path(target) {
                warn!("[{job_id}] Skipping attachment with unsafe path: {target}");
                continue;
            }
            let full = format!("{work_dir}/{target}");
            if let Some(parent) = std::path::Path::new(&full).parent() {
                let _ = tokio::fs::create_dir_all(parent).await;
            }
            if let Err(e) = tokio::fs::write(&full, &att.file_data).await {
                warn!("[{job_id}] Failed to write attachment {target}: {e}");
            } else {
                info!("[{job_id}] Wrote attachment: {target}");
            }
            att_lines.push(format!("  - `{target}`"));
        }
        final_prompt.push_str(&format!(
            "\n\n## Attached Files\n\nThe following extra files have been added to this repo for this task:\n{}\n",
            att_lines.join("\n")
        ));
    }
    if let Err(e) = tokio::fs::write(format!("{ralph_dir}/PROMPT.md"), &final_prompt).await {
        error!("[{job_id}] Failed to write .ralph/PROMPT.md: {e}");
        update_job(state, job_id, |j| {
            j.status = "failed".into();
            j.error = Some(e.to_string());
        })
        .await;
        return;
    }

    // Initialize state file
    let mut run_state = load_state_file(&state_file).await.unwrap_or_else(|| {
        serde_json::json!({
            "job_id": job_id,
            "attempts": 0,
            "history": [],
            "status": "started"
        })
    });

    // Retry loop
    let max_retries = state.max_retries;
    let retry_delay = state.retry_delay_secs;

    for attempt in 1..=max_retries {
        run_state["attempts"] = attempt.into();
        if let Some(history) = run_state["history"].as_array_mut() {
            history.push(serde_json::json!({
                "attempt": attempt,
                "started_at": chrono::Utc::now().to_rfc3339(),
            }));
        }
        save_state_file(&state_file, &run_state).await;
        update_job(state, job_id, |j| {
            j.status = "running".into();
            j.attempts = Some(attempt);
        })
        .await;

        info!("[{job_id}] Attempt {attempt}/{max_retries}");
        let prompt = build_prompt(attempt, &run_state, max_retries);
        let exit_code = run_claude(&work_dir, &prompt, &log_file, state.anthropic_api_key.as_deref()).await;

        if let Some(history) = run_state["history"].as_array_mut() {
            if let Some(last) = history.last_mut() {
                last["exit_code"] = exit_code.into();
                last["ended_at"] =
                    serde_json::Value::String(chrono::Utc::now().to_rfc3339());
            }
        }

        if exit_code == 0 {
            run_state["status"] = "completed".into();
            save_state_file(&state_file, &run_state).await;
            info!("[{job_id}] Completed on attempt {attempt}");

            let pr_url = push_and_pr(
                state,
                &work_dir,
                branch,
                base_branch,
                job_id,
                repo_url,
                prompt_md,
                dispatched_by,
            )
            .await;
            update_job(state, job_id, |j| {
                j.status = "completed".into();
                j.pr_url = pr_url;
            })
            .await;
            return;
        }

        warn!("[{job_id}] Exited with code {exit_code} on attempt {attempt}");
        run_state["status"] =
            serde_json::Value::String(format!("crashed_attempt_{attempt}"));
        save_state_file(&state_file, &run_state).await;

        if attempt < max_retries {
            info!("[{job_id}] Retrying in {retry_delay}s...");
            tokio::time::sleep(tokio::time::Duration::from_secs(retry_delay)).await;
        }
    }

    run_state["status"] = "failed".into();
    save_state_file(&state_file, &run_state).await;
    update_job(state, job_id, |j| {
        j.status = "failed".into();
        j.error = Some(format!("failed after {max_retries} attempts"));
    })
    .await;
    error!("[{job_id}] Failed after {max_retries} attempts");
}

fn build_prompt(attempt: u32, run_state: &serde_json::Value, max_retries: u32) -> String {
    if attempt == 1 {
        return "Read .ralph/PROMPT.md and .ralph/fix_plan.md in this repo, then execute the plan. \
                Track your progress in .ralph-state.json as you complete each step. \
                Commit your work frequently so progress is saved."
            .into();
    }

    let exit_code = run_state["history"]
        .as_array()
        .and_then(|h| h.iter().rev().nth(1))
        .and_then(|e| e["exit_code"].as_i64())
        .map(|c| c.to_string())
        .unwrap_or_else(|| "unknown".into());

    format!(
        "IMPORTANT: You are resuming a task that crashed on attempt {} \
         (exit code: {exit_code}). This is attempt {attempt}/{max_retries}.\n\n\
         1. Read .ralph/PROMPT.md and .ralph/fix_plan.md for the original task.\n\
         2. Check .ralph-state.json for progress from previous attempts.\n\
         3. Review the git log to see what was already committed.\n\
         4. Run any tests to see current state.\n\
         5. CONTINUE from where you left off — do NOT redo completed work.\n\
         6. Update .ralph-state.json as you make progress.\n\
         7. Commit frequently.",
        attempt - 1,
    )
}

async fn run_claude(work_dir: &str, prompt: &str, log_file: &str, api_key: Option<&str>) -> i32 {
    let log = match std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_file)
    {
        Ok(f) => f,
        Err(e) => {
            error!("Failed to open log file {log_file}: {e}");
            return -2;
        }
    };

    let stderr_log = log.try_clone().unwrap_or_else(|_| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_file)
            .unwrap()
    });

    let mut cmd = tokio::process::Command::new("claude");
    cmd.args([
        "-p",
        prompt,
        "--allowedTools",
        "Bash",
        "Read",
        "Write",
        "Edit",
        "--output-format",
        "text",
    ])
    .current_dir(work_dir);

    // If API key is set, pass it. Otherwise claude uses its stored login session.
    if let Some(key) = api_key {
        cmd.env("ANTHROPIC_API_KEY", key);
    }

    match cmd
        .stdout(std::process::Stdio::from(log))
        .stderr(std::process::Stdio::from(stderr_log))
        .spawn()
    {
        Ok(mut child) => {
            match tokio::time::timeout(
                tokio::time::Duration::from_secs(3600),
                child.wait(),
            )
            .await
            {
                Ok(Ok(status)) => status.code().unwrap_or(-2),
                Ok(Err(e)) => {
                    error!("claude process error: {e}");
                    -2
                }
                Err(_) => {
                    warn!("claude timed out, killing");
                    let _ = child.kill().await;
                    -1
                }
            }
        }
        Err(e) => {
            error!("Failed to spawn claude: {e}");
            -2
        }
    }
}

async fn push_and_pr(
    state: &Arc<AppState>,
    work_dir: &str,
    branch: &str,
    base_branch: Option<&str>,
    job_id: &str,
    repo_url: &str,
    prompt_md: &str,
    dispatched_by: &str,
) -> Option<String> {
    // Get a fresh token (may have expired since clone)
    let gh_token = match get_github_token(state).await {
        Ok(t) => t,
        Err(e) => {
            warn!("[{job_id}] Failed to get GitHub token for push: {e:?}");
            return None;
        }
    };

    // Update remote URL with fresh token
    let auth_url = inject_token(repo_url, &gh_token);
    let _ = tokio::process::Command::new("git")
        .args(["remote", "set-url", "origin", &auth_url])
        .current_dir(work_dir)
        .output()
        .await;

    // Stage & commit remaining changes
    let _ = tokio::process::Command::new("git")
        .args(["add", "-A"])
        .current_dir(work_dir)
        .output()
        .await;
    let _ = tokio::process::Command::new("git")
        .args([
            "commit",
            "-m",
            &format!("ralph: completed job {job_id}"),
        ])
        .current_dir(work_dir)
        .output()
        .await;

    // Push
    let push = tokio::process::Command::new("git")
        .args(["push", "origin", branch])
        .current_dir(work_dir)
        .output()
        .await;

    match push {
        Ok(out) if !out.status.success() => {
            warn!(
                "[{job_id}] Push failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            return None;
        }
        Err(e) => {
            warn!("[{job_id}] Push failed: {e}");
            return None;
        }
        _ => {}
    }
    info!("[{job_id}] Pushed branch {branch}");

    let repo_full = repo_url
        .replace("https://github.com/", "")
        .replace(".git", "");

    // Get the PR base branch — use the user-specified base, or fall back to repo default
    let pr_base = if let Some(bb) = base_branch {
        bb.to_string()
    } else {
        match state
            .http
            .get(format!("https://api.github.com/repos/{repo_full}"))
            .header("Authorization", format!("token {gh_token}"))
            .header("User-Agent", "ralph-server")
            .send()
            .await
        {
            Ok(resp) => resp
                .json::<serde_json::Value>()
                .await
                .ok()
                .and_then(|v| v["default_branch"].as_str().map(String::from))
                .unwrap_or_else(|| "main".into()),
            Err(_) => "main".into(),
        }
    };

    // Create PR
    let prompt_summary = if prompt_md.len() > 500 {
        format!("{}...", &prompt_md[..500])
    } else {
        prompt_md.to_string()
    };
    let branch_short = branch.replace("ralph/", "");
    let pr_body = format!(
        "## Ralph Automated PR\n\n\
         **Job ID**: `{job_id}`\n\
         **Dispatched by**: @{dispatched_by}\n\n\
         ### Task\n\n{prompt_summary}\n\n---\n\
         *This PR was automatically generated by Ralph. \
         Please review the changes carefully before merging.*"
    );

    let pr_resp = state
        .http
        .post(format!(
            "https://api.github.com/repos/{repo_full}/pulls"
        ))
        .header("Authorization", format!("token {gh_token}"))
        .header("User-Agent", "ralph-server")
        .json(&serde_json::json!({
            "title": format!("[Ralph] {branch_short}"),
            "body": pr_body,
            "head": branch,
            "base": pr_base,
        }))
        .send()
        .await;

    match pr_resp {
        Ok(resp) => {
            let data: serde_json::Value = resp.json().await.unwrap_or_default();
            let url = data["html_url"].as_str().map(String::from);
            let number = data["number"].as_u64();

            if let (Some(ref url), Some(num)) = (&url, number) {
                info!("[{job_id}] Created PR #{num}: {url}");

                if !dispatched_by.is_empty() {
                    let _ = state
                        .http
                        .post(format!(
                            "https://api.github.com/repos/{repo_full}/pulls/{num}/requested_reviewers"
                        ))
                        .header("Authorization", format!("token {gh_token}"))
                        .header("User-Agent", "ralph-server")
                        .json(&serde_json::json!({"reviewers": [dispatched_by]}))
                        .send()
                        .await;
                    info!("[{job_id}] Requested review from @{dispatched_by}");
                }
            }
            url
        }
        Err(e) => {
            warn!("[{job_id}] PR creation failed: {e}");
            None
        }
    }
}

async fn load_state_file(path: &str) -> Option<serde_json::Value> {
    let data = tokio::fs::read_to_string(path).await.ok()?;
    serde_json::from_str(&data).ok()
}

async fn save_state_file(path: &str, state: &serde_json::Value) {
    let data = serde_json::to_string_pretty(state).unwrap_or_default();
    let _ = tokio::fs::write(path, data).await;
}

// ============================================================
// Main
// ============================================================

/// Placeholder values shipped in `.env.example` / SETUP.md. The server refuses to
/// start with any of them, because a publicly known secret makes session JWTs
/// (or webhook signatures) forgeable.
const SESSION_SECRET_PLACEHOLDERS: &[&str] = &["run-openssl-rand-hex-32-to-generate", "REPLACE_ME"];
const WEBHOOK_SECRET_PLACEHOLDERS: &[&str] = &["your_webhook_secret"];
const MIN_SECRET_LEN: usize = 32;

fn check_secret(name: &str, value: &str, placeholders: &[&str]) -> Result<(), String> {
    if placeholders.iter().any(|p| value.trim() == *p) {
        return Err(format!(
            "{name} is still the example placeholder; generate one with `openssl rand -hex 32`"
        ));
    }
    if value.len() < MIN_SECRET_LEN {
        return Err(format!(
            "{name} must be at least {MIN_SECRET_LEN} bytes; generate one with `openssl rand -hex 32`"
        ));
    }
    Ok(())
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt::init();

    let max_concurrent = env::var("MAX_CONCURRENT_JOBS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3usize);

    // GitHub auth: either PAT or App credentials
    let github_pat = env::var("GITHUB_TOKEN").ok();
    let github_app_id = env::var("GITHUB_APP_ID").ok();
    let github_app_private_key = env::var("GITHUB_APP_PRIVATE_KEY_PATH")
        .ok()
        .and_then(|path| std::fs::read(&path).ok())
        .or_else(|| env::var("GITHUB_APP_PRIVATE_KEY").ok().map(|s| s.into_bytes()));
    let github_app_installation_id = env::var("GITHUB_APP_INSTALLATION_ID").ok();

    let has_pat = github_pat.is_some();
    let has_app = github_app_id.is_some()
        && github_app_private_key.is_some()
        && github_app_installation_id.is_some();

    if !has_pat && !has_app {
        panic!(
            "GitHub auth required. Set either:\n  \
             GITHUB_TOKEN (PAT), or\n  \
             GITHUB_APP_ID + GITHUB_APP_PRIVATE_KEY_PATH + GITHUB_APP_INSTALLATION_ID"
        );
    }

    if has_app {
        info!("Using GitHub App authentication");
    } else {
        info!("Using GitHub PAT authentication");
    }

    let session_secret = env::var("SESSION_SECRET").expect("SESSION_SECRET required");
    if let Err(msg) = check_secret("SESSION_SECRET", &session_secret, SESSION_SECRET_PLACEHOLDERS) {
        panic!("{msg}");
    }
    let github_webhook_secret = env::var("GITHUB_WEBHOOK_SECRET").unwrap_or_default();
    if !github_webhook_secret.is_empty() {
        if let Err(msg) =
            check_secret("GITHUB_WEBHOOK_SECRET", &github_webhook_secret, WEBHOOK_SECRET_PLACEHOLDERS)
        {
            panic!("{msg}");
        }
    }

    let state = Arc::new(AppState {
        github_client_id: env::var("GITHUB_CLIENT_ID").expect("GITHUB_CLIENT_ID required"),
        github_client_secret: env::var("GITHUB_CLIENT_SECRET")
            .expect("GITHUB_CLIENT_SECRET required"),
        github_org: env::var("GITHUB_ORG").expect("GITHUB_ORG required"),
        github_webhook_secret,
        session_secret,
        anthropic_api_key: env::var("ANTHROPIC_API_KEY").ok(),
        max_concurrent,
        max_retries: env::var("RALPH_MAX_RETRIES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(5),
        retry_delay_secs: env::var("RALPH_RETRY_DELAY")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(10),
        semaphore: Arc::new(Semaphore::new(max_concurrent)),
        jobs: Mutex::new(HashMap::new()),
        http: reqwest::Client::new(),
        github_pat,
        github_app_id,
        github_app_private_key,
        github_app_installation_id,
        github_token_cache: Mutex::new(None),
    });

    std::fs::create_dir_all("/workspace").ok();
    std::fs::create_dir_all("/logs").ok();

    let public_routes = Router::new()
        .route("/auth/login", get(auth_login))
        .route("/auth/callback", get(auth_callback))
        .route("/auth/device", post(auth_device))
        .route("/auth/device/poll", post(auth_device_poll))
        .route("/health", get(health))
        .route("/webhook", post(webhook));

    let protected_routes = Router::new()
        .route("/auth/me", get(auth_me))
        .route("/repos", get(list_repos))
        .route("/repos/:owner/:repo/branches", get(list_branches))
        .route("/dispatch", post(dispatch))
        .route("/jobs", get(list_jobs))
        .route("/jobs/:job_id", get(get_job))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth_middleware,
        ));

    let app = Router::new()
        .merge(public_routes)
        .merge(protected_routes)
        .with_state(state);

    // Loopback by default; the Docker image sets BIND_ADDR=0.0.0.0:8080 and
    // docker-compose publishes the port on the host's loopback interface only.
    let addr = env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".into());
    info!("Ralph server listening on {addr}");
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_placeholder_and_short_secrets() {
        assert!(check_secret("S", "run-openssl-rand-hex-32-to-generate", SESSION_SECRET_PLACEHOLDERS).is_err());
        assert!(check_secret("S", "short", SESSION_SECRET_PLACEHOLDERS).is_err());
        assert!(check_secret("S", &"a".repeat(64), SESSION_SECRET_PLACEHOLDERS).is_ok());
        assert!(check_secret("W", "your_webhook_secret", WEBHOOK_SECRET_PLACEHOLDERS).is_err());
    }

    #[test]
    fn attachment_paths_stay_inside_repo() {
        assert!(is_safe_repo_path("assets/logo.png"));
        assert!(!is_safe_repo_path("../etc/passwd"));
        assert!(!is_safe_repo_path("/etc/passwd"));
        assert!(!is_safe_repo_path("a/../../b"));
        assert!(!is_safe_repo_path(""));
    }
}
