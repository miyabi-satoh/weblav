<script lang="ts">
	import { onMount } from 'svelte';
	import { page } from '$app/state';
	import ShareIcon from '@lucide/svelte/icons/share';
	import QrCodeIcon from '@lucide/svelte/icons/qr-code';
	import * as m from '#lib/paraglide/messages.js';
	import * as Dialog from '#lib/components/ui/dialog/index.ts';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import QrAddress from '#lib/components/qr-address.svelte';
	import { client } from '#lib/api/client.ts';
	import { fetchOrNull } from '#lib/api/load.ts';
	import { headerIconActionClass } from '#lib/header-action.ts';
	import WithTooltip from '#lib/components/with-tooltip.svelte';
	import { pickShareUrl, shareableUrls, type Connection } from '#lib/share-url.ts';
	import { readStored, writeStored } from '#lib/stored.ts';

	// 開いているページを、ほかの端末へ渡す (→ docs/ui.md「ページの共有」)。

	// 名前で開けないネットワークでは毎回 IP に切り替えることになるので、選んだホストを端末に覚える。
	const HOST_STORAGE_KEY = 'weblav:share-host';

	/** `undefined`: まだ聞いていない。`null`: 聞けなかった。 */
	let connection = $state<Connection | null | undefined>(undefined);
	let qrOpen = $state(false);
	/** OS の共有シートを呼べるか。HTTPS か localhost で開いたときだけ (Web Share API の制約)。 */
	let canShare = $state(false);

	/** 渡すページ。ビューアーなどが履歴だけを書き換えても `page.url` は変わらないので、開くときにアドレス欄から読む。 */
	let shared = $state.raw<URL>();

	onMount(() => {
		canShare = typeof navigator.share === 'function';
		// このページのアドレスを渡せるときは、出すと決まっているので聞かない。
		if (shareableUrls(page.url, undefined).length === 0) void readConnection();
	});

	async function readConnection() {
		// 読み直せなければ、前に読めたものを使う。
		connection = (await fetchOrNull(client.GET('/api/v1/connection-info'))) ?? connection ?? null;
	}

	// PC の名前と IP のアドレスを候補に足すため。開くたびに読む。ページを開いた後に、ポートを変えられることがあるため。
	async function loadConnection() {
		shared = new URL(location.href);
		await readConnection();
	}

	let urls = $derived(shareableUrls(shared ?? page.url, connection ?? undefined));
	let storedHost = $state(readStored(HOST_STORAGE_KEY));
	let url = $derived(pickShareUrl(urls, storedHost));
	// ほかの端末から開けない設定 (bind) では、ここで操作しても使えるようにならないので、アイコンごと出さない。
	// 分かるまでは出しておく。ふつうの設定で、アイコンが遅れて出ないようにするため。
	let blockedByBind = $derived(connection?.onAllInterfaces === false && urls.length === 0);

	function selectUrl(next: string) {
		storedHost = new URL(next).host;
		writeStored(HOST_STORAGE_KEY, storedHost);
	}

	async function showQr() {
		await loadConnection();
		qrOpen = true;
	}

	async function shareWithApps() {
		await loadConnection();
		// 渡せるアドレスが無ければ、理由を出す QR の画面へ。
		if (!url) {
			qrOpen = true;
			return;
		}
		try {
			await navigator.share({ title: document.title, url });
		} catch (error) {
			// 利用者が共有シートを閉じたときは、何もしない。
			if (error instanceof DOMException && error.name === 'AbortError') return;
			qrOpen = true;
		}
	}
</script>

{#if !blockedByBind}
	<DropdownMenu.Root>
		<WithTooltip label={m.share_trigger_label()}>
			{#snippet child({ props })}
				<DropdownMenu.Trigger {...props} class={headerIconActionClass}>
					<ShareIcon class="size-5" />
					<span class="sr-only">{m.share_trigger_label()}</span>
				</DropdownMenu.Trigger>
			{/snippet}
		</WithTooltip>
		<DropdownMenu.Content align="end">
			<DropdownMenu.Item onSelect={showQr}>
				<QrCodeIcon />{m.share_qr_menu_item()}
			</DropdownMenu.Item>
			{#if canShare}
				<DropdownMenu.Item onSelect={shareWithApps}>
					<ShareIcon />{m.share_apps_menu_item()}
				</DropdownMenu.Item>
			{/if}
		</DropdownMenu.Content>
	</DropdownMenu.Root>

	<Dialog.Root bind:open={qrOpen}>
		<Dialog.Content>
			<Dialog.Header>
				<Dialog.Title>{m.share_dialog_title()}</Dialog.Title>
				{#if url}
					<Dialog.Description>{m.share_dialog_description()}</Dialog.Description>
				{/if}
			</Dialog.Header>
			<Dialog.Body>
				{#if connection === undefined}
					<p class="text-sm text-muted-foreground">{m.common_loading()}</p>
				{:else if url}
					<QrAddress
						bind:url={() => url ?? '', selectUrl}
						choices={urls}
						qrAlt={m.share_qr_alt()}
					/>
				{:else if connection}
					<p class="text-sm text-muted-foreground">{m.share_unavailable()}</p>
				{:else}
					<p class="text-sm text-muted-foreground">{m.share_load_failed()}</p>
				{/if}
			</Dialog.Body>
		</Dialog.Content>
	</Dialog.Root>
{/if}
