# Ralph Dispatcher

A Tauri desktop app for dispatching autonomous coding tasks to [Claude Code](https://docs.anthropic.com/en/docs/claude-code). Write a prompt and a fix plan, pick a repo, and hit Dispatch — Ralph clones the repo, runs Claude Code against it, pushes a branch, and opens a PR.

## Architecture

```
Tauri App  ── HTTPS ──>  Ralph Server (Docker/Axum)  ── spawns ──>  claude CLI
                                    │
                           GitHub API (clone, push, PR)
```

- **Tauri app** — desktop client for dispatching jobs and monitoring status
- **Ralph server** — Rust/Axum service that runs jobs, manages GitHub integration, and invokes the Claude Code CLI

## Getting Started

### Prerequisites

- Rust, Node.js, [Tauri CLI v2](https://v2.tauri.app/)
- Docker (for the server)
- A GitHub OAuth App and a GitHub App (or PAT) — see [SETUP.md](SETUP.md)

### Run the App (dev)

```bash
npm install
npm run tauri dev
```

### Run the Server

```bash
cd server
cp .env.example .env
# fill in env vars (see SETUP.md for details)
docker compose up -d --build
```

Verify with:

```bash
curl https://your-server/health
# {"ok":true,"active_jobs":0,"max_concurrent":3}
```

## How It Works

1. **Authenticate** — sign in via GitHub device flow; the server verifies org membership
2. **Select a repo** — browse your org's repositories
3. **Write a task** — provide a `PROMPT.md` (instructions) and `fix_plan.md` (task breakdown), plus optional file attachments
4. **Dispatch** — the server clones the repo, writes files into `.ralph/`, and runs `claude -p` autonomously
5. **Get a PR** — when done, Ralph pushes a branch and opens a pull request with you as reviewer

Failed attempts are automatically retried (up to `RALPH_MAX_RETRIES`, default 5) with crash-recovery context via `.ralph-state.json`.

## Configuration

### Required

| Variable | Description |
|---|---|
| `GITHUB_CLIENT_ID` | OAuth App client ID (device flow login) |
| `GITHUB_CLIENT_SECRET` | OAuth App client secret |
| `GITHUB_ORG` | GitHub org — users must be members |
| `SESSION_SECRET` | Random secret, 32+ characters (`openssl rand -hex 32`); placeholders are refused |

### GitHub Repo Access (choose one)

**GitHub App (recommended):** `GITHUB_APP_ID`, `GITHUB_APP_PRIVATE_KEY_PATH`, `GITHUB_APP_INSTALLATION_ID`

**Personal Access Token:** `GITHUB_TOKEN`

### Claude Auth (choose one)

- Set `ANTHROPIC_API_KEY` in `.env`, or
- Run `docker exec -it ralph-server claude login` once (persists via volume)

### Optional

| Variable | Default | Description |
|---|---|---|
| `MAX_CONCURRENT_JOBS` | `3` | Max parallel jobs |
| `RALPH_MAX_RETRIES` | `5` | Retry attempts per job |
| `RALPH_RETRY_DELAY` | `10` | Seconds between retries |
| `GITHUB_WEBHOOK_SECRET` | — | Enables `/webhook` with signature verification; webhooks are rejected without it |
| `BIND_ADDR` | `127.0.0.1:8080` | Listen address (Docker image: `0.0.0.0:8080`, published on host loopback only) |

## Project Structure

```
ralph-dispatcher/
├── src/                    # Frontend (vanilla JS + CSS)
├── src-tauri/              # Tauri app (Rust commands + config)
├── server/                 # Ralph server (Rust/Axum + Dockerfile)
├── examples/               # Example PROMPT.md and fix_plan.md
└── SETUP.md                # Full setup guide
```

## Security Notes

- The server listens on loopback by default; `docker-compose.yml` publishes it on `127.0.0.1:8080` only. Put a TLS reverse proxy (or Tailscale Serve/Funnel) in front of it.
- All job and repo endpoints require a session JWT, issued only to members of `GITHUB_ORG`.
- The server refuses to start with a placeholder or short `SESSION_SECRET`.
- Attachment paths must be relative and stay inside the cloned repo.

## Tech Stack

- **Desktop:** Tauri v2, Vite, vanilla JS
- **Server:** Rust, Axum, Tokio, Docker
- **Auth:** GitHub OAuth (device flow), JWTs, GitHub App tokens
- **AI:** Claude Code CLI

## Credits

- The "Ralph" loop technique is by [Geoffrey Huntley](https://ghuntley.com/ralph/).
- The `.ralph/` layout, the `PROMPT.md` / `fix_plan.md` example format and the `RALPH_STATUS` block in `examples/` are adapted from [frankbria/ralph-claude-code](https://github.com/frankbria/ralph-claude-code) (MIT). See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## License

MIT. See [LICENSE](LICENSE).
