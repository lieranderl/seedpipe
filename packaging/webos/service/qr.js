// The text a phone scans, as a QR code. One kind only (ISO/IEC 18004):
// version 4, 33 by 33 modules, error correction M, bytes, mask 0. It holds 62
// bytes, and the console's address with a one-time code needs 45 at most.
// ES5 and Node 0.12 only: the TVs up to webOS 4 have nothing newer. The app's
// page has a copy (build.sh), which must work without the service.
'use strict';

var SIZE = 33;
var DATA = 64; // bytes of data, in two blocks
var CHECK = 18; // bytes of error correction for each block

// Products in the field of 256 elements that the error correction counts in.
function times(a, b) {
  var product = 0;
  for (; b; b >>= 1) {
    if (b & 1) product ^= a;
    a = a << 1 ^ (a & 128 ? 0x11d : 0);
  }
  return product;
}

// The remainder of `block` by the polynomial with the roots 2^0 to 2^17.
function check(block) {
  var divisor = [1];
  var root = 1;
  var i;
  for (i = 0; i < CHECK; i++) {
    divisor.push(0);
    for (var j = divisor.length - 1; j > 0; j--) divisor[j] ^= times(divisor[j - 1], root);
    root = times(root, 2);
  }
  var rest = block.concat(divisor.slice(1).map(function () { return 0; }));
  for (i = 0; i < block.length; i++) {
    var factor = rest[i];
    divisor.forEach(function (value, k) { rest[i + k] ^= times(value, factor); });
  }
  return rest.slice(block.length);
}

// The text's bytes with the two blocks' bytes in turns.
function codewords(text) {
  var bytes = unescape(encodeURIComponent(text)).split('').map(function (c) { return c.charCodeAt(0); });
  if (bytes.length > DATA - 2) return null;
  // Four bits say "bytes", eight how many, four end them.
  var data = [];
  var half = 4;
  [bytes.length].concat(bytes, 0).forEach(function (byte) {
    data.push(half << 4 | byte >> 4);
    half = byte & 15;
  });
  for (var filler = 0xec; data.length < DATA; filler ^= 0xec ^ 0x11) data.push(filler);
  var blocks = [data.slice(0, DATA / 2), data.slice(DATA / 2, DATA)];
  var all = [];
  [blocks, blocks.map(check)].forEach(function (pair) {
    pair[0].forEach(function (byte, i) { all.push(byte, pair[1][i]); });
  });
  return all;
}

// Rows of 1 for dark and 0 for light, or null for a text too long.
function qr(text) {
  var words = codewords(text);
  if (!words) return null;
  var rows = [];
  for (var i = 0; i < SIZE; i++) rows.push([]);

  // Squares in one another around a middle: `rings` tells which are dark.
  function squares(x, y, rings) {
    for (var dy = 1 - rings.length; dy < rings.length; dy++) {
      for (var dx = 1 - rings.length; dx < rings.length; dx++) {
        var row = rows[y + dy];
        if (row && x + dx >= 0 && x + dx < SIZE) row[x + dx] = rings[Math.max(Math.abs(dx), Math.abs(dy))];
      }
    }
  }
  [[3, 3], [SIZE - 4, 3], [3, SIZE - 4]].forEach(function (corner) {
    squares(corner[0], corner[1], [true, true, false, true, false]);
  });
  squares(26, 26, [true, false, true]);
  for (i = 8; i < SIZE - 8; i++) rows[6][i] = rows[i][6] = i % 2 === 0;

  // Error correction M and mask 0, twice; always the same 15 bits.
  '101010000010010'.split('').forEach(function (bit, n) {
    var dark = bit === '1';
    if (n < 8) rows[8][n < 6 ? n : n + 1] = dark;
    if (n > 6) rows[8][SIZE - 15 + n] = dark;
    if (n < 7) rows[SIZE - 1 - n][8] = dark;
    if (n > 7) rows[n === 8 ? 7 : 14 - n][8] = dark;
  });
  rows[SIZE - 8][8] = true;

  // The data goes up and down in columns of two, from the right.
  var bits = 0;
  for (var right = SIZE - 1; right > 0; right -= 2) {
    if (right === 6) right = 5; // the dotted line
    for (i = 0; i < SIZE; i++) {
      var up = (right + 1 & 2) === 0;
      var y = up ? SIZE - 1 - i : i;
      for (var x = right; x > right - 2; x--) {
        if (rows[y][x] !== undefined) continue;
        var word = words[bits >> 3];
        var one = word !== undefined && (word >> 7 - (bits & 7) & 1) === 1;
        rows[y][x] = one !== ((x + y) % 2 === 0);
        bits++;
      }
    }
  }
  return rows.map(function (row) {
    return row.map(function (dark) { return dark ? 1 : 0; }).join('');
  });
}

if (typeof module === 'object') module.exports = qr;
