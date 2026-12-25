#!/bin/bash
# Reads one real discography into an empty library, and prints what was stored.
if [ "$ARTIST" = audiodb ]; then
  echo "##AUDIODB"
  for q in "artist-mb.php?i=a74b1b7f-71a5-4011-9441-d0b5e4122711" "search.php?s=radiohead" "search.php?s=coldplay" "artist-mb.php?i=cc197bad-dc9c-440d-a5b5-d52ba2e14234"; do
    sleep 3; echo "$q"; curl -s -w '\n%{http_code}\n' "https://www.theaudiodb.com/api/v1/json/123/$q" | cut -c1-400
  done
  exit
fi
mkdir -p /tmp/v/music /tmp/v/downloads
export VIBEDIGGER_DATA_DIR=/tmp/v/data VIBEDIGGER_MUSIC_DIR=/tmp/v/music VIBEDIGGER_DOWNLOADS_DIR=/tmp/v/downloads
./target/debug/vibedigger > /tmp/v/log 2>&1 &
sleep 2
api=http://127.0.0.1:8077/api
id=$(curl -s -X POST $api/artists -H 'content-type: application/json' -d "{\"name\":\"$ARTIST\"}" | jq .id)
now() { date +%s.%N; }
start=$(now); last=0
curl -s -X POST "$api/artists/$id/releases"
for _ in $(seq 1200); do
  page=$(curl -s $api/artists/$id)
  n=$(jq '.albums | length' <<< "$page")
  if [ "$n" != "$last" ]; then echo "##CARDS_AT $(echo "$(now) - $start" | bc) $n"; last=$n; fi
  [ "$(jq .reading <<< "$page")" = false ] && break
  sleep 0.5
done
echo "##ARTIST $ARTIST done $(echo "$(now) - $start" | bc)"
curl -s $api/artists/$id | jq -c 'del(.albums, .similar) | .about.text = (.about.text // "" | .[:100])'
echo "##CARDS"
curl -s $api/artists/$id | jq -r '.albums[] | [.release_date, .kind, .title, .songs, .editions, .edition, .source, (.also | join("+"))] | @tsv'
echo "##LOG"; grep -c "fewer requests" /tmp/v/log; grep -v "fewer requests" /tmp/v/log
