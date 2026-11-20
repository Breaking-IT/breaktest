import test from "node:test";
import assert from "node:assert/strict";
import ts from "typescript";
import { EditorState, Transaction, type TransactionSpec } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { forceParsing } from "@codemirror/language";
import { javascript } from "@codemirror/lang-javascript";
import { replaceAll, search, SearchQuery, getSearchQuery, setSearchQuery } from "@codemirror/search";
import * as cmd from "@codemirror/commands";
import { idDisplay, scannedIds } from "../src/lib/id-display.ts";
import { requestIds } from "../src/lib/request-ids.ts";
import { newlineIndent, tabIndent } from "../src/lib/tab-indent.ts";

const fixture = [
  "async function run(vu, bg) {",
  'await vu.transaction("T", async () => {',
  "",
  '  await vu.get("/a", {',
  '    id: "a",',
  '    name: "A",',
  "  });",
  "",
  '  await bg.request("GET", "/b", {',
  '    name: "B",',
  '    rec: "b",',
  "    check: {status:200}",
  "  });",
  "",
  '  await vu.get("/c", {',
  '    name: "C",',
  '    id: "c"',
  "  });",
  "",
  "  await vu.parallel([async () => {",
  "",
  '    await vu.get("/d", {id:"d", name:"D"});',
  "",
  '    await vu.get("/e", {name:"E", id:"e", check:{status:200}});',
  "",
  '    await vu.get("/f", {name:"F", id:"f"});',
  "",
  "  }]);",
  "});",
  "}",
  "",
].join("\n");

function parse(text: string) {
  return ts.createSourceFile("flow.ts", text, ts.ScriptTarget.Latest, true);
}
function editor(decorated: boolean, text = fixture) {
  let state = EditorState.create({
    doc: text,
    extensions: [javascript({ typescript: true }), cmd.history({ newGroupDelay: Infinity }), search(), decorated ? idDisplay : []],
  });
  // Commands read real atomicRanges through instanceof EditorView. Only DOM layout (vertical
  // cursor placement after deleteLine) is replaced, deterministically, for this headless test.
  const view = Object.create(EditorView.prototype) as EditorView;
  Object.defineProperties(view, {
    state: { get: () => state },
    lineWrapping: { value: false },
    moveVertically: { value: (range: unknown) => range },
    dispatch: {
      value: (...specs: TransactionSpec[]) => {
        const tr = specs[0] instanceof Transaction ? specs[0] : state.update(...specs);
        state = tr.state;
      },
    },
  });
  return view;
}
function hidden(view: EditorView) {
  const ranges: number[][] = [];
  for (const get of view.state.facet(EditorView.atomicRanges))
    get(view).between(0, view.state.doc.length, (a, b) => {
      ranges.push([a, b]);
    });
  return ranges;
}
function refresh(view: EditorView) {
  view.dispatch({ effects: scannedIds.of(requestIds(parse(view.state.doc.toString()))) });
}

test("only standalone literal request ids are hidden, atomic and excluded from find", () => {
  const view = editor(
    true,
    fixture + 'const other = {\n id: "other"\n};\nvu.get("/", {\n id: dynamic,\n headers: {\n id: "nested"\n }\n});',
  );
  refresh(view);
  assert.deepEqual(
    hidden(view).map(([a, b]) => view.state.sliceDoc(a, b).trim()),
    ['id: "a",', 'rec: "b",', 'id: "c"'],
  );
  view.dispatch({ effects: setSearchQuery.of(new SearchQuery({ search: 'id: "a"' })) });
  assert.ok(getSearchQuery(view.state).getCursor(view.state).next().done);
  const at = fixture.indexOf('id: "a"') + 3;
  view.dispatch({ selection: { anchor: at } });
  assert.ok(!hidden(view).some(([a, b]) => a <= at && at < b));
  assert.ok(!getSearchQuery(view.state).getCursor(view.state).next().done);
});

test("editing keeps untouched request ID lines hidden until the next scan", () => {
  const view = editor(true);
  refresh(view);
  const before = hidden(view);
  view.dispatch({ changes: { from: 0, insert: "// typing\n" } });
  assert.deepEqual(hidden(view), before.map(([a, b]) => [a + 10, b + 10]));

  const request = view.state.doc.toString().indexOf('"/b"');
  view.dispatch({ changes: { from: request + 2, to: request + 3, insert: "renamed" } });
  assert.deepEqual(hidden(view).map(([a, b]) => view.state.sliceDoc(a, b).trim()), ['id: "a",', 'id: "c"']);
});

test("seeded edit sequences preserve request identity, parse and match plain CodeMirror", () => {
  let seed = 17012026;
  function random(n: number) {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    return Math.floor((seed / 2 ** 32) * n);
  }
  const commands = [
    cmd.deleteLine,
    cmd.moveLineUp,
    cmd.moveLineDown,
    cmd.copyLineUp,
    cmd.copyLineDown,
    cmd.toggleComment,
    cmd.indentMore,
    cmd.indentLess,
    tabIndent.run!,
    tabIndent.shift!,
    cmd.undo,
    cmd.redo,
    cmd.insertNewlineAndIndent,
    cmd.deleteCharBackward,
    cmd.deleteCharForward,
  ];
  const coverage = new Set<number>();
  for (let round = 0; round < 20; round++) {
    const view = editor(true),
      plain = editor(false);
    let clipboard = fixture.slice(fixture.indexOf('  await vu.get("/a"'), fixture.indexOf("  });") + 5);
    for (let step = 0; step < 50; step++) {
      refresh(view);
      const source = parse(view.state.doc.toString()),
        requests: ts.ExpressionStatement[] = [];
      function visit(n: ts.Node) {
        if (
          ts.isExpressionStatement(n) &&
          ts.isAwaitExpression(n.expression) &&
          ts.isCallExpression(n.expression.expression)
        ) {
          const call = n.expression.expression;
          if (ts.isPropertyAccessExpression(call.expression) && ["get", "request"].includes(call.expression.name.text))
            requests.push(n);
        }
        ts.forEachChild(n, visit);
      }
      visit(source);
      if (!requests.length) break;
      const request = requests[random(requests.length)],
        doc = view.state.doc;
      const first = doc.lineAt(request.getStart()),
        last = doc.lineAt(request.end);
      let anchor = first.from,
        head = last.to,
        action = random(commands.length + 4);
      // Only generate syntactically valid edit intents. Moving across a structural brace or
      // deleting half a string legitimately produces invalid TypeScript in the plain editor.
      if (action === 1 && (first.number <= 1 || doc.line(first.number - 1).text.trim())) action = 3;
      if (action === 2 && (last.number >= doc.lines || doc.line(last.number + 1).text.trim())) action = 4;
      if (action === 12 || action === 15 || action === 17) head = anchor;
      if (action === 13 || action === 14) {
        if (!first.text.startsWith(" ")) action = 15;
        head = anchor = first.from + (action === 13 ? 1 : 0);
      }
      if (action === 16) head = Math.min(doc.length, last.to + 1); // line-wise cut
      if (action === 18) {
        clipboard = doc.sliceString(anchor, head);
        action = 16;
      }
      const selection = { anchor, head };
      for (const v of [plain, view]) {
        v.dispatch({ selection });
        // A headless view has no background parse worker. Indentation and comments
        // must see the same complete syntax tree in both editors under load.
        assert.ok(forceParsing(v, v.state.doc.length, Infinity));
        if (action < commands.length) commands[action](v);
        else if (action === 16) v.dispatch(v.state.replaceSelection(""), { userEvent: "delete.cut" });
        else
          v.dispatch(v.state.replaceSelection(action === 17 ? clipboard + "\n" : " "), {
            userEvent: action === 17 ? "input.paste" : "input.type",
          });
      }
      coverage.add(action);
      const text = view.state.doc.toString();
      assert.equal(text, plain.state.doc.toString(), `seed ${seed}, command ${action}`);
      assert.deepEqual(view.state.selection.toJSON(), plain.state.selection.toJSON());
      const result = parse(text);
      assert.equal(
        (result as ts.SourceFile & { parseDiagnostics: ts.Diagnostic[] }).parseDiagnostics.length,
        0,
        `command ${action}: ${text}`,
      );
      const owned = new Set<ts.Node>();
      function check(n: ts.Node) {
        if (ts.isPropertyAssignment(n) && ["id", "rec"].includes(n.name.getText()))
          assert.ok(owned.has(n), "orphaned id");
        if (
          ts.isCallExpression(n) &&
          ts.isPropertyAccessExpression(n.expression) &&
          ["get", "request"].includes(n.expression.name.text)
        ) {
          const [url, options] = n.arguments.slice(-2);
          assert.ok(ts.isStringLiteral(url) && ts.isObjectLiteralExpression(options));
          const ids = options.properties.filter((p) => p.name && ["id", "rec"].includes(p.name.getText()));
          assert.equal(ids.length, 1);
          owned.add(ids[0]);
          assert.equal((ids[0] as ts.PropertyAssignment).initializer.getText(), JSON.stringify(url.text.slice(1)));
        }
        ts.forEachChild(n, check);
      }
      check(result);
      refresh(view);
      for (const [a, b] of hidden(view))
        for (const r of view.state.selection.ranges)
          for (const pos of [r.anchor, r.head]) assert.ok(pos < a || pos >= b);
    }
  }
  assert.equal(coverage.size, 18);
});

test("Tab inserts two spaces at the caret, indents selections and Shift-Tab outdents", () => {
  const v = editor(false, "ab\ncd");
  v.dispatch({ selection: { anchor: 1 } });
  tabIndent.run!(v);
  assert.equal(v.state.doc.toString(), "a  b\ncd");
  v.dispatch({ selection: { anchor: 0, head: v.state.doc.length } });
  tabIndent.run!(v);
  assert.equal(v.state.doc.toString(), "  a  b\n  cd");
  tabIndent.shift!(v);
  assert.equal(v.state.doc.toString(), "a  b\ncd");
});

test("Enter keeps the current line's indent and indents further inside an opening block", () => {
  const source = "async function run() {\n    await work();\n}";
  const view = editor(false, source);
  view.dispatch({ selection: { anchor: source.indexOf(";") + 1 } });
  newlineIndent.run!(view);
  assert.equal(view.state.doc.toString(), "async function run() {\n    await work();\n    \n}");
  assert.equal(view.state.doc.line(3).to, view.state.selection.main.head);

  const empty = editor(false, "if (ready) {}");
  empty.dispatch({ selection: { anchor: 12 } });
  assert.ok(forceParsing(empty, empty.state.doc.length, Infinity));
  newlineIndent.run!(empty);
  assert.equal(empty.state.doc.toString(), "if (ready) {\n  \n}");
});

test("replace all changes visible matches only", () => {
  const view = editor(true, fixture + 'const other = { id: "a" };');
  refresh(view);
  view.dispatch({ effects: setSearchQuery.of(new SearchQuery({ search: 'id: "a"', replace: 'id: "new"' })) });
  assert.ok(replaceAll(view));
  assert.equal(view.state.doc.toString(), fixture + 'const other = { id: "new" };');
});

test("line commands include hidden ids in the interior of a multi-request selection", () => {
  const from = fixture.indexOf('  await vu.get("/a"'), to = fixture.indexOf('  await vu.parallel') - 2;
  for (const command of [cmd.copyLineUp, cmd.copyLineDown, cmd.moveLineUp, cmd.moveLineDown, cmd.toggleComment, cmd.deleteLine, cmd.indentMore, cmd.indentLess]) {
    const decorated = editor(true), plain = editor(false);
    for (const v of [plain,decorated]) v.dispatch({selection:{anchor:from,head:to}});
    refresh(decorated);
    assert.ok(hidden(decorated).some(([a,b]) => decorated.state.sliceDoc(a,b).includes('rec: "b"')));
    command(decorated);
    command(plain);
    assert.equal(decorated.state.doc.toString(),plain.state.doc.toString());
    const text = decorated.state.doc.toString();
    if (command === cmd.toggleComment) assert.match(text,/\/\/\s*rec: "b"/);
    if (command === cmd.deleteLine) assert.doesNotMatch(text,/rec: "b"/);
    if (command === cmd.copyLineDown || command === cmd.copyLineUp) assert.equal(text.split('rec: "b"').length - 1,2);
  }
});
