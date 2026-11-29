"""Run by the ignored Rust mobile_webkit_transfers_files_both_ways test."""
from pathlib import Path
import sys

from playwright.sync_api import sync_playwright


def main():
    url = sys.stdin.readline().strip()
    folder = Path(sys.argv[1])
    image = Path(__file__).resolve().parents[1] / "assets" / "daozai-logo.png"
    with sync_playwright() as p:
        browser = p.webkit.launch(headless=True)
        try:
            phone = browser.new_context(**p.devices["iPhone 13"], accept_downloads=True)
            page = phone.new_page()
            page.set_default_timeout(10000)
            page.goto(url, wait_until="domcontentloaded")
            assert page.evaluate("document.documentElement.scrollWidth <= window.innerWidth")
            with page.expect_download() as waiting:
                page.get_by_role("link", name="岛仔 示例.txt").click()
            download = waiting.value
            assert download.suggested_filename == "岛仔 示例.txt", repr(download.suggested_filename)
            download.save_as(folder / "received.txt")
            assert (folder / "received.txt").read_bytes() == b"desktop to phone"
            page.locator('input[type="file"]').set_input_files({
                "name": "手机 示例.png", "mimeType": "image/png", "buffer": image.read_bytes()
            })
            page.get_by_role("button", name="发送文件").click()
            page.get_by_text("已送达电脑，共 1 个文件", exact=True).wait_for()
        finally:
            browser.close()


if __name__ == "__main__":
    main()
