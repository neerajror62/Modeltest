import test from 'node:test';
import assert from 'node:assert/strict';
import {
  deduplicateWorkflowSteps,
  extractCompactWorkflowGraphs,
  extractStackArchitectureTags,
  extractTargetWorkflowLabel,
  formatConciseThinkingSummaryForChat,
  matchInternalWorkflowMemory,
  runBoundedThinkingPass,
  type WorkflowCacheEntryInput,
} from './selfImprovementReasoning';
import { extractRepoWorkflowSummary } from '../../host/bridge';

test('extractCompactWorkflowGraphs extracts entrypoints, key modules, edges, and skips .github/.xml', () => {
  const { primaryGraph, workflowGraphs } = extractCompactWorkflowGraphs({
    '.github/workflows/ci.yml': 'name: CI',
    'res/layout/activity_main.xml': '<LinearLayout />',
    'src/main.rs': 'use crate::router::parse_user_intent;\nfn main() {}\n',
    'src/router/intent_router.rs': 'pub fn parse_user_intent() {}\n',
  });

  assert.ok(primaryGraph);
  assert.equal(primaryGraph.entrypoint, 'src/main.rs');
  assert.ok(primaryGraph.key_modules.includes('src/router'));
  assert.ok(primaryGraph.edges.some((e) => e.includes('crate::router::parse_user_intent')));
  assert.ok(!primaryGraph.edges.some((e) => e.includes('.github') || e.includes('.xml')));
  assert.ok(primaryGraph.flow_steps.includes('router/parser'));
  assert.ok(workflowGraphs.length >= 1);
});

test('extractTargetWorkflowLabel parses GitHub owner/repo and topic queries cleanly', () => {
  assert.equal(
    extractTargetWorkflowLabel({
      id: 'gh1',
      url: 'https://github.com/microsoft/TypeScript',
      host: 'github.com',
      title: 'TypeScript',
      summary: '',
      headings: [],
      workflowSteps: [],
      apiTerms: [],
    }),
    'microsoft/TypeScript',
  );
  assert.equal(extractTargetWorkflowLabel(null), 'Workspace only (no learned workflows yet)');
});

test('runBoundedThinkingPass stops immediately when OFF or Paused', () => {
  const offRes = runBoundedThinkingPass({
    enabled: false,
    filesMap: { 'src/main.rs': '// TODO: wire\nfn main() {}' },
    workspaceId: 'ws_1',
    workspaceName: 'Starter',
    webWorkflows: [],
    existingProposals: [],
    corrections: [],
  });
  assert.equal(offRes.stopped, true);
  assert.equal(offRes.stoppedReason, 'self_improvement_off');
  assert.equal(offRes.generatedProposals.length, 0);
  assert.equal(offRes.thinkingTrace, null);

  const pausedRes = runBoundedThinkingPass({
    enabled: true,
    paused: true,
    filesMap: { 'src/main.rs': '// TODO: wire\nfn main() {}' },
    workspaceId: 'ws_1',
    workspaceName: 'Starter',
    webWorkflows: [],
    existingProposals: [],
    corrections: [],
  });
  assert.equal(pausedRes.stopped, true);
  assert.equal(pausedRes.stoppedReason, 'engine_paused');
});

test('runBoundedThinkingPass never skips newly indexed Microsoft repo and emits WorkflowMatchSummary even with 0 code patches', () => {
  const cleanWorkspace = {
    'src/main.rs': 'mod router;\nfn main() {}\n',
    'src/router.rs': 'pub fn route_command() -> bool { true }\n',
  };

  const olderEntry: WorkflowCacheEntryInput = {
    id: 'older_rust',
    url: 'https://github.com/example/rust-router',
    host: 'github.com',
    title: 'rust-router',
    summary: 'Rust command router example',
    headings: ['router'],
    workflowSteps: ['router/parser'],
    apiTerms: ['route_command'],
    updatedAtEpochMs: 1_000,
    repoWorkflow: {
      workspaceModules: ['src/router'],
      pipelineStages: ['router/parser'],
    },
  };

  const newerMicrosoftRepo: WorkflowCacheEntryInput = {
    id: 'ms_sk',
    url: 'https://github.com/microsoft/semantic-kernel',
    host: 'github.com',
    title: 'semantic-kernel',
    summary: 'Microsoft Semantic Kernel SDK for orchestrating AI plugins and memory connectors in C# and Python',
    headings: ['Planner', 'Connectors'],
    workflowSteps: ['prompt planner -> skill invocation -> vector recall'],
    apiTerms: ['KernelBuilder', 'MemoryPlugin'],
    updatedAtEpochMs: 5_000,
    repoWorkflow: {
      workspaceModules: ['dotnet/src', 'python/semantic_kernel'],
      entrypoints: ['dotnet/src/Kernel.cs'],
      pipelineStages: ['prompt planner', 'skill invocation', 'vector recall'],
      executionFlow: ['KernelBuilder', 'Planner', 'Connector'],
    },
  };

  const pass = runBoundedThinkingPass({
    enabled: true,
    filesMap: cleanWorkspace,
    workspaceId: 'default_ws',
    workspaceName: 'Default Workspace',
    webWorkflows: [olderEntry, newerMicrosoftRepo],
    existingProposals: [],
    corrections: [],
  });

  assert.equal(pass.stopped, false);
  assert.equal(pass.targetWorkflow, 'microsoft/semantic-kernel');
  assert.ok(pass.workflowMatchSummary);
  assert.equal(pass.workflowMatchSummary.target_workflow, 'microsoft/semantic-kernel');
  assert.equal(pass.workflowMatchSummary.classification, 'unseen_gap');
  assert.equal(pass.workflowMatchSummary.proposal_count, 0);
  assert.ok(pass.workflowMatchSummary.observed_modules.includes('dotnet/src'));
  assert.ok(pass.workflowMatchSummary.observed_steps.length >= 1);
  assert.match(pass.workflowMatchSummary.reason, /0 gated code patches/i);
  assert.equal(pass.generatedProposals.length, 0);

  assert.ok(pass.thinkingTrace);
  assert.equal(pass.thinkingTrace.completed_steps, 4);
  assert.deepEqual(
    pass.thinkingTrace.steps.map((s) => s.key),
    [
      'understand_workflow',
      'check_internal_memory',
      'reason_self_transfer',
      'synthesize_gated_action',
    ],
  );

  // Immediately indexing another Microsoft repo with identical workspace files switches targetWorkflow without skipping
  const evenNewerMicrosoftRepo: WorkflowCacheEntryInput = {
    id: 'ms_ts',
    url: 'https://github.com/microsoft/TypeScript',
    host: 'github.com',
    title: 'TypeScript',
    summary: 'TypeScript compiler checker language service parser emitter',
    headings: ['Compiler'],
    workflowSteps: ['parse -> bind -> check -> emit'],
    apiTerms: ['createProgram'],
    updatedAtEpochMs: 9_000,
    repoWorkflow: {
      workspaceModules: ['src/compiler', 'src/services'],
      pipelineStages: ['parse', 'bind', 'check', 'emit'],
    },
  };

  const secondPass = runBoundedThinkingPass({
    enabled: true,
    filesMap: cleanWorkspace,
    workspaceId: 'default_ws',
    workspaceName: 'Default Workspace',
    webWorkflows: [olderEntry, newerMicrosoftRepo, evenNewerMicrosoftRepo],
    existingProposals: [],
    corrections: [],
  });
  assert.equal(secondPass.targetWorkflow, 'microsoft/TypeScript');
  assert.ok(
    secondPass.memoryMatches.some((m) => m.entry_id === 'ms_ts'),
  );

  const chatSummary = formatConciseThinkingSummaryForChat(
    secondPass.thinkingTrace,
    secondPass.workflowMatchSummary,
  );
  assert.ok(chatSummary);
  assert.ok(chatSummary.includes('Target workflow: microsoft/TypeScript'));
});

test('matchInternalWorkflowMemory classifies matched_existing and runBoundedThinkingPass attaches draft_diff', () => {
  const filesMap = {
    'src/main.rs': 'use crate::router::parse_user_intent;\nfn main() {\n // TODO: add guard\n}\n',
    'src/router/intent_router.rs': 'pub fn parse_user_intent() {}\n',
  };
  const { primaryGraph, signalTokens } = extractCompactWorkflowGraphs(filesMap);
  const matchingEntry: WorkflowCacheEntryInput = {
    id: 'match_router',
    url: 'https://github.com/example/intent-router',
    host: 'github.com',
    title: 'intent_router parse_user_intent workflow',
    summary: 'parse_user_intent router intent_router main',
    headings: ['intent_router', 'parse_user_intent'],
    workflowSteps: ['input/ingest -> router/parser'],
    apiTerms: ['parse_user_intent', 'intent_router'],
    updatedAtEpochMs: 10_000,
  };

  const matches = matchInternalWorkflowMemory({
    primaryGraph,
    signalTokens,
    webWorkflows: [matchingEntry],
  });
  assert.ok(matches.some((m) => m.classification === 'matched_existing'));

  const pass = runBoundedThinkingPass({
    enabled: true,
    filesMap,
    workspaceId: 'ws_2',
    workspaceName: 'Router App',
    webWorkflows: [matchingEntry],
    existingProposals: [],
    corrections: [],
  });
  assert.ok(pass.generatedProposals.some((p) => Boolean(p.draft_diff)));
  assert.equal(pass.workflowMatchSummary?.classification, 'matched_existing');
});

test('stack/architecture transfer matching aligns rust/tauri/ipc/wgpu/webview/desktop tags when direct symbol overlap is 0', () => {
  const tags = extractStackArchitectureTags({
    text: 'Rust desktop shell built with Tauri IPC, Wry WebView, and WGPU compositor without touching non-rust plugins.',
    filePaths: ['src-tauri/Cargo.toml', 'src-tauri/src/ipc_host.rs'],
    stackLanguages: ['Rust (4)'],
  });
  assert.deepEqual(tags.sort(), ['desktop', 'ipc', 'rust', 'tauri', 'webview', 'wgpu'].sort());

  // Workspace with Rust/Tauri/IPC/WGPU/WebView/Desktop vs external repo with 0 direct symbol overlap
  const rustDesktopWorkspace: Record<string, string> = {
    'app/Cargo.toml': '[dependencies]\ntauri = "2"\nwgpu = "0.20"\nwry = "0.40"\n',
    'app/src/ipc_channel.rs': 'pub fn dispatch_panel_event() {}\n',
    'app/src/workbench.rs': 'pub fn boot_desktop_shell() {}\n',
  };
  const externalTauriWgpuRepo: WorkflowCacheEntryInput = {
    id: 'wgpu_shell',
    url: 'https://github.com/tauri-apps/wgpu-webview-shell',
    host: 'github.com',
    title: 'Compositor',
    summary: 'GPU-accelerated desktop WebView canvas over Tauri IPC and WGPU swapchain.',
    headings: ['GPU Swapchain'],
    workflowSteps: ['acquire_surface -> render_pass -> present_frame'],
    apiTerms: ['SwapChainTexture', 'RenderPipelineDescriptor'],
    updatedAtEpochMs: 12_000,
    repoWorkflow: {
      stackLanguages: ['Rust (12)'],
      workspaceModules: ['crates/compositor'],
      entrypoints: ['src/shader_main.rs'],
      executionFlow: ['entry (src/shader_main.rs)', 'transform/render', 'output/export/UI'],
    },
  };

  const pass = runBoundedThinkingPass({
    enabled: true,
    filesMap: rustDesktopWorkspace,
    workspaceId: 'default_ws',
    workspaceName: 'Default Workspace',
    webWorkflows: [externalTauriWgpuRepo],
    existingProposals: [],
    corrections: [],
  });

  assert.equal(pass.workflowMatchSummary?.classification, 'cross_domain_transfer');
  const match = pass.memoryMatches.find((m) => m.entry_id === 'wgpu_shell');
  assert.ok(match);
  assert.equal(match.classification, 'cross_domain_transfer');
  assert.ok(match.matched_tokens.includes('rust'));
  assert.ok(match.matched_tokens.includes('tauri'));
  assert.ok(match.matched_tokens.includes('ipc'));
  assert.ok(match.matched_tokens.includes('wgpu'));
  assert.ok(match.matched_tokens.includes('webview'));
  assert.ok(match.matched_tokens.includes('desktop'));
});

test('deduplicateWorkflowSteps and extractRepoWorkflowSummary prevent Purpose and How it works from repeating observed steps', () => {
  const deduped = deduplicateWorkflowSteps(
    [
      'entry (src/main.rs)',
      'Purpose: entry -> decode/parse -> output/export/UI',
      'How it works: entry -> decode/parse -> output/export/UI',
      'input/ingest',
      'decode/parse',
      'output/export/UI',
      'How it works: entry -> decode/parse -> output/export/UI',
    ],
    { excludePurpose: 'entry -> decode/parse -> output/export/UI', maxSteps: 6 },
  );
  assert.deepEqual(deduped, ['entry (src/main.rs)', 'decode/parse', 'output/export/UI', 'input/ingest']);

  const extracted = extractRepoWorkflowSummary([
    {
      path: 'README.md',
      content: '# App\n\nHow it works: entry (src/main.rs) -> decode/parse -> output/export/UI\n',
    },
    {
      path: 'src/main.rs',
      content: 'use crate::parser::decode_frame;\nfn main() { serde_json::from_str(""); }\n',
    },
    {
      path: 'src/ui.rs',
      content: 'pub fn render_screen() { invoke(); }\n',
    },
  ]);
  assert.ok(!extracted.repoWorkflow.purpose?.toLowerCase().includes('how it works:'));

  const pass = runBoundedThinkingPass({
    enabled: true,
    filesMap: { 'src/app.ts': 'export const ok = true;\n' },
    workspaceId: 'ws_dedup',
    workspaceName: 'Dedup Check',
    webWorkflows: [
      {
        id: 'dedup_entry',
        url: 'https://github.com/example/decoder-ui',
        host: 'github.com',
        title: 'decoder-ui',
        summary: 'Decoder pipeline',
        headings: extracted.headings,
        workflowSteps: extracted.workflowSteps,
        apiTerms: extracted.apiTerms,
        updatedAtEpochMs: 15_000,
        repoWorkflow: {
          purpose: extracted.repoWorkflow.purpose,
          workspaceModules: extracted.repoWorkflow.workspaceModules,
          entrypoints: extracted.repoWorkflow.entrypoints,
          pipelineStages: extracted.repoWorkflow.pipelineStages,
          executionFlow: extracted.repoWorkflow.executionFlow,
          workflowGraph: extracted.repoWorkflow.workflowGraph,
        },
      },
    ],
    existingProposals: [],
    corrections: [],
  });

  const steps = pass.workflowMatchSummary?.observed_steps ?? [];
  const normalized = steps.map((s) => s.toLowerCase());
  assert.equal(new Set(normalized).size, normalized.length);
  assert.ok(!normalized.some((s) => s.startsWith('purpose:') || s.startsWith('how it works:')));
});
