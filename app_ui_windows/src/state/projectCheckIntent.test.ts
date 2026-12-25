import test from 'node:test';
import assert from 'node:assert/strict';
import {
  buildRepoGraphFromFiles,
  buildSymbolIndexFromFiles,
  classifyWorkbenchPrompt,
  detectReplyLocale,
  extractLiteralSearchQuery,
  isQuestionOrHowtoPrompt,
  scanInMemoryProjectFiles,
} from './projectCheckIntent';

test('detectReplyLocale identifies english, hinglish, and hindi', () => {
  assert.equal(detectReplyLocale('Check this project for errors'), 'english');
  assert.equal(detectReplyLocale('bhai is project ko kaise chalayein'), 'hinglish');
  assert.equal(detectReplyLocale('इस प्रोजेक्ट में क्या है'), 'hindi');
});

test('classifyWorkbenchPrompt routes core workbench intents', () => {
  assert.equal(classifyWorkbenchPrompt('compile check'), 'compile_diagnostics');
  assert.equal(classifyWorkbenchPrompt('check project'), 'check_summary');
  assert.equal(classifyWorkbenchPrompt('explain architecture in depth'), 'deep_explain');
  assert.equal(classifyWorkbenchPrompt('improve this project'), 'improve_project');
  assert.equal(classifyWorkbenchPrompt('suggest new feature ideas'), 'idea_brainstorm');
});

test('isQuestionOrHowtoPrompt distinguishes questions from slash commands', () => {
  assert.equal(isQuestionOrHowtoPrompt('How does the router work?'), true);
  assert.equal(isQuestionOrHowtoPrompt('/create src/foo.ts'), false);
});

test('extractLiteralSearchQuery extracts quoted or word search queries', () => {
  assert.equal(extractLiteralSearchQuery('search "hostBridge"'), 'hostBridge');
});

test('scanInMemoryProjectFiles detects invalid JSON and passes valid JSON', () => {
  const report = scanInMemoryProjectFiles({
    'valid.json': '{"ok": true}',
    'broken.json': '{"ok": }',
  });
  assert.equal(report.scannedFiles, 2);
  assert.equal(report.errors.length, 1);
  assert.equal(report.errors[0]?.filePath, 'broken.json');
});

test('buildRepoGraphFromFiles and buildSymbolIndexFromFiles index project structure', () => {
  const filesMap = {
    'Cargo.toml': '[package]\nname = "core"\nversion = "0.1.0"',
    'src/main.rs': 'pub fn run_engine() {}\n// TODO: wire telemetry',
  };
  const graph = buildRepoGraphFromFiles({
    workspaceName: 'default_ws',
    filePaths: Object.keys(filesMap),
    filesMap,
  });
  assert.equal(graph.workspaceName, 'default_ws');
  assert.ok(graph.packages.length >= 1);

  const index = buildSymbolIndexFromFiles(filesMap);
  assert.equal(index.indexedFiles, 2);
  assert.ok(index.declarations.some((d) => d.name === 'run_engine'));
  assert.ok(index.markers.length >= 1);
});
