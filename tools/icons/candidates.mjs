// 候选图标设计稿：每种方案都是一张 512x512 的 SVG，用于对比挑选。
// 选定后把最终稿移到 src-tauri/icons/icon.svg。
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const OUT = path.join(HERE, 'candidates');

const tile = (id, from, to, rx = 112) => `
  <defs>
    <linearGradient id="${id}" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="${from}"/>
      <stop offset="1" stop-color="${to}"/>
    </linearGradient>
  </defs>
  <rect width="512" height="512" rx="${rx}" fill="url(#${id})"/>`;

const candidates = {};

// 1) 阶梯 S：把字母 S 画成数字方波（串口本身就是数字信号），一体两义
candidates['stepped-s'] = `
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512">
  ${tile('g1', '#7A6BF2', '#4A3BCB')}
  <path d="M340 160 H180 V256 H332 V352 H172"
        fill="none" stroke="#FFFFFF" stroke-width="52"
        stroke-linecap="round" stroke-linejoin="round"/>
</svg>`;

// 1b) 阶梯 S，加粗一点、拐角更圆，小尺寸更清楚
candidates['stepped-s-bold'] = `
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512">
  ${tile('g1b', '#7A6BF2', '#4A3BCB')}
  <path d="M344 158 H176 V256 H336 V354 H168"
        fill="none" stroke="#FFFFFF" stroke-width="64"
        stroke-linecap="round" stroke-linejoin="round"/>
</svg>`;

// 2) 方波信号：直接用数字方波表达"串流数据"
candidates['square-wave'] = `
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512">
  ${tile('g2', '#7A6BF2', '#4A3BCB')}
  <path d="M116 318 H180 V194 H256 V318 H332 V194 H396"
        fill="none" stroke="#FFFFFF" stroke-width="46"
        stroke-linecap="round" stroke-linejoin="round"/>
</svg>`;

// 3) DB9 串口接头：梯形 + 针脚，工业感最强
candidates['db9'] = `
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512">
  ${tile('g3', '#7A6BF2', '#4A3BCB')}
  <path d="M132 168 H380 L336 344 H176 Z"
        fill="none" stroke="#FFFFFF" stroke-width="40"
        stroke-linejoin="round"/>
  <circle cx="212" cy="238" r="15" fill="#FFFFFF"/>
  <circle cx="256" cy="238" r="15" fill="#FFFFFF"/>
  <circle cx="300" cy="238" r="15" fill="#FFFFFF"/>
  <circle cx="212" cy="290" r="15" fill="#FFFFFF"/>
  <circle cx="300" cy="290" r="15" fill="#FFFFFF"/>
</svg>`;

// 4) 插头 + 信号：圆角插头轮廓，内部一道方波
candidates['plug-wave'] = `
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512">
  ${tile('g4', '#7A6BF2', '#4A3BCB')}
  <rect x="196" y="120" width="120" height="272" rx="34"
        fill="none" stroke="#FFFFFF" stroke-width="40"/>
  <path d="M256 168 V232 H300 V296 H256 V344"
        fill="none" stroke="#FFFFFF" stroke-width="36"
        stroke-linecap="round" stroke-linejoin="round"/>
</svg>`;

// 5) 阶梯 S + 顶端高光：加一点体积感，避免纯平色显得廉价
candidates['stepped-s-sheen'] = `
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512">
  ${tile('g5', '#8577F5', '#493AC9')}
  <defs>
    <linearGradient id="sheen5" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#FFFFFF" stop-opacity="0.22"/>
      <stop offset="0.55" stop-color="#FFFFFF" stop-opacity="0"/>
    </linearGradient>
  </defs>
  <rect width="512" height="512" rx="112" fill="url(#sheen5)"/>
  <path d="M340 160 H180 V256 H332 V352 H172"
        fill="none" stroke="#FFFFFF" stroke-width="56"
        stroke-linecap="round" stroke-linejoin="round"/>
</svg>`;

fs.mkdirSync(OUT, { recursive: true });
for (const [name, svg] of Object.entries(candidates)) {
  fs.writeFileSync(path.join(OUT, `${name}.svg`), svg.trim());
  console.log(name);
}
