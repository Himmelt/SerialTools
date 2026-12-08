// 把矢量 SVG 渲染成多尺寸 PNG。
//
// 用法：
//   node render.mjs <svg路径> <输出目录> [尺寸...]
//
// 每个尺寸直接以该分辨率渲染矢量图（而不是缩放大图），
// 这样 16px 这种小尺寸才能保持边缘干净。
import { Resvg } from '@resvg/resvg-js';
import { mkdirSync, writeFileSync, readFileSync } from 'node:fs';
import { basename, resolve } from 'node:path';

const [, , svgArg, outArg, ...sizeArgs] = process.argv;

if (!svgArg || !outArg) {
  console.error('用法: node render.mjs <svg路径> <输出目录> [尺寸...]');
  process.exit(1);
}

const svgPath = resolve(svgArg);
const outDir = resolve(outArg);
const sizes = sizeArgs.length ? sizeArgs.map(Number) : [16, 20, 24, 32, 40, 48, 64, 96, 128, 256, 512];

mkdirSync(outDir, { recursive: true });

const stem = basename(svgPath).replace(/\.svg$/i, '');

for (const size of sizes) {
  const resvg = new Resvg(readFileSync(svgPath), {
    fitTo: { mode: 'width', value: size },
    font: { loadSystemFonts: false },
  });
  const png = resvg.render().asPng();
  const outFile = resolve(outDir, `${stem}-${size}.png`);
  writeFileSync(outFile, png);
  console.log(`${outFile}  (${size}x${size}, ${png.length} bytes)`);
}
