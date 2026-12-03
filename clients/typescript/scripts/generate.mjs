import { readFile, rename, writeFile } from "node:fs/promises";
import { resolve } from "node:path";
import openapiTS from "openapi-typescript";
import ts from "typescript";

const [input, output] = process.argv.slice(2);
if (!input || !output) {
  process.stderr.write("usage: node scripts/generate.mjs DOCUMENT OUTPUT\n");
  process.exit(2);
}
const source = await readFile(resolve(input), "utf8");
const nodes = await openapiTS(JSON.parse(source), {
  alphabetize: true,
  immutable: true,
  exportType: true,
  rootTypes: true,
  rootTypesNoSchemaPrefix: false,
  silent: true,
});
const printer = ts.createPrinter({ newLine: ts.NewLineKind.LineFeed, removeComments: true });
const file = ts.createSourceFile("schema.ts", "", ts.ScriptTarget.ES2022, false, ts.ScriptKind.TS);
const text = nodes.map((node) => printer.printNode(ts.EmitHint.Unspecified, node, file)).join("\n") + "\n";
const target = resolve(output);
const tmp = `${target}.tmp`;
await writeFile(tmp, text, "utf8");
await rename(tmp, target);
