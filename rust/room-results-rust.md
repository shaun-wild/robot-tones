# Pretend rooms: Python, Rust and the web page read the same recordings

Made by `tools/room_bench.py`: each trial is exactly `../room_bench.py`'s trial (same seed, message and room), saved as a WAV, then read by Python (`fastones.decode`), Rust (`robot-tones decode`) and the web page's JavaScript. Nobody is told the voice.

| Voice | Room | Trials | Python | Rust | JS | Rust and Python disagree | Rust and JS disagree | wrong text accepted |
|---|---|---|---|---|---|---|---|---|
| air | ordinary room | 300 | 100.0% (300/300) | 100.0% (300/300) | 100.0% (300/300) | 0 | 0 | 0 |
| air | hard room | 300 | 99.3% (298/300) | 99.3% (298/300) | 99.3% (298/300) | 0 | 0 | 0 |
| flash | ordinary room | 300 | 9.0% (27/300) | 8.7% (26/300) | 8.7% (26/300) | 1 | 0 | 0 |
| flash | hard room | 300 | 0.0% (0/300) | 0.0% (0/300) | 0.0% (0/300) | 0 | 0 | 0 |
| quick | ordinary room | 300 | 17.7% (53/300) | 17.7% (53/300) | 17.7% (53/300) | 0 | 0 | 0 |
| quick | hard room | 100 | 2.0% (2/100) | 2.0% (2/100) | 2.0% (2/100) | 0 | 0 | 0 |
| sturdy | ordinary room | 100 | 28.0% (28/100) | 28.0% (28/100) | 28.0% (28/100) | 0 | 0 | 0 |
| sturdy | hard room | 100 | 3.0% (3/100) | 3.0% (3/100) | 3.0% (3/100) | 0 | 0 | 0 |
| zip | ordinary room | 100 | 1.0% (1/100) | 1.0% (1/100) | 1.0% (1/100) | 0 | 0 | 0 |
| zip | hard room | 100 | 0.0% (0/100) | 0.0% (0/100) | 0.0% (0/100) | 0 | 0 | 0 |
| chime | ordinary room | 100 | 22.0% (22/100) | 22.0% (22/100) | - | 0 | - | 0 |
| chime | hard room | 100 | 0.0% (0/100) | 0.0% (0/100) | - | 0 | - | 0 |
| calm | ordinary room | 100 | 100.0% (100/100) | 100.0% (100/100) | 100.0% (100/100) | 0 | 0 | 0 |
| calm | hard room | 100 | 100.0% (100/100) | 100.0% (100/100) | 100.0% (100/100) | 0 | 0 | 0 |

Python's own table (`../room-results.md`, 300 trials): air 100.0% / 99.3%, flash 9.0% / 0.0%, quick 17.7% / 1.0%, sturdy 21.3% / 2.3%, zip 1.7% / 0.0%, chime 19.0% / 0.3%; calm 100% / 100% (150 trials, `../talk-results.md`). The 300-trial rows above match it exactly, except one flash trial (below); the 100-trial rows use its first 100 seeds. The quick ordinary row was 17/100 on the first 100 seeds as well.

The one disagreement (flash, ordinary room) is a recording Python reads and Rust and JS both miss: Rust and JS use the streaming listener, Python searches the whole file for the start whoop in a slightly different way.

The web page has no chime voice. Run on 2026-11-26 on a busy 24-core machine; the 100-trial rows were run with fewer trials to save time.
