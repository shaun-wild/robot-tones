/* Robot Tones codec: the "fast voice" protocol from ../fastones.py and
 * ../squash.py, in plain JavaScript that runs in node and in the browser.
 *
 *   squash(text) -> {flag, data}        unsquash(flag, data) -> text
 *   encode(text, fs, voice) -> Float32Array of samples
 *   new Listener(fs, {voice, onMessage}).push(samples)   streaming decoder
 *   decodeSamples(samples, fs, voice) -> [results]        whole recording
 *   readWav(bytes) -> {fs, x}           writeWav(x, fs) -> Uint8Array
 *
 * The Python files are the spec. Function names follow them where they can.
 */
(function (root, factory) {
  var T = typeof SQUASH_TABLES !== "undefined" ? SQUASH_TABLES
    : (typeof require === "function" ? require("./tables.json") : null);
  var api = factory(T);
  if (typeof module === "object" && module.exports) module.exports = api;
  else root.RobotCodec = api;
})(typeof globalThis !== "undefined" ? globalThis : this, function (T) {
  "use strict";
  if (!T) throw new Error("squash tables missing");

  // ------------------------------------------------------------ helpers

  /** Python's round(): halves go to the even neighbour. */
  function pyRound(x) {
    var f = Math.floor(x), d = x - f;
    if (d > 0.5) return f + 1;
    if (d < 0.5) return f;
    return f % 2 === 0 ? f : f + 1;
  }

  function utf8(text) { return new TextEncoder().encode(text); }

  function fromUtf8(bytes) {
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  }

  function cumOf(freq) {
    var c = new Array(freq.length + 1);
    c[0] = 0;
    for (var i = 0; i < freq.length; i++) c[i + 1] = c[i] + freq[i];
    return c;
  }

  // ------------------------------------------------------------ squash

  var TOTAL = T.TOTAL;
  var WORDS = T.WORDS;
  var WORD_ID = new Map();
  WORDS.forEach(function (w, i) { WORD_ID.set(w, i); });
  var PUNCT = T.PUNCT;
  var PUNCT_ID = new Map();
  PUNCT.forEach(function (p, i) { PUNCT_ID.set(p, i); });
  var STOPS = T.STOPS, SPACE_AFTER = T.SPACE_AFTER, LETTERS = T.LETTERS;
  var L_END = LETTERS.length;
  var TK = T.TOKENS;
  var END = TK.END, SPELL = TK.SPELL, NUMBER = TK.NUMBER, CHAR = TK.CHAR,
    SPACE = TK.SPACE, GLUE = TK.GLUE, P0 = TK.P0, W0 = TK.W0;
  var MAIN = { begin: cumOf(T.MAIN.begin), stop: cumOf(T.MAIN.stop), mid: cumOf(T.MAIN.mid) };
  var CASE = { start: cumOf(T.CASE.start), mid: cumOf(T.CASE.mid) };
  var AS_IS = 0, CAP = 1, UPPER = 2, MIXED = 3;
  var UPBIT = cumOf(T.UPBIT);
  var SPELLT = T.SPELLT.map(cumOf);
  var DIGIT1 = cumOf(T.DIGIT1), DIGITN = cumOf(T.DIGITN);
  var CHAR_CLASS = cumOf(T.CHAR_CLASS), CHAR_BITS = T.CHAR_BITS;
  var UNIFORM = {};
  Object.keys(T.UNIFORM).forEach(function (k) { UNIFORM[k] = cumOf(T.UNIFORM[k]); });

  // 32-bit arithmetic coder. Products stay below 2**53, so plain numbers
  // are exact; no bit operators (they would cut to 32-bit signed).
  var FULL = Math.pow(2, T.BITS) - 1, HALF = Math.pow(2, T.BITS - 1),
    QUARTER = Math.pow(2, T.BITS - 2);

  function Enc() { this.low = 0; this.high = FULL; this.pending = 0; this.out = []; }
  Enc.prototype._bit = function (b) {
    this.out.push(b);
    for (var i = 0; i < this.pending; i++) this.out.push(1 - b);
    this.pending = 0;
  };
  Enc.prototype.put = function (cum, sym) {
    var lo = cum[sym], hi = cum[sym + 1];
    if (!(hi > lo)) throw new Error("symbol has no room in this table");
    var r = this.high - this.low + 1;
    this.high = this.low + Math.floor(r * hi / TOTAL) - 1;
    this.low = this.low + Math.floor(r * lo / TOTAL);
    for (;;) {
      if (this.high < HALF) this._bit(0);
      else if (this.low >= HALF) { this._bit(1); this.low -= HALF; this.high -= HALF; }
      else if (this.low >= QUARTER && this.high < 3 * QUARTER) {
        this.pending += 1; this.low -= QUARTER; this.high -= QUARTER;
      } else break;
      this.low = 2 * this.low; this.high = 2 * this.high + 1;
    }
  };
  Enc.prototype.bits = function (value, n) {
    while (n > 0) {
      var k = Math.min(8, n);
      n -= k;
      this.put(UNIFORM[k], Math.floor(value / Math.pow(2, n)) % Math.pow(2, k));
    }
  };
  Enc.prototype.finish = function () {
    this.pending += 1;
    this._bit(this.low < QUARTER ? 0 : 1);
    var out = this.out;
    while (out.length && out[out.length - 1] === 0) out.pop();
    while (out.length % 8) out.push(0);
    var bytes = new Uint8Array(out.length / 8);
    for (var i = 0; i < bytes.length; i++) {
      var v = 0;
      for (var j = 0; j < 8; j++) v = (v << 1) | out[8 * i + j];
      bytes[i] = v;
    }
    return bytes;
  };

  function Dec(data) {
    this.bitsIn = [];
    for (var i = 0; i < data.length; i++)
      for (var j = 7; j >= 0; j--) this.bitsIn.push((data[i] >> j) & 1);
    this.pos = 0; this.low = 0; this.high = FULL; this.value = 0;
    for (var k = 0; k < T.BITS; k++) this.value = 2 * this.value + this._next();
  }
  Dec.prototype._next = function () {
    var b = this.pos < this.bitsIn.length ? this.bitsIn[this.pos] : 0;
    this.pos += 1;
    return b;
  };
  Dec.prototype.get = function (cum) {
    var r = this.high - this.low + 1;
    var a = (this.value - this.low + 1) * TOTAL - 1;
    var target = Math.floor(a / r);            // then make it exact
    while (target * r > a) target--;
    while ((target + 1) * r <= a) target++;
    var loI = 0, hiI = cum.length - 1;
    while (hiI - loI > 1) {
      var mid = (loI + hiI) >> 1;
      if (cum[mid] <= target) loI = mid; else hiI = mid;
    }
    var sym = loI, lo = cum[sym], hi = cum[sym + 1];
    this.high = this.low + Math.floor(r * hi / TOTAL) - 1;
    this.low = this.low + Math.floor(r * lo / TOTAL);
    for (;;) {
      if (this.high < HALF) { /* nothing */ }
      else if (this.low >= HALF) { this.low -= HALF; this.high -= HALF; this.value -= HALF; }
      else if (this.low >= QUARTER && this.high < 3 * QUARTER) {
        this.low -= QUARTER; this.high -= QUARTER; this.value -= QUARTER;
      } else break;
      this.low = 2 * this.low; this.high = 2 * this.high + 1;
      this.value = 2 * this.value + this._next();
    }
    return sym;
  };
  Dec.prototype.bits = function (n) {
    var v = 0;
    while (n > 0) {
      var k = Math.min(8, n);
      n -= k;
      v = v * Math.pow(2, k) + this.get(UNIFORM[k]);
    }
    return v;
  };
  Dec.prototype.overrun = function () { return this.pos > this.bitsIn.length + 2 * T.BITS; };

  function isAlpha(ch) { return ch.length === 1 && /[A-Za-z]/.test(ch); }
  function isDigit(ch) { return ch.length === 1 && ch >= "0" && ch <= "9"; }

  /** Split text into [kind, value, spacesBefore] pieces, like squash._pieces. */
  function pieces(text) {
    var cs = Array.from(text), out = [], i = 0, n = cs.length, spaces = 0;
    while (i < n) {
      var ch = cs[i];
      if (ch === " ") { spaces += 1; i += 1; continue; }
      var j = i;
      if (isAlpha(ch)) {
        while (j < n && (isAlpha(cs[j]) || cs[j] === "'")) j++;
        while (cs[j - 1] === "'") j--;
        out.push(["w", cs.slice(i, j).join(""), spaces]);
      } else if (isDigit(ch)) {
        while (j < n && isDigit(cs[j])) j++;
        out.push(["n", cs.slice(i, j).join(""), spaces]);
      } else {
        j = i + 1;
        out.push([PUNCT_ID.has(ch) ? "p" : "c", ch, spaces]);
      }
      spaces = 0;
      i = j;
    }
    if (spaces) out.push(["e", "", spaces]);
    return out;
  }

  function applyCase(stored, c) {
    if (c === AS_IS) return stored === "i" ? "I" : stored;
    if (c === CAP) return stored.slice(0, 1).toUpperCase() + stored.slice(1);
    return stored.toUpperCase();
  }

  function putCase(enc, word, stored, start) {
    var table = CASE[start ? "start" : "mid"];
    var options = [AS_IS, CAP, UPPER].filter(function (c) { return applyCase(stored, c) === word; });
    if (options.length) {
      var best = options[0];
      options.forEach(function (c) {       // first one wins a tie, like max()
        if (table[c + 1] - table[c] > table[best + 1] - table[best]) best = c;
      });
      enc.put(table, best);
      return false;
    }
    enc.put(table, MIXED);
    return true;
  }

  function putUpbits(enc, word) {
    for (var i = 0; i < word.length; i++) {
      var ch = word[i];
      enc.put(UPBIT, ch !== ch.toLowerCase() ? 1 : 0);
    }
  }

  function getCase(dec, stored, start) {
    var c = dec.get(CASE[start ? "start" : "mid"]);
    if (c !== MIXED) return applyCase(stored, c);
    var s = "";
    for (var i = 0; i < stored.length; i++) s += dec.get(UPBIT) ? stored[i].toUpperCase() : stored[i];
    return s;
  }

  function pack(text) {
    var enc = new Enc(), prev = "o", ctx = "begin";
    var ps = pieces(text);
    for (var p = 0; p < ps.length; p++) {
      var kind = ps[p][0], val = ps[p][1], spaces = ps[p][2];
      var wordLike = kind === "w" || kind === "n";
      var auto = wordLike && (prev === "w" || prev === "a");
      var need = spaces - (auto ? 1 : 0);
      if (need < 0) { enc.put(MAIN[ctx], GLUE); need = 0; }
      for (var s = 0; s < need; s++) enc.put(MAIN[ctx], SPACE);
      if (kind === "e") break;
      var start = ctx !== "mid";
      if (kind === "w") {
        var low = val.toLowerCase();
        if (WORD_ID.has(low)) {
          enc.put(MAIN[ctx], W0 + WORD_ID.get(low));
          if (putCase(enc, val, low, start)) putUpbits(enc, val);
        } else {
          enc.put(MAIN[ctx], SPELL);
          var mixed = putCase(enc, val, low, start);
          var prevL = L_END;
          for (var c = 0; c < low.length; c++) {
            var li = LETTERS.indexOf(low[c]);
            enc.put(SPELLT[prevL], li);
            prevL = li;
          }
          enc.put(SPELLT[prevL], L_END);
          if (mixed) putUpbits(enc, val);
        }
        prev = "w"; ctx = "mid";
      } else if (kind === "n") {
        enc.put(MAIN[ctx], NUMBER);
        enc.put(DIGIT1, +val[0]);
        for (var d = 1; d < val.length; d++) enc.put(DIGITN, +val[d]);
        enc.put(DIGITN, 10);
        prev = "w"; ctx = "mid";
      } else if (kind === "p") {
        enc.put(MAIN[ctx], P0 + PUNCT_ID.get(val));
        prev = SPACE_AFTER.indexOf(val) >= 0 ? "a" : "o";
        if (STOPS.indexOf(val) >= 0 || val === "\n") ctx = "stop";
        else if (ctx === "begin" && "\"'(".indexOf(val) >= 0) { /* stay */ }
        else ctx = "mid";
      } else {
        enc.put(MAIN[ctx], CHAR);
        var cp = val.codePointAt(0);
        var cls = 0;
        while (cp >= Math.pow(2, CHAR_BITS[cls])) cls++;
        enc.put(CHAR_CLASS, cls);
        enc.bits(cp, CHAR_BITS[cls]);
        prev = "o"; ctx = "mid";
      }
    }
    enc.put(MAIN[ctx], END);
    return enc.finish();
  }

  function unpack(data, maxChars) {
    maxChars = maxChars || 20000;
    var dec = new Dec(data), out = [], prev = "o", ctx = "begin";
    for (;;) {
      if (dec.overrun() || out.length > maxChars) throw new Error("not squashed text");
      var tok = dec.get(MAIN[ctx]);
      if (tok === END) break;
      if (tok === GLUE) { prev = "o"; continue; }
      if (tok === SPACE) { out.push(" "); continue; }
      var start = ctx !== "mid";
      if (tok >= W0 || tok === SPELL || tok === NUMBER) {
        if (prev === "w" || prev === "a") out.push(" ");
        if (tok >= W0) out.push(getCase(dec, WORDS[tok - W0], start));
        else if (tok === SPELL) {
          var cs = dec.get(CASE[start ? "start" : "mid"]);
          var letters = [], prevL = L_END;
          for (;;) {
            var i = dec.get(SPELLT[prevL]);
            if (i === L_END) break;
            letters.push(LETTERS[i]);
            prevL = i;
            if (dec.overrun() || letters.length > maxChars) throw new Error("not squashed text");
          }
          var low = letters.join("");
          if (cs === MIXED) {
            var s = "";
            for (var k = 0; k < low.length; k++) s += dec.get(UPBIT) ? low[k].toUpperCase() : low[k];
            out.push(s);
          } else out.push(applyCase(low, cs));
        } else {
          var digits = [String(dec.get(DIGIT1))];
          for (;;) {
            var d = dec.get(DIGITN);
            if (d === 10) break;
            digits.push(String(d));
            if (dec.overrun() || digits.length > maxChars) throw new Error("not squashed text");
          }
          out.push(digits.join(""));
        }
        prev = "w"; ctx = "mid";
      } else if (tok >= P0) {
        var val = PUNCT[tok - P0];
        out.push(val);
        prev = SPACE_AFTER.indexOf(val) >= 0 ? "a" : "o";
        if (STOPS.indexOf(val) >= 0 || val === "\n") ctx = "stop";
        else if (ctx === "begin" && "\"'(".indexOf(val) >= 0) { /* stay */ }
        else ctx = "mid";
      } else {                                  // CHAR
        var cls = dec.get(CHAR_CLASS);
        var cp = dec.bits(CHAR_BITS[cls]);
        if (cp > 0x10FFFF) throw new Error("not squashed text");
        out.push(String.fromCodePoint(cp));
        prev = "o"; ctx = "mid";
      }
    }
    return out.join("");
  }

  function squash(text) {
    var raw = utf8(text);
    try {
      var packed = pack(text);
      if (unpack(packed) === text && packed.length < raw.length) return { flag: 1, data: packed };
    } catch (e) { /* fall through to plain UTF-8 */ }
    return { flag: 0, data: raw };
  }

  function unsquash(flag, data) { return flag ? unpack(data) : fromUtf8(data); }

  // ------------------------------------------------------------ checks

  function crc8(data) {
    var crc = 0xFF;
    for (var i = 0; i < data.length; i++) {
      crc ^= data[i];
      for (var k = 0; k < 8; k++) crc = crc & 0x80 ? ((crc << 1) ^ 0x07) & 0xFF : (crc << 1) & 0xFF;
    }
    return crc;
  }

  function crc16(data) {                       // CRC-16/CCITT-FALSE
    var crc = 0xFFFF;
    for (var i = 0; i < data.length; i++) {
      crc ^= data[i] << 8;
      for (var k = 0; k < 8; k++) {
        crc = crc & 0x8000 ? (crc << 1) ^ 0x1021 : crc << 1;
        crc &= 0xFFFF;
      }
    }
    return crc;
  }

  // ------------------------------------------------------- Reed-Solomon
  // A straight port of the parts of reedsolo (fcr 0, generator 2) we use.

  function Field(prim, cExp) {
    var charac = Math.pow(2, cExp) - 1;
    this.charac = charac;
    this.exp = new Int32Array(charac * 2);
    this.log = new Int32Array(charac + 1);
    var x = 1;
    for (var i = 0; i < charac; i++) {
      this.exp[i] = x;
      this.log[x] = i;
      // x * 2 without tables
      x <<= 1;
      if (x & (charac + 1)) x ^= prim;
    }
    for (var j = charac; j < charac * 2; j++) this.exp[j] = this.exp[j - charac];
  }
  Field.prototype.mul = function (x, y) {
    if (x === 0 || y === 0) return 0;
    return this.exp[(this.log[x] + this.log[y]) % this.charac];
  };
  Field.prototype.div = function (x, y) {
    if (y === 0) throw new Error("divide by zero");
    if (x === 0) return 0;
    return this.exp[(this.log[x] + this.charac - this.log[y]) % this.charac];
  };
  Field.prototype.pow = function (x, p) {
    var m = this.charac;
    return this.exp[(((this.log[x] * p) % m) + m) % m];
  };
  Field.prototype.inverse = function (x) { return this.exp[this.charac - this.log[x]]; };
  Field.prototype.polyScale = function (p, x) { var f = this; return p.map(function (v) { return f.mul(v, x); }); };
  Field.prototype.polyAdd = function (p, q) {
    var n = Math.max(p.length, q.length), r = new Array(n).fill(0), i;
    for (i = 0; i < p.length; i++) r[i + n - p.length] = p[i];
    for (i = 0; i < q.length; i++) r[i + n - q.length] ^= q[i];
    return r;
  };
  Field.prototype.polyMul = function (p, q) {
    var r = new Array(p.length + q.length - 1).fill(0);
    for (var j = 0; j < q.length; j++)
      for (var i = 0; i < p.length; i++) r[i + j] ^= this.mul(p[i], q[j]);
    return r;
  };
  Field.prototype.polyEval = function (poly, x) {
    var y = poly[0];
    for (var i = 1; i < poly.length; i++) y = this.mul(y, x) ^ poly[i];
    return y;
  };

  function RSError(msg) { var e = new Error(msg); e.rs = true; return e; }

  function RSCodec(nsym, cExp) {
    cExp = cExp || 8;
    this.field = new Field(cExp === 8 ? 0x11d : 19, cExp);   // 19 = reedsolo's pick for GF(16)
    this.nsym = nsym;
    this.nsize = Math.pow(2, cExp) - 1;
    var g = [1];
    for (var i = 0; i < nsym; i++) g = this.field.polyMul(g, [1, this.field.pow(2, i)]);
    this.gen = g;
  }
  RSCodec.prototype._encodeChunk = function (msg) {
    var F = this.field, gen = this.gen, out = msg.concat(new Array(gen.length - 1).fill(0));
    for (var i = 0; i < msg.length; i++) {
      var coef = out[i];
      if (coef !== 0) {                         // exactly as reedsolo: log tables
        var lc = F.log[coef];
        for (var j = 1; j < gen.length; j++) out[i + j] ^= F.exp[lc + F.log[gen[j]]];
      }
    }
    for (var k = 0; k < msg.length; k++) out[k] = msg[k];
    return out;
  };
  RSCodec.prototype.encode = function (data) {
    data = Array.from(data);
    var out = [], step = this.nsize - this.nsym;
    for (var i = 0; i < data.length; i += step) out = out.concat(this._encodeChunk(data.slice(i, i + step)));
    return out;
  };
  RSCodec.prototype._syndromes = function (msg) {
    var s = [0];
    for (var i = 0; i < this.nsym; i++) s.push(this.field.polyEval(msg, this.field.pow(2, i)));
    return s;
  };
  RSCodec.prototype._correctChunk = function (msgIn) {
    var F = this.field, nsym = this.nsym, msg = msgIn.slice(), n = msg.length;
    var synd = this._syndromes(msg);
    if (Math.max.apply(null, synd) === 0) return { msg: msg.slice(0, n - nsym), fixed: 0 };
    // Berlekamp-Massey on synd[1:]
    var fs = synd.slice(1), errLoc = [1], oldLoc = [1];
    for (var i = 0; i < nsym; i++) {
      var delta = fs[i];
      for (var j = 1; j < errLoc.length; j++) {
        var si = i - j < 0 ? fs.length + (i - j) : i - j;     // Python negative index
        delta ^= F.mul(errLoc[errLoc.length - 1 - j], fs[si]);
      }
      oldLoc = oldLoc.concat([0]);
      if (delta !== 0) {
        if (oldLoc.length > errLoc.length) {
          var newLoc = F.polyScale(oldLoc, delta);
          oldLoc = F.polyScale(errLoc, F.inverse(delta));
          errLoc = newLoc;
        }
        errLoc = F.polyAdd(errLoc, F.polyScale(oldLoc, delta));
      }
    }
    while (errLoc.length && errLoc[0] === 0) errLoc.shift();
    var errs = errLoc.length - 1;
    if (errs * 2 > nsym) throw RSError("Too many errors to correct");
    // Chien search
    var rev = errLoc.slice().reverse(), errPos = [];
    for (var k = 0; k < n; k++) if (F.polyEval(rev, F.pow(2, k)) === 0) errPos.push(n - 1 - k);
    if (errPos.length !== errs) throw RSError("Could not locate error");
    // Forney
    var coefPos = errPos.map(function (p) { return n - 1 - p; });
    var eLoc = [1];
    coefPos.forEach(function (c) { eLoc = F.polyMul(eLoc, F.polyAdd([1], [F.pow(2, c), 0])); });
    var prod = F.polyMul(synd.slice().reverse(), eLoc);
    var errEval = prod.slice(prod.length - eLoc.length).reverse();   // remainder mod x^(len)
    var X = coefPos.map(function (c) { return F.pow(2, -(F.charac - c)); });
    var E = new Array(n).fill(0);
    for (var a = 0; a < X.length; a++) {
      var xiInv = F.inverse(X[a]), prime = 1;
      for (var b = 0; b < X.length; b++) if (b !== a) prime = F.mul(prime, 1 ^ F.mul(xiInv, X[b]));
      if (prime === 0) throw RSError("Forney failed");
      var y = F.polyEval(errEval.slice().reverse(), xiInv);
      y = F.mul(F.pow(X[a], 1), y);
      E[errPos[a]] = F.div(y, prime);
    }
    for (var m = 0; m < n; m++) msg[m] ^= E[m];
    if (Math.max.apply(null, this._syndromes(msg)) > 0) throw RSError("Could not correct message");
    return { msg: msg.slice(0, n - nsym), fixed: errPos.length };
  };
  /** Errors and known-lost bytes together, as reedsolo's rs_correct_msg with
   * erase_pos: hide the lost bytes from the syndromes, find the errors with
   * Berlekamp-Massey, then fix errors and lost bytes in one Forney pass. */
  RSCodec.prototype._correctChunkErased = function (msgIn, erase) {
    var F = this.field, nsym = this.nsym, msg = msgIn.slice(), n = msg.length, i, j;
    if (erase.length > nsym) throw RSError("Too many erasures to correct");
    erase.forEach(function (p) { msg[p] = 0; });
    var synd = this._syndromes(msg);
    if (Math.max.apply(null, synd) === 0) return { msg: msg.slice(0, n - nsym), fixed: diff(msg, msgIn) };
    // Forney syndromes: the syndromes with the lost bytes taken out
    var fs = synd.slice(1);
    for (i = 0; i < erase.length; i++) {
      var x = F.pow(2, n - 1 - erase[i]);
      for (j = 0; j < fs.length - 1; j++) fs[j] = F.mul(fs[j], x) ^ fs[j + 1];
    }
    // Berlekamp-Massey for the errors only
    var ec = erase.length, errLoc = [1], oldLoc = [1];
    for (i = 0; i < nsym - ec; i++) {
      var K = i, delta = fs[K];
      for (j = 1; j < errLoc.length; j++) {
        var si = K - j < 0 ? fs.length + (K - j) : K - j;      // Python negative index
        delta ^= F.mul(errLoc[errLoc.length - 1 - j], fs[si]);
      }
      oldLoc = oldLoc.concat([0]);
      if (delta !== 0) {
        if (oldLoc.length > errLoc.length) {
          var newLoc = F.polyScale(oldLoc, delta);
          oldLoc = F.polyScale(errLoc, F.inverse(delta));
          errLoc = newLoc;
        }
        errLoc = F.polyAdd(errLoc, F.polyScale(oldLoc, delta));
      }
    }
    while (errLoc.length && errLoc[0] === 0) errLoc.shift();
    var errs = errLoc.length - 1;
    if ((errs - ec) * 2 + ec > nsym) throw RSError("Too many errors to correct");
    var rev = errLoc.slice().reverse(), errPos = [];
    for (var k = 0; k < n; k++) if (F.polyEval(rev, F.pow(2, k)) === 0) errPos.push(n - 1 - k);
    if (errPos.length !== errs) throw RSError("Could not locate error");
    msg = this._errata(msg, synd, erase.concat(errPos));
    if (Math.max.apply(null, this._syndromes(msg)) > 0) throw RSError("Could not correct message");
    return { msg: msg.slice(0, n - nsym), fixed: diff(msg, msgIn) };
  };
  /** Forney: work out and apply the fix at each known wrong position. */
  RSCodec.prototype._errata = function (msgIn, synd, pos) {
    var F = this.field, msg = msgIn.slice(), n = msg.length;
    var coefPos = pos.map(function (p) { return n - 1 - p; });
    var eLoc = [1];
    coefPos.forEach(function (c) { eLoc = F.polyMul(eLoc, F.polyAdd([1], [F.pow(2, c), 0])); });
    var prod = F.polyMul(synd.slice().reverse(), eLoc);
    var errEval = prod.slice(prod.length - eLoc.length).reverse();
    var X = coefPos.map(function (c) { return F.pow(2, -(F.charac - c)); });
    var E = new Array(n).fill(0);
    for (var a = 0; a < X.length; a++) {
      var xiInv = F.inverse(X[a]), prime = 1;
      for (var b = 0; b < X.length; b++) if (b !== a) prime = F.mul(prime, 1 ^ F.mul(xiInv, X[b]));
      if (prime === 0) throw RSError("Forney failed");
      var y = F.mul(X[a], F.polyEval(errEval.slice().reverse(), xiInv));
      E[pos[a]] = F.div(y, prime);
    }
    for (var m = 0; m < n; m++) msg[m] ^= E[m];
    return msg;
  };
  function diff(a, b) { var d = 0; for (var i = 0; i < a.length; i++) if (a[i] !== b[i]) d++; return d; }

  /** Returns {data: [...], fixed}; throws (err.rs = true) if it cannot repair.
   * erase (optional): positions of bytes known to be unreliable. */
  RSCodec.prototype.decode = function (data, erase) {
    data = Array.from(data);
    var out = [], fixed = 0, lost = erase && erase.length ? erase.slice() : null;
    for (var i = 0; i < data.length; i += this.nsize) {
      var chunk = data.slice(i, i + this.nsize), r;
      if (lost) {
        var size = this.nsize;
        var mine = lost.filter(function (p) { return p < size; });
        lost = lost.filter(function (p) { return p >= size; }).map(function (p) { return p - size; });
        r = mine.length ? this._correctChunkErased(chunk, mine) : this._correctChunk(chunk);
      } else {
        r = this._correctChunk(chunk);
      }
      out = out.concat(r.msg);
      fixed += r.fixed;
    }
    return { data: out, fixed: fixed };
  };

  var RS16 = { 2: new RSCodec(2, 4), 4: new RSCodec(4, 4) };
  var rsCache = {};
  function rs(nsym) { return rsCache[nsym] || (rsCache[nsym] = new RSCodec(nsym)); }

  function codedLen(nbytes, nsym) {
    if (nsym === 0) return nbytes;
    return nbytes + nsym * Math.ceil(nbytes / (255 - nsym));
  }

  // ------------------------------------------------------------ voices

  var FS = 48000, FADE = 0.005, PEAK = 0.89, F_LO = 1000.0, F_HI = 5000.0;
  var MARK = 0.050, MARK_GAP = 0.010, PAD = 0.02, SHORT = 32, MAX_LEN = 4095;

  function grid(n, lo, step) { var f = []; for (var i = 0; i < n; i++) f.push(lo + step * i); return f; }

  /** A voice, as fastones.FastVoice. o: {hop, block, hpar, grow, erase}. */
  function voice(index, name, bits, chord, freqs, tone, gap, fec, o) {
    o = o || {};
    var v = { index: index, name: name, bits: bits, chord: chord, freqs: freqs, tone: tone,
      gap: gap, fec: fec, sym: tone + gap, slotBits: bits * chord, digits: 1 << bits,
      hop: o.hop || 1, block: !!o.block, hpar: o.hpar || 2, grow: !!o.grow, erase: !!o.erase };
    // table[(h * digits + d) * chord + b] = which tone plays digit d in band b, tone set h
    var D = v.digits, C = chord, H = v.hop;
    v.table = new Int32Array(H * D * C);
    for (var h = 0; h < H; h++)
      for (var d = 0; d < D; d++)
        for (var b = 0; b < C; b++)
          v.table[(h * D + d) * C + b] = v.block ? b * D * H + d * H + h : (d * C + b) * H + h;
    if (freqs.length !== H * D * C) throw new Error("voice " + name + " needs " + H * D * C + " tones");
    return v;
  }

  // Same order as fastones.VOICES (the index goes into the checksum).
  // "chime" (index 4) uses bells and is not done here.
  var VOICES = [
    voice(0, "sturdy", 5, 2, grid(64, 1000, 62.5), 0.040, 0.005, 4),
    voice(1, "quick", 4, 4, grid(64, 1000, 62.5), 0.030, 0.005, 4),
    voice(2, "flash", 4, 4, grid(64, 1000, 75.0), 0.020, 0.004, 2),
    voice(3, "zip", 3, 8, grid(64, 1000, 75.0), 0.020, 0.004, 2),
    // made for rooms: 2 tones at once, 3 tone sets taken in turn, long gaps
    voice(5, "air", 4, 2, grid(96, 1000, 50.0), 0.040, 0.020, 8,
      { hop: 3, block: true, hpar: 4, grow: true, erase: true }),
    // air, twice as slow, more repair: the last step of the "say again, slower" ladder
    voice(6, "calm", 4, 2, grid(96, 1000, 50.0), 0.080, 0.040, 12,
      { hop: 3, block: true, hpar: 4, grow: true, erase: true }),
  ];
  // "say again, slower" steps down this list, one voice at a time
  var LADDER = ["flash", "air", "calm"];
  var VOICE = {};
  VOICES.forEach(function (v) { VOICE[v.name] = v; });
  function getVoice(name) {
    var v = VOICE[name || "air"];
    if (!v) throw new Error("unknown voice " + name);
    return v;
  }

  // ------------------------------------------------------------ frame

  function guard(bytes, hpar) {            // bytes -> nibbles + hpar repair nibbles
    var nib = [];
    for (var i = 0; i < bytes.length; i++) nib.push(bytes[i] >> 4, bytes[i] & 15);
    return RS16[hpar].encode(nib);
  }

  function DecodeError(msg) { var e = new Error(msg); e.decode = true; return e; }

  function unguard(nib, hpar) {
    var good;
    try { good = RS16[hpar].decode(nib).data; } catch (e) { throw DecodeError("header unreadable"); }
    var out = [];
    for (var i = 0; i < good.length; i += 2) out.push((good[i] << 4) | good[i + 1]);
    return out;
  }

  function headerBits(v, nbytes) { return 4 * (2 * nbytes + v.hpar); }

  function fecFor(v, n) {
    if (v.grow) return Math.min(64, Math.max(v.fec, Math.ceil(2 * n / 5) + v.fec - 8));
    return n <= SHORT ? v.fec : Math.min(32, Math.max(v.fec, 2 * Math.ceil(n / 32)));
  }

  /** Retries: treat the 2, 4, ... least clear bytes as lost, always keeping
   * room to fix one more wrong byte (as fastones.erase_tries). */
  function eraseTries(nsym) { var t = []; for (var k = 2; k < nsym - 1; k += 2) t.push(k); return t; }

  function check(v, head, data) {
    var blob = [v.index].concat(Array.from(head), Array.from(data));
    if (data.length <= SHORT) return [crc8(blob)];
    var c = crc16(blob);
    return [c >> 8, c & 255];
  }

  function scramble(bits) {               // PRBS-9 whitening; twice undoes it
    var out = new Array(bits.length), reg = 0x1FF;
    for (var i = 0; i < bits.length; i++) {
      var fb = ((reg >> 8) ^ (reg >> 4)) & 1;
      reg = ((reg << 1) | fb) & 0x1FF;
      out[i] = bits[i] ^ fb;
    }
    return out;
  }

  function toBits(values, width) {
    var out = [];
    for (var i = 0; i < values.length; i++)
      for (var k = width - 1; k >= 0; k--) out.push((values[i] >> k) & 1);
    return out;
  }

  /** Everything after the start whoop, as bits (same as fastones.frame_bits). */
  function frameBits(text, voiceName) {
    var v = getVoice(voiceName);
    var sq = squash(text), flag = sq.flag, data = Array.from(sq.data), n = data.length;
    if (n > MAX_LEN) throw new Error("message too long (" + n + " bytes, max " + MAX_LEN + ")");
    var head = [(flag << 7) | Math.min(n, 127)];
    var hbits = toBits(guard(head, v.hpar), 4);
    if (n >= 127) {
      var ext = [n >> 8, n & 255];
      hbits = hbits.concat(toBits(guard(ext, v.hpar), 4));
      head = head.concat(ext);
    }
    var chk = check(v, head, data);
    var nsym = fecFor(v, n);
    var body = nsym ? rs(nsym).encode(data.concat(chk)) : data.concat(chk);
    var parts = { header: hbits.length, text: 8 * n, crc: 8 * chk.length,
      repair: 8 * (body.length - n - chk.length), squashed: flag };
    return { bits: scramble(hbits.concat(toBits(body, 8))), parts: parts, bytes: n };
  }

  function nSlots(nbits, v) { return Math.ceil(nbits / v.slotBits); }

  // ------------------------------------------------------------ sound

  function fade(n, fs) {
    var w = new Float64Array(n).fill(1);
    var k = Math.min(Math.floor(FADE * fs), Math.floor(n / 2));
    for (var i = 0; i < k; i++) {
      var r = 0.5 - 0.5 * Math.cos(Math.PI * i / k);
      w[i] = r;
      w[n - 1 - i] = r;
    }
    return w;
  }

  function chirpPhase(t, up, dur) {
    var f0 = up ? F_LO : F_HI, f1 = up ? F_HI : F_LO;
    return 2 * Math.PI * (f0 * t + (f1 - f0) / (2 * dur) * t * t);
  }

  function chirpWave(fs, up, dur) {
    var n = Math.floor(dur * fs), w = fade(n, fs), out = new Float64Array(n);
    for (var i = 0; i < n; i++) out[i] = Math.sin(chirpPhase(i / fs, up, dur)) * w[i];
    return out;
  }

  /** Complex start whoop as heard when played `speed` times too fast: [re, im]. */
  function chirpTemplate(fs, speed, dur) {
    var n = Math.floor(dur / speed * fs), w = fade(n, fs);
    var re = new Float64Array(n), im = new Float64Array(n);
    for (var i = 0; i < n; i++) {
      var ph = chirpPhase(i / fs * speed, true, dur);
      re[i] = Math.cos(ph) * w[i];
      im[i] = Math.sin(ph) * w[i];
    }
    return [re, im];
  }

  function slotSymbols(bits, v) {
    bits = bits.slice();
    while (bits.length % v.slotBits) bits.push(0);
    var syms = [];
    for (var i = 0; i < bits.length; i += v.bits) {
      var s = 0;
      for (var k = 0; k < v.bits; k++) s = (s << 1) | bits[i + k];
      syms.push(s);
    }
    var rows = [];
    for (var r = 0; r < syms.length; r += v.chord) rows.push(syms.slice(r, r + v.chord));
    return rows;
  }

  /** Text -> samples at sample rate fs, like fastones.encode. */
  function encode(text, fs, voiceName) {
    fs = fs || FS;
    var v = getVoice(voiceName);
    var slots = slotSymbols(frameBits(text, v.name).bits, v);
    var n = pyRound(v.tone * fs), env = fade(n, fs);
    var nt = v.freqs.length, offset = [];
    for (var k = 0; k < nt; k++) offset.push(Math.PI * k * k / nt);
    var gapN = pyRound(v.sym * fs) - n;
    var padN = Math.floor(PAD * fs), markGapN = pyRound(MARK_GAP * fs);
    var mark = chirpWave(fs, true, MARK);
    var total = 2 * padN + mark.length + markGapN + slots.length * (n + gapN);
    var x = new Float64Array(total), pos = padN, i, j;
    for (i = 0; i < mark.length; i++) x[pos + i] = 0.6 * mark[i];
    pos += mark.length + markGapN;
    var w = new Float64Array(n);
    for (var s = 0; s < slots.length; s++) {
      w.fill(0);
      var h = s % v.hop;
      for (var b = 0; b < v.chord; b++) {
        var idx = v.table[(h * v.digits + slots[s][b]) * v.chord + b], f = v.freqs[idx];
        for (j = 0; j < n; j++) w[j] += Math.sin(2 * Math.PI * (j / fs * f) + offset[idx]);
      }
      var m = 1e-9;
      for (j = 0; j < n; j++) m = Math.max(m, Math.abs(w[j]));
      for (j = 0; j < n; j++) x[pos + j] = env[j] * w[j] / m;
      pos += n + gapN;
    }
    var peak = 0;
    for (i = 0; i < total; i++) peak = Math.max(peak, Math.abs(x[i]));
    var out = new Float32Array(total);
    for (i = 0; i < total; i++) out[i] = PEAK * x[i] / peak;
    return out;
  }

  function duration(text, voiceName) {
    var v = getVoice(voiceName);
    return 2 * PAD + MARK + MARK_GAP + nSlots(frameBits(text, v.name).bits.length, v) * v.sym;
  }

  // ------------------------------------------------------------ control signals
  // As fastones.CONTROLS. "got it" (ack): one slow falling whoop, 5 -> 1 kHz
  // in 0.3 s. "say again, slower" (nack): two quicker falling whoops, 0.15 s
  // each. Both fall, so neither looks like a message's rising start whoop.

  var CONTROLS = {
    ack: [[0.0, 0.30, 5000.0, 1000.0]],
    nack: [[0.0, 0.15, 5000.0, 1000.0], [0.15, 0.15, 5000.0, 1000.0]],
  };
  var CONTROL_KINDS = ["ack", "nack"];
  var CONTROL_SPEEDS = [];
  for (var cs = 0; cs <= 20; cs++) CONTROL_SPEEDS.push(0.975 + 0.0025 * cs);
  var CONTROL_MIN = 0.13;

  function controlLength(kind) {
    var t = 0;
    CONTROLS[kind].forEach(function (g) { t = Math.max(t, g[0] + g[1]); });
    return t;
  }

  /** The control sweeps as heard `speed` times too fast: [re, im], or real only. */
  function controlWave(kind, fs, speed, analytic) {
    speed = speed || 1;
    var n = Math.floor(controlLength(kind) / speed * fs);
    var re = new Float64Array(n), im = analytic ? new Float64Array(n) : null;
    CONTROLS[kind].forEach(function (g) {
      var i0 = Math.floor(g[0] / speed * fs), m = Math.floor(g[1] / speed * fs), w = fade(m, fs);
      for (var i = 0; i < m && i0 + i < n; i++) {
        var t = i / fs * speed, ph = 2 * Math.PI * (g[2] * t + (g[3] - g[2]) / (2 * g[1]) * t * t);
        if (analytic) { re[i0 + i] += w[i] * Math.cos(ph); im[i0 + i] += w[i] * Math.sin(ph); }
        else re[i0 + i] += w[i] * Math.sin(ph);
      }
    });
    return analytic ? [re, im] : re;
  }

  /** "ack" or "nack" -> samples, like fastones.encode_control. */
  function encodeControl(kind, fs) {
    fs = fs || FS;
    var w = controlWave(kind, fs), padN = Math.floor(PAD * fs), peak = 1e-9, i;
    for (i = 0; i < w.length; i++) peak = Math.max(peak, Math.abs(w[i]));
    var out = new Float32Array(w.length + 2 * padN);
    for (i = 0; i < w.length; i++) out[padN + i] = PEAK * w[i] / peak;
    return out;
  }
  function controlDuration(kind) { return 2 * PAD + controlLength(kind); }

  // ------------------------------------------------------------ listen

  // Mean square below which a window counts as digital silence (an RMS of a
  // third of one 16-bit step); such windows are not scored. The window energy
  // comes from a running sum, so after loud sound in the same block a
  // near-silent window reads as exactly 0, and FFT rounding noise divided by
  // the 1e-20 guard then scored up to 0.56: a "say again, slower" nobody sent.
  var SILENCE = 1e-10;
  var FALLBACK_WAIT = 1.0;    // seconds; see Listener.prototype._work

  var hannCache = {};
  function hanning(n) {
    if (hannCache[n]) return hannCache[n];
    var w = new Float64Array(n);
    for (var i = 0; i < n; i++) w[i] = n > 1 ? 0.5 - 0.5 * Math.cos(2 * Math.PI * i / (n - 1)) : 1;
    return (hannCache[n] = w);
  }

  /** Energy of every tone in each slot (like fastones.energies), with the
   * Goertzel trick: one multiply-add per sample per tone, no tables.
   * src.at(i) reads sample i (0 outside the recording). Only the tones of
   * each slot's own tone set are measured. Result layout:
   * e[(slot * digits + digit) * chord + band]. */
  function energies(src, fs, start, speed, v, first, count) {
    var n = pyRound(v.tone / speed * fs), win = hanning(n), nt = v.digits * v.chord;
    var coef = new Float64Array(v.freqs.length);
    for (var t = 0; t < coef.length; t++) coef[t] = 2 * Math.cos(2 * Math.PI * v.freqs[t] * speed / fs);
    var seg = new Float64Array(n), e = new Float64Array(count * nt);
    for (var k = 0; k < count; k++) {
      var s0 = pyRound(start + (MARK + MARK_GAP + (first + k) * v.sym) / speed * fs);
      src.read(s0, n, seg);
      for (var j = 0; j < n; j++) seg[j] *= win[j];
      var set = ((first + k) % v.hop) * nt;
      for (t = 0; t < nt; t++) {
        var c = coef[v.table[set + t]], s1 = 0, s2 = 0;
        for (j = 0; j < n; j++) { var s = seg[j] + c * s1 - s2; s2 = s1; s1 = s; }
        e[k * nt + t] = s1 * s1 + s2 * s2 - c * s1 * s2;
      }
    }
    return e;
  }

  function clarity(e, v) {
    var nt = v.digits * v.chord, count = e.length / nt, sum = 0;
    for (var k = 0; k < count; k++)
      for (var b = 0; b < v.chord; b++) {
        var mx = 0, tot = 0;
        for (var d = 0; d < v.digits; d++) {
          var x = e[k * nt + d * v.chord + b];
          if (x > mx) mx = x;
          tot += x;
        }
        sum += mx / (tot + 1e-30);
      }
    return sum / (count * v.chord);
  }

  function bestSpeed(src, fs, start, s0, v, count, span, step) {
    span = span === undefined ? 0.006 : span;
    step = step === undefined ? 0.001 : step;
    var best = [-1, s0], steps = Math.ceil((2 * span + 1e-9) / step);
    for (var i = 0; i < steps; i++) {
      var s = s0 + (-span + i * step);
      var c = clarity(energies(src, fs, start, s, v, 0, count), v);
      if (c > best[0]) best = [c, s];
    }
    return best;
  }

  /** Per body byte: how clearly it was heard (as fastones.byte_clearness),
   * then the byte positions least clear first (ties: earlier first). */
  function unclearFirst(e, v, pos, nbytes) {
    var nt = v.digits * v.chord, count = e.length / nt, sc = [];
    for (var k = 0; k < count; k++)
      for (var b = 0; b < v.chord; b++) {
        var m1 = 0, m2 = 0;
        for (var d = 0; d < v.digits; d++) {
          var x = e[k * nt + d * v.chord + b];
          if (x > m1) { m2 = m1; m1 = x; } else if (x > m2) m2 = x;
        }
        sc.push(m1 / (m2 + 1e-30));
      }
    var clear = [];
    for (var i = 0; i < nbytes; i++) {
      var lo = Infinity;
      for (var q = Math.floor((pos + 8 * i) / v.bits); q <= Math.floor((pos + 8 * i + 7) / v.bits); q++) lo = Math.min(lo, sc[q]);
      clear.push(lo);
    }
    return clear.map(function (c, i) { return i; }).sort(function (a, b) { return clear[a] - clear[b] || a - b; });
  }

  function bitsFrom(e, v) {
    var nt = v.digits * v.chord, count = e.length / nt, bits = [];
    for (var k = 0; k < count; k++)
      for (var b = 0; b < v.chord; b++) {
        var bd = 0, bx = -1;
        for (var d = 0; d < v.digits; d++) {
          var x = e[k * nt + d * v.chord + b];
          if (x > bx) { bx = x; bd = d; }
        }
        for (var q = v.bits - 1; q >= 0; q--) bits.push((bd >> q) & 1);
      }
    return scramble(bits);
  }

  function toBytes(bits) {
    var out = [];
    for (var i = 0; i + 7 < bits.length; i += 8) {
      var v = 0;
      for (var k = 0; k < 8; k++) v = (v << 1) | bits[i + k];
      out.push(v);
    }
    return out;
  }

  function nibbles(bits) {
    var out = [];
    for (var i = 0; i < bits.length; i += 4) out.push((bits[i] << 3) | (bits[i + 1] << 2) | (bits[i + 2] << 1) | bits[i + 3]);
    return out;
  }

  /** Step 1 of fastones.decode_with: speed, then the header. Throws on a bad header. */
  function probeSlots(v) { return nSlots(headerBits(v, 1) + headerBits(v, 2), v); }

  function readHeader(src, fs, start, speed, v) {
    var probe = probeSlots(v), h1 = headerBits(v, 1), h2 = headerBits(v, 2);
    var sp = bestSpeed(src, fs, start, speed, v, probe)[1];
    var bits = bitsFrom(energies(src, fs, start, sp, v, 0, probe), v);
    var head = unguard(nibbles(bits.slice(0, h1)), v.hpar);
    var flag = head[0] >> 7, n = head[0] & 127, pos = h1;
    if (n === 127) {
      var ext = unguard(nibbles(bits.slice(h1, h1 + h2)), v.hpar);
      n = (ext[0] << 8) | ext[1];
      head = head.concat(ext);
      pos = h1 + h2;
      if (n < 127 || n > MAX_LEN) throw DecodeError("header unreadable");
    }
    var ncheck = n <= SHORT ? 1 : 2, nsym = fecFor(v, n), nbody = codedLen(n + ncheck, nsym);
    return { sp: sp, flag: flag, n: n, head: head, pos: pos, ncheck: ncheck, nsym: nsym,
      nbody: nbody, total: nSlots(pos + 8 * nbody, v) };
  }

  /** Step 2: read the whole frame, repair, check, unsquash. */
  function readBody(src, fs, start, h, v) {
    var sp = h.sp;
    if (h.total > 4) sp = bestSpeed(src, fs, start, sp, v, h.total, 0.0015, 0.00025)[1];
    var e = energies(src, fs, start, sp, v, 0, h.total);
    var raw = toBytes(bitsFrom(e, v).slice(h.pos, h.pos + 8 * h.nbody));
    var info = { voice: v.name, length: h.n, squashed: !!h.flag, fec: h.nsym,
      speed: Math.round(sp * 1e5) / 1e5 };
    if (!h.nsym) return finish(v, h, raw, 0, info);
    var tries = [[]];
    if (v.erase) {
      var order = unclearFirst(e, v, h.pos, h.nbody);
      eraseTries(h.nsym).forEach(function (k) { tries.push(order.slice(0, k).sort(function (a, b) { return a - b; })); });
    }
    var result = Object.assign({ text: null, error: "too many errors to fix" }, info);
    for (var t = 0; t < tries.length; t++) {
      var r;
      try { r = rs(h.nsym).decode(raw, tries[t]); } catch (err) { if (!err.rs) throw err; continue; }
      var got = finish(v, h, r.data, r.fixed, info);
      if (got.text !== null) return got;
      result = got;
    }
    return result;
  }

  function finish(v, h, body, fixed, info) {
    var data = body.slice(0, h.n), chk = body.slice(h.n, h.n + h.ncheck), want = check(v, h.head, data);
    if (want.length !== chk.length || want.some(function (x, i) { return x !== chk[i]; }))
      return Object.assign({ text: null, error: "checksum mismatch" }, info);
    var text;
    try { text = unsquash(h.flag, new Uint8Array(data)); } catch (e) {
      return Object.assign({ text: null, error: "not valid text" }, info);
    }
    return Object.assign({ text: text, error: null, bytes_fixed: fixed }, info);
  }

  /** Last sample (absolute) a step needs, allowing for the speed search. */
  function needEnd(fs, start, speed, v, slots) {
    return Math.ceil(start + (MARK + MARK_GAP + slots * v.sym) / (speed - 0.007) * fs) + 4;
  }

  // ---- tiny FFT (radix 2, in place)

  function FFT(n) {
    this.n = n;
    this.rev = new Uint32Array(n);
    var bits = Math.round(Math.log2(n));
    for (var i = 0; i < n; i++) {
      var r = 0;
      for (var b = 0; b < bits; b++) r = (r << 1) | ((i >> b) & 1);
      this.rev[i] = r;
    }
    this.cos = new Float64Array(n / 2);
    this.sin = new Float64Array(n / 2);
    for (var k = 0; k < n / 2; k++) {
      this.cos[k] = Math.cos(2 * Math.PI * k / n);
      this.sin[k] = Math.sin(2 * Math.PI * k / n);
    }
  }
  FFT.prototype.run = function (re, im, inverse) {
    var n = this.n, i, j, t;
    for (i = 0; i < n; i++) {
      j = this.rev[i];
      if (j > i) {
        t = re[i]; re[i] = re[j]; re[j] = t;
        t = im[i]; im[i] = im[j]; im[j] = t;
      }
    }
    var sg = inverse ? 1 : -1;
    for (var size = 2; size <= n; size <<= 1) {
      var half = size >> 1, stepT = n / size;
      for (i = 0; i < n; i += size) {
        for (j = 0; j < half; j++) {
          var wr = this.cos[j * stepT], wi = sg * this.sin[j * stepT];
          var a = i + j, b = a + half;
          var xr = re[b] * wr - im[b] * wi, xi = re[b] * wi + im[b] * wr;
          re[b] = re[a] - xr; im[b] = im[a] - xi;
          re[a] += xr; im[a] += xi;
        }
      }
    }
    if (inverse) for (i = 0; i < n; i++) { re[i] /= n; im[i] /= n; }
  };

  // ---- a growing window onto a sample stream, indexed by absolute sample

  function Tape(cap) { this.a = new Float32Array(cap); this.base = 0; this.n = 0; }
  Tape.prototype.end = function () { return this.base + this.n; };
  Tape.prototype.push = function (x) {
    if (this.n + x.length > this.a.length) {
      var b = new Float32Array(Math.max(this.a.length * 2, this.n + x.length));
      b.set(this.a.subarray(0, this.n));
      this.a = b;
    }
    this.a.set(x, this.n);
    this.n += x.length;
  };
  Tape.prototype.trim = function (from) {      // forget samples before `from`
    var d = from - this.base;
    if (d <= 0) return;
    if (d >= this.n) { this.base = from; this.n = 0; return; }
    this.a.copyWithin(0, d, this.n);
    this.base = from;
    this.n -= d;
  };
  Tape.prototype.at = function (i) {
    i -= this.base;
    return i >= 0 && i < this.n ? this.a[i] : 0;
  };
  Tape.prototype.read = function (i0, n, out) {
    var s = i0 - this.base, a = this.a, len = this.n;
    for (var j = 0; j < n; j++) { var k = s + j; out[j] = k >= 0 && k < len ? a[k] : 0; }
  };

  /**
   * Streaming listener. Feed it samples with push(); it calls
   * opts.onMessage(result) for each message it reads, where result is like
   * fastones.decode's dict plus `start` (seconds from the first sample).
   *
   * How it stays light:
   * 1. Every sample is band-passed and thinned to about 12 kHz once.
   * 2. The start whoop is searched for block by block with an FFT, at 7
   *    speeds (97% to 103%). Each block only covers new audio.
   * 3. Only when a whoop is found does the full tone reader run, once for
   *    the header and once for the whole message.
   *
   * Every voice starts with the same whoop, so the listener does not need
   * to be told the voice: after a whoop it checks which voice's tones stand
   * out most clearly and reads the header in each voice, best first, like
   * fastones.decode. opts.voice limits it to one voice.
   */
  function Listener(fs, opts) {
    opts = opts || {};
    this.fs = fs;
    this.voices = opts.voice ? [getVoice(opts.voice)] : VOICES.slice();
    this.onMessage = opts.onMessage || function () {};
    this.onEvent = opts.onEvent || function () {};
    this.threshold = opts.threshold || 0.25;   // pure noise stays under ~0.18
    this.keep = Math.ceil((opts.keepSeconds || 1.5) * fs);
    this.x = new Tape(Math.ceil(fs * 8));
    // band-pass FIR (700 Hz .. ~5.6 kHz), then keep every q-th sample
    var q = this.q = Math.max(1, Math.floor(fs / 12000));
    var fsd = this.fsd = fs / q;
    var K = 2 * Math.floor(1.35 * fs / 1000) + 1, D = this.D = (K - 1) / 2;
    var lo = 700 / fs, hi = Math.min(5600, 0.47 * fsd) / fs;
    var h = this.h = new Float64Array(K);
    for (var k = 0; k < K; k++) {
      var m = k - D, sinc = function (fc) { return m === 0 ? 2 * fc : Math.sin(2 * Math.PI * fc * m) / (Math.PI * m); };
      h[k] = (sinc(hi) - sinc(lo)) * (0.54 - 0.46 * Math.cos(2 * Math.PI * k / (K - 1)));
    }
    this.nextM = 0;                              // next thinned sample to make
    this.y = new Tape(Math.ceil(fsd * 8));
    // whoop templates
    this.speeds = [0.97, 0.98, 0.99, 1.0, 1.01, 1.02, 1.03];
    var tmpls = this.speeds.map(function (s) { return chirpTemplate(fsd, s, MARK); });
    var Lmax = 0;
    tmpls.forEach(function (t) { Lmax = Math.max(Lmax, t[0].length); });
    var N = 1;
    while (N < 3 * Lmax) N <<= 1;
    this.N = N;
    this.H = N - Lmax + 1;                       // new outputs per block
    this.fft = new FFT(N);
    var self = this;
    this.tf = tmpls.map(function (t) {
      var re = new Float64Array(N), im = new Float64Array(N), en = 0;
      re.set(t[0]); im.set(t[1]);
      for (var i = 0; i < t[0].length; i++) en += t[0][i] * t[0][i] + t[1][i] * t[1][i];
      self.fft.run(re, im, false);
      return { re: re, im: im, L: t[0].length, energy: en };
    });
    this.blockAt = 0;                            // next block start (thinned index)
    this.win = Math.round(MARK * fsd);           // peaks closer than this are one whoop
    this.cand = null;                            // best whoop peak not yet confirmed
    this.pending = [];                           // found whoops waiting for audio
    this.busyUntil = -1;                         // end of the last message read
    this.level = 0;
    // scratch
    this.bre = new Float64Array(N); this.bim = new Float64Array(N);
    this.cre = new Float64Array(N); this.cim = new Float64Array(N);
    this.pre = new Float64Array(N + 1);
    this.results = [];
    // control signals ("got it" / "say again, slower"), on the same thinned stream
    this.onControl = opts.onControl || null;
    if (this.onControl) {
      var cT = [];
      CONTROL_KINDS.forEach(function (kind, ki) {
        CONTROL_SPEEDS.forEach(function (sp) { cT.push({ k: ki, t: controlWave(kind, fsd, sp, true) }); });
      });
      var cL = 0;
      cT.forEach(function (t) { cL = Math.max(cL, t.t[0].length); });
      var cN = 1;
      while (cN < 2 * cL) cN <<= 1;
      this.cN = cN;
      this.cH = cN - cL + 1;
      this.cfft = new FFT(cN);
      this.ctf = cT.map(function (t) {
        var re = new Float64Array(cN), im = new Float64Array(cN), en = 0;
        re.set(t.t[0]); im.set(t.t[1]);
        for (var i = 0; i < t.t[0].length; i++) en += t.t[0][i] * t.t[0][i] + t.t[1][i] * t.t[1][i];
        self.cfft.run(re, im, false);
        return { k: t.k, re: re, im: im, L: t.t[0].length, energy: en };
      });
      this.cAt = 0;
      this.cCand = null;
      this.cWin = Math.round(0.35 * fsd);
      this.cbre = new Float64Array(cN); this.cbim = new Float64Array(cN);
      this.ccre = new Float64Array(cN); this.ccim = new Float64Array(cN);
      this.cpre = new Float64Array(cN + 1);
    }
  }

  /** Scan for control signals, one block of new thinned audio at a time. */
  Listener.prototype._controls = function (final) {
    if (!this.onControl) return;
    var N = this.cN, H = this.cH, y = this.y;
    while (this.cAt + N <= y.end() || (final && this.cAt < y.end())) {
      var b = this.cAt, re = this.cbre, im = this.cbim, pre = this.cpre, j;
      pre[0] = 0;
      for (j = 0; j < N; j++) {
        var s = y.at(b + j);
        re[j] = s; im[j] = 0;
        pre[j + 1] = pre[j] + s * s;
      }
      this.cfft.run(re, im, false);
      var best = new Float64Array(H), bestK = new Int8Array(H);
      for (var ti = 0; ti < this.ctf.length; ti++) {
        var tf = this.ctf[ti], cre = this.ccre, cim = this.ccim;
        for (j = 0; j < N; j++) {
          cre[j] = re[j] * tf.re[j] + im[j] * tf.im[j];
          cim[j] = im[j] * tf.re[j] - re[j] * tf.im[j];
        }
        this.cfft.run(cre, cim, true);
        for (j = 0; j < H; j++) {
          var ey = pre[j + tf.L] - pre[j];
          if (ey <= SILENCE * tf.L) continue;    // see SILENCE
          var rho = Math.sqrt((cre[j] * cre[j] + cim[j] * cim[j]) / (ey * tf.energy + 1e-20));
          if (rho > best[j]) { best[j] = rho; bestK[j] = tf.k; }
        }
      }
      for (j = 0; j < H; j++) this._cpeak(b + j, best[j], bestK[j]);
      this.cAt += H;
    }
    if (final && this.cCand) { this._cfound(this.cCand); this.cCand = null; }
  };

  Listener.prototype._cpeak = function (i, rho, k) {
    if (this.cCand && i > this.cCand.i + this.cWin) { this._cfound(this.cCand); this.cCand = null; }
    if (rho < CONTROL_MIN) return;
    if (!this.cCand || rho > this.cCand.rho) this.cCand = { i: i, rho: rho, k: k };
  };

  Listener.prototype._cfound = function (c) {
    this.onControl({ kind: CONTROL_KINDS[c.k], start: Math.round(c.i * this.q / this.fs * 1e4) / 1e4,
      score: Math.round(c.rho * 1000) / 1000 });
  };

  Listener.prototype.push = function (chunk) {
    if (!chunk.length) return [];
    this.results = [];
    var lv = 0;
    for (var i = 0; i < chunk.length; i++) lv = Math.max(lv, Math.abs(chunk[i]));
    this.level = lv;
    this._trim();
    this.x.push(chunk);
    this._thin(false);
    this._blocks(false);
    this._controls(false);
    this._work(false);
    return this.results;
  };

  /** End of recording: read whatever is left, padding with silence. */
  Listener.prototype.flush = function () {
    this.results = [];
    this._thin(true);
    this._blocks(true);
    if (this.cand) { this._found(this.cand); this.cand = null; }
    this._controls(true);
    this._work(true);
    return this.results;
  };

  Listener.prototype._thin = function (final) {
    var q = this.q, D = this.D, h = this.h, K = h.length, end = this.x.end();
    var limit = final ? Math.floor((end - 1) / q) : Math.floor((end - 1 - D) / q);
    if (limit < this.nextM) return;
    var out = new Float32Array(limit - this.nextM + 1);
    for (var m = this.nextM, o = 0; m <= limit; m++, o++) {
      var i0 = m * q - D, acc = 0;
      var base = this.x.base, a = this.x.a, nn = this.x.n;
      var kStart = Math.max(0, base - i0), kEnd = Math.min(K, base + nn - i0);
      for (var k = kStart; k < kEnd; k++) acc += h[k] * a[i0 + k - base];
      out[o] = acc;
    }
    this.nextM = limit + 1;
    this.y.push(out);
  };

  Listener.prototype._blocks = function (final) {
    var N = this.N, H = this.H, y = this.y;
    while (this.blockAt + N <= y.end() || (final && this.blockAt < y.end())) {
      var b = this.blockAt, re = this.bre, im = this.bim, pre = this.pre, j;
      pre[0] = 0;
      for (j = 0; j < N; j++) {
        var s = y.at(b + j);
        re[j] = s; im[j] = 0;
        pre[j + 1] = pre[j] + s * s;
      }
      this.fft.run(re, im, false);
      var best = new Float64Array(H), bestS = new Int8Array(H);
      for (var si = 0; si < this.tf.length; si++) {
        var tf = this.tf[si], cre = this.cre, cim = this.cim;
        for (j = 0; j < N; j++) {                // Y * conj(T)
          cre[j] = re[j] * tf.re[j] + im[j] * tf.im[j];
          cim[j] = im[j] * tf.re[j] - re[j] * tf.im[j];
        }
        this.fft.run(cre, cim, true);
        for (j = 0; j < H; j++) {
          var ey = pre[j + tf.L] - pre[j];
          if (ey <= SILENCE * tf.L) continue;    // see SILENCE
          var rho = Math.sqrt((cre[j] * cre[j] + cim[j] * cim[j]) / (ey * tf.energy + 1e-20));
          if (rho > best[j]) { best[j] = rho; bestS[j] = si; }
        }
      }
      for (j = 0; j < H; j++) this._peak(b + j, best[j], this.speeds[bestS[j]]);
      this.blockAt += H;
    }
  };

  /** Keep the strongest whoop score within a 50 ms window. */
  Listener.prototype._peak = function (i, rho, speed) {
    if (this.cand && i > this.cand.i + this.win) {
      this._found(this.cand);
      this.cand = null;
    }
    if (rho < this.threshold || i * this.q < this.busyUntil) return;
    if (!this.cand || rho > this.cand.rho) this.cand = { i: i, rho: rho, speed: speed };
  };

  /** A whoop peak in the thinned stream: pin it down at the full rate. */
  Listener.prototype._found = function (c) {
    var fs = this.fs, x = this.x, pos = c.i * this.q;
    var M = 2 * this.q + Math.round(0.0015 * fs);
    var best = { score: -1, start: pos, speed: c.speed };
    for (var ds = -0.006; ds <= 0.006 + 1e-9; ds += 0.002) {
      var s = c.speed + ds, t = chirpTemplate(fs, s, MARK), L = t[0].length;
      var seg = new Float64Array(L + 2 * M);
      x.read(pos - M, seg.length, seg);
      for (var p = 0; p <= 2 * M; p++) {
        var ar = 0, ai = 0;
        for (var j = 0; j < L; j++) { var v = seg[p + j]; ar += v * t[0][j]; ai -= v * t[1][j]; }
        var sc = Math.sqrt(ar * ar + ai * ai) / Math.sqrt(L);
        if (sc > best.score) best = { score: sc, start: pos - M + p, speed: s };
      }
    }
    this.pending.push({ start: best.start, speed: best.speed, rho: c.rho, header: null });
    this.onEvent({ type: "whoop", start: best.start / fs, rho: c.rho, speed: best.speed });
  };

  /** Read any found message whose audio has fully arrived. */
  Listener.prototype._work = function (final) {
    var fs = this.fs, end = this.x.end(), src = this.x;
    for (var k = 0; k < this.pending.length; k++) {
      var p = this.pending[k];
      if (p.done) continue;
      if (p.start < this.busyUntil) { p.done = true; continue; }
      if (!p.cands) {
        // 1. wait for every voice's header, then rank the voices by how
        //    clearly their tones stand out, and read the header in each
        var ready = final || this.voices.every(function (v) {
          return end >= needEnd(fs, p.start, p.speed, v, probeSlots(v));
        });
        if (!ready) continue;
        var ranked = this.voices.map(function (v) {
          var b = bestSpeed(src, fs, p.start, p.speed, v, probeSlots(v));
          return { c: b[0], sp: b[1], v: v };
        }).sort(function (a, b) { return b.c - a.c || (a.v.name < b.v.name ? 1 : -1); });
        p.cands = [];
        p.error = "header unreadable";
        ranked.forEach(function (r) {
          try { p.cands.push({ v: r.v, h: readHeader(src, fs, p.start, r.sp, r.v) }); }
          catch (e) { if (!e.decode) throw e; }
        });
        if (!p.cands.length) { this._fail(p); continue; }
      }
      // 2. read the body in each voice whose header made sense, best voice
      //    first (waiting for its audio); the first that passes every check wins
      for (var c = 0; c < p.cands.length && !p.done; c++) {
        var cd = p.cands[c];
        if (cd.tried) continue;
        var need = needEnd(fs, p.start, cd.h.sp, cd.v, cd.h.total);
        // Once the best-ranked voice has failed, the other voices' headers
        // (noise passes them by chance, claiming long messages) get at most
        // FALLBACK_WAIT more seconds of audio. Waiting longer held back
        // "say again, slower" until the sender had given up on an answer.
        if (p.bestFailedEnd !== undefined && need > p.bestFailedEnd + FALLBACK_WAIT * fs) { cd.tried = true; continue; }
        if (!final && end < need) break;
        cd.tried = true;
        var r = readBody(src, fs, p.start, cd.h, cd.v);
        if (r.text === null) {
          if (!p.firstErr) p.firstErr = r.error;
          if (p.bestFailedEnd === undefined) p.bestFailedEnd = need;
          continue;
        }
        p.done = true;
        r.start = Math.round(p.start / fs * 1e4) / 1e4;
        r.whoop = Math.round(p.rho * 100) / 100;
        this.busyUntil = needEnd(fs, p.start, cd.h.sp, cd.v, cd.h.total);
        this.results.push(r);
        this.onMessage(r);
      }
      if (!p.done && p.cands.every(function (q) { return q.tried; })) {
        p.error = p.firstErr || p.error;
        this._fail(p);
      }
    }
    this.pending = this.pending.filter(function (q) { return !q.done; });
  };

  Listener.prototype._fail = function (p) {
    p.done = true;
    this.onEvent({ type: "fail", start: Math.round(p.start / this.fs * 1e4) / 1e4, error: p.error });
  };

  Listener.prototype._trim = function () {
    var keepFrom = this.x.end() - this.keep;
    keepFrom = Math.min(keepFrom, this.nextM * this.q - this.D - 1);
    if (this.cand) keepFrom = Math.min(keepFrom, this.cand.i * this.q - this.fs);
    this.pending.forEach(function (p) { keepFrom = Math.min(keepFrom, p.start - 64); });
    // copying is cheap but not free: only tidy up when there is a lot to drop
    if (keepFrom - this.x.base > this.x.a.length / 2) this.x.trim(keepFrom);
    var yFrom = Math.min(this.blockAt, this.onControl ? this.cAt : Infinity) - 16;
    if (yFrom - this.y.base > this.y.a.length / 2) this.y.trim(yFrom);
  };

  /** Decode a whole recording; returns every message found. Leave
   * voiceName out to accept any voice. */
  function decodeSamples(x, fs, voiceName, opts) {
    var out = [], L = new Listener(fs, Object.assign({}, opts || {}, { voice: voiceName,
      onMessage: function (r) { out.push(r); } }));
    var step = 4096;
    for (var i = 0; i < x.length; i += step) L.push(x.subarray(i, i + step));
    L.flush();
    return out;
  }

  /** Every control signal in a whole recording: [{kind, start, score}]. */
  function findControls(x, fs) {
    var out = [], L = new Listener(fs, { onControl: function (c) { out.push(c); } });
    for (var i = 0; i < x.length; i += 4096) L.push(x.subarray(i, i + 4096));
    L.flush();
    return out;
  }

  // ------------------------------------------------------------ WAV

  /** Read a WAV file (PCM 8/16/24/32-bit or float, any channels) to mono. */
  function readWav(bytes) {
    var u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
    var dv = new DataView(u8.buffer, u8.byteOffset, u8.byteLength);
    function tag(o) { return String.fromCharCode(u8[o], u8[o + 1], u8[o + 2], u8[o + 3]); }
    if (u8.length < 12 || tag(0) !== "RIFF" || tag(8) !== "WAVE") throw new Error("not a WAV file");
    var o = 12, fmt = null, data = null;
    while (o + 8 <= u8.length) {
      var id = tag(o), size = dv.getUint32(o + 4, true), body = o + 8;
      if (id === "fmt ") {
        fmt = { format: dv.getUint16(body, true), ch: dv.getUint16(body + 2, true),
          fs: dv.getUint32(body + 4, true), bits: dv.getUint16(body + 14, true) };
        if (fmt.format === 0xFFFE && size >= 26) fmt.format = dv.getUint16(body + 24, true);
      } else if (id === "data") {
        data = [body, Math.min(size, u8.length - body)];
      }
      o = body + size + (size & 1);
    }
    if (!fmt || !data) throw new Error("WAV file has no audio");
    var bps = fmt.bits / 8, frame = bps * fmt.ch, n = Math.floor(data[1] / frame);
    var x = new Float32Array(n);
    for (var i = 0; i < n; i++) {
      var acc = 0;
      for (var c = 0; c < fmt.ch; c++) {
        var p = data[0] + i * frame + c * bps, s;
        if (fmt.format === 3) s = bps === 8 ? dv.getFloat64(p, true) : dv.getFloat32(p, true);
        else if (bps === 1) s = (u8[p] - 128) / 128;
        else if (bps === 2) s = dv.getInt16(p, true) / 32767;
        else if (bps === 3) s = ((u8[p] | (u8[p + 1] << 8) | (u8[p + 2] << 16)) << 8 >> 8) / 8388607;
        else s = dv.getInt32(p, true) / 2147483647;
        acc += s;
      }
      x[i] = acc / fmt.ch;
    }
    return { fs: fmt.fs, x: x };
  }

  /** 16-bit mono WAV, rounded like robotones.write_wav (towards zero). */
  function writeWav(x, fs) {
    var n = x.length, buf = new ArrayBuffer(44 + 2 * n), dv = new DataView(buf);
    function str(o, s) { for (var i = 0; i < s.length; i++) dv.setUint8(o + i, s.charCodeAt(i)); }
    str(0, "RIFF"); dv.setUint32(4, 36 + 2 * n, true); str(8, "WAVE");
    str(12, "fmt "); dv.setUint32(16, 16, true); dv.setUint16(20, 1, true); dv.setUint16(22, 1, true);
    dv.setUint32(24, fs, true); dv.setUint32(28, fs * 2, true); dv.setUint16(32, 2, true);
    dv.setUint16(34, 16, true); str(36, "data"); dv.setUint32(40, 2 * n, true);
    for (var i = 0; i < n; i++) dv.setInt16(44 + 2 * i, Math.trunc(Math.max(-1, Math.min(1, x[i])) * 32767), true);
    return new Uint8Array(buf);
  }

  return {
    squash: squash, unsquash: unsquash, pack: pack, unpack: unpack,
    crc8: crc8, crc16: crc16, RSCodec: RSCodec,
    frameBits: frameBits, encode: encode, duration: duration,
    Listener: Listener, decodeSamples: decodeSamples,
    readWav: readWav, writeWav: writeWav,
    VOICES: VOICES, FS: FS, getVoice: getVoice, LADDER: LADDER,
    encodeControl: encodeControl, controlDuration: controlDuration, findControls: findControls,
    CONTROL_KINDS: CONTROL_KINDS,
  };
});
