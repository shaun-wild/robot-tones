"""Tests for the handshake: control signals and the two-robot conversation."""
import numpy as np
import pytest

import fastones as ft
import robotones as rt
import room
import talk

FS = 48000


@pytest.mark.parametrize("kind", ["ack", "nack"])
def test_control_clean(kind):
    found = ft.find_controls(ft.encode_control(kind), FS)
    assert [f["kind"] for f in found] == [kind]
    assert found[0]["score"] > 0.6


@pytest.mark.parametrize("kind", ["ack", "nack"])
@pytest.mark.parametrize("hard", [False, True])
def test_control_through_rooms(kind, hard):
    kw = room.HARD if hard else room.ORDINARY
    for seed in range(6):
        y = room.channel(ft.encode_control(kind), FS, np.random.default_rng(seed), **kw)
        assert [f["kind"] for f in ft.find_controls(y, FS)] == [kind], seed


def test_control_is_not_a_message():
    for kind in ft.CONTROLS:
        x = ft.encode_control(kind)
        assert ft.decode(x, FS)["text"] is None
        assert talk.start_heard(x, FS) < talk.START_HEARD


@pytest.mark.parametrize("voice", ["flash", "air", "calm", "quick"])
def test_message_is_not_a_control(voice):
    y = room.channel(ft.encode("Hello, my name is home server.", voice), FS, np.random.default_rng(3))
    assert ft.find_controls(y, FS) == []
    assert talk.start_heard(y, FS) >= talk.START_HEARD


def test_control_cli(tmp_path):
    f = str(tmp_path / "ack.wav")
    assert rt.main(["control", "ack", "-o", f]) == 0
    x, fs = rt.read_wav(f)
    assert ft.decode_control(x, fs)["kind"] == "ack"


def test_calm_reads_back():
    text = "Robot 7 to base: battery 82%, all good."
    r = ft.decode(ft.encode(text, "calm"), FS)
    assert r["text"] == text and r["voice"] == "calm"
    assert ft.fec_for(ft.VOICE["calm"], 2) == 12


def test_ladder():
    assert talk.ladder_from("flash") == ["flash", "air", "calm"]
    assert talk.ladder_from("air") == ["air", "calm"]
    assert talk.ladder_from("quick") == ["quick", "air", "calm"]


def test_conversation_steps_down_in_hard_room():
    """The key test: start at flash in a hard room. The listener can't read
    flash, says 'say again, slower', the sender steps down, 'got it' comes
    back and the message is delivered."""
    text = "Hello, my name is home server."
    r = talk.converse(text, np.random.default_rng(1), room.HARD, start="flash")
    assert r["delivered"]
    assert r["log"][0] == {**r["log"][0], "voice": "flash", "listener": "nack", "sender_heard": "nack"}
    assert r["voices"][:2] == ["flash", "air"]
    assert r["log"][-1]["listener"] == "ack" and r["log"][-1]["sender_heard"] == "ack"
    assert r["heard"][-1] == text


def test_conversation_gives_up_on_silence():
    """Nobody hears anything: one retry in the same voice, then give up."""
    far = dict(room.HARD, snr_db=-45.0)
    r = talk.converse("ok", np.random.default_rng(2), far, start="air")
    assert not r["delivered"]
    assert r["voices"] == ["air", "air"]
    assert [s["sender_heard"] for s in r["log"]] == ["silence", "silence"]


def test_digital_silence_after_sound_is_not_a_control():
    """Regression (found by the Rust port): the web listener once heard a "say
    again, slower" in the digital silence after a message, because its running-sum
    window energy read as exactly 0 there. Python sums each window directly; keep
    it that way."""
    fs = 44100
    x = np.concatenate([ft.encode_control("ack", fs), ft.encode("ok", "flash", fs), np.zeros(fs)])
    assert [f["kind"] for f in ft.find_controls(x, fs)] == ["ack"]
    q = ft.encode("Robot 7 to base: battery 82%, all good.", "quick", 48000)
    assert ft.find_controls(np.concatenate([q, np.zeros(48000)]), 48000) == []
    assert ft.find_controls(q, 48000) == []
