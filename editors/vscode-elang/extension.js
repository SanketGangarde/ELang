let vscode = null;
try {
  vscode = require("vscode");
} catch (_) {
  // Allows pure unit testing of findBlockPairs outside the VS Code host.
}
const { spawn } = require("child_process");
const fs = require("fs");
const path = require("path");

const BLOCK_PALETTE = [
  "#FFD700", // Level 0: Gold
  "#DA70D6", // Level 1: Orchid Purple
  "#4FC3F7", // Level 2: Sky Blue
  "#81C784", // Level 3: Mint Green
  "#FFB74D", // Level 4: Warm Orange
  "#F06292", // Level 5: Rose Pink
];

const OPENERS = new Set([
  "fn",
  "if",
  "match",
  "repeat",
  "struct",
  "enum",
  "trait",
  "test",
  "arena",
  "unsafe",
]);

function isRestOfLineBlankOrComment(text, idx) {
  const n = text.length;
  let j = idx;
  while (j < n && (text[j] === " " || text[j] === "\t" || text[j] === "\r")) {
    j += 1;
  }
  return j >= n || text[j] === "\n" || (text[j] === "/" && j + 1 < n && text[j + 1] === "/");
}

/**
 * Scan ELang source text and return matched block keyword ranges grouped by nesting depth,
 * plus any unmatched openers/closers. Ignores comments (//) and string literals ("...").
 */
function findBlockPairs(text) {
  const buckets = BLOCK_PALETTE.map(() => []);
  const unmatched = [];
  const stack = [];

  let i = 0;
  let line = 0;
  let col = 0;
  let sawExternOnLine = false;
  let prevCharNonSpace = "\n";

  const n = text.length;
  while (i < n) {
    const ch = text[i];

    if (ch === "\n") {
      line += 1;
      col = 0;
      sawExternOnLine = false;
      prevCharNonSpace = "\n";
      i += 1;
      continue;
    }

    if (ch === " " || ch === "\t" || ch === "\r") {
      col += 1;
      i += 1;
      continue;
    }

    // Line comment: // ...
    if (ch === "/" && i + 1 < n && text[i + 1] === "/") {
      while (i < n && text[i] !== "\n") {
        i += 1;
      }
      continue;
    }

    // String literal: "..."
    if (ch === '"') {
      i += 1;
      col += 1;
      while (i < n && text[i] !== "\n") {
        if (text[i] === "\\") {
          i += 2;
          col += 2;
          continue;
        }
        if (text[i] === '"') {
          i += 1;
          col += 1;
          break;
        }
        i += 1;
        col += 1;
      }
      prevCharNonSpace = '"';
      continue;
    }

    // Multi-line closure block opener: => at end of line
    if (ch === "=" && i + 1 < n && text[i + 1] === ">") {
      const range = { startLine: line, startCol: col, endLine: line, endCol: col + 2 };
      if (isRestOfLineBlankOrComment(text, i + 2)) {
        stack.push({ word: "=>", range, depth: stack.length });
      }
      sawExternOnLine = false;
      prevCharNonSpace = ">";
      i += 2;
      col += 2;
      continue;
    }

    // Identifier / keyword
    if (/[A-Za-z_]/.test(ch)) {
      const startCol = col;
      const startIdx = i;
      while (i < n && /[A-Za-z0-9_]/.test(text[i])) {
        i += 1;
        col += 1;
      }
      const word = text.slice(startIdx, i);
      const isFieldAccess = prevCharNonSpace === ".";

      if (!isFieldAccess) {
        const range = { startLine: line, startCol, endLine: line, endCol: col };

        if (word === "extern") {
          sawExternOnLine = true;
        } else if (word === "fn" && sawExternOnLine) {
          sawExternOnLine = false;
        } else if (
          word === "fn" &&
          stack.length > 0 &&
          stack[stack.length - 1].word === "trait"
        ) {
          sawExternOnLine = false;
        } else if (word === "fn" && !isRestOfLineBlankOrComment(text, i) && text.slice(i).match(/^\s*\(/)) {
          // Field type `fn(...)` has no `end`.
          sawExternOnLine = false;
        } else if (OPENERS.has(word)) {
          sawExternOnLine = false;
          stack.push({ word, range, depth: stack.length });
        } else if (word === "else" || word === "case") {
          sawExternOnLine = false;
          if (stack.length > 0) {
            const top = stack[stack.length - 1];
            buckets[top.depth % BLOCK_PALETTE.length].push(range);
          } else {
            unmatched.push(range);
          }
        } else if (word === "end") {
          sawExternOnLine = false;
          if (stack.length > 0) {
            const opener = stack.pop();
            const bucket = buckets[opener.depth % BLOCK_PALETTE.length];
            bucket.push(opener.range);
            bucket.push(range);
          } else {
            unmatched.push(range);
          }
        } else {
          sawExternOnLine = false;
        }
      } else {
        sawExternOnLine = false;
      }

      prevCharNonSpace = text[i - 1];
      continue;
    }

    prevCharNonSpace = ch;
    sawExternOnLine = false;
    col += 1;
    i += 1;
  }

  for (const leftover of stack) {
    unmatched.push(leftover.range);
  }

  return { buckets, unmatched };
}

function toVscodeRange(r) {
  return new vscode.Range(r.startLine, r.startCol, r.endLine, r.endCol);
}

function resolveElangBinary() {
  if (!vscode) return "elang";
  const cfg = vscode.workspace.getConfiguration("elang").get("serverPath");
  if (cfg && cfg.trim()) return cfg.trim();

  const folders = vscode.workspace.workspaceFolders || [];
  for (const f of folders) {
    for (const rel of ["target/release/elang", "target/debug/elang"]) {
      const candidate = path.join(f.uri.fsPath, rel);
      if (fs.existsSync(candidate)) {
        return candidate;
      }
    }
  }
  return "elang";
}

class StdioLspClient {
  constructor(binPath, diagnostics) {
    this.binPath = binPath;
    this.diagnostics = diagnostics;
    this.proc = null;
    this.nextId = 1;
    this.pending = new Map();
    this.buffer = Buffer.alloc(0);
    this.ready = false;
    this.start();
  }

  start() {
    try {
      this.proc = spawn(this.binPath, ["lsp"], { stdio: ["pipe", "pipe", "ignore"] });
    } catch (_) {
      this.proc = null;
      return;
    }
    this.proc.stdout.on("data", (chunk) => this.onData(chunk));
    this.proc.on("exit", () => {
      this.ready = false;
      for (const { reject } of this.pending.values()) {
        reject(new Error("elang lsp exited"));
      }
      this.pending.clear();
    });
    this.request("initialize", {
      processId: process.pid,
      rootUri: null,
      capabilities: {},
    })
      .then(() => {
        this.ready = true;
        this.notify("initialized", {});
      })
      .catch(() => {});
  }

  onData(chunk) {
    this.buffer = Buffer.concat([this.buffer, chunk]);
    while (true) {
      const headerEnd = this.buffer.indexOf("\r\n\r\n");
      if (headerEnd === -1) break;
      const header = this.buffer.slice(0, headerEnd).toString("utf8");
      const m = /Content-Length:\s*(\d+)/i.exec(header);
      if (!m) {
        this.buffer = this.buffer.slice(headerEnd + 4);
        continue;
      }
      const len = parseInt(m[1], 10);
      const total = headerEnd + 4 + len;
      if (this.buffer.length < total) break;
      const bodyStr = this.buffer.slice(headerEnd + 4, total).toString("utf8");
      this.buffer = this.buffer.slice(total);
      try {
        const msg = JSON.parse(bodyStr);
        this.handleMessage(msg);
      } catch (_) {}
    }
  }

  handleMessage(msg) {
    if (msg.id !== undefined && msg.id !== null && this.pending.has(msg.id)) {
      const { resolve } = this.pending.get(msg.id);
      this.pending.delete(msg.id);
      resolve(msg.result);
      return;
    }
    if (msg.method === "textDocument/publishDiagnostics" && msg.params && vscode) {
      const uri = vscode.Uri.parse(msg.params.uri);
      const list = (msg.params.diagnostics || []).map((d) => {
        const s = d.range.start;
        const e = d.range.end;
        return new vscode.Diagnostic(
          new vscode.Range(s.line, s.character, e.line, e.character),
          d.message,
          vscode.DiagnosticSeverity.Error,
        );
      });
      this.diagnostics.set(uri, list);
    }
  }

  sendRaw(obj) {
    if (!this.proc || !this.proc.stdin || !this.proc.stdin.writable) return;
    const body = JSON.stringify(obj);
    const frame = `Content-Length: ${Buffer.byteLength(body, "utf8")}\r\n\r\n${body}`;
    this.proc.stdin.write(frame);
  }

  notify(method, params) {
    this.sendRaw({ jsonrpc: "2.0", method, params });
  }

  request(method, params) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.sendRaw({ jsonrpc: "2.0", id, method, params });
    });
  }

  dispose() {
    if (this.proc) {
      try {
        this.notify("exit", {});
        this.proc.kill();
      } catch (_) {}
      this.proc = null;
    }
  }
}

let activeLsp = null;

function activate(context) {
  const levelDecorations = BLOCK_PALETTE.map((color) =>
    vscode.window.createTextEditorDecorationType({
      color,
      fontWeight: "bold",
    }),
  );

  const unmatchedDecoration = vscode.window.createTextEditorDecorationType({
    color: "#FF5252",
    fontWeight: "bold",
    textDecoration: "underline wavy #FF5252",
  });

  for (const dec of levelDecorations) {
    context.subscriptions.push(dec);
  }
  context.subscriptions.push(unmatchedDecoration);

  function updateEditor(editor) {
    if (!editor || editor.document.languageId !== "elang") {
      return;
    }
    const { buckets, unmatched } = findBlockPairs(editor.document.getText());
    levelDecorations.forEach((dec, idx) => {
      editor.setDecorations(dec, buckets[idx].map(toVscodeRange));
    });
    editor.setDecorations(unmatchedDecoration, unmatched.map(toVscodeRange));
  }

  function updateVisibleEditors() {
    for (const editor of vscode.window.visibleTextEditors) {
      updateEditor(editor);
    }
  }

  updateVisibleEditors();

  // Start ELang Language Server
  const diagCollection = vscode.languages.createDiagnosticCollection("elang");
  context.subscriptions.push(diagCollection);
  const client = new StdioLspClient(resolveElangBinary(), diagCollection);
  activeLsp = client;

  function syncOpenDoc(doc) {
    if (doc && doc.languageId === "elang") {
      client.notify("textDocument/didOpen", {
        textDocument: {
          uri: doc.uri.toString(),
          languageId: "elang",
          version: doc.version,
          text: doc.getText(),
        },
      });
    }
  }

  for (const doc of vscode.workspace.textDocuments) {
    syncOpenDoc(doc);
  }

  context.subscriptions.push(
    vscode.window.onDidChangeActiveTextEditor((editor) => updateEditor(editor)),
    vscode.window.onDidChangeVisibleTextEditors(() => updateVisibleEditors()),
    vscode.workspace.onDidOpenTextDocument((doc) => syncOpenDoc(doc)),
    vscode.workspace.onDidCloseTextDocument((doc) => {
      if (doc.languageId === "elang") {
        client.notify("textDocument/didClose", {
          textDocument: { uri: doc.uri.toString() },
        });
      }
    }),
    vscode.workspace.onDidSaveTextDocument((doc) => {
      if (doc.languageId === "elang") {
        client.notify("textDocument/didSave", {
          textDocument: { uri: doc.uri.toString() },
        });
      }
    }),
    vscode.workspace.onDidChangeTextDocument((event) => {
      for (const editor of vscode.window.visibleTextEditors) {
        if (editor.document === event.document) {
          updateEditor(editor);
        }
      }
      if (event.document.languageId === "elang") {
        client.notify("textDocument/didChange", {
          textDocument: {
            uri: event.document.uri.toString(),
            version: event.document.version,
          },
          contentChanges: [{ text: event.document.getText() }],
        });
      }
    }),
    vscode.languages.registerHoverProvider("elang", {
      async provideHover(doc, pos) {
        try {
          const res = await client.request("textDocument/hover", {
            textDocument: { uri: doc.uri.toString() },
            position: { line: pos.line, character: pos.character },
          });
          if (!res || !res.contents) return null;
          return new vscode.Hover(new vscode.MarkdownString(res.contents.value || ""));
        } catch (_) {
          return null;
        }
      },
    }),
    vscode.languages.registerDefinitionProvider("elang", {
      async provideDefinition(doc, pos) {
        try {
          const res = await client.request("textDocument/definition", {
            textDocument: { uri: doc.uri.toString() },
            position: { line: pos.line, character: pos.character },
          });
          if (!res || !res.uri || !res.range) return null;
          const r = res.range;
          return new vscode.Location(
            vscode.Uri.parse(res.uri),
            new vscode.Range(r.start.line, r.start.character, r.end.line, r.end.character),
          );
        } catch (_) {
          return null;
        }
      },
    }),
    vscode.languages.registerCompletionItemProvider(
      "elang",
      {
        async provideCompletionItems(doc, pos) {
          try {
            const res = await client.request("textDocument/completion", {
              textDocument: { uri: doc.uri.toString() },
              position: { line: pos.line, character: pos.character },
            });
            if (!Array.isArray(res)) return [];
            return res.map((it) => {
              const item = new vscode.CompletionItem(it.label, it.kind || vscode.CompletionItemKind.Text);
              if (it.detail) item.detail = it.detail;
              return item;
            });
          } catch (_) {
            return [];
          }
        },
      },
      ".",
      ":",
    ),
  );
}

function deactivate() {
  if (activeLsp) {
    activeLsp.dispose();
    activeLsp = null;
  }
}

module.exports = {
  activate,
  deactivate,
  findBlockPairs,
};
