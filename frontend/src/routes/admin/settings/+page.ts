import { client } from '#lib/api/client.ts';
import { errorMessage } from '#lib/api/errors.ts';
import { fetchOrError, fetchOrNull } from '#lib/api/load.ts';
import { isOwnerWindow } from '#lib/window-session.ts';
import * as m from '#lib/paraglide/messages.js';
import type { PageLoad } from './$types';

// admin 限定であることは +layout.ts が確認済み。サイト設定の読み取りはホームと同じ API を使う。
export const load: PageLoad = async ({ parent, url }) => {
	const { user } = await parent();
	// アプリを実行しているコンピューターのウィンドウでだけ出す区画 (→ docs/ui.md「UI 全般」)。
	const isComputer = !!user && isOwnerWindow(user);

	const [settings, passwordPolicy, server, logSettings, hiddenSettings, health, computerSettings] =
		await Promise.all([
			fetchOrError(client.GET('/api/v1/site-settings'), m.site_settings_fetch_failed(), {
				loginRedirectFrom: url
			}),
			fetchOrNull(client.GET('/api/v1/password-policy')),
			loadServerSettings(),
			fetchOrNull(client.GET('/api/v1/admin/log-settings')),
			fetchOrNull(client.GET('/api/v1/admin/hidden-settings')),
			fetchOrNull(client.GET('/api/v1/health')),
			isComputer ? fetchOrNull(client.GET('/api/v1/app/settings')) : null
		]);
	return {
		settings,
		passwordPolicy,
		...server,
		logSettings,
		hiddenSettings,
		health,
		isComputer,
		computerSettings
	};
};

// サーバーの設定は、取れなくても画面ごと出せなくはしない。config.toml を手で壊したとき (409) も、
// 「ホームの表示」は変えられるようにし、直し方をその区画に出すため。
async function loadServerSettings() {
	try {
		const { data, error, response } = await client.GET('/api/v1/admin/server-settings');
		if (response.ok && data) return { serverSettings: data, serverSettingsError: null };
		const message =
			response.status === 409 ? errorMessage(error) : m.admin_settings_server_fetch_failed();
		return { serverSettings: null, serverSettingsError: message };
	} catch {
		return { serverSettings: null, serverSettingsError: m.admin_settings_server_fetch_failed() };
	}
}
