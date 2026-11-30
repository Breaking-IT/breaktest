import test from "node:test";
import assert from "node:assert/strict";
import ts from "typescript";
import { diskDeclarations } from "./support/declarations.ts";

for (const [name, text] of [["index.d.ts", diskDeclarations().breaktest], ["expect.d.ts", diskDeclarations().expect]]) test(`public authoring fields, methods and entry points carry JSDoc (${name})`, () => {
  const file = ts.createSourceFile(name, text, ts.ScriptTarget.Latest, true);
  function check(node: ts.Node) {
    if (ts.isConditionalTypeNode(node)) return; // implementation of ExtractedValue
    if (
      (ts.isPropertySignature(node) ||
        ts.isMethodSignature(node) ||
        ts.isFunctionDeclaration(node) ||
        ts.isPropertyDeclaration(node)) &&
      node.name &&
      !ts.isComputedPropertyName(node.name)
    ) {
      assert.ok(ts.getJSDocCommentsAndTags(node).length, node.getText());
    }
    ts.forEachChild(node, check);
  }
  check(file);
});

test("generated native declarations attach schema help to extractor and check properties", () => {
  const file = ts.createSourceFile("native.d.ts", diskDeclarations().native, ts.ScriptTarget.Latest, true);
  function check(node: ts.Node) {
    if (
      ts.isTypeAliasDeclaration(node) &&
      ["Assert", "Extract", "Request", "Boundary", "HeaderCheck", "SizeCheck"].includes(node.name.text)
    ) {
      assert.ok(ts.isTypeLiteralNode(node.type));
      for (const member of node.type.members) assert.ok(ts.getJSDocCommentsAndTags(member).length, member.getText());
    }
    ts.forEachChild(node, check);
  }
  check(file);
});
