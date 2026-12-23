// Usage: node scripts/check-licences.mjs [--lock file] [--notices file]
// Fails when a package in the lockfile has a licence outside licence-policy.json.
import { existsSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

/** Evaluates an SPDX expression. OR needs one allowed side, AND needs both. Anything unreadable is refused. */
export function isAllowed(expression, allowed) {
  const tokens = String(expression ?? '').match(/[()]|[^\s()]+/g) ?? [];
  let i = 0;
  const atom = () => {
    if (tokens[i] === '(') {
      i++;
      const value = either();
      if (tokens[i++] !== ')') throw new Error('unbalanced');
      return value;
    }
    const id = tokens[i++];
    if (!id || id === ')' || id === 'AND' || id === 'OR') throw new Error('unexpected token');
    if (tokens[i] === 'WITH') throw new Error('licence exceptions need a review');
    return allowed.has(id);
  };
  const both = () => { let v = atom(); while (tokens[i] === 'AND') { i++; const r = atom(); v = v && r; } return v; };
  const either = () => { let v = both(); while (tokens[i] === 'OR') { i++; const r = both(); v = v || r; } return v; };
  try {
    return either() && i === tokens.length;
  } catch {
    return false;
  }
}

export function listPackages(lock) {
  return Object.entries(lock.packages)
    .filter(([path, p]) => path.includes('node_modules/') && !p.link)
    .map(([path, p]) => ({ path, name: p.name ?? path.split('node_modules/').at(-1), version: p.version, licence: p.license, dev: !!(p.dev || p.devOptional) }));
}

export function findProblems(lock, policy) {
  const runtime = new Set(policy.allowed);
  const build = new Set([...policy.allowed, ...policy.allowedForBuildToolsOnly]);
  return listPackages(lock).filter(
    (p) => !isAllowed(p.licence, p.dev ? build : runtime) && !policy.exceptions.some((e) => e.package === p.name && e.licence === p.licence),
  );
}

function notices(lock, root) {
  const parts = ['Squidfeet includes the following third-party packages.\n'];
  for (const p of listPackages(lock).filter((p) => !p.dev)) {
    const dir = join(root, p.path);
    // Optional packages for other operating systems are in the lockfile but are not installed.
    if (!existsSync(dir)) continue;
    const texts = readdirSync(dir).filter((f) => /^(licen[cs]e|notice|copying)/i.test(f)).map((f) => readFileSync(join(dir, f), 'utf8').trim());
    parts.push(`${'='.repeat(78)}\n${p.name} ${p.version}\nLicence: ${p.licence}\n\n${texts.join('\n\n') || 'The package has no licence file. See its licence identifier above.'}\n`);
  }
  return parts.join('\n');
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const root = join(import.meta.dirname, '..');
  const { values } = parseArgs({ options: { lock: { type: 'string', default: join(root, 'package-lock.json') }, notices: { type: 'string' } } });
  const lock = JSON.parse(readFileSync(values.lock, 'utf8'));
  const problems = findProblems(lock, JSON.parse(readFileSync(join(root, 'licence-policy.json'), 'utf8')));
  if (problems.length) {
    console.error('These packages have a licence that the policy does not allow:');
    for (const p of problems) console.error(`  ${p.name}@${p.version}: ${p.licence ?? 'no licence stated'}${p.dev ? ' (build tool)' : ''}`);
    process.exit(1);
  }
  console.log(`${listPackages(lock).length} packages checked, all allowed.`);
  if (values.notices) writeFileSync(values.notices, notices(lock, root));
}
