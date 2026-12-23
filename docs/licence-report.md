# Licence report

Date: 2026-12-23. This is an engineering reading of licence texts, not legal advice.

## 1. Recommendation

Release under **Apache-2.0**. It is OSI-approved, as permissive as MIT in practice, and adds an explicit patent grant and a rule for contributions. MIT, BSD and ISC code can be included if its notices are kept. MIT remains a fine alternative if you prefer the shorter text.

## 2. Rules for this repository

| Class | Licences | Rule |
|---|---|---|
| Allowed | MIT, MIT-0, ISC, BSD-2, BSD-3, 0BSD, Apache-2.0, BlueOak-1.0.0, Unlicense, CC0, Zlib, PSF-2.0 | Use, keep notices |
| Review first | MPL-2.0, EPL-2.0, LGPL, dual licences | Decide per case and record it. For dual licences, record the permissive option |
| Separate service only | AGPL, GPL | Never copied or linked. Only as an optional program the user installs |
| Forbidden | Sustainable Use, Elastic 2.0, SSPL, BSL, Commons Clause, Pipedream, any `ee` folder, no licence | Do not copy code, configuration, icons or data files |

For the forbidden class, ideas may be studied but code is not copied or paraphrased. Connector definitions are written from the **vendor's** API documents.

## 3. Projects studied

| Project | Actual terms, read from the files | Can we copy code? |
|---|---|---|
| Activepieces | MIT outside `packages/ee` and `packages/server/api/src/app/ee`. Some worker code sits in other folders named `ee`, which the licence text does not list, so avoid those too | Yes, outside every `ee` folder |
| OpenOps | Apache-2.0 | Yes |
| ByteChef | Apache-2.0 outside `server/ee` and `client/src/ee` | Yes, outside those |
| Node-RED, Kestra | Apache-2.0 | Yes |
| Huginn, Temporal, Hatchet | MIT | Yes |
| Trigger.dev | Apache-2.0, SDK packages MIT | Yes |
| DBOS Transact | MIT. The separate `@dbos-inc/dbos-enterprise` package is proprietary | Yes, core only |
| pg-boss | MIT. "Pro" is a separate paid product | Yes |
| xyflow | MIT. Removing the attribution link comes with a request to subscribe | Yes |
| Windmill | AGPLv3 and proprietary parts. Only the clients and OpenFlow/OpenAPI files are Apache-2.0 | No, except those files |
| Automatisch | AGPLv3, `.ee.` files proprietary | No |
| n8n | Sustainable Use License: internal business, non-commercial or personal use. `.ee` files need a paid licence | **No** |
| Nango | Elastic License 2.0 | **No**, including `providers.yaml` |
| Inngest | SSPL, later Apache-2.0 | No |
| Restate | BSL 1.1 | No |
| Dify | Apache-2.0 text with added restrictions on multi-tenancy and branding, so not Apache-2.0 | No |
| Flowise | Apache-2.0 plus commercial parts. Archived | Avoid |
| Sim | Apache-2.0 outside `apps/sim/ee` | Yes, outside that |
| Superglue | Functional Source License. Archived | No |
| Pipedream | Own source-available licence. Commercial use is an "Excluded Purpose" | No |
| career-ops, freehire, JobSync, Reactive Resume, JobSpy, AIHawk | MIT | Yes legally. JobSpy and AIHawk are rejected on policy |
| Resume-Matcher | Apache-2.0 | Yes |
| job-hunter-sg, OpenResume | AGPLv3 | No |
| job-ops | AGPLv3 with Commons Clause | No |
| pyresparser | GPL-3.0 | No |
| OpenBao | MPL-2.0 | As a separate service |
| Infisical | MIT outside `ee` folders, and there are many | Avoid |

GitHub's own licence label is not reliable for this. It shows "NOASSERTION" for Activepieces, n8n, Nango and Dify alike, and those four have very different terms.

## 4. Dependency scan

The proposed runtime packages were installed at their latest versions, and every `package.json` was read: 357 packages.

| Licence | Packages |
|---|---|
| MIT | 289 |
| ISC | 20 |
| Apache-2.0 | 14 |
| BSD-2-Clause and BSD-3-Clause | 17 |
| BlueOak-1.0.0 | 6 |
| Unlicense, 0BSD, MIT-0, PSF-2.0, "BSD" | 6 |
| Dual, with a permissive option | 4: `type-fest` (MIT or CC0), `jszip` (MIT or GPL), `mailsplit` (MIT or EUPL), `json-schema` (AFL or BSD-3) |
| `pako` (MIT and Zlib) | 1 |
| GPL-only, AGPL, no licence | **0** |

Limits: the scan trusts the declared field. It does not cover browser binaries downloaded by Playwright, Docker base images, fonts, icons, AI model weights, or development-only tools.

`elkjs` (EPL-2.0 or GPL) was considered for graph layout and avoided. `@dagrejs/dagre` is MIT.

## 5. Two traps to handle

**Activepieces packages on npm have no licence.** The npm copies of `piece-gmail` and `pieces-framework` contain neither a licence field nor a licence file, although the source repository is MIT. The Gmail package is also one 2.3 MB file with its dependencies bundled and no notices beside it. We therefore build selected pieces **from the tagged source**, keep the MIT notice, and generate notices for what gets bundled.

**Brand assets are not covered by code licences.** Activepieces logos are loaded from its own CDN. Use plain icons, or each vendor's published brand kit under its rules.

## 6. Controls from Phase 1

1. CI fails on any licence outside the allowed list, with a reviewed exceptions file.
2. `THIRD_PARTY_NOTICES` is generated at build time.
3. Copied source keeps its header and gets an entry with repository, commit, path and licence.
4. Installing a connector shows its licence, and a missing licence shows a warning.
