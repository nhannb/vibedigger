#!/bin/bash
# Checks that the image's ffmpeg can measure every kind of file the app reads.
# The host's ffmpeg makes the files.
#
#   docker build -t vibedigger . && tools/image/check_formats.sh vibedigger
set -euo pipefail

image=$1
folder=$(mktemp -d)
trap 'rm -rf "$folder"' EXIT
chmod 755 "$folder"

make() {
    ffmpeg -v error -f lavfi -i anoisesrc=d=10:c=pink:r=44100:a=0.3:seed=7 -ac 2 "${@:2}" "$folder/$1"
}
make a.flac
make a.mp3
make a.m4a -c:a aac
make alac.m4a -c:a alac
make a.aac
make a.ogg -c:a libvorbis
make a.oga -c:a flac -f ogg
make a.opus -c:a libopus
make a.wav
make adpcm.wav -c:a adpcm_ms
make a.aif
make a.aiff -c:a pcm_s24be
make a.wv
make a.wma

run() {
    docker run --rm -v "$folder:/in:ro" --entrypoint ffmpeg "$image" -nostdin -hide_banner -nostats "$@"
}
for file in "$folder"/*; do
    in="file:/in/${file##*/}"
    echo "${file##*/}"
    run -v error -i "$in" -map 0:a:0 -f null -
    run -i "$in" -map 0:a:0 -af ebur128=peak=true:framelog=verbose -f null - 2>&1 | grep LUFS >/dev/null
    run -i "$in" -map 0:a:0 -af aresample=44100,highpass=f=17000,lowpass=f=20000,volumedetect \
        -f null - 2>&1 | grep mean_volume >/dev/null
    test -n "$(run -v error -i "$in" -map 0:a:0 -f chromaprint -fp_format base64 -)"
done

# Nothing here can write these two, so only look for their decoders.
decoders=$(run -decoders)
for name in ape mpc7 mpc8; do
    grep -w "$name" <<<"$decoders" >/dev/null
done
