// The bridge between the Leptos front end and the vendored Monaco editor.
// Completion comes from adtwrap's PSADT catalog through the `complete` command; nothing is
// loaded from the network.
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
          const kinds = monaco.languages.CompletionItemKind;
          const kindOf = { command: kinds.Function, parameter: kinds.Property, value: kinds.EnumMember, file: kinds.File, variable: kinds.Variable };
          monaco.languages.registerCompletionItemProvider('powershell', {
            triggerCharacters: ['-', '.', ' ', "'"],
            provideCompletionItems: async (model, position) => {
              const line = model.getLineContent(position.lineNumber);
              const col = new TextEncoder().encode(line.slice(0, position.column - 1)).length;
              let items = [];
              try {
                items = await window.__TAURI__.core.invoke('complete', { line, col, files });
              } catch (_) { return { suggestions: [] }; }
              const word = model.getWordUntilPosition(position);
              const range = { startLineNumber: position.lineNumber, endLineNumber: position.lineNumber, startColumn: word.startColumn, endColumn: position.column };
              return {
                suggestions: items.map((c) => ({
                  label: c.label,
                  kind: kindOf[c.kind] ?? kinds.Text,
                  insertText: c.insert,
                  detail: c.detail ?? undefined,
                  range: rangeFor(model, position, c.insert, range),
                })),
              };
            },
          });
          resolve(monaco);
        }, reject);
      });
    }
    return ready;
  }

  // The catalog's insert text replaces the whole word under the cursor, split the same
  // way the catalog splits it, which for `-Param` or `$adtSession.X` starts before
  // Monaco's own word.
  function rangeFor(model, position, _insert, fallback) {
    const before = model.getLineContent(position.lineNumber).slice(0, position.column - 1);
    const m = before.match(/[^\s('"={;|]*$/);
    return { ...fallback, startColumn: m ? position.column - m[0].length : fallback.startColumn };
  }

  // ------------------------------------------------------------------ PowerShell Editor Services
  // A small LSP client over adtwrap's lsp_start/lsp_send commands and `lsp-message` events.
  // When PSES is not bundled the editor keeps the catalog completion alone.
  const lsp = { ready: null, next: 1, pending: new Map() };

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
      lspSend({ jsonrpc: '2.0', id, method, params }).catch(() => resolve(null));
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
    if (typeof doc === 'string') return doc;
    if (Array.isArray(doc)) return doc.map(text).join('\n\n');
    return doc.value || '';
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
      if (model) {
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

  function startLsp(monaco) {
    if (lsp.ready) return lsp.ready;
    lsp.ready = (async () => {
      let running = false;
      try { running = await window.__TAURI__.core.invoke('lsp_start'); } catch (_) { return false; }
      if (!running) return false;
      await window.__TAURI__.event.listen('lsp-message', (e) => onMessage(monaco, e.payload));
      const init = await lspRequest('initialize', {
        processId: null, rootUri: null, clientInfo: { name: 'adtwrap' },
        capabilities: { textDocument: {
          completion: { completionItem: { snippetSupport: false, documentationFormat: ['markdown', 'plaintext'] } },
          hover: { contentFormat: ['markdown', 'plaintext'] },
          publishDiagnostics: {}, synchronization: {},
        } },
      }, 90000);
      if (!init) return false;
      await lspNotify('initialized', {});
      const kinds = monaco.languages.CompletionItemKind;
      monaco.languages.registerCompletionItemProvider('powershell', {
        triggerCharacters: ['.', '-', ':', '$', '\\'],
        provideCompletionItems: async (model, position) => {
          const r = await lspRequest('textDocument/completion', {
            textDocument: { uri: model.uri.toString() },
            position: { line: position.lineNumber - 1, character: position.column - 1 },
          });
          const items = Array.isArray(r) ? r : (r && r.items) || [];
          const word = model.getWordUntilPosition(position);
          const fallback = { startLineNumber: position.lineNumber, endLineNumber: position.lineNumber,
            startColumn: word.startColumn, endColumn: position.column };
          return { suggestions: items.map((i) => ({
            label: i.label,
            kind: kinds[LSP_KIND[i.kind]] ?? kinds.Text,
            insertText: (i.textEdit && i.textEdit.newText) || i.insertText || i.label,
            range: i.textEdit && i.textEdit.range ? toRange(i.textEdit.range) : fallback,
            detail: i.detail,
            documentation: i.documentation ? { value: text(i.documentation) } : undefined,
            sortText: i.sortText, filterText: i.filterText,
          })) };
        },
      });
      monaco.languages.registerHoverProvider('powershell', {
        provideHover: async (model, position) => {
          const r = await lspRequest('textDocument/hover', {
            textDocument: { uri: model.uri.toString() },
            position: { line: position.lineNumber - 1, character: position.column - 1 },
          });
          const value = r && text(r.contents);
          return value ? { contents: [{ value }], range: r.range ? toRange(r.range) : undefined } : null;
        },
      });
      return true;
    })();
    return lsp.ready;
  }

  window.adtEditor = {
    setFiles(list) { files = Array.from(list || []); },
    async create(el, value, readOnly, onChange) {
      const monaco = await load();
      const dark = document.documentElement.dataset.theme === 'dark' ||
        (!document.documentElement.dataset.theme && matchMedia('(prefers-color-scheme: dark)').matches);
      const id = next++;
      const uri = monaco.Uri.parse(`untitled:adtwrap-${id}.ps1`);
      const model = monaco.editor.createModel(value, 'powershell', uri);
      const ed = monaco.editor.create(el, {
        model, readOnly,
        theme: dark ? 'vs-dark' : 'vs',
        automaticLayout: true, minimap: { enabled: false }, scrollBeyondLastLine: false,
        fontFamily: 'Cascadia Mono, Consolas, monospace', fontSize: 13, tabSize: 4,
        wordBasedSuggestions: 'off', quickSuggestions: { other: true, strings: true },
      });
      editors.set(id, ed);
      let version = 1;
      ed.onDidChangeModelContent(() => {
        onChange(ed.getValue());
        version += 1;
        if (lsp.ready) {
          lsp.ready.then((ok) => ok && lspNotify('textDocument/didChange', {
            textDocument: { uri: uri.toString(), version }, contentChanges: [{ text: model.getValue() }],
          }));
        }
      });
      startLsp(monaco).then((ok) => ok && lspNotify('textDocument/didOpen', {
        textDocument: { uri: uri.toString(), languageId: 'powershell', version, text: model.getValue() },
      }));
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
      if (lsp.ready && model) {
        const uri = model.uri.toString();
        lsp.ready.then((ok) => ok && lspNotify('textDocument/didClose', { textDocument: { uri } }));
      }
      ed.dispose();
      model?.dispose();
      editors.delete(id);
    },
  };
})();
