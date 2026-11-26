# Whole conversations, Rust listening (`tools/talk_bench.py --trials 300`)

Python's `talk.converse` with the same messages, seeds and pretend rooms as `../talk.py --bench 300`,
but both robots listen with the Rust command line. The sender starts at flash.

| Room | delivered | sends | sound time | delivered in | wrong |
|---|---|---|---|---|---|
| ordinary room | 100.0% (300/300) | 1.88 | 2.2 s | air 264, flash 36 | 0 |
| hard room | 100.0% (300/300) | 2.00 | 2.4 s | air 300 | 0 |

Python listening (`../talk-results.md`), for comparison:

| Room | delivered | sends | sound time | delivered in | wrong |
|---|---|---|---|---|---|
| ordinary room | 100.0% (300/300) | 1.88 | 2.2 s | air 264, flash 36 | 0 |
| hard room | 100.0% (300/300) | 2.00 | 2.4 s | air 300 | 0 |

Rust listening took 125 s for 600 conversations on 6 cores; Python listening took 415 s on 20.
