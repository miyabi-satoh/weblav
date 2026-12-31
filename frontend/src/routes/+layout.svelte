<script lang="ts">
	import { onMount } from 'svelte';
	import { on } from 'svelte/events';
	import { resolve } from '$app/paths';
	import { goto, refreshAll } from '$app/navigation';
	import { page } from '$app/state';
	import * as m from '#lib/paraglide/messages.js';
	import { getLocale, getTextDirection } from '#lib/paraglide/runtime.js';
	import './layout.css';
	import favicon from '#lib/assets/favicon.svg';
	import { ModeWatcher } from 'mode-watcher';
	import { client } from '#lib/api/client.ts';
	import { isAdmin } from '#lib/auth.ts';
	import { backupRestoring } from '#lib/backup-restoring.ts';
	import { messageForCode } from '#lib/api/errors.ts';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import { headerIconActionClass, headerTextActionClass } from '#lib/header-action.ts';
	import SearchIcon from '@lucide/svelte/icons/search';
	import LogInIcon from '@lucide/svelte/icons/log-in';
	import ErrorDialog from '#lib/components/error-dialog.svelte';
	import ModeToggle from '#lib/components/mode-toggle.svelte';
	import LanguageToggle from '#lib/components/language-toggle.svelte';
	import ShareButton from '#lib/components/share-button.svelte';
	import UserMenu from '#lib/components/user-menu.svelte';
	import WarningBand from '#lib/components/warning-band.svelte';
	import WithTooltip from '#lib/components/with-tooltip.svelte';
	import AudioPlayerBar from '#lib/components/audio-player-bar.svelte';
	import FileViewer from '#lib/components/file-viewer.svelte';
	import LinkDetailDialog from '#lib/components/link-detail-dialog.svelte';
	import NavigationProgress from '#lib/components/navigation-progress.svelte';
	import ShareJobsPanel from '#lib/components/share-ops/share-jobs-panel.svelte';
	import PasswordConfirmationDialog from '#lib/components/password-confirmation-dialog.svelte';
	import { toast } from 'svelte-sonner';
	import { Toaster } from '#lib/components/ui/sonner/index.ts';
	import { showKeptToast } from '#lib/toast-after-reload.ts';
	import { refuseFileDrop } from '#lib/file-drag.ts';
	import { mdUp } from '#lib/breakpoints.ts';
	import { bottomBars } from '#lib/bottom-bars.svelte.ts';
	import { stopSessionActivities } from '#lib/session-end.ts';
	import { runWithLeaveConfirm } from '#lib/leave-guard.svelte.ts';
	import { searchHref, searchScopeOf } from '#lib/search-scope.ts';

	let { children } = $props();

	const errorDialog = new ErrorDialogState();

	// エラーの画面 (消えたグループなど) は、開けない場所なので範囲にしない。
	let searchScope = $derived(
		page.error ? null : searchScopeOf(page.route.id, page.params, page.url)
	);

	// ssr = false のため `hooks.server.ts` の transformPageChunk はビルド時に1回しか
	// 走らず、`<html lang>`/`dir` はbaseLocale固定になる(JS無効時の既定値としては残す)。
	// 実際のロケールはここで起動時に1度反映する。`setLocale` は既定でリロードするので
	// ロケール変更時の追随はそちらに任せてよい。
	onMount(() => {
		document.documentElement.lang = getLocale();
		document.documentElement.dir = getTextDirection();
	});

	onMount(showKeptToast);

	// デスクトップの Linux だけに当てるスタイルの目印 (→ layout.css の text-rendering)。Android も platform は Linux になる。
	// 非推奨の platform を使うのは、代わりの userAgentData が、LAN から開く HTTP の画面では使えないため。
	onMount(() => {
		const { platform, userAgent } = navigator;
		document.documentElement.toggleAttribute(
			'data-linux',
			platform.startsWith('Linux') && !userAgent.includes('Android')
		);
	});

	// ほかの端末からポートを変えたときも、ポートをずらした知らせを消す (→ docs/architecture.md「アプリのウィンドウ」)。
	$effect(() =>
		on(window, 'weblav:settings-changed', () => {
			// 復元でセッションが消えた後に取り直すと、ログインへ送られる。
			if (page.data.user?.movedPort && !backupRestoring.active) void refreshAll();
		})
	);

	// アプリのウィンドウのダウンロードは、ブラウザーと違って一覧も印も出ないので、始まりと終わりを知らせる
	// (→ docs/architecture.md「アプリのウィンドウ」)。失敗はアプリが窓で伝える。
	$effect(() =>
		on(window, 'weblav:download', (event) => {
			const { state, name } = (event as CustomEvent<{ state: string; name: string }>).detail;
			// すぐに終わったら、始まりの知らせを終わりの知らせに替える。
			if (state === 'finished') {
				toast.success(m.computer_download_finished_toast({ name }), { id: name });
			} else {
				toast(m.computer_download_started_toast({ name }), { id: name });
			}
		})
	);

	// ブラウザーが直接開いたファイルの取得に失敗すると、サーバーはここへ理由を載せて
	// 送ってくる (→ `src/api/browser.rs`)。生の JSON をタブに出さないため。
	$effect(() => {
		const code = page.url.searchParams.get('error');
		if (code === null) return;
		errorDialog.show(messageForCode(code));
		// 読み込み直しやブックマークで同じ知らせが蘇らないよう、クエリを落とす。
		// 履歴は増やさない (戻るボタンでエラーに戻れても意味がない)。
		const url = new URL(page.url.href);
		url.searchParams.delete('error');
		// 今いる URL からクエリを1つ落とすだけで、route id を解決する話ではない。
		// eslint-disable-next-line svelte/no-navigation-without-resolve -- 現在の URL の書き換え (上のコメント参照)
		void goto(url, { replace: true, reset: false });
	});

	// メニュー項目は押せなくできないので、応答を待つ間の2回目を捨てる。
	let loggingOut = false;

	// 保存していない変更があれば、ログアウトの要求を送る前に確認を出す。送った後に確認を出すと、
	// キャンセルしたときに、ログアウトしたのに画面はログインしたままになるため (言語の切り替えと同じ)。
	function handleLogout() {
		runWithLeaveConfirm(() => void logoutOnce());
	}

	async function logoutOnce() {
		if (loggingOut) return;
		loggingOut = true;
		try {
			await logout();
		} finally {
			loggingOut = false;
		}
	}

	// 確認と終わり方は終了と同じ。起動し直したウィンドウは、アプリが開く。
	async function restart() {
		await errorDialog.attempt(
			() => client.POST('/api/v1/app/restart'),
			undefined,
			m.computer_restart_error_title()
		);
	}

	// 保存していない変更などの確認は、アプリが終わる前に出す (→ docs/architecture.md「アプリのウィンドウ」)。
	async function quit() {
		await errorDialog.attempt(
			() => client.POST('/api/v1/app/quit'),
			undefined,
			m.computer_quit_error_title()
		);
	}

	async function logout() {
		const result = await errorDialog.attempt(
			() => client.POST('/api/v1/auth/logout'),
			undefined,
			m.logout_error_title()
		);
		// サーバー側でセッションを破棄できていない状態のままログイン画面へ遷移すると、
		// 共有端末で「ログアウトしたつもり」で有効なセッションが残ってしまう。
		// 失敗時は遷移しない。
		if (result === null) return;
		stopSessionActivities();
		// トップページは匿名でも開けるため、ログアウト後はログイン画面ではなくトップへ戻す。
		// 既にトップに居る場合、`goto` はURLが同じなので load を再実行しない
		// (ヘッダーがユーザー名のまま、要ログインのカードも並んだままになる)。
		// 遷移の有無に関わらず再取得させるため `refreshAll()` を続けて呼ぶ。
		await goto(resolve('/'));
		await refreshAll();
	}
</script>

<!-- 受ける場所の外に落としたファイルを、ブラウザーに開かせない (→ docs/ui.md「共有の中の画面」)。 -->
<svelte:window ondragover={refuseFileDrop} ondrop={refuseFileDrop} />

<svelte:head>
	<link rel="icon" href={favicon} />
</svelte:head>

<!-- FOUC防止スクリプトはhooks.server.tsが%modewatcher.snippet%として差し込む
     (→ app.html)。ここでの自動注入は二重になるため無効化する。 -->
<ModeWatcher disableHeadScriptInjection />

<NavigationProgress />

<div class="flex min-h-svh flex-col">
	<header
		class="relative z-10 flex h-13 items-center justify-between gap-4 border-b bg-background px-4 md:h-14 md:px-6"
	>
		<!-- 押せる範囲 (::after) だけを 44px に広げる (→ docs/ui.md「UI 全般」)。 -->
		<a
			href={resolve('/')}
			class="relative shrink-0 text-lg leading-6 font-bold after:absolute after:inset-x-0 after:-inset-y-2.5"
		>
			WebLAV
		</a>
		<!-- 押せる範囲が横で重なるのを許し、間隔は 2px にする (→ docs/ui.md「UI 全般」)。 -->
		<div class="flex min-w-0 items-center gap-0.5">
			<!-- どの画面からでも探せるよう、ヘッダーに置く (→ docs/search.md)。 -->
			<!-- 閲覧ページから開いたときは、そのページの中を範囲にする (→ docs/search.md「範囲」)。 -->
			<!-- eslint-disable svelte/no-navigation-without-resolve -- searchHref() の戻り値で静的に追えない (→ AGENTS.md「コードの規約」) -->
			<WithTooltip label={m.search_nav_label()}>
				{#snippet child({ props })}
					<a
						{...props}
						href={searchHref('', searchScope ? [searchScope] : [], searchScope)}
						class={headerIconActionClass}
					>
						<SearchIcon class="size-5" />
						<span class="sr-only">{m.search_nav_label()}</span>
					</a>
				{/snippet}
			</WithTooltip>
			<!-- eslint-enable svelte/no-navigation-without-resolve -->
			<ShareButton />
			<LanguageToggle />
			<ModeToggle />
			{#if page.data.user}
				<UserMenu
					username={page.data.user.username}
					hiddenCount={page.data.user.hiddenContentCount}
					isAdmin={isAdmin(page.data.user)}
					windowSession={page.data.user.windowSession}
					isOwner={page.data.user.isOwner}
					onlogout={handleLogout}
					onrestart={restart}
					onquit={quit}
				/>
			{:else}
				<!-- スマートフォン幅では文字を読み上げにだけ渡す (→ docs/ui.md「UI 全般」)。 -->
				<!-- ツールチップは、文字を隠してアイコンだけにしている幅でだけ出す (→ docs/ui.md「ツールチップ」)。 -->
				<WithTooltip label={m.login_nav_label()} disabled={mdUp.current}>
					{#snippet child({ props })}
						<a {...props} href={resolve('login')} class={headerTextActionClass}>
							<LogInIcon data-icon="inline-start" class="size-5" />
							<span class="max-md:sr-only">{m.login_nav_label()}</span>
						</a>
					{/snippet}
				</WithTooltip>
			{/if}
		</div>
	</header>
	{#if page.data.user?.movedPort}
		<!-- 押しても直せないので閉じるボタンを付けず、直るまで (サイト設定でポートを変えるか、次の起動まで) 出しておく。ヘッダーの下線と重なる上の線は外す。 -->
		<WarningBand class="border-t-0 md:px-6">
			<p class="text-sm leading-relaxed">
				{m.computer_moved_port_notice(page.data.user.movedPort)}
			</p>
		</WarningBand>
	{/if}
	<!-- 画面の下に固定した帯 (プレイヤー・選んだものの操作) がコンテンツの最後を隠さないよう、
	     表示中だけ帯の高さ分のpaddingを足す (→ #lib/bottom-bars.svelte.ts)。 -->
	<div
		class="flex flex-1 flex-col"
		style:padding-bottom={bottomBars.total > 0 ? `${bottomBars.total}px` : undefined}
	>
		{@render children()}
	</div>
	<AudioPlayerBar bind:height={bottomBars.playerHeight} />
</div>

<FileViewer />
<LinkDetailDialog />
<ShareJobsPanel userId={page.data.user?.id} bottomOffset={bottomBars.total} />

<ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
<PasswordConfirmationDialog />

<!-- ヘッダー (52px / md 以上 56px → docs/ui.md「UI 全般」) のすぐ下に出す。 -->
<Toaster position="top-center" offset={{ top: 64 }} mobileOffset={{ top: 60 }} />
