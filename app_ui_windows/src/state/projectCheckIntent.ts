import {
  classifyAdvisorMode,
  extractCommentCodeMarker,
  formatCodeContentsSummary,
  inspectCodeContents,
  isAndroidXmlOrResourcePath,
  isHealthCheckedCodeFile,
  isLocalizationOrLintAuditPrompt,
} from '../../host/bridge';
import type {
  AdvisorReport,
  CodeMarker,
  CratePackageNode,
  DependencyEdge,
  FileTreeNode,
  ModuleGap,
  ProjectDiagnostic,
  ProjectPurposeSummary,
  ProjectScanReport,
  RepoGraph,
  SubsystemNode,
  SymbolDecl,
  SymbolIndex,
} from '../../host/bridge';

export type ReplyLocale = 'hindi' | 'hinglish' | 'english';
export type WorkbenchIntentKind =
  | 'self_audit'
  | 'tech_advice'
  | 'learn_workflow'
  | 'compile_diagnostics'
  | 'check_summary'
  | 'improve_project'
  | 'idea_brainstorm'
  | 'deep_explain';

const HINGLISH_MARKERS = new Set([
  'namaste',
  'namaskar',
  'kaise',
  'kya',
  'haal',
  'tum',
  'aap',
  'kaun',
  'kon',
  'sakte',
  'sakta',
  'sakti',
  'hoon',
  'hu',
  'karo',
  'karein',
  'karen',
  'karna',
  'banao',
  'banaye',
  'batao',
  'dikhao',
  'padho',
  'likho',
  'badlo',
  'sudharo',
  'chahiye',
  'hai',
  'hain',
  'mein',
  'baare',
  'pata',
  'haan',
  'han',
  'theek',
  'thik',
  'gaya',
  'gayi',
  'gaye',
  'samajh',
  'samjha',
  'accha',
  'achha',
  'acha',
  'kuch',
  'nahi',
  'nhi',
  'ji',
  'bhi',
  'aage',
  'abhi',
  'chalo',
  'badhiya',
  'badiya',
  'andar',
  'naya',
  'nayi',
  'nai',
  'pehle',
  'yojana',
  'kholo',
  'dhundo',
  'dhundho',
  'khojo',
  'shukriya',
  'dhanyavaad',
  'dhanyawad',
  'samjhao',
  'samjho',
  'ka',
  'madad',
  'kaam',
  'sabhi',
  'saare',
  'dekho',
  'jaanch',
  'jaancho',
  'karte',
  'karti',
  'karta',
  'hota',
  'hoti',
  'yeh',
  'ye',
  'kis',
  'sudhar',
  'sudharein',
  'dhoondo',
  'dhoondho',
  'nikalo',
  'sakoon',
  'sakun',
  'jodein',
  'jodo',
  'behtar',
  'sujhav',
  'vistaar',
]);

function containsAsciiWord(lower: string, word: string): boolean {
  return lower
    .split(/[^a-z0-9_-]+/i)
    .some((tok) => tok === word);
}

export function detectReplyLocale(prompt: string): ReplyLocale {
  if (/[\u0900-\u097F]/.test(prompt)) {
    return 'hindi';
  }
  const lower = prompt.toLowerCase();
  const tokens = lower.split(/[^a-z0-9_-]+/).filter(Boolean);
  if (tokens.some((tok) => HINGLISH_MARKERS.has(tok))) {
    return 'hinglish';
  }
  return 'english';
}

export function isFolderOverviewPrompt(prompt: string): boolean {
  const lower = prompt.toLowerCase();
  return [
    'folder overview',
    'explain folder',
    'explain project',
    'explain workspace',
    'project overview',
    'workspace overview',
    'what is in this folder',
    'what is in the folder',
    "what's in this folder",
    'what is in this project',
    "what's in this project",
    'what files are',
    'list files',
    'iss folder',
    'is folder',
    'folder mein',
    'folder me',
    'project mein',
    'project me',
    'फ़ोल्डर',
    'प्रोजेक्ट में',
  ].some((phrase) => lower.includes(phrase) || prompt.includes(phrase));
}

export function isQuestionOrHowtoPrompt(prompt: string): boolean {
  const trimmed = prompt.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();

  if (
    /^\/(create|edit|read|open|search|find|grep|batch|check|chack|cek|verify|build|audit|scan|help)\b/i.test(
      trimmed,
    )
  ) {
    return false;
  }

  if (trimmed.endsWith('?') || trimmed.endsWith('？')) {
    return true;
  }

  const questionStarts = [
    'how ',
    'how can i ',
    'how i can ',
    'how i cane ',
    'how do i ',
    'how does ',
    'how to ',
    'how should i ',
    'what ',
    'what is ',
    'what are ',
    'why ',
    'which ',
    'when should ',
    'can you explain ',
    'explain ',
    'walk me through ',
    'guide me ',
    'steps to ',
    'steps for ',
    'kaise ',
    'kya ',
    'kyu ',
    'kyon ',
    'batao ',
    'bataiye ',
    'samjhao ',
    'कैसे ',
    'क्या ',
    'क्यों ',
    'बताओ ',
    'बताइए ',
    'समझाओ ',
  ];
  if (questionStarts.some((prefix) => lower.startsWith(prefix) || trimmed.startsWith(prefix))) {
    return true;
  }

  const phraseMarkers = [
    'how can i',
    'how i can',
    'how i cane',
    'how do i',
    'how to ',
    'best way to',
    'step by step',
    'step-by-step',
    'guide for',
    'steps to',
    'steps for',
    'kaise banaye',
    'kaise banaun',
    'kaise banau',
    'kaise kare',
    'kaise karein',
    'kaise hota',
    'kaise kaam',
    'kya hota',
    'kya hai',
    'कैसे बनाएं',
    'कैसे बनाएँ',
    'कैसे बनाऊँ',
    'कैसे करें',
    'मार्गदर्शन',
  ];
  if (phraseMarkers.some((phrase) => lower.includes(phrase) || trimmed.includes(phrase))) {
    return true;
  }

  return ['guide', 'steps', 'tutorial', 'walkthrough', 'kaise', 'kya', 'batao', 'bataiye'].some(
    (w) => containsAsciiWord(lower, w),
  );
}

export function isSelfAuditPrompt(prompt: string): boolean {
  const trimmed = prompt.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();
  if (['/self', '/self-learning', '/learning', '/selflearning'].includes(lower)) {
    return true;
  }
  const phrases = [
    'how do you improve yourself',
    'how can you improve yourself',
    'how do you learn',
    'how do you improve',
    'self learning status',
    'self-learning status',
    'self learning',
    'self-learning',
    'self improvement status',
    'self-improvement status',
    'self improvement',
    'self-improvement',
    'learned patterns',
    'what have you learned',
    'what did you learn',
    'do you mutate weights',
    'mutate model weights',
    'are weights frozen',
    'frozen weights',
    'apne aap ko kaise sudhar',
    'khud ko kaise improve',
    'khud ko kaise sudhar',
    'kya seekha',
    'खुद को कैसे सुधार',
    'क्या सीखा',
  ];
  return phrases.some((p) => lower.includes(p) || trimmed.includes(p));
}

export function isTechAdvicePrompt(prompt: string): boolean {
  const trimmed = prompt.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();
  const phrases = [
    'konsi language',
    'kaunsi language',
    'kaun si language',
    'kon si language',
    'which language',
    'best language',
    'what language',
    'which stack',
    'best stack',
    'tech stack',
    'architecture choice',
    'which framework',
    'best framework',
    'recommend',
    'compare ',
    'comparison',
    'trade-off',
    'tradeoff',
    'कौनसी भाषा',
    'कौन सी भाषा',
    'बेहतर भाषा',
  ];
  if (phrases.some((p) => lower.includes(p) || trimmed.includes(p))) {
    return true;
  }
  return ['vs', 'versus', 'stack', 'compare'].some((w) => containsAsciiWord(lower, w));
}

export function answerTechAdviceQuestion(opts: {
  prompt: string;
  workspaceName?: string | null;
  filePaths?: string[];
  learnedDocsNote?: string | null;
}): string {
  const trimmed = opts.prompt.trim();
  const lower = trimmed.toLowerCase();
  const locale = detectReplyLocale(trimmed);
  const files = opts.filePaths ?? [];
  const ws = opts.workspaceName?.trim() || null;

  let wsContext: string | null = null;
  if (ws) {
    const hasRust = files.some((p) => p.endsWith('.rs') || p.endsWith('Cargo.toml'));
    const hasKotlin = files.some((p) => p.endsWith('.kt') || p.endsWith('.kts') || p.endsWith('.xml'));
    const hasTs = files.some((p) => p.endsWith('.ts') || p.endsWith('.tsx'));
    const detected: string[] = [];
    if (hasRust) detected.push('Rust');
    if (hasKotlin) detected.push('Kotlin/Android XML');
    if (hasTs) detected.push('TypeScript/React');
    wsContext =
      detected.length > 0
        ? `Workspace \`${ws}\` currently uses ${detected.join(' + ')}.`
        : `Workspace \`${ws}\` is open.`;
  }

  const isAndroidVideo =
    (lower.includes('video') || lower.includes('editor') || trimmed.includes('वीडियो')) &&
    (lower.includes('android') ||
      lower.includes('mobile') ||
      lower.includes('kotlin') ||
      lower.includes('ndk') ||
      lower.includes('flutter') ||
      lower.includes('mediacodec') ||
      trimmed.includes('ऐप') ||
      trimmed.includes('मोबाइल'));

  let reply: string;
  if (isAndroidVideo) {
    if (locale === 'hindi') {
      reply = [
        'Android वीडियो एडिटर के लिए व्यावहारिक स्टैक:',
        '- कोर इंजन: कोडेक्स, कंटेनर और रेंडरिंग के लिए **Rust** (सुरक्षित मेमोरी और तेज़ प्रोसेसिंग)।',
        '- UI लेयर: **Kotlin + XML** नेटिव टाइमलाइन और स्मूथ टच अनुभव के लिए।',
        '- ब्रिज: **JNI** के ज़रिए Rust कोर को जोड़ें और हार्डवेयर डिकोड/एनकोड के लिए `MediaCodec` फ़ॉलबैक रखें।',
        '- तुलना: **C++/NDK** भी तेज़ है (FFmpeg के साथ परिपक्व इकोसिस्टम), पर मेमोरी बग का जोखिम अधिक है; **Flutter** तेज़ UI प्रोटोटाइप देता है, पर भारी वीडियो/टाइमलाइन के लिए फिर भी नेटिव ब्रिज चाहिए।',
      ].join('\n');
    } else if (locale === 'hinglish') {
      reply = [
        'Android video editor ke liye recommended practical stack:',
        '- Core engine: codecs, containers aur rendering ke liye **Rust** (memory-safe aur fast).',
        '- UI layer: native timeline, gestures aur smooth playback ke liye **Kotlin + XML**.',
        '- Bridge: **JNI** bridge se Rust core connect karein, aur hardware decode/encode ke liye `MediaCodec` fallback rakhein.',
        '- Trade-offs: **C++/NDK** mein FFmpeg bindings mature hain par memory-safety bugs ka risk zyada hota hai; **Flutter** se UI jaldi banta hai par heavy timeline/video processing ke liye phir bhi native bridge lagta hai.',
      ].join('\n');
    } else {
      reply = [
        'Recommended stack for an Android video editor:',
        '- Core engine: **Rust** for codecs, containers, and rendering (memory-safe with predictable native speed).',
        '- UI layer: **Kotlin + XML** for responsive native timeline controls and gestures.',
        '- Bridge: **JNI** connecting Kotlin to Rust, with a `MediaCodec` hardware decode/encode fallback.',
        '- Trade-offs: **C++/NDK** has mature FFmpeg bindings but higher memory-bug risk; **Flutter** speeds up UI prototyping but still needs a native bridge for heavy video/timeline work.',
      ].join('\n');
    }
  } else if (lower.includes('video') || lower.includes('editor')) {
    if (locale === 'hindi') {
      reply =
        'वीडियो एडिटर के लिए: मीडिया कोर (कोडेक्स/कंटेनर/रेंडरिंग) **Rust** या **C++** में रखें, और प्लेटफ़ॉर्म के अनुसार नेटिव UI (Android पर **Kotlin + XML** + JNI/`MediaCodec`) जोड़ें।';
    } else if (locale === 'hinglish') {
      reply =
        'Video editor ke liye: codecs, containers aur rendering core **Rust** (ya C++) mein rakhein, aur UI native layer mein banayein (Android par **Kotlin + XML** + JNI/`MediaCodec` fallback). **Flutter** sirf simple editors ke liye fast hai, heavy timelines ke liye native core best hai.';
    } else {
      reply =
        'For a video editor: keep codecs, containers, and rendering in **Rust** (or C++ for mature FFmpeg bindings), and pair it with a native UI layer (**Kotlin + XML** on Android with JNI and `MediaCodec` fallback). **Flutter** works for lightweight apps, but heavy timeline scrubbing benefits from a native core.';
    }
  } else if (locale === 'hindi') {
    reply =
      'स्टैक चुनाव के लिए नियम: (1) भारी प्रोसेसिंग/कोडेक्स/डेटा इंजन के लिए **Rust** (या परिपक्व C++ लाइब्रेरी हों तो C++), (2) Android UI के लिए **Kotlin + XML**, (3) डेस्कटॉप/वेब UI के लिए **TypeScript + React**। अपने लक्ष्य प्लेटफ़ॉर्म और मुख्य बाधा (स्पीड, बैटरी, या डेवलपमेंट गति) बताएँ।';
  } else if (locale === 'hinglish') {
    reply =
      'Tech stack choose karne ka clear rule: (1) heavy compute/codecs/engine ke liye **Rust** (ya C++ agar existing native SDK ho), (2) Android UI ke liye **Kotlin + XML**, (3) web/desktop UI ke liye **TypeScript + React**. Target platform aur priority (speed vs dev time) batayein toh main exact compare de dunga.';
  } else {
    reply =
      'Practical stack choice rule: (1) use **Rust** (or C++ when reusing mature native media SDKs) for performance-critical engines and codecs, (2) **Kotlin + XML** for responsive native Android UI, and (3) **TypeScript + React** for web/desktop UI. Share your target platform and main constraint if you want a head-to-head comparison.';
  }

  if (wsContext) {
    reply += `\n\n${wsContext}`;
  }
  const docs = opts.learnedDocsNote?.trim();
  if (docs) {
    reply += `\n\n${docs}`;
  }
  return reply;
}

export function isStrictCreatePrompt(prompt: string, hasFileTarget = false): boolean {
  const trimmed = prompt.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();

  if (lower === '/create' || lower.startsWith('/create ')) {
    return true;
  }

  if (isQuestionOrHowtoPrompt(trimmed)) {
    return false;
  }

  const hasCreateVerb =
    ['create', 'make', 'add', 'generate', 'scaffold', 'touch', 'new', 'banao', 'banaye', 'bana'].some(
      (v) => containsAsciiWord(lower, v),
    ) ||
    lower.includes('bana do') ||
    trimmed.includes('बनाओ') ||
    trimmed.includes('बना दो');
  if (!hasCreateVerb) {
    return false;
  }

  const hasExplicitFileNoun =
    /\b(create file|create a file|create new file|new file|new txt|new text file|add file|add a file|add new file|add a new file|make file|make a file|make txt|make a txt|generate file|scaffold file|txt file|text file|markdown file|json file|toml file|yaml file|rust file|notes file|file banao|file bana do|naya file|nayi file)\b/i.test(
      lower,
    ) ||
    trimmed.includes('फ़ाइल बनाओ') ||
    trimmed.includes('नई फ़ाइल') ||
    trimmed.includes('फ़ाइल बना दो');

  const hasExplicitFilenameExt =
    /\b[a-z0-9_.-]+\.(txt|md|markdown|rs|ts|tsx|js|jsx|mjs|cjs|json|toml|yaml|yml|xml|css|scss|html|py|go|kt|kts|java|c|cc|cpp|h|hpp|sql|sh|bat|ps1)\b/i.test(
      trimmed,
    );

  return hasExplicitFileNoun || hasExplicitFilenameExt || (hasFileTarget && !isQuestionOrHowtoPrompt(trimmed));
}

function looksLikeCreatePrompt(lower: string): boolean {
  return isStrictCreatePrompt(lower, false);
}

function looksLikeEditPrompt(lower: string): boolean {
  return [
    'edit',
    'update',
    'modify',
    'change',
    'refactor',
    'fix',
    'implement',
    'rewrite',
    'patch',
    'append',
    'insert',
    'remove',
    'delete',
    'rename',
    'replace',
    'split',
    'add',
  ].some((verb) => containsAsciiWord(lower, verb));
}

function looksLikeSearchPrompt(lower: string): boolean {
  return [
    'search ',
    'find ',
    'grep ',
    'where is ',
    'look for ',
    'locate ',
    'references to ',
    'occurrences of ',
  ].some((prefix) => lower.startsWith(prefix) || lower.includes(prefix));
}

function looksLikeReadPrompt(lower: string): boolean {
  return [
    'read ',
    'open ',
    'show ',
    'view ',
    'inspect ',
    'print ',
    'what is in ',
    'contents of ',
  ].some((prefix) => lower.startsWith(prefix) || lower.includes(prefix));
}

export function isProjectKnowledgePrompt(
  prompt: string,
  options?: { hasFileTarget?: boolean },
): boolean {
  const trimmed = prompt.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();
  const cleanedLower = lower.replace(/[.!?]+$/, '').trim();
  const cleanedRaw = trimmed.replace(/[।.!?]+$/, '').trim();

  if (
    !options?.hasFileTarget &&
    (['what is this', "what's this", 'whats this', 'yeh kya hai', 'ye kya hai'].includes(cleanedLower) ||
      cleanedRaw === 'यह क्या है')
  ) {
    return true;
  }

  return (
    [
      'do you know anything about this project',
      'do you know anything about the project',
      'do you know about this project',
      'what do you know about this project',
      'what do you know about the project',
      'tell me about this project',
      'tell me about this folder',
      'what is this project',
      'what is this folder',
      'what is this workspace',
      'what is this codebase',
      'what is this repo',
      'what is this app',
      'is project ke baare mein kya pata',
      'iss project ke baare mein kya pata',
      'is project ke baare me kya pata',
      'is project ke baare mein',
      'iss project ke baare mein',
    ].some((p) => lower.includes(p)) ||
    [
      'इस प्रोजेक्ट के बारे में क्या पता है',
      'इस प्रोजेक्ट के बारे में',
      'यह क्या है',
    ].some((p) => trimmed.includes(p))
  );
}

export function isWorkflowLearnPrompt(
  prompt: string,
  options?: { hasFileTarget?: boolean },
): boolean {
  const trimmed = prompt.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();

  if (
    ['/workflow', '/learn', '/structure'].includes(lower) ||
    ['/workflow ', '/learn ', '/structure '].some((p) => lower.startsWith(p))
  ) {
    return true;
  }

  if (looksLikeCreatePrompt(lower) || looksLikeSearchPrompt(lower)) {
    return false;
  }
  if (options?.hasFileTarget && (looksLikeEditPrompt(lower) || looksLikeReadPrompt(lower))) {
    return false;
  }
  if (looksLikeEditPrompt(lower)) {
    return false;
  }

  if (isProjectKnowledgePrompt(trimmed, options)) {
    return true;
  }

  const explicitPhrases = [
    'learn this project workflow',
    'learn project workflow',
    'learn the project workflow',
    'learn this workflow',
    'learn the workflow',
    'learn workflow',
    'understand workflow',
    'understand this workflow',
    'understand the workflow',
    'understand project workflow',
    'understand this project workflow',
    'understand this project',
    'understand the project',
    'understand project',
    'project structure',
    'workspace structure',
    'folder structure',
    'repo structure',
    'how is this project built',
    'how this project is built',
    'how is the project built',
    'how does this project build',
    'how is this workspace built',
    'what does this project do',
    'what does the project do',
    'what does this codebase do',
    'what does this repo do',
    'what does this workspace do',
    'what does this app do',
    'what is this project',
    'what is this workspace',
    'what is this repo',
    'what kind of project is this',
    'what type of project is this',
    'purpose of this project',
    'project purpose',
    'project domain',
    'about this project',
    'explain this project',
    'explain the project',
    'explain project',
    'project workflow',
    'workflow overview',
    'workflow samjho',
    'project ka workflow',
    'folder ka workflow',
    'project samjho',
    'folder samjho',
    'video editor samjho',
    'is project mein kya karte',
    'is project me kya karte',
    'iss project mein kya karte',
    'iss project me kya karte',
    'project mein kya karte',
    'project me kya karte',
    'is project ka kaam',
    'project ka kaam',
    'kya karte hain',
    'kya karta hai',
  ];

  const hindiPhrases = [
    'वर्कफ़्लो समझो',
    'वर्कफ्लो समझो',
    'प्रोजेक्ट का वर्कफ़्लो',
    'प्रोजेक्ट का वर्कफ्लो',
    'प्रोजेक्ट स्ट्रक्चर',
    'इस प्रोजेक्ट में क्या करते हैं',
    'यह प्रोजेक्ट क्या करता है',
    'प्रोजेक्ट समझो',
    'प्रोजेक्ट का काम क्या है',
  ];

  if (
    explicitPhrases.some((p) => lower.includes(p)) ||
    hindiPhrases.some((p) => trimmed.includes(p))
  ) {
    return true;
  }

  if (
    !options?.hasFileTarget &&
    containsAsciiWord(lower, 'samjho') &&
    ['project', 'folder', 'workspace', 'repo', 'codebase', 'editor', 'video', 'engine', 'app'].some(
      (n) => containsAsciiWord(lower, n),
    )
  ) {
    return true;
  }

  return (
    containsAsciiWord(lower, 'workflow') &&
    ['learn', 'understand', 'explain', 'show', 'describe', 'how'].some((v) =>
      containsAsciiWord(lower, v),
    )
  );
}

export function isQuotedOrWordLiteralSearch(prompt: string): boolean {
  const trimmed = prompt.trim();
  const lower = trimmed.toLowerCase();
  if (['/search ', '/find ', '/grep '].some((p) => lower.startsWith(p))) {
    return true;
  }
  for (const verb of [
    'search for ',
    'search ',
    'find all references to ',
    'find references to ',
    'find ',
    'grep ',
    'locate ',
  ]) {
    const pos = lower.indexOf(verb);
    if (pos >= 0) {
      const tail = trimmed.slice(pos + verb.length).trimStart();
      const tailLower = lower.slice(pos + verb.length).trimStart();
      if (
        tail.startsWith('"') ||
        tail.startsWith("'") ||
        tail.startsWith('`') ||
        tailLower.startsWith('word ') ||
        tailLower.startsWith('literal ') ||
        tailLower.startsWith('text ') ||
        tailLower.startsWith('string ')
      ) {
        return true;
      }
    }
  }
  return false;
}

export function extractLiteralSearchQuery(prompt: string): string {
  const trimmed = prompt.trim();
  const lower = trimmed.toLowerCase();
  for (const prefix of [
    '/search ',
    '/find ',
    '/grep ',
    'search for ',
    'search ',
    'find all references to ',
    'find references to ',
    'find ',
    'grep ',
    'where is ',
    'look for ',
    'locate ',
    'occurrences of ',
  ]) {
    if (lower.startsWith(prefix) && trimmed.length > prefix.length) {
      let rest = trimmed.slice(prefix.length).trim();
      const restLower = rest.toLowerCase();
      for (const qual of ['word ', 'literal ', 'text ', 'string ']) {
        if (restLower.startsWith(qual) && rest.length > qual.length) {
          rest = rest.slice(qual.length).trim();
          break;
        }
      }
      return rest.replace(/^["'`]+|["'`?]+$/g, '').trim();
    }
  }
  return trimmed;
}

export function isDeepExplainPrompt(prompt: string): boolean {
  const trimmed = prompt.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();
  if (
    ['/deep', '/architecture', '/graph', '/symbols'].includes(lower) ||
    ['/deep ', '/architecture ', '/graph ', '/symbols '].some((p) => lower.startsWith(p))
  ) {
    return true;
  }
  if (
    looksLikeCreatePrompt(lower) ||
    isQuotedOrWordLiteralSearch(trimmed) ||
    /\b(create same|create files from|create file from|copy files from|scaffold from|jaisi file|ki files? banao|same files? banao)\b/i.test(
      lower,
    ) ||
    (/\b(create|make|generate|scaffold|banao)\b/i.test(lower) &&
      /\b(file|files|code|project)\b/i.test(lower) &&
      /\b(same|here|yahan|yaha)\b/i.test(lower) &&
      !isQuestionOrHowtoPrompt(trimmed))
  ) {
    return false;
  }
  if (
    !lower.includes('tell me about yourself') &&
    !lower.includes('tell me about this project') &&
    !lower.includes('tell me about this folder') &&
    (/\btell me about\s+[a-z0-9_.-]{2,}/i.test(lower) ||
      /\b(?:what(?:'s| is)? inside|inside the code|code logic|how does\s+[a-z0-9_.-]{2,}|kaise kaam karta|andar ka code|code samjhao)\b/i.test(lower) ||
      /\b[a-z0-9_.-]{3,}\s+(?:ka|ke|ki)\s+workflow(?:\s+samjhao|\s+samjho|\s+batao|\s+batayein)?\b/i.test(lower) ||
      /\b[a-z0-9_.-]{3,}\s+workflow\s+(?:samjhao|samjho|batao|batayein|explain)\b/i.test(lower) ||
      /\b[a-z0-9_.-]{3,}\s+ke\s+baare?\s+mein(?:\s+batao|\s+batayein|\s+samjhao)?\b/i.test(lower) ||
      (/\bexplain\s+[a-z0-9_.-]{3,}\b/i.test(lower) &&
        !/^explain\s+(?:this|it|this file|this project)$/i.test(lower)) ||
      /(?:का\s+वर्क[फफ़्]*लो|के\s+बारे\s+में\s+बताओ|को\s+समझाओ|अंदर\s+का\s+कोड|कोड\s+लॉजिक|कैसे\s+काम\s+करता)/.test(trimmed))
  ) {
    return true;
  }
  return (
    [
      'deep explain',
      'deep dive',
      'architecture',
      'repo graph',
      'knowledge graph',
      'symbol index',
      'codebase breakdown',
      'dependency graph',
      'project breakdown',
      'detailed architecture',
      'detail mein samjhao',
      'project ko detail mein',
    ].some((p) => lower.includes(p)) ||
    ['विस्तार से समझाओ', 'आर्किटेक्चर', 'प्रोजेक्ट को विस्तार से'].some((p) => trimmed.includes(p))
  );
}

export function isIdeaBrainstormPrompt(prompt: string): boolean {
  const trimmed = prompt.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();
  if (
    ['/ideas', '/brainstorm'].includes(lower) ||
    ['/ideas ', '/brainstorm '].some((p) => lower.startsWith(p))
  ) {
    return true;
  }
  if (looksLikeCreatePrompt(lower) || isQuotedOrWordLiteralSearch(trimmed)) {
    return false;
  }
  if (
    [
      'what can i add',
      'what else can i add',
      'what should i add',
      'what could i add',
      'what can we add',
      'what to add',
      'what features can',
      'what feature can',
      'next features',
      'new features',
      'feature ideas',
      'new ideas',
      'suggest features',
      'suggest ideas',
      'brainstorm',
      'brainstorm ideas',
      'project ideas',
      'ideas do',
      'idea do',
      'kya add kar',
      'or kya add kar',
      'aur kya add kar',
      'isme or kya add',
      'isme aur kya add',
      'kya naya add',
      'kya naye improvements',
      'naye improvements',
      'kya jodein',
      'kya jodo',
    ].some((p) => lower.includes(p)) ||
    ['नए फीचर', 'नए सुधार', 'आइडिया दो', 'क्या जोड़ें', 'क्या ऐड कर'].some((p) => trimmed.includes(p))
  ) {
    return true;
  }
  return (
    (containsAsciiWord(lower, 'idea') || containsAsciiWord(lower, 'ideas')) &&
    ['add', 'next', 'feature', 'features', 'project', 'give', 'suggest', 'new', 'do'].some((w) =>
      containsAsciiWord(lower, w),
    )
  );
}

export function isImproveProjectPrompt(prompt: string): boolean {
  const trimmed = prompt.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();
  if (
    ['/improve', '/advise'].includes(lower) ||
    ['/improve ', '/advise '].some((p) => lower.startsWith(p))
  ) {
    return true;
  }
  if (looksLikeCreatePrompt(lower) || isQuotedOrWordLiteralSearch(trimmed)) {
    return false;
  }
  if (
    [
      'how can i improve',
      'how do i improve',
      'how to improve',
      'how can we improve',
      'improve this project',
      'improve the project',
      'improve project',
      'improve this codebase',
      'improve codebase',
      'improve this repo',
      'improve this workspace',
      'suggest improvements',
      'what can be improved',
      'what should i improve',
      'what needs improvement',
      'recommendations for this project',
      'improvement ideas',
      'kya sudhar',
      'kaise sudharein',
      'kaise behtar',
      'code improve kaise',
      'improve kaise karein',
      'improve kaise kare',
      'project sudharo',
      'sudhar karein',
    ].some((p) => lower.includes(p)) ||
    ['प्रोजेक्ट सुधार', 'कोड सुधार', 'कैसे सुधार', 'क्या सुधार'].some((p) => trimmed.includes(p))
  ) {
    return true;
  }
  return (
    (containsAsciiWord(lower, 'improve') || containsAsciiWord(lower, 'improvements')) &&
    ['project', 'codebase', 'repo', 'workspace', 'folder', 'app', 'architecture'].some((n) =>
      containsAsciiWord(lower, n),
    )
  );
}

export function isCompileDiagnosticsPrompt(
  prompt: string,
  options?: { hasFileTarget?: boolean },
): boolean {
  const trimmed = prompt.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();

  if (
    ['/compile', '/diagnostics', '/errors', '/problems'].includes(lower) ||
    ['/compile ', '/diagnostics ', '/errors ', '/problems '].some((p) => lower.startsWith(p))
  ) {
    return true;
  }

  if (
    looksLikeCreatePrompt(lower) ||
    (options?.hasFileTarget && looksLikeEditPrompt(lower)) ||
    isQuotedOrWordLiteralSearch(trimmed)
  ) {
    return false;
  }

  const explicitPhrases = [
    'compile project',
    'compile this project',
    'compile the project',
    'compile workspace',
    'compile check',
    'does it compile',
    'does this compile',
    'build errors',
    'compile errors',
    'compiler errors',
    'syntax errors',
    'check for errors',
    'scan for errors',
    'find error',
    'find errors',
    'find bug',
    'find bugs',
    'find issue',
    'find issues',
    'find broken',
    'show errors',
    'list errors',
    'unresolved',
    'unresolved references',
    'unresolved symbols',
    'unresolved imports',
    'broken imports',
    'missing imports',
    'errors batao',
    'error batao',
    'bugs batao',
    'errors dhoondo',
    'errors dhundo',
    'error dhoondo',
    'error dhundo',
    'bugs nikalo',
    'bug nikalo',
    'bugs dhoondo',
    'bugs dhundo',
    'issues nikalo',
    'issues dhoondo',
    'errors check karo',
    'bugs check karo',
    'bug check karo',
    'compile karo',
    'compile check karo',
    'diagnostics',
    'problems',
  ];

  const hindiPhrases = ['कंपाइल करो', 'एरर बताओ', 'एरर्स बताओ', 'त्रुटियाँ ढूंढो', 'एरर ढूंढो', 'बग निकालो'];

  if (
    explicitPhrases.some((p) => lower.includes(p)) ||
    hindiPhrases.some((p) => trimmed.includes(p))
  ) {
    return true;
  }

  if (looksLikeSearchPrompt(lower)) {
    return false;
  }

  return (
    containsAsciiWord(lower, 'compile') ||
    ((containsAsciiWord(lower, 'errors') ||
      containsAsciiWord(lower, 'bugs') ||
      containsAsciiWord(lower, 'issues')) &&
      (!options?.hasFileTarget ||
        ['check', 'scan', 'audit', 'show', 'batao', 'find', 'nikalo', 'dhoondo'].some((v) =>
          containsAsciiWord(lower, v),
        )))
  );
}

export function classifyWorkbenchPrompt(
  prompt: string,
  options?: { hasFileTarget?: boolean },
): WorkbenchIntentKind | null {
  if (isSelfAuditPrompt(prompt)) {
    return 'self_audit';
  }
  if (isTechAdvicePrompt(prompt)) {
    return 'tech_advice';
  }
  if (isDeepExplainPrompt(prompt)) {
    return 'deep_explain';
  }
  if (isIdeaBrainstormPrompt(prompt)) {
    return 'idea_brainstorm';
  }
  if (isImproveProjectPrompt(prompt)) {
    return 'improve_project';
  }
  if (isWorkflowLearnPrompt(prompt, options)) {
    return 'learn_workflow';
  }
  if (isCompileDiagnosticsPrompt(prompt, options)) {
    return 'compile_diagnostics';
  }
  if (isCheckSummaryOnlyPrompt(prompt, options)) {
    return 'check_summary';
  }
  return null;
}

function isCheckSummaryOnlyPrompt(
  prompt: string,
  options?: { hasFileTarget?: boolean },
): boolean {
  const trimmed = prompt.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();

  if (
    ['/check', '/chack', '/cek', '/verify', '/build', '/audit', '/scan', '/inspect'].includes(
      lower,
    ) ||
    ['/check ', '/chack ', '/cek ', '/verify ', '/build ', '/audit ', '/scan '].some((p) =>
      lower.startsWith(p),
    )
  ) {
    return true;
  }

  if (isFolderOverviewPrompt(trimmed)) {
    return true;
  }

  const explicitPhrases = [
    'verify build',
    'check build',
    'run build check',
    'run check',
    'build check',
    'typecheck',
    'type-check',
    'cargo check',
    'build status',
    'check project',
    'check this project',
    'check the project',
    'check my project',
    'check folder',
    'check this folder',
    'check the folder',
    'check my folder',
    'check workspace',
    'check this workspace',
    'check the workspace',
    'check repo',
    'check this repo',
    'check codebase',
    'check code',
    'check files',
    'check the files',
    'chack project',
    'chack this project',
    'chack the project',
    'chack my project',
    'chack folder',
    'chack this folder',
    'chack workspace',
    'cek project',
    'cek this project',
    'cek the project',
    'cek my project',
    'cek folder',
    'cek this folder',
    'cek workspace',
    'audit project',
    'audit this project',
    'audit the project',
    'audit my project',
    'audit folder',
    'audit this folder',
    'audit workspace',
    'audit repo',
    'audit codebase',
    'audit code',
    'inspect project',
    'inspect this project',
    'inspect the project',
    'inspect my project',
    'inspect folder',
    'inspect this folder',
    'inspect the folder',
    'inspect workspace',
    'inspect this workspace',
    'inspect the workspace',
    'inspect repo',
    'inspect repository',
    'inspect codebase',
    'inspect files',
    'scan project',
    'scan this project',
    'scan the project',
    'scan my project',
    'scan folder',
    'scan this folder',
    'scan workspace',
    'scan this workspace',
    'scan repo',
    'scan codebase',
    'scan code',
    'scan files',
    'verify project',
    'verify this project',
    'verify the project',
    'verify folder',
    'verify this folder',
    'verify workspace',
    'review project',
    'review this project',
    'review folder',
    'review this folder',
    'project check',
    'folder check',
    'workspace check',
    'project audit',
    'code audit',
    'codebase audit',
    'project inspect',
    'project scan',
    'project review',
    'project dekho',
    'folder dekho',
    'workspace dekho',
    'project ko dekho',
    'folder ko dekho',
    'project chack',
    'project cek',
    'project check karo',
    'project chack karo',
    'project cek karo',
    'folder check karo',
    'project audit karo',
    'project scan karo',
    'check karo',
    'chack karo',
    'cek karo',
    'audit karo',
    'scan karo',
    'inspect karo',
    'verify karo',
  ];

  const hindiPhrases = [
    'प्रोजेक्ट देखो',
    'फ़ोल्डर देखो',
    'चेक करो',
    'जाँचो',
    'प्रोजेक्ट जाँच',
    'प्रोजेक्ट चेक',
    'प्रोजेक्ट ऑडिट',
  ];

  if (
    explicitPhrases.some((p) => lower.includes(p)) ||
    hindiPhrases.some((p) => trimmed.includes(p))
  ) {
    return true;
  }

  if (looksLikeCreatePrompt(lower) || looksLikeSearchPrompt(lower)) {
    return false;
  }

  if (options?.hasFileTarget) {
    if (looksLikeEditPrompt(lower) || looksLikeReadPrompt(lower)) {
      return false;
    }
    return ['check', 'chack', 'cek', 'audit', 'scan', 'verify'].some((v) =>
      containsAsciiWord(lower, v),
    );
  }

  if (lower === 'inspect') {
    return true;
  }

  if (looksLikeEditPrompt(lower)) {
    return false;
  }

  return ['check', 'chack', 'cek', 'audit', 'scan', 'verify'].some((v) =>
    containsAsciiWord(lower, v),
  );
}

export function isProjectCheckPrompt(
  prompt: string,
  options?: { hasFileTarget?: boolean },
): boolean {
  return classifyWorkbenchPrompt(prompt, options) !== null;
}

export function collectVisibleTreeFilePaths(nodes: FileTreeNode[]): string[] {
  const out: string[] = [];
  const walk = (items: FileTreeNode[]) => {
    for (const node of items) {
      if (node.type === 'file') {
        out.push(node.path);
      } else if (node.children && node.children.length > 0) {
        walk(node.children);
      }
    }
  };
  walk(nodes);
  return out;
}

export function detectLanguageOrExtension(filePath: string): string {
  const base = (filePath.replaceAll('\\', '/').split('/').at(-1) ?? filePath).toLowerCase();
  if (base === 'cargo.toml' || base === 'cargo.lock') return 'rust';
  if (base === 'package.json' || base === 'package-lock.json') return 'javascript';
  if (base === 'tsconfig.json') return 'typescript';
  if (base === 'build.gradle.kts' || base === 'settings.gradle.kts') return 'kotlin';
  if (base === 'build.gradle' || base === 'settings.gradle' || base === 'gradle.properties') return 'java';
  if (base === 'cmakelists.txt' || base === 'makefile') return 'cpp';
  if (base === 'pyproject.toml' || base === 'requirements.txt') return 'python';
  if (base === 'go.mod' || base === 'go.sum') return 'go';

  const dot = base.lastIndexOf('.');
  if (dot < 0 || dot === base.length - 1) return 'other';
  const ext = base.slice(dot + 1);
  switch (ext) {
    case 'rs':
      return 'rust';
    case 'ts':
    case 'tsx':
    case 'mts':
    case 'cts':
      return 'typescript';
    case 'js':
    case 'jsx':
    case 'mjs':
    case 'cjs':
      return 'javascript';
    case 'kt':
    case 'kts':
      return 'kotlin';
    case 'java':
      return 'java';
    case 'c':
    case 'h':
      return 'c';
    case 'cc':
    case 'cpp':
    case 'cxx':
    case 'hh':
    case 'hpp':
      return 'cpp';
    case 'py':
      return 'python';
    case 'go':
      return 'go';
    case 'json':
      return 'json';
    case 'toml':
      return 'toml';
    case 'yaml':
    case 'yml':
      return 'yaml';
    case 'md':
      return 'markdown';
    case 'css':
    case 'scss':
      return 'css';
    case 'html':
    case 'htm':
      return 'html';
    case 'xml':
      return 'xml';
    case 'txt':
      return 'txt';
    default:
      return `.${ext}`;
  }
}

function isReadmeBaseName(baseLower: string): boolean {
  return ['readme.md', 'readme.txt', 'readme', 'readme.rst', 'readme.adoc'].includes(baseLower);
}

function extractReadmeExcerpt(snippets: Array<[string, string]>): string | null {
  for (const [path, text] of snippets) {
    const base = (path.replaceAll('\\', '/').split('/').at(-1) ?? '').toLowerCase();
    if (!isReadmeBaseName(base)) continue;
    const lines: string[] = [];
    for (const raw of text.split(/\r?\n/)) {
      const trimmed = raw.trim().replace(/^#+/, '').trim();
      if (
        !trimmed ||
        trimmed.startsWith('![') ||
        trimmed.startsWith('[![') ||
        trimmed.startsWith('```') ||
        trimmed.startsWith('===') ||
        trimmed.startsWith('---')
      ) {
        continue;
      }
      lines.push(trimmed);
      if (lines.join(' ').length >= 180 || lines.length >= 2) break;
    }
    const clean = lines.join(' — ').slice(0, 220);
    if (clean) return clean;
  }
  return null;
}

function extractManifestNamesAndDescriptions(
  snippets: Array<[string, string]>,
): { names: string[]; descs: string[] } {
  const names: string[] = [];
  const descs: string[] = [];

  for (const [path, text] of snippets) {
    const base = (path.replaceAll('\\', '/').split('/').at(-1) ?? '').toLowerCase();
    if (base === 'package.json') {
      try {
        const val = JSON.parse(text) as { name?: unknown; description?: unknown };
        if (typeof val.name === 'string' && val.name.trim() && !names.includes(val.name.trim())) {
          names.push(val.name.trim());
        }
        if (typeof val.description === 'string' && val.description.trim() && descs.length < 3) {
          descs.push(val.description.trim().slice(0, 180));
        }
      } catch {
        // Ignore invalid package.json during summary inference
      }
    } else if (base === 'cargo.toml') {
      for (const line of text.split(/\r?\n/)) {
        const trim = line.trim();
        if (trim.startsWith('name') && trim.includes('=')) {
          const val = trim.slice(trim.indexOf('=') + 1).trim().replace(/^['"]|['"]$/g, '').trim();
          if (val && !names.includes(val)) names.push(val);
        } else if (trim.startsWith('description') && trim.includes('=')) {
          const val = trim.slice(trim.indexOf('=') + 1).trim().replace(/^['"]|['"]$/g, '').trim();
          if (val && descs.length < 3) descs.push(val.slice(0, 180));
        }
      }
    } else if (base === 'cmakelists.txt') {
      const m = /project\(\s*([^\s)]+)/i.exec(text);
      if (m && m[1] && !names.includes(m[1])) {
        names.push(m[1]);
      }
    }
  }

  return { names, descs };
}

function buildDomainSignalCorpus(
  paths: string[],
  snippets: Array<[string, string]>,
): { tokens: Set<string>; corpusLower: string } {
  const tokens = new Set<string>();
  const chunks: string[] = [];
  const pushText = (text: string) => {
    const lower = text.toLowerCase();
    chunks.push(lower);
    for (const word of lower.split(/[^a-z0-9]+/)) {
      if (word.length >= 2) tokens.add(word);
    }
  };
  for (const p of paths) pushText(p);
  for (const [p, body] of snippets) {
    pushText(p);
    pushText(body.slice(0, 16 * 1024));
  }
  return { tokens, corpusLower: chunks.join('\n') };
}

function countSignals(tokens: Set<string>, corpusLower: string, needles: string[]): number {
  let count = 0;
  for (const needle of needles) {
    if (needle.includes('_') || needle.includes('-') || needle.includes('.') || needle.includes('/')) {
      if (corpusLower.includes(needle)) count++;
    } else if (tokens.has(needle)) {
      count++;
    }
  }
  return count;
}

export function inferProjectPurpose(opts: {
  filePaths: string[];
  filesMap?: Record<string, string>;
  entrypoints?: string[];
}): ProjectPurposeSummary {
  const paths = opts.filePaths;
  const snippets: Array<[string, string]> = Object.entries(opts.filesMap ?? {}).filter(([p]) => {
    const base = (p.replaceAll('\\', '/').split('/').at(-1) ?? '').toLowerCase();
    return (
      isReadmeBaseName(base) ||
      [
        'cargo.toml',
        'package.json',
        'tsconfig.json',
        'cmakelists.txt',
        'build.gradle',
        'build.gradle.kts',
        'settings.gradle',
        'settings.gradle.kts',
        'pyproject.toml',
        'go.mod',
      ].includes(base)
    );
  });
  const entrypoints = opts.entrypoints ?? [];

  if (paths.length === 0 && snippets.length === 0) {
    return {
      primaryDomain: 'empty-workspace',
      domainTags: [],
      subsystems: [],
      dataFlow: 'No files are loaded yet.',
      summaryLine: 'No project files are loaded yet.',
      readmeExcerpt: null,
      manifestNames: [],
    };
  }

  const { tokens, corpusLower } = buildDomainSignalCorpus(paths, snippets);
  const { names: manifestNames, descs: manifestDescs } = extractManifestNamesAndDescriptions(snippets);
  const readmeExcerpt = extractReadmeExcerpt(snippets);

  const videoCore = countSignals(tokens, corpusLower, [
    'codec',
    'codecs',
    'container',
    'containers',
    'demux',
    'demuxer',
    'mux',
    'muxer',
    'remux',
    'timeline',
    'keyframe',
    'keyframes',
    'mediacodec',
    'ffmpeg',
    'transcode',
    'subtitle',
    'subtitles',
    'video',
    'mp4',
    'mkv',
    'webm',
    'h264',
    'hevc',
    'av1',
    'yuv',
    'color_grade',
    'filtergraph',
    'compositor',
  ]);
  const videoSupport = countSignals(tokens, corpusLower, [
    'frame',
    'frames',
    'render',
    'renderer',
    'wgpu',
    'jni',
    'audio',
    'export',
    'clip',
    'clips',
    'track',
    'tracks',
    'decode',
    'decoder',
    'encode',
    'encoder',
    'playback',
    'scrub',
    'shader',
  ]);
  const videoScore = videoCore * 3 + (videoCore >= 1 ? videoSupport : 0);

  const aiRuntimeScore =
    countSignals(tokens, corpusLower, [
      'tokenizer',
      'kv_cache',
      'kv_ring',
      'transformer',
      'sampling',
      'quant',
      'weights',
      'vocab',
      'model_core',
      'engine_runner',
      'intent_router',
      'context_assembler',
      'rope_gqa',
      'inference',
      'llm',
    ]) * 2;

  const compilerScore =
    countSignals(tokens, corpusLower, [
      'compiler',
      'parser',
      'lexer',
      'ast',
      'project_scanner',
      'diagnostic',
      'diagnostics',
      'bracket_checker',
      'symbol_auditor',
      'grammar_guard',
      'rulebook',
      'typecheck',
      'bytecode',
      'codegen',
    ]) * 2;

  const uiScore =
    countSignals(tokens, corpusLower, [
      'src-tauri',
      'tauri',
      'react',
      'vite',
      'tailwind',
      'components',
      'workbench',
      'webview',
      'app_ui_windows',
      'tsx',
      'jsx',
      'html',
      'css',
    ]) * 2;

  const mobileScore =
    countSignals(tokens, corpusLower, [
      'build.gradle',
      'build.gradle.kts',
      'android',
      'kotlin',
      'mediacodec',
      'jni',
      'ndk',
      'compose',
      'activity',
      'apk',
    ]) * 2;

  const gameScore =
    countSignals(tokens, corpusLower, [
      'physics',
      'collision',
      'mesh',
      'ecs',
      'voxel',
      'sprite',
      'camera',
      'threejs',
      'opengl',
      'vulkan',
      'game',
    ]) * 2;

  const cliScore = countSignals(tokens, corpusLower, ['clap', 'structopt', 'cli', 'subcommand', 'argv']) * 2;

  const backendScore =
    countSignals(tokens, corpusLower, [
      'axum',
      'actix',
      'express',
      'server',
      'endpoint',
      'database',
      'postgres',
      'sqlite',
      'graphql',
      'grpc',
    ]) * 2;

  const ranked: Array<[string, number]> = [
    ['video-editor', videoScore],
    ['ai-workbench', aiRuntimeScore],
    ['compiler-tooling', compilerScore],
    ['ui-app', uiScore],
    ['mobile-android', mobileScore],
    ['game-engine', gameScore],
    ['cli-tool', cliScore],
    ['backend-service', backendScore],
  ];
  ranked.sort((a, b) => b[1] - a[1]);

  let primaryDomain = 'general-software';
  if (videoScore >= 4 && (videoCore >= 2 || (videoCore >= 1 && videoSupport >= 2))) {
    primaryDomain = 'video-editor';
  } else if (aiRuntimeScore >= 6 && uiScore >= 4) {
    primaryDomain = 'ai-workbench';
  } else if (ranked[0] && ranked[0][1] >= 4) {
    primaryDomain = ranked[0][0];
  } else if (
    paths.every((p) => {
      const l = p.toLowerCase();
      return l.endsWith('.json') || l.endsWith('.txt') || l.endsWith('.md') || l.endsWith('.toml');
    })
  ) {
    primaryDomain = 'workspace-config';
  }

  const domainTags = ranked.filter(([, s]) => s >= 4).slice(0, 4).map(([tag]) => tag);
  if (domainTags.length === 0) domainTags.push(primaryDomain);

  const subsystems: string[] = [];
  if (
    countSignals(tokens, corpusLower, [
      'codec',
      'codecs',
      'container',
      'containers',
      'demux',
      'demuxer',
      'mux',
      'muxer',
      'mp4',
      'mkv',
      'ffmpeg',
      'decode',
      'encode',
    ]) > 0
  ) {
    subsystems.push('core codecs & containers (demux/mux/decode/encode)');
  }
  if (
    countSignals(tokens, corpusLower, [
      'timeline',
      'track',
      'tracks',
      'clip',
      'clips',
      'audio',
      'subtitle',
      'subtitles',
      'keyframe',
    ]) > 0
  ) {
    subsystems.push('timeline composition, audio & subtitles');
  }
  if (
    countSignals(tokens, corpusLower, [
      'render',
      'renderer',
      'wgpu',
      'shader',
      'compositor',
      'gpu',
      'vulkan',
      'opengl',
    ]) > 0
  ) {
    subsystems.push('GPU / frame rendering pipeline');
  }
  if (countSignals(tokens, corpusLower, ['jni', 'mediacodec', 'ndk', 'android', 'build.gradle']) > 0) {
    subsystems.push('Android / JNI & MediaCodec hardware bridge');
  }
  if (primaryDomain === 'video-editor' && countSignals(tokens, corpusLower, ['export', 'transcode', 'remux']) > 0) {
    subsystems.push('media export & transcode pipeline');
  }
  if (
    countSignals(tokens, corpusLower, [
      'model_core',
      'tokenizer',
      'kv_cache',
      'kv_ring',
      'transformer',
      'sampling',
      'intent_router',
      'weights',
    ]) > 0
  ) {
    subsystems.push('local model runtime, tokenizer & intent router');
  }
  if (
    countSignals(tokens, corpusLower, [
      'path_guard',
      'backup_gate',
      'project_scanner',
      'bracket_checker',
      'diff_builder',
      'verify_gate',
    ]) > 0
  ) {
    subsystems.push('workspace security, diagnostics & diff review');
  }
  if (countSignals(tokens, corpusLower, ['src-tauri', 'app_ui_windows', 'react', 'vite', 'components', 'tsx']) > 0) {
    subsystems.push('desktop / React UI bridge (IPC)');
  }
  if (countSignals(tokens, corpusLower, ['tests', 'test', 'bench', 'smoke_runner', 'wiring_audit', 'scripts', 'tools']) > 0) {
    subsystems.push('automated tests & verification tools');
  }
  if (subsystems.length === 0 && entrypoints.length > 0) {
    subsystems.push(`main modules anchored at ${entrypoints.slice(0, 3).join(', ')}`);
  }

  const nameLabel = manifestNames.length > 0 ? ` (${manifestNames.slice(0, 2).join(', ')})` : '';
  let dataFlow: string;
  switch (primaryDomain) {
    case 'video-editor':
      dataFlow = subsystems.some((s) => s.includes('MediaCodec'))
        ? 'Media inputs are demuxed from containers and decoded via codecs or Android MediaCodec/JNI -> arranged on timeline tracks with audio and subtitles -> frames are composited/rendered (GPU/wgpu) -> muxed and exported.'
        : 'Media files are demuxed and decoded by codec modules -> sequenced on timeline tracks with audio and subtitles -> composited/rendered frame-by-frame -> muxed into an exported container.';
      break;
    case 'ai-workbench':
      dataFlow =
        'User prompts and workspace files pass through PathGuard and intent routing -> local model/rulebook and project scanner run diagnostics or stage diffs -> results are reviewed and applied in the UI via direct IPC.';
      break;
    case 'compiler-tooling':
      dataFlow =
        'Source files are tokenized/parsed against language rules -> analyzed for syntax and unresolved symbols -> emitted as structured diagnostics or checked outputs.';
      break;
    case 'ui-app':
      dataFlow =
        'Interactive UI panels dispatch typed actions through host bridge modules -> update workspace/app state -> render views and reviews cleanly.';
      break;
    case 'mobile-android':
      dataFlow =
        'Android UI/Kotlin layers invoke native or platform media/runtime modules via Gradle/JNI -> process data and render updates back to the app.';
      break;
    case 'game-engine':
      dataFlow =
        'Scene and entity systems update physics/state per tick -> submit meshes/shaders to the rendering pipeline -> present frames cleanly.';
      break;
    case 'backend-service':
      dataFlow =
        'Requests enter routing handlers -> execute domain validation/storage operations -> return structured service responses.';
      break;
    case 'workspace-config':
      dataFlow =
        'Workspace metadata and configuration JSON/text manifests define file graphs, change tracking, and security rules.';
      break;
    default:
      dataFlow =
        'Entrypoint modules load project configuration -> coordinate core domain modules -> produce outputs verified by build/test checks.';
  }

  let baseSummary: string;
  switch (primaryDomain) {
    case 'video-editor':
      baseSummary = `This project${nameLabel} is a video editing & media processing engine for decoding, timeline editing, GPU/frame rendering, audio/subtitles, and exporting media.`;
      break;
    case 'ai-workbench':
      baseSummary = `This project${nameLabel} is a local-first AI coding workbench combining a Rust inference/security/diagnostics core with a Tauri + React multi-pane IDE.`;
      break;
    case 'compiler-tooling':
      baseSummary = `This project${nameLabel} is a compiler/static-analysis codebase that parses source code, validates syntax/rules, and reports diagnostics.`;
      break;
    case 'ui-app':
      baseSummary = `This project${nameLabel} is an interactive desktop/web UI application structured around modular frontend components and host bindings.`;
      break;
    case 'mobile-android':
      baseSummary = `This project${nameLabel} is an Android/JVM application with Gradle build targets and native/platform integrations.`;
      break;
    case 'game-engine':
      baseSummary = `This project${nameLabel} is a 3D/game simulation engine handling scenes, shaders/rendering, and real-time updates.`;
      break;
    case 'cli-tool':
      baseSummary = `This project${nameLabel} is a command-line developer tool built around subcommands and automated file/build workflows.`;
      break;
    case 'backend-service':
      baseSummary = `This project${nameLabel} is a backend service handling routed requests, storage, and domain APIs.`;
      break;
    case 'workspace-config':
      baseSummary = `This workspace${nameLabel} holds project configuration, workspace graph metadata, and rule definitions.`;
      break;
    default:
      baseSummary = `This project${nameLabel} is a software codebase organized around ${entrypoints.length > 0 ? entrypoints.slice(0, 2).join(', ') : 'modular source and manifest files'}.`;
  }

  const summaryLine = manifestDescs[0]
    ? `${baseSummary} Manifest description: ${manifestDescs[0]}`
    : readmeExcerpt
      ? `${baseSummary} Notes: ${readmeExcerpt}`
      : baseSummary;

  return {
    primaryDomain,
    domainTags,
    subsystems,
    dataFlow,
    summaryLine,
    readmeExcerpt,
    manifestNames,
  };
}

function formatPurposeLeadLine(locale: ReplyLocale, purpose: ProjectPurposeSummary): string {
  const nameLabel =
    purpose.manifestNames.length > 0 ? ` (${purpose.manifestNames.slice(0, 2).join(', ')})` : '';
  const notesSuffix = purpose.readmeExcerpt
    ? locale === 'hindi'
      ? ` विवरण: ${purpose.readmeExcerpt}`
      : locale === 'hinglish'
        ? ` Notes: ${purpose.readmeExcerpt}`
        : ''
    : '';

  if (locale === 'english') {
    return purpose.summaryLine;
  }

  if (locale === 'hinglish') {
    let base: string;
    switch (purpose.primaryDomain) {
      case 'video-editor':
        base = `Yeh project${nameLabel} ek video editing aur media processing engine hai (decoding, timeline tracks, GPU/frame rendering, audio/subtitles, aur media export ke liye).`;
        break;
      case 'ai-workbench':
        base = `Yeh project${nameLabel} ek local-first AI coding workbench hai jisme Rust core (inference, security, diagnostics) aur Tauri + React multi-pane IDE hai.`;
        break;
      case 'compiler-tooling':
        base = `Yeh project${nameLabel} ek compiler aur static-analysis codebase hai jo code parse karke syntax aur errors check karta hai.`;
        break;
      case 'ui-app':
        base = `Yeh project${nameLabel} ek interactive desktop/web UI application hai jo modular components aur host bridge par chalta hai.`;
        break;
      case 'mobile-android':
        base = `Yeh project${nameLabel} ek Android/JVM application hai jisme Gradle build targets aur native/platform modules hain.`;
        break;
      case 'game-engine':
        base = `Yeh project${nameLabel} ek 3D/game simulation engine hai jo scenes, shaders/rendering, aur frame updates handle karta hai.`;
        break;
      case 'cli-tool':
        base = `Yeh project${nameLabel} ek command-line developer tool hai.`;
        break;
      case 'backend-service':
        base = `Yeh project${nameLabel} ek backend service hai.`;
        break;
      case 'workspace-config':
        base = `Yeh workspace${nameLabel} project configuration, graph metadata, aur workspace rules store karta hai.`;
        break;
      default:
        base = `Yeh project${nameLabel} ek software codebase hai jisme modular source files aur manifests hain.`;
    }
    return `${base}${notesSuffix}`;
  }

  let base: string;
  switch (purpose.primaryDomain) {
    case 'video-editor':
      base = `यह प्रोजेक्ट${nameLabel} एक वीडियो एडिटिंग और मीडिया प्रोसेसिंग इंजन है (डिकोडिंग, टाइमलाइन एडिटिंग, GPU/फ़्रेम रेंडरिंग, ऑडियो/सबटाइटल और एक्सपोर्ट के लिए)।`;
      break;
    case 'ai-workbench':
      base = `यह प्रोजेक्ट${nameLabel} एक लोकल-फ़र्स्ट AI कोडिंग वर्कबेंच है जिसमें Rust कोर और Tauri + React UI जुड़ा है।`;
      break;
    case 'compiler-tooling':
      base = `यह प्रोजेक्ट${nameLabel} एक कंपाइलर/स्टैटिक-एनालिसिस कोडबेस है जो सोर्स कोड पार्स करके सिंटैक्स व एरर जाँचता है।`;
      break;
    case 'ui-app':
      base = `यह प्रोजेक्ट${nameLabel} एक इंटरैक्टिव डेस्कटॉप/वेब UI एप्लिकेशन है।`;
      break;
    case 'mobile-android':
      base = `यह प्रोजेक्ट${nameLabel} एक Android/JVM एप्लिकेशन है जिसमें Gradle बिल्ड और नेटिव मॉड्यूल हैं।`;
      break;
    case 'game-engine':
      base = `यह प्रोजेक्ट${nameLabel} एक 3D/गेम सिमुलेशन इंजन है।`;
      break;
    case 'cli-tool':
      base = `यह प्रोजेक्ट${nameLabel} एक कमांड-लाइन डेवलपर टूल है।`;
      break;
    case 'backend-service':
      base = `यह प्रोजेक्ट${nameLabel} एक बैकएंड सर्विस है।`;
      break;
    case 'workspace-config':
      base = `यह कार्यक्षेत्र${nameLabel} प्रोजेक्ट कॉन्फ़िगरेशन और नियम सहेजता है।`;
      break;
    default:
      base = `यह प्रोजेक्ट${nameLabel} एक सॉफ़्टवेयर कोडबेस है।`;
  }
  return `${base}${notesSuffix}`;
}

export function formatProjectCheckSummary(opts: {
  prompt: string;
  filePaths: string[];
  activeFilePath: string | null;
  filesMap?: Record<string, string>;
  passedCount?: number;
  issues?: string[];
}): string {
  const locale = detectReplyLocale(opts.prompt);
  const totalFiles = opts.filePaths.length;

  if (totalFiles === 0) {
    if (locale === 'hindi') {
      return 'इस कार्यक्षेत्र में कोई प्रोजेक्ट फ़ाइल लोड नहीं है। शुरू करने के लिए फ़ोल्डर खोलें या नई फ़ाइल बनाएँ।';
    }
    if (locale === 'hinglish') {
      return 'Abhi koi project file load nahi hai. Shuru karne ke liye Open Folder se folder kholein ya nayi file banane ko bolein.';
    }
    return 'No project files are loaded yet. Open a project folder or create a new file to get started.';
  }

  const counts = new Map<string, number>();
  const entrypoints: string[] = [];
  for (const filePath of opts.filePaths) {
    const lang = detectLanguageOrExtension(filePath);
    counts.set(lang, (counts.get(lang) ?? 0) + 1);
    const base = (filePath.replaceAll('\\', '/').split('/').at(-1) ?? filePath).toLowerCase();
    if (
      ['main.rs', 'lib.rs', 'app.tsx', 'main.tsx', 'index.ts', 'index.html', 'server.ts'].includes(base) &&
      entrypoints.length < 6
    ) {
      entrypoints.push(filePath.replaceAll('\\', '/'));
    }
  }
  const sortedLangs = Array.from(counts.entries()).sort((a, b) =>
    b[1] !== a[1] ? b[1] - a[1] : a[0].localeCompare(b[0]),
  );
  const mainLangs = sortedLangs
    .slice(0, 4)
    .map(([lang, count]) => `${lang} (${count})`)
    .join(', ');

  const purpose = inferProjectPurpose({
    filePaths: opts.filePaths,
    filesMap: opts.filesMap,
    entrypoints,
  });
  const purposeLead = formatPurposeLeadLine(locale, purpose);
  const subsystemsNote =
    purpose.subsystems.length > 0
      ? locale === 'hindi'
        ? `\nमुख्य हिस्से: ${purpose.subsystems.slice(0, 3).join('; ')}।`
        : `\nSubsystems: ${purpose.subsystems.slice(0, 3).join('; ')}.`
      : '';

  const activeClean = opts.activeFilePath?.trim().replaceAll('\\', '/') || null;
  const issues = opts.issues ?? [];
  const passedCount = opts.passedCount ?? 0;

  const codeBlock =
    opts.filesMap && Object.keys(opts.filesMap).length > 0
      ? formatCodeContentsSummary(
          inspectCodeContents({
            filesMap: opts.filesMap,
            activeFilePath: activeClean,
            prompt: opts.prompt,
            maxFiles: 6,
          }),
          locale,
        )
      : '';
  const codeSuffix = codeBlock ? `\n\n${codeBlock}` : '';

  if (locale === 'hindi') {
    const activeNote = activeClean ? ` खुली फ़ाइल: ${activeClean}।` : '';
    const checkNote =
      issues.length > 0
        ? ` समस्याएँ मिलीं: ${issues.join(', ')}।`
        : passedCount > 0
          ? ` ${passedCount} फ़ाइलों की जाँच सफल रही।`
          : ' सभी दृश्य फ़ाइलें व्यवस्थित दिख रही हैं।';
    return `${purposeLead}${subsystemsNote}\nप्रोजेक्ट जाँच (${totalFiles} फ़ाइलें): मुख्य भाषाएँ: ${mainLangs}।${activeNote}${checkNote}\nअगला कदम: किसी फ़ाइल को पढ़ने, बदलने, कोड खोजने, या कंपाइल स्कैन चलाने के लिए कहें।${codeSuffix}`;
  }

  if (locale === 'hinglish') {
    const activeNote = activeClean ? ` Active file: ${activeClean}.` : '';
    const checkNote =
      issues.length > 0
        ? ` Issues mile: ${issues.join(', ')}.`
        : passedCount > 0
          ? ` ${passedCount} file${passedCount === 1 ? '' : 's'} ke syntax checks pass hue.`
          : ' Scanned project files clean dikh rahi hain.';
    return `${purposeLead}${subsystemsNote}\nProject check (${totalFiles} file${totalFiles === 1 ? '' : 's'}): Main languages: ${mainLangs}.${activeNote}${checkNote}\nNext: kisi file ko read ya edit karne, symbol search karne, ya compile scan chalane ko bolein.${codeSuffix}`;
  }

  const activeNote = activeClean ? ` Open file: ${activeClean}.` : '';
  const checkNote =
    issues.length > 0
      ? ` Issues found in: ${issues.join(', ')}.`
      : passedCount > 0
        ? ` Checks passed for ${passedCount} file${passedCount === 1 ? '' : 's'}.`
        : ' Visible project files look ready to inspect or edit.';
  return `${purposeLead}${subsystemsNote}\nProject check (${totalFiles} file${totalFiles === 1 ? '' : 's'}): Main languages: ${mainLangs}.${activeNote}${checkNote}\nNext: ask me to read or edit any file, search for symbols, or run a compile scan.${codeSuffix}`;
}

export function buildWorkflowSummary(opts: {
  prompt: string;
  filePaths: string[];
  filesMap?: Record<string, string>;
}): string {
  const locale = detectReplyLocale(opts.prompt);
  const paths = opts.filePaths;
  const totalFiles = paths.length;

  if (totalFiles === 0) {
    if (locale === 'hindi') {
      return 'इस कार्यक्षेत्र में अभी कोई प्रोजेक्ट फ़ाइल नहीं मिली। वर्कफ़्लो समझने के लिए फ़ोल्डर खोलें या फ़ाइल बनाएँ।';
    }
    if (locale === 'hinglish') {
      return 'Is workspace mein abhi koi project file nahi mili. Workflow samajhne ke liye Open Folder se folder kholein ya nayi file banayein.';
    }
    return 'No project files are loaded yet. Open a project folder or create files so I can learn its workflow.';
  }

  const langCounts = new Map<string, number>();
  const manifests: string[] = [];
  const entrypoints: string[] = [];
  const keyDirs: string[] = [];

  const priorityDirs = [
    'codecs',
    'timeline',
    'render',
    'audio',
    'subtitle',
    'export',
    'media',
    'jni',
    'src-tauri',
    'crates',
    'app_ui_windows',
    'core',
    'engine',
    'runtime',
    'compiler',
    'src',
    'app',
    'packages',
    'tests',
  ];
  for (const dir of priorityDirs) {
    if (
      paths.some((p) => {
        const norm = p.replaceAll('\\', '/').toLowerCase();
        return norm.startsWith(`${dir}/`) || norm.includes(`/${dir}/`);
      }) &&
      !keyDirs.some((d) => d.toLowerCase() === dir)
    ) {
      keyDirs.push(dir);
    }
  }
  for (const p of paths) {
    const norm = p.replaceAll('\\', '/');
    const slash = norm.indexOf('/');
    if (slash > 0) {
      const top = norm.slice(0, slash);
      if (!keyDirs.includes(top) && keyDirs.length < 10) {
        keyDirs.push(top);
      }
    }
  }

  for (const rel of paths) {
    const norm = rel.replaceAll('\\', '/');
    const base = (norm.split('/').at(-1) ?? norm).toLowerCase();
    const lang = detectLanguageOrExtension(norm);
    langCounts.set(lang, (langCounts.get(lang) ?? 0) + 1);

    if (
      [
        'cargo.toml',
        'package.json',
        'tsconfig.json',
        'cmakelists.txt',
        'build.gradle',
        'build.gradle.kts',
        'settings.gradle',
        'settings.gradle.kts',
        'pyproject.toml',
        'go.mod',
      ].includes(base) &&
      manifests.length < 8
    ) {
      manifests.push(norm);
    }
    if (
      ['main.rs', 'lib.rs', 'app.tsx', 'main.tsx', 'index.ts', 'index.html', 'server.ts'].includes(base) &&
      entrypoints.length < 6
    ) {
      entrypoints.push(norm);
    }
  }

  const langsText = Array.from(langCounts.entries())
    .sort((a, b) => (b[1] !== a[1] ? b[1] - a[1] : a[0].localeCompare(b[0])))
    .slice(0, 5)
    .map(([l, c]) => `${l} (${c})`)
    .join(', ');

  const dirsText = keyDirs.length > 0 ? keyDirs.join(', ') : 'workspace root';
  const manifestsText = manifests.length > 0 ? manifests.slice(0, 6).join(', ') : 'none detected';
  const entryText = entrypoints.length > 0 ? entrypoints.slice(0, 5).join(', ') : 'none detected';

  const filesMap = opts.filesMap ?? {};
  const hasCargo = manifests.some((m) => m.toLowerCase().endsWith('cargo.toml'));
  const hasPkg = manifests.some((m) => m.toLowerCase().endsWith('package.json'));
  const hasGradle = manifests.some((m) => m.toLowerCase().includes('build.gradle'));
  const hasCmake = manifests.some((m) => m.toLowerCase().endsWith('cmakelists.txt'));
  const hasPy = manifests.some((m) => m.toLowerCase().endsWith('pyproject.toml'));
  const hasGo = manifests.some((m) => m.toLowerCase().endsWith('go.mod'));

  const flowSteps: string[] = [];
  if (hasCargo) {
    const hasTauri = paths.some((p) => p.replaceAll('\\', '/').includes('src-tauri/'));
    flowSteps.push(
      hasTauri
        ? 'Rust backend + Tauri desktop bridge (build checks & unit tests via Cargo)'
        : 'Rust Cargo package/workspace (build checks & unit tests)',
    );
  }
  if (hasPkg) {
    const scripts: string[] = [];
    for (const m of manifests) {
      if (!m.toLowerCase().endsWith('package.json')) continue;
      const raw = filesMap[m];
      if (!raw) continue;
      try {
        const parsed = JSON.parse(raw) as { scripts?: Record<string, unknown> };
        for (const key of ['dev', 'build', 'lint', 'test', 'typecheck']) {
          if (parsed.scripts && typeof parsed.scripts[key] === 'string' && !scripts.includes(key)) {
            scripts.push(key);
          }
        }
      } catch {
        // Ignore malformed package.json while summarizing workflow
      }
    }
    const uiScope = paths.some((p) => p.replaceAll('\\', '/').startsWith('app_ui_windows/'))
      ? 'Frontend UI (`app_ui_windows`)'
      : 'Node/TypeScript bundle';
    flowSteps.push(
      scripts.length > 0
        ? `${uiScope} scripts in \`package.json\` (${scripts.join(', ')})`
        : `${uiScope} managed via \`package.json\``,
    );
  }
  if (hasGradle) {
    flowSteps.push('Android/JVM build & tests via Gradle (`build.gradle*`)');
  }
  if (hasCmake) {
    flowSteps.push('C/C++ targets built via `CMakeLists.txt`');
  }
  if (hasPy) {
    flowSteps.push('Python project verified via module compilation/tests');
  }
  if (hasGo) {
    flowSteps.push('Go module built & tested via `go.mod`');
  }
  if (flowSteps.length === 0) {
    flowSteps.push('File-level inspection, syntax checks, and staged workspace diffs');
  }

  const purpose = inferProjectPurpose({
    filePaths: paths,
    filesMap,
    entrypoints,
  });
  const purposeLead = formatPurposeLeadLine(locale, purpose);
  const subsystemsText =
    purpose.subsystems.length > 0 ? purpose.subsystems.join('; ') : 'modular workspace files';
  const flowText = flowSteps.join('; ');

  const codeBlock =
    Object.keys(filesMap).length > 0
      ? formatCodeContentsSummary(
          inspectCodeContents({
            filesMap,
            prompt: opts.prompt,
            maxFiles: 6,
          }),
          locale,
        )
      : '';
  const codeSuffix = codeBlock ? `\n\n${codeBlock}` : '';

  if (locale === 'hindi') {
    return `${purposeLead}\n- मुख्य हिस्से: ${subsystemsText}\n- डेटा प्रवाह: ${purpose.dataFlow}\n- मुख्य फ़ोल्डर: ${dirsText}\n- भाषाएँ (${totalFiles} फ़ाइलें): ${langsText}\n- मैनिफ़ेस्ट: ${manifestsText}\n- एंट्रीपॉइंट: ${entryText}\n- बिल्ड/टेस्ट प्रवाह: ${flowText}\nअगला कदम: किसी मॉड्यूल को पढ़ने, बदलने या कंपाइल स्कैन चलाने को कहें।${codeSuffix}`;
  }
  if (locale === 'hinglish') {
    return `${purposeLead}\n- Subsystems: ${subsystemsText}\n- Data flow: ${purpose.dataFlow}\n- Key folders: ${dirsText}\n- Languages (${totalFiles} files): ${langsText}\n- Manifests: ${manifestsText}\n- Entrypoints: ${entryText}\n- Build & test flow: ${flowText}\nNext: kisi subsystem/file ko read karne, edit karne, ya compile scan chalane ko bolein.${codeSuffix}`;
  }
  return `${purposeLead}\n- Subsystems: ${subsystemsText}\n- Data flow: ${purpose.dataFlow}\n- Key folders (${totalFiles} file${totalFiles === 1 ? '' : 's'}): ${dirsText}\n- Languages: ${langsText}\n- Manifests: ${manifestsText}\n- Entrypoints: ${entryText}\n- Build & test flow: ${flowText}\nNext: ask to inspect any subsystem, search a symbol, or run a compile scan.${codeSuffix}`;
}

function parentDir(relPath: string): string {
  const idx = relPath.lastIndexOf('/');
  return idx >= 0 ? relPath.slice(0, idx) : '';
}

function normalizeRelJoin(baseDir: string, spec: string): string | null {
  const parts = baseDir ? baseDir.split('/').filter(Boolean) : [];
  for (const seg of spec.replaceAll('\\', '/').split('/')) {
    if (!seg || seg === '.') continue;
    if (seg === '..') {
      if (parts.length === 0) return null;
      parts.pop();
    } else {
      parts.push(seg);
    }
  }
  return parts.length > 0 ? parts.join('/') : null;
}

function checkCodeDelimiters(relPath: string, content: string, ext: string): ProjectDiagnostic[] {
  const isRust = ext === 'rs';
  const isJsLike = ['ts', 'tsx', 'js', 'jsx', 'mts', 'cts', 'mjs', 'cjs'].includes(ext);
  const diagnostics: ProjectDiagnostic[] = [];
  const stack: Array<{ ch: string; line: number }> = [];
  let line = 1;
  let prevSig = '';

  for (let i = 0; i < content.length; i++) {
    const ch = content[i];
    const next = content[i + 1] ?? '';

    if (ch === '\n') {
      line++;
      continue;
    }
    if (ch === ' ' || ch === '\t' || ch === '\r') {
      continue;
    }

    if (ch === '/' && next === '/') {
      while (i < content.length && content[i] !== '\n') i++;
      if (content[i] === '\n') line++;
      continue;
    }

    if (ch === '/' && next === '*') {
      i += 2;
      while (i < content.length - 1 && !(content[i] === '*' && content[i + 1] === '/')) {
        if (content[i] === '\n') line++;
        i++;
      }
      i++;
      continue;
    }

    // JS/TS regex literals after operators, open delimiters, statement start, etc.
    if (
      isJsLike &&
      ch === '/' &&
      next !== '/' &&
      next !== '*' &&
      (prevSig === '' || '(=[,;:!?&|+-*~^{}'.includes(prevSig))
    ) {
      let k = i + 1;
      let inClass = false;
      let closed = false;
      while (k < content.length && content[k] !== '\n') {
        if (content[k] === '\\') {
          k += 2;
          continue;
        }
        if (content[k] === '[') inClass = true;
        else if (content[k] === ']' && inClass) inClass = false;
        else if (content[k] === '/' && !inClass) {
          closed = true;
          break;
        }
        k++;
      }
      if (closed) {
        i = k;
        prevSig = '/';
        continue;
      }
    }

    // Rust raw string literals: r#"..."#, r##"..."##, br#"..."#
    if (
      isRust &&
      (ch === 'r' || (ch === 'b' && next === 'r')) &&
      (i === 0 || !/[A-Za-z0-9_]/.test(content[i - 1]))
    ) {
      let cursor = ch === 'b' ? i + 2 : i + 1;
      let hashes = 0;
      while (cursor < content.length && content[cursor] === '#') {
        hashes++;
        cursor++;
      }
      if (hashes > 0 && content[cursor] === '"') {
        cursor++;
        while (cursor < content.length) {
          if (content[cursor] === '\n') line++;
          if (content[cursor] === '"' && content.slice(cursor + 1, cursor + 1 + hashes) === '#'.repeat(hashes)) {
            cursor += hashes;
            break;
          }
          cursor++;
        }
        i = cursor;
        prevSig = '"';
        continue;
      }
    }

    if (ch === '"' || ch === '`') {
      const quote = ch;
      i++;
      while (i < content.length) {
        if (content[i] === '\\') {
          i += 2;
          continue;
        }
        if (content[i] === '\n') line++;
        if (content[i] === quote) break;
        i++;
      }
      prevSig = quote;
      continue;
    }

    if (ch === "'") {
      if (isRust) {
        if (next === '\\') {
          i += 2;
          const limit = Math.min(content.length, i + 12);
          while (i < limit && content[i] !== '\n') {
            if (content[i] === "'") break;
            i++;
          }
          prevSig = "'";
          continue;
        }
        if (i + 2 < content.length && next !== '\n' && next !== "'" && content[i + 2] === "'") {
          i += 2;
          prevSig = "'";
          continue;
        }
        // Lifetime apostrophe such as 'a or 'static
        prevSig = "'";
        continue;
      }
      i++;
      while (i < content.length && content[i] !== '\n') {
        if (content[i] === '\\') {
          i += 2;
          continue;
        }
        if (content[i] === "'") break;
        i++;
      }
      prevSig = "'";
      continue;
    }

    if (ch === '{' || ch === '(' || ch === '[') {
      stack.push({ ch, line });
    } else if (ch === '}' || ch === ')' || ch === ']') {
      const expected = ch === '}' ? '{' : ch === ')' ? '(' : '[';
      const top = stack.pop();
      if (!top) {
        diagnostics.push({
          category: 'error',
          filePath: relPath,
          line,
          reason: `Unexpected closing delimiter '${ch}'.`,
        });
      } else if (top.ch !== expected) {
        const expectedCloser = top.ch === '{' ? '}' : top.ch === '(' ? ')' : ']';
        diagnostics.push({
          category: 'error',
          filePath: relPath,
          line,
          reason: `Mismatched '${ch}' for '${top.ch}' opened on line ${top.line} (expected '${expectedCloser}').`,
        });
      }
    }
    prevSig = ch;
  }

  while (stack.length > 0) {
    const unclosed = stack.pop()!;
    const closer = unclosed.ch === '{' ? '}' : unclosed.ch === '(' ? ')' : ']';
    diagnostics.push({
      category: 'error',
      filePath: relPath,
      line: unclosed.line,
      reason: `Unclosed '${unclosed.ch}' (missing '${closer}').`,
    });
  }

  return diagnostics;
}

function approximateJsonErrorLine(content: string, errorMessage: string): number {
  const lineMatch = /\bline\s+(\d+)\b/i.exec(errorMessage);
  if (lineMatch) return Math.max(1, Number(lineMatch[1]));
  const posMatch = /\bposition\s+(\d+)\b/i.exec(errorMessage);
  if (posMatch) {
    const pos = Number(posMatch[1]);
    return content.slice(0, pos).split('\n').length;
  }
  return 1;
}

export function scanInMemoryProjectFiles(files: Record<string, string>): ProjectScanReport {
  const MAX_FILES = 512;
  const MAX_DIAGNOSTICS = 200;

  const normalizedEntries = Object.entries(files)
    .map(([k, v]) => [k.replaceAll('\\', '/'), v] as const)
    .sort(([a], [b]) => a.localeCompare(b))
    .slice(0, MAX_FILES);

  const knownPaths = new Set(normalizedEntries.map(([k]) => k.toLowerCase()));
  const errors: ProjectDiagnostic[] = [];
  const unresolved: ProjectDiagnostic[] = [];

  const pushDiag = (diag: ProjectDiagnostic) => {
    if (errors.length + unresolved.length >= MAX_DIAGNOSTICS) return;
    if (diag.category === 'error') errors.push(diag);
    else unresolved.push(diag);
  };

  for (const [relPath, content] of normalizedEntries) {
    const lower = relPath.toLowerCase();
    const dot = lower.lastIndexOf('.');
    const ext = dot >= 0 ? lower.slice(dot + 1) : '';
    const base = lower.split('/').at(-1) ?? lower;
    const baseDir = parentDir(relPath);

    if (ext === 'json') {
      try {
        JSON.parse(content);
      } catch (err) {
        const msg = err instanceof Error ? err.message : 'Invalid JSON syntax.';
        pushDiag({
          category: 'error',
          filePath: relPath,
          line: approximateJsonErrorLine(content, msg),
          reason: `Invalid JSON syntax: ${msg}`,
        });
      }
    } else if (
      ['rs', 'ts', 'tsx', 'js', 'jsx', 'mts', 'cts', 'mjs', 'cjs', 'kt', 'kts', 'java', 'c', 'cc', 'cpp', 'cxx', 'h', 'hpp', 'css', 'scss'].includes(
        ext,
      )
    ) {
      for (const diag of checkCodeDelimiters(relPath, content, ext)) {
        pushDiag(diag);
      }
    }

    const lines = content.replace(/\r\n/g, '\n').split('\n');

    if (['ts', 'tsx', 'js', 'jsx', 'mts', 'cts', 'mjs', 'cjs'].includes(ext)) {
      const importRe =
        /(?:import\s+(?:[^'"]*?\s+from\s+)?|export\s+[^'"]*?\s+from\s+|require\s*\(\s*|import\s*\(\s*)['"](\.[^'"]+)['"]/g;
      const exts = ['', '.ts', '.tsx', '.js', '.jsx', '.mts', '.cts', '.mjs', '.cjs', '.json', '.css'];
      const idxs = ['/index.ts', '/index.tsx', '/index.js', '/index.jsx', '/index.mts', '/index.mjs'];

      for (let i = 0; i < lines.length; i++) {
        const lineText = lines[i];
        const trimmed = lineText.trim();
        if (trimmed.startsWith('//') || trimmed.startsWith('*')) continue;
        importRe.lastIndex = 0;
        let match: RegExpExecArray | null;
        while ((match = importRe.exec(lineText)) !== null) {
          const spec = match[1];
          const resolved = normalizeRelJoin(baseDir, spec);
          if (!resolved) {
            pushDiag({
              category: 'unresolved',
              filePath: relPath,
              line: i + 1,
              reason: `Relative import '${spec}' escapes the project root.`,
            });
            continue;
          }
          const stems = [resolved];
          if (resolved.endsWith('.js')) {
            const stem = resolved.slice(0, -3);
            stems.push(`${stem}.ts`, `${stem}.tsx`);
          } else if (resolved.endsWith('.mjs')) {
            stems.push(`${resolved.slice(0, -4)}.mts`);
          } else if (resolved.endsWith('.cjs')) {
            stems.push(`${resolved.slice(0, -4)}.cts`);
          }
          const found = stems.some(
            (stem) =>
              exts.some((e) => knownPaths.has(`${stem}${e}`.toLowerCase())) ||
              idxs.some((sfx) => knownPaths.has(`${stem}${sfx}`.toLowerCase())),
          );
          if (!found) {
            pushDiag({
              category: 'unresolved',
              filePath: relPath,
              line: i + 1,
              reason: `Unresolved relative import '${spec}' (target file not found).`,
            });
          }
        }
      }
    } else if (ext === 'rs') {
      const modRe = /^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+([a-zA-Z_][a-zA-Z0-9_]*)\s*;/;
      const pathAttrRe = /#\[path\s*=\s*"([^"]+)"\]/;
      const fileName = relPath.split('/').at(-1) ?? relPath;
      for (let i = 0; i < lines.length; i++) {
        const cap = modRe.exec(lines[i]);
        if (!cap) continue;
        const modName = cap[1];
        let explicitPath: string | null = null;
        for (let back = 1; back <= 3 && i >= back; back++) {
          const attrCap = pathAttrRe.exec(lines[i - back]);
          if (attrCap) {
            explicitPath = attrCap[1];
            break;
          }
        }
        if (explicitPath) {
          const resolved = normalizeRelJoin(baseDir, explicitPath);
          if (!resolved || !knownPaths.has(resolved.toLowerCase())) {
            pushDiag({
              category: 'unresolved',
              filePath: relPath,
              line: i + 1,
              reason: `Unresolved Rust module '${modName}' (#[path = "${explicitPath}"] not found).`,
            });
          }
          continue;
        }
        const modDir =
          fileName === 'lib.rs' || fileName === 'main.rs' || fileName === 'mod.rs'
            ? baseDir
            : baseDir
              ? `${baseDir}/${fileName.replace(/\.rs$/i, '')}`
              : fileName.replace(/\.rs$/i, '');
        const direct = modDir ? `${modDir}/${modName}.rs` : `${modName}.rs`;
        const nested = modDir ? `${modDir}/${modName}/mod.rs` : `${modName}/mod.rs`;
        if (!knownPaths.has(direct.toLowerCase()) && !knownPaths.has(nested.toLowerCase())) {
          pushDiag({
            category: 'unresolved',
            filePath: relPath,
            line: i + 1,
            reason: `Unresolved Rust module '${modName}' (expected ${direct} or ${nested}).`,
          });
        }
      }
    } else if (['c', 'cc', 'cpp', 'cxx', 'h', 'hpp'].includes(ext)) {
      const incRe = /^\s*#include\s+"([^"]+)"/;
      for (let i = 0; i < lines.length; i++) {
        const cap = incRe.exec(lines[i]);
        if (!cap) continue;
        const header = cap[1];
        const candidates = [
          normalizeRelJoin(baseDir, header),
          normalizeRelJoin('', header),
          normalizeRelJoin('include', header),
        ].filter((c): c is string => Boolean(c));
        if (!candidates.some((c) => knownPaths.has(c.toLowerCase()))) {
          pushDiag({
            category: 'unresolved',
            filePath: relPath,
            line: i + 1,
            reason: `Unresolved local header '${header}'.`,
          });
        }
      }
    }

    if (ext !== 'md' && ext !== 'txt') {
      for (let i = 0; i < lines.length; i++) {
        const marker = extractCommentCodeMarker(lines[i], relPath);
        if (!marker) continue;
        if (marker.kind === 'todo!' || marker.kind === 'unimplemented!') {
          pushDiag({
            category: 'unresolved',
            filePath: relPath,
            line: i + 1,
            reason: 'Unimplemented placeholder macro found.',
          });
        } else {
          pushDiag({
            category: 'unresolved',
            filePath: relPath,
            line: i + 1,
            reason: `Unresolved ${marker.kind}: ${marker.excerpt.slice(0, 80)}`,
          });
        }
      }
    }

    if (base === 'package.json') {
      try {
        const parsed = JSON.parse(content) as Record<string, unknown>;
        for (const field of ['main', 'module', 'types']) {
          const val = parsed[field];
          if (typeof val === 'string') {
            const target = val.trim();
            if (target && !target.startsWith('http') && !target.startsWith('dist/') && !target.startsWith('./dist/')) {
              const resolved = normalizeRelJoin(baseDir, target);
              if (resolved && !knownPaths.has(resolved.toLowerCase())) {
                pushDiag({
                  category: 'unresolved',
                  filePath: relPath,
                  line: 1,
                  reason: `Manifest entry '${target}' in package.json '${field}' was not found.`,
                });
              }
            }
          }
        }
      } catch {
        // JSON syntax error already emitted above
      }
    } else if (base === 'cargo.toml') {
      const hasWorkspace = content.includes('[workspace]');
      const pathRe = /^\s*path\s*=\s*"([^"]+)"/;
      const explicitPaths: Array<{ line: number; target: string }> = [];
      for (let i = 0; i < lines.length; i++) {
        const cap = pathRe.exec(lines[i]);
        if (cap) explicitPaths.push({ line: i + 1, target: cap[1].trim() });
      }
      for (const item of explicitPaths) {
        const resolved = normalizeRelJoin(baseDir, item.target);
        if (!resolved || !knownPaths.has(resolved.toLowerCase())) {
          pushDiag({
            category: 'unresolved',
            filePath: relPath,
            line: item.line,
            reason: `Cargo.toml target path '${item.target}' was not found.`,
          });
        }
      }
      if (!hasWorkspace && explicitPaths.length === 0) {
        const libRs = normalizeRelJoin(baseDir, 'src/lib.rs');
        const mainRs = normalizeRelJoin(baseDir, 'src/main.rs');
        const hasLib = Boolean(libRs && knownPaths.has(libRs.toLowerCase()));
        const hasMain = Boolean(mainRs && knownPaths.has(mainRs.toLowerCase()));
        if (!hasLib && !hasMain) {
          pushDiag({
            category: 'unresolved',
            filePath: relPath,
            line: 1,
            reason: 'Cargo.toml has no src/lib.rs, src/main.rs, or explicit target path.',
          });
        }
      }
    }
  }

  return {
    scannedFiles: normalizedEntries.length,
    errors,
    unresolved,
  };
}

export function formatCompileDiagnosticsReply(opts: {
  prompt: string;
  report: ProjectScanReport;
}): string {
  const locale = detectReplyLocale(opts.prompt);
  const { scannedFiles, errors, unresolved } = opts.report;

  if (scannedFiles === 0) {
    if (locale === 'hindi') {
      return 'स्कैन करने के लिए कोई प्रोजेक्ट फ़ाइल नहीं मिली। पहले फ़ोल्डर खोलें या फ़ाइल बनाएँ।';
    }
    if (locale === 'hinglish') {
      return 'Scan karne ke liye koi project file nahi mili. Pehle folder kholein ya file banayein.';
    }
    return 'No project files were found to scan. Open a folder or create files first.';
  }

  if (errors.length === 0 && unresolved.length === 0) {
    if (locale === 'hindi') {
      return `प्रोजेक्ट स्कैन पूरा हुआ (${scannedFiles} फ़ाइलें जाँची गईं): कोई सिंटैक्स एरर या अनसुलझा रेफ़रेंस नहीं मिला।`;
    }
    if (locale === 'hinglish') {
      return `Compile scan complete (${scannedFiles} files checked): koi syntax error ya unresolved reference nahi mila.`;
    }
    return `Compile scan complete (${scannedFiles} file${scannedFiles === 1 ? '' : 's'} checked): no syntax errors or unresolved references found.`;
  }

  const lines: string[] = [];
  if (locale === 'hindi') {
    lines.push(`प्रोजेक्ट स्कैन (${scannedFiles} फ़ाइलें): ${errors.length} त्रुटियाँ, ${unresolved.length} अनसुलझे आइटम।`);
  } else if (locale === 'hinglish') {
    lines.push(`Compile scan (${scannedFiles} files): ${errors.length} error(s), ${unresolved.length} unresolved item(s).`);
  } else {
    lines.push(
      `Compile scan (${scannedFiles} file${scannedFiles === 1 ? '' : 's'} checked): ${errors.length} error${errors.length === 1 ? '' : 's'}, ${unresolved.length} unresolved.`,
    );
  }

  if (errors.length > 0) {
    lines.push('Errors:');
    for (const diag of errors.slice(0, 12)) {
      lines.push(`- ${diag.filePath}:${diag.line} — ${diag.reason}`);
    }
    if (errors.length > 12) {
      lines.push(`- ...and ${errors.length - 12} more error(s)`);
    }
  }
  if (unresolved.length > 0) {
    lines.push('Unresolved:');
    for (const diag of unresolved.slice(0, 12)) {
      lines.push(`- ${diag.filePath}:${diag.line} — ${diag.reason}`);
    }
    if (unresolved.length > 12) {
      lines.push(`- ...and ${unresolved.length - 12} more unresolved item(s)`);
    }
  }

  return lines.join('\n');
}

function isExplicitHelpCommand(prompt: string): boolean {
  const lower = prompt.trim().toLowerCase();
  return lower === '/help' || lower.startsWith('/help ');
}

function isGreetingPrompt(prompt: string): boolean {
  const trimmed = prompt.trim();
  const lower = trimmed.toLowerCase();
  const prefixes = [
    'hi',
    'hello',
    'hey',
    'good morning',
    'good afternoon',
    'good evening',
    'greetings',
    'namaste',
    'namaskar',
    'kya haal',
    'kya haal hai',
  ];
  return (
    prefixes.some(
      (g) =>
        lower === g ||
        lower.startsWith(`${g} `) ||
        lower.startsWith(`${g},`) ||
        lower.startsWith(`${g}!`) ||
        lower.startsWith(`${g}?`),
    ) ||
    trimmed.startsWith('नमस्ते') ||
    trimmed.startsWith('नमस्कार') ||
    trimmed.startsWith('क्या हाल')
  );
}

function isIdentityPrompt(prompt: string): boolean {
  const trimmed = prompt.trim();
  const lower = trimmed.toLowerCase();
  return (
    [
      'who are you',
      'what are you',
      'what can you do',
      'tell me about yourself',
      'how can you help',
      'tum kaun ho',
      'aap kaun ho',
      'tum kon ho',
      'aap kon ho',
      'tum kya kar sakte',
      'aap kya kar sakte',
      'kya kar sakte ho',
    ].some((p) => lower.includes(p)) ||
    ['आप कौन हैं', 'तुम कौन हो', 'आप क्या कर सकते हैं', 'तुम क्या कर सकते हो'].some((p) =>
      trimmed.includes(p),
    )
  );
}

function isThanksPrompt(prompt: string): boolean {
  const trimmed = prompt.trim();
  const cleaned = trimmed.toLowerCase().replace(/[.!?]+$/, '').trim();
  return (
    ['thanks', 'thank you', 'thx', 'ty', 'shukriya', 'dhanyavaad', 'dhanyawad'].some(
      (t) => cleaned === t || cleaned.startsWith(`${t} `) || cleaned.startsWith(`${t},`),
    ) ||
    trimmed.includes('शुक्रिया') ||
    trimmed.includes('धन्यवाद')
  );
}

function isAcknowledgmentPrompt(prompt: string): boolean {
  const trimmed = prompt.trim();
  const cleaned = trimmed.toLowerCase().replace(/[.!?]+$/, '').trim();
  const cleanedRaw = trimmed.replace(/[।.!?]+$/, '').trim();
  return (
    [
      'ok',
      'okay',
      'okey',
      'k',
      'got it',
      'understood',
      'makes sense',
      'sure',
      'alright',
      'cool',
      'nice',
      'great',
      'sounds good',
      'haan',
      'han',
      'ji',
      'theek hai',
      'thik hai',
      'theek',
      'thik',
      'samajh gaya',
      'samjha',
      'accha',
      'achha',
      'acha',
      'chalo',
      'badhiya',
      'badiya',
    ].includes(cleaned) ||
    ['ठीक है', 'ठीक', 'हाँ', 'जी', 'समझ गया', 'अच्छा', 'बढ़िया'].includes(cleanedRaw)
  );
}

function isWellbeingPrompt(prompt: string): boolean {
  const trimmed = prompt.trim();
  const lower = trimmed.toLowerCase();
  return (
    lower.includes('how are you') ||
    lower.includes("how's it going") ||
    lower.includes('kaise ho') ||
    lower.includes('kaise hain') ||
    trimmed.includes('कैसे हो') ||
    trimmed.includes('कैसे हैं')
  );
}

export function isConceptualCodingQuestion(prompt: string, hasFileTarget = false): boolean {
  if (hasFileTarget) return false;
  const trimmed = prompt.trim();
  const lower = trimmed.toLowerCase();
  if (
    lower.includes('this file') ||
    lower.includes('current file') ||
    lower.includes('active file') ||
    lower.includes('open file')
  ) {
    return false;
  }
  const conceptualPrefix = [
    'how do i ',
    'how does ',
    'how can i ',
    'how i can ',
    'how i cane ',
    'how to ',
    'why does ',
    'why is ',
    'what is a ',
    'what is an ',
    'what are ',
    'difference between ',
  ].some((prefix) => lower.startsWith(prefix));
  if (conceptualPrefix || isQuestionOrHowtoPrompt(trimmed)) return true;
  const codingKeywords = [
    'rust',
    'borrow',
    'lifetime',
    'async',
    'await',
    'tokio',
    'cargo',
    'typescript',
    'javascript',
    'react',
    'useeffect',
    'usestate',
    'tailwind',
    'css',
    'html',
    'tauri',
    'ipc',
    'json',
    'toml',
    'gradle',
    'kotlin',
    'cmake',
    'git',
    'sql',
    'python',
    'mutex',
    'trait',
  ];
  return trimmed.endsWith('?') && codingKeywords.some((kw) => containsAsciiWord(lower, kw));
}

export function isBasicConversationalPrompt(prompt: string, hasFileTarget = false): boolean {
  if (hasFileTarget) return false;
  return (
    isExplicitHelpCommand(prompt) ||
    isGreetingPrompt(prompt) ||
    isIdentityPrompt(prompt) ||
    isThanksPrompt(prompt) ||
    isAcknowledgmentPrompt(prompt) ||
    isWellbeingPrompt(prompt) ||
    isConceptualCodingQuestion(prompt, hasFileTarget)
  );
}

function answerGeneralCodingQuestion(prompt: string, locale: ReplyLocale): string | null {
  const lower = prompt.trim().toLowerCase();
  if (
    containsAsciiWord(lower, 'borrow') ||
    containsAsciiWord(lower, 'lifetime') ||
    (containsAsciiWord(lower, 'rust') &&
      (containsAsciiWord(lower, 'ownership') ||
        containsAsciiWord(lower, 'mut') ||
        containsAsciiWord(lower, 'reference')))
  ) {
    if (locale === 'hindi') {
      return 'Rust में एक समय पर या तो कई अपरिवर्तनीय रेफ़रेंस (&T) या फिर केवल एक परिवर्तनीय रेफ़रेंस (&mut T) हो सकता है। बॉरो एरर ठीक करने के लिए म्यूटेबल स्कोप छोटा रखें या अलग फ़ंक्शन में बाँटें।';
    }
    if (locale === 'hinglish') {
      return 'Rust mein ek waqt par ya toh multiple shared references (&T) ho sakte hain ya sirf ek mutable reference (&mut T). Borrow error fix karne ke liye mutable borrow ka scope chhota rakhein ya logic helper function mein split karein.';
    }
    return 'In Rust, a value can have multiple shared references (&T) or one exclusive mutable reference (&mut T) at a time. To fix borrow checker errors, shorten the mutable borrow scope, clone small values when needed, or extract independent helpers.';
  }

  if (
    containsAsciiWord(lower, 'async') ||
    containsAsciiWord(lower, 'await') ||
    containsAsciiWord(lower, 'tokio')
  ) {
    if (locale === 'hindi') {
      return '`async` फ़ंक्शन तुरंत चलने के बजाय Future लौटाते हैं—`.await` करने पर ही निष्पादन आगे बढ़ता है। थ्रेड ब्लॉक होने से बचाने के लिए `async` के अंदर नॉन-ब्लॉकिंग I/O रखें।';
    }
    if (locale === 'hinglish') {
      return '`async` functions Future return karte hain aur `.await` karne par hi execute hote hain. Blocking calls ko async task ke andar directly chalane se runtime stall ho sakta hai, isliye heavy sync kaam offload rakhein.';
    }
    return '`async` functions return a lazy Future/Promise that runs when awaited. Keep blocking I/O or heavy CPU loops off the async executor thread so UI/IPC tasks stay responsive.';
  }

  if (
    containsAsciiWord(lower, 'react') ||
    containsAsciiWord(lower, 'useeffect') ||
    containsAsciiWord(lower, 'usestate') ||
    containsAsciiWord(lower, 'typescript') ||
    containsAsciiWord(lower, 'tsx')
  ) {
    if (locale === 'hindi') {
      return 'React में स्टेट अपडेट एसिंक्रोनस और बैच होते हैं, इसलिए अगले रेंडर में नया मान दिखता है। अपडेट के लिए फ़ंक्शनल सेटर (`setX(prev => ...)`) और `useEffect` में सही डिपेंडेंसी ऐरे इस्तेमाल करें।';
    }
    if (locale === 'hinglish') {
      return 'React mein state updates batched hote hain aur next render mein reflect hote hain—previous state par depend ho toh `setX(prev => ...)` use karein, aur TypeScript props/events strictly type rakhein.';
    }
    return 'React state updates are batched and visible on the next render, so use functional updaters (`setState(prev => ...)`) when deriving from prior state and keep `useEffect` cleanup/dependencies accurate.';
  }

  if (containsAsciiWord(lower, 'tauri') || containsAsciiWord(lower, 'ipc')) {
    if (locale === 'hindi') {
      return 'Tauri में फ्रंटएंड सीधे `invoke(\'command_name\', args)` से Rust कमांड चलाता है—बिना किसी लोकलहोस्ट पोर्ट या HTTP सर्वर के।';
    }
    if (locale === 'hinglish') {
      return 'Tauri mein UI direct `invoke(\'command_name\', args)` se Rust backend ko call karta hai, bina kisi localhost port ya HTTP server ke.';
    }
    return 'In Tauri, the React UI communicates directly with Rust commands over native `invoke` IPC—no localhost HTTP/WebSocket ports required.';
  }

  if (
    containsAsciiWord(lower, 'git') ||
    containsAsciiWord(lower, 'commit') ||
    containsAsciiWord(lower, 'merge') ||
    containsAsciiWord(lower, 'rebase')
  ) {
    if (locale === 'hindi') {
      return 'Git में सुरक्षित कार्यप्रवाह के लिए छोटे फ़ोकस्ड कमिट रखें, कमिट से पहले डिफ़ जाँचें, और साझा ब्रांच पर `rebase` के बजाय `merge` प्राथमिकता दें।';
    }
    if (locale === 'hinglish') {
      return 'Git mein small focused commits rakhein, apply se pehle diff review karein, aur shared branches par history rewrite karne se bachein.';
    }
    return 'In Git, keep commits focused, review staged diffs before committing, and avoid rewriting history on shared branches.';
  }

  if (
    ['json', 'toml', 'cargo', 'gradle', 'cmake', 'rust'].some((kw) =>
      containsAsciiWord(lower, kw),
    )
  ) {
    if (locale === 'hindi') {
      return 'यह बिल्ड या कॉन्फ़िगरेशन विषय से जुड़ा है—यदि आप प्रोजेक्ट जाँचना चाहते हैं तो Compile बटन दबाएँ या किसी विशिष्ट फ़ाइल का नाम लिखें।';
    }
    if (locale === 'hinglish') {
      return 'Yeh coding/build configuration topic hai—agar aap specific syntax ya project file check karana chahte hain toh file ka naam ya code snippet batayein.';
    }
    return 'For language, manifest, or build config questions (Cargo, package.json, Gradle, CMake, or JSON/TOML), share the exact snippet or file name and I can inspect or explain it directly.';
  }

  return null;
}

export function answerHowToQuestion(prompt: string, locale: ReplyLocale): string | null {
  const trimmed = prompt.trim();
  if (!trimmed || !isQuestionOrHowtoPrompt(trimmed)) return null;
  const lower = trimmed.toLowerCase();

  // Video editor / media app architecture
  if (
    lower.includes('video editor') ||
    lower.includes('video editing') ||
    lower.includes('timeline editor') ||
    (lower.includes('video') && (lower.includes('edit') || lower.includes('editor') || lower.includes('app'))) ||
    trimmed.includes('वीडियो एडिटर')
  ) {
    if (locale === 'hindi') {
      return [
        'एक व्यावहारिक वीडियो एडिटर बनाने के मुख्य चरण:',
        '1. आर्किटेक्चर: मीडिया डिकोड/एनकोड कोर, टाइमलाइन डेटा मॉडल, और हल्की UI लेयर को अलग रखें।',
        '2. कोडेक्स व कंटेनर: FFmpeg/libx264/H.264/H.265, AAC ऑडियो, और MP4/MKV कंटेनरों के लिए डिकोडर-एनकोडर पाइपलाइन जोड़ें।',
        '3. रेंडरिंग पाइपलाइन: प्रीव्यू के लिए कम-रेज़ोल्यूशन प्रॉक्सी फ़्रेम और GPU/Canvas रेंडरिंग इस्तेमाल करें ताकि स्क्रबिंग स्मूथ रहे।',
        '4. UI और टाइमलाइन: मल्टी-ट्रैक वीडियो/ऑडियो टाइमलाइन, स्प्लिट/ट्रिम, कीफ़्रेम, और अनडू/रीडू कमांड स्टैक बनाएँ।',
        '5. बिल्ड और टेस्ट: पहले क्लिप इम्पोर्ट -> कट -> MP4 एक्सपोर्ट वाला MVP चलाएँ, फिर A/V सिंक और लंबे क्लिप की मेमोरी जाँचें।',
      ].join('\n');
    }
    if (locale === 'hinglish') {
      return [
        'Ek practical video editor banane ke core steps:',
        '1. Architecture: Media decode/encode core, timeline state model, aur UI layer ko alag rakhein.',
        '2. Codecs & Containers: FFmpeg ke through H.264/H.265 video, AAC audio, aur MP4/MKV containers handle karein.',
        '3. Rendering Pipeline: Smooth scrubbing ke liye proxy frames aur GPU/Canvas preview pipeline use karein.',
        '4. UI & Timeline: Multi-track timeline, split/trim, drag-drop clips, aur undo/redo command stack banayein.',
        '5. Build & Test: Pehle import -> trim -> export MVP banayein, phir A/V sync, dropped frames, aur memory usage test karein.',
      ].join('\n');
    }
    return [
      'To build a video editor, split the work into five clear layers:',
      '1. Architecture: Separate the media engine, non-destructive timeline state (tracks, clips, edits), and UI layer.',
      '2. Codecs & Containers: Use FFmpeg (or platform media APIs) to demux/decode and encode H.264/H.265 + AAC inside MP4/MKV containers.',
      '3. Rendering Pipeline: Decode preview frames off the UI thread, cache thumbnails/proxies, and composite effects on GPU/Canvas for smooth scrubbing.',
      '4. UI & Timeline: Build a zoomed multi-track timeline with playhead scrubbing, split/trim/ripple edits, keyboard shortcuts, and an undo/redo stack.',
      '5. Build & Test: Ship an MVP (import -> cut -> export MP4) first, then add automated tests for A/V sync, seek accuracy, and large-file memory bounds.',
    ].join('\n');
  }

  // Plugin / extension system
  if (lower.includes('plugin') || lower.includes('extension') || trimmed.includes('प्लगइन')) {
    if (locale === 'hindi') {
      return 'प्लगइन सिस्टम बनाने के लिए: (1) साफ़ मैनिफेस्ट स्कीमा (नाम, संस्करण, अनुमतियाँ) परिभाषित करें, (2) क्षमता सैंडबॉक्स से फ़ाइल/नेटवर्क पहुँच सीमित रखें, (3) लोड/अनलोग और त्रुटि आइसोलेशन हुक जोड़ें, और (4) सैंपल प्लगइन के साथ कॉन्ट्रैक्ट टेस्ट लिखें।';
    }
    if (locale === 'hinglish') {
      return 'Plugin system banane ke liye: (1) manifest schema (name, version, permissions) define karein, (2) capability sandbox se access limit rakhein, (3) load/unload aur error isolation hooks lagayein, aur (4) ek sample plugin ke saath contract tests likhein.';
    }
    return 'To design a safe plugin system: (1) define a versioned manifest schema with explicit capabilities, (2) load plugins behind a permission sandbox with strict timeouts, (3) expose a small stable host API with load/unload lifecycle hooks, and (4) verify compatibility with a sample plugin and contract tests.';
  }

  // Build / test / compile / debug workflow
  if (
    containsAsciiWord(lower, 'compile') ||
    containsAsciiWord(lower, 'build') ||
    containsAsciiWord(lower, 'test') ||
    containsAsciiWord(lower, 'debug')
  ) {
    if (locale === 'hindi') {
      return 'स्थिर बिल्ड और टेस्ट वर्कफ़्लो: (1) पहले सिंटैक्स/टाइप चेक चलाएँ, (2) मुख्य लॉजिक के छोटे यूनिट टेस्ट लिखें, (3) सबसे पहले मिली जड़ त्रुटि (root error) को ठीक करें ताकि नीचे के कैस्केड एरर अपने-आप हट जाएँ, और (4) बदलाव के बाद दोबारा बिल्ड और स्मोक टेस्ट चलाएँ।';
    }
    if (locale === 'hinglish') {
      return 'Clean build & test workflow: (1) pehle type/syntax check chalayein, (2) core logic ke unit tests add karein, (3) hamesha first root error fix karein (baaki cascade errors khud clear ho jaate hain), aur (4) edit ke baad re-build + smoke test run karein.';
    }
    return 'A reliable build and debug workflow: (1) run syntax/type checks first to catch structural breaks early, (2) fix the first root error before chasing cascading warnings, (3) isolate business logic behind focused unit tests, and (4) re-run the build and a quick smoke test after each small change.';
  }

  // General "how to create / make / build" architecture guide
  if (
    /\b(create|build|make|design|develop|implement|banaye|banaun|banau|banao)\b/i.test(lower) ||
    trimmed.includes('बनाएं') ||
    trimmed.includes('बनाएँ') ||
    trimmed.includes('बनाऊँ')
  ) {
    if (locale === 'hindi') {
      return [
        'इसे चरणबद्ध तरीके से बनाने का व्यावहारिक रास्ता:',
        '1. दायरा तय करें: मुख्य उपयोगकर्ता प्रवाह (MVP) और 2-3 ज़रूरी इनपुट/आउटपुट लिखें।',
        '2. आर्किटेक्चर बाँटें: डेटा/स्टेट मॉडल, कोर प्रोसेसिंग लॉजिक, और UI लेयर को अलग मॉड्यूल में रखें।',
        '3. छोटा स्लाइस बनाएँ: पहले एक एंड-टू-एंड वर्किंग फ़्लो पूरा करें, फिर अतिरिक्त फ़ीचर जोड़ें।',
        '4. जाँच और सुरक्षा: बाउंड्री चेक, एरर हैंडलिंग, और मुख्य रास्तों के ऑटोमेटेड टेस्ट जोड़ें।',
        'यदि आप अपना लक्ष्य स्टैक (Web, Desktop, या Mobile) बताएँ, तो मैं उसी के हिसाब से फ़ाइल संरचना और कोड कदम दे सकता हूँ।',
      ].join('\n');
    }
    if (locale === 'hinglish') {
      return [
        'Ise step-by-step banane ka practical approach:',
        '1. Scope lock karein: core MVP flow aur zaroori inputs/outputs pehle define karein.',
        '2. Architecture split karein: state/data model, core engine logic, aur UI layer alag modules mein rakhein.',
        '3. Vertical slice banayein: pehle ek end-to-end working path ship karein, phir polish aur extra features add karein.',
        '4. Test & safety: error handling, input validation, aur core flow ke automated tests zaroor add karein.',
        'Target stack (Web, Desktop, ya Mobile) batayein toh main exact folder structure aur build steps de sakta hoon.',
      ].join('\n');
    }
    return [
      'A practical way to build this step by step:',
      '1. Define the MVP: list the single core user flow and its exact inputs and outputs.',
      '2. Separate layers: keep the data/state model, core domain logic, and UI layer in distinct modules.',
      '3. Ship a vertical slice: get one end-to-end path working first before adding advanced features or polish.',
      '4. Build & verify: add validation, clean error handling, and focused tests for the core flow early.',
      'Share your target stack (web, desktop, or mobile) if you want a concrete folder layout and implementation plan.',
    ].join('\n');
  }

  return null;
}

export function buildBasicOrProjectChatReply(opts: {
  prompt: string;
  workspaceName?: string | null;
  filePaths: string[];
  activeFilePath: string | null;
  activeFileRole?: string | null;
  activeFileDetail?: string | null;
  mentionedFileDetail?: string | null;
  learnedWorkflowReply?: string | null;
  filesMap?: Record<string, string>;
}): { reply: string; affectedFiles: string[] } {
  const trimmed = opts.prompt.trim();
  const locale = detectReplyLocale(trimmed);
  const ws = opts.workspaceName?.trim() || null;
  const activeShort = opts.activeFilePath
    ? opts.activeFilePath.replaceAll('\\', '/').split('/').at(-1) ?? opts.activeFilePath
    : null;

  if (isExplicitHelpCommand(trimmed)) {
    if (locale === 'hindi') {
      return {
        reply:
          'किसी फ़ाइल को देखने या बदलने, नई फ़ाइल बनाने (जैसे "नई txt फ़ाइल बनाओ"), कोड खोजने, या बिल्ड जाँचने के लिए लिखें।',
        affectedFiles: [],
      };
    }
    if (locale === 'hinglish') {
      return {
        reply:
          'Kisi file ko padhne ya edit karne, nayi file banane (jaise "naya txt file banao"), symbol search karne, ya build check karne ke liye likhein.',
        affectedFiles: [],
      };
    }
    return {
      reply:
        'Ask me to inspect or edit a file, create a new file (for example "create notes.txt"), search for a symbol, or check the build.',
      affectedFiles: [],
    };
  }

  if (isGreetingPrompt(trimmed)) {
    if (locale === 'hindi') {
      if (ws && activeShort) {
        return {
          reply: `नमस्ते! सक्रिय कार्यक्षेत्र ${ws} है और ${activeShort} खुला है। बताइए क्या मदद करूँ?`,
          affectedFiles: [],
        };
      }
      if (ws) {
        return {
          reply: `नमस्ते! सक्रिय कार्यक्षेत्र ${ws} लोड है। बताइए आज क्या काम करना है?`,
          affectedFiles: [],
        };
      }
      return { reply: 'नमस्ते! बताइए आज किस फ़ाइल या काम में मदद करूँ?', affectedFiles: [] };
    }
    if (locale === 'hinglish') {
      if (ws && activeShort) {
        return {
          reply: `Namaste! Active workspace ${ws} hai aur ${activeShort} khula hai. Batayein kya madad karun?`,
          affectedFiles: [],
        };
      }
      if (ws) {
        return {
          reply: `Namaste! Active workspace ${ws} load hai. Batayein kis file ya kaam mein madad karun?`,
          affectedFiles: [],
        };
      }
      return { reply: 'Namaste! Batayein kis file ya kaam mein madad karun?', affectedFiles: [] };
    }
    if (ws && activeShort) {
      const roleNote = opts.activeFileRole ? ` (${opts.activeFileRole})` : '';
      return {
        reply: `Hi! Active workspace is ${ws} with ${activeShort}${roleNote} open. Tell me what you'd like to do.`,
        affectedFiles: [],
      };
    }
    if (ws) {
      return {
        reply: `Hi! Active workspace is ${ws}. What would you like to work on?`,
        affectedFiles: [],
      };
    }
    return { reply: 'Hi! How can I help you today?', affectedFiles: [] };
  }

  if (isIdentityPrompt(trimmed)) {
    if (locale === 'hindi') {
      return {
        reply:
          'मैं आपका लोकल कोडिंग वर्कबेंच सहायक हूँ। मैं फ़ाइलें पढ़, बदल और बना सकता हूँ, प्रोजेक्ट का काम और वर्कफ़्लो समझा सकता हूँ, कंपाइल स्कैन से एरर जाँच सकता हूँ, और बदलावों का डिफ़ रिव्यू तैयार कर सकता हूँ।',
        affectedFiles: [],
      };
    }
    if (locale === 'hinglish') {
      return {
        reply:
          'Main aapka local coding workbench assistant hoon. Main files read, edit aur create kar sakta hoon, project ka domain aur workflow samjha sakta hoon, compile scan se errors check kar sakta hoon, aur diff review stage kar sakta hoon.',
        affectedFiles: [],
      };
    }
    return {
      reply:
        "I'm your local coding workbench assistant. I can read, edit, or create files, summarize the project's purpose and workflow, run compile diagnostics scans, and stage diff reviews.",
      affectedFiles: [],
    };
  }

  if (isProjectKnowledgePrompt(trimmed)) {
    if (opts.filePaths.length > 0) {
      return {
        reply: buildWorkflowSummary({
          prompt: trimmed,
          filePaths: opts.filePaths,
          filesMap: opts.filesMap,
        }),
        affectedFiles: opts.filePaths.slice(0, 12),
      };
    }
    if (locale === 'hindi') {
      return {
        reply:
          'अभी कोई प्रोजेक्ट फ़ोल्डर या फ़ाइलें लोड नहीं हैं। बाईं ओर से फ़ोल्डर खोलें या नई फ़ाइल बनाएँ।',
        affectedFiles: [],
      };
    }
    if (locale === 'hinglish') {
      return {
        reply:
          'Abhi koi project folder ya files load nahi hain. Left side se Open Folder karke folder kholein ya nayi file banayein.',
        affectedFiles: [],
      };
    }
    return {
      reply:
        'No project folder or files are loaded yet. Open a folder from the Explorer or create a file so I can inspect the project.',
      affectedFiles: [],
    };
  }

  if (isThanksPrompt(trimmed)) {
    if (locale === 'hindi') {
      return { reply: 'स्वागत है! बताइए अगला काम क्या करना है।', affectedFiles: [] };
    }
    if (locale === 'hinglish') {
      return { reply: 'Shukriya! Batayein aage kya karna hai.', affectedFiles: [] };
    }
    return { reply: "You're welcome! Let me know what you'd like to do next.", affectedFiles: [] };
  }

  if (isAcknowledgmentPrompt(trimmed)) {
    if (locale === 'hindi') {
      return { reply: 'ठीक है! बताइए अगला काम क्या करना है।', affectedFiles: [] };
    }
    if (locale === 'hinglish') {
      return { reply: 'Theek hai! Batayein aage kya karna hai.', affectedFiles: [] };
    }
    return { reply: "Got it! Let me know what you'd like to do next.", affectedFiles: [] };
  }

  if (isWellbeingPrompt(trimmed)) {
    if (locale === 'hindi') {
      return {
        reply: ws
          ? `मैं बिल्कुल ठीक हूँ! सक्रिय कार्यक्षेत्र ${ws} तैयार है। बताइए क्या करना है?`
          : 'मैं बिल्कुल ठीक हूँ और मदद के लिए तैयार हूँ। बताइए क्या करना है?',
        affectedFiles: [],
      };
    }
    if (locale === 'hinglish') {
      return {
        reply: ws
          ? `Main bilkul theek hoon! Active workspace ${ws} ready hai. Batayein kya madad karun?`
          : 'Main bilkul theek hoon aur madad ke liye ready hoon. Batayein kya madad karun?',
        affectedFiles: [],
      };
    }
    return {
      reply: ws
        ? `Doing well and ready to help with ${ws}. What would you like to do?`
        : 'Doing well and ready to help. What would you like to work on?',
      affectedFiles: [],
    };
  }

  if (isDeepExplainPrompt(trimmed)) {
    const graph = buildRepoGraphFromFiles({
      workspaceName: ws || 'workspace',
      filePaths: opts.filePaths,
      filesMap: opts.filesMap,
    });
    const index = opts.filesMap ? buildSymbolIndexFromFiles(opts.filesMap) : undefined;
    return {
      reply: formatDeepExplainReply({
        prompt: trimmed,
        graph,
        index,
        filesMap: opts.filesMap,
        activeFilePath: opts.activeFilePath,
      }),
      affectedFiles: opts.filePaths.slice(0, 12),
    };
  }

  if (isIdeaBrainstormPrompt(trimmed) || isImproveProjectPrompt(trimmed)) {
    const graph = buildRepoGraphFromFiles({
      workspaceName: ws || 'workspace',
      filePaths: opts.filePaths,
      filesMap: opts.filesMap,
    });
    const index = buildSymbolIndexFromFiles(opts.filesMap ?? {});
    const report = buildImprovementAdvisorReport({ graph, index, prompt: trimmed });
    const mode = classifyAdvisorMode(trimmed);
    return {
      reply: formatAdvisorReply({ prompt: trimmed, report, mode }),
      affectedFiles: opts.filePaths.slice(0, 12),
    };
  }

  if (isTechAdvicePrompt(trimmed)) {
    return {
      reply: answerTechAdviceQuestion({
        prompt: trimmed,
        workspaceName: ws,
        filePaths: opts.filePaths,
      }),
      affectedFiles: [],
    };
  }

  const codingAnswer = answerGeneralCodingQuestion(trimmed, locale);
  if (codingAnswer) {
    return { reply: codingAnswer, affectedFiles: [] };
  }

  const howToAnswer = answerHowToQuestion(trimmed, locale);
  if (howToAnswer) {
    return { reply: howToAnswer, affectedFiles: [] };
  }

  if (opts.mentionedFileDetail) {
    return { reply: opts.mentionedFileDetail, affectedFiles: [] };
  }

  if (opts.activeFileDetail) {
    return { reply: opts.activeFileDetail, affectedFiles: [] };
  }

  if (opts.learnedWorkflowReply) {
    return { reply: opts.learnedWorkflowReply, affectedFiles: [] };
  }

  if (locale === 'hindi') {
    if (activeShort) {
      return {
        reply: `${activeShort} खुला है। कृपया बताएँ कि आप इस फ़ाइल में क्या बदलना, जाँचना, या समझना चाहते हैं।`,
        affectedFiles: [],
      };
    }
    return {
      reply:
        'कृपया थोड़ा स्पष्ट बताएँ कि आप क्या बनाना, समझना, या ठीक करना चाहते हैं ताकि मैं सीधा उत्तर या व्यावहारिक कदम दे सकूँ।',
      affectedFiles: [],
    };
  }

  if (locale === 'hinglish') {
    if (activeShort) {
      return {
        reply: `${activeShort} open hai. Bataiye is file mein kya samajhna, check karna, ya change karna hai.`,
        affectedFiles: [],
      };
    }
    return {
      reply:
        'Thoda clear batayein aap kya banana, samajhna, ya fix karna chahte hain—main seedha practical answer ya steps de dunga.',
      affectedFiles: [],
    };
  }

  if (
    opts.filesMap &&
    Object.keys(opts.filesMap).length > 0 &&
    /\b(inside|how does|how it works|xml|kotlin|rust|java|function|class|symbol|layout|activity|logic|contents?)\b/i.test(
      trimmed,
    )
  ) {
    const codeReport = inspectCodeContents({
      filesMap: opts.filesMap,
      activeFilePath: opts.activeFilePath,
      prompt: trimmed,
      maxFiles: 6,
    });
    const codeSummary = formatCodeContentsSummary(codeReport, locale);
    if (codeSummary) {
      return {
        reply: codeSummary,
        affectedFiles: codeReport.excerpts.map((e) => e.path).slice(0, 8),
      };
    }
  }

  if (activeShort) {
    const roleNote = opts.activeFileRole ? ` (${opts.activeFileRole})` : '';
    const activeCodeBlock =
      opts.filesMap && opts.activeFilePath && opts.filesMap[opts.activeFilePath]
        ? formatCodeContentsSummary(
            inspectCodeContents({
              filesMap: { [opts.activeFilePath]: opts.filesMap[opts.activeFilePath] },
              activeFilePath: opts.activeFilePath,
              prompt: trimmed,
              maxFiles: 1,
            }),
            locale,
          )
        : '';
    return {
      reply: activeCodeBlock
        ? `${activeShort}${roleNote} is open. Tell me what you want to explain, check, or change in this file.\n\n${activeCodeBlock}`
        : `${activeShort}${roleNote} is open. Tell me what you want to explain, check, or change in this file.`,
      affectedFiles: activeCodeBlock && opts.activeFilePath ? [opts.activeFilePath] : [],
    };
  }
  return {
    reply:
      'Share a bit more detail on what you want to build, understand, or fix, and I will give you a direct answer or step-by-step plan.',
    affectedFiles: [],
  };
}

// =========================================================================
// Phase 30 Browser Parity: RepoGraph, SymbolIndex & ImprovementAdvisor
// =========================================================================

function classifySubsystemBucketTs(relPath: string): [string, string] {
  const norm = relPath.replaceAll('\\', '/');
  const parts = norm.split('/').filter(Boolean);
  let bucket = 'root';
  if (parts.length > 1) {
    if (['crates', 'packages', 'modules', 'core', 'apps', 'android'].includes(parts[0]) && parts.length >= 3) {
      bucket = `${parts[0]}/${parts[1]}`;
    } else {
      bucket = parts[0];
    }
  }
  const lower = norm.toLowerCase();
  let role = 'core source module';
  if (/codec|container|demux|mux/.test(lower)) role = 'codecs & containers';
  else if (/timeline|track|clip/.test(lower)) role = 'timeline & composition';
  else if (/render|wgpu|shader|gpu/.test(lower)) role = 'rendering & GPU pipeline';
  else if (lower.includes('audio')) role = 'audio processing';
  else if (lower.includes('subtitle')) role = 'subtitles & captions';
  else if (/export|transcode/.test(lower)) role = 'media export & transcoding';
  else if (/jni|mediacodec|android|ndk/.test(lower)) role = 'Android / JNI platform bridge';
  else if (lower.includes('src-tauri')) role = 'Tauri desktop IPC bridge';
  else if (/app_ui|components|\bui\b|\.tsx$|\.jsx$/.test(lower)) role = 'frontend UI & panels';
  else if (/model_core|model_creator/.test(lower)) role = 'local model runtime & chat core';
  else if (/compiler|audit/.test(lower)) role = 'diagnostics & static analysis';
  else if (/security|path_guard/.test(lower)) role = 'security & path policy';
  else if (/test|verify_gate|smoke/.test(lower)) role = 'tests & verification gates';
  else if (/tool|script/.test(lower)) role = 'developer tools & scripts';
  else if (lower.endsWith('.md') || lower.includes('docs')) role = 'documentation';
  return [bucket, role];
}

function parseCargoTomlNodeTs(manifestPath: string, text: string): CratePackageNode {
  let name = '';
  const dependencies: string[] = [];
  const members: string[] = [];
  let section = '';
  let readingMembers = false;

  for (const rawLine of text.split(/\r?\n/)) {
    const clean = rawLine.replace(/#.*$/, '').trim();
    if (!clean) continue;
    if (readingMembers) {
      for (const part of clean.split(',')) {
        const item = part.trim().replace(/^[\["']+|[\]"']+$/g, '').trim();
        if (item && !members.includes(item)) members.push(item);
      }
      if (clean.includes(']')) readingMembers = false;
      continue;
    }
    if (clean.startsWith('[') && clean.endsWith(']')) {
      section = clean.slice(1, -1).trim().toLowerCase();
      continue;
    }
    const eq = clean.indexOf('=');
    if (eq < 0) continue;
    const key = clean.slice(0, eq).trim().replace(/^['"]|['"]$/g, '');
    const val = clean.slice(eq + 1).trim();
    if (section === 'package' && key === 'name' && !name) {
      name = val.replace(/^['"]|['"]$/g, '').trim();
    } else if (section === 'workspace' && key === 'members') {
      for (const part of val.split(',')) {
        const item = part.trim().replace(/^[\["']+|[\]"']+$/g, '').trim();
        if (item && !members.includes(item)) members.push(item);
      }
      if (val.includes('[') && !val.includes(']')) readingMembers = true;
    } else if (
      ['dependencies', 'dev-dependencies', 'build-dependencies'].includes(section) ||
      section.startsWith('workspace.dependencies')
    ) {
      if (key && !dependencies.includes(key) && dependencies.length < 32) {
        dependencies.push(key);
      }
    }
  }
  if (!name) {
    const dir = manifestPath.replaceAll('\\', '/').split('/').slice(0, -1).at(-1);
    name = dir || 'workspace';
  }
  return {
    name,
    manifestPath,
    kind: members.length > 0 ? 'cargo-workspace' : 'cargo',
    dependencies,
    members,
  };
}

function parsePackageJsonNodeTs(manifestPath: string, text: string): CratePackageNode {
  let name = '';
  const dependencies: string[] = [];
  const members: string[] = [];
  try {
    const val = JSON.parse(text) as {
      name?: unknown;
      dependencies?: Record<string, unknown>;
      devDependencies?: Record<string, unknown>;
      peerDependencies?: Record<string, unknown>;
      workspaces?: unknown[];
    };
    if (typeof val.name === 'string') name = val.name.trim();
    for (const sec of [val.dependencies, val.devDependencies, val.peerDependencies]) {
      if (sec && typeof sec === 'object') {
        for (const dep of Object.keys(sec)) {
          if (!dependencies.includes(dep) && dependencies.length < 32) dependencies.push(dep);
        }
      }
    }
    if (Array.isArray(val.workspaces)) {
      for (const entry of val.workspaces) {
        if (typeof entry === 'string' && entry.trim() && !members.includes(entry.trim())) {
          members.push(entry.trim());
        }
      }
    }
  } catch {
    // Ignore malformed JSON
  }
  if (!name) {
    name = manifestPath.replaceAll('\\', '/').split('/').slice(0, -1).at(-1) || 'node-app';
  }
  return { name, manifestPath, kind: 'npm', dependencies, members };
}

export function buildRepoGraphFromFiles(opts: {
  workspaceName: string;
  filePaths: string[];
  filesMap?: Record<string, string>;
}): RepoGraph {
  const MAX_FILES = 384;
  const normalizedPaths = opts.filePaths.slice(0, MAX_FILES).map((p) => p.replaceAll('\\', '/'));
  const truncated = opts.filePaths.length > MAX_FILES;
  const filesMap = opts.filesMap ?? {};
  const languageCounts: Record<string, number> = {};
  const entrypoints: string[] = [];
  const packages: CratePackageNode[] = [];
  const subsystemMap = new Map<string, { role: string; count: number; samples: string[] }>();

  for (const norm of normalizedPaths) {
    const lang = detectLanguageOrExtension(norm);
    languageCounts[lang] = (languageCounts[lang] ?? 0) + 1;

    const base = (norm.split('/').at(-1) ?? norm).toLowerCase();
    if (
      ['main.rs', 'lib.rs', 'app.tsx', 'main.tsx', 'index.ts', 'index.html', 'server.ts'].includes(base) &&
      entrypoints.length < 12 &&
      !entrypoints.includes(norm)
    ) {
      entrypoints.push(norm);
    }

    const [bucket, role] = classifySubsystemBucketTs(norm);
    const existing = subsystemMap.get(bucket) ?? { role, count: 0, samples: [] };
    existing.count += 1;
    if (existing.samples.length < 4) existing.samples.push(norm);
    subsystemMap.set(bucket, existing);

    const body = filesMap[norm];
    if (body !== undefined) {
      if (base === 'cargo.toml') {
        packages.push(parseCargoTomlNodeTs(norm, body));
      } else if (base === 'package.json') {
        packages.push(parsePackageJsonNodeTs(norm, body));
      } else if (['build.gradle', 'build.gradle.kts', 'settings.gradle', 'settings.gradle.kts'].includes(base)) {
        const deps: string[] = [];
        const depRe = /(?:implementation|api)\s*\(\s*["']([^"']+)["']/g;
        let m: RegExpExecArray | null;
        while ((m = depRe.exec(body)) !== null && deps.length < 24) {
          if (!deps.includes(m[1])) deps.push(m[1]);
        }
        const dir = norm.split('/').slice(0, -1).at(-1) || 'android';
        packages.push({ name: dir, manifestPath: norm, kind: 'gradle', dependencies: deps, members: [] });
      } else if (base === 'cmakelists.txt') {
        const projMatch = /project\(\s*([^\s)]+)/i.exec(body);
        const dir = norm.split('/').slice(0, -1).at(-1) || 'cpp-target';
        packages.push({
          name: projMatch?.[1] || dir,
          manifestPath: norm,
          kind: 'cmake',
          dependencies: [],
          members: [],
        });
      }
    }
  }

  const subsystems: SubsystemNode[] = Array.from(subsystemMap.entries())
    .map(([name, info]) => ({ name, role: info.role, fileCount: info.count, sampleFiles: info.samples }))
    .sort((a, b) => (b.fileCount !== a.fileCount ? b.fileCount - a.fileCount : a.name.localeCompare(b.name)));

  const edges: DependencyEdge[] = [];
  const pushEdge = (from: string, to: string, reason: string) => {
    if (!from || !to || from === to || edges.length >= 48) return;
    if (!edges.some((e) => e.from === from && e.to === to && e.reason === reason)) {
      edges.push({ from, to, reason });
    }
  };
  const pkgNames = new Set<string>();
  for (const pkg of packages) {
    pkgNames.add(pkg.name);
    pkgNames.add(pkg.name.replaceAll('-', '_'));
  }
  for (const pkg of packages) {
    for (const member of pkg.members) {
      const m = member.replace(/^\/+|\/+$/g, '');
      if (m) pushEdge(pkg.name, m, 'workspace-member');
    }
    for (const dep of pkg.dependencies) {
      if (pkgNames.has(dep) || pkgNames.has(dep.replaceAll('-', '_'))) {
        pushEdge(pkg.name, dep, 'manifest-dependency');
      }
    }
  }

  const subsystemBuckets = new Set(subsystems.map((s) => s.name));
  for (const [rel, body] of Object.entries(filesMap)) {
    const norm = rel.replaceAll('\\', '/');
    const lower = norm.toLowerCase();
    const [fromBucket] = classifySubsystemBucketTs(norm);
    const lines = body.split(/\r?\n/).slice(0, 240);
    if (lower.endsWith('.rs')) {
      for (const line of lines) {
        const useCrate = /^\s*use\s+crate::([A-Za-z0-9_]+)/.exec(line);
        if (useCrate) {
          for (const bucket of subsystemBuckets) {
            if (bucket === useCrate[1] || bucket.endsWith(useCrate[1])) {
              pushEdge(fromBucket, bucket, 'rust-crate-use');
            }
          }
          continue;
        }
        const usePkg = /^\s*use\s+([A-Za-z0-9_]+)::/.exec(line);
        if (usePkg && pkgNames.has(usePkg[1])) {
          pushEdge(fromBucket, usePkg[1], 'rust-use');
        }
      }
    } else if (/\.(ts|tsx|js|jsx)$/i.test(lower)) {
      for (const line of lines) {
        const imp = /\bfrom\s+['"](\.[^'"]+)['"]/.exec(line);
        if (imp) {
          const resolved = normalizeRelJoin(parentDir(norm), imp[1]);
          if (resolved) {
            const [toBucket] = classifySubsystemBucketTs(resolved);
            pushEdge(fromBucket, toBucket, 'ts-import');
          }
        }
      }
    }
  }

  const purpose = inferProjectPurpose({ filePaths: normalizedPaths, filesMap, entrypoints });
  return {
    workspaceName: opts.workspaceName,
    packages,
    subsystems,
    entrypoints,
    readmeExcerpt: purpose.readmeExcerpt,
    edges,
    purpose,
    languageCounts,
    scannedFiles: normalizedPaths,
    totalFilesScanned: normalizedPaths.length,
    truncated,
  };
}

export function buildSymbolIndexFromFiles(filesMap: Record<string, string>): SymbolIndex {
  const MAX_FILES = 384;
  const entries = Object.entries(filesMap).slice(0, MAX_FILES);
  const declarations: SymbolDecl[] = [];
  const markers: CodeMarker[] = [];
  const oversizedFiles: ModuleGap[] = [];
  const thinStubs: ModuleGap[] = [];
  const missingTests: ModuleGap[] = [];
  const missingDocs: ModuleGap[] = [];

  const isCodeFile = (p: string) => isHealthCheckedCodeFile(p);
  const isTestFile = (p: string) => {
    const base = p.split('/').at(-1) ?? p;
    return (
      p.includes('/tests/') ||
      p.startsWith('tests/') ||
      p.includes('/__tests__/') ||
      base.includes('_test.') ||
      base.includes('.test.') ||
      base.includes('.spec.') ||
      base.startsWith('test_')
    );
  };
  const isBarrelOrEntry = (p: string) => {
    const base = p.split('/').at(-1) ?? p;
    return ['lib.rs', 'main.rs', 'mod.rs', 'index.ts', 'index.tsx', 'index.js', 'main.tsx'].includes(base);
  };
  const stemKey = (p: string) => (p.split('/').at(-1) ?? p).split('.')[0];

  const allLower = entries.map(([k]) => k.replaceAll('\\', '/').toLowerCase());
  const testStems = new Set(
    allLower
      .filter((p) => isTestFile(p))
      .map((p) =>
        stemKey(p)
          .replace(/_test$/, '')
          .replace(/\.test$/, '')
          .replace(/\.spec$/, '')
          .replace(/^test_/, ''),
      ),
  );

  for (const [rawPath, body] of entries) {
    const rel = rawPath.replaceAll('\\', '/');
    const relLower = rel.toLowerCase();
    // Strictly skip XML manifests, layouts, values/strings, drawables, and non-code files.
    if (!isCodeFile(relLower)) continue;

    const lines = body.replace(/\r\n/g, '\n').split('\n');
    let codeLines = 0;
    let declCount = 0;
    let hasPublicDecl = false;
    let hasDocComment = false;
    let hasInlineTests = false;
    let markerCount = 0;

    for (let idx = 0; idx < lines.length; idx++) {
      const line = lines[idx];
      const trimmed = line.trim();
      if (trimmed.startsWith('///') || trimmed.startsWith('//!') || trimmed.startsWith('/**')) {
        hasDocComment = true;
      }
      if (
        trimmed.includes('#[cfg(test)]') ||
        trimmed.includes('mod tests') ||
        trimmed.includes('describe(') ||
        trimmed.includes('test(') ||
        trimmed.includes('@Test')
      ) {
        hasInlineTests = true;
      }
      if (
        trimmed &&
        !trimmed.startsWith('//') &&
        !trimmed.startsWith('/*') &&
        !trimmed.startsWith('*') &&
        !trimmed.startsWith('#')
      ) {
        codeLines++;
      }

      if (trimmed && !trimmed.startsWith('//') && !trimmed.startsWith('/*') && !trimmed.startsWith('*')) {
        let m: RegExpExecArray | null = null;
        if (relLower.endsWith('.rs')) {
          m = /^(?:pub(?:\([^)]*\))?\s+)?(?:async\s+|unsafe\s+|const\s+)?(fn|struct|enum|trait)\s+([A-Za-z_][A-Za-z0-9_]*)/.exec(
            trimmed,
          );
          if (m) {
            declCount++;
            if (trimmed.startsWith('pub')) hasPublicDecl = true;
            if (declarations.length < 400) {
              declarations.push({ filePath: rel, line: idx + 1, kind: m[1], name: m[2] });
            }
          }
        } else if (/\.(ts|tsx|js|jsx|mts|cts|mjs|cjs)$/i.test(relLower)) {
          m = /^(?:export\s+(?:default\s+)?)?(?:declare\s+)?(?:async\s+)?(function|class|interface|enum)\s+([A-Za-z_][A-Za-z0-9_]*)/.exec(
            trimmed,
          ) ?? /^export\s+(const)\s+([A-Za-z_][A-Za-z0-9_]*)/.exec(trimmed);
          if (m) {
            declCount++;
            if (trimmed.startsWith('export ')) hasPublicDecl = true;
            if (declarations.length < 400) {
              declarations.push({ filePath: rel, line: idx + 1, kind: m[1], name: m[2] });
            }
          }
        } else if (/\.(kt|java|py|go|c|cc|cpp|cxx)$/i.test(relLower)) {
          m = /^(?:public\s+|internal\s+|open\s+|data\s+|sealed\s+|async\s+)?(fun|def|func|class|interface|struct|enum)\s+([A-Za-z_][A-Za-z0-9_]*)/.exec(
            trimmed,
          );
          if (m) {
            declCount++;
            if (!trimmed.startsWith('private ')) hasPublicDecl = true;
            if (declarations.length < 400) {
              declarations.push({ filePath: rel, line: idx + 1, kind: m[1], name: m[2] });
            }
          }
        }
      }

      const commentMarker = extractCommentCodeMarker(line, relLower);
      if (commentMarker) {
        markerCount++;
        if (markers.length < 150) {
          markers.push({
            filePath: rel,
            line: idx + 1,
            kind: commentMarker.kind,
            excerpt: commentMarker.excerpt,
          });
        }
      }
    }

    if (lines.length >= 450 && oversizedFiles.length < 100) {
      oversizedFiles.push({
        filePath: rel,
        kind: 'oversized_file',
        reason: `${rel} has ${lines.length} lines (consider splitting focused responsibilities).`,
        metric: lines.length,
      });
    }
    const isTest = isTestFile(relLower);
    const isBarrel = isBarrelOrEntry(relLower);
    if (
      !isTest &&
      !isBarrel &&
      codeLines <= 12 &&
      (codeLines <= 6 || markerCount > 0 || declCount <= 1) &&
      thinStubs.length < 100
    ) {
      thinStubs.push({
        filePath: rel,
        kind: 'thin_stub',
        reason: `${rel} has only ${codeLines} code line(s)${markerCount > 0 ? ' with placeholder markers' : ''} and looks like an early stub.`,
        metric: codeLines,
      });
    }
    if (!isTest && !isBarrel && declCount >= 2 && !hasInlineTests && !testStems.has(stemKey(relLower)) && missingTests.length < 100) {
      missingTests.push({
        filePath: rel,
        kind: 'missing_test',
        reason: `${rel} defines ${declCount} symbol(s) without inline or sibling unit tests.`,
        metric: declCount,
      });
    }
    if (!isTest && codeLines >= 15 && hasPublicDecl && !hasDocComment && missingDocs.length < 100) {
      missingDocs.push({
        filePath: rel,
        kind: 'missing_docs',
        reason: 'Public declarations lack module/doc comments (`///` or `/**`).',
        metric: codeLines,
      });
    }
  }

  return {
    indexedFiles: entries.length,
    declarations,
    markers,
    oversizedFiles,
    thinStubs,
    missingTests,
    missingDocs,
    truncated: filesMap && Object.keys(filesMap).length > MAX_FILES,
  };
}

function findSubsystemTargetTs(graph: RepoGraph, keywords: string[], fallback: string): string {
  for (const sub of graph.subsystems) {
    const ln = sub.name.toLowerCase();
    const lr = sub.role.toLowerCase();
    if (keywords.some((k) => ln.includes(k) || lr.includes(k))) return sub.name;
  }
  return graph.packages[0]?.name || graph.subsystems[0]?.name || fallback;
}

function findConcreteDomainTargetTs(graph: RepoGraph, keywords: string[], fallback: string): string {
  for (const path of graph.scannedFiles) {
    const lower = path.toLowerCase();
    if (isAndroidXmlOrResourcePath(lower)) continue;
    if (keywords.some((k) => lower.includes(k))) return path;
  }
  for (const ep of graph.entrypoints) {
    const lower = ep.toLowerCase();
    if (isAndroidXmlOrResourcePath(lower)) continue;
    if (keywords.some((k) => lower.includes(k))) return ep;
  }
  return findSubsystemTargetTs(graph, keywords, fallback);
}

export function buildImprovementAdvisorReport(opts: {
  graph: RepoGraph;
  index: SymbolIndex;
  prompt?: string;
}): AdvisorReport {
  const { graph, index, prompt } = opts;
  const includeLintAudit = isLocalizationOrLintAuditPrompt(prompt ?? '');
  const fixes: AdvisorReport['evidenceFixes'] = [];
  const pushFix = (area: string, evidence: string, recommendation: string) => {
    if (fixes.length >= 5 || fixes.some((f) => f.evidence === evidence)) return;
    fixes.push({ area, evidence, recommendation });
  };

  if (graph.totalFilesScanned === 0) {
    pushFix(
      'workspace',
      '0 files are currently loaded in the active workspace.',
      'Open a project folder from the Explorer or create starter files so real code gaps can be indexed.',
    );
  } else {
    // 1. Real comment markers (`TODO`, `FIXME`, `XXX`, `todo!()`, `unimplemented!()`) on code files only
    for (const marker of index.markers.filter((m) => includeLintAudit || !isAndroidXmlOrResourcePath(m.filePath)).slice(0, 2)) {
      pushFix(
        marker.filePath,
        `${marker.kind} marker at ${marker.filePath}:${marker.line} (\`${marker.excerpt}\`)`,
        `Resolve or implement the ${marker.kind} placeholder in ${marker.filePath} (line ${marker.line}).`,
      );
    }
    // 2. Oversized code files (> 450 lines) worth splitting
    for (const big of index.oversizedFiles.filter((b) => !isAndroidXmlOrResourcePath(b.filePath)).slice(0, 2)) {
      pushFix(
        big.filePath,
        big.reason,
        `Split ${big.filePath} into smaller focused modules to keep edits safer and easier to review.`,
      );
    }
    // 3. Real code stubs (never XML drawables/manifests/resources)
    for (const stub of index.thinStubs.filter((s) => !isAndroidXmlOrResourcePath(s.filePath)).slice(0, 2)) {
      pushFix(
        stub.filePath,
        stub.reason,
        `Flesh out ${stub.filePath} with full implementation logic and error handling, or remove unused boilerplate.`,
      );
    }
    // 4. Logic classes/modules missing tests (never XML/resource files)
    for (const gap of index.missingTests.filter((g) => !isAndroidXmlOrResourcePath(g.filePath)).slice(0, 2)) {
      pushFix(gap.filePath, gap.reason, `Add unit tests covering the core functions/classes in ${gap.filePath}.`);
    }
    // 5. Doc-comment checks stay suppressed unless the user explicitly asks for a lint/doc audit.
    if (includeLintAudit) {
      const d = index.missingDocs.find((item) => !isAndroidXmlOrResourcePath(item.filePath));
      if (d) {
        pushFix(
          d.filePath,
          `${d.filePath} — ${d.reason}`,
          `Document public APIs and invariants at the top of ${d.filePath}.`,
        );
      }
    }
    if (fixes.length === 0) {
      const sample =
        graph.entrypoints.find((p) => !isAndroidXmlOrResourcePath(p)) ||
        graph.scannedFiles.find((p) => !isAndroidXmlOrResourcePath(p)) ||
        'workspace';
      pushFix(
        sample,
        `${graph.totalFilesScanned} file(s) and ${index.declarations.length} symbol declaration(s) scanned cleanly with zero TODO/stub markers.`,
        `Run \`Compile\` / integration checks around ${sample} and expand edge-case coverage.`,
      );
    }
  }

  let domainIdeas: AdvisorReport['domainIdeas'];
  switch (graph.purpose.primaryDomain) {
    case 'video-editor':
      domainIdeas = [
        {
          title: 'Timeline & playback controller separation',
          targetArea: findConcreteDomainTargetTs(graph, ['timeline', 'player', 'playback', 'editor', 'controller', 'activity'], 'timeline'),
          rationale: 'Keep seek, trim, undo/redo, and playback clock state inside a dedicated testable controller rather than UI callbacks.',
        },
        {
          title: 'Hardware/software codec fallback matrix',
          targetArea: findConcreteDomainTargetTs(graph, ['codec', 'demux', 'container', 'mediacodec', 'ffmpeg', 'jni'], 'codecs'),
          rationale: 'Auto-fall back between hardware MediaCodec/JNI and software decoding when unsupported profiles or frames fail.',
        },
        {
          title: 'Proxy media & background waveform peak cache',
          targetArea: findConcreteDomainTargetTs(graph, ['waveform', 'proxy', 'audio', 'thumbnail', 'cache', 'track'], 'timeline'),
          rationale: 'Precompute low-res timeline proxy frames and audio peak thumbnails for smooth multi-track scrubbing.',
        },
        {
          title: 'Export preset profiles & container validation',
          targetArea: findConcreteDomainTargetTs(graph, ['export', 'mux', 'encoder', 'render', 'save'], 'export'),
          rationale: 'Add MP4/WebM export presets with pre-export track sync, resolution, and bitrate sanity checks.',
        },
      ];
      break;
    case 'ai-workbench':
      domainIdeas = [
        {
          title: 'Multi-file symbol rename preview',
          targetArea: findSubsystemTargetTs(graph, ['model_core', 'compiler', 'diff', 'ui'], 'model_core'),
          rationale: 'Use the symbol index to stage cross-crate/TS reference renames into Diff Review before writing.',
        },
        {
          title: 'Cached workspace diagnostic & graph snapshots',
          targetArea: findSubsystemTargetTs(graph, ['compiler', 'diagnostics', 'model_core'], 'compiler'),
          rationale: 'Persist incremental per-file hashes in memory so re-scans only re-parse dirty files.',
        },
        {
          title: 'Language rulebook quick-fix suggestions',
          targetArea: findSubsystemTargetTs(graph, ['rulebook', 'grammar', 'ui', 'frontend'], 'app_ui_windows'),
          rationale: 'Offer one-click staged patches for common unresolved imports and delimiter mismatches.',
        },
      ];
      break;
    case 'compiler-tooling':
      domainIdeas = [
        {
          title: 'Incremental AST & symbol cache',
          targetArea: findSubsystemTargetTs(graph, ['compiler', 'parser', 'audit'], 'core'),
          rationale: 'Skip re-lexing unchanged modules during interactive compile scans.',
        },
        {
          title: 'Fix-it patch suggestions for unresolved references',
          targetArea: findSubsystemTargetTs(graph, ['diagnostic', 'symbol', 'audit'], 'core'),
          rationale: 'Match unresolved module/import names against close symbols in the repo graph.',
        },
      ];
      break;
    case 'ui-app':
      domainIdeas = [
        {
          title: 'Keyboard-first command palette',
          targetArea: findSubsystemTargetTs(graph, ['frontend', 'ui', 'components'], 'src'),
          rationale: 'Let users jump straight to symbols, recent files, and project scans without leaving the keyboard.',
        },
        {
          title: 'Component state & accessibility audit test suite',
          targetArea: findSubsystemTargetTs(graph, ['test', 'ui', 'components'], 'src'),
          rationale: 'Verify ARIA labels, focus trapping in drawers/dialogs, and responsive pane layouts automatically.',
        },
      ];
      break;
    case 'empty-workspace':
      domainIdeas = [
        {
          title: 'Open a project folder or scaffold a starter manifest',
          targetArea: 'workspace root',
          rationale: 'Once files or manifests are present, I can index modules, gaps, and domain-specific feature ideas.',
        },
      ];
      break;
    default:
      domainIdeas = [
        {
          title: 'Shared contract tests across core subsystems',
          targetArea: findSubsystemTargetTs(graph, ['core', 'src', 'test'], 'src'),
          rationale: 'Lock public module boundaries with fast unit tests covering edge cases and error paths.',
        },
        {
          title: 'Module README & architecture entry guide',
          targetArea: findSubsystemTargetTs(graph, ['docs', 'root', 'src'], 'root'),
          rationale: 'Document how data enters the primary entrypoint and flows across subsystems.',
        },
      ];
  }

  return {
    domain: graph.purpose.primaryDomain,
    evidenceFixes: fixes,
    domainIdeas,
  };
}

export function formatDeepExplainReply(opts: {
  prompt: string;
  graph: RepoGraph;
  index?: SymbolIndex;
  filesMap?: Record<string, string>;
  activeFilePath?: string | null;
}): string {
  const locale = detectReplyLocale(opts.prompt);
  const { graph, index } = opts;
  if (graph.totalFilesScanned === 0) {
    if (locale === 'hindi') {
      return 'अभी कोई प्रोजेक्ट फ़ाइलें लोड नहीं हैं। आर्किटेक्चर देखने के लिए बाईं ओर से फ़ोल्डर खोलें या फ़ाइल बनाएँ।';
    }
    if (locale === 'hinglish') {
      return 'Abhi koi project files load nahi hain. Architecture dekhne ke liye Open Folder se folder kholein ya nayi file banayein.';
    }
    return 'No project files are loaded yet. Open a folder from the Explorer or create files to inspect the repository architecture.';
  }

  const pkgs =
    graph.packages.length > 0
      ? graph.packages
          .slice(0, 6)
          .map((p) => `${p.name} (${p.kind}, ${p.manifestPath})`)
          .join('; ')
      : 'none detected';
  const subs =
    graph.subsystems.length > 0
      ? graph.subsystems
          .slice(0, 6)
          .map((s) => `${s.name} [${s.role} — ${s.fileCount} files]`)
          .join('; ')
      : 'workspace root';
  const entries = graph.entrypoints.length > 0 ? graph.entrypoints.slice(0, 6).join(', ') : 'none detected';
  const edges =
    graph.edges.length > 0
      ? graph.edges.slice(0, 6).map((e) => `${e.from} -> ${e.to} (${e.reason})`).join('; ')
      : 'no cross-module links detected';
  const symLine = index
    ? `${index.declarations.length} symbols, ${index.markers.length} TODO/stub markers, ${index.missingTests.length} missing-test modules, ${index.oversizedFiles.length} oversized files.${
        index.declarations.length > 0
          ? ` Sample symbols: ${index.declarations.slice(0, 6).map((d) => `${d.name} (${d.filePath}:${d.line})`).join(', ')}.`
          : ''
      }`
    : 'symbol index unavailable';
  const codeBlock =
    opts.filesMap && Object.keys(opts.filesMap).length > 0
      ? formatCodeContentsSummary(
          inspectCodeContents({
            filesMap: opts.filesMap,
            activeFilePath: opts.activeFilePath,
            prompt: opts.prompt,
            maxFiles: 6,
          }),
          locale,
        )
      : '';
  const codeSuffix = codeBlock ? `\n\n${codeBlock}` : '';

  if (locale === 'hindi') {
    return `प्रोजेक्ट आर्किटेक्चर सारांश (${graph.workspaceName}, ${graph.totalFilesScanned} फ़ाइलें):\n- उद्देश्य और डोमेन: ${graph.purpose.primaryDomain} (${graph.purpose.summaryLine})\n- पैकेज/क्रेट्स: ${pkgs}\n- मुख्य सबसिस्टम: ${subs}\n- एंट्रीपॉइंट: ${entries}\n- क्रॉस-मॉड्यूल लिंक: ${edges}\n- सिंबल और कोड स्वास्थ्य: ${symLine}\n- डेटा प्रवाह: ${graph.purpose.dataFlow}${codeSuffix}`;
  }
  if (locale === 'hinglish') {
    return `Repo architecture breakdown (${graph.workspaceName}, ${graph.totalFilesScanned} files):\n- Domain & purpose: ${graph.purpose.primaryDomain} — ${graph.purpose.summaryLine}\n- Packages/crates: ${pkgs}\n- Subsystems: ${subs}\n- Entrypoints: ${entries}\n- Cross-module edges: ${edges}\n- Symbol & health index: ${symLine}\n- Data flow: ${graph.purpose.dataFlow}${codeSuffix}`;
  }
  return `Architecture & Repo Graph (${graph.workspaceName}, ${graph.totalFilesScanned} file${graph.totalFilesScanned === 1 ? '' : 's'}):\n- Domain & purpose: ${graph.purpose.primaryDomain} — ${graph.purpose.summaryLine}\n- Packages/crates: ${pkgs}\n- Subsystems: ${subs}\n- Entrypoints: ${entries}\n- Cross-module dependencies: ${edges}\n- Symbol & health index: ${symLine}\n- Data flow: ${graph.purpose.dataFlow}${codeSuffix}`;
}

export function formatAdvisorReply(opts: {
  prompt: string;
  report: AdvisorReport;
  mode: 'improve' | 'brainstorm';
}): string {
  const locale = detectReplyLocale(opts.prompt);
  const { report, mode } = opts;
  const domainLabel = report.domain || 'software';
  const lines: string[] = [];

  if (locale === 'hindi') {
    if (mode === 'brainstorm') {
      lines.push(`इस \`${domainLabel}\` प्रोजेक्ट के लिए नए फीचर आइडिया (प्राथमिक):`);
      lines.push('');
      lines.push('1. नए फीचर आइडिया (New Feature Ideas):');
      for (const idea of report.domainIdeas) {
        lines.push(`- ${idea.title} (लक्ष्य: \`${idea.targetArea}\`): ${idea.rationale}`);
      }
      lines.push('');
      lines.push('2. कोड स्वास्थ्य नोट (Real Code Health — संक्षिप्त):');
      for (const item of report.evidenceFixes.slice(0, 2)) {
        lines.push(`- [${item.area}] ${item.evidence}`);
      }
      return lines.join('\n');
    }
    lines.push(
      `इस \`${domainLabel}\` प्रोजेक्ट की वास्तविक फ़ाइलों और सिंबल इंडेक्स के आधार पर सुधार और नए आइडिया:`,
    );
    lines.push('');
    lines.push('1. वास्तविक कोड स्वास्थ्य (Real Code Health):');
    for (const item of report.evidenceFixes) {
      lines.push(`- [${item.area}] ${item.evidence} -> सुझाव: ${item.recommendation}`);
    }
    lines.push('');
    lines.push('2. आर्किटेक्चर और डोमेन आइडिया (Architecture & Domain Ideas):');
    for (const idea of report.domainIdeas) {
      lines.push(`- ${idea.title} (लक्ष्य: \`${idea.targetArea}\`): ${idea.rationale}`);
    }
    return lines.join('\n');
  }

  if (locale === 'hinglish') {
    if (mode === 'brainstorm') {
      lines.push(`Is \`${domainLabel}\` project ke liye naye feature ideas (pehle ye add kar sakte ho):`);
      lines.push('');
      lines.push('1. New Feature Ideas:');
      for (const idea of report.domainIdeas) {
        lines.push(`- ${idea.title} (target: \`${idea.targetArea}\`): ${idea.rationale}`);
      }
      lines.push('');
      lines.push('2. Real Code Health (Note):');
      for (const item of report.evidenceFixes.slice(0, 2)) {
        lines.push(`- [${item.area}] ${item.evidence}`);
      }
      return lines.join('\n');
    }
    lines.push(
      `Is \`${domainLabel}\` project ke repo graph aur symbol scan ke base par improvements aur ideas:`,
    );
    lines.push('');
    lines.push('1. Real Code Health:');
    for (const item of report.evidenceFixes) {
      lines.push(`- [${item.area}] ${item.evidence} -> Action: ${item.recommendation}`);
    }
    lines.push('');
    lines.push('2. Architecture & Domain Ideas:');
    for (const idea of report.domainIdeas) {
      lines.push(`- ${idea.title} (target: \`${idea.targetArea}\`): ${idea.rationale}`);
    }
    return lines.join('\n');
  }

  if (mode === 'brainstorm') {
    lines.push(
      `Here are domain-aware new feature ideas you can add to this \`${domainLabel}\` project:`,
    );
    lines.push('');
    lines.push('1. New Feature Ideas:');
    for (const idea of report.domainIdeas) {
      lines.push(`- ${idea.title} (target: \`${idea.targetArea}\`): ${idea.rationale}`);
    }
    lines.push('');
    lines.push('2. Real Code Health (Note):');
    for (const item of report.evidenceFixes.slice(0, 2)) {
      lines.push(`- [${item.area}] ${item.evidence}`);
    }
    return lines.join('\n');
  }

  lines.push(
    `Here are grounded improvements and feature ideas for this \`${domainLabel}\` project:`,
  );
  lines.push('');
  lines.push('1. Real Code Health:');
  for (const item of report.evidenceFixes) {
    lines.push(`- [${item.area}] ${item.evidence} -> Fix: ${item.recommendation}`);
  }
  lines.push('');
  lines.push('2. Architecture & Domain Ideas:');
  for (const idea of report.domainIdeas) {
    lines.push(`- ${idea.title} (target: \`${idea.targetArea}\`): ${idea.rationale}`);
  }
  return lines.join('\n');
}

