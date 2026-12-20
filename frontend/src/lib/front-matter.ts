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
	/^---[ \t]*\r?\n((?:#.*\r?\n)*(?:"[^"\r\n]*"[ \t]*|'[^'\r\n]*'[ \t]*|[^\s#:[\]{}|>&*!%@`"'-][^:\r\n]*):(?:[ \t].*)?\r?\n(?:.*\r?\n)*?)---[ \t]*(?:\r?\n|$)/;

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
 * 入れ子の値は、セルの中に YAML のコードの塊で出す。GitHub のように表を重ねると、スマートフォンの幅に収まらないため。
 * js-yaml は、フロントマターのあるファイルを開いたときに読み込む。
 */
export async function renderFrontMatterTable(yaml: string): Promise<string | undefined> {
	try {
		const { dump, FAILSAFE_SCHEMA, load, realMapTag } = await import('js-yaml');
		// 値を数や真偽に変えず、書かれたとおりの文字で出す (`1.10` を `1.1` にしない)。
		const schema = FAILSAFE_SCHEMA.withTags(realMapTag);
		const render = (value: unknown): string => {
			if (typeof value === 'string') return escapeHtml(value.trimEnd()).replaceAll('\n', '<br>');
			if (Array.isArray(value) && value.every((item) => typeof item === 'string')) {
				return render(value.join(', '));
			}
			return yamlCodeBlock(dump(value, { schema, lineWidth: -1 }));
		};
		// エイリアス (`*a`) を重ねると、短い YAML でも展開した値が際限なく大きくなるため、読まない。
		const data = load(yaml, { schema, maxAliases: 0 });
		if (!(data instanceof Map)) return undefined;
		const rows = [...data].map(
			([key, value]) => `<tr><th>${render(key)}</th><td>${render(value)}</td></tr>`
		);
		return `<table><tbody>${rows.join('')}</tbody></table>`;
	} catch {
		return undefined;
	}
}

/** YAML のコードの塊の HTML。色は、Markdown のコードの塊と同じく text-view.svelte が付ける。 */
export function yamlCodeBlock(yaml: string): string {
	return `<pre><code class="language-yaml">${escapeHtml(yaml)}</code></pre>`;
}
