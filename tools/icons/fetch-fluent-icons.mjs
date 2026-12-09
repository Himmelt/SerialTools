/**
 * 拉取 Office 365 / Fluent UI 界面图标。
 *
 * 来源：微软官方 @fluentui/svg-icons（MIT），与 Office 365 网页/桌面端同一套图标。
 * 用法：cd tools/icons && npm run icons:fluent
 *
 * 会把选中的 SVG 复制到 tools/icons/fluent/，并生成 manifest.json 记录版本与映射。
 * 原始 npm 包缓存到 tools/icons/.fluent-cache/（已 gitignore）。
 */
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const VERSION = '1.1.347';
const REGISTRY = 'https://registry.npmmirror.com';

/** 输出文件名 -> npm 包内文件名 */
const ICONS = {
  'plug-connected.svg': 'plug_connected_24_regular.svg',
  'globe.svg': 'globe_24_regular.svg',
  'history.svg': 'history_24_regular.svg',
  'settings.svg': 'settings_24_regular.svg',
  'add.svg': 'add_24_regular.svg',
};

const root = path.dirname(fileURLToPath(import.meta.url));
const cache = path.join(root, '.fluent-cache');
const out = path.join(root, 'fluent');
fs.mkdirSync(cache, { recursive: true });
fs.mkdirSync(out, { recursive: true });

const npm = process.platform === 'win32' ? 'npm.cmd' : 'npm';
const expected = path.join(cache, `fluentui-svg-icons-${VERSION}.tgz`);

if (!fs.existsSync(expected)) {
  console.log(`下载 @fluentui/svg-icons@${VERSION} ...`);
  execFileSync(
    npm,
    ['pack', `@fluentui/svg-icons@${VERSION}`, '--pack-destination', cache, `--registry=${REGISTRY}`],
    { stdio: 'inherit', shell: process.platform === 'win32' }
  );
}

const tarball = fs.existsSync(expected)
  ? expected
  : fs
      .readdirSync(cache)
      .filter((f) => f.endsWith('.tgz'))
      .map((f) => path.join(cache, f))
      .sort()
      .pop();
if (!tarball) throw new Error('没有找到 @fluentui/svg-icons 的 tgz 包');

console.log(`解压 ${path.basename(tarball)} ...`);
execFileSync('tar', ['-xzf', path.basename(tarball)], { cwd: cache, stdio: 'inherit' });

for (const [target, source] of Object.entries(ICONS)) {
  const from = path.join(cache, 'package', 'icons', source);
  if (!fs.existsSync(from)) throw new Error(`图标不存在：${source}`);
  fs.copyFileSync(from, path.join(out, target));
  console.log(`  ${source} -> fluent/${target}`);
}

fs.writeFileSync(
  path.join(out, 'manifest.json'),
  `${JSON.stringify(
    {
      package: '@fluentui/svg-icons',
      version: VERSION,
      license: 'MIT',
      source: 'https://github.com/microsoft/fluentui-system-icons',
      icons: ICONS,
    },
    null,
    2
  )}\n`,
  'utf8'
);

console.log(`\n完成：${out}`);
