# The operating images, all Rust. run = trading, quotes, screens, messenger, collectors; llm = run + the subscription CLI (scheduled jobs, assistant screen, !ask).
# ---- build of the screens (/app) — only dist goes into the image (no node) ----
FROM node:22-slim AS webapp
WORKDIR /w
COPY webapp/package.json webapp/package-lock.json ./
RUN npm ci
COPY webapp/ ./
RUN npm run build

FROM rust:1.100-slim-bookworm AS rust
RUN apt-get update && apt-get install -y --no-install-recommends gcc libc6-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY rust/ ./
# strategy files, converted while at-engines builds (its build.rs reads ../../strategies); the pattern lets a tree without the folder build
COPY strategie[s]/ /strategies/
RUN cargo build --release --locked --bins

# curl = everything that goes out (exchanges, Yahoo, Discord); tar and gzip (already there) = backup
FROM debian:bookworm-slim AS run
ENV TZ=UTC
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates && rm -rf /var/lib/apt/lists/*
RUN groupadd -g 1000 trader && useradd -u 1000 -g 1000 -m trader
WORKDIR /app
COPY --from=rust /src/target/release/at-bot /src/target/release/at-data /src/target/release/at-jobs /src/target/release/at-web /usr/local/bin/
COPY config.yaml ./
COPY config/ ./config/
COPY dashboard/openui_prompt.txt dashboard/chart_tools.js dashboard/chart_view.js ./dashboard/
COPY --from=webapp /w/dist ./webapp/dist
# Make the volume folders as trader first — otherwise an empty volume belongs to root and trader cannot write to it
RUN mkdir -p logs data results reports && chown trader:trader logs data results reports
ARG GIT_SHA=unknown
ARG BUILD_TIME=unknown
ENV GIT_SHA=$GIT_SHA BUILD_TIME=$BUILD_TIME
USER trader

# The subscription CLI, claude, pinned to the version of the host. A stage of its own, so that a code change does not download it again and a failed download stops here
FROM debian:bookworm-slim AS claude
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates && rm -rf /var/lib/apt/lists/*
RUN curl -fsSL --retry 5 --retry-all-errors -o /tmp/install.sh https://claude.ai/install.sh && bash /tmp/install.sh 2.1.347 && cp -L /root/.local/bin/claude /usr/local/bin/claude && claude --version | grep -qF 2.1.347

# The login is not in the image — the user does it once, into the judgehome volume (note in the compose file)
FROM run AS llm
COPY --from=claude /usr/local/bin/claude /usr/local/bin/claude
RUN claude --version
ENV DISABLE_AUTOUPDATER=1

# Only for the samples of compose.demo.yml: measures strategies on past bars. at-lab knows its folder by config.yaml and rust/, and calls sha1sum by its name on a Mac
FROM run AS lab
COPY --from=rust /src/target/release/at-lab /usr/local/bin/
USER root
RUN mkdir rust && ln -s /usr/bin/sha1sum /usr/local/bin/shasum
USER trader

# Only for the bar-close emulator (at-ops clock) — operation picks run and llm
FROM rust AS shift
RUN rustc -O --edition 2021 --crate-type cdylib -o /shift.so at-ops/emu/shift.rs
FROM run AS emu
COPY --from=rust /src/target/release/at-ops /emu/curl
COPY --from=shift /shift.so /emu/shift.so
