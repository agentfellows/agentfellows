// An mdBook preprocessor: writes the API reference from the server's OpenAPI
// description while the book is built. A page asks for one feature's
// operations with `{{#api TAG}}`.
import { readFileSync } from "node:fs";

// mdBook first asks whether a renderer is supported. Every one is.
if (process.argv[2] === "supports") process.exit(0);

const api = JSON.parse(
  readFileSync(new URL("../../control-plane/server/openapi.json", import.meta.url), "utf8"),
);
const schemas = api.components.schemas;

/** A description without the numbers of the design records behind it. */
const words = (text = "") => text.replace(/\s*\((?:[a-z-]+ )?RFC \d+(?:, [^)]*)?\)/g, "").trim();
const cell = (text) => words(text).replaceAll("|", "\\|").replaceAll("\n", " ");
const name = (schema) => schema.$ref?.split("/").pop();
/** What a `$ref` points at, for parameters and answers as well as records. */
const resolve = (part) =>
  part?.$ref ? part.$ref.split("/").slice(1).reduce((at, key) => at[key], api) : part;
const hasFields = (schema) => Object.keys(schema?.properties ?? {}).length > 0;

/** A field's type in words. Records it names are added to `used`. */
function type(schema, used) {
  const ref = name(schema);
  if (ref && hasFields(schemas[ref])) {
    used.add(ref);
    return `[${ref}](#${ref.toLowerCase()})`;
  }
  if (ref) return type(schemas[ref], used);
  if (schema.const !== undefined) return `\`${schema.const}\``;
  if (schema.enum?.length > 12) return "string";
  if (schema.enum) return schema.enum.map((value) => `\`${value}\``).join(", ");
  const either = schema.oneOf ?? schema.anyOf;
  if (either) return either.map((one) => type(one, used)).join(" or ");
  const types = [schema.type ?? "any"].flat();
  return types
    .map((one) => (one === "array" ? `list of ${type(schema.items ?? {}, used)}` : one))
    .join(" or ");
}

/** A table of fields. Only a body says which ones are required. */
function fields(schema, used, body = false) {
  const rows = Object.entries(schema.properties ?? {}).map(([field, of]) => {
    const needed = body && schema.required?.includes(field) ? " Required." : "";
    return `| \`${field}\` | ${type(of, used).replaceAll("|", "\\|")} | ${`${cell(of.description)}${needed}`.trim()} |`;
  });
  return `| Field | Type | |\n|---|---|---|\n${rows.join("\n")}\n`;
}

function operation(method, path, op, used) {
  const out = [`## ${words(op.summary)}`, `\`${method.toUpperCase()} ${path}\``, words(op.description)];
  const query = (op.parameters ?? []).map(resolve).filter((one) => one.in === "query");
  if (query.length > 0) {
    const rows = query.map(
      (one) => `| \`${one.name}\` | ${type(one.schema ?? {}, used)} | ${cell(one.description)} |`,
    );
    out.push(`**Query**\n\n| Name | Type | |\n|---|---|---|\n${rows.join("\n")}\n`);
  }
  const body = resolve(op.requestBody)?.content?.["application/json"]?.schema;
  if (body && hasFields(resolve(body))) out.push(`**Body**\n\n${fields(resolve(body), used, true)}`);
  const status = Object.keys(op.responses).find((code) => code.startsWith("2"));
  const answer = resolve(op.responses[status])?.content?.["application/json"]?.schema;
  if (answer && name(answer)) out.push(`**Answer:** ${type(answer, used)}`);
  else if (answer && hasFields(answer)) out.push(`**Answer**\n\n${fields(answer, used)}`);
  return out.filter(Boolean).join("\n\n");
}

function feature(tag) {
  const used = new Set();
  const parts = [];
  for (const [path, methods] of Object.entries(api.paths))
    for (const [method, op] of Object.entries(methods))
      if (op.tags?.includes(tag)) parts.push(operation(method, path, op, used));
  if (parts.length === 0) throw new Error(`no operation has the tag ${tag}`);
  parts.push("## Records");
  // A record may name others, which join the set while it is read.
  for (const ref of used)
    parts.push(`### ${ref}\n\n${words(schemas[ref].description)}\n\n${fields(schemas[ref], used)}`);
  return parts.join("\n\n");
}

const [, book] = JSON.parse(readFileSync(0, "utf8"));
function write(items) {
  for (const { Chapter: chapter } of items) {
    if (!chapter) continue;
    chapter.content = chapter.content.replace(/\{\{#api (\S+)\}\}/, (_, tag) => feature(tag));
    write(chapter.sub_items);
  }
}
write(book.items);
process.stdout.write(JSON.stringify(book));
