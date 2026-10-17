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

  window.adtEditor = {
    setFiles(list) { files = Array.from(list || []); },
    async create(el, value, readOnly, onChange) {
      const monaco = await load();
      const dark = document.documentElement.dataset.theme === 'dark' ||
        (!document.documentElement.dataset.theme && matchMedia('(prefers-color-scheme: dark)').matches);
      const ed = monaco.editor.create(el, {
        value, language: 'powershell', readOnly,
        theme: dark ? 'vs-dark' : 'vs',
        automaticLayout: true, minimap: { enabled: false }, scrollBeyondLastLine: false,
        fontFamily: 'Cascadia Mono, Consolas, monospace', fontSize: 13, tabSize: 4,
        wordBasedSuggestions: 'off', quickSuggestions: { other: true, strings: true },
      });
      const id = next++;
      editors.set(id, ed);
      ed.onDidChangeModelContent(() => onChange(ed.getValue()));
      return id;
    },
    setValue(id, value) {
      const ed = editors.get(id);
      if (ed && ed.getValue() !== value) ed.setValue(value);
    },
    setReadOnly(id, readOnly) { editors.get(id)?.updateOptions({ readOnly }); },
    dispose(id) { editors.get(id)?.dispose(); editors.delete(id); },
  };
})();
