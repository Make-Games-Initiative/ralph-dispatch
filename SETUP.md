# Ralph Dispatcher — Setup Guide

## Prerequisites

- A Linux server with Docker installed
- A way to reach it over HTTPS (a reverse proxy such as Caddy or nginx, or Tailscale Funnel/Serve)
- A GitHub org you control
- Either a Claude subscription (Pro/Max) or an Anthropic API key

---

## 1. Create a GitHub OAuth App (user login)

This lets users sign in with GitHub via device flow and verifies org membership.

1. Go to **GitHub → Settings → Developer Settings → OAuth Apps → New OAuth Application**
2. Fill in:
   - **Application name**: `Ralph Dispatcher`
   - **Homepage URL**: `https://github.com/your-org` (anything valid — not used by device flow)
   - **Authorization callback URL**: `https://github.com/your-org` (not used by device flow, but GitHub requires it)
3. Click **Register application**
4. **Enable Device Flow**: check the **Enable Device Flow** checkbox
5. Note the **Client ID**
6. Click **Generate a new client secret** and save it

> No callback URL or redirect setup needed — device flow handles auth entirely through a code the user enters on GitHub.

---

## 2. Create a GitHub App (repo access)

This gives the server access to clone repos, push branches, and create PRs. Commits and PRs show as `ralph[bot]`.

1. Go to **GitHub → Org Settings → Developer Settings → GitHub Apps → New GitHub App**
2. Fill in:
   - **GitHub App name**: `ralph` (must be globally unique — try `ralph-yourorg`)
   - **Homepage URL**: `https://github.com/your-org`
   - **Webhook → Active**: **uncheck** this
3. Set **Permissions**:
   - Repository → **Contents**: Read & Write
   - Repository → **Pull requests**: Read & Write
   - Repository → **Metadata**: Read-only (auto-selected)
4. **Where can this GitHub App be installed?** → Only on this account
5. Click **Create GitHub App**

Now collect the three values you need:

### App ID

On the App settings page, near the top — a number like `123456`.

### Private Key

1. Scroll to **Private keys** → **Generate a private key**
2. A `.pem` file downloads — save it, you'll need it on the server

### Installation ID

1. Click **Install App** in the sidebar
2. Install it on your org (choose **All repositories** or select specific ones)
3. After installing, the URL will be something like:
   ```
   https://github.com/organizations/your-org/settings/installations/78901234
   ```
   The number at the end (`78901234`) is the **Installation ID**

---

## 3. Expose the server over HTTPS

The container publishes port 8080 on the host's loopback interface only (`127.0.0.1:8080`), so nothing is reachable from the network until you put a TLS endpoint in front of it. Pick one:

**Reverse proxy** (e.g. Caddy, which obtains a certificate automatically):

```
ralph.example.com {
    reverse_proxy 127.0.0.1:8080
}
```

**Tailscale** (if the server is on a tailnet):

```bash
sudo tailscale serve 8080    # reachable from your tailnet only
# or
sudo tailscale funnel 8080   # reachable from the public internet
```

Note the resulting URL (e.g. `https://ralph.example.com`) — it's your **server URL**.

> Since we use device flow for authentication, you don't need to update any callback URLs on the OAuth App.

---

## 4. Deploy the server

### Copy files to the server

```bash
scp -r server/ user@server.example.com:/path/to/ralph-server/
```

### Create the `.env` file

On the server:

```bash
cd /path/to/ralph-server

cat > .env << 'EOF'
# GitHub OAuth App (from step 1)
GITHUB_CLIENT_ID=Ov23li...
GITHUB_CLIENT_SECRET=...
GITHUB_ORG=your-org-name

# GitHub App (from step 2)
GITHUB_APP_ID=123456
GITHUB_APP_PRIVATE_KEY_PATH=/keys/ralph-app.pem
GITHUB_APP_INSTALLATION_ID=78901234

# Session signing (generate a random secret)
SESSION_SECRET=REPLACE_ME

# Optional — only if using an API key instead of Claude subscription login
# ANTHROPIC_API_KEY=sk-ant-...

# Optional: webhooks are rejected unless this is set (at least 32 characters)
# GITHUB_WEBHOOK_SECRET=
EOF
```

Generate the session secret (the server refuses to start while it is still a placeholder or shorter than 32 characters):

```bash
# Replace the placeholder with a real random value
sed -i "s/SESSION_SECRET=REPLACE_ME/SESSION_SECRET=$(openssl rand -hex 32)/" .env
```

### Place the private key

Copy the `.pem` file from step 2 alongside `docker-compose.yml`:

```bash
cp ~/ralph-app.private-key.pem ./ralph-app.pem
```

### Build and start

```bash
docker compose up -d --build
```

> First build takes a few minutes (compiling Rust + installing Node.js + Claude Code CLI).

### Log in to Claude (subscription users)

If you're using a Claude subscription (Pro/Max) instead of an API key, you need to log in once inside the container:

```bash
docker exec -it ralph-server claude login
```

This prints a URL — open it in your browser, authenticate, and the session is saved. The `claude-auth` volume persists it across container restarts, so you only need to do this once.

> If you set `ANTHROPIC_API_KEY` in `.env`, skip this step — the API key is used automatically.

### Verify

```bash
curl https://ralph.example.com/health
```

Expected response:
```json
{"ok": true, "active_jobs": 0, "max_concurrent": 3}
```

---

## 5. Run the Tauri app

On your development machine:

```bash
cd ralph-dispatcher
npm run tauri dev
```

1. Enter your server URL (e.g. `https://ralph.example.com`, or `http://localhost:8080` for local testing)
2. Click **Sign in with GitHub**
3. A code appears in the app (e.g. `ABCD-1234`) — a browser opens to GitHub's device activation page
4. Enter the code on GitHub and authorize
5. The app automatically detects authorization and signs you in
6. Select a repo, enter a task name, write your prompt, and hit **Dispatch**

### Local testing

To test locally before deploying to a server:

```bash
cd server/
cp .env.example .env
# Fill in your real values in .env
cp ~/path-to/ralph-app.private-key.pem ./ralph-app.pem
docker compose up -d --build
docker exec -it ralph-server claude login  # if using subscription
```

Then run `npm run tauri dev` and enter `http://localhost:8080` as the server URL.

---

## Configuration reference

### Required environment variables

| Variable | Description |
|---|---|
| `GITHUB_CLIENT_ID` | OAuth App client ID (user login via device flow) |
| `GITHUB_CLIENT_SECRET` | OAuth App client secret |
| `GITHUB_ORG` | GitHub org name — users must be members |
| `SESSION_SECRET` | Random secret (32+ characters, e.g. `openssl rand -hex 32`) for signing session JWTs; placeholders are refused |

### Claude auth (choose one)

| Method | Setup |
|---|---|
| **Subscription** (Pro/Max) | Run `docker exec -it ralph-server claude login` once |
| **API key** | Set `ANTHROPIC_API_KEY=sk-ant-...` in `.env` |

### GitHub auth (choose one)

**Option A — GitHub App (recommended):**

| Variable | Description |
|---|---|
| `GITHUB_APP_ID` | App ID from the App settings page |
| `GITHUB_APP_PRIVATE_KEY_PATH` | Path to the `.pem` file inside the container |
| `GITHUB_APP_INSTALLATION_ID` | Installation ID from the install URL |

**Option B — Personal Access Token:**

| Variable | Description |
|---|---|
| `GITHUB_TOKEN` | PAT with repo access to your org |

### Optional

| Variable | Default | Description |
|---|---|---|
| `MAX_CONCURRENT_JOBS` | `3` | Max parallel ralph jobs |
| `RALPH_MAX_RETRIES` | `5` | Retry attempts per job on crash |
| `RALPH_RETRY_DELAY` | `10` | Seconds between retries |
| `GITHUB_WEBHOOK_SECRET` | (empty) | Enables `/webhook` and verifies payload signatures (32+ characters); without it webhooks are rejected |
| `BIND_ADDR` | `127.0.0.1:8080` | Listen address (the Docker image sets `0.0.0.0:8080`; compose publishes it on host loopback only) |

---

## Troubleshooting

### Server won't start

```bash
docker compose logs ralph-server
```

Common issues:
- Missing env vars → check `.env` matches the required table above
- Private key not found → verify `ralph-app.pem` exists and the volume mount path is correct
- Port 8080 already in use → change the port mapping in `docker-compose.yml`
- `SESSION_SECRET is still the example placeholder` → generate a real value with `openssl rand -hex 32`

### Device flow auth fails

- Make sure **Enable Device Flow** is checked in your GitHub OAuth App settings
- Verify `GITHUB_CLIENT_ID` in `.env` matches the OAuth App (not the GitHub App)
- Check that the user is a member of the org set in `GITHUB_ORG`

### Jobs fail immediately

```bash
# Check the job log
docker compose exec ralph-server cat /logs/<job-id>.log
```

Common issues:
- `claude` not found → Claude Code CLI not installed in the container
- Clone failed → GitHub App doesn't have access to the repo
- Auth error from claude → run `docker exec -it ralph-server claude login` (subscription) or check `ANTHROPIC_API_KEY` (API key)

### Tailscale: Funnel vs Serve

| Mode | Command | Access | When to use |
|---|---|---|---|
| **Funnel** | `tailscale funnel 8080` | Public internet | Need GitHub webhooks, or access from anywhere |
| **Serve** | `tailscale serve 8080` | Tailnet only | All your machines are on the same tailnet |
