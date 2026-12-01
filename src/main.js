import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { load } from "@tauri-apps/plugin-store";

// --- State ---
let store;
let serverUrl = "";
let sessionToken = "";
let user = null;
let repos = [];
let selectedRepo = null;
let branches = [];
let attachments = []; // { file_name, file_data (base64), path_in_repo }
let jobs = []; // { job_id, task_name, status, timestamp, pr_url, error }
let pollIntervals = {};
let connectionInterval = null;
let deviceAuthPoll = null;

// --- DOM refs ---
const $ = (id) => document.getElementById(id);

const loginScreen = $("login-screen");
const mainScreen = $("main-screen");
const serverUrlInput = $("server-url");
const loginBtn = $("login-btn");
const logoutBtn = $("logout-btn");
const connectionStatus = $("connection-status");
const userAvatar = $("user-avatar");
const userName = $("user-name");
const repoSearch = $("repo-search");
const repoDropdown = $("repo-dropdown");
const repoCloneUrl = $("repo-clone-url");
const refreshReposBtn = $("refresh-repos");
const taskNameInput = $("task-name");
const branchInput = $("branch");
const baseBranchInput = $("base-branch");
const branchDropdown = $("branch-dropdown");
const promptMd = $("prompt-md");
const fixPlanMd = $("fix-plan-md");
const dropZone = $("drop-zone");
const fileInput = $("file-input");
const filePickerBtn = $("file-picker-btn");
const attachmentList = $("attachment-list");
const dispatchBtn = $("dispatch-btn");
const jobsList = $("jobs-list");

// ===================================================================
// Init
// ===================================================================

async function init() {
  store = await load("settings.json");
  serverUrl = (await store.get("server_url")) || "";
  sessionToken = (await store.get("session_token")) || "";

  serverUrlInput.value = serverUrl;

  if (sessionToken && serverUrl) {
    try {
      user = await invoke("get_user", {
        serverUrl,
        sessionToken,
      });
      showMainScreen();
      fetchRepos();
    } catch {
      sessionToken = "";
      await store.set("session_token", "");
      await store.save();
      showLoginScreen();
    }
  } else {
    showLoginScreen();
  }

  startConnectionCheck();
}

// ===================================================================
// Screen management
// ===================================================================

function showLoginScreen() {
  loginScreen.style.display = "";
  mainScreen.style.display = "none";
  // Reset device code UI if present
  const deviceCodeEl = document.getElementById("device-code-section");
  if (deviceCodeEl) deviceCodeEl.style.display = "none";
  loginBtn.disabled = false;
  loginBtn.textContent = "Sign in with GitHub";
}

function showDeviceCodeScreen(userCode, verificationUri, deviceCode) {
  let section = document.getElementById("device-code-section");
  if (!section) {
    section = document.createElement("div");
    section.id = "device-code-section";
    loginBtn.parentNode.insertBefore(section, loginBtn.nextSibling);
  }
  section.style.display = "";
  section.innerHTML = `
    <div class="device-code-box">
      <p>Enter this code on GitHub:</p>
      <div class="device-code" id="device-user-code">${escapeHtml(userCode)}</div>
      <button class="btn btn-small" id="copy-code-btn">Copy code</button>
      <p class="device-hint">A browser window should have opened. If not, go to:<br>
        <a href="#" id="device-uri-link">${escapeHtml(verificationUri)}</a>
      </p>
      <button class="btn" id="complete-auth-btn" style="margin-top:12px;width:100%;">I've authorized on GitHub — complete login</button>
      <p id="auth-status" class="device-waiting" style="display:none;"></p>
    </div>
  `;
  document.getElementById("copy-code-btn").addEventListener("click", () => {
    navigator.clipboard.writeText(userCode);
    document.getElementById("copy-code-btn").textContent = "Copied!";
    setTimeout(() => {
      const btn = document.getElementById("copy-code-btn");
      if (btn) btn.textContent = "Copy code";
    }, 2000);
  });
  document.getElementById("device-uri-link").addEventListener("click", async (e) => {
    e.preventDefault();
    await openUrl(verificationUri);
  });
  document.getElementById("complete-auth-btn").addEventListener("click", async () => {
    const btn = document.getElementById("complete-auth-btn");
    const status = document.getElementById("auth-status");
    btn.disabled = true;
    btn.textContent = "Checking...";
    status.style.display = "";
    status.textContent = "Verifying authorization...";

    // Poll until complete (max 30 attempts, 2s apart — only AFTER user says they authorized)
    for (let i = 0; i < 30; i++) {
      try {
        const pollJson = await invoke("http_post", {
          url: `${serverUrl}/auth/device/poll`,
          body: JSON.stringify({ device_code: deviceCode }),
        });
        const result = JSON.parse(pollJson);

        if (result.status === "complete") {
          sessionToken = result.token;
          user = result.user;
          await store.set("session_token", sessionToken);
          await store.save();
          showMainScreen();
          fetchRepos();
          return;
        }
        status.textContent = `Waiting for GitHub... (attempt ${i + 1})`;
      } catch (e) {
        status.textContent = `Error: ${e} — retrying...`;
      }
      await new Promise((r) => setTimeout(r, 2000));
    }

    status.textContent = "Authorization timed out. Please try again.";
    btn.disabled = false;
    btn.textContent = "Retry";
  });
}

function showMainScreen() {
  loginScreen.style.display = "none";
  mainScreen.style.display = "";

  if (user) {
    userAvatar.src = user.avatar_url;
    userAvatar.alt = user.username;
    userName.textContent = user.name || user.username;
  }
}

// ===================================================================
// Auth
// ===================================================================

loginBtn.addEventListener("click", async () => {
  serverUrl = serverUrlInput.value.replace(/\/+$/, "");
  if (!serverUrl) {
    alert("Please enter a server URL");
    return;
  }

  await store.set("server_url", serverUrl);
  await store.save();
  startConnectionCheck();

  loginBtn.disabled = true;
  loginBtn.textContent = "Connecting...";

  // Kill any previous auth polling
  if (deviceAuthPoll) {
    clearInterval(deviceAuthPoll);
    deviceAuthPoll = null;
  }

  try {
    const deviceJson = await invoke("http_post", {
      url: `${serverUrl}/auth/device`,
    });
    const device = JSON.parse(deviceJson);

    showDeviceCodeScreen(device.user_code, device.verification_uri, device.device_code);
    openUrl(device.verification_uri).catch(() => {});
  } catch (e) {
    alert("Failed to start authentication: " + e);
    loginBtn.disabled = false;
    loginBtn.textContent = "Sign in with GitHub";
  }
});

logoutBtn.addEventListener("click", async () => {
  sessionToken = "";
  user = null;
  await store.set("session_token", "");
  await store.save();
  showLoginScreen();

  Object.values(pollIntervals).forEach(clearInterval);
  pollIntervals = {};
});

// ===================================================================
// Connection check
// ===================================================================

function startConnectionCheck() {
  if (connectionInterval) clearInterval(connectionInterval);
  if (!serverUrl) return;
  checkConnection();
  connectionInterval = setInterval(checkConnection, 30000);
}

async function checkConnection() {
  if (!serverUrl) return;
  try {
    const ok = await invoke("ping_server", { serverUrl });
    connectionStatus.classList.toggle("online", ok);
    connectionStatus.classList.toggle("offline", !ok);
    connectionStatus.title = ok ? "Server reachable" : "Server unreachable";
  } catch {
    connectionStatus.classList.remove("online");
    connectionStatus.classList.add("offline");
    connectionStatus.title = "Server unreachable";
  }
}

// ===================================================================
// Repos
// ===================================================================

async function fetchRepos() {
  try {
    repoSearch.placeholder = "Loading repos...";
    repos = await invoke("list_repos", { serverUrl, sessionToken });
    repoSearch.placeholder = `Search ${repos.length} repos...`;
  } catch (e) {
    repoSearch.placeholder = "Failed to load repos";
    console.error("Failed to fetch repos:", e);
  }
}

function renderRepoDropdown(filtered) {
  repoDropdown.innerHTML = "";
  if (filtered.length === 0) {
    repoDropdown.innerHTML =
      '<div class="dropdown-item"><span class="repo-desc">No matching repos</span></div>';
    return;
  }
  for (const repo of filtered) {
    const item = document.createElement("div");
    item.className = "dropdown-item";
    item.innerHTML = `<strong>${escapeHtml(repo.full_name)}</strong>${
      repo.description
        ? `<span class="repo-desc">${escapeHtml(repo.description)}</span>`
        : ""
    }`;
    item.addEventListener("click", () => selectRepo(repo));
    repoDropdown.appendChild(item);
  }
}

function selectRepo(repo) {
  selectedRepo = repo;
  repoSearch.value = repo.full_name;
  repoCloneUrl.value = repo.clone_url;
  baseBranchInput.value = repo.default_branch || "main";
  repoDropdown.classList.add("hidden");
  updateDispatchBtn();
  fetchBranches(repo.full_name);
}

repoSearch.addEventListener("focus", () => {
  repoDropdown.classList.remove("hidden");
  filterRepos();
});

repoSearch.addEventListener("input", () => {
  selectedRepo = null;
  repoCloneUrl.value = "";
  filterRepos();
  updateDispatchBtn();
});

function filterRepos() {
  const q = repoSearch.value.toLowerCase();
  const filtered = repos.filter(
    (r) =>
      r.full_name.toLowerCase().includes(q) ||
      (r.description && r.description.toLowerCase().includes(q))
  );
  renderRepoDropdown(filtered);
  repoDropdown.classList.remove("hidden");
}

document.addEventListener("click", (e) => {
  if (!e.target.closest(".repo-selector")) {
    repoDropdown.classList.add("hidden");
  }
  if (!e.target.closest(".branch-selector")) {
    branchDropdown.classList.add("hidden");
  }
});

refreshReposBtn.addEventListener("click", fetchRepos);

// ===================================================================
// Branches
// ===================================================================

async function fetchBranches(repoFullName) {
  branches = [];
  baseBranchInput.placeholder = "Loading branches...";
  try {
    branches = await invoke("list_branches", {
      serverUrl,
      sessionToken,
      repoFullName,
    });
    baseBranchInput.placeholder = `Search ${branches.length} branches...`;
  } catch (e) {
    baseBranchInput.placeholder = "Failed to load branches";
    console.error("Failed to fetch branches:", e);
  }
}

function renderBranchDropdown(filtered) {
  branchDropdown.innerHTML = "";
  if (filtered.length === 0) {
    branchDropdown.innerHTML =
      '<div class="dropdown-item"><span class="repo-desc">No matching branches</span></div>';
    return;
  }
  for (const b of filtered) {
    const item = document.createElement("div");
    item.className = "dropdown-item";
    item.innerHTML = `<strong>${escapeHtml(b.name)}</strong>`;
    item.addEventListener("click", () => {
      baseBranchInput.value = b.name;
      branchDropdown.classList.add("hidden");
    });
    branchDropdown.appendChild(item);
  }
}

function filterBranches() {
  const q = baseBranchInput.value.toLowerCase();
  const filtered = branches.filter((b) => b.name.toLowerCase().includes(q));
  renderBranchDropdown(filtered);
  branchDropdown.classList.remove("hidden");
}

baseBranchInput.addEventListener("focus", () => {
  if (branches.length > 0) {
    filterBranches();
  }
});

baseBranchInput.addEventListener("input", filterBranches);

// ===================================================================
// Task name → Branch auto-generation
// ===================================================================

taskNameInput.addEventListener("input", () => {
  const slug = taskNameInput.value
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");
  branchInput.value = slug ? `ralph/${slug}` : "";
  updateDispatchBtn();
});

// ===================================================================
// Dispatch
// ===================================================================

function updateDispatchBtn() {
  const ready =
    selectedRepo && taskNameInput.value.trim() && promptMd.value.trim();
  dispatchBtn.disabled = !ready;
}

promptMd.addEventListener("input", updateDispatchBtn);

dispatchBtn.addEventListener("click", async () => {
  if (dispatchBtn.disabled) return;

  const taskName = taskNameInput.value.trim();
  const branch =
    branchInput.value.trim() ||
    `ralph/${taskName.toLowerCase().replace(/[^a-z0-9]+/g, "-")}`;

  dispatchBtn.disabled = true;
  dispatchBtn.textContent = "Dispatching...";

  try {
    const result = await invoke("dispatch_job", {
      serverUrl,
      sessionToken,
      repoCloneUrl: selectedRepo.clone_url,
      branch,
      baseBranch: baseBranchInput.value.trim(),
      promptMd: promptMd.value,
      fixPlanMd: fixPlanMd.value,
      attachments: [...attachments],
    });

    const job = {
      job_id: result.job_id,
      task_name: taskName,
      repo: selectedRepo.full_name,
      status: result.status,
      timestamp: new Date().toLocaleString(),
      pr_url: null,
      error: null,
    };
    jobs.unshift(job);
    renderJobs();
    startPolling(job.job_id);

    // Clear form
    taskNameInput.value = "";
    branchInput.value = "";
    baseBranchInput.value = "";
    promptMd.value = "";
    fixPlanMd.value = "";
    attachments = [];
    renderAttachments();
    updateDispatchBtn();
  } catch (e) {
    alert("Dispatch failed: " + e);
  } finally {
    dispatchBtn.textContent = "Dispatch";
    updateDispatchBtn();
  }
});

// ===================================================================
// Job polling
// ===================================================================

function startPolling(jobId) {
  const interval = setInterval(async () => {
    try {
      const status = await invoke("check_job_status", {
        serverUrl,
        sessionToken,
        jobId,
      });
      const job = jobs.find((j) => j.job_id === jobId);
      if (job) {
        job.status = status.status;
        job.pr_url = status.pr_url || job.pr_url;
        job.error = status.error || job.error;
        renderJobs();

        if (status.status === "completed" || status.status === "failed") {
          clearInterval(interval);
          delete pollIntervals[jobId];
        }
      }
    } catch (e) {
      console.error(`Failed to check job ${jobId}:`, e);
    }
  }, 10000);
  pollIntervals[jobId] = interval;
}

function renderJobs() {
  if (jobs.length === 0) {
    jobsList.innerHTML =
      '<p class="empty-state">No jobs dispatched yet.</p>';
    return;
  }

  jobsList.innerHTML = jobs
    .map(
      (job) => `
    <div class="job-item">
      <div class="job-info">
        <strong>${escapeHtml(job.task_name)}</strong>
        <span class="job-time">${escapeHtml(job.timestamp)}</span>
      </div>
      <div class="job-status">
        <span class="badge badge-${job.status}">${job.status}</span>
        ${
          job.pr_url
            ? `<a href="#" class="pr-link" data-url="${escapeHtml(job.pr_url)}">View PR</a>`
            : ""
        }
        ${
          job.error
            ? `<span class="job-error" title="${escapeHtml(job.error)}">&#x26a0;</span>`
            : ""
        }
      </div>
    </div>`
    )
    .join("");

  jobsList.querySelectorAll(".pr-link").forEach((link) => {
    link.addEventListener("click", async (e) => {
      e.preventDefault();
      await openUrl(link.dataset.url);
    });
  });
}

// ===================================================================
// File drop on textareas
// ===================================================================

function setupFileDrop(textarea) {
  textarea.addEventListener("dragover", (e) => {
    e.preventDefault();
    textarea.classList.add("drag-over");
  });
  textarea.addEventListener("dragleave", () => {
    textarea.classList.remove("drag-over");
  });
  textarea.addEventListener("drop", (e) => {
    e.preventDefault();
    textarea.classList.remove("drag-over");
    const files = e.dataTransfer.files;
    if (files.length > 0 && files[0].name.endsWith(".md")) {
      const reader = new FileReader();
      reader.onload = () => {
        textarea.value = reader.result;
        updateDispatchBtn();
      };
      reader.readAsText(files[0]);
    }
  });
}

setupFileDrop(promptMd);
setupFileDrop(fixPlanMd);

// ===================================================================
// Attachments
// ===================================================================

dropZone.addEventListener("dragover", (e) => {
  e.preventDefault();
  dropZone.classList.add("drag-over");
});

dropZone.addEventListener("dragleave", () => {
  dropZone.classList.remove("drag-over");
});

dropZone.addEventListener("drop", (e) => {
  e.preventDefault();
  dropZone.classList.remove("drag-over");
  handleFiles(e.dataTransfer.files);
});

filePickerBtn.addEventListener("click", () => fileInput.click());

fileInput.addEventListener("change", () => {
  handleFiles(fileInput.files);
  fileInput.value = "";
});

function handleFiles(fileList) {
  for (const file of fileList) {
    if (file.size > 10 * 1024 * 1024) {
      if (
        !confirm(
          `${file.name} is ${(file.size / 1024 / 1024).toFixed(1)}MB. Large files may slow dispatch. Continue?`
        )
      ) {
        continue;
      }
    }
    const reader = new FileReader();
    reader.onload = () => {
      const base64 = reader.result.split(",")[1];
      attachments.push({
        file_name: file.name,
        file_data: base64,
        path_in_repo: file.name,
      });
      renderAttachments();
    };
    reader.readAsDataURL(file);
  }
}

function renderAttachments() {
  if (attachments.length === 0) {
    attachmentList.innerHTML = "";
    return;
  }

  attachmentList.innerHTML = attachments
    .map(
      (att, i) => `
    <div class="attachment-item">
      <span class="att-name">${escapeHtml(att.file_name)}</span>
      <input type="text" class="att-path" value="${escapeHtml(att.path_in_repo)}"
             placeholder="path/in/repo" data-index="${i}" />
      <button class="btn-remove" data-index="${i}" title="Remove">&times;</button>
    </div>`
    )
    .join("");

  attachmentList.querySelectorAll(".att-path").forEach((input) => {
    input.addEventListener("change", (e) => {
      const idx = parseInt(e.target.dataset.index);
      attachments[idx].path_in_repo = e.target.value;
    });
  });

  attachmentList.querySelectorAll(".btn-remove").forEach((btn) => {
    btn.addEventListener("click", (e) => {
      const idx = parseInt(e.target.dataset.index);
      attachments.splice(idx, 1);
      renderAttachments();
    });
  });
}

// ===================================================================
// Helpers
// ===================================================================

function escapeHtml(str) {
  const div = document.createElement("div");
  div.textContent = str;
  return div.innerHTML;
}

// ===================================================================
// Start
// ===================================================================

init();
