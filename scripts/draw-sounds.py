#!/usr/bin/env python3
"""Makes the start and stop sounds in src-tauri/resources. Nothing is sampled: each is sums of sines."""
import math
import struct
import wave
from pathlib import Path

RATE = 44_100
OUT = Path(__file__).resolve().parent.parent / "src-tauri" / "resources"


def bar(t: float, pitch: float) -> float:
    """A struck wooden bar: the note, and two overtones that die away faster."""
    if t < 0:
        return 0.0
    hit = min(t / 0.003, 1.0)
    parts = ((1, 1.0, 9), (3.93, 0.22, 26), (9.6, 0.07, 60))
    return hit * sum(loud * math.exp(-fade * t) * math.sin(math.tau * pitch * n * t) for n, loud, fade in parts)


def drop(t: float, low: float, high: float) -> float:
    """A bubble: a short sine whose pitch glides from low to high."""
    fade = 38
    glide = low * t + (high - low) * (t + (math.exp(-fade * t) - 1) / fade)
    return min(t / 0.002, 1.0) * math.exp(-28 * t) * math.sin(math.tau * glide)


def save(name: str, long: float, sound) -> None:
    count = int(RATE * long)
    tail = int(RATE * 0.03)
    raw = [sound(i / RATE) * min(1.0, (count - i) / tail) for i in range(count)]
    top = max(map(abs, raw))
    with wave.open(str(OUT / name), "wb") as f:
        f.setnchannels(1)
        f.setsampwidth(2)
        f.setframerate(RATE)
        f.writeframes(b"".join(struct.pack("<h", round(v / top * 0.6 * 32767)) for v in raw))


D5, A5 = 587.33, 880.0
save("marimba_start.wav", 0.55, lambda t: bar(t, D5) + bar(t - 0.09, A5))
save("marimba_stop.wav", 0.60, lambda t: bar(t, A5) + bar(t - 0.09, D5))
save("pop_start.wav", 0.18, lambda t: drop(t, 320, 760))
save("pop_stop.wav", 0.18, lambda t: drop(t, 760, 320))
