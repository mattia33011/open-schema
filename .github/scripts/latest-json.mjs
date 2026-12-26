// Writes the update manifest the app reads (`latest.json`), from the packages of a release and their
// `.sig` files: node latest-json.mjs <folder> <version> <owner/repo> <English notes file>
// `notes` is in English; `notes_by_language` has the translations next to that file (notes.it.md…).
import { existsSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const [dir, version, repo, notes] = process.argv.slice(2);
// Every platform must be there: one missing would silently leave its users without the update.
const WANTED = {
  'darwin-aarch64': /_universal\.app\.tar\.gz$/,
  'darwin-x86_64': /_universal\.app\.tar\.gz$/,
  'windows-x86_64': /-setup\.exe$/,
  'linux-x86_64-appimage': /\.AppImage$/,
};
const LANGUAGES = ['it', 'es', 'fr', 'de', 'nl'];
const read = (file) => {
  const text = existsSync(file) ? readFileSync(file, 'utf8').trim() : '';
  if (!text) throw new Error(`${file}: release notes missing`);
  return text;
};
const translations = Object.fromEntries(LANGUAGES.map((l) => [l, read(notes.replace(/\.md$/, `.${l}.md`))]));
const files = readdirSync(dir);
const platforms = {};
for (const [target, pattern] of Object.entries(WANTED)) {
  const found = files.filter((f) => pattern.test(f));
  if (found.length !== 1 || !found[0].includes(version)) throw new Error(`${target}: expected one package of ${version}, found ${found.join(', ') || 'none'}`);
  if (!existsSync(join(dir, `${found[0]}.sig`))) throw new Error(`${found[0]}: signature missing`);
  platforms[target] = {
    signature: readFileSync(join(dir, `${found[0]}.sig`), 'utf8').trim(),
    url: `https://github.com/${repo}/releases/download/v${version}/${encodeURIComponent(found[0])}`,
  };
}
writeFileSync(join(dir, 'latest.json'), `${JSON.stringify({ version, notes: read(notes), notes_by_language: translations, pub_date: new Date().toISOString(), platforms }, null, 2)}\n`);
