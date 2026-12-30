# 운영 이미지 — 전부 Rust(12-26 전환). run = 매매·시세·화면·메신저·수집, llm = run + 구독 CLI 둘(예약 작업·화면 어시스트·!ask).
# ---- 화면(/app) 빌드 — 이미지엔 dist 만 들어간다(node 없음) ----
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

# curl = 바깥 통신(거래소·야후·디스코드) 전부, tar·gzip(기본 포함) = 백업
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
# 볼륨 자리를 trader 소유로 먼저 만든다 — 없으면 빈 볼륨이 root 것으로 생겨 trader 가 못 쓴다
RUN mkdir -p logs data results reports && chown trader:trader logs data results reports
ARG GIT_SHA=unknown
ARG BUILD_TIME=unknown
ENV GIT_SHA=$GIT_SHA BUILD_TIME=$BUILD_TIME
USER trader

# 구독 CLI = claude 하나(버전은 호스트와 같게 고정). 따로 받아 둔다 — 코드가 바뀔 때마다 다시 내려받지 않고, 내려받기가 실패하면 여기서 멈춘다
FROM debian:bookworm-slim AS claude
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates && rm -rf /var/lib/apt/lists/*
RUN curl -fsSL --retry 5 --retry-all-errors -o /tmp/install.sh https://claude.ai/install.sh && bash /tmp/install.sh 2.1.347 && cp -L /root/.local/bin/claude /usr/local/bin/claude && claude --version | grep -qF 2.1.347

# 로그인은 이미지에 없다 — judgehome 볼륨에 사용자가 한 번(compose 주석)
FROM run AS llm
COPY --from=claude /usr/local/bin/claude /usr/local/bin/claude
RUN claude --version
ENV DISABLE_AUTOUPDATER=1

# 봉 마감 에뮬레이터(at-ops clock)만 쓴다 — 운영 배선은 run·llm 을 골라 쓴다
FROM rust AS shift
RUN rustc -O --edition 2021 --crate-type cdylib -o /shift.so at-ops/emu/shift.rs
FROM run AS emu
COPY --from=rust /src/target/release/at-ops /emu/curl
COPY --from=shift /shift.so /emu/shift.so
