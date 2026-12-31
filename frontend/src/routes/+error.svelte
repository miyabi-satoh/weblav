<script lang="ts">
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { noResponseMessage } from '#lib/api/errors.ts';
	import { pageTitle } from '#lib/page-title.ts';
	import { reloadPage } from '#lib/reload-page.ts';
	import { docPageClass, docPageHeadingClass, docPageLeadClass } from '#lib/page-layout.ts';
	import * as m from '#lib/paraglide/messages.js';
	import { Button } from '#lib/components/ui/button/index.ts';

	// 読み込みの失敗 (fetchOrError) と、どのページにも当たらない URL がここに来る。
	// 共通ヘッダーの下に、何が起きたかと戻り先を出す。
	let heading = $derived(
		page.status === 404
			? m.app_error_not_found_title()
			: page.status === 403
				? m.app_error_forbidden_title()
				: m.app_error_title()
	);
	// 本文は fetchOrError が渡す訳した文。404 は題で足りるので出さない。どのページにも当たらない URL は、
	// SvelteKit が英語の "Not Found" を載せてくるため。
	let lead = $derived(page.status === 404 ? '' : (page.error?.message ?? ''));
	// つながらなかっただけなら、確認した後に開き直せる。アプリのウィンドウや、ホーム画面に追加した WebLAV には、
	// ブラウザーの再読み込みのボタンが無い。
	let retryable = $derived(page.error?.message === noResponseMessage());
	let reloading = $state(false);

	async function reload() {
		reloading = true;
		await reloadPage();
		reloading = false;
	}
</script>

<svelte:head>
	<title>{pageTitle(heading)}</title>
</svelte:head>

<div class={docPageClass}>
	<h1 class={docPageHeadingClass}>{heading}</h1>
	{#if lead}
		<p class={docPageLeadClass}>{lead}</p>
	{/if}
	{#if retryable}
		<div class="mt-4">
			<Button disabled={reloading} onclick={reload}>{m.app_error_reload_button()}</Button>
		</div>
	{/if}
	<a
		href={resolve('/')}
		class="mt-4 inline-flex h-11 items-center text-sm text-primary underline underline-offset-4"
	>
		{m.app_error_home_link()}
	</a>
</div>
