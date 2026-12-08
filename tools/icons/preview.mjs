// 把候选方案渲染成大图 + 各尺寸缩略，拼成一张对比图，方便肉眼挑选。
import { Resvg } from '@resvg/resvg-js';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { PNG } from 'pngjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const CAND = path.join(HERE, 'candidates');
const OUT = path.join(HERE, 'preview');
fs.mkdirSync(OUT, { recursive: true });

const names = fs.readdirSync(CAND).filter((f) => f.endsWith('.svg')).map((f) => f.replace(/\.svg$/, ''));
const THUMBS = [16, 24, 32, 48];

function render(svgPath, size) {
  const resvg = new Resvg(fs.readFileSync(svgPath), {
    fitTo: { mode: 'width', value: size },
    font: { loadSystemFonts: false },
  });
  return PNG.sync.read(resvg.render().asPng());
}

const CELL = 150;   // 每个缩略图格子的边长
const GAP = 14;
const LABEL_W = 190;
const BIG = 190;

const cols = 1 + THUMBS.length;
const rowH = BIG + GAP + 34;
const W = LABEL_W + cols * (CELL + GAP) + GAP;
const H = names.length * (rowH + GAP) + GAP;

const sheet = new PNG({ width: W, height: H });
// 背景：中性浅灰，方便看清图标本体
for (let i = 0; i < sheet.data.length; i += 4) {
  sheet.data[i] = 0xee; sheet.data[i + 1] = 0xef; sheet.data[i + 2] = 0xf2; sheet.data[i + 3] = 255;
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
      sheet.data[di + 3] = 255;
    }
  }
}

// 5x7 点阵字形，用来在对比图上写标签
const FONT = {
  A: ['01110','10001','10001','11111','10001','10001','10001'],
  B: ['11110','10001','10001','11110','10001','10001','11110'],
  C: ['01111','10000','10000','10000','10000','10000','01111'],
  D: ['11110','10001','10001','10001','10001','10001','11110'],
  E: ['11111','10000','10000','11110','10000','10000','11111'],
  F: ['11111','10000','10000','11110','10000','10000','10000'],
  G: ['01111','10000','10000','10111','10001','10001','01111'],
  H: ['10001','10001','10001','11111','10001','10001','10001'],
  I: ['11111','00100','00100','00100','00100','00100','11111'],
  J: ['00111','00010','00010','00010','00010','10010','01100'],
  K: ['10001','10010','10100','11000','10100','10010','10001'],
  L: ['10000','10000','10000','10000','10000','10000','11111'],
  M: ['10001','11011','10101','10101','10001','10001','10001'],
  N: ['10001','11001','10101','10011','10001','10001','10001'],
  O: ['01110','10001','10001','10001','10001','10001','01110'],
  P: ['11110','10001','10001','11110','10000','10000','10000'],
  Q: ['01110','10001','10001','10001','10101','10010','01101'],
  R: ['11110','10001','10001','11110','10100','10010','10001'],
  S: ['01111','10000','10000','01110','00001','00001','11110'],
  T: ['11111','00100','00100','00100','00100','00100','00100'],
  U: ['10001','10001','10001','10001','10001','10001','01110'],
  V: ['10001','10001','10001','10001','10001','01010','00100'],
  W: ['10001','10001','10001','10101','10101','11011','10001'],
  X: ['10001','10001','01010','00100','01010','10001','10001'],
  Y: ['10001','10001','01010','00100','00100','00100','00100'],
  Z: ['11111','00001','00010','00100','01000','10000','11111'],
  '-': ['00000','00000','00000','11111','00000','00000','00000'],
  ' ': ['00000','00000','00000','00000','00000','00000','00000'],
};

function text(str, dx, dy, scale = 2, color = [0x33, 0x39, 0x4a]) {
  let cx = dx;
  for (const ch of str.toUpperCase()) {
    const glyph = FONT[ch] || FONT[' '];
    for (let r = 0; r < 7; r++) {
      for (let c = 0; c < 5; c++) {
        if (glyph[r][c] !== '1') continue;
        for (let sy = 0; sy < scale; sy++) {
          for (let sx = 0; sx < scale; sx++) {
            const px = cx + c * scale + sx;
            const py = dy + r * scale + sy;
            if (px >= 0 && px < W && py >= 0 && py < H) {
              const di = (py * W + px) << 2;
              sheet.data[di] = color[0];
              sheet.data[di + 1] = color[1];
              sheet.data[di + 2] = color[2];
            }
          }
        }
      }
    }
    cx += 6 * scale;
  }
}

names.forEach((name, row) => {
  const y = GAP + row * (rowH + GAP);
  const svgPath = path.join(CAND, `${name}.svg`);

  text(name, GAP, y + BIG / 2 - 14, 2);

  // 大图
  const big = render(svgPath, BIG);
  blit(big, LABEL_W, y);

  // 小尺寸缩略（放大 4 倍看清细节）
  THUMBS.forEach((size, i) => {
    const small = render(svgPath, size);
    const zoom = Math.max(1, Math.floor(CELL / size / 1.6));
    const up = new PNG({ width: small.width * zoom, height: small.height * zoom });
    for (let yy = 0; yy < up.height; yy++) {
      for (let xx = 0; xx < up.width; xx++) {
        const si = (Math.floor(yy / zoom) * small.width + Math.floor(xx / zoom)) << 2;
        const di = (yy * up.width + xx) << 2;
        up.data[di] = small.data[si];
        up.data[di + 1] = small.data[si + 1];
        up.data[di + 2] = small.data[si + 2];
        up.data[di + 3] = small.data[si + 3];
      }
    }
    blit(up, LABEL_W + BIG + GAP + i * (CELL + GAP) + (CELL - up.width) / 2, y + (BIG - up.height) / 2);
    text(`${size}PX`, LABEL_W + BIG + GAP + i * (CELL + GAP), y + BIG + 6, 1);
  });
});

const outFile = path.join(OUT, 'candidates.png');
fs.writeFileSync(outFile, PNG.sync.write(sheet));
console.log(outFile, `${W}x${H}`);
