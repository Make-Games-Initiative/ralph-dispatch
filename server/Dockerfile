FROM rust:1.88-slim AS builder
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src/ src/
RUN cargo build --release

FROM debian:bookworm-slim

# =============================================================================
# Core tools
# =============================================================================
RUN apt-get update && apt-get install -y \
    curl git openssh-client ca-certificates \
    build-essential pkg-config \
    && rm -rf /var/lib/apt/lists/*

# =============================================================================
# Node.js 20 (required for Claude Code CLI + frontend builds)
# =============================================================================
RUN curl -fsSL https://deb.nodesource.com/setup_20.x | bash - \
    && apt-get install -y nodejs \
    && rm -rf /var/lib/apt/lists/*

# =============================================================================
# Rust toolchain (for building/testing project server + Tauri crates)
# =============================================================================
ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:$PATH
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain stable \
    && rustup target add wasm32-unknown-unknown

# =============================================================================
# System deps for Rust crates:
#   - libssl-dev: reqwest, jsonwebtoken (server crate)
#   - libwebkit2gtk-4.1-dev, libgtk-3-dev, etc.: Tauri v2 (src-tauri crate)
#   - librsvg2-dev: Tauri icon processing
# =============================================================================
RUN apt-get update && apt-get install -y \
    libssl-dev \
    libwebkit2gtk-4.1-dev \
    libgtk-3-dev \
    libayatana-appindicator3-dev \
    librsvg2-dev \
    libxdo-dev \
    patchelf \
    && rm -rf /var/lib/apt/lists/*

# =============================================================================
# Playwright + Chromium + Xvfb (headless screenshot pipeline)
# =============================================================================
RUN apt-get update && apt-get install -y xvfb \
    && rm -rf /var/lib/apt/lists/*
RUN npx playwright install --with-deps chromium

# =============================================================================
# Claude Code CLI
# =============================================================================
RUN npm install -g @anthropic-ai/claude-code

# =============================================================================
# Ralph server binary
# =============================================================================
COPY --from=builder /app/target/release/ralph-server /usr/local/bin/ralph-server

RUN git config --global user.name "Ralph" \
    && git config --global user.email "ralph@example.invalid"

RUN mkdir -p /workspace /logs

# Listen on all interfaces inside the container; docker-compose publishes the
# port on the host loopback only.
ENV BIND_ADDR=0.0.0.0:8080

EXPOSE 8080

CMD ["ralph-server"]
