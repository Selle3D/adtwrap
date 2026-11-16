// The bridge between the Leptos front end and the vendored Monaco editor.
// Completion comes from adtwrap's PSADT catalog through the `complete` command, and from
// PowerShell Editor Services when it runs; nothing is loaded from the network.
(function () {
  'use strict';
  const WORKER = '/monaco/vs/assets/editorWebWorkerMain-DEgFqX2K.js';
  self.MonacoEnvironment = { getWorker: () => new Worker(WORKER) };
  require.config({ paths: { vs: '/monaco/vs' } });

  let ready = null;
  let files = [];
  const editors = new Map();
  let next = 1;

  function load() {
    if (!ready) {
      ready = new Promise((resolve, reject) => {
        // vs/index is the full editor (suggest, hover, find ...); vs/editor alone is only the API.
        require(['vs/index'], (m) => {
          const monaco = m;
          // A link in the text (Ctrl+click) or in the help shown goes to the default browser,
          // and only an https one; the window itself never follows it.
          monaco.editor.registerLinkOpener({
            open(resource) {
              const url = String(resource);
              if (/^https:\/\//i.test(url)) {
                window.__TAURI__.core.invoke('open_link', { url }).catch(() => {});
              }
              return true;
            },
          });
          // One provider for both sources: Monaco shows the suggestions of every provider, so
          // two of them would list a command both know twice. The catalog's own come first.
          monaco.languages.registerCompletionItemProvider('powershell', {
            triggerCharacters: ['-', '.', ' ', "'", ':', '$', '\\'],
            provideCompletionItems: async (model, position) => {
              const [catalog, pses] = await Promise.all([
                catalogItems(monaco, model, position),
                psesItems(monaco, model, position),
              ]);
              // The editor may be gone by the time the answers are in.
              if (model.isDisposed()) return { suggestions: [] };
              const seen = new Set(catalog.map((s) => same(s.label)));
              return { suggestions: catalog.concat(pses.filter((s) => !seen.has(same(s.label)))) };
            },
          });
          resolve(monaco);
        }, reject);
      });
    }
    return ready;
  }

  // A label as the two sources may each write it: `-Path` and `Path`, any case.
  function same(label) {
    const l = typeof label === 'string' ? label : (label && label.label) || '';
    return l.replace(/^[-$]/, '').toLowerCase();
  }

  // Suggestions from adtwrap's PSADT catalog.
  async function catalogItems(monaco, model, position) {
    if (model.isDisposed()) return [];
    const kinds = monaco.languages.CompletionItemKind;
    const kindOf = { command: kinds.Function, parameter: kinds.Property, value: kinds.EnumMember, file: kinds.File, variable: kinds.Variable };
    const line = model.getLineContent(position.lineNumber);
    const col = new TextEncoder().encode(line.slice(0, position.column - 1)).length;
    let items = [];
    try {
      items = await window.__TAURI__.core.invoke('complete', { line, col, files });
    } catch (_) { return []; }
    if (model.isDisposed()) return [];
    const word = model.getWordUntilPosition(position);
    const range = { startLineNumber: position.lineNumber, endLineNumber: position.lineNumber, startColumn: word.startColumn, endColumn: position.column };
    return items.map((c) => ({
      label: c.label,
      kind: kindOf[c.kind] ?? kinds.Text,
      insertText: c.insert,
      detail: c.detail ?? undefined,
      range: rangeFor(model, position, c.insert, range),
    }));
  }

  // ------------------------------------------------------------------ Theme
  // The editors look like the live preview: the PowerShell console navy and the `--ps-*`
  // colours of the stylesheet, which the light and the dark theme each set. The theme is
  // made again from them whenever the window's theme changes (`setTheme`, called when the
  // theme is applied) or, with the theme System, when Windows switches between light and
  // dark.
  const THEME = 'adtwrap';

  function cssColour(name) {
    const v = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
    // Monaco takes #rrggbb (or #rrggbbaa); the stylesheet writes them so.
    return /^#[0-9a-fA-F]{6}([0-9a-fA-F]{2})?$/.test(v) ? v : null;
  }

  function defineTheme(monaco) {
    const c = (name, fallback) => cssColour(name) || fallback;
    const bare = (hex) => hex.replace('#', '');
    const bg = c('--ps-bg', '#0f1f45');
    const fg = c('--ps-fg', '#dbe4f5');
    const dim = c('--ps-dim', '#7d8db3');
    monaco.editor.defineTheme(THEME, {
      base: 'vs-dark',
      inherit: true,
      rules: [
        { token: '', foreground: bare(fg), background: bare(bg) },
        { token: 'comment', foreground: bare(c('--ps-cmt', '#6f80a8')), fontStyle: 'italic' },
        { token: 'string', foreground: bare(c('--ps-str', '#ffd38a')) },
        { token: 'variable', foreground: bare(c('--ps-var', '#7fe0c8')) },
        { token: 'keyword', foreground: bare(c('--ps-kw', '#8fb8ff')) },
      ],
      colors: {
        'editor.background': bg,
        'editor.foreground': fg,
        'editorLineNumber.foreground': dim,
        'editorLineNumber.activeForeground': fg,
        'editorGutter.background': bg,
        'editor.lineHighlightBackground': '#ffffff0d',
        'editorCursor.foreground': fg,
      },
    });
  }

  // Applies the theme again from the stylesheet as it is now.
  function refreshTheme() {
    if (!ready) return;
    ready.then((monaco) => {
      defineTheme(monaco);
      monaco.editor.setTheme(THEME);
    }).catch(() => {});
  }

  // With the theme System, the stylesheet follows Windows; the editors follow with it.
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => refreshTheme());

  // The catalog's insert text replaces the whole word under the cursor, split the same
  // way the catalog splits it, which for `-Param` or `$adtSession.X` starts before
  // Monaco's own word.
  function rangeFor(model, position, _insert, fallback) {
    const before = model.getLineContent(position.lineNumber).slice(0, position.column - 1);
    const m = before.match(/[^\s('"={;|]*$/);
    return { ...fallback, startColumn: m ? position.column - m[0].length : fallback.startColumn };
  }

  // ------------------------------------------------------------------ PowerShell Editor Services
  // A small LSP client over adtwrap's lsp_start/lsp_send commands and the `lsp-message` and
  // `lsp-stopped` events. Without PSES the editor keeps the catalog completion alone. How
  // it stands is told to the window as an `adt-lsp-status` event: `starting`, `ready` or
  // `unavailable` with the reason.
  const lsp = { ready: null, ok: false, next: 1, pending: new Map(), listening: false, hover: false, opened: new Set() };
  const status = { state: 'idle', reason: '' };

  function setStatus(state, reason) {
    status.state = state;
    status.reason = reason || '';
    window.dispatchEvent(new CustomEvent('adt-lsp-status', { detail: { state, reason: status.reason } }));
  }

  function lspSend(msg) {
    return window.__TAURI__.core.invoke('lsp_send', { message: JSON.stringify(msg) });
  }
  function lspNotify(method, params) {
    return lspSend({ jsonrpc: '2.0', method, params }).catch(() => {});
  }
  function lspRequest(method, params, timeoutMs = 8000) {
    const id = lsp.next++;
    return new Promise((resolve) => {
      lsp.pending.set(id, resolve);
      lspSend({ jsonrpc: '2.0', id, method, params }).catch((e) => {
        lsp.sendError = String(e);
        if (lsp.pending.delete(id)) resolve(null);
      });
      setTimeout(() => { if (lsp.pending.delete(id)) resolve(null); }, timeoutMs);
    });
  }

  const LSP_KIND = { 2: 'Method', 3: 'Function', 4: 'Constructor', 5: 'Field', 6: 'Variable', 7: 'Class',
    9: 'Module', 10: 'Property', 12: 'Value', 13: 'Enum', 14: 'Keyword', 15: 'Snippet', 17: 'File',
    18: 'Reference', 19: 'Folder', 21: 'Constant' };
  const SEVERITY = { 1: 8, 2: 4, 3: 2, 4: 1 };

  function toRange(r) {
    return { startLineNumber: r.start.line + 1, startColumn: r.start.character + 1,
      endLineNumber: r.end.line + 1, endColumn: r.end.character + 1 };
  }
  function text(doc) {
    if (!doc) return '';
    if (typeof doc === 'string') return doc.trim();
    // Parts with nothing in them are left out: joined, they made an empty box.
    if (Array.isArray(doc)) return doc.map(text).filter(Boolean).join('\n\n');
    const value = (doc.value || '').trim();
    // A marked string with a language is code, not markdown.
    return value && doc.language ? '```' + doc.language + '\n' + value + '\n```' : value;
  }

  // Suggestions from PSES, once it is ready; none before.
  async function psesItems(monaco, model, position) {
    if (!lsp.ok || model.isDisposed() || !lsp.opened.has(model.uri.toString())) return [];
    const r = await lspRequest('textDocument/completion', {
      textDocument: { uri: model.uri.toString() },
      position: { line: position.lineNumber - 1, character: position.column - 1 },
    });
    if (model.isDisposed()) return [];
    const kinds = monaco.languages.CompletionItemKind;
    const items = Array.isArray(r) ? r : (r && r.items) || [];
    const word = model.getWordUntilPosition(position);
    const fallback = { startLineNumber: position.lineNumber, endLineNumber: position.lineNumber,
      startColumn: word.startColumn, endColumn: position.column };
    return items.map((i) => ({
      label: i.label,
      kind: kinds[LSP_KIND[i.kind]] ?? kinds.Text,
      insertText: (i.textEdit && i.textEdit.newText) || i.insertText || i.label,
      range: i.textEdit && i.textEdit.range ? toRange(i.textEdit.range) : fallback,
      detail: i.detail,
      documentation: i.documentation ? { value: text(i.documentation) } : undefined,
      sortText: i.sortText, filterText: i.filterText,
    }));
  }

  function onMessage(monaco, raw) {
    let m;
    try { m = JSON.parse(raw); } catch (_) { return; }
    if (m.id !== undefined && !m.method) {
      const done = lsp.pending.get(m.id);
      if (done) { lsp.pending.delete(m.id); done(m.error ? null : m.result); }
      return;
    }
    if (m.method === 'textDocument/publishDiagnostics') {
      const model = monaco.editor.getModel(monaco.Uri.parse(m.params.uri));
      if (model && !model.isDisposed()) {
        monaco.editor.setModelMarkers(model, 'pses', (m.params.diagnostics || []).map((d) => ({
          ...toRange(d.range), severity: SEVERITY[d.severity] || 4, message: d.message, source: d.source,
        })));
      }
      return;
    }
    if (m.id !== undefined && m.method) {
      // Requests from the server: configuration gets defaults, everything else a null.
      const result = m.method === 'workspace/configuration' ? (m.params.items || []).map(() => null) : null;
      lspSend({ jsonrpc: '2.0', id: m.id, result }).catch(() => {});
    }
  }

  // PSES stopped: requests waiting get nothing, and the next editor starts it again.
  function onStopped() {
    for (const done of lsp.pending.values()) done(null);
    lsp.pending.clear();
    lsp.opened.clear();
    lsp.ok = false;
    lsp.ready = null;
    setStatus('unavailable', 'PowerShell Editor Services stopped; it starts again with the next script editor that opens.');
  }

  // Tells PSES about an editor's text, once per server start.
  function openDoc(ed) {
    const model = ed.getModel();
    if (!lsp.ok || !model || model.isDisposed()) return;
    const uri = model.uri.toString();
    if (lsp.opened.has(uri)) return;
    lsp.opened.add(uri);
    lspNotify('textDocument/didOpen', {
      textDocument: { uri, languageId: 'powershell', version: model.getVersionId(), text: model.getValue() },
    });
  }

  function startLsp(monaco) {
    if (lsp.ready) return lsp.ready;
    setStatus('starting');
    lsp.sendError = '';
    lsp.ready = (async () => {
      let running = false;
      try {
        running = await window.__TAURI__.core.invoke('lsp_start');
      } catch (e) {
        // Refused (a changed or unsigned file): said as the window's backend words it.
        setStatus('unavailable', String(e));
        return false;
      }
      if (!running) {
        setStatus('unavailable', 'PowerShell Editor Services is not part of this copy of adtwrap; the script editors complete from the PSADT catalog alone.');
        return false;
      }
      if (!lsp.listening) {
        lsp.listening = true;
        await window.__TAURI__.event.listen('lsp-message', (e) => onMessage(monaco, e.payload));
        await window.__TAURI__.event.listen('lsp-stopped', () => onStopped());
      }
      const init = await lspRequest('initialize', {
        processId: null, rootUri: null, clientInfo: { name: 'adtwrap' },
        capabilities: { textDocument: {
          completion: { completionItem: { snippetSupport: false, documentationFormat: ['markdown', 'plaintext'] } },
          hover: { contentFormat: ['markdown', 'plaintext'] },
          publishDiagnostics: {}, synchronization: {},
        } },
      }, 90000);
      if (!init) {
        setStatus('unavailable', lsp.sendError
          ? `PowerShell Editor Services stopped as it started (${lsp.sendError}); the script editors complete from the PSADT catalog alone.`
          : 'PowerShell Editor Services started but did not answer within 90 seconds; the script editors complete from the PSADT catalog alone.');
        lsp.ready = null;
        return false;
      }
      await lspNotify('initialized', {});
      if (!lsp.hover) {
        lsp.hover = true;
        monaco.languages.registerHoverProvider('powershell', {
          provideHover: async (model, position) => {
            if (!lsp.ok || model.isDisposed()) return null;
            const r = await lspRequest('textDocument/hover', {
              textDocument: { uri: model.uri.toString() },
              position: { line: position.lineNumber - 1, character: position.column - 1 },
            });
            const value = r && text(r.contents);
            return value ? { contents: [{ value }], range: r.range ? toRange(r.range) : undefined } : null;
          },
        });
      }
      lsp.ok = true;
      for (const ed of editors.values()) openDoc(ed);
      setStatus('ready');
      return true;
    })();
    return lsp.ready;
  }

  window.adtEditor = {
    setFiles(list) { files = Array.from(list || []); },
    // The window's theme was applied: the editors take its colours.
    setTheme() { refreshTheme(); },
    // How PSES stands now, for a window that starts listening late.
    lspStatus() { return { ...status }; },
    async create(el, value, readOnly, onChange) {
      const monaco = await load();
      defineTheme(monaco);
      const id = next++;
      const uri = monaco.Uri.parse(`untitled:adtwrap-${id}.ps1`);
      const model = monaco.editor.createModel(value, 'powershell', uri);
      const ed = monaco.editor.create(el, {
        model, readOnly,
        theme: THEME,
        automaticLayout: true, minimap: { enabled: false }, scrollBeyondLastLine: false,
        fontFamily: 'Cascadia Mono, Consolas, monospace', fontSize: 13, tabSize: 4,
        wordBasedSuggestions: 'off', quickSuggestions: { other: true, strings: true },
      });
      editors.set(id, ed);
      ed.onDidChangeModelContent(() => {
        onChange(ed.getValue());
        if (lsp.ok && lsp.opened.has(uri.toString())) {
          lspNotify('textDocument/didChange', {
            textDocument: { uri: uri.toString(), version: model.getVersionId() }, contentChanges: [{ text: model.getValue() }],
          });
        }
      });
      startLsp(monaco).then((ok) => ok && openDoc(ed));
      return id;
    },
    setValue(id, value) {
      const ed = editors.get(id);
      if (ed && ed.getValue() !== value) ed.setValue(value);
    },
    setReadOnly(id, readOnly) { editors.get(id)?.updateOptions({ readOnly }); },
    dispose(id) {
      const ed = editors.get(id);
      if (!ed) return;
      const model = ed.getModel();
      if (model) {
        const uri = model.uri.toString();
        if (lsp.ok && lsp.opened.delete(uri)) lspNotify('textDocument/didClose', { textDocument: { uri } });
      }
      ed.dispose();
      model?.dispose();
      editors.delete(id);
    },
  };
})();
