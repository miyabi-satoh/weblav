import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

/**
 * テストの題を読む。`name(` の直後の文字列リテラルを題とする (macOS の確認は `scenario`、Playwright は `test`)。
 * `test.use(` などの `.` の続くものは数えない。
 */
export function parseScenarios(source, file = "test", name = "scenario") {
  const titles = [];
  let i = 0;
  const whitespace = () => {
    while (i < source.length) {
      if (/\s/.test(source[i])) {
        i++;
        continue;
      }
      if (source.startsWith("//", i)) {
        i = source.indexOf("\n", i + 2);
        if (i < 0) i = source.length;
        continue;
      }
      if (source.startsWith("/*", i)) {
        const end = source.indexOf("*/", i + 2);
        if (end < 0) throw new Error(`${file}: コメントが閉じていません`);
        i = end + 2;
        continue;
      }
      break;
    }
  };
  const string = () => {
    const quote = source[i++];
    let value = "";
    while (i < source.length) {
      let c = source[i++];
      if (c === quote) return value;
      if (quote !== "`" && (c === "\n" || c === "\r"))
        throw new Error(`${file}: 文字列が閉じていません`);
      if (c === "\\") {
        c = source[i++];
        const escapes = {
          n: "\n",
          r: "\r",
          t: "\t",
          b: "\b",
          f: "\f",
          v: "\v",
          0: "\0",
        };
        if (c === "u" || c === "x") {
          const n = c === "u" ? 4 : 2;
          const hex = source.slice(i, i + n);
          if (!new RegExp(`^[0-9a-fA-F]{${n}}$`).test(hex))
            throw new Error(`${file}: 文字列のエスケープが不正です`);
          value += String.fromCharCode(parseInt(hex, 16));
          i += n;
        } else value += escapes[c] ?? c;
      } else value += c;
    }
    throw new Error(`${file}: 文字列が閉じていません`);
  };
  while (i < source.length) {
    whitespace();
    if (i >= source.length) break;
    if (source[i] === "'" || source[i] === '"' || source[i] === "`") {
      string();
      continue;
    }
    if (/[A-Za-z_$]/.test(source[i])) {
      const start = i++;
      while (/[\w$]/.test(source[i] ?? "")) i++;
      if (source.slice(start, i) !== name || source[start - 1] === ".")
        continue;
      whitespace();
      // `test.skip('題', ...)`・`test.fixme('題', ...)` も一覧に載せるテストとして数える。
      // 本文の中の `test.skip(条件, '理由')` は題を持たないので数えない。`.only` は残させない。
      let modifier = "";
      const dotted = /^\.\s*(skip|fixme|only)\b/.exec(source.slice(i));
      if (dotted) {
        modifier = dotted[1];
        i += dotted[0].length;
        whitespace();
      }
      if (source[i] !== "(") continue;
      if (modifier === "only")
        throw new Error(`${file}: ${name}.only が残っています`);
      i++;
      whitespace();
      if (source[i] !== "'" && source[i] !== '"') {
        if (modifier) continue;
        throw new Error(`${file}: ${name} の題は文字列リテラルにしてください`);
      }
      titles.push(string());
      whitespace();
      if (source[i] !== ",")
        throw new Error(
          `${file}: ${name} の題は単独の文字列リテラルにしてください`,
        );
      continue;
    }
    i++;
  }
  return titles;
}

/** docs/testing.md の一覧の節と、そのテストの置き場・ファイル名の末尾・題を渡す関数の名前。 */
export const LISTS = [
  {
    heading: "macOS の確認の一覧",
    directory: "e2e/macos",
    suffix: ".test.mjs",
    name: "scenario",
  },
  {
    heading: "Playwright の E2E の一覧",
    directory: "frontend/e2e",
    suffix: ".e2e.ts",
    name: "test",
  },
];

/**
 * 一覧の節を読み、ファイルごとの題を返す。題は行頭の `- ` の項目だけで、字下げした項目 (確かめる要件など) は読まない。
 */
export function parseList(
  markdown,
  heading = LISTS[0].heading,
  suffix = LISTS[0].suffix,
) {
  const escaped = heading.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const section = markdown
    .split(new RegExp(`^## ${escaped}\\s*$`, "m"))[1]
    ?.split(/^## /m)[0];
  if (section === undefined)
    throw new Error(`docs/testing.md に ${heading} がありません`);
  const files = new Map();
  let current;
  for (const line of section.split("\n")) {
    const file = /^### (\S+)\s*$/.exec(line)?.[1];
    if (file?.endsWith(suffix)) {
      if (files.has(file)) throw new Error(`見出しが重複しています: ${file}`);
      current = [];
      files.set(file, current);
    } else if (line.startsWith("- ")) {
      if (!current) throw new Error("ファイルの見出しより前に項目があります");
      current.push(line.slice(2));
    }
  }
  return files;
}

export function checkList(root) {
  const markdown = fs.readFileSync(path.join(root, "docs/testing.md"), "utf8");
  return LISTS.flatMap((list) => checkOneList(root, markdown, list));
}

function checkOneList(
  root,
  markdown,
  { heading, directory: relative, suffix, name },
) {
  const directory = path.join(root, relative);
  const documented = parseList(markdown, heading, suffix);
  const entries = fs.readdirSync(directory, { recursive: true }).map(String);
  const files = entries
    .filter((file) => file.endsWith(suffix) && !file.includes(path.sep))
    .sort();
  const errors = entries
    .filter((file) => file.endsWith(suffix) && file.includes(path.sep))
    .map(
      (file) =>
        `${file}: テストはフォルダーの直下に置いてください (一覧は直下だけを見ます)`,
    );
  for (const file of new Set([...files, ...documented.keys()])) {
    const actual = files.includes(file)
      ? parseScenarios(
          fs.readFileSync(path.join(directory, file), "utf8"),
          file,
          name,
        )
      : [];
    const listed = documented.get(file) ?? [];
    if (!files.includes(file))
      errors.push(`${file}: テストファイルがありません`);
    if (!documented.has(file)) errors.push(`${file}: 一覧の見出しがありません`);
    for (const [label, left, right] of [
      ["一覧にない", actual, listed],
      ["テストにない", listed, actual],
    ]) {
      const counts = new Map();
      for (const title of right)
        counts.set(title, (counts.get(title) ?? 0) + 1);
      for (const title of left) {
        const n = counts.get(title) ?? 0;
        if (n) counts.set(title, n - 1);
        else errors.push(`${file}: ${label}: ${title}`);
      }
    }
  }
  return errors;
}

if (
  process.argv[1] &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  try {
    const errors = checkList(fileURLToPath(new URL("..", import.meta.url)));
    if (errors.length) {
      console.error(errors.join("\n"));
      process.exitCode = 1;
    } else console.log("E2E と OS ごとの確認の一覧が一致しています");
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
