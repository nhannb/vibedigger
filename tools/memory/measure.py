"""Measures the app's memory on a made-up library of 100,000 songs.

    cargo build --release && python3 tools/memory/measure.py

It needs ffmpeg and about 1 GB in the temporary folder, and takes a minute.
The app gets no outside service except a stand-in for slskd in this script.
"""

import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

APP = Path(__file__).parents[2] / "target/release/vibedigger"
ARTISTS, ALBUMS, SONGS = 1000, 10, 10
SHARED_FILES = 10_000
PORT = 18077
# Albums with a cover: a picture file in the folder of each odd one, and a
# picture inside a song of each even one.
COVERED = 40
LIMITS = {"idle": 30, "24 clients on lists": 50, "scan, search, import and preview": 100}


def song_with_cover(picture: bytes) -> bytes:
    """An MP3 file with an ID3v2.3 front cover."""
    frame = b"\x00image/jpeg\x00\x03\x00" + picture
    tag = b"APIC" + len(frame).to_bytes(4, "big") + bytes(2) + frame
    size = bytes(len(tag) >> shift & 0x7F for shift in (21, 14, 7, 0))
    sound = (b"\xff\xfb\x90\x64" + bytes(413)) * 4
    return b"ID3\x03\x00\x00" + size + tag + sound


def make_library(root: Path) -> None:
    """The rows come first, so that the scan finds nothing new."""
    env = environment(root)
    subprocess.run([APP, "scan"], env=env, check=True, stdout=subprocess.DEVNULL)
    db = sqlite3.connect(root / "data/vibedigger.db")
    artists, albums, tracks, files = [], [], [], []
    for a in range(1, ARTISTS + 1):
        artists.append((a, f"Artist number {a}", f"artist number {a}"))
        for b in range(ALBUMS):
            album = (a - 1) * ALBUMS + b + 1
            title = f"Album {b} of artist {a}"
            albums.append((album, a, title, title.lower(), f"{1980 + b}-05-01"))
            folder = root / f"music/Artist {a}/Album {b}"
            folder.mkdir(parents=True)
            for n in range(1, SONGS + 1):
                track = (album - 1) * SONGS + n
                name = f"Song {n} of a quite usual length"
                file = folder / f"{n:02} {name}.mp3"
                if n == 1 and album <= COVERED and album % 2 == 0:
                    # Large, as the worst that the app holds in memory.
                    picture = b"\xff\xd8\xff" + bytes(4 * 1024 * 1024)
                    file.write_bytes(song_with_cover(picture))
                else:
                    file.write_bytes(b"x")
                tracks.append((track, album, f"Artist number {a}", name, n, 200_000 + n * 1000))
                path = file.relative_to(root / "music").as_posix()
                stat = file.stat()
                files.append((track, path, stat.st_size, stat.st_mtime_ns, 200_000 + n * 1000))
            if album <= COVERED and album % 2 == 1:
                (folder / "folder.jpg").write_bytes(b"\xff\xd8\xff" + bytes(300 * 1024))
    db.executemany("INSERT INTO artist (id, name, name_key) VALUES (?, ?, ?)", artists)
    db.executemany(
        "INSERT INTO album (id, artist_id, title, title_key, kind, release_date)"
        " VALUES (?, ?, ?, ?, 'album', ?)",
        albums,
    )
    db.executemany(
        "INSERT INTO track (id, album_id, artist_credit, title, number, duration_ms)"
        " VALUES (?, ?, ?, ?, ?, ?)",
        tracks,
    )
    db.executemany(
        "INSERT INTO file (track_id, path, size, mtime_ns, duration_ms, format, bitrate, added_at)"
        " VALUES (?, ?, ?, ?, ?, 'mp3', 320, 1)",
        files,
    )
    # The song to download.
    db.execute(
        "INSERT INTO track (id, album_id, artist_credit, title, number, duration_ms)"
        " VALUES (999999, 1, 'Artist number 1', 'Wanted', 99, 200000)"
    )
    # Without a key for fingerprint checks, a download waits for the user unless
    # verification is permissive. No such service is asked here.
    db.execute(
        "INSERT INTO setting (key, value) VALUES"
        " ('preferences', '{\"verification\":\"permissive\"}')"
    )
    db.commit()
    db.close()
    noise = "anoisesrc=d=200:c=white:r=44100:a=0.3"
    command = ["ffmpeg", "-v", "error", "-f", "lavfi", "-i", noise, "-ac", "2"]
    subprocess.run([*command, root / "wanted.flac"], check=True)


def environment(root: Path) -> dict[str, str]:
    kept = {k: v for k, v in os.environ.items() if not k.startswith("VIBEDIGGER_")}
    return kept | {
        # As in the Dockerfile.
        "MALLOC_ARENA_MAX": "2",
        "MALLOC_TRIM_THRESHOLD_": "100000",
        "MALLOC_MMAP_THRESHOLD_": "100000",
        "VIBEDIGGER_LISTEN": f"127.0.0.1:{PORT}",
        "VIBEDIGGER_DATA_DIR": str(root / "data"),
        "VIBEDIGGER_MUSIC_DIR": str(root / "music"),
        "VIBEDIGGER_DOWNLOADS_DIR": str(root / "downloads"),
        "VIBEDIGGER_SLSKD_URL": f"http://127.0.0.1:{PORT + 1}",
        "VIBEDIGGER_SLSKD_API_KEY": "none",
        "VIBEDIGGER_LOG": "error",
        "NO_PROXY": "127.0.0.1",
        "HTTPS_PROXY": "http://127.0.0.1:9",
    }


def sharing(root: Path) -> ThreadingHTTPServer:
    """Finds many files, and delivers the wanted one at once."""
    wanted = root / "wanted.flac"
    size = wanted.stat().st_size
    name = "music\\Artist number 1\\Album\\Wanted.flac"
    responses = []
    for user in range(SHARED_FILES // 100):
        files = [
            {"filename": f"{name[:-5]} {n}.flac" if n else name, "size": size, "length": 200}
            for n in range(100)
        ]
        person = {"username": f"user{user}", "hasFreeUploadSlot": True, "uploadSpeed": 1}
        responses.append(person | {"queueLength": 0, "files": files, "lockedFiles": []})
    found = json.dumps(responses).encode()
    row = {"id": "t", "filename": name, "size": size, "bytesTransferred": size}
    row["state"] = "Completed, Succeeded"

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_args):
            pass

        def answer(self, body: bytes) -> None:
            self.rfile.read(int(self.headers.get("content-length", 0)))
            self.send_response(200)
            self.send_header("content-length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self):
            if self.path.endswith("/responses"):
                self.answer(found)
            elif "/searches/" in self.path:
                self.answer(b'{"isComplete": true}')
            else:
                self.answer(json.dumps(row).encode())

        def do_POST(self):
            if "/transfers/" in self.path:
                (root / "downloads/Album").mkdir(exist_ok=True)
                shutil.copy(wanted, root / "downloads/Album/Wanted.flac")
                self.answer(json.dumps({"enqueued": [row], "failed": []}).encode())
            else:
                self.answer(b"{}")

        do_DELETE = do_GET

    server = ThreadingHTTPServer(("127.0.0.1", PORT + 1), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def ask(path: str, method: str = "GET") -> dict:
    request = urllib.request.Request(f"http://127.0.0.1:{PORT}/api/{path}", method=method)
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(request, timeout=60) as answer:
        body = answer.read()
    return json.loads(body) if body else {}


def wait_for(check, what: str) -> None:
    for _ in range(600):
        try:
            if check():
                return
        except OSError:
            pass
        time.sleep(0.1)
    sys.exit(f"{what} took too long")


def memory(pid: int, field: str) -> float:
    status = Path(f"/proc/{pid}/status").read_text()
    line = next(line for line in status.splitlines() if line.startswith(field))
    return int(line.split()[1]) / 1024


def see_cover(album: int) -> None:
    """Reads it slowly, as over a slow network, so that the app has to hold it."""
    url = f"http://127.0.0.1:{PORT}/api/albums/{album}/cover"
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(url, timeout=120) as answer:
        while answer.read(64 * 1024):
            time.sleep(0.002)


def browse(client: int) -> None:
    for step in range(20):
        page = (client * 7 + step) % 10
        ask(["artists", "albums", "tidy", "library"][step % 4] + f"?page={page}")
        see_cover((client + step) % COVERED + 1)


def main() -> None:
    found = {}
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        for name in ("music", "downloads", "data"):
            (root / name).mkdir()
        make_library(root)
        sharing(root)
        app = subprocess.Popen([APP], env=environment(root))
        reset = Path(f"/proc/{app.pid}/clear_refs")
        try:
            is_scanned = lambda: ask("library")["scan"]["finished_at"]
            wait_for(is_scanned, "the first scan")
            time.sleep(5)
            found["idle"] = memory(app.pid, "VmRSS")

            with ThreadPoolExecutor(24) as clients:
                reset.write_text("5")
                list(clients.map(browse, range(24)))
                found["24 clients on lists"] = memory(app.pid, "VmHWM")

                reset.write_text("5")
                ask("scan", "POST")
                plan = ask("tidy/rename", "POST")["id"]
                download = ask("tracks/999999/search", "POST")["id"]
                list(clients.map(browse, range(24)))
                state = lambda: ask(f"downloads/{download}")["state"]
                wait_for(lambda: state() == "choosing", "the search")
                body = json.dumps({"place": 0}).encode()
                url = f"http://127.0.0.1:{PORT}/api/downloads/{download}/pick"
                pick = urllib.request.Request(url, body, {"content-type": "application/json"})
                opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
                opener.open(pick, timeout=60).close()
                list(clients.map(browse, range(24)))
                wait_for(lambda: state() == "done", "the import")
                is_made = lambda: next(p for p in ask("tidy") if p["id"] == plan)["changes"]
                wait_for(lambda: is_made() >= 100_000, "the preview")
                found["scan, search, import and preview"] = memory(app.pid, "VmHWM")
            time.sleep(5)
            print(f"idle again: {memory(app.pid, 'VmRSS'):.0f} MB")
        finally:
            app.terminate()
            app.wait()
    for state, used in found.items():
        verdict = "ok" if used <= LIMITS[state] else "TOO MUCH"
        print(f"{state}: {used:.0f} MB of {LIMITS[state]} MB, {verdict}")
    if any(used > LIMITS[state] for state, used in found.items()):
        sys.exit(1)


if __name__ == "__main__":
    main()
