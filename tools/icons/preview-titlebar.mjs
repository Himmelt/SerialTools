// 渲染标题栏里的矢量标记，在真实使用尺寸下检查是否清晰。
import { Resvg } from '@resvg/resvg-js';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { PNG } from 'pngjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const OUT = path.join(HERE, 'preview');
fs.mkdirSync(OUT, { recursive: true });

// 与 TitleBar.tsx 里的标记保持一致
const MARK = `
<svg xmlns="http://www.w3.org/2000/svg" viewBox="118 118 276 276">
  <path d="M344 158 H176 V256 H336 V354 H168"
        fill="none" stroke="#FFFFFF" stroke-width="62"
        stroke-linecap="round" stroke-linejoin="round"/>
</svg>`;

const SIZES = [22, 44, 88];
const CELL = 120;
const W = SIZES.length * CELL + 20;
const H = CELL + 20;
const sheet = new PNG({ width: W, height: H });

for (let i = 0; i < sheet.data.length; i += 4) {
  sheet.data[i] = 0x5b; sheet.data[i + 1] = 0x4b; sheet.data[i + 2] = 0xe0; sheet.data[i + 3] = 255;
}

SIZES.forEach((size, i) => {
  const resvg = new Resvg(MARK, { fitTo: { mode: 'width', value: size }, font: { loadSystemFonts: false } });
  const src = PNG.sync.read(resvg.render().asPng());
  const dx = 10 + i * CELL + (CELL - size) / 2;
  const dy = 10 + (CELL - size) / 2;
  for (let y = 0; y < src.height; y++) {
    for (let x = 0; x < src.width; x++) {
      const si = (y * src.width + x) << 2;
      const a = src.data[si + 3] / 255;
      const di = ((dy + y) * W + (dx + x)) << 2;
      sheet.data[di] = Math.round(src.data[si] * a + sheet.data[di] * (1 - a));
      sheet.data[di + 1] = Math.round(src.data[si + 1] * a + sheet.data[di + 1] * (1 - a));
      sheet.data[di + 2] = Math.round(src.data[si + 2] * a + sheet.data[di + 2] * (1 - a));
    }
  }
});

const outFile = path.join(OUT, 'titlebar-mark.png');
fs.writeFileSync(outFile, PNG.sync.write(sheet));
console.log(outFile, `${W}x${H}`);
