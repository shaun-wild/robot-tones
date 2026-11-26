"""Tests for the squasher and the fast voices. Run: .venv/bin/python -m pytest -q"""
import os

os.environ.setdefault("OMP_NUM_THREADS", "1")

import numpy as np   # noqa: E402
import pytest        # noqa: E402

import bench         # noqa: E402
import fastones as ft  # noqa: E402
import robotones as rt  # noqa: E402
import room          # noqa: E402
import room_bench    # noqa: E402
import squash        # noqa: E402

ENGLISH = [
    "Hello, my name is home server.",
    "Robot 7 to base: battery 82%, all good.",
    "I think I'm ready. Are you?",
    "The quick brown fox jumps over the lazy dog.",
    "iPhone and NASA said OK!",
    "home-server x=3.5 (test) \"quoted\" it's the robot's",
    "  double  spaces and trailing  ",
    "Line one\nLine two\n\n",
    "a,b;c",
    "Zzyzx qwerty xkcd",
]


@pytest.mark.parametrize("text", ENGLISH)
def test_squash_round_trip_english(text):
    assert squash.unpack(squash.pack(text)) == text
    flag, data = squash.squash(text)
    assert squash.unsquash(flag, data) == text


def test_squash_is_small_for_plain_english():
    text = "Hello, my name is home server."
    flag, data = squash.squash(text)
    assert flag == 1
    assert 8 * len(data) / len(text) <= 3.0


@pytest.mark.parametrize("text", ["Beep boop 🤖🔊 ünïcødé ✓", "🤖", "日本語のテキスト"])
def test_squash_emoji_round_trip(text):
    assert squash.unpack(squash.pack(text)) == text      # pack copes with anything
    flag, data = squash.squash(text)
    assert squash.unsquash(flag, data) == text
    assert len(data) <= len(text.encode("utf-8"))         # never bigger than plain


def test_squash_empty():
    assert squash.unpack(squash.pack("")) == ""
    flag, data = squash.squash("")
    assert (flag, data) == (0, b"")
    assert squash.unsquash(flag, data) == ""


def test_squash_long_text():
    text = ("The robot checked the kitchen lights, then the garage door. "
            "Battery at 64%, temperature 21 degrees. All systems online! ") * 40
    flag, data = squash.squash(text)
    assert flag == 1 and squash.unsquash(flag, data) == text
    assert len(data) < len(text) / 2


def test_squash_random_ascii():
    rng = np.random.default_rng(4)
    for _ in range(30):
        text = "".join(chr(c) for c in rng.integers(9, 127, rng.integers(0, 40)))
        flag, data = squash.squash(text)
        assert squash.unsquash(flag, data) == text


@pytest.mark.parametrize("voice", [v.name for v in ft.VOICES])
@pytest.mark.parametrize("text", ["Hello, my name is home server.", "", "🤖 ok"])
def test_fast_round_trip_from_wav(voice, text, tmp_path):
    path = tmp_path / "m.wav"
    rt.write_wav(path, ft.encode(text, voice, fs=44100), 44100)
    x, fs = rt.read_wav(path)
    r = rt.decode(x, fs)                # the normal listener finds the voice
    assert r["text"] == text, r["error"]
    assert r["voice"] == voice


def test_fast_long_message():
    text = "The quick brown fox jumps over the lazy dog. " * 8   # over 127 bytes
    r = ft.decode(ft.encode(text, "quick"), rt.FS)
    assert r["text"] == text and r["length"] >= 127


def test_fast_under_a_second():
    for v in ft.VOICES:
        limit = {"air": 1.5, "calm": 3.5}.get(v.name, 1.0)   # air and calm are slower on purpose
        assert ft.duration("Hello, my name is home server.", v.name) < limit


def test_air_repair_grows_with_length():
    air = ft.VOICE["air"]
    assert [ft.fec_for(air, n) for n in (2, 8, 20, 24, 32, 60, 200)] == [8, 8, 8, 10, 13, 24, 64]
    assert ft.erase_tries(8) == [2, 4, 6] and ft.erase_tries(2) == []


def test_air_tone_sets_take_turns():
    """Slot k only uses tone set k % 3, and the 3 sets never share a tone."""
    t = ft.VOICE["air"].table
    assert t.shape == (3, 16, 2) and len(set(t.ravel())) == 96
    assert all((t[h] % 3 == h).all() for h in range(3))


def _room_rate(voice, seeds, **kw):
    ok = 0
    for seed in seeds:
        rng = np.random.default_rng(seed)
        text = room_bench.MESSAGES[seed % len(room_bench.MESSAGES)]
        y = room.channel(ft.encode(text, voice, rt.FS), rt.FS, rng, **kw)
        r = ft.decode(y, rt.FS)                      # voice not given: must find it
        assert r["text"] in (None, text)             # never a wrong message
        ok += r["text"] == text
    return ok / len(seeds)


def test_room_breaks_flash():
    """The pretend room is as cruel as a real one: flash mostly fails in it."""
    assert _room_rate("flash", range(12)) < 0.5


def test_air_survives_ordinary_room():
    assert _room_rate("air", range(24)) >= 0.95


def test_air_survives_hard_room():
    assert _room_rate("air", range(100, 112), **room.HARD) >= 0.9


def test_air_erasures_rescue_unclear_bytes():
    """Damage more bytes than plain repair can fix, but make them the least
    clear ones: the retry that treats them as lost reads the message."""
    v = ft.VOICE["air"]
    text = "Hello, my name is home server."
    x = ft.encode(text, "air")
    _, parts = ft.frame_bits(text, "air")
    pos = parts["header"]
    start = int(ft.PAD * rt.FS)
    # blank 5 tones' worth (both bands of slots 3, 5, 7 and 9, first band of 11)
    # plain repair fixes 4 bytes; erasures fix up to 6 lost ones
    for slot in (3, 5, 7, 9, 11):
        a = start + int(round((ft.MARK + ft.MARK_GAP + slot * v.sym) * rt.FS))
        x[a:a + int(v.sym * rt.FS)] = 0
    r = ft.decode(x, rt.FS, "air")
    assert r["text"] == text and pos == 24


def test_fast_noise_speaker_speed():
    rng = np.random.default_rng(9)
    text = "Hello, my name is home server."
    x = ft.encode(text, "quick")
    y = bench.change_speed(bench.small_speaker(x, rt.FS, rng), 1.015)
    y = bench.add_noise(bench.offset(y, rt.FS, rng), 0, rng)
    assert ft.decode(y, rt.FS)["text"] == text


def test_silence_is_not_a_fast_message():
    rng = np.random.default_rng(2)
    assert ft.decode(np.zeros(rt.FS), rt.FS)["text"] is None
    assert ft.decode(rng.normal(0, 0.1, rt.FS), rt.FS)["text"] is None
