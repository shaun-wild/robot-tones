// Drives examples/web/index.html (the WebAssembly page) in headless Chrome with a
// fake microphone. Needs playwright-core and a Playwright Chromium (paths below), and
// the page served over http with ./pkg built (see the page's header comment).
//   node tools/web_check.cjs http://localhost:8765/
const { chromium } = require(process.env.PLAYWRIGHT_CORE || 'playwright-core');
const URL = process.argv[2];
(async () => {
  const exe = process.env.CHROME_PATH || undefined; // default: Playwright's own Chromium
  const b = await chromium.launch({ executablePath: exe, args: ['--autoplay-policy=no-user-gesture-required'] });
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
      return dest.stream;
    };
  });
  await p.goto(URL);
  const log = async () => await p.textContent('#log');
  const waitFor = async (re, ms = 20000) => {
    const t0 = Date.now();
    while (Date.now() - t0 < ms) { const l = await log(); if (re.test(l)) return l; await p.waitForTimeout(100); }
    throw new Error('timed out waiting for ' + re + '\nlog: ' + await log());
  };
  let fails = 0;
  const check = (name, ok) => { if (!ok) fails++; console.log((ok ? 'PASS ' : 'FAIL ') + name); };
  try {
    await p.click('#start');
    await waitFor(/listening at/);
    await p.evaluate(async () => {
      const W = await import('./pkg/robot_tones_wasm.js');
      await W.default();
      window.__W = W;
      __fake.play(W.encode('Hello from the other phone', 'air', __fake.ac.sampleRate));
    });
    await waitFor(/"type":"received","text":"Hello from the other phone"/);
    check('hears a message and says got it', true);
    await p.waitForTimeout(2500);
    await p.fill('#text', 'battery low');
    await p.click('#send');
    await waitFor(/"type":"waiting","voice":"air"/);
    await p.waitForTimeout(800);
    await p.evaluate(() => __fake.play(__W.encodeControl('ack', __fake.ac.sampleRate)));
    await waitFor(/"type":"delivered","voice":"air"/);
    check('sends and is delivered on got it', true);
  } catch (e) {
    fails++;
    console.log('FAIL ' + e.message.split('\n').slice(0, 3).join(' | '));
  }
  check('no page errors', errs.length === 0);
  if (errs.length) console.log(errs.join('\n'));
  await b.close();
  process.exit(fails ? 1 : 0);
})();
