#!/bin/bash
# Reads real discographies into an empty library, and prints what was stored.
mkdir -p /tmp/v/music /tmp/v/downloads
export VIBEDIGGER_DATA_DIR=/tmp/v/data VIBEDIGGER_MUSIC_DIR=/tmp/v/music VIBEDIGGER_DOWNLOADS_DIR=/tmp/v/downloads
echo "##CHECK"; ./target/debug/vibedigger check
./target/debug/vibedigger > /tmp/v/log 2>&1 &
sleep 2
api=http://127.0.0.1:8077/api
for name in "Vũ" "Vũ." "Lân Nhã" "Trúc Nhân" "Michael Bublé" "Andrea Bocelli"; do
  id=$(curl -s -X POST $api/artists -H 'content-type: application/json' -d "{\"name\":\"$name\"}" | jq .id)
  start=$SECONDS
  curl -s -X POST "$api/artists/$id/releases"
  until [ "$(curl -s $api/artists/$id | jq .reading)" = false ] || [ $((SECONDS - start)) -gt 900 ]; do sleep 2; done
  echo "##ARTIST $name $((SECONDS - start))s"
  curl -s $api/artists/$id | jq -c 'del(.albums) | .about.text = (.about.text // "" | .[:200])'
  echo "##CARDS"
  curl -s $api/artists/$id | jq -r '.albums[] | [.release_date, .kind, .title, .songs, .editions, .edition, .source, (.also | join("+"))] | @tsv'
  echo "##EDITIONS"
  sqlite3 -separator $'\t' /tmp/v/data/*.db "SELECT family_id, id, source, source_id, kind, release_date, track_count, is_target, songs_checked_at IS NOT NULL, explicit, title FROM album WHERE artist_id = $id ORDER BY family_id, id"
done
echo "##LOG"; cat /tmp/v/log
echo "##AUDIODB"
for q in "artist-mb.php?i=a74b1b7f-71a5-4011-9441-d0b5e4122711" "search.php?s=radiohead" "artist-mb.php?i=c5a0a216-c33c-42dc-92b8-4b60236f8dad" "artist-mb.php?i=cc197bad-dc9c-440d-a5b5-d52ba2e14234"; do
  sleep 3; echo "$q"; curl -s -w '\n%{http_code}\n' "https://www.theaudiodb.com/api/v1/json/123/$q" | cut -c1-300
done
