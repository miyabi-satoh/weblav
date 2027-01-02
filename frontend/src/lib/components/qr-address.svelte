<script lang="ts">
	import WithTooltip from '#lib/components/with-tooltip.svelte';
	import QRCode from 'qrcode';
	import CopyIcon from '@lucide/svelte/icons/copy';
	import CheckIcon from '@lucide/svelte/icons/check';
	import * as m from '#lib/paraglide/messages.js';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as Select from '#lib/components/ui/select/index.ts';
	import { CopiedState } from '#lib/copied-state.svelte.ts';
	import { qrCardClass, qrImageClass } from '#lib/qr-card.ts';

	// ほかの端末で開くアドレスの、QR コードと控えるための全文・コピー (ページの共有)。
	// `choices` が2つ以上なら、アドレスを選べる (PC の名前を引けない端末へ IP で渡すため)。
	let {
		url = $bindable(),
		choices = [],
		qrAlt
	}: { url: string; choices?: string[]; qrAlt: string } = $props();

	let qrDataUrl = $state<string | null>(null);
	const copyFeedback = new CopiedState();

	$effect(() => {
		const target = url;
		qrDataUrl = null;
		QRCode.toDataURL(target)
			.then((dataUrl) => {
				if (target === url) qrDataUrl = dataUrl;
			})
			.catch(() => {
				// QR コードが作れなくても、アドレスの全文とコピーで渡せる。
			});
	});

	async function copyUrl(event: MouseEvent & { currentTarget: HTMLElement }) {
		await copyFeedback.copy(url, event.currentTarget);
	}
</script>

<div class="flex flex-col items-center gap-4">
	{#if qrDataUrl}
		<div class={qrCardClass}>
			<img src={qrDataUrl} alt={qrAlt} class={qrImageClass} />
		</div>
	{/if}
	<div class="flex w-full items-center gap-2">
		<!-- font-sans: プロジェクトの方針 (→ docs/ui.md「UI 全般」) で等幅書体は
		     マニュアルのコード表示専用。URLは「控えるアドレス」であり code片ではない
		     ため本文と同じ書体にする。break-all: 省略せず全文を折り返して見せる
		     (手入力したい人が全文を確認できるように)。 -->
		{#if choices.length > 1}
			<!-- 1行に切り詰めず、選んだアドレスも全文を折り返して見せる (上の break-all と同じ理由)。
			     shadcn の既定の高さ (h-11) を最小の高さにし、折り返した分だけ伸ばす。 -->
			<Select.Root type="single" bind:value={url}>
				<Select.Trigger
					class="min-h-11 min-w-0 flex-1 text-left whitespace-normal data-[size=default]:h-auto"
					aria-label={m.common_select_value_label({
						label: m.share_address_select_label(),
						value: url
					})}
				>
					<span class="break-all">{url}</span>
				</Select.Trigger>
				<Select.Content>
					<!-- 候補どうしで違うのはホストだけ。全文を並べると狭い画面で画面の外へはみ出す。 -->
					{#each choices as choice (choice)}
						<Select.Item value={choice}>{new URL(choice).host}</Select.Item>
					{/each}
				</Select.Content>
			</Select.Root>
		{:else}
			<code
				class="flex min-h-11 min-w-0 flex-1 items-center rounded-lg border bg-muted px-2.5 py-2 font-sans text-sm"
			>
				<span class="min-w-0 break-all">{url}</span>
			</code>
		{/if}
		<!-- アイコンのみ (→ GitHub等の「表示中テキストをコピー」ボタンの作法に合わせる)。
		     成功のフィードバックはアイコンを一時的にチェックマークへ切り替えるだけにし
		     (トーストはこの軽い操作には大げさ)、失敗時だけトーストで知らせる。
		     ADR: アイコンだけのボタンの大きさ (icon-sm) にせず、隣の欄の1行の高さ (44px) の四角にし、
		     欄の中央に揃える (→ docs/architecture.md「「このページを共有」のダイアログの見た目」)。 -->
		<WithTooltip label={m.action_copy()}>
			{#snippet child({ props })}
				<Button
					{...props}
					variant="outline"
					class="w-11 px-0"
					onclick={copyUrl}
					aria-label={m.action_copy()}
				>
					{#if copyFeedback.copied}
						<CheckIcon />
					{:else}
						<CopyIcon />
					{/if}
				</Button>
			{/snippet}
		</WithTooltip>
	</div>
</div>
