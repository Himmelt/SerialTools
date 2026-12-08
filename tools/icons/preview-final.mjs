// 生成最终交付预览：新图标在浅色 / 深色背景下、多个尺寸下的效果。
import { Resvg } from '@resvg/resvg-js';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { PNG } from 'pngjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const OUT = path.join(HERE, 'preview');
fs.mkdirSync(OUT, { recursive: true });

const SVG = path.resolve(HERE, '../../src-tauri/icons/icon.svg');

function render(size) {
  const resvg = new Resvg(fs.readFileSync(SVG), {
    fitTo: { mode: 'width', value: size },
    font: { loadSystemFonts: false },
  });
  return PNG.sync.read(resvg.render().asPng());
}

const SMALL = [16, 24, 32, 48, 64, 128];
const BIG = 256;
const PAD = 28;
const W = PAD + BIG + 34 + SMALL.reduce((a, s) => a + s + 26, 0) + PAD;
const H = PAD + BIG + PAD;

const sheet = new PNG({ width: W, height: H });
for (let i = 0; i < sheet.data.length; i += 4) {
  sheet.data[i] = 0xf4; sheet.data[i + 1] = 0xf5; sheet.data[i + 2] = 0xf9; sheet.data[i + 3] = 255;
}

function blit(src, dx, dy) {
  for (let y = 0; y < src.height; y++) {
    for (let x = 0; x < src.width; x++) {
      const si = (y * src.width + x) << 2;
      const a = src.data[si + 3] / 255;
      if (a === 0) continue;
      const di = ((dy + y) * W + (dx + x)) << 2;
      sheet.data[di] = Math.round(src.data[si] * a + sheet.data[di] * (1 - a));
      sheet.data[di + 1] = Math.round(src.data[si + 1] * a + sheet.data[di + 1] * (1 - a));
      sheet.data[di + 2] = Math.round(src.data[si + 2] * a + sheet.data[di + 2] * (1 - a));
    }
  }
}

blit(render(BIG), PAD, PAD);

let x = PAD + BIG + 34;
for (const size of SMALL) {
  blit(render(size), x, PAD + (BIG - size) / 2);
  x += size + 26;
}

const outFile = path.join(OUT, 'final.png');
fs.writeFileSync(outFile, PNG.sync.write(sheet));
console.log(outFile, `${W}x${H}`);
