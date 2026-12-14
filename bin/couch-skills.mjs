#!/usr/bin/env node
import { spawnSync } from 'node:child_process';
import { chmodSync, copyFileSync, cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readlinkSync, renameSync, rmSync, symlinkSync } from 'node:fs';
import { createRequire } from 'node:module';
import { homedir } from 'node:os';
import { basename, dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const RUST_SKILLS = ['couch-handover', 'couch-toss'];
const SKILLS = ['couch-review', 'couch-report', 'couch-prose', 'couch-proxy', ...RUST_SKILLS];
const COPIED = ['package.json', 'LICENSE', 'couch-comments', ...SKILLS];
const USAGE = `usage: couch-skills install [${SKILLS.join('|')} ...]`;

const source = fileURLToPath(new URL('..', import.meta.url));
const claude = join(homedir(), '.claude');
const target = join(claude, 'couch-skills');
const skillsDir = join(claude, 'skills');

function fail(message) {
  console.error(`error: ${message}`);
  process.exit(1);
}

function run(args) {
  const { status, error } = spawnSync(process.execPath, args, { stdio: 'inherit' });
  if (error) throw error;
  if (status !== 0) throw new Error(`command failed: node ${args.join(' ')}`);
}

const stat = (path) => lstatSync(path, { throwIfNoEntry: false });

function isOurLink(skill) {
  const link = join(skillsDir, skill);
  return Boolean(stat(link)?.isSymbolicLink()) && resolve(skillsDir, readlinkSync(link)) === join(target, skill);
}

function isOurTarget() {
  const manifest = join(target, 'package.json');
  return existsSync(manifest) && JSON.parse(readFileSync(manifest, 'utf8')).name === 'couch-skills';
}

function skillBinary(skill) {
  const name = `${skill}-${process.platform}-${process.arch}`;
  try {
    return createRequire(import.meta.url).resolve(`${name}/bin/${skill}`);
  } catch {
    return fail(`the ${skill} binary package ${name} is not installed. Name the other skills to install without it.\n${USAGE}`);
  }
}

function copyPackage(staging) {
  const isShipped = (path) => !relative(source, path).split('/').some((part) => ['node_modules', 'target', 'tests', '.DS_Store'].includes(part));
  for (const name of COPIED) cpSync(join(source, name), join(staging, name), { recursive: true, filter: isShipped });
}

function installReport(staging) {
  const report = join(staging, 'couch-report');
  const npm = process.env.npm_execpath ?? join(dirname(process.execPath), '../lib/node_modules/npm/bin/npm-cli.js');
  run([npm, '--prefix', report, 'ci', '--no-audit', '--no-fund']);
  run([join(report, 'node_modules/playwright-core/cli.js'), 'install', 'chromium-headless-shell']);
}

function installBinary(staging, skill, binary) {
  const bin = join(staging, skill, 'bin');
  mkdirSync(bin, { recursive: true });
  copyFileSync(binary, join(bin, skill));
  chmodSync(join(bin, skill), 0o755);
}

function replaceTarget(staging) {
  const previous = `${staging}-previous`;
  const hadTarget = existsSync(target);
  if (hadTarget) renameSync(target, previous);
  try {
    renameSync(staging, target);
  } catch (error) {
    if (hadTarget) renameSync(previous, target);
    throw error;
  }
  rmSync(previous, { recursive: true, force: true });
}

function install(requested) {
  const unknown = requested.filter((name) => !SKILLS.includes(name));
  if (unknown.length) fail(`unknown skill: ${unknown.join(', ')}\n${USAGE}`);
  if (Number(process.versions.node.split('.')[0]) < 24) fail(`Node.js 24 or later is required (found ${process.versions.node})`);

  const chosen = requested.length ? requested : SKILLS;
  const conflicts = chosen.filter((skill) => stat(join(skillsDir, skill)) && !isOurLink(skill));
  if (conflicts.length) fail(`these already exist and were not created by this installer:\n${conflicts.map((skill) => `  ${join(skillsDir, skill)}`).join('\n')}\nMove or remove them, then run the command again. Nothing was changed.`);
  if (stat(target) && !isOurTarget()) fail(`${target} exists and is not a couch-skills install. Nothing was changed.`);

  const active = SKILLS.filter((skill) => chosen.includes(skill) || isOurLink(skill));
  const binaries = RUST_SKILLS.filter((skill) => active.includes(skill)).map((skill) => [skill, skillBinary(skill)]);

  mkdirSync(skillsDir, { recursive: true });
  const staging = mkdtempSync(join(claude, `.${basename(target)}-`));
  try {
    copyPackage(staging);
    if (active.includes('couch-report')) installReport(staging);
    for (const [skill, binary] of binaries) installBinary(staging, skill, binary);
    replaceTarget(staging);
  } catch (error) {
    rmSync(staging, { recursive: true, force: true });
    fail(error.message);
  }

  for (const skill of active) {
    if (!isOurLink(skill)) symlinkSync(join(target, skill), join(skillsDir, skill));
    console.log(`installed ${join(skillsDir, skill)}`);
  }
}

const [command, ...args] = process.argv.slice(2);
if (command !== 'install') {
  console.log(USAGE);
  process.exit(['--help', '-h', undefined].includes(command) ? 0 : 1);
}
install(args);
