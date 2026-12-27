import { SvelteMap } from 'svelte/reactivity';
import { client } from '#lib/api/client.ts';
import type { components } from '#lib/api/schema.js';
import { readNdjson } from '#lib/ndjson.ts';

type LinkPreview = components['schemas']['LinkPreview'];
type RefreshedLinkPreview = components['schemas']['RefreshedLinkPreview'];
type RefreshLinkPreviewsRequest = components['schemas']['RefreshLinkPreviewsRequest'];

/** 1回に頼めるリンクの数。超えるとサーバーが丸ごと断る (→ `src/api/link_preview.rs` の `MAX_REFRESH_TARGETS`)。 */
const MAX_REFRESH_TARGETS = 200;

/** 頼む中身を、サーバーが受け取れる数ずつに分ける。 */
export function splitRefresh(body: RefreshLinkPreviewsRequest): RefreshLinkPreviewsRequest[] {
	const { contentIds } = body;
	if (contentIds.length <= MAX_REFRESH_TARGETS) return [body];
	const parts: RefreshLinkPreviewsRequest[] = [];
	for (let at = 0; at < contentIds.length; at += MAX_REFRESH_TARGETS) {
		parts.push({ contentIds: contentIds.slice(at, at + MAX_REFRESH_TARGETS) });
	}
	return parts;
}

/**
 * 一覧に出したリンクのカードを、サーバーに取り直してもらった情報で差し替える (→ docs/ui.md「リンクのカード」)。
 * 一覧は覚えている情報で先に出しているので、取り直せなければそのままにする。
 * サーバーは確かめ終えた順に1件ずつ返すので、届いたカードから差し替える。
 * 頼む中身が変わったら頼み直し、前の答えは捨てる。コンポーネントの初期化の中で作ること (`$effect` を使うため)。
 */
export class RefreshedLinkPreviews {
	#previews = new SvelteMap<string, LinkPreview>();

	/** @param request 頼む中身。リンクが無ければ `undefined` を返し、頼まない。 */
	constructor(request: () => RefreshLinkPreviewsRequest | undefined) {
		$effect(() => {
			const body = request();
			this.#previews.clear();
			if (!body) return;
			let cancelled = false;
			const controller = new AbortController();
			void this.#refresh(body, controller.signal, () => cancelled);
			return () => {
				cancelled = true;
				controller.abort();
			};
		});
	}

	async #refresh(
		body: RefreshLinkPreviewsRequest,
		signal: AbortSignal,
		cancelled: () => boolean
	): Promise<void> {
		// 一度に取り直しに行く数を増やさないよう、前の組が終わってから次を頼む。
		for (const part of splitRefresh(body)) {
			if (cancelled()) return;
			try {
				const { data } = await client.POST('/api/v1/link-previews/refresh', {
					body: part,
					parseAs: 'stream',
					signal
				});
				if (!data || cancelled()) return;
				await readNdjson<RefreshedLinkPreview>(data, (entry) => {
					if (!cancelled()) this.#previews.set(entry.url, entry.preview);
				});
			} catch {
				// 取り直せなかった分は、覚えている情報のまま出しておけば足りる。
				return;
			}
		}
	}

	/** `url` の取り直した情報。まだ答えが無ければ `undefined`。 */
	get(url: string): LinkPreview | undefined {
		return this.#previews.get(url);
	}
}
