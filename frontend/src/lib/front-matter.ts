/**
 * Markdown のファイルの先頭のフロントマター (`---` で囲んだ YAML)。marked も highlight.js も扱わないので、
 * 本文と分けて組み、色を付ける (→ docs/ui.md「PDF・動画・テキストのビューアー」)。
 */

import { escapeHtml } from '#lib/html.ts';

/**
 * 開きの `---` のすぐ次の行 (コメントの行は飛ばす) が `項目名:` の形のものだけを、フロントマターとみなす。
 * 区切り線から始まる文書の、次の区切り線までの本文を取り込まないため。
 */
const FRONT_MATTER =
	/^---[ \t]*\r?\n((?:#.*\r?\n)*(?:"[^"\r\n]*"|'[^'\r\n]*'|[^\s#:[\]{}|>&*!%@`"'-][^:\r\n]*)[ \t]*:(?:[ \t].*)?\r?\n(?:.*\r?\n)*?)---[ \t]*(?:\r?\n|$)/;

/** `text` を、先頭のフロントマター (囲みの `---` を含む `raw` と、中の `yaml`) と残りの本文に分ける。無ければ `undefined`。 */
export function splitFrontMatter(
	text: string
): { raw: string; yaml: string; body: string } | undefined {
	const match = FRONT_MATTER.exec(text);
	if (!match) return undefined;
	return { raw: match[0], yaml: match[1], body: text.slice(match[0].length) };
}

/**
 * フロントマターを、GitHub と同じく項目名と値の表の HTML にする。YAML として読めなければ `undefined`。
 * js-yaml は、フロントマターのあるファイルを開いたときに読み込む。
 */
export async function renderFrontMatterTable(yaml: string): Promise<string | undefined> {
	const { FAILSAFE_SCHEMA, load, realMapTag } = await import('js-yaml');
	try {
		const data = load(yaml, {
			// 値を数や真偽に変えず、書かれたとおりの文字で出す (`1.10` を `1.1` にしない)。
			schema: FAILSAFE_SCHEMA.withTags(realMapTag),
			// エイリアス (`*a`) を重ねると、短い YAML でも展開した表が際限なく大きくなるため、読まない。
			maxAliases: 0
		});
		return data instanceof Map ? renderValue(data) : undefined;
	} catch {
		return undefined;
	}
}

function renderValue(value: unknown): string {
	if (value instanceof Map) {
		const rows = [...value].map(
			([key, item]) => `<tr><th>${renderValue(key)}</th><td>${renderValue(item)}</td></tr>`
		);
		return `<table><tbody>${rows.join('')}</tbody></table>`;
	}
	if (Array.isArray(value)) {
		if (value.every((item) => typeof item === 'string')) return renderValue(value.join(', '));
		return `<ul>${value.map((item) => `<li>${renderValue(item)}</li>`).join('')}</ul>`;
	}
	return escapeHtml(String(value).trimEnd()).replaceAll('\n', '<br>');
}
