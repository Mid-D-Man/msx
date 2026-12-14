#!/usr/bin/env python3
# scripts/lab/headless.py
# ============================================================================
# NOTICE: Full documentation for this file lives in docs/guide/browser.md,
# section "The device lab"
# ============================================================================
"""Runs the device lab in headless Firefox and fails when a test fails.

usage: headless.py <staged lab dir> [report file]

The directory is what scripts/lab/stage.sh makes. Needs `pip install selenium`
and Firefox with geckodriver. MSX_FIREFOX and MSX_GECKODRIVER name the two
programs when they are not on the PATH. Firefox on Linux has no WebGPU, so the
WebGPU rows are skipped and everything else (wasm, canvas, SVG, the custom
element, the binary roundtrip of every example) runs for real.
"""
import functools
import http.server
import os
import socketserver
import sys
import threading
import time

from selenium import webdriver
from selenium.webdriver.common.by import By
from selenium.webdriver.firefox.options import Options
from selenium.webdriver.firefox.service import Service


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args, **kwargs):
        pass


def main() -> int:
    root = sys.argv[1]
    report_path = sys.argv[2] if len(sys.argv) > 2 else None
    server = socketserver.TCPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=root))
    port = server.server_address[1]
    threading.Thread(target=server.serve_forever, daemon=True).start()

    options = Options()
    options.add_argument("-headless")
    if os.environ.get("MSX_FIREFOX"):
        options.binary_location = os.environ["MSX_FIREFOX"]
    service = Service(os.environ["MSX_GECKODRIVER"]) if os.environ.get("MSX_GECKODRIVER") else Service()
    driver = webdriver.Firefox(options=options, service=service)
    failed = 0
    try:
        driver.set_window_size(480, 900)
        driver.get(f"http://127.0.0.1:{port}/lab/index.html")
        time.sleep(2)
        driver.find_element(By.ID, "run").click()
        deadline = time.time() + 300
        summary = ""
        while time.time() < deadline:
            summary = driver.find_element(By.ID, "summary").text
            if "passed" in summary:
                break
            time.sleep(1)
        else:
            print("the lab did not finish in 300 s")
            return 1
        print(summary)
        for row in driver.find_elements(By.CSS_SELECTOR, "#results > div"):
            status = row.get_attribute("class")
            if status in ("fail", "warn"):
                print(status.upper(), row.text.replace("\n", " | ")[:500])
            if status == "fail":
                failed += 1
        if report_path:
            driver.execute_script("document.getElementById('copy').disabled = false")
            text = driver.execute_script(
                "return [document.getElementById('summary').innerText, document.getElementById('env').innerText, "
                "...[...document.querySelectorAll('#results > div')].map(r => r.innerText.replace(/\\n/g, ' | '))].join('\\n')"
            )
            with open(report_path, "w", encoding="utf-8") as f:
                f.write(text)
        if "0 failed" not in summary:
            failed += 1
    finally:
        driver.quit()
        server.shutdown()
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
