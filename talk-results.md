# Handshake results (pretend rooms)

## Control signals (`control_bench.py --trials 300`)

| Signal | Room | heard right | heard wrong | looked like a message start |
|---|---|---|---|---|
| ack | ordinary room | 100.0% (300/300) | 0 | 0 |
| ack | hard room | 100.0% (300/300) | 0 | 0 |
| nack | ordinary room | 100.0% (300/300) | 0 | 0 |
| nack | hard room | 100.0% (300/300) | 0 | 0 |

| Sound (ordinary room) | false "got it" or "say again" |
|---|---|
| flash | 0 in 100 |
| air | 0 in 100 |
| calm | 0 in 100 |
| quick | 0 in 100 |
| sturdy | 0 in 100 |
| hiss | 0 in 100 |

300 trials per control row, 100 per false-alarm row, run took 452 s.

## Whole conversations (`talk.py --bench 300`)

The sender starts at flash. Every sound, both ways, goes through its own random room.

| Room | delivered | sends | sound time | delivered in | wrong |
|---|---|---|---|---|---|
| ordinary room | 100.0% (300/300) | 1.88 | 2.2 s | air 264, flash 36 | 0 |
| hard room | 100.0% (300/300) | 2.00 | 2.4 s | air 300 | 0 |

300 conversations per room, starting at flash, run took 415 s.

## calm voice (`room_bench.py --trials 150 --voices calm,air`)

| Voice | Hello message | ordinary room | hard room |
|---|---|---|---|
| calm | 2.98 s | 100.0% (150/150) | 100.0% (150/150) |
| air | 1.30 s | 100.0% (150/150) | 98.7% (148/150) |
