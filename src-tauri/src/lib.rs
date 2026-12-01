use base64::Engine;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
pub struct UserInfo {
    pub username: String,
    pub avatar_url: String,
    pub name: Option<String>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Repo {
    pub full_name: String,
    pub clone_url: String,
    pub default_branch: String,
    pub description: String,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Attachment {
    pub file_name: String,
    pub file_data: String, // base64-encoded
    pub path_in_repo: String,
}

#[derive(Serialize, Deserialize)]
pub struct DispatchResponse {
    pub job_id: String,
    pub status: String,
}

#[derive(Serialize, Deserialize)]
pub struct JobStatus {
    pub status: String,
    pub pr_url: Option<String>,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub struct DeviceCodeInfo {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub interval: u64,
}

#[derive(Serialize, Deserialize)]
pub struct DevicePollResult {
    pub status: String,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub user: Option<UserInfo>,
}

#[tauri::command]
async fn http_post(url: String, body: Option<String>) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .map_err(|e| e.to_string())?;
    let mut req = client.post(&url);
    if let Some(b) = &body {
        req = req.header("Content-Type", "application/json").body(b.clone());
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    let text = resp.text().await.map_err(|e| e.to_string())?;
    Ok(text)
}

#[tauri::command]
async fn start_device_auth(server_url: String) -> Result<DeviceCodeInfo, String> {
    let client = reqwest::Client::builder().no_proxy().build().map_err(|e| e.to_string())?;
    let resp = client
        .post(format!("{}/auth/device", server_url))
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !resp.status().is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("Device auth failed: {}", body));
    }

    resp.json::<DeviceCodeInfo>().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn poll_device_auth(
    server_url: String,
    device_code: String,
) -> Result<DevicePollResult, String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .post(format!("{}/auth/device/poll", server_url))
        .json(&serde_json::json!({"device_code": device_code}))
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !resp.status().is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("Poll failed: {}", body));
    }

    resp.json::<DevicePollResult>().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn start_auth(server_url: String) -> Result<String, String> {
    Ok(format!("{}/auth/login", server_url))
}

#[tauri::command]
async fn get_user(server_url: String, session_token: String) -> Result<UserInfo, String> {
    let client = reqwest::Client::builder().no_proxy().build().map_err(|e| e.to_string())?;
    let resp = client
        .get(format!("{}/auth/me", server_url))
        .header("Authorization", format!("Bearer {}", session_token))
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !resp.status().is_success() {
        return Err(format!("Server returned {}", resp.status()));
    }

    resp.json::<UserInfo>().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_repos(server_url: String, session_token: String) -> Result<Vec<Repo>, String> {
    let client = reqwest::Client::builder().no_proxy().build().map_err(|e| e.to_string())?;
    let resp = client
        .get(format!("{}/repos", server_url))
        .header("Authorization", format!("Bearer {}", session_token))
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !resp.status().is_success() {
        return Err(format!("Server returned {}", resp.status()));
    }

    resp.json::<Vec<Repo>>().await.map_err(|e| e.to_string())
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Branch {
    pub name: String,
}

#[tauri::command]
async fn list_branches(
    server_url: String,
    session_token: String,
    repo_full_name: String,
) -> Result<Vec<Branch>, String> {
    let client = reqwest::Client::builder().no_proxy().build().map_err(|e| e.to_string())?;
    let resp = client
        .get(format!("{}/repos/{}/branches", server_url, repo_full_name))
        .header("Authorization", format!("Bearer {}", session_token))
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !resp.status().is_success() {
        return Err(format!("Server returned {}", resp.status()));
    }

    resp.json::<Vec<Branch>>().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn dispatch_job(
    server_url: String,
    session_token: String,
    repo_clone_url: String,
    branch: String,
    base_branch: String,
    prompt_md: String,
    fix_plan_md: String,
    attachments: Vec<Attachment>,
) -> Result<DispatchResponse, String> {
    let client = reqwest::Client::builder().no_proxy().build().map_err(|e| e.to_string())?;

    let mut form = reqwest::multipart::Form::new()
        .text("repo_url", repo_clone_url)
        .text("branch", branch)
        .text("base_branch", base_branch)
        .text("prompt_md", prompt_md)
        .text("fix_plan_md", fix_plan_md);

    for att in &attachments {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&att.file_data)
            .map_err(|e| format!("Failed to decode attachment {}: {}", att.file_name, e))?;

        let part = reqwest::multipart::Part::bytes(bytes)
            .file_name(att.file_name.clone());
        form = form.part("files", part);
        form = form.text("file_paths", att.path_in_repo.clone());
    }

    let resp = client
        .post(format!("{}/dispatch", server_url))
        .header("Authorization", format!("Bearer {}", session_token))
        .multipart(form)
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("Server returned {}: {}", status, body));
    }

    resp.json::<DispatchResponse>()
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn check_job_status(
    server_url: String,
    session_token: String,
    job_id: String,
) -> Result<JobStatus, String> {
    let client = reqwest::Client::builder().no_proxy().build().map_err(|e| e.to_string())?;
    let resp = client
        .get(format!("{}/jobs/{}", server_url, job_id))
        .header("Authorization", format!("Bearer {}", session_token))
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !resp.status().is_success() {
        return Err(format!("Server returned {}", resp.status()));
    }

    resp.json::<JobStatus>().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn ping_server(server_url: String) -> Result<bool, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|e| e.to_string())?;

    match client.get(format!("{}/health", server_url)).send().await {
        Ok(resp) => Ok(resp.status().is_success()),
        Err(_) => Ok(false),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_store::Builder::default().build())
        .invoke_handler(tauri::generate_handler![
            http_post,
            start_auth,
            start_device_auth,
            poll_device_auth,
            get_user,
            list_repos,
            list_branches,
            dispatch_job,
            check_job_status,
            ping_server,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
