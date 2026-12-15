"""Hardware test. Only the test window is captured, with both audio inputs off."""
import pathlib
import subprocess
import sys
import tempfile
import threading
import time

import numpy as np


def record(path, hdr):
    cmd = [sys.argv[1], "--output", str(path)] + ([] if hdr else ["--sdr"])
    with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                          encoding="utf-8", creationflags=subprocess.CREATE_NO_WINDOW) as p:
        timer = threading.Timer(30, p.kill)
        timer.start()
        try:
            mode = p.stdout.readline().split()
            assert mode[0:1] == ["MODE"] and mode[4] == ("HDR" if hdr else "MAPPED"), mode
            assert p.stdout.readline().strip() == "READY"
            time.sleep(1)
            p.stdin.write("pause\n")
            p.stdin.flush()
            assert p.stdout.readline().strip() == "PAUSED"
            time.sleep(0.5)
            if hdr:
                p.stdin.write("resume\n")
                p.stdin.flush()
                assert p.stdout.readline().strip() == "RESUMED"
                time.sleep(1)
                p.stdin.write("stop\n")
                p.stdin.flush()
            else:
                p.stdin.close()  # Parent exited while paused.
            stats = p.stdout.readline().split()
            assert stats[0:1] == ["STATS"], stats
            assert p.stdout.readline().strip() == "DONE" and p.wait() == 0
        finally:
            if p.poll() is None:
                p.kill()
            timer.cancel()
    duration = int(stats[2]) / 10_000_000
    assert abs(duration - (2 if hdr else 1)) < 0.4, duration
    return int(stats[1]), duration


def verify(path, hdr):
    frames, duration = record(path, hdr)
    raw = subprocess.run([
        "ffmpeg", "-hide_banner", "-i", str(path), "-an", "-vf", "crop=768:160:100:100",
        "-fps_mode", "passthrough", "-enc_time_base", "1:1000000", "-pix_fmt",
        "yuv420p10le" if hdr else "yuv420p", "-f", "rawvideo", "-"
    ], capture_output=True, timeout=60, check=True)
    assert (b"bt2020nc/bt2020/smpte2084" if hdr else b"bt709") in raw.stderr, raw.stderr
    y = np.frombuffer(raw.stdout, np.uint16 if hdr else np.uint8).reshape(frames, 240, 768)
    levels = np.median(y[:, 32, 32::64], axis=0)
    if hdr:
        n = np.maximum(0, (levels - 64) / 876) ** (32 / 2523)
        nits = 10000 * (np.maximum(0, n - 3424/4096) / (2413/128 - 2392/128*n)) ** (16384/2610)
        np.testing.assert_allclose(nits, [0, 8, 40, 80, 160, 240, 320, 480, 640, 800, 1000, 2000],
                                   rtol=0.04, atol=0.5)
        print("PQ luminance (nits)", nits.round(1))
    else:
        assert levels[0] < 20 and levels[2] < levels[3] < levels[5] < levels[-1] <= 236, levels
        print("SDR luma", levels)
    bits = y[:, 132, 32::64]
    threshold = (int(bits.min()) + int(bits.max())) / 2
    counters = np.sum((bits > threshold) * 2 ** np.arange(12), axis=1)
    changes = 1 + np.count_nonzero(np.diff(counters))
    assert changes >= 10
    print(path.name, frames, "frames,", round(changes / duration, 1), "distinct frames/sec")


with tempfile.TemporaryDirectory() as tmp:
    for is_hdr in (True, False):
        verify(pathlib.Path(tmp) / ("hdr.mp4" if is_hdr else "sdr.mp4"), is_hdr)
