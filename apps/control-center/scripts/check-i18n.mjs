import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import ts from 'typescript';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const i18nDir = path.resolve(__dirname, '../src/lib/i18n');

function loadDictionary(fileName, exportName) {
  const fullPath = path.join(i18nDir, fileName);
  const source = fs.readFileSync(fullPath, 'utf8');
  const transpiled = ts.transpileModule(source, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: fullPath,
  });

  const module = { exports: {} };
  const fn = new Function('exports', 'module', 'require', transpiled.outputText);
  fn(module.exports, module, () => ({}));
  const dict = module.exports[exportName];
  if (!dict || typeof dict !== 'object') {
    throw new Error(`Failed to load export "${exportName}" from ${fileName}`);
  }
  return dict;
}

function flattenEntries(obj, prefix = '', out = new Map()) {
  for (const [key, value] of Object.entries(obj)) {
    const nextKey = prefix ? `${prefix}.${key}` : key;
    if (value !== null && typeof value === 'object' && !Array.isArray(value)) {
      flattenEntries(value, nextKey, out);
    } else {
      out.set(nextKey, value);
    }
  }
  return out;
}

function extractPlaceholders(str) {
  const matches = str.match(/\{[a-zA-Z0-9_]+\}/g) ?? [];
  return [...new Set(matches)].sort();
}

const en = loadDictionary('en.ts', 'en');
const ru = loadDictionary('ru.ts', 'ru');

const enFlat = flattenEntries(en);
const ruFlat = flattenEntries(ru);

const errors = [];

for (const [key, enVal] of enFlat.entries()) {
  if (!ruFlat.has(key)) {
    errors.push(`Missing key in ru.ts: ${key}`);
    continue;
  }
  if (typeof enVal !== 'string' || enVal.trim().length === 0) {
    errors.push(`Empty or non-string value in en.ts: ${key}`);
  }
  const ruVal = ruFlat.get(key);
  if (typeof ruVal !== 'string' || ruVal.trim().length === 0) {
    errors.push(`Empty or non-string value in ru.ts: ${key}`);
  }
  if (typeof enVal === 'string' && typeof ruVal === 'string') {
    const enParams = extractPlaceholders(enVal);
    const ruParams = extractPlaceholders(ruVal);
    if (JSON.stringify(enParams) !== JSON.stringify(ruParams)) {
      errors.push(
        `Placeholder mismatch for "${key}": en=${JSON.stringify(enParams)} vs ru=${JSON.stringify(ruParams)}`
      );
    }
  }
}

for (const key of ruFlat.keys()) {
  if (!enFlat.has(key)) {
    errors.push(`Extra key in ru.ts not present in en.ts: ${key}`);
  }
}

if (errors.length > 0) {
  console.error('i18n parity check failed:');
  for (const err of errors) {
    console.error(`  - ${err}`);
  }
  process.exit(1);
}

console.log(`i18n parity check passed (${enFlat.size} keys verified across en.ts and ru.ts).`);
