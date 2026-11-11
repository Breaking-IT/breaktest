# Linux build of `bt` and the benchmark target, for running the rig with pinned cores.
# Build from the repository root:  docker build -f benches/rig/Dockerfile -t bt-rig .
FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release -p bt-cli && \
    cargo build --release -p bt-engine --example bench_target && \
    mkdir -p /out/target/release/examples && \
    cp target/release/bt /out/target/release/ && \
    cp target/release/examples/bench_target /out/target/release/examples/

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends python3 util-linux git ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /bt
COPY --from=build /out/target target
COPY benches benches
ENTRYPOINT ["python3", "benches/rig/run.py"]
