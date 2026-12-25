FROM node:24-slim AS pages
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web .
RUN npm run build

FROM rust:1.97-slim-trixie AS build
WORKDIR /src
# Build the libraries on their own first, so a code change does not rebuild them.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && touch src/lib.rs \
    && cargo build --release --locked && rm -r src
COPY src src
COPY --from=pages /web/dist web/dist
RUN touch src/main.rs src/lib.rs && cargo build --release --locked

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates ffmpeg \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/vibedigger /usr/local/bin/
COPY LICENSE NOTICE /usr/share/doc/vibedigger/
# The user can be changed with `user:` in compose, to match the music's owner.
RUN install -d -o 1000 -g 1000 /config
USER 1000:1000
# Without these, memory that was needed once is never given back.
ENV MALLOC_ARENA_MAX=2 MALLOC_TRIM_THRESHOLD_=100000 MALLOC_MMAP_THRESHOLD_=100000
ENV VIBEDIGGER_LISTEN=0.0.0.0:8077 VIBEDIGGER_DATA_DIR=/config
VOLUME /config
EXPOSE 8077
ENTRYPOINT ["vibedigger"]
