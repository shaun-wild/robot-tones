"""Quick tests. Run: .venv/bin/python -m pytest -q"""
import os

os.environ.setdefault("OMP_NUM_THREADS", "1")

import numpy as np   # noqa: E402
import pytest        # noqa: E402

import bench         # noqa: E402
import robotones as rt  # noqa: E402

MESSAGES = [
    "",
    "A",
    "Hi",
    "AAAAAAAAAAAAAAAAAAAA",
    "aaaaabbbbbbccccccc   ...!!!",
    "Beep boop 🤖🔊 ünïcødé ✓",
    "The quick brown fox jumps over the lazy dog. " * 6,
]


@pytest.mark.parametrize("mode", ["modem", "steady"])
@pytest.mark.parametrize("text", MESSAGES)
def test_round_trip(text, mode, tmp_path):
    path = tmp_path / "m.wav"
    rt.write_wav(path, rt.encode(text, mode))
    x, fs = rt.read_wav(path)
    r = rt.decode(x, fs)
    assert r["text"] == text, r["error"]
    assert r["voice"] == mode


@pytest.mark.parametrize("voice", [v.name for v in rt.VOICES])
def test_every_voice(voice):
    text = "AAAA zz 🤖 every voice"
    r = rt.decode(rt.encode(text, voice, fs=44100), 44100)
    assert r["text"] == text and r["voice"] == voice


@pytest.mark.parametrize("fec", [0, 16])
def test_fec_levels(fec):
    r = rt.decode(rt.encode("fec level test", "b64", fec), rt.FS)
    assert r["text"] == "fec level test" and r["fec"] == fec


def test_base64_symbols_match_standard_alphabet():
    alpha = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
    syms = rt.bytes_to_symbols(b"Hi", 6)
    assert "".join(alpha[s] for s in syms) == "SGk"   # base64 of "Hi" is "SGk="


def test_crc_known_value():
    assert rt.crc16(b"123456789") == 0x29B1


def test_other_sample_rate():
    x = rt.encode("44.1 kHz phone", "b64", fs=44100)
    assert rt.decode(x, 44100)["text"] == "44.1 kHz phone"


def test_noise_offset_speed_speaker():
    rng = np.random.default_rng(7)
    msg = "robots talk in tones"
    for mode in ["modem", "steady"]:
        x = rt.encode(msg, mode)
        y = bench.small_speaker(x, rt.FS, rng)
        y = bench.change_speed(y, 1.015)
        y = bench.add_noise(bench.offset(y, rt.FS, rng), -10, rng)
        assert rt.decode(y, rt.FS)["text"] == msg


def test_corrupted_message_is_rejected_not_garbled():
    v = rt.get_voice("steady")
    x = rt.encode("do not lie to me", "steady", fec=0)
    start = int((rt.PAD + rt.CHIRP + rt.CHIRP_GAP + (rt.header_syms(v) + 3) * v.sym) * rt.FS)
    x[start:start + int(0.12 * rt.FS)] = 0       # wipe out three tones
    r = rt.decode(x, rt.FS)
    assert r["text"] is None


def test_silence_finds_nothing():
    rng = np.random.default_rng(1)
    r = rt.decode(rng.normal(0, 0.1, rt.FS * 2), rt.FS)
    assert r["text"] is None
