import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { proseRules } from '../../../couch-prose/load.mjs';

const readPackageJson = (relative) => JSON.parse(readFileSync(new URL(`../../${relative}`, import.meta.url), 'utf8'));

export const SHARED_PROSE = fileURLToPath(new URL('../../../couch-prose/', import.meta.url));

function withSharedProse(rules) {
  const shared = new Map(proseRules().map((rule) => [rule.id, rule]));
  const merged = rules.map((rule) => {
    const source = shared.get(rule.id);
    if (!source) return rule;
    const unused = new Map(source.patterns.map((pattern) => [pattern.id, pattern.re]));
    const patterns = rule.patterns.map(({ use, ...binding }) => {
      const re = unused.get(use);
      if (!re) throw new Error(`${rule.id}: unknown or repeated shared pattern "${use}"`);
      unused.delete(use);
      return { re, ...binding };
    });
    if (unused.size) throw new Error(`${rule.id}: shared patterns not used: ${[...unused.keys()].join(', ')}`);
    return { ...rule, purpose: source.purpose, patterns };
  });
  const missing = [...shared.keys()].filter((id) => !rules.some((rule) => rule.id === id));
  if (missing.length) throw new Error(`shared rules not registered: ${missing.join(', ')}`);
  return merged;
}

let loaded;

export function loadRules() {
  loaded ??= load();
  return loaded;
}

async function load() {
  const registry = readPackageJson('rules/rules.json');
  const rules = withSharedProse(registry.groups.flatMap((group) => readPackageJson(`rules/groups/${group}.json`)));
  const profile = readPackageJson('rules/profiles/default.json');
  const principles = new Set(registry.principles.map((p) => p.id));
  const modules = new Map();
  const checkers = new Map();
  for (const rule of rules) {
    if (checkers.has(rule.id)) throw new Error(`duplicate rule: ${rule.id}`);
    if (!principles.has(rule.principle)) throw new Error(`${rule.id}: unknown principle "${rule.principle}"`);
    const match = /^([a-z][a-z-]*)\.([A-Za-z_][A-Za-z0-9_]*)$/.exec(rule.checker);
    if (!match) throw new Error(`${rule.id}: invalid checker name "${rule.checker}"`);
    if (!modules.has(match[1])) {
      try {
        modules.set(match[1], await import(new URL(`./${match[1]}.mjs`, import.meta.url)));
      } catch (error) {
        throw new Error(`${rule.id}: checker module "${match[1]}" failed to load: ${error.message}`);
      }
    }
    const checker = modules.get(match[1])[match[2]];
    if (typeof checker !== 'function') throw new Error(`${rule.id}: checker "${rule.checker}" is not exported`);
    checkers.set(rule.id, checker);
  }
  for (const id of profile.required) {
    if (!checkers.has(id)) throw new Error(`profile ${profile.id}: unknown required rule ${id}`);
  }
  return { version: registry.version, principles: registry.principles, rules, profile, checkers };
}
