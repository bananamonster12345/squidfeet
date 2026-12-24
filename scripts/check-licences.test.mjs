import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { findProblems, isAllowed } from './check-licences.mjs';

const policy = JSON.parse(readFileSync(new URL('../licence-policy.json', import.meta.url), 'utf8'));
const allowed = new Set(['MIT', 'Apache-2.0']);

test('licence expressions', () => {
  for (const ok of ['MIT', '(MIT OR GPL-3.0-only)', 'MIT AND Apache-2.0', 'GPL-2.0-only OR (MIT AND Apache-2.0)']) assert.ok(isAllowed(ok, allowed), ok);
  for (const bad of ['GPL-3.0-only', 'MIT AND GPL-3.0-only', 'SEE LICENSE IN LICENSE.md', 'UNLICENSED', '', undefined, '(MIT', 'MIT MIT', 'Apache-2.0 WITH LLVM-exception']) {
    assert.ok(!isAllowed(bad, allowed), String(bad));
  }
});

test('a GPL dependency is blocked, also as a build tool', () => {
  const lock = { packages: { '': {}, 'node_modules/a': { version: '1.0.0', license: 'GPL-3.0-only' }, 'node_modules/b': { version: '1.0.0', license: 'GPL-3.0-only', dev: true }, 'node_modules/c': { version: '1.0.0', license: 'MIT' } } };
  assert.deepEqual(findProblems(lock, policy).map((p) => p.name), ['a', 'b']);
});

test('MPL is allowed for build tools only, and an exception covers one licence of one package', () => {
  const lock = {
    packages: {
      'node_modules/runtime': { license: 'MPL-2.0' },
      'node_modules/tool': { license: 'MPL-2.0', dev: true },
      'node_modules/@fontsource/ibm-plex-sans': { license: 'OFL-1.1' },
      'node_modules/@fontsource/ibm-plex-mono': { license: 'GPL-3.0-only' },
      'node_modules/other-font': { license: 'OFL-1.1' },
    },
  };
  assert.deepEqual(findProblems(lock, policy).map((p) => p.name), ['runtime', '@fontsource/ibm-plex-mono', 'other-font']);
});
