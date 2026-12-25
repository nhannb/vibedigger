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

# ffmpeg with only what the app needs: reading audio files, measuring them and
# fingerprinting them. Debian's package is 170 MB. To update, change the
# version and the checksum, then let CI try every format.
FROM debian:trixie-slim AS ffmpeg
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates cmake g++ make nasm pkg-config xz-utils
ADD --checksum=sha256:a1aad8fa3b8b18b78d3755b3767faff9abb67242e01b478ec9a64e190f335e1c \
    https://github.com/acoustid/chromaprint/releases/download/v1.5.1/chromaprint-1.5.1.tar.gz /tmp/chromaprint.tar.gz
ADD --checksum=sha256:49aad8687dbbe198ddedff319716fc6e2bbff34e8ed20b633c6ff174abaabc90 \
    https://github.com/FFmpeg/FFmpeg/archive/refs/tags/n7.1.6.tar.gz /tmp/ffmpeg.tar.gz
RUN mkdir /tmp/chromaprint /tmp/ffmpeg \
    && tar xzf /tmp/chromaprint.tar.gz -C /tmp/chromaprint --strip-components=1 \
    && tar xzf /tmp/ffmpeg.tar.gz -C /tmp/ffmpeg --strip-components=1
# The same FFT as Debian's build, so fingerprints stay the same.
RUN cd /tmp/chromaprint \
    && cmake -B build -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF -DBUILD_TOOLS=OFF \
        -DBUILD_TESTS=OFF -DCMAKE_POLICY_VERSION_MINIMUM=3.5 -DFFT_LIB=kissfft -DCMAKE_INSTALL_PREFIX=/usr/local \
        -DCMAKE_INSTALL_LIBDIR=lib \
    && cmake --build build -j "$(nproc)" && cmake --install build
RUN cd /tmp/ffmpeg \
    && ./configure --disable-everything --disable-autodetect --disable-network --disable-doc \
        --disable-debug --disable-ffplay --disable-ffprobe --disable-avdevice \
        --disable-swscale --disable-postproc --enable-chromaprint \
        --pkg-config-flags=--static --extra-ldexeflags=-static --extra-libs='-lstdc++ -lm' \
        --enable-protocol=file,pipe \
        --enable-demuxer=aac,aiff,ape,asf,dsf,flac,matroska,mov,mp3,mpc,mpc8,ogg,w64,wav,wv \
        --enable-parser=aac,aac_latm,flac,mpegaudio,opus,vorbis \
        --enable-decoder='aac,aac_latm,alac,ape,flac,mp1,mp1float,mp2,mp2float,mp3,mp3float,mpc7,mpc8,opus,vorbis,wavpack,wmalossless,wmapro,wmav1,wmav2,pcm_*,adpcm_*,dsd_*' \
        --enable-encoder=pcm_s16le \
        --enable-muxer=null,chromaprint \
        --enable-filter=aformat,anull,aresample,atrim,ebur128,highpass,lowpass,volumedetect \
    && make -j "$(nproc)" ffmpeg && strip ffmpeg \
    && mkdir -p /out/bin /out/doc/ffmpeg /out/doc/chromaprint /out/config \
    && cp ffmpeg /out/bin/ \
    && cp LICENSE.md COPYING.LGPLv2.1 /out/doc/ffmpeg/ \
    && cp /tmp/chromaprint/LICENSE.md /out/doc/chromaprint/

# The C library and certificates, without a shell or a package manager.
FROM gcr.io/distroless/cc-debian13
COPY --from=ffmpeg /out/bin/ffmpeg /usr/local/bin/
COPY --from=ffmpeg /out/doc /usr/share/doc/
COPY --from=build /src/target/release/vibedigger /usr/local/bin/
COPY LICENSE NOTICE /usr/share/doc/vibedigger/
# The user can be changed with `user:` in compose, to match the music's owner.
COPY --from=ffmpeg --chown=1000:1000 /out/config /config
USER 1000:1000
# Without these, memory that was needed once is never given back.
ENV MALLOC_ARENA_MAX=2 MALLOC_TRIM_THRESHOLD_=100000 MALLOC_MMAP_THRESHOLD_=100000
ENV VIBEDIGGER_LISTEN=0.0.0.0:8077 VIBEDIGGER_DATA_DIR=/config
VOLUME /config
EXPOSE 8077
ENTRYPOINT ["vibedigger"]
