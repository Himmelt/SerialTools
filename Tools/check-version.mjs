#!/usr/bin/env node
// 发布前全仓版本一致性检查（纯 Node，跨平台）。
// 用法：
//   node Tools/check-version.mjs            # 只检查各声明版本互相一致
//   node Tools/check-version.mjs v1.2.3     # 额外校验：声明版本 == 预期 tag，且严格大于所有已有发布 tag

import { readFileSync, readdirSync, statSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const errors = [];
const declarations = [];

const read = (rel) => readFileSync(path.join(root, rel), 'utf8').replace(/^\uFEFF/, '');
const add = (file, label, version) => declarations.push({ file, label, version });

function parseTomlVersion(text, section) {
  let current = '';
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.replace(/#.*$/, '').trim();
    const header = /^\[([^\]]+)\]$/.exec(line);
    if (header) {
      current = header[1].trim();
      continue;
    }
    if (current !== section) continue;
    const match = /^version\s*=\s*"([^"]+)"/.exec(line);
    if (match) return match[1];
  }
  return null;
}

function parseCargoPackageVersion(text) {
  let current = '';
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.replace(/#.*$/, '').trim();
    const header = /^\[([^\]]+)\]$/.exec(line);
    if (header) {
      current = header[1].trim();
      continue;
    }
    if (current !== 'package') continue;
    if (/^version\.workspace\s*=\s*true$/.test(line)) return { workspace: true };
    const match = /^version\s*=\s*"([^"]+)"/.exec(line);
    if (match) return { workspace: false, version: match[1] };
  }
  return null;
}

function readJson(rel) {
  try {
    return JSON.parse(read(rel));
  } catch (error) {
    errors.push(`${rel} 解析失败：${error.message}`);
    return null;
  }
}

// 1. Cargo workspace 与各 crate
let workspaceVersion = null;
try {
  workspaceVersion = parseTomlVersion(read('Cargo.toml'), 'workspace.package');
  if (!workspaceVersion) errors.push('Cargo.toml 缺少 [workspace.package].version');
  else add('Cargo.toml', '[workspace.package].version', workspaceVersion);
} catch (error) {
  errors.push(`Cargo.toml 读取失败：${error.message}`);
}

for (const manifest of ['Core/Cargo.toml', 'GPUI/crates/app-gpui/Cargo.toml', 'Tauri2/src-tauri/Cargo.toml']) {
  try {
    const parsed = parseCargoPackageVersion(read(manifest));
    if (!parsed) {
      errors.push(`${manifest} 缺少 [package].version`);
    } else if (parsed.workspace) {
      if (workspaceVersion) add(manifest, '[package].version（继承 workspace）', workspaceVersion);
    } else {
      add(manifest, '[package].version', parsed.version);
    }
  } catch (error) {
    errors.push(`${manifest} 读取失败：${error.message}`);
  }
}

// 2. 前端与 Tauri 配置
const pkg = readJson('Tauri2/ui-react/package.json');
if (pkg) add('Tauri2/ui-react/package.json', 'version', pkg.version);

const lock = readJson('Tauri2/ui-react/package-lock.json');
if (lock) {
  add('Tauri2/ui-react/package-lock.json', 'version', lock.version);
  add('Tauri2/ui-react/package-lock.json', 'packages[""].version', lock.packages?.['']?.version);
}

const tauriConf = readJson('Tauri2/src-tauri/tauri.conf.json');
if (tauriConf) add('Tauri2/src-tauri/tauri.conf.json', 'version', tauriConf.version);

// 3. 禁止在源码里硬编码显示版本号
const hardcoded = [];
function walk(dir) {
  let entries;
  try {
    entries = readdirSync(path.join(root, dir));
  } catch {
    return;
  }
  for (const entry of entries) {
    const rel = path.posix.join(dir, entry);
    const full = path.join(root, rel);
    if (statSync(full).isDirectory()) {
      walk(rel);
      continue;
    }
    if (!/\.(rs|ts|tsx|js|jsx)$/.test(entry)) continue;
    const lines = readFileSync(full, 'utf8').split(/\r?\n/);
    lines.forEach((line, index) => {
      if (/版本\s*\d+\.\d+\.\d+/.test(line)) hardcoded.push(`${rel}:${index + 1}`);
    });
  }
}
for (const dir of ['Core/src', 'GPUI/crates/app-gpui/src', 'Tauri2/src-tauri/src', 'Tauri2/ui-react/src']) walk(dir);
if (hardcoded.length) errors.push(`发现硬编码版本号，请改为从包版本动态读取：${hardcoded.join(', ')}`);

// 4. 声明版本一致性
const validDeclarations = declarations.filter((item) => {
  if (typeof item.version === 'string' && item.version.trim()) return true;
  errors.push(`${item.file} 缺少 ${item.label}`);
  return false;
});
const declaredVersions = [...new Set(validDeclarations.map((item) => item.version))];
if (declaredVersions.length > 1) {
  const detail = validDeclarations.map((item) => `${item.file} (${item.label})=${item.version}`).join('；');
  errors.push(`全仓声明版本不一致：${detail}`);
}

// 5. 预期 tag：必须与声明版本一致，且严格大于所有已有 vX.Y.Z 发布 tag（只能增加，不能重复或回退）
const tagArg = process.argv[2];
let expected = null;
if (tagArg !== undefined) {
  const match = /^v(\d+)\.(\d+)\.(\d+)$/.exec(tagArg);
  if (!match) {
    console.error(`预期 tag 必须形如 vX.Y.Z：${tagArg}`);
    process.exit(1);
  }
  expected = {
    tag: match[0],
    version: `${match[1]}.${match[2]}.${match[3]}`,
    tuple: [Number(match[1]), Number(match[2]), Number(match[3])],
  };
  if (declaredVersions.length > 0) {
    for (const item of validDeclarations) {
      if (item.version !== expected.version) {
        errors.push(`${item.file} (${item.label})=${item.version}，与预期发布版本 ${expected.version} 不一致`);
      }
    }
  }

  let tags = [];
  try {
    tags = execFileSync('git', ['tag', '--list'], { cwd: root, encoding: 'utf8' })
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter(Boolean);
  } catch (error) {
    errors.push(`读取 git tag 失败：${error.message}`);
  }
  const compare = (a, b) => {
    for (let i = 0; i < 3; i += 1) {
      if (a[i] !== b[i]) return a[i] < b[i] ? -1 : 1;
    }
    return 0;
  };
  const releaseTags = [];
  for (const tag of tags) {
    const matchTag = /^v(\d+)\.(\d+)\.(\d+)$/.exec(tag);
    if (!matchTag || tag === expected.tag) continue;
    const tuple = [Number(matchTag[1]), Number(matchTag[2]), Number(matchTag[3])];
    releaseTags.push({ tag, tuple });
    if (compare(expected.tuple, tuple) <= 0) {
      errors.push(`预期版本 ${expected.tag} 必须严格大于已有发布标签 ${tag}（不允许重复发布或版本回退）`);
    }
  }
}

if (errors.length) {
  console.error('版本一致性检查失败：');
  for (const error of errors) console.error(` - ${error}`);
  process.exit(1);
}

const finalVersion = expected ? expected.version : declaredVersions[0];
console.log(`版本一致性检查通过：${finalVersion}（${validDeclarations.length} 处版本声明一致）`);
if (expected) console.log(`发布标签 ${expected.tag} 在各版本声明中一致，且严格大于所有已有发布标签`);
