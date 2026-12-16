# Builds for the architecture of the build platform: linux/amd64 or linux/arm64.
# Odin publishes a pinned compiler tarball for each. A build for any other
# architecture stops here instead of linking a binary that cannot run.
#
# cargo-chef cooks registry and git dependencies before application sources
# are copied. A later source-only change reuses that layer. BuildKit keeps
# the amd64 and arm64 caches separate in CI.
FROM rust:1.100.0-bookworm AS chef
WORKDIR /src
RUN arch="$(dpkg --print-architecture)" \
    && case "$arch" in \
         amd64) \
           odin_sha256=c3c8b095621fd0c75f7f73e3a0829f1b4d45324225f20ba11ed8dc4da310a8ab; \
           chef_asset=cargo-chef-x86_64-unknown-linux-gnu.tar.xz; \
           chef_sha256=70ef940ef90d04d122f0176fdb8d6c39069191b484a1eaa29b327370c2e1c3c0 ;; \
         arm64) \
           odin_sha256=99c43e9670a285901d6cfee5f56197b74c7d6f7c537b35ecba0c1b44ac2e4df8; \
           chef_asset=cargo-chef-aarch64-unknown-linux-gnu.tar.xz; \
           chef_sha256=a47e13fba89c2895f5a5c3d0844acd2a5fd416eceb3a6f9dfb26e28155099f4e ;; \
         *) echo "unsupported architecture: $arch (linux/amd64 and linux/arm64 only)" >&2; exit 1 ;; \
       esac \
    && apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates clang curl xz-utils \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL -o /tmp/odin.tar.gz \
        "https://github.com/odin-lang/Odin/releases/download/dev-2026-10/odin-linux-${arch}-dev-2026-10.tar.gz" \
    && echo "${odin_sha256}  /tmp/odin.tar.gz" | sha256sum -c - \
    && mkdir -p /opt/odin \
    && tar -xzf /tmp/odin.tar.gz -C /opt/odin --strip-components=1 \
    && rm /tmp/odin.tar.gz \
    && /opt/odin/odin version | tee /tmp/odin-version.txt \
    && grep -E "dev-2026-10|84bc3fc" /tmp/odin-version.txt \
    && curl -fsSL -o /tmp/cargo-chef.tar.xz \
        "https://github.com/LukeMathWalker/cargo-chef/releases/download/v0.1.78/${chef_asset}" \
    && echo "${chef_sha256}  /tmp/cargo-chef.tar.xz" | sha256sum -c - \
    && mkdir -p /tmp/cargo-chef \
    && tar -xJf /tmp/cargo-chef.tar.xz -C /tmp/cargo-chef --strip-components=1 \
    && install -m 0755 /tmp/cargo-chef/cargo-chef /usr/local/cargo/bin/cargo-chef \
    && rm -rf /tmp/cargo-chef /tmp/cargo-chef.tar.xz \
    && cargo chef --version | grep -F "0.1.78"
ENV PATH="/opt/odin:${PATH}"
COPY rust-toolchain.toml ./
# Install the LLVM tools for the project toolchain that builds the Marmot helper.
RUN rustup component add llvm-tools

FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path /tmp/recipe-main.json

FROM chef AS build
COPY --from=planner /tmp/recipe-main.json /tmp/recipe-main.json
RUN cargo chef cook --release --locked --package watchdog-native --recipe-path /tmp/recipe-main.json
# The helper has its own lockfile, a patched SQLCipher package, and a
# dev-dependency on the Worker workspace. Keep those real manifests and
# compile only dummy sources here, so application edits do not rebuild
# the helper's registry and git dependencies.
COPY Cargo.toml Cargo.lock ./
COPY crates/watchdog-core/Cargo.toml crates/watchdog-core/Cargo.toml
COPY crates/watchdog-store/Cargo.toml crates/watchdog-store/Cargo.toml
COPY crates/watchdog-engine/Cargo.toml crates/watchdog-engine/Cargo.toml
COPY crates/watchdog-notify/Cargo.toml crates/watchdog-notify/Cargo.toml
COPY crates/watchdog-native/Cargo.toml crates/watchdog-native/Cargo.toml
COPY crates/watchdog-worker/Cargo.toml crates/watchdog-worker/Cargo.toml
COPY crates/watchdog-marmot/Cargo.toml crates/watchdog-marmot/Cargo.lock crates/watchdog-marmot/
COPY crates/watchdog-sqlcipher-compat crates/watchdog-sqlcipher-compat
COPY crates/watchdog-marmot-worker/Cargo.toml crates/watchdog-marmot-worker/Cargo.toml
COPY crates/watchdog-marmot-worker/interop/Cargo.toml crates/watchdog-marmot-worker/interop/Cargo.toml
COPY crates/watchdog-marmot-worker/runtime/Cargo.toml crates/watchdog-marmot-worker/runtime/Cargo.toml
COPY crates/watchdog-marmot-worker/storage/Cargo.toml crates/watchdog-marmot-worker/storage/Cargo.toml
COPY crates/watchdog-marmot-worker/worker/Cargo.toml crates/watchdog-marmot-worker/worker/Cargo.toml
# Cargo reads the helper dev-dependency manifests while checking the lockfile.
# Those crates are not built for the release binary. Give each one an empty
# library so the manifest loads, then compile only the helper binary.
RUN mkdir -p crates/watchdog-marmot/src crates/watchdog-core/src \
        crates/watchdog-marmot-worker/interop/src \
        crates/watchdog-marmot-worker/runtime/src \
        crates/watchdog-marmot-worker/storage/src \
        crates/watchdog-marmot-worker/worker/src \
    && printf 'fn main() {}\n' > crates/watchdog-marmot/src/main.rs \
    && printf '\n' > crates/watchdog-core/src/lib.rs \
    && printf '\n' > crates/watchdog-marmot-worker/interop/src/lib.rs \
    && printf '\n' > crates/watchdog-marmot-worker/runtime/src/lib.rs \
    && printf '\n' > crates/watchdog-marmot-worker/storage/src/lib.rs \
    && printf '\n' > crates/watchdog-marmot-worker/worker/src/lib.rs \
    && cargo build --release --locked --manifest-path crates/watchdog-marmot/Cargo.toml --bin watchdog-marmot
COPY crates ./crates
COPY migrations ./migrations
COPY schema ./schema
RUN cargo build --release --locked -p watchdog-native \
    && cargo build --release --locked --manifest-path crates/watchdog-marmot/Cargo.toml --bin watchdog-marmot

# Optional build target for the Linux image qualification driver.
FROM build AS image-test-driver-build
RUN mkdir -p /out \
    && cargo test --release --locked --manifest-path crates/watchdog-marmot/Cargo.toml \
         --test fixture_exchange --no-run --message-format=json > /tmp/test-artifacts.jsonl \
    && driver="$(sed -n 's@.*"executable":"\([^"]*/fixture_exchange-[^"]*\)".*@\1@p' /tmp/test-artifacts.jsonl)" \
    && test -x "$driver" \
    && cp "$driver" /out/fixture_exchange

FROM scratch AS image-test-driver
COPY --from=image-test-driver-build /out/fixture_exchange /out/fixture_exchange
ENTRYPOINT ["/out/fixture_exchange"]

FROM debian:bookworm-slim
LABEL org.opencontainers.image.title="Watchdog" \
    org.opencontainers.image.description="Infrastructure monitoring with encrypted Nostr alerts." \
    org.opencontainers.image.source="https://github.com/nostrmash/watchdog" \
    org.opencontainers.image.licenses="Unlicense"
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --create-home watchdog \
    && mkdir -p /data/marmot /usr/local/share/nostr-watchdog \
    && chown -R watchdog:watchdog /data \
    && chmod 0700 /data /data/marmot
COPY LICENSE /usr/local/share/nostr-watchdog/LICENSE
COPY LICENSES/ /usr/local/share/nostr-watchdog/licenses/
COPY --from=build /src/target/release/nostr-watchdog /usr/local/bin/nostr-watchdog
COPY --from=build /src/crates/watchdog-marmot/target/release/watchdog-marmot /usr/local/bin/watchdog-marmot
USER watchdog
WORKDIR /data
VOLUME /data
ENV DATABASE_PATH=/data/watchdog.sqlite
ENV LISTEN_ADDR=0.0.0.0:8787
ENV MARMOT_HELPER=/usr/local/bin/watchdog-marmot
ENV MARMOT_ROOT=/data/marmot
EXPOSE 8787
ENTRYPOINT ["nostr-watchdog"]
