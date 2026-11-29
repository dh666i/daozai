"""Companion to the ignored Rust real_browser_download_lifecycle integration test."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import os
import sys
import threading
import time

from playwright.sync_api import sync_playwright

CHUNK = b"Daozai test file\n" * 2048
SIZE = len(CHUNK) * 144


class Files(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path not in ("/daozai-roundtrip.txt", "/daozai-cancel.txt"):
            self.send_error(404)
            return
        offset = int(self.headers.get("Range", "bytes=0-").split("=")[1].split("-")[0])
        self.send_response(206 if offset else 200)
        self.send_header("Content-Type", "text/plain")
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Content-Disposition", 'attachment; filename="' + self.path[1:] + '"')
        self.send_header("Content-Length", str(SIZE - offset))
        self.send_header("ETag", '"daozai-test-file"')
        if offset:
            self.send_header("Content-Range", f"bytes {offset}-{SIZE-1}/{SIZE}")
        self.end_headers()
        try:
            while offset < SIZE:
                block = CHUNK[offset % len(CHUNK):]
                self.wfile.write(block)
                offset += len(block)
                time.sleep(0.06)
        except (ConnectionError, OSError):
            pass

    def log_message(self, *args):
        pass


def main():
    token = sys.stdin.readline().strip()
    temp = Path(sys.argv[1])
    addon = Path(__file__).resolve().parents[1] / "browser-extension"
    server = ThreadingHTTPServer(("127.0.0.1", 0), Files)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with sync_playwright() as p:
        browser = p.chromium.launch_persistent_context(
            temp / "profile", channel="chromium", headless=True, downloads_path=temp / "files",
            executable_path=os.getenv("DAOZAI_CHROMIUM") or p.chromium.executable_path,
            args=[f"--disable-extensions-except={addon}", f"--load-extension={addon}"],
        )
        try:
            worker = (browser.service_workers or [browser.wait_for_event("serviceworker", timeout=15000)])[0]
            page = browser.new_page()
            # The normal browser uses the suggested filename. Playwright's default
            # download interception otherwise uses an opaque GUID as the filename.
            (temp / "files").mkdir(exist_ok=True)
            cdp = browser.new_cdp_session(page)
            cdp.send("Browser.setDownloadBehavior", {"behavior": "allow", "downloadPath": str(temp / "files")})
            page.goto(worker.url.rsplit("/", 1)[0] + "/pair.html")
            page.locator("#token").fill(token)
            page.get_by_role("button", name="连接", exact=True).click()
            page.get_by_text("已连接岛仔", exact=True).wait_for(timeout=10000)
            for name, state in [("daozai-roundtrip.txt", "complete"), ("daozai-cancel.txt", "interrupted")]:
                url = f"http://127.0.0.1:{server.server_port}/{name}"
                item = page.evaluate("([url,filename]) => chrome.downloads.download({url,filename,saveAs:false})", [url, name])
                deadline = time.monotonic() + 40
                while True:
                    meta = page.evaluate("async id => { const [d]=await chrome.downloads.search({id}); return [d.state,d.error,d.danger,d.bytesReceived] }", item)
                    if meta[0] == state:
                        break
                    if time.monotonic() >= deadline:
                        raise TimeoutError(f"{name}: {meta}")
                    time.sleep(0.12)
                print("browser download", name, meta, flush=True)
                if state == "complete":
                    assert (temp / "files" / name).read_bytes() == CHUNK * 144
            time.sleep(2)
        finally:
            browser.close()
            server.shutdown()
            server.server_close()


if __name__ == "__main__":
    main()
