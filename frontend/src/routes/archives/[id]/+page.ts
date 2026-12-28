import { client } from '#lib/api/client.ts';
import { fetchOrError } from '#lib/api/load.ts';
import { archiveListConditions, archiveListInit } from '#lib/archive-list-request.ts';
import * as m from '#lib/paraglide/messages.js';
import type { PageLoad } from './$types';

// 閲覧レベルが足りない (401) ときだけ、戻り先付きで `/login` へ誘導する (→ docs/access.md「匿名閲覧の受け口」)。
export const load: PageLoad = async ({ parent, params, url }) => {
	await parent();

	const contentId = Number(params.id);

	// 名前の語はサーバーで照らす (→ docs/archive.md「一覧の API を区切って返す」)。語を打ち直したときは、
	// 読み込みを走らせずに画面が取り直す (→ +page.svelte)。
	const { filters, sort, nameFilter } = archiveListConditions(url);
	const requestInit = archiveListInit(contentId, filters, sort, nameFilter);

	const view = await fetchOrError(
		client.GET('/api/v1/contents/{id}/archive', requestInit),
		m.archive_view_fetch_failed(),
		{ loginRedirectFrom: url }
	);
	return { contentId, view, filters, sort, nameFilter };
};
