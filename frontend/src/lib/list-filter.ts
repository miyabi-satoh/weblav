// 一覧のページ内の絞り込みの当たり方 (→ docs/ui.md「一覧の絞り込み」)。

/** 絞り込みの語を持つ URL クエリのキー。アーカイブの軸の名前としては使えない (→ docs/ui.md「一覧の絞り込み」)。 */
export const LIST_FILTER_QUERY = 'filter';

/** 揃える。全角と半角・大文字と小文字を区別しない (ヘッダーの検索と同じ揃え方)。 */
function normalize(text: string): string {
	return text.normalize('NFKC').toLowerCase();
}

/** 前の字に付く印。アクセントや濁点の分かれた形 (Mac で付けた名前) と、半角カナの濁点・半濁点 (ﾊﾞ)。 */
const COMBINING_MARK = /^[\p{M}\uFF9E\uFF9F]$/u;
/** ハングルの、前の字と1文字にまとまりうる字母 (Mac で付けた名前では、1文字が2つか3つに分かれる)。 */
const HANGUL_JAMO = /^[\u1160-\u11FF\u3131-\u318E\uD7B0-\uD7FB\uFFA0-\uFFDC]$/u;

/** `next` を、前の字 `cluster` と一緒に揃えるか。別々に揃えると、全体を揃えたときと違う文字になるもの。 */
function joinsPrevious(cluster: string, next: string): boolean {
	if (COMBINING_MARK.test(next)) return true;
	return (
		HANGUL_JAMO.test(next) && normalize(cluster + next) !== normalize(cluster) + normalize(next)
	);
}

/**
 * 揃えた文字の並びと、それぞれが元の文字列の何文字目から何文字目 (コードポイント単位) から来たか。
 * 語は全体を一度に揃えるので (`parseFilterTerms`)、ここも全体を揃えた並びと同じ文字になるように区切る。
 */
function normalizedUnits(text: string): { chars: string[]; origins: number[][] } {
	const source = Array.from(text);
	const chars: string[] = [];
	const origins: number[][] = [];
	for (let index = 0; index < source.length; index++) {
		let cluster = source[index];
		const start = index;
		while (index + 1 < source.length && joinsPrevious(cluster, source[index + 1])) {
			cluster += source[++index];
		}
		const from = Array.from({ length: index - start + 1 }, (_, offset) => start + offset);
		for (const unit of Array.from(normalize(cluster))) {
			chars.push(unit);
			origins.push(from);
		}
	}
	// 前後の字で形の変わる文字 (語末のギリシャ文字の Σ) は、区切ると別の文字になるので、文字は全体を揃えたものを使う。
	const whole = Array.from(normalize(text));
	return { chars: whole.length === chars.length ? whole : chars, origins };
}

/** 空白 (全角を含む) で区切った語。揃えてから分ける。 */
export function parseFilterTerms(query: string): string[][] {
	return normalize(query)
		.split(/\s+/)
		.filter((term) => term !== '')
		.map((term) => Array.from(term));
}

/**
 * `terms` のどの語も `text` に当たれば、当たった文字の位置 (コードポイント単位) を返す。当たらなければ `null`。
 * 語は、続きのまま含まれていればそこに当て、無ければ、その順に間を空けて現れる文字に当てる (fzf と同じ考え方)。
 * 続きのままの当たりを先に見るのは、強調がばらけず、何で当たったか読み取りやすいため。
 */
export function matchFilter(text: string, terms: string[][]): number[] | null {
	const { chars, origins } = normalizedUnits(text);
	const hits = new Set<number>();
	for (const term of terms) {
		const positions = contiguousMatch(chars, term) ?? subsequenceMatch(chars, term);
		if (positions === null) return null;
		for (const position of positions) for (const origin of origins[position]) hits.add(origin);
	}
	return [...hits].sort((a, b) => a - b);
}

function contiguousMatch(chars: string[], term: string[]): number[] | null {
	for (let start = 0; start + term.length <= chars.length; start++) {
		if (term.every((char, offset) => chars[start + offset] === char)) {
			return term.map((_, offset) => start + offset);
		}
	}
	return null;
}

function subsequenceMatch(chars: string[], term: string[]): number[] | null {
	const positions: number[] = [];
	let next = 0;
	for (const char of term) {
		const found = chars.indexOf(char, next);
		if (found === -1) return null;
		positions.push(found);
		next = found + 1;
	}
	return positions;
}

/** 当たった位置で区切った断片。強調の表示に使う。 */
export function highlightSegments(
	text: string,
	hits: readonly number[]
): { text: string; hit: boolean }[] {
	const hitSet = new Set(hits);
	const segments: { text: string; hit: boolean }[] = [];
	Array.from(text).forEach((char, index) => {
		const hit = hitSet.has(index);
		const last = segments.at(-1);
		if (last && last.hit === hit) last.text += char;
		else segments.push({ text: char, hit });
	});
	return segments;
}
