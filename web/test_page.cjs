// Optional: drive the Talk page in headless Chrome. Needs playwright-core and a
// Playwright Chromium on this machine (paths below). Run: node test_page.cjs [url]
// Drive the Talk page in headless Chrome with a fake microphone that plays
// scripted replies, to check the page's handshake logic end to end.
const { chromium } = require(process.env.PLAYWRIGHT_CORE || 'playwright-core');
const URL = process.argv[2] || 'file://' + require('path').resolve(__dirname, 'index.html');
(async () => {
  const exe = process.env.CHROME_PATH || undefined; // default: Playwright's own Chromium
  const b = await chromium.launch({ executablePath: exe, args: ['--autoplay-policy=no-user-gesture-required', '--ignore-certificate-errors'] });
  const p = await b.newPage();
  const errs = [];
  p.on('pageerror', e => errs.push('pageerror ' + e.message));
  p.on('console', m => { if (m.type() === 'error') errs.push('console ' + m.text()); });
  await p.addInitScript(() => {
    navigator.mediaDevices.getUserMedia = async () => {
      const ac = new AudioContext(), dest = ac.createMediaStreamDestination();
      window.__fake = { ac, play(x) {
        const bf = ac.createBuffer(1, x.length, ac.sampleRate); bf.getChannelData(0).set(x);
        const s = ac.createBufferSource(); s.buffer = bf; s.connect(dest); s.start();
      } };
      // loop: the page's own beeps also reach its microphone, with an echo
      const start = AudioBufferSourceNode.prototype.start;
      AudioBufferSourceNode.prototype.start = function (...a) {
        if (window.__fake.loop && this.context !== ac && this.buffer) {
          const x = this.buffer.getChannelData(0), n = x.length + Math.round(0.4 * ac.sampleRate);
          const y = new Float32Array(n), d = Math.round(0.03 * ac.sampleRate);
          for (let i = 0; i < x.length; i++) { y[i] += x[i]; for (let k = 1; k < 12; k++) if (i + k * d < n) y[i + k * d] += x[i] * Math.pow(0.75, k); }
          const delay = (a[0] ? a[0] - this.context.currentTime : 0) + 0.05;
          setTimeout(() => window.__fake.play(y), Math.max(0, delay * 1000));
        }
        return start.apply(this, a);
      };
      return dest.stream;
    };
  });
  await p.goto(URL);
  const log = async () => (await p.textContent('#msgs')).replace(/\s+/g, ' ');
  const waitFor = async (re, ms = 15000) => {
    const t0 = Date.now();
    while (Date.now() - t0 < ms) { const l = await log(); if (re.test(l)) return l; await p.waitForTimeout(100); }
    throw new Error('timed out waiting for ' + re + '\nlog: ' + await log());
  };
  let fails = 0;
  const check = (name, ok, detail) => { if (!ok) fails++; console.log((ok ? 'PASS ' : 'FAIL ') + name + (detail ? '  ' + detail : '')); };
  try {
    await p.click('#listen');
    await p.waitForFunction(() => !!window.__fake);
    await p.click('input[value=flash]', { force: true });
    // 1. send; the other robot says "say again, slower", then "got it"
    await p.click('#beep');
    await waitFor(/sent in flash · waiting/);
    await p.waitForTimeout(900);
    await p.evaluate(() => __fake.play(RobotCodec.encodeControl('nack', __fake.ac.sampleRate)));
    await waitFor(/sent in air · waiting/);
    await p.waitForTimeout(900);
    await p.evaluate(() => __fake.play(RobotCodec.encodeControl('ack', __fake.ac.sampleRate)));
    let l = await waitFor(/delivered in air/);
    check('nack steps flash -> air, ack delivers', /delivered in air · tried flash → air/.test(l), l.slice(0, 160));
    // 2. a message arrives: shown, and answered with "got it"
    await p.waitForTimeout(800);
    await p.evaluate(() => __fake.play(RobotCodec.encode('Hi from the other robot', __fake.ac.sampleRate, 'air')));
    l = await waitFor(/Hi from the other robot/);
    check('incoming message shown with voice', /Hi from the other robot\S* ?\d\d:\d\d:\d\d · arrived in air/.test(l), l.slice(0, 120));
    // 3. same message again (our "got it" was lost): not shown twice
    await p.waitForTimeout(1500);
    await p.evaluate(() => __fake.play(RobotCodec.encode('Hi from the other robot', __fake.ac.sampleRate, 'air')));
    l = await waitFor(/heard 2 times/);
    check('repeat is merged, not shown twice', (l.match(/Hi from the other robot/g) || []).length === 1);
    // 4. a start whoop with a broken body: "say again, slower"
    await p.waitForTimeout(1500);
    await p.evaluate(() => {
      const x = RobotCodec.encode('This one gets broken on the way', __fake.ac.sampleRate, 'air');
      const cut = Math.round(0.2 * __fake.ac.sampleRate);
      for (let i = cut; i < x.length; i++) x[i] = 0.5 * (Math.random() - 0.5);
      __fake.play(x);
    });
    l = await waitFor(/couldn't read it/);
    check('broken message answered with say again', /asked “say again, slower”/.test(l));
    // 5. nobody answers: one retry in the same voice, then failed
    await p.waitForTimeout(1500);
    await p.click('input[value=air]', { force: true });
    await p.fill('#msg', 'Anyone there?');
    await p.click('#beep');
    l = await waitFor(/failed: no answer/, 20000);
    check('silence: retry once, then give up', /failed: no answer · tried air → air/.test(l));
    // 6. hearing itself: own beeps (and echo) reach the mic; no self "got it", no self message
    await p.evaluate(() => { __fake.loop = true; });
    await p.fill('#msg', 'Can I hear myself?');
    await p.waitForTimeout(500);
    await p.click('#beep');
    l = await waitFor(/Can I hear myself\?\S* ?\d\d:\d\d:\d\d · failed/, 20000);
    check('own beeps ignored', /failed: no answer/.test(l) && (l.match(/Can I hear myself/g) || []).length === 1 && !/Them\(heard the start, but couldn't read it\)\S* ?\d\d:\d\d:\d\d · [^·]+· asked “say again, slower”You.?Can I hear/.test(l), l.slice(0, 140));
    // 7. own reply ignored too: a message arrives, we answer "got it" and hear our own answer
    await p.waitForTimeout(1000);
    await p.evaluate(() => __fake.play(RobotCodec.encode('Second message', __fake.ac.sampleRate, 'air')));
    await waitFor(/Second message/);
    await p.waitForTimeout(4000);
    l = await log();
    check('own "got it" not taken as anything', l.indexOf('Second message') < 40 && (l.match(/Them/g) || []).length === 3, l.slice(0, 140));
  } catch (e) { fails++; console.log('FAIL ' + e.message); }
  check('no page errors', errs.length === 0, errs.join(' | '));
  await b.close();
  console.log(fails ? fails + ' FAILED' : 'all passed');
  process.exit(fails ? 1 : 0);
})();
